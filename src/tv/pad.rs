//! What the user asks for, with a controller, the keyboard or the mouse. The controller is read straight from
//! the system, in its own thread, and only while the window is in front: during a game nobody listens.

use gtk4::gdk;
use gtk4::glib;
use std::cell::RefCell;
use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::thread::Thread;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
    Up,
    Down,
    Left,
    Right,
    Ok,
    Back,
    /// X
    Extra,
    /// Y
    Star,
    /// The shoulders
    Before,
    After,
    Menu,
    Quick,
}

const ARROWS: [Act; 4] = [Act::Up, Act::Down, Act::Left, Act::Right];

pub fn from_key(key: gdk::Key) -> Option<Act> {
    use gdk::Key;
    Some(match key {
        Key::Up | Key::KP_Up => Act::Up,
        Key::Down | Key::KP_Down => Act::Down,
        Key::Left | Key::KP_Left => Act::Left,
        Key::Right | Key::KP_Right => Act::Right,
        Key::Return | Key::KP_Enter | Key::space => Act::Ok,
        Key::Escape | Key::BackSpace => Act::Back,
        Key::x | Key::X => Act::Extra,
        Key::y | Key::Y | Key::f | Key::F => Act::Star,
        Key::Page_Up | Key::q | Key::Q => Act::Before,
        Key::Page_Down | Key::e | Key::E => Act::After,
        Key::Tab | Key::m | Key::M | Key::Menu => Act::Menu,
        Key::ISO_Left_Tab | Key::c | Key::C => Act::Quick,
        _ => return None,
    })
}

const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const FIRST: u16 = 0x130;

fn from_button(code: u16) -> Option<Act> {
    Some(match code {
        0x130 => Act::Ok,
        0x131 => Act::Back,
        // Linux calls them by their place: north and west
        0x133 => Act::Star,
        0x134 => Act::Extra,
        0x136 => Act::Before,
        0x137 => Act::After,
        0x13a => Act::Quick,
        0x13b | 0x13c => Act::Menu,
        0x220 => Act::Up,
        0x221 => Act::Down,
        0x222 => Act::Left,
        0x223 => Act::Right,
        _ => return None,
    })
}

#[repr(C)]
#[derive(Clone, Copy)]
struct InputEvent {
    seconds: i64,
    micros: i64,
    kind: u16,
    code: u16,
    value: i32,
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[repr(C)]
#[derive(Default)]
struct Range {
    value: i32,
    least: i32,
    most: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

extern "C" {
    fn poll(fds: *mut PollFd, count: usize, timeout: i32) -> i32;
    fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
}

struct Pad {
    name: String,
    file: File,
    /// Of the stick (0, 1) and of the cross (16, 17).
    ranges: [Range; 4],
}

const AXES: [u16; 4] = [0, 1, 16, 17];

fn is_pad(name: &str) -> bool {
    // Words of 64 bits, the last one first
    fs::read_to_string(format!("/sys/class/input/{name}/device/capabilities/key")).is_ok_and(|t| has_bit(&t, FIRST as usize))
}

fn has_bit(words: &str, bit: usize) -> bool {
    words.split_whitespace().rev().nth(bit / 64).and_then(|w| u64::from_str_radix(w, 16).ok()).is_some_and(|w| w >> (bit % 64) & 1 == 1)
}

fn open_pads(now: &mut Vec<Pad>) {
    let names: Vec<String> = fs::read_dir("/dev/input").into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("event")).collect();
    now.retain(|p| names.contains(&p.name));
    for name in names {
        if now.iter().any(|p| p.name == name) || !is_pad(&name) {
            continue;
        }
        let Ok(file) = File::open(format!("/dev/input/{name}")) else { continue };
        let ranges = AXES.map(|axis| {
            let mut r = Range::default();
            // EVIOCGABS. Safety: the kernel writes a `Range` there, or nothing
            unsafe { ioctl(file.as_raw_fd(), 0x8018_4540 | axis as std::ffi::c_ulong, &mut r) };
            r
        });
        now.push(Pad { name, file, ranges });
    }
}

/// Which way an axis is pushed: -1, 0 or 1. It lets go later than it catches, not to tremble in between.
fn side(value: i32, r: &Range, before: i32) -> i32 {
    let (least, most) = if r.least < r.most { (r.least as f32, r.most as f32) } else { (-1.0, 1.0) };
    let at = (value as f32 - least) / (most - least) * 2.0 - 1.0;
    let enough = if before != 0 { 0.35 } else { 0.55 };
    if at > enough { 1 } else if at < -enough { -1 } else { 0 }
}

/// Holding a direction repeats it, faster and faster.
struct Held {
    act: Option<Act>,
    next: Instant,
    times: u32,
}

impl Held {
    fn set(&mut self, act: Option<Act>) {
        *self = Self { act, next: Instant::now() + Duration::from_millis(380), times: 0 };
    }

