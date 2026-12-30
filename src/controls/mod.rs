//! Keyboards, controllers and remote controls that do something else: the keys of one move the mouse, the ones
//! of another open an application. Everything is done here: `engine` takes the device for itself, reads it, and
//! writes with a keyboard and a mouse of its own. Without a device to change, and with the window closed, there
//! is nothing running.

mod codes;
mod devices;
mod engine;
mod window;

pub use codes::Button;

use crate::osd::Osd;
use crate::state::SharedState;
use codes::{ALT, CTRL, ENTER, ESC, LEFT_TRIGGER, META, RIGHT_TRIGGER, SHIFT};
use devices::{Found, Kind};
use engine::{Heard, Wanted};
use gtk4::gio::prelude::*;
use gtk4::glib;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

impl Way {
    /// To the right and down.
    fn vector(self) -> (f32, f32) {
        match self {
            Way::Up => (0.0, -1.0),
            Way::Down => (0.0, 1.0),
            Way::Left => (-1.0, 0.0),
            Way::Right => (1.0, 0.0),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Way::Up => "arriba",
            Way::Down => "abajo",
            Way::Left => "a la izquierda",
            Way::Right => "a la derecha",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// The pointer.
    Move(Way),
    Wheel(Way),
    /// While it is held, the pointer goes slower.
    Slow,
    /// Keys, and buttons of the mouse, all at once.
    Keys(Vec<u16>),
    /// One of the panels of the shell, by the name that `gapplication action` gives it.
    Shell(String),
    App(String),
    /// Back to being a normal device, until it is pressed again.
    Rest,
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bind {
    pub button: Button,
    pub does: Action,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub vendor: u16,
    pub on: bool,
    pub binds: Vec<Bind>,
    /// Points per second.
    pub speed: u32,
    /// Notches per second.
    pub wheel: u32,
    /// The keys without a use of their own keep doing the usual.
    pub others: bool,
    /// Normal while something takes the whole screen.
    pub yields: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            kind: Kind::Keyboard,
            vendor: 0,
            on: false,
            binds: Vec::new(),
            speed: 900,
            wheel: 12,
            others: true,
            yields: false,
        }
    }
}

impl Profile {
    fn of(found: &Found) -> Self {
        Self {
            id: found.id.clone(),
            name: found.name.clone(),
            kind: found.kind,
            vendor: found.vendor,
            yields: found.kind == Kind::Pad,
            ..Default::default()
        }
    }

    pub fn does(&self, button: Button) -> Option<&Action> {
        self.binds.iter().find(|b| b.button == button).map(|b| &b.does)
    }

    fn put(&mut self, button: Button, does: Action) {
        match self.binds.iter_mut().find(|b| b.button == button) {
            Some(b) => b.does = does,
            None => self.binds.push(Bind { button, does }),
        }
    }
}

const fn key(code: u16) -> Button {
    Button::key(code)
}

/// Ready-made uses, that are put over whatever there is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Preset {
    Wasd,
    Media,
    PadMouse,
    PadArrows,
    Remote,
    RemoteMouse,
}

