//! The thread that takes the devices, and what comes out of it: a keyboard and a mouse of ours. It sleeps until
//! something is pressed; only what is held (the pointer, the wheel) makes it work on its own.

use super::codes::{self, Button};
use super::devices::{self, Axes, Found, Kind};
use super::{Action, Profile};
use gtk4::glib;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_ulong, CString};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const OUR_NAME: &str = "miau-shell";

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;
const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const REL_WHEEL_FINE: u16 = 11;
const REL_HWHEEL_FINE: u16 = 12;
/// What one notch is in the fine axes.
const NOTCH: f32 = 120.0;

/// Between two steps of the pointer.
const STEP: Duration = Duration::from_millis(8);
/// How long a key takes to move the pointer at its full speed, and where it starts.
const RAMP: f32 = 0.45;
const START: f32 = 0.3;
const SLOW: f32 = 0.3;
/// The first notch comes at once; the next ones, if it is still held.
const WHEEL_WAIT: f32 = 0.22;
/// A stick at rest is never quite in the middle.
const DEAD: f32 = 0.16;

const NON_BLOCKING: i32 = 0o4000;
const CLOSE_ON_EXEC: i32 = 0o2000000;
const BUSY: i32 = 16;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct InputEvent {
    seconds: i64,
    micros: i64,
    kind: u16,
    code: u16,
    value: i32,
}

