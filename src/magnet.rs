//! The dots where the icons of the desktop stop while they are dragged: how they are spread, how they are
//! drawn, and the wheel that changes them.

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

type Place = (i32, i32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pattern {
    #[default]
    Grid,
    Tight,
    /// Every other row starts half a step later.
    Bricks,
    /// Around the middle of the screen.
    Rings,
    /// So close to each other that it is almost free.
    Fine,
}

/// The places of a pattern, for the top left corner of the icons.
pub struct Dots {
    pub places: Vec<Place>,
    /// Two icons closer than this, both across and down, would be one over the other.
    pub room: (i32, i32),
}

impl Pattern {
    pub const ALL: [(Pattern, &str); 5] = [
        (Pattern::Grid, "Cuadrícula"),
        (Pattern::Tight, "Compacta"),
        (Pattern::Bricks, "Ladrillos"),
        (Pattern::Rings, "Círculos"),
        (Pattern::Fine, "Fina"),
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|(p, _)| *p == self).unwrap_or(0)
    }

    /// The one `by` places after this one, going around.
    pub fn step(self, by: i32) -> Self {
        Self::ALL[(self.index() as i32 + by).rem_euclid(Self::ALL.len() as i32) as usize].0
    }

    /// All its dots in a screen of `size`, for icons of `tile` that take a `cell` when they are in order.
    /// Nothing goes closer than `edge` to the left and the top.
    pub fn dots(self, size: (i32, i32), cell: (i32, i32), tile: (i32, i32), edge: i32) -> Dots {
        let most = (size.0 - tile.0, size.1 - tile.1);
        // The names are rarely as wide as their space
        let loose = (cell.0 - 14, cell.1 - 14);
        let rows = |step: (i32, i32), shift: i32| -> Vec<Place> {
            let lines = (0..).map(|r| (r, edge + r * step.1)).take_while(|(_, y)| *y <= most.1);
            lines.flat_map(|(r, y)| (edge + r % 2 * shift..=most.0).step_by(step.0.max(1) as usize).map(move |x| (x, y))).collect()
        };
        match self {
            Pattern::Grid => Dots { places: rows(cell, 0), room: loose },
            Pattern::Bricks => Dots { places: rows(cell, cell.0 / 2), room: loose },
            Pattern::Tight => {
                let step = (cell.0 - 28, cell.1 - 20);
                Dots { places: rows(step, 0), room: (step.0 - 2, step.1 - 2) }
            }
            Pattern::Fine => Dots { places: rows((cell.0 / 4, cell.1 / 4), 0), room: loose },
            Pattern::Rings => {
                // Far enough in any direction
                let step = (loose.0 as f64).hypot(loose.1 as f64) + 4.0;
                let middle = (most.0 as f64 / 2.0, most.1 as f64 / 2.0);
                let rings = (middle.0.hypot(middle.1) / step) as i32;
                let mut places = vec![(middle.0.round() as i32, middle.1.round() as i32)];
                for ring in 1..=rings {
                    let far = ring as f64 * step;
                    // Straight from one to the next, not along the circle
                    let n = (std::f64::consts::PI / (step / 2.0 / far).asin() + 1e-6) as i32;
                    for i in 0..n {
                        let turn = std::f64::consts::TAU * i as f64 / n as f64;
                        let p = ((middle.0 + far * turn.sin()).round() as i32, (middle.1 - far * turn.cos()).round() as i32);
                        if (0..=most.0).contains(&p.0) && (0..=most.1).contains(&p.1) {
                            places.push(p);
                        }
                    }
                }
                Dots { places, room: loose }
            }
        }
    }
}

// ----------------------------------------------------------------- drawing

/// How far from the icons the dots can be seen.
const REACH: f32 = 290.0;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Field {
        pub dots: RefCell<Vec<graphene::Point>>,
        pub around: RefCell<Vec<graphene::Point>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Field {
        const NAME: &'static str = "MiauDots";
        type Type = super::Field;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Field {}

    impl WidgetImpl for Field {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let around = self.around.borrow();
            for dot in self.dots.borrow().iter() {
                let far = around.iter().map(|c| (c.x() - dot.x()).hypot(c.y() - dot.y())).fold(f32::MAX, f32::min);
                let seen = 1.0 - (far / REACH).powi(2);
                if seen <= 0.02 {
                    continue;
                }
                // The dark one behind is for the bright wallpapers
                for (r, light, alpha) in [(5.0, 0.0, 0.42), (3.5, 1.0, 1.0)] {
                    let area = graphene::Rect::new(dot.x() - r, dot.y() - r, 2.0 * r, 2.0 * r);
                    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(area, r));
                    snapshot.append_color(&gdk::RGBA::new(light, light, light, alpha * seen), &area);
                    snapshot.pop();
                }
            }
        }
    }
}