impl Preset {
    fn for_kind(kind: Kind) -> &'static [Preset] {
        match kind {
            Kind::Pad => &[Preset::PadMouse, Preset::PadArrows],
            // Many remote controls say that they are a keyboard
            Kind::Keyboard => &[Preset::Wasd, Preset::Media, Preset::Remote, Preset::RemoteMouse],
            Kind::Remote => &[Preset::Remote, Preset::RemoteMouse, Preset::Media],
        }
    }

    fn name(self) -> (&'static str, &'static str) {
        match self {
            Preset::Wasd => ("Mouse con WASD", "Q y E: clics · F y R: rueda"),
            Preset::Media => ("Música y volumen", "Flechas, Espacio y M"),
            Preset::PadMouse => ("Mouse con las palancas", "A y B: clics · derecha: rueda"),
            Preset::PadArrows => ("Flechas y Enter", "Para menús, videos y presentaciones"),
            Preset::Remote => ("Control de TV", "OK: Enter · Atrás: Esc · Inicio: apps"),
            Preset::RemoteMouse => ("Mouse con las flechas", "OK: clic · canales: rueda"),
        }
    }

    fn binds(self) -> Vec<(Button, Action)> {
        use Action::{Move, Rest, Slow, Wheel};
        use Way::{Down, Left, Right, Up};
        let keys = |list: &[u16]| Action::Keys(list.to_vec());
        let click = keys(&[codes::LEFT]);
        let other = keys(&[codes::RIGHT]);
        let (ok, select, back, home, house) = (key(0x160), key(0x161), key(158), key(172), key(102));
        match self {
            Preset::Wasd => vec![
                (key(17), Move(Up)),
                (key(30), Move(Left)),
                (key(31), Move(Down)),
                (key(32), Move(Right)),
                (key(16), click),
                (key(18), other),
                (key(33), Wheel(Up)),
                (key(19), Wheel(Down)),
            ],
            Preset::Media => vec![
                (key(57), keys(&[164])),
                (key(105), keys(&[165])),
                (key(106), keys(&[163])),
                (key(103), keys(&[115])),
                (key(108), keys(&[114])),
                (key(50), keys(&[113])),
            ],
            Preset::PadMouse => vec![
                (Button::axis(1, -1), Move(Up)),
                (Button::axis(1, 1), Move(Down)),
                (Button::axis(0, -1), Move(Left)),
                (Button::axis(0, 1), Move(Right)),
                (Button::axis(4, -1), Wheel(Up)),
                (Button::axis(4, 1), Wheel(Down)),
                (Button::axis(3, -1), Wheel(Left)),
                (Button::axis(3, 1), Wheel(Right)),
                (key(0x130), click),
                (key(0x131), other),
                (key(0x13e), keys(&[codes::MIDDLE])),
                (Button::axis(17, -1), keys(&[103])),
                (Button::axis(17, 1), keys(&[108])),
                (Button::axis(16, -1), keys(&[105])),
                (Button::axis(16, 1), keys(&[106])),
                (key(0x136), keys(&[codes::BACK])),
                (key(0x137), keys(&[codes::FORWARD])),
                (Button::axis(LEFT_TRIGGER, 1), Slow),
                (key(0x13b), keys(&[ENTER])),
                (key(0x13a), keys(&[ESC])),
                (key(0x13c), Rest),
            ],
            Preset::PadArrows => vec![
                (Button::axis(17, -1), keys(&[103])),
                (Button::axis(17, 1), keys(&[108])),
                (Button::axis(16, -1), keys(&[105])),
                (Button::axis(16, 1), keys(&[106])),
                (Button::axis(1, -1), keys(&[103])),
                (Button::axis(1, 1), keys(&[108])),
                (Button::axis(0, -1), keys(&[105])),
                (Button::axis(0, 1), keys(&[106])),
                (key(0x130), keys(&[ENTER])),
                (key(0x131), keys(&[ESC])),
                (key(0x133), keys(&[57])),
                (key(0x136), keys(&[114])),
                (key(0x137), keys(&[115])),
                (Button::axis(LEFT_TRIGGER, 1), keys(&[104])),
                (Button::axis(RIGHT_TRIGGER, 1), keys(&[109])),
                (key(0x13b), keys(&[164])),
                (key(0x13c), Rest),
            ],
            Preset::Remote => vec![
                (ok, keys(&[ENTER])),
                (select, keys(&[ENTER])),
                (back, keys(&[ESC])),
                (home, Action::Shell("launcher".into())),
                (house, Action::Shell("launcher".into())),
                (key(0x192), keys(&[104])),
                (key(0x193), keys(&[109])),
            ],
            Preset::RemoteMouse => vec![
                (key(103), Move(Up)),
                (key(108), Move(Down)),
                (key(105), Move(Left)),
                (key(106), Move(Right)),
                (ok, click.clone()),
                (select, click.clone()),
                (key(ENTER), click),
                (back, other),
                (key(0x192), Wheel(Up)),
                (key(0x193), Wheel(Down)),
            ],
        }
    }
}

// ---------------------------------------------------------------------- keyd

/// What a file of keyd does with this device, if it is about it. `numbers_move`: the user has the numeric
/// keypad moving the mouse, which is how keyd gets it moved.
fn read_keyd(text: &str, vendor: u16, product: u16, numbers_move: bool) -> Option<Vec<(Button, Action)>> {
    let device = format!("{vendor:04x}:{product:04x}");
    let (mut section, mut ours, mut binds) = ("", false, Vec::new());
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name;
            continue;
        }
        match section {
            "ids" => ours |= line.trim_start_matches("k:").to_lowercase().starts_with(&device),
            "main" => {
                // `= = x` is also valid
                let Some((at, _)) = line.char_indices().skip(1).find(|(_, c)| *c == '=') else { continue };
                let (from, to) = (line[..at].trim(), line[at + 1..].trim());
                if let (Some(from), Some(does)) = (codes::from_keyd(from), keyd_action(to, numbers_move)) {
                    binds.push((Button::key(from), does));
                }
            }
            _ => {}
        }
    }
    ours.then_some(binds)
}