const EVENT: usize = std::mem::size_of::<InputEvent>();

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Range {
    value: i32,
    least: i32,
    most: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

#[repr(C)]
struct Setup {
    bus: u16,
    vendor: u16,
    product: u16,
    version: u16,
    name: [u8; 80],
    effects: u32,
}

extern "C" {
    fn poll(fds: *mut PollFd, count: c_ulong, timeout: i32) -> i32;
    fn ioctl(fd: i32, request: c_ulong, ...) -> i32;
    fn inotify_init1(flags: i32) -> i32;
    fn inotify_add_watch(fd: i32, path: *const std::ffi::c_char, mask: u32) -> i32;
}

// ------------------------------------------------------- what is wanted and heard

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wanted {
    /// Only the ones that are on.
    pub profiles: Vec<Profile>,
    /// The next button of this one is for the window, and does nothing else.
    pub listening: Option<String>,
    /// The window is open: it wants to know what there is, and what is pressed.
    pub watching: bool,
    /// Something takes the whole screen.
    pub full: bool,
}

impl Wanted {
    fn nothing(&self) -> bool {
        self.profiles.is_empty() && self.listening.is_none() && !self.watching
    }
}

#[derive(Clone, Debug)]
pub enum Heard {
    Found(Vec<Found>),
    Pressed(String, Button, bool),
    Learned(String, Button),
    Do(Action),
    Resting(String, bool),
}

static WANTED: Mutex<Option<Wanted>> = Mutex::new(None);
static WAKE: OnceLock<UnixStream> = OnceLock::new();

type Listener = Rc<dyn Fn(Heard)>;

thread_local! {
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

pub fn hear(run: impl Fn(Heard) + 'static) {
    LISTENER.with_borrow_mut(|l| *l = Some(Rc::new(run)));
}

/// The thread only exists since the first time there is something to do.
pub fn want(wanted: Wanted) {
    if WAKE.get().is_none() {
        if wanted.nothing() {
            return;
        }
        let Ok((ours, its)) = UnixStream::pair() else { return };
        let _ = (ours.set_nonblocking(true), its.set_nonblocking(true));
        let _ = WAKE.set(ours);
        let _ = std::thread::Builder::new().name("controles".into()).spawn(move || Engine::default().run(its));
    }
    *WANTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(wanted);
    if let Some(mut wake) = WAKE.get() {
        let _ = wake.write(&[1]);
    }
}

fn tell(heard: Heard) {
    glib::MainContext::default().invoke(move || {
        if let Some(l) = LISTENER.with_borrow(|l| l.clone()) {
            l(heard);
        }
    });
}

// ------------------------------------------------------- what comes out

#[derive(Clone, Copy, Debug, PartialEq)]
enum Out {
    Key(u16, bool),
    Rel(u16, i32),
}

/// A device that we invent.
struct Virtual(File);

impl Virtual {
    fn new(name: &str, keys: impl Iterator<Item = u16>, rels: &[u16]) -> std::io::Result<Self> {
        let file = OpenOptions::new().write(true).custom_flags(NON_BLOCKING).open("/dev/uinput")?;
        let fd = file.as_raw_fd();
        let mut setup = Setup { bus: 6, vendor: 0x4d49, product: 0x4155, version: 1, name: [0; 80], effects: 0 };
        setup.name[..name.len()].copy_from_slice(name.as_bytes());
        // Safety: the numbers are those of <linux/uinput.h>, and `setup` has the shape it asks for
        let made = unsafe {
            ioctl(fd, 0x4004_5564, EV_KEY as i32);
            for key in keys {
                ioctl(fd, 0x4004_5565, key as i32);
            }
            if !rels.is_empty() {
                ioctl(fd, 0x4004_5564, EV_REL as i32);
            }
            for rel in rels {
                ioctl(fd, 0x4004_5566, *rel as i32);
            }
            ioctl(fd, 0x405c_5503, &setup) == 0 && ioctl(fd, 0x5501) == 0
        };
        if made { Ok(Self(file)) } else { Err(std::io::Error::last_os_error()) }
    }

    fn write(&mut self, list: &[(u16, u16, i32)]) {
        let mut bytes = Vec::with_capacity((list.len() + 1) * EVENT);
        for (kind, code, value) in list.iter().chain([&(EV_SYN, 0, 0)]) {
            // The time is put by the kernel
            bytes.extend_from_slice(&[0; 16]);
            bytes.extend_from_slice(&kind.to_ne_bytes());
            bytes.extend_from_slice(&code.to_ne_bytes());
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        let _ = self.0.write_all(&bytes);
    }
}

struct Outputs {
    keyboard: Virtual,
    mouse: Virtual,
    /// How many buttons are holding each key.
    held: HashMap<u16, u32>,
}

impl Outputs {
    fn new() -> std::io::Result<Self> {
        let keyboard = Virtual::new(&format!("{OUR_NAME} teclado"), (1..0x2c0).filter(|c| codes::is_key(*c)), &[])?;
        let rels = [REL_X, REL_Y, REL_WHEEL, REL_HWHEEL, REL_WHEEL_FINE, REL_HWHEEL_FINE];
        let mouse = Virtual::new(&format!("{OUR_NAME} mouse"), codes::LEFT..codes::LEFT + 8, &rels)?;
        Ok(Self { keyboard, mouse, held: HashMap::new() })
    }

    fn put(&mut self, out: &[Out]) {
        let (mut keys, mut mouse) = (Vec::new(), Vec::new());
        for o in out {
            match *o {
                Out::Key(code, down) => {
                    let count = self.held.entry(code).or_default();
                    let before = *count;
                    *count = if down { before + 1 } else { before.saturating_sub(1) };
                    if (before == 0) == (*count == 0) {
                        continue;
                    }
                    if codes::is_mouse(code) {
                        mouse.push((EV_KEY, code, down as i32));
                    } else if codes::is_key(code) {
                        // Each one apart: what listens to combinations looks at the order
                        keys.push((EV_KEY, code, down as i32));
                    }
                }
                Out::Rel(code, value) => mouse.push((EV_REL, code, value)),
            }
        }
        for k in keys {
            self.keyboard.write(&[k]);
        }
        if !mouse.is_empty() {
            self.mouse.write(&mouse);
        }
    }
}

// ------------------------------------------------------- what each button does

#[derive(Clone, Debug)]
struct Down {
    does: Action,
    /// From 0 to 1: how far the stick is.
    strength: f32,
    /// A stick already says how fast; a key gets faster.
    analog: bool,
    since: f32,
}

/// What is pressed in one device, and what comes of it.
#[derive(Debug, Default)]
struct Brain {
    held: HashMap<Button, Down>,
    /// What does not make a whole step yet.
    left: [f32; 4],
    /// Of the fine wheel, towards the next whole notch.
    notches: [f32; 2],
}

impl Brain {
    /// `None`: the button has no use of its own, and nothing else has to be done with it.
    fn press(&mut self, button: Button, strength: f32, does: Option<Action>, out: &mut Vec<Out>) {
        if let Some(d) = self.held.get_mut(&button) {
            d.strength = strength;
            return;
        }
        let Some(does) = does else { return };
        match &does {
            Action::Keys(keys) => out.extend(keys.iter().map(|k| Out::Key(*k, true))),
            Action::Wheel(way) if button.side == 0 => {
                let (x, y) = way.vector();
                self.roll(x * NOTCH, -y * NOTCH, out);
            }
            _ => {}
        }
        self.held.insert(button, Down { does, strength, analog: button.side != 0, since: 0.0 });
    }

    fn release(&mut self, button: Button, out: &mut Vec<Out>) {
        if let Some(Action::Keys(keys)) = self.held.remove(&button).map(|d| d.does) {
            out.extend(keys.iter().rev().map(|k| Out::Key(*k, false)));
        }
        if !self.moving() {
            self.left = [0.0; 4];
        }
    }

    fn release_all(&mut self, out: &mut Vec<Out>) {
        for button in self.held.keys().copied().collect::<Vec<_>>() {
            self.release(button, out);
        }
    }

    fn moving(&self) -> bool {
        self.held.values().any(|d| matches!(d.does, Action::Move(_) | Action::Wheel(_)))
    }

    /// The wheel, to the right and up.
    fn roll(&mut self, x: f32, y: f32, out: &mut Vec<Out>) {
        for (n, (amount, fine, whole)) in [(x, REL_HWHEEL_FINE, REL_HWHEEL), (y, REL_WHEEL_FINE, REL_WHEEL)].into_iter().enumerate() {
            let step = take(&mut self.left[2 + n], amount);
            if step == 0 {
                continue;
            }
            out.push(Out::Rel(fine, step));
            self.notches[n] += step as f32;
            let notches = (self.notches[n] / NOTCH).trunc();
            if notches != 0.0 {
                self.notches[n] -= notches * NOTCH;
                out.push(Out::Rel(whole, notches as i32));
            }
        }
    }

    /// `past` seconds later.
    fn step(&mut self, past: f32, speed: f32, wheel: f32, out: &mut Vec<Out>) {
        let slow = if self.held.values().any(|d| d.does == Action::Slow) { SLOW } else { 1.0 };
        let (mut going, mut rolling) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
        for d in self.held.values_mut() {
            d.since += past;
            let force = if d.analog { d.strength.powf(1.7) } else { 1.0 };
            match d.does {
                Action::Move(way) => {
                    let ramp = if d.analog { 1.0 } else { (START + (1.0 - START) * d.since / RAMP).min(1.0) };
                    let (x, y) = way.vector();
                    going = (going.0 + x * force * ramp, going.1 + y * force * ramp);
                }
                Action::Wheel(way) if d.analog || d.since > WHEEL_WAIT => {
                    let (x, y) = way.vector();
                    rolling = (rolling.0 + x * force, rolling.1 - y * force);
                }
                _ => {}
            }
        }
        // Diagonally it is not faster
        let long = going.0.hypot(going.1).max(1.0);
        let by = speed * slow * past / long;
        for (n, (amount, axis)) in [(going.0 * by, REL_X), (going.1 * by, REL_Y)].into_iter().enumerate() {
            let step = take(&mut self.left[n], amount);
            if step != 0 {
                out.push(Out::Rel(axis, step));
            }
        }
        let by = wheel * NOTCH * slow * past;
        self.roll(rolling.0 * by, rolling.1 * by, out);
    }
}

/// The whole part goes; the rest waits.
fn take(left: &mut f32, amount: f32) -> i32 {
    *left += amount;
    let whole = left.trunc();
    *left -= whole;
    whole as i32
}

/// How far an axis is towards each side, from 0 to 1.
fn reach(value: i32, r: &Range, both_ways: bool) -> (f32, f32) {
    if r.most <= r.least {
        return (0.0, 0.0);
    }
    let at = (value - r.least) as f32 / (r.most - r.least) as f32;
    let live = |v: f32| ((v - DEAD) / (1.0 - DEAD)).clamp(0.0, 1.0);
    if both_ways {
        let at = at * 2.0 - 1.0;
        (live(-at), live(at))
    } else {
        (0.0, live(at))
    }
}

// ------------------------------------------------------- the devices

struct Part {
    file: File,
    axes: Axes,
    ranges: HashMap<u16, Range>,
    grabbed: bool,
}

impl Part {
    fn open(event: &str, axes: Axes) -> std::io::Result<Self> {
        let file = OpenOptions::new().read(true).custom_flags(NON_BLOCKING).open(format!("/dev/input/{event}"))?;
        let ranges = axes.list().map(|axis| {
            let mut r = Range::default();
            // EVIOCGABS. Safety: the kernel writes a `Range` there, or nothing
            unsafe { ioctl(file.as_raw_fd(), 0x8018_4540 | axis as c_ulong, &mut r) };
            (axis, r)
        });
        Ok(Self { axes, ranges: ranges.collect(), file, grabbed: false })
    }

    /// While a key is down it cannot be taken: whoever saw it go down would never see it go up.
    fn at_rest(&self) -> bool {
        let mut keys = [0u8; 96];
        // EVIOCGKEY. Safety: it writes at most what it is told
        unsafe { ioctl(self.file.as_raw_fd(), 0x8000_4518 | (keys.len() as c_ulong) << 16, keys.as_mut_ptr()) };
        keys.iter().all(|b| *b == 0)
    }

    /// `false`: another program has it.
    fn grab(&mut self, on: bool) -> bool {
        if self.grabbed == on || (on && !self.at_rest()) {
            return true;
        }
        // EVIOCGRAB. Safety: it only takes a number
        let done = unsafe { ioctl(self.file.as_raw_fd(), 0x4004_4590, on as i32) } == 0;
        if done {
            self.grabbed = on;
        }
        done || std::io::Error::last_os_error().raw_os_error() != Some(BUSY)
    }
}

struct Live {
    found: Found,
    parts: Vec<Part>,
    brain: Brain,
    /// By the user, with the button for it.
    resting: bool,
    /// Which sides of the axes are pushed, for what only knows yes and no.
    pushed: HashMap<Button, bool>,
}

impl Live {
    fn open(found: Found) -> Self {
        let parts = found.nodes.iter().filter_map(|n| Part::open(&n.event, n.axes).ok()).collect();
        Self { found, parts, brain: Brain::default(), resting: false, pushed: HashMap::new() }
    }
}

#[derive(Default)]
struct Engine {
    wanted: Wanted,
    live: Vec<Live>,
    outputs: Option<Outputs>,
    /// Tells when devices come and go.
    changes: Option<File>,
    told: Vec<Found>,
}

impl Engine {
    fn run(mut self, mut wake: UnixStream) {
        let mut stepped = Instant::now();
        loop {
            let moving = self.live.iter().any(|l| l.brain.moving());
            // Someone may let go of what was taken
            let waiting = self.wanted.watching && self.live.iter().any(|l| l.found.taken);
            let mut fds = vec![PollFd { fd: wake.as_raw_fd(), events: 1, revents: 0 }];
            fds.push(PollFd { fd: self.changes.as_ref().map_or(-1, |f| f.as_raw_fd()), events: 1, revents: 0 });
            fds.extend(self.live.iter().flat_map(|l| &l.parts).map(|p| PollFd { fd: p.file.as_raw_fd(), events: 1, revents: 0 }));
            let timeout = if moving { STEP.as_millis() as i32 } else if waiting { 1500 } else { -1 };
            // Safety: it is as long as it says
            let ready = unsafe { poll(fds.as_mut_ptr(), fds.len() as c_ulong, timeout) };
            if ready < 0 {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            let mut out = Vec::new();
            let mut scan = false;
            let mut bytes = [0u8; EVENT * 64];
            if fds[1].revents != 0 {
                while self.changes.as_mut().is_some_and(|f| f.read(&mut bytes).is_ok_and(|n| n > 0)) {}
                scan = true;
            }
            let mut pressed = false;
            let mut n = 2;
            for l in 0..self.live.len() {
                for p in 0..self.live[l].parts.len() {
                    let what = fds[n].revents;
                    n += 1;
                    if what == 0 {
                        continue;
                    }
                    match self.live[l].parts[p].file.read(&mut bytes) {
                        Ok(read) if read > 0 => {
                            for raw in bytes[..read].chunks_exact(EVENT) {
                                // Safety: any bytes make an event
                                let e: InputEvent = unsafe { std::ptr::read_unaligned(raw.as_ptr().cast()) };
                                pressed |= e.kind == EV_KEY;
                                self.event(l, p, e, &mut out);
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                        _ => scan = true,
                    }
                }
            }
            let now = Instant::now();
            if moving {
                let past = (now - stepped).as_secs_f32().min(0.05);
                for l in &mut self.live {
                    let (speed, wheel) = self.wanted.profiles.iter().find(|p| p.id == l.found.id).map_or((900, 12), |p| (p.speed, p.wheel));
                    if l.brain.moving() {
                        l.brain.step(past, speed as f32, wheel as f32, &mut out);
                    }
                }
            }
            stepped = now;
            self.put(&out);
            if fds[0].revents != 0 {
                while wake.read(&mut bytes).is_ok_and(|n| n > 0) {}
                let wanted = WANTED.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(wanted) = wanted {
                    // The window that has just opened knows nothing yet
                    if wanted.watching && !self.wanted.watching {
                        self.told.clear();
                    }
                    self.wanted = wanted;
                    scan = true;
                }
            }
            if scan {
                self.scan();
            }
            let look = scan || (ready == 0 && !moving);
            if look || pressed {
                self.take(look);
            }
        }
    }

    fn put(&mut self, out: &[Out]) {
        if let Some(o) = self.outputs.as_mut().filter(|_| !out.is_empty()) {
            o.put(out);
        }
    }

    /// What there is now, against what there was.
    fn scan(&mut self) {
        if self.wanted.nothing() {
            self.live.clear();
            self.outputs = None;
            self.changes = None;
            return;
        }
        if self.changes.is_none() {
            self.changes = watch_devices();
        }
        let found = devices::find();
        let mut out = Vec::new();
        let w = &self.wanted;
        self.live.retain_mut(|l| {
            let id = &l.found.id;
            let useful = w.watching || w.listening.as_ref() == Some(id) || w.profiles.iter().any(|p| p.id == *id);
            // The same number may be another device, that came where this one was
            let same = found.iter().any(|f| f.id == *id && f.nodes == l.found.nodes) && l.parts.iter().all(|p| alive(&p.file));
            if !useful || !same {
                l.brain.release_all(&mut out);
            }
            useful && same
        });
        self.put(&out);
        for f in found {
            let useful = self.wanted.watching || self.wanted.profiles.iter().any(|p| p.id == f.id);
            if useful && !self.live.iter().any(|l| l.found.id == f.id) {
                let l = Live::open(f);
                // Its permissions come a moment later, and that is another change
                if l.parts.len() == l.found.nodes.len() {
                    self.live.push(l);
                }
            }
        }
        if self.wanted.profiles.is_empty() {
            self.outputs = None;
        } else if self.outputs.is_none() {
            self.outputs = Outputs::new().map_err(|e| eprintln!("controles: no se puede usar /dev/uinput: {e}")).ok();
        }
    }

    /// Takes the ones that have to be taken, and leaves the rest. `look`: also finds out which of these others have.
    fn take(&mut self, look: bool) {
        let mut out = Vec::new();
        for l in &mut self.live {
            let id = &l.found.id;
            let listening = self.wanted.listening.as_ref() == Some(id);
            let profile = self.wanted.profiles.iter().find(|p| p.id == *id);
            if profile.is_none() {
                l.resting = false;
            }
            // Without where to write, the device would be lost
            let used = profile.is_some_and(|p| self.outputs.is_some() && !(p.kind == Kind::Pad && (l.resting || (p.yields && self.wanted.full))));
            let want = listening || used;
            let had = l.parts.iter().any(|p| p.grabbed);
            let mut free = true;
            for p in &mut l.parts {
                free &= p.grab(want);
            }
            if !want || !free {
                // What is left half taken helps nobody
                l.parts.iter_mut().for_each(|p| _ = p.grab(false));
                if had {
                    l.brain.release_all(&mut out);
                    // From here on nobody says when they go up
                    for (button, _) in l.pushed.drain().filter(|(_, down)| *down && self.wanted.watching) {
                        tell(Heard::Pressed(l.found.id.clone(), button, false));
                    }
                }
            }
            if want {
                l.found.taken = !free;
            } else if self.wanted.watching && look {
                // Is it free? It is known by asking for it
                l.found.taken = l.parts.iter_mut().any(|p| !p.grab(true));
                l.parts.iter_mut().for_each(|p| _ = p.grab(false));
            }
        }
        self.put(&out);
        if self.wanted.watching {
            let now: Vec<Found> = self.live.iter().map(|l| l.found.clone()).collect();
            if now != self.told || now.is_empty() {
                self.told = now.clone();
                tell(Heard::Found(now));
            }
        }
    }

    fn event(&mut self, live: usize, part: usize, e: InputEvent, out: &mut Vec<Out>) {
        let taken = self.live[live].parts[part].grabbed;
        match e.kind {
            // 2 is the repetition, that the desktop does by itself
            EV_KEY if e.value != 2 => {
                self.button(live, taken, devices::same_key(e.code), if e.value == 1 { 1.0 } else { 0.0 }, out);
            }
            // SYN_DROPPED: some of what was pressed has been lost
            EV_SYN if e.code == 3 => {
                self.live[live].brain.release_all(out);
                self.live[live].pushed.clear();
            }
            EV_REL if taken => out.push(Out::Rel(e.code, e.value)),
            EV_ABS => {
                let p = &self.live[live].parts[part];
                let (Some((axis, both)), Some(range)) = (p.axes.means(e.code), p.ranges.get(&e.code)) else { return };
                let (less, more) = reach(e.value, range, both);
                if both {
                    self.button(live, taken, Button::axis(axis, -1), less, out);
                }
                self.button(live, taken, Button::axis(axis, 1), more, out);
            }
            _ => {}
        }
    }

    fn button(&mut self, live: usize, taken: bool, button: Button, strength: f32, out: &mut Vec<Out>) {
        let l = &mut self.live[live];
        let id = &l.found.id;
        // It lets go later than it catches, not to tremble in between
        let before = l.pushed.get(&button).copied().unwrap_or(false);
        let down = strength > if before { 0.3 } else { 0.5 };
        let changed = down != before;
        if changed {
            l.pushed.insert(button, down);
            if self.wanted.watching {
                tell(Heard::Pressed(id.clone(), button, down));
            }
        }
        if self.wanted.listening.as_ref() == Some(id) {
            if changed && down && taken {
                self.wanted.listening = None;
                tell(Heard::Learned(id.clone(), button));
            }
            return;
        }
        let Some(profile) = self.wanted.profiles.iter().find(|p| p.id == *id) else { return };
        let does = profile.does(button);
        if does == Some(&Action::Rest) {
            if changed && down {
                l.resting = !l.resting;
                l.brain.release_all(out);
                tell(Heard::Resting(id.clone(), l.resting));
            }
            return;
        }
        if !taken {
            return;
        }
        let normal = l.resting || (profile.yields && self.wanted.full);
        let does = match does.filter(|_| !normal) {
            Some(a) => a.clone(),
            None if button.side == 0 && (profile.others || normal) => Action::Keys(vec![button.code]),
            None => Action::Nothing,
        };
        // The pointer and the wheel start with the least push
        let smooth = matches!(does, Action::Move(_) | Action::Wheel(_)) && button.side != 0;
        let on = if smooth { strength > 0.0 } else { down };
        if on {
            let fresh = !l.brain.held.contains_key(&button);
            if fresh && matches!(does, Action::Shell(_) | Action::App(_)) {
                tell(Heard::Do(does.clone()));
            }
            l.brain.press(button, strength, Some(does), out);
        } else {
            l.brain.release(button, out);
        }
    }
}

fn alive(file: &File) -> bool {
    let mut fd = PollFd { fd: file.as_raw_fd(), events: 0, revents: 0 };
    // Safety: it is one
    unsafe { poll(&mut fd, 1, 0) };
    fd.revents == 0
}

fn watch_devices() -> Option<File> {
    const CREATED: u32 = 0x100;
    const DELETED: u32 = 0x200;
    const PERMISSIONS: u32 = 0x4;
    let path = CString::new("/dev/input").ok()?;
    // Safety: the file is ours from here on
    unsafe {
        let fd = inotify_init1(NON_BLOCKING | CLOSE_ON_EXEC);
        if fd < 0 {
            return None;
        }
        let file = File::from_raw_fd(fd);
        (inotify_add_watch(fd, path.as_ptr(), CREATED | DELETED | PERMISSIONS) >= 0).then_some(file)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Way;
    use super::*;

    const W: Button = Button::key(17);
    const D: Button = Button::key(32);

    fn total(out: &[Out], axis: u16) -> i32 {
        out.iter().map(|o| if let Out::Rel(a, v) = o { if *a == axis { *v } else { 0 } } else { 0 }).sum()
    }

    #[test]
    fn the_shapes_of_the_kernel() {
        assert_eq!((EVENT, std::mem::size_of::<Setup>(), std::mem::size_of::<Range>()), (24, 92, 24));
    }

    #[test]
    fn a_key_moves_the_pointer() {
        let mut b = Brain::default();
        let mut out = Vec::new();
        b.press(W, 1.0, Some(Action::Move(Way::Up)), &mut out);
        assert!(b.moving() && out.is_empty());
        for _ in 0..125 {
            b.step(0.008, 900.0, 12.0, &mut out);
        }
        // A second, less what it takes to get going
        let up = -total(&out, REL_Y);
        assert!((700..=900).contains(&up), "{up}");
        assert_eq!(total(&out, REL_X), 0);
        // Diagonally, as fast
        let mut out = Vec::new();
        b.press(D, 1.0, Some(Action::Move(Way::Right)), &mut out);
        b.held.values_mut().for_each(|d| d.since = 9.0);
        for _ in 0..125 {
            b.step(0.008, 900.0, 12.0, &mut out);
        }
        let long = (total(&out, REL_X) as f32).hypot(total(&out, REL_Y) as f32);
        assert!((890.0..=905.0).contains(&long), "{long}");
        b.release(W, &mut out);
        b.release(D, &mut out);
        assert!(!b.moving());
    }

    #[test]
    fn a_touch_of_the_wheel_is_one_notch() {
        let mut b = Brain::default();
        let mut out = Vec::new();
        b.press(W, 1.0, Some(Action::Wheel(Way::Up)), &mut out);
        b.step(0.1, 900.0, 12.0, &mut out);
        assert_eq!(out, [Out::Rel(REL_WHEEL_FINE, 120), Out::Rel(REL_WHEEL, 1)]);
        out.clear();
        for _ in 0..125 {
            b.step(0.008, 900.0, 12.0, &mut out);
        }
        assert!((9..=12).contains(&total(&out, REL_WHEEL)), "{}", total(&out, REL_WHEEL));
    }

    #[test]
    fn combinations_open_and_close_in_order() {
        let mut b = Brain::default();
        let mut out = Vec::new();
        b.press(W, 1.0, Some(Action::Keys(vec![29, 46])), &mut out);
        // Again while it is down, as sticks do
        b.press(W, 0.9, Some(Action::Keys(vec![29, 46])), &mut out);
        b.release(W, &mut out);
        assert_eq!(out, [Out::Key(29, true), Out::Key(46, true), Out::Key(46, false), Out::Key(29, false)]);
        b.release(W, &mut out);
        assert_eq!(out.len(), 4);
    }

    #[test]
    fn sticks_and_triggers() {
        let stick = Range { least: -32768, most: 32767, ..Default::default() };
        assert_eq!(reach(1500, &stick, true), (0.0, 0.0));
        assert_eq!(reach(-32768, &stick, true), (1.0, 0.0));
        let trigger = Range { least: 0, most: 1023, ..Default::default() };
        assert_eq!(reach(0, &trigger, false), (0.0, 0.0));
        assert_eq!(reach(1023, &trigger, false), (0.0, 1.0));
        assert_eq!(reach(5, &Range::default(), true), (0.0, 0.0));
    }
}