    fn due(&mut self) -> Option<Act> {
        let act = self.act.filter(|_| Instant::now() >= self.next)?;
        self.times += 1;
        self.next = Instant::now() + Duration::from_millis(if self.times > 8 { 60 } else { 105 });
        Some(act)
    }
}

type Listener = Rc<dyn Fn(Act)>;

thread_local! {
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

static LISTENING: AtomicBool = AtomicBool::new(false);
static THREAD: OnceLock<Thread> = OnceLock::new();

/// From now on `run` hears what is asked with the controllers there are, and the ones that come.
pub fn listen(run: impl Fn(Act) + 'static) {
    LISTENER.with_borrow_mut(|l| *l = Some(Rc::new(run)));
    THREAD.get_or_init(|| std::thread::spawn(read).thread().clone());
}

/// Only with the window in front.
pub fn set_listening(on: bool) {
    LISTENING.store(on, Ordering::Relaxed);
    if let Some(t) = THREAD.get().filter(|_| on) {
        t.unpark();
    }
}

fn tell(act: Act) {
    glib::MainContext::default().invoke(move || {
        if let Some(l) = LISTENER.with_borrow(|l| l.clone()) {
            l(act);
        }
    });
}

fn read() {
    let mut pads: Vec<Pad> = Vec::new();
    let mut looked: Option<Instant> = None;
    let mut held = Held { act: None, next: Instant::now(), times: 0 };
    let mut pushed = [0i32; 4];
    loop {
        if !LISTENING.load(Ordering::Relaxed) {
            pads.clear();
            held.set(None);
            pushed = [0; 4];
            looked = None;
            std::thread::park();
            continue;
        }
        if looked.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            open_pads(&mut pads);
            looked = Some(Instant::now());
        }
        let mut fds: Vec<PollFd> = pads.iter().map(|p| PollFd { fd: p.file.as_raw_fd(), events: 1, revents: 0 }).collect();
        // Safety: it is as long as it says
        unsafe { poll(fds.as_mut_ptr(), fds.len(), if held.act.is_some() { 15 } else { 500 }) };
        let mut gone = false;
        for (n, fd) in fds.iter().enumerate().filter(|(_, f)| f.revents != 0) {
            let mut raw = [0u8; std::mem::size_of::<InputEvent>()];
            if fd.revents & 1 == 0 || pads[n].file.read_exact(&mut raw).is_err() {
                gone = true;
                continue;
            }
            // Safety: any bytes make an event
            let e: InputEvent = unsafe { std::ptr::read_unaligned(raw.as_ptr().cast()) };
            match e.kind {
                EV_KEY => {
                    let Some(act) = from_button(e.code) else { continue };
                    if e.value == 1 {
                        tell(act);
                        if ARROWS.contains(&act) {
                            held.set(Some(act));
                        }
                    } else if e.value == 0 && held.act == Some(act) {
                        held.set(None);
                    }
                }
                EV_ABS => {
                    let Some(axis) = AXES.iter().position(|a| *a == e.code) else { continue };
                    let now = side(e.value, &pads[n].ranges[axis], pushed[axis]);
                    if now == pushed[axis] {
                        continue;
                    }
                    pushed[axis] = now;
                    let act = match (axis % 2, now) {
                        (_, 0) => None,
                        (0, -1) => Some(Act::Left),
                        (0, _) => Some(Act::Right),
                        (_, -1) => Some(Act::Up),
                        _ => Some(Act::Down),
                    };
                    if let Some(act) = act {
                        tell(act);
                    }
                    held.set(act);
                }
                _ => {}
            }
        }
        if gone {
            pads.clear();
            held.set(None);
            looked = None;
            std::thread::sleep(Duration::from_millis(200));
        }
        if let Some(act) = held.due() {
            tell(act);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_a_controller() {
        assert!(has_bit("7fdb000000000000 0 0 0 0", 0x130));
        assert!(!has_bit("10000 0 0 0 0", 0x130));
        assert!(!has_bit("402000000 3803078f800d001 feffffdfffefffff fffffffffffffffe", 0x130));
    }

    #[test]
    fn the_stick_does_not_tremble() {
        let r = Range { least: -32768, most: 32767, ..Default::default() };
        assert_eq!(side(0, &r, 0), 0);
        assert_eq!(side(16000, &r, 0), 0);
        assert_eq!(side(16000, &r, 1), 1);
        assert_eq!(side(-30000, &r, 0), -1);
        let old = Range { least: 0, most: 255, ..Default::default() };
        assert_eq!((side(127, &old, 0), side(255, &old, 0), side(0, &old, 0)), (0, 1, -1));
        let cross = Range { least: -1, most: 1, ..Default::default() };
        assert_eq!((side(-1, &cross, 0), side(1, &cross, 0)), (-1, 1));
    }
}