/// Keys and combinations (`C-A-t`). Its layers and macros have no equal here.
fn keyd_action(text: &str, numbers_move: bool) -> Option<Action> {
    if text == "noop" {
        return Some(Action::Nothing);
    }
    let (mut keys, mut rest) = (Vec::new(), text);
    while let Some((modifier, after)) = rest.split_once('-').filter(|(m, after)| m.len() == 1 && !after.is_empty()) {
        keys.push(match modifier {
            "C" => CTRL,
            "S" => SHIFT,
            "A" => ALT,
            "M" => META,
            "G" => 100,
            _ => return None,
        });
        rest = after;
    }
    let code = codes::from_keyd(rest)?;
    let way = match code {
        72 => Some(Way::Up),
        75 => Some(Way::Left),
        77 => Some(Way::Right),
        80 => Some(Way::Down),
        _ => None,
    };
    if let Some(way) = way.filter(|_| numbers_move && keys.is_empty()) {
        return Some(Action::Move(way));
    }
    keys.push(code);
    Some(Action::Keys(keys))
}

/// What keyd does now with this device.
fn from_keyd(id: &str) -> Option<Vec<(Button, Action)>> {
    let (vendor, product) = devices::numbers(id)?;
    let numbers_move = dirs::config_dir()
        .and_then(|c| std::fs::read_to_string(c.join("kaccessrc")).ok())
        .is_some_and(|t| t.lines().any(|l| l.trim().eq_ignore_ascii_case("MouseKeys=true")));
    let files = std::fs::read_dir("/etc/keyd").ok()?;
    files
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "conf"))
        .filter_map(|f| std::fs::read_to_string(f.path()).ok())
        .find_map(|text| read_keyd(&text, vendor, product, numbers_move))
        .filter(|b| !b.is_empty())
}

// ------------------------------------------------------------------ the rest

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    devices: Vec<Profile>,
}

fn file() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("miau-shell/controls.json")
}

struct Inner {
    app: gtk4::Application,
    state: SharedState,
    osd: Osd,
    profiles: RefCell<Vec<Profile>>,
    found: RefCell<Vec<Found>>,
    /// Where the next button is waited for.
    listening: RefCell<Option<String>>,
    full: Cell<bool>,
    saving: Cell<bool>,
    window: RefCell<Option<Rc<window::Window>>>,
}

#[derive(Clone)]
pub struct Controls(Rc<Inner>);