glib::wrapper! {
    /// The dots around the icons. It takes no space: it draws from its corner on.
    pub struct Field(ObjectSubclass<imp::Field>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for Field {
    fn default() -> Self {
        let me: Self = glib::Object::new();
        me.set_size_request(1, 1);
        me.set_overflow(gtk4::Overflow::Visible);
        me.set_can_target(false);
        me.set_visible(false);
        me
    }
}

impl Field {
    /// `dots` near the ones in `around`, both by the middle of the picture of the icon.
    pub fn show(&self, dots: impl Iterator<Item = Place>, around: impl Iterator<Item = Place>) {
        let point = |(x, y): Place| graphene::Point::new(x as f32, y as f32);
        self.imp().dots.replace(dots.map(point).collect());
        self.imp().around.replace(around.map(point).collect());
        self.set_visible(true);
        self.queue_draw();
    }
}

// ------------------------------------------------------------------- wheel

const EV_REL: u16 = 2;
const REL_WHEEL: u16 = 8;
const EVIOCSMASK: libc::c_ulong = 0x4010_4593;

/// `struct input_mask`
#[repr(C)]
struct InputMask {
    kind: u32,
    size: u32,
    codes: u64,
}

thread_local! {
    static TURNED: RefCell<Option<Rc<dyn Fn(i32)>>> = const { RefCell::new(None) };
}

/// Listens to the wheel while it exists. Nobody receives it from KWin in the middle of a drag, so it is read
/// from the mouse. Without permission for that there is still the keyboard.
pub struct Wheel(Arc<AtomicBool>);

impl Wheel {
    /// `turned` gets 1 for each notch towards the user, and -1 for the others.
    pub fn listen(turned: impl Fn(i32) + 'static) -> Self {
        TURNED.set(Some(Rc::new(turned)));
        let on = Arc::new(AtomicBool::new(true));
        let still = on.clone();
        std::thread::spawn(move || {
            let mut mice = mice();
            while still.load(Ordering::Relaxed) && !mice.is_empty() {
                let mut fds: Vec<libc::pollfd> =
                    mice.iter().map(|m| libc::pollfd { fd: m.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
                // Safety: `fds` is as long as it says, and the files stay open
                if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 150) } <= 0 {
                    continue;
                }
                let mut heard = fds.iter().map(|f| f.revents);
                mice.retain_mut(|mouse| match heard.next() {
                    Some(0) | None => true,
                    // Unplugged, or nothing else to read
                    Some(r) if r & libc::POLLIN == 0 => false,
                    Some(_) => read(mouse),
                });
            }
        });
        Self(on)
    }
}

impl Drop for Wheel {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
        TURNED.set(None);
    }
}

fn read(mouse: &mut File) -> bool {
    let mut events = [0u8; 24 * 16];
    let n = match mouse.read(&mut events) {
        Ok(n) => n,
        Err(e) => return e.kind() == std::io::ErrorKind::WouldBlock,
    };
    for by in events[..n].chunks_exact(24).filter_map(notch) {
        glib::MainContext::default().invoke(move || {
            if let Some(turned) = TURNED.with_borrow(|t| t.clone()) {
                turned(by);
            }
        });
    }
    n > 0
}

/// What a `struct input_event` says about the wheel.
fn notch(event: &[u8]) -> Option<i32> {
    let kind = u16::from_ne_bytes([event[16], event[17]]);
    let code = u16::from_ne_bytes([event[18], event[19]]);
    let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
    (kind == EV_REL && code == REL_WHEEL && value != 0).then_some(-value.signum())
}

/// Everything with a wheel, asking only for its turns: not for each movement.
fn mice() -> Vec<File> {
    let open = |path: &str| OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path).ok();
    // For the tests, which cannot use the real one
    if let Ok(path) = std::env::var("MIAU_WHEEL_INVENTED") {
        return open(&path).into_iter().collect();
    }
    let Ok(all) = fs::read_dir("/sys/class/input") else {
        return Vec::new();
    };
    let events = all.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("event"));
    let with_wheel = events.filter(|n| fs::read_to_string(format!("/sys/class/input/{n}/device/capabilities/rel")).is_ok_and(|s| has_wheel(&s)));
    let files = with_wheel.filter_map(|n| open(&format!("/dev/input/{n}")));
    files
        .inspect(|f| {
            for (kind, codes) in [(0, 1u64 << EV_REL), (EV_REL as u32, 1 << REL_WHEEL)] {
                let mask = InputMask { kind, size: 8, codes: &codes as *const u64 as u64 };
                // Safety: the kernel copies it before returning. Older ones say no, and send everything
                unsafe { libc::ioctl(f.as_raw_fd(), EVIOCSMASK, &mask as *const InputMask) };
            }
        })
        .collect()
}