impl Controls {
    pub fn start(app: &gtk4::Application, state: &SharedState, osd: &Osd) -> Self {
        let saved: Saved = std::fs::read(file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        let me = Self(Rc::new(Inner {
            app: app.clone(),
            state: state.clone(),
            osd: osd.clone(),
            profiles: RefCell::new(saved.devices),
            found: RefCell::default(),
            listening: RefCell::default(),
            full: Cell::default(),
            saving: Cell::default(),
            window: RefCell::default(),
        }));
        {
            let me = me.clone();
            engine::hear(move |heard| me.hear(heard));
        }
        me.tell_engine();
        {
            let me = me.clone();
            state.borrow_mut().on_windows_change.push(Rc::new(move || {
                let full = me.0.state.borrow().open_windows.iter().any(|w| w.active && w.fullscreen);
                if me.0.full.replace(full) != full {
                    me.tell_engine();
                }
            }));
        }
        me
    }

    fn tell_engine(&self) {
        let i = &self.0;
        engine::want(Wanted {
            profiles: i.profiles.borrow().iter().filter(|p| p.on && !p.binds.is_empty()).cloned().collect(),
            listening: i.listening.borrow().clone(),
            watching: i.window.borrow().is_some(),
            full: i.full.get(),
        });
    }

    fn hear(&self, heard: Heard) {
        let window = self.0.window.borrow().clone();
        match heard {
            Heard::Found(found) => {
                self.0.found.replace(found);
                if let Some(w) = window {
                    w.fill();
                }
            }
            Heard::Pressed(id, button, down) => {
                if let Some(w) = window {
                    w.pressed(&id, button, down);
                }
            }
            Heard::Learned(id, button) => {
                self.listen(None);
                if let Some(w) = window {
                    w.learned(&id, button);
                }
            }
            Heard::Do(action) => self.act(action),
            Heard::Resting(id, resting) => {
                let name = self.0.profiles.borrow().iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default();
                let text = if resting { "normal otra vez" } else { "con tus botones" };
                self.0.osd.message("input-gaming-symbolic", &format!("{name}: {text}"));
            }
        }
    }

    fn act(&self, action: Action) {
        match action {
            Action::Shell(name) => self.0.app.activate_action("panel", Some(&name.to_variant())),
            Action::App(id) => {
                let app = self.0.state.borrow().app_by_id(&id).cloned();
                if let Some(app) = app {
                    app.launch();
                }
            }
            _ => {}
        }
    }

    fn listen(&self, id: Option<String>) {
        self.0.listening.replace(id);
        self.tell_engine();
    }

    fn profile(&self, id: &str) -> Option<Profile> {
        let kept = self.0.profiles.borrow().iter().find(|p| p.id == id).cloned();
        kept.or_else(|| self.0.found.borrow().iter().find(|f| f.id == id).map(Profile::of))
    }

    fn change(&self, id: &str, how: impl FnOnce(&mut Profile)) {
        let Some(mut profile) = self.profile(id) else { return };
        how(&mut profile);
        {
            let mut all = self.0.profiles.borrow_mut();
            match all.iter_mut().find(|p| p.id == id) {
                Some(p) => *p = profile,
                None => all.push(profile),
            }
        }
        self.tell_engine();
        self.save_soon();
    }

    fn forget(&self, id: &str) {
        self.0.profiles.borrow_mut().retain(|p| p.id != id);
        self.tell_engine();
        self.save_soon();
    }

    /// The sliders change it many times.
    fn save_soon(&self) {
        if self.0.saving.replace(true) {
            return;
        }
        let me = self.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
            me.0.saving.set(false);
            me.save();
        });
    }

    /// First beside it: with the disk full the old one stays.
    fn save(&self) {
        let (file, new) = (file(), file().with_extension("json.new"));
        let _ = file.parent().map(std::fs::create_dir_all);
        let saved = Saved { devices: self.0.profiles.borrow().clone() };
        let Ok(text) = serde_json::to_string_pretty(&saved) else { return };
        if std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &file)).is_err() {
            let _ = std::fs::remove_file(new);
        }
    }

    /// `near` is something the device has in its number, like its Bluetooth address.
    pub fn open(&self, near: Option<String>) {
        let open = self.0.window.borrow().clone();
        let w = open.unwrap_or_else(|| {
            let w = window::Window::build(self);
            self.0.window.replace(Some(w.clone()));
            self.tell_engine();
            w
        });
        if let Some(near) = near {
            w.show_device(near.to_lowercase());
        }
        w.present();
    }

    fn closed(&self) {
        self.0.window.replace(None);
        self.0.found.borrow_mut().clear();
        self.listen(None);
        crate::state::trim_heap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_keyd_did() {
        let text = "[ids]\n32c2:6621\n\n[main]\n\nw = kp8\nq = leftmouse\n1 = C-A-M-1\n= = -\nspace = overload(nav, space)\n[nav]\na = b\n";
        let binds = read_keyd(text, 0x32c2, 0x6621, true).unwrap();
        assert_eq!(
            binds,
            [
                (key(17), Action::Move(Way::Up)),
                (key(16), Action::Keys(vec![codes::LEFT])),
                (key(2), Action::Keys(vec![CTRL, ALT, META, 2])),
                (key(13), Action::Keys(vec![12])),
            ]
        );
        assert_eq!(read_keyd(text, 0x32c2, 0x6621, false).unwrap()[0].1, Action::Keys(vec![72]));
        assert!(read_keyd(text, 1, 2, true).is_none());
    }

    #[test]
    fn it_is_kept_and_read_again() {
        let mut p = Profile { id: "x".into(), ..Default::default() };
        for preset in [Preset::Wasd, Preset::PadMouse, Preset::Remote] {
            for (button, does) in preset.binds() {
                p.put(button, does);
            }
        }
        p.put(key(16), Action::App("a.desktop".into()));
        assert_eq!(p.does(key(16)), Some(&Action::App("a.desktop".into())));
        let text = serde_json::to_string(&Saved { devices: vec![p.clone()] }).unwrap();
        let again: Saved = serde_json::from_str(&text).unwrap();
        assert_eq!(again.devices, [p]);
    }

    #[test]
    fn a_ready_made_use_does_not_say_a_button_twice() {
        for preset in [Preset::Wasd, Preset::Media, Preset::PadMouse, Preset::PadArrows, Preset::Remote, Preset::RemoteMouse] {
            let binds = preset.binds();
            for (n, (button, _)) in binds.iter().enumerate() {
                assert!(binds[..n].iter().all(|(b, _)| b != button), "{preset:?} {button:?}");
            }
        }
    }
}