/// The movements a device has, as the kernel writes them.
fn has_wheel(movements: &str) -> bool {
    let last = movements.split_whitespace().last().and_then(|w| u64::from_str_radix(w, 16).ok());
    last.is_some_and(|bits| bits & 1 << REL_WHEEL != 0)
}

/// The names of the patterns, with the one in use lit.
pub struct Names {
    pub root: gtk4::Box,
    labels: Vec<gtk4::Label>,
    lit: Cell<Option<usize>>,
}

impl Default for Names {
    fn default() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        root.add_css_class("desk-patterns");
        root.set_can_target(false);
        root.set_visible(false);
        let add = |text: &str, class: &str| {
            let label = gtk4::Label::new(Some(text));
            label.add_css_class(class);
            root.append(&label);
            label
        };
        let labels = Pattern::ALL.iter().map(|(_, name)| add(name, "desk-pattern")).collect();
        add("Rueda o Alt", "desk-pattern-help");
        Self { root, labels, lit: Cell::new(None) }
    }
}

impl Names {
    /// Says if it was another one.
    pub fn light(&self, pattern: Pattern) -> bool {
        let before = self.lit.replace(Some(pattern.index()));
        if before == Some(pattern.index()) {
            return false;
        }
        if let Some(label) = before.map(|i| &self.labels[i]) {
            label.remove_css_class("desk-pattern-on");
        }
        self.labels[pattern.index()].add_css_class("desk-pattern-on");
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: (i32, i32) = (118, 102);
    const TILE: (i32, i32) = (114, 79);

    #[test]
    fn dots_are_on_the_screen_and_leave_room() {
        for (pattern, name) in Pattern::ALL {
            let d = pattern.dots((1366, 710), CELL, TILE, 10);
            assert!(d.places.len() > 25, "{name}: {}", d.places.len());
            assert!(d.places.iter().all(|p| p.0 >= 0 && p.1 >= 0 && p.0 + TILE.0 <= 1366 && p.1 + TILE.1 <= 710), "{name}");
            if pattern == Pattern::Fine {
                continue;
            }
            for (i, a) in d.places.iter().enumerate() {
                for b in &d.places[i + 1..] {
                    assert!((a.0 - b.0).abs() >= d.room.0 || (a.1 - b.1).abs() >= d.room.1, "{name}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_tiny_screen_does_not_break_them() {
        for (pattern, _) in Pattern::ALL {
            pattern.dots((60, 40), CELL, TILE, 10);
        }
    }

    #[test]
    fn they_go_around() {
        assert_eq!(Pattern::Grid.step(-1), Pattern::Fine);
        assert_eq!(Pattern::Fine.step(1), Pattern::Grid);
        assert_eq!(Pattern::Grid.step(2), Pattern::Bricks);
    }

    #[test]
    fn the_wheel() {
        // A mouse, a keyboard with a knob, and a touchpad
        assert!(has_wheel("1943\n") && has_wheel("100") && !has_wheel("3") && !has_wheel("0"));
        let event = |kind: u16, code: u16, value: i32| {
            let mut e = vec![0u8; 16];
            e.extend(kind.to_ne_bytes());
            e.extend(code.to_ne_bytes());
            e.extend(value.to_ne_bytes());
            e
        };
        assert_eq!(notch(&event(2, 8, 1)), Some(-1));
        assert_eq!(notch(&event(2, 8, -3)), Some(1));
        assert_eq!(notch(&event(2, 0, 5)), None);
        assert_eq!(notch(&event(0, 0, 0)), None);
    }
}
