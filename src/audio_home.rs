//! Where each program sounds, and listens, when devices come and go.
//!
//! PipeWire writes down the output of a program with the number of the device, and a device that is connected
//! again has another number: the program stays wherever it fell. Here they are remembered by name. When a device
//! goes, its programs go to the spare one that the user has chosen; when it comes back, so do they.
//!
//! `step` decides, looking only at what there is; the rest is asking `pactl` and doing what `step` says.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// When a device comes or goes PipeWire also moves things: for this long, what moves was not the user.
const CALM: Duration = Duration::from_secs(3);
/// What takes an order of ours to be seen.
const ECHO: Duration = Duration::from_millis(1500);
/// Some programs refuse to be moved.
const TRIES: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Out,
    In,
}

/// What is kept between sessions. Devices go by name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Memory {
    /// The one the user wants for everything.
    main: String,
    /// Where to go when another one is missing. Empty: wherever PipeWire says.
    spare: String,
    /// The one of each program that does not follow `main`.
    apps: BTreeMap<String, String>,
    /// The one that is taking the place of `main`, until it comes back.
    standing_in: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    output: Memory,
    input: Memory,
    /// How to call the devices that are not connected.
    names: BTreeMap<String, String>,
    /// Players stop when their output disappears.
    pauses: bool,
}

#[derive(Clone, Debug, Default)]
struct Device {
    name: String,
    label: String,
    /// It may be there with nothing plugged into it.
    ready: bool,
    /// The ones that programs invent last as long as the program.
    real: bool,
}

#[derive(Clone, Debug, Default)]
struct Stream {
    id: u32,
    key: String,
    /// Empty when it is on none.
    device: String,
    /// The program itself asked for this device.
    asked: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct Seen {
    devices: Vec<Device>,
    usual: String,
    streams: Vec<Stream>,
}

#[derive(Clone, Debug, PartialEq)]
enum Order {
    Usual(String),
    Move(u32, String),
}

#[derive(Debug)]
struct Live {
    want: Option<String>,
    device: String,
    /// Where we have just sent it.
    sent: Option<String>,
    tries: u8,
    quiet: Option<Instant>,
}

#[derive(Debug, Default)]
struct Keeper {
    memory: Memory,
    live: HashMap<u32, Live>,
    ready: Vec<String>,
    usual: String,
    calm_at: Option<Instant>,
    usual_tries: u8,
    pending: Vec<Order>,
    /// Which program is each stream.
    keys: BTreeMap<u32, String>,
}

impl Keeper {
    fn step(&mut self, now: Instant, seen: &Seen) -> Vec<Order> {
        let mut ready: Vec<String> = seen.devices.iter().filter(|d| d.ready).map(|d| d.name.clone()).collect();
        ready.sort();
        if ready.is_empty() {
            // PipeWire is starting, or there is nothing to decide
            return Vec::new();
        }
        let is_ready = |name: &str| ready.iter().any(|r| r == name);
        let is_real = |name: &str| seen.devices.iter().any(|d| d.real && d.name == name);
        let first = self.ready.is_empty();
        if ready != self.ready {
            self.usual_tries = 0;
            self.live.values_mut().for_each(|l| l.tries = 0);
        }
        let came_back = |name: &str| !first && is_ready(name) && !self.ready.iter().any(|r| r == name);
        if !first && (ready != self.ready || seen.usual != self.usual) {
            self.calm_at = Some(now + CALM);
        }
        let calm = self.calm_at.is_none_or(|at| now >= at);
        let mut orders = std::mem::take(&mut self.pending);

        // The one for everything
        let m = &mut self.memory;
        let usual = seen.usual.as_str();
        if m.main.is_empty() && is_real(usual) {
            m.main = usual.to_string();
        }
        let mut change_usual = None;
        if is_ready(&m.main) {
            if usual == m.main {
                m.standing_in.clear();
            } else if came_back(&m.main) || (!m.standing_in.is_empty() && m.standing_in == usual) {
                m.standing_in = usual.to_string();
                change_usual = Some(m.main.clone());
            } else if is_real(usual) && is_ready(usual) {
                // Chosen in another program
                m.main = usual.to_string();
                m.standing_in.clear();
            }
        } else if is_ready(&m.spare) && usual != m.spare && (is_real(usual) || usual.is_empty()) {
            if m.standing_in == m.spare && calm && is_ready(usual) {
                // It was already on the spare one: somebody has chosen
                m.main = usual.to_string();
                m.standing_in.clear();
            } else {
                m.standing_in = m.spare.clone();
                change_usual = Some(m.spare.clone());
            }
        }
        if let Some(to) = change_usual.filter(|_| self.usual_tries < TRIES) {
            self.usual_tries += 1;
            orders.push(Order::Usual(to));
        }

        // Each program
        self.keys = seen.streams.iter().map(|s| (s.id, s.key.clone())).collect();
        self.live.retain(|id, _| seen.streams.iter().any(|s| s.id == *id));
        for s in &seen.streams {
            let learns = s.asked.is_none() && !s.key.is_empty() && is_real(&s.device);
            let l = self.live.entry(s.id).or_insert_with(|| {
                let mut want = s.asked.clone().or_else(|| m.apps.get(&s.key).cloned());
                if want.is_none() && learns && is_ready(&s.device) && s.device != usual && s.device != m.standing_in {
                    // PipeWire remembered it from another time
                    want = Some(s.device.clone());
                    m.apps.insert(s.key.clone(), s.device.clone());
                }
                Live { want, device: s.device.clone(), sent: None, tries: 0, quiet: None }
            });
            if s.device != l.device {
                let by_hand = calm && l.sent.as_ref() != Some(&s.device) && l.quiet.is_none_or(|q| now >= q) && is_ready(&l.device) && is_ready(&s.device);
                if by_hand {
                    l.want = Some(s.device.clone());
                    if learns {
                        m.apps.insert(s.key.clone(), s.device.clone());
                    }
                }
                l.device = s.device.clone();
            }
            // The one of a program that is not there any more may have been for a while
            let known = m.apps.get(&s.key).filter(|d| s.asked.is_none() && is_ready(d));
            let to = match &l.want {
                Some(w) if is_ready(w) => w,
                Some(_) if known.is_some() => known.unwrap_or(&m.spare),
                Some(_) if is_ready(&m.spare) => &m.spare,
                _ => continue,
            };
            if *to != s.device && l.tries < TRIES {
                orders.push(Order::Move(s.id, to.clone()));
                l.tries += 1;
                l.quiet = Some(now + ECHO);
                l.sent = Some(to.clone());
            }
        }
        self.ready = ready;
        self.usual = seen.usual.clone();
        orders
    }

    /// `None`: the one for everything.
    fn choose_app(&mut self, id: u32, key: &str, device: Option<String>) {
        let quiet = Some(Instant::now() + ECHO);
        let l = self.live.entry(id).or_insert(Live { want: None, device: String::new(), sent: None, tries: 0, quiet });
        (l.tries, l.quiet) = (0, quiet);
        l.want = device.clone();
        match device {
            Some(d) if !key.is_empty() => {
                self.memory.apps.insert(key.to_string(), d);
            }
            Some(_) => {}
            None => {
                self.memory.apps.remove(key);
                l.sent = Some(self.usual.clone());
                self.pending.push(Order::Move(id, self.usual.clone()));
            }
        }
    }

    fn choose_main(&mut self, device: &str) {
        self.memory.standing_in = if device == self.usual { String::new() } else { self.usual.clone() };
        self.memory.main = device.to_string();
        self.usual_tries = 0;
    }
}

// ------------------------------------------------------------------- for the panel

#[derive(Default)]
struct Home {
    output: Keeper,
    input: Keeper,
    names: BTreeMap<String, String>,
    pauses: bool,
}

impl Home {
    fn side(&mut self, side: Side) -> &mut Keeper {
        match side {
            Side::Out => &mut self.output,
            Side::In => &mut self.input,
        }
    }

    fn saved(&self) -> Saved {
        Saved { output: self.output.memory.clone(), input: self.input.memory.clone(), names: self.names.clone(), pauses: self.pauses }
    }
}

static HOME: OnceLock<Mutex<Home>> = OnceLock::new();
static WAKE: OnceLock<Sender<Wake>> = OnceLock::new();

thread_local! {
    static HEARS: RefCell<Vec<Rc<dyn Fn(bool)>>> = const { RefCell::new(Vec::new()) };
}

fn home() -> MutexGuard<'static, Home> {
    HOME.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn change(side: Side, how: impl FnOnce(&mut Keeper)) {
    how(home().side(side));
    look_again();
}

pub fn look_again() {
    if let Some(w) = WAKE.get() {
        let _ = w.send(Wake::Now);
    }
}

/// What the panel has to show of one side.
pub struct View {
    pub main: String,
    pub spare: String,
    wants: HashMap<u32, String>,
    names: BTreeMap<String, String>,
}

impl View {
    /// The device of this program, if it does not follow the main one.
    pub fn want(&self, id: u32) -> Option<&str> {
        self.wants.get(&id).map(String::as_str)
    }

    pub fn label(&self, device: &str) -> String {
        self.names.get(device).cloned().unwrap_or_else(|| device.to_string())
    }
}

pub fn view(side: Side) -> View {
    let mut h = home();
    let names = h.names.clone();
    let k = h.side(side);
    let wants = k.live.iter().filter_map(|(id, l)| Some((*id, l.want.clone()?))).collect();
    View { main: k.memory.main.clone(), spare: k.memory.spare.clone(), wants, names }
}

/// `None`: whatever the main one is.
pub fn choose_app(side: Side, id: u32, key: &str, device: Option<String>) {
    let to = device.clone();
    change(side, |k| k.choose_app(id, key, device));
    crate::mixer::drop_own(side, key, to.as_deref());
}

pub fn choose_main(side: Side, device: &str) {
    change(side, |k| k.choose_main(device));
}

/// A program that sounds or listens now, or that did and has a device of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub key: String,
    /// The one it has been given, if it does not follow the main one.
    pub want: Option<String>,
    pub running: bool,
}

impl Program {
    pub fn name(&self) -> &str {
        self.key.split_once(':').map_or(&self.key, |(_, name)| name)
    }
}

pub fn programs(side: Side) -> Vec<Program> {
    let mut h = home();
    let k = h.side(side);
    let mut all: Vec<Program> = Vec::new();
    for (id, key) in &k.keys {
        if !key.is_empty() && !all.iter().any(|p| p.key == *key) {
            let want = k.live.get(id).and_then(|l| l.want.clone());
            all.push(Program { key: key.clone(), want, running: true });
        }
    }
    for (key, device) in &k.memory.apps {
        if !all.iter().any(|p| p.key == *key) {
            all.push(Program { key: key.clone(), want: Some(device.clone()), running: false });
        }
    }
    all
}

/// All that a program sounds, now and later, goes to this device. `None`: whatever the main one is.
pub fn choose_program(side: Side, key: &str, device: Option<String>) {
    let to = device.clone();
    change(side, |k| {
        let ids: Vec<u32> = k.keys.iter().filter(|(_, of)| *of == key).map(|(id, _)| *id).collect();
        for id in ids {
            k.choose_app(id, key, device.clone());
        }
        match device {
            Some(d) => k.memory.apps.insert(key.into(), d),
            None => k.memory.apps.remove(key),
        };
    });
    crate::mixer::drop_own(side, key, to.as_deref());
}

/// The devices that can be used now, the ones of the mixer too.
pub fn ready(side: Side) -> Vec<String> {
    home().side(side).ready.clone()
}

/// It is not going to come back: its programs follow the main one.
pub fn forget_device(side: Side, device: &str) {
    for p in programs(side).into_iter().filter(|p| p.want.as_deref() == Some(device)) {
        choose_program(side, &p.key, None);
    }
    change(side, |k| {
        if k.memory.main == device {
            // The next one that PipeWire says
            k.memory.main.clear();
            k.memory.standing_in.clear();
        }
        if k.memory.spare == device {
            k.memory.spare.clear();
        }
    });
}

/// Whether players stop when their output disappears.
pub fn pauses() -> bool {
    home().pauses
}

pub fn set_pauses(on: bool) {
    home().pauses = on;
    look_again();
    std::thread::spawn(tell_pauses);
}

/// WirePlumber stops them, unless it is told not to. It is not written in its configuration: without the shell
/// it is as it was.
fn tell_pauses() {
    let on = pauses().to_string();
    let _ = Command::new("wpctl").args(["settings", "linking.pause-playback", &on]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// Empty: PipeWire decides.
pub fn choose_spare(side: Side, device: &str) {
    change(side, |k| {
        k.memory.spare = device.to_string();
        k.usual_tries = 0;
        k.live.values_mut().for_each(|l| l.tries = 0);
    });
}

/// The name by which a program is known from one time to the next, the same one that PipeWire uses.
pub fn key(properties: &Value) -> String {
    let text = |k: &str| properties[k].as_str().unwrap_or_default();
    if text("media.role") == "Notification" {
        return "media.role:Notification".into();
    }
    let known = ["application.id", "application.name", "media.name", "node.name"].into_iter().find(|k| !text(k).is_empty());
    known.map(|k| format!("{k}:{}", text(k))).unwrap_or_default()
}

// --------------------------------------------------------------------- PipeWire

#[derive(Clone, Copy, PartialEq)]
enum Wake {
    Now,
    /// It may be only a volume, and there may be many in a row.
    Soon,
}

/// `hears` runs when a device (`true`) or a program appears or goes.
pub fn connect_changed(hears: impl Fn(bool) + 'static) {
    HEARS.with(|h| h.borrow_mut().push(Rc::new(hears)));
}

pub fn start() {
    let saved = load();
    {
        let mut h = home();
        h.output.memory = saved.output.clone();
        h.input.memory = saved.input.clone();
        h.names = saved.names.clone();
        h.pauses = saved.pauses;
    }
    let (tx, rx) = channel();
    let _ = WAKE.set(tx.clone());
    std::thread::spawn(move || listen(&tx));
    std::thread::spawn(move || work(&rx, saved));
}

fn file() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("miau-shell/audio.json")
}

fn load() -> Saved {
    let read = std::fs::read(file()).ok().and_then(|d| serde_json::from_slice(&d).ok());
    read.unwrap_or_else(|| {
        // The first time, what the session manager knew
        let known = dirs::home_dir().and_then(|h| std::fs::read_to_string(h.join(".local/state/wireplumber/stream-target")).ok());
        let mut s = Saved::default();
        (s.output.apps, s.input.apps) = known_before(&known.unwrap_or_default());
        s
    })
}

fn save(s: &Saved) {
    let (file, new) = (file(), file().with_extension("json.new"));
    let _ = file.parent().map(std::fs::create_dir_all);
    let Ok(text) = serde_json::to_string_pretty(s) else { return };
    if std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &file)).is_err() {
        let _ = std::fs::remove_file(new);
    }
}

/// The outputs and inputs of each program in the file of WirePlumber.
fn known_before(text: &str) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut found = (BTreeMap::new(), BTreeMap::new());
    for line in text.lines() {
        let Some((key, value)) = line.split_once("={") else { continue };
        let value: Value = serde_json::from_str(&format!("{{{value}")).unwrap_or_default();
        let Some(device) = value["target"].as_str().filter(|d| d.starts_with("alsa_") || d.starts_with("bluez_")) else { continue };
        let key = plain(key);
        if let Some(k) = key.strip_prefix("Output/Audio:") {
            found.0.insert(k.to_string(), device.to_string());
        } else if let Some(k) = key.strip_prefix("Input/Audio:") {
            found.1.insert(k.to_string(), device.to_string());
        }
    }
    found
}

/// Without the marks with which WirePlumber writes spaces, brackets and equals.
fn plain(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut chars = key.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('s') => ' ',
                Some('o') => '[',
                Some('c') => ']',
                Some('e') => '=',
                Some(other) => other,
                None => break,
            },
            c => c,
        });
    }
    out
}

fn listen(tx: &Sender<Wake>) {
    let mut wait = 1;
    loop {
        let started = Instant::now();
        // It goes with us, however we end
        let start: &[&str] = if crate::tools::has("setpriv") { &["setpriv", "--pdeathsig", "TERM", "pactl"] } else { &["pactl"] };
        let child = crate::state::user_command(start[0])
            .args(&start[1..])
            .arg("subscribe")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            if tx.send(Wake::Now).is_err() {
                return;
            }
            tell_pauses();
            for line in child.stdout.take().into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(Result::ok) {
                if let Some(w) = matters(&line) {
                    let _ = tx.send(w);
                }
            }
            let _ = child.wait();
        }
        // PipeWire was restarted, or is not there
        wait = if started.elapsed() > Duration::from_secs(30) { 1 } else { (wait * 2).min(60) };
        std::thread::sleep(Duration::from_secs(wait));
    }
}

/// "Event 'new' on sink-input #55"
fn matters(line: &str) -> Option<Wake> {
    let mut words = line.split_whitespace().skip(1);
    let (what, on) = (words.next()?, words.nth(1)?);
    match on {
        "server" => Some(Wake::Now),
        "sink" | "source" | "sink-input" | "source-output" => Some(if what == "'change'" { Wake::Soon } else { Wake::Now }),
        _ => None,
    }
}

fn work(rx: &Receiver<Wake>, mut saved: Saved) {
    let mut due: Option<Instant> = None;
    let mut made = false;
    loop {
        let got = match due {
            Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(w) => {
                // Things come together: a device brings its input, its output and what moves with them
                let at = Instant::now() + Duration::from_millis(if w == Wake::Now { 60 } else { 500 });
                due = Some(due.map_or(at, |d| d.min(at)));
            }
            Err(RecvTimeoutError::Timeout) => due = look(&mut saved, &mut made).map(|wait| Instant::now() + wait),
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// When to look again, if it had to change something: to see how it ended. `made` is about the last time.
fn look(saved: &mut Saved, made: &mut bool) -> Option<Duration> {
    let (output, input, all) = read()?;
    let mixed = crate::mixer::settle(&all, [&output.usual, &input.usual]);
    drop(all);
    if mixed.new_device && !*made {
        // Its copies are starting: whoever goes there now would be in silence for a moment
        *made = true;
        return Some(Duration::from_millis(90));
    }
    *made = false;
    let now = Instant::now();
    let (orders, moved_devices, programs_changed) = {
        let mut h = home();
        for d in output.devices.iter().chain(&input.devices).filter(|d| d.real) {
            if h.names.get(&d.name) != Some(&d.label) {
                h.names.insert(d.name.clone(), d.label.clone());
            }
        }
        let running = (h.output.keys.clone(), h.input.keys.clone());
        let before = (h.output.ready.clone(), h.input.ready.clone(), h.output.usual.clone(), h.input.usual.clone());
        let orders = [(Side::Out, h.output.step(now, &output)), (Side::In, h.input.step(now, &input))];
        let after = (&h.output.ready, &h.input.ready, &h.output.usual, &h.input.usual);
        let moved = !before.0.is_empty() && (&before.0, &before.1, &before.2, &before.3) != after;
        let new = h.saved();
        if new != *saved {
            save(&new);
            *saved = new;
        }
        let new_ones = running != (h.output.keys.clone(), h.input.keys.clone());
        (orders, moved, new_ones)
    };
    let mut did = mixed.changed;
    for (side, list) in orders {
        for order in list {
            did = true;
            let (usual, one) = match side {
                Side::Out => ("set-default-sink", "move-sink-input"),
                Side::In => ("set-default-source", "move-source-output"),
            };
            match order {
                Order::Usual(d) => run(&[usual, &d]),
                Order::Move(id, d) => run(&[one, &id.to_string(), &d]),
            }
        }
    }
    if programs_changed {
        crate::mixer::tidy();
    }
    if moved_devices || programs_changed {
        gtk4::glib::MainContext::default().invoke(move || {
            let all = HEARS.with(|h| h.borrow().clone());
            for run in all {
                run(moved_devices);
            }
        });
    }
    did.then_some(Duration::from_millis(700))
}

fn run(args: &[&str]) {
    let _ = Command::new("pactl").args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

fn read() -> Option<(Seen, Seen, Value)> {
    let ask = |what: &str| -> Option<Value> {
        let out = Command::new("pactl").args(["-f", "json", what]).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        serde_json::from_slice(&out.stdout).ok()
    };
    let (info, all) = (ask("info")?, ask("list")?);
    let text = |k: &str| info[k].as_str().unwrap_or_default().to_string();
    Some((
        seen(&all["sinks"], &all["sink_inputs"], "sink", text("default_sink_name")),
        seen(&all["sources"], &all["source_outputs"], "source", text("default_source_name")),
        all,
    ))
}

fn seen(devices: &Value, streams: &Value, place: &str, usual: String) -> Seen {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut by_number = HashMap::new();
    let mut found = Seen { usual, ..Seen::default() };
    for d in list(devices) {
        let name = d["name"].as_str().unwrap_or_default().to_string();
        by_number.insert(d["index"].as_u64().unwrap_or_default(), name.clone());
        if name.is_empty() || name.ends_with(".monitor") {
            continue;
        }
        let port = d["active_port"].as_str();
        let unplugged = d["ports"].as_array().into_iter().flatten().any(|p| p["name"].as_str() == port && p["availability"].as_str() == Some("not available"));
        let label = d["description"].as_str().map(str::trim).filter(|l| !l.is_empty()).unwrap_or(&name).to_string();
        found.devices.push(Device { label, ready: !unplugged, real: d["properties"]["device.api"].is_string(), name });
    }
    for s in list(streams) {
        let p = &s["properties"];
        let device = s[place].as_u64().and_then(|n| by_number.get(&n)).cloned().unwrap_or_default();
        let text = |k: &str| p[k].as_str().unwrap_or_default();
        // What records what sounds, and the needles of the volume meters
        let not_a_program = crate::mixer::is_copy(p) || device.ends_with(".monitor") || text("stream.monitor") == "true" || text("media.name").contains("Peak detect");
        if not_a_program || text("node.dont-move") == "true" {
            continue;
        }
        let asked = [text("target.object"), text("node.target")].into_iter().find(|t| !t.is_empty() && t.parse::<i64>().is_err());
        found.streams.push(Stream { id: s["index"].as_u64().unwrap_or_default() as u32, key: key(p), device, asked: asked.map(String::from) });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A desk with devices that come and go, where orders are obeyed at once.
    struct Desk {
        k: Keeper,
        now: Instant,
        there: Vec<&'static str>,
        usual: String,
        streams: Vec<Stream>,
    }

    impl Desk {
        fn new(there: &[&'static str], usual: &str) -> Self {
            Self { k: Keeper::default(), now: Instant::now(), there: there.to_vec(), usual: usual.into(), streams: Vec::new() }
        }

        fn program(&mut self, id: u32, key: &str, device: &str) {
            self.streams.push(Stream { id, key: key.into(), device: device.into(), asked: None });
        }

        fn look(&mut self) -> Vec<Order> {
            let devices = self.there.iter().map(|n| Device { name: n.to_string(), label: n.to_string(), ready: true, real: !n.starts_with("fake") }).collect();
            let orders = self.k.step(self.now, &Seen { devices, usual: self.usual.clone(), streams: self.streams.clone() });
            for o in &orders {
                match o {
                    Order::Usual(d) => {
                        let before = std::mem::replace(&mut self.usual, d.clone());
                        // The ones without a device of their own follow it
                        let followers: Vec<u32> = self.k.live.iter().filter(|(_, l)| l.want.is_none()).map(|l| *l.0).collect();
                        self.streams.iter_mut().filter(|s| s.device == before && followers.contains(&s.id)).for_each(|s| s.device = d.clone());
                    }
                    Order::Move(id, d) => self.streams.iter_mut().filter(|s| s.id == *id).for_each(|s| s.device = d.clone()),
                }
            }
            orders
        }

        fn settle(&mut self) {
            for _ in 0..4 {
                self.look();
                self.now += Duration::from_secs(4);
            }
            assert!(self.look().is_empty(), "it does not stop giving orders");
        }

        /// What PipeWire does: everything of it goes to another one.
        fn unplug(&mut self, device: &str, falls: &str) {
            self.there.retain(|d| *d != device);
            self.streams.iter_mut().filter(|s| s.device == device).for_each(|s| s.device = falls.into());
            if self.usual == device {
                self.usual = falls.into();
            }
        }

        fn at(&self, id: u32) -> &str {
            &self.streams.iter().find(|s| s.id == id).unwrap().device
        }
    }

    #[test]
    fn it_goes_and_comes_back() {
        let mut d = Desk::new(&["mic", "uc02", "phones"], "uc02");
        d.program(1, "discord", "mic");
        d.program(2, "brave", "phones");
        d.program(3, "game", "uc02");
        d.settle();
        for _ in 0..5 {
            d.unplug("mic", "uc02");
            d.look();
            // It comes back at once, before things are calm
            d.now += Duration::from_millis(300);
            d.look();
            assert_eq!((d.at(1), d.at(2), d.at(3)), ("uc02", "phones", "uc02"));
            d.there.push("mic");
            d.settle();
            assert_eq!((d.at(1), d.at(2), d.at(3)), ("mic", "phones", "uc02"));
        }
        assert_eq!(d.k.memory.apps.len(), 2, "{:?}", d.k.memory);
    }

    #[test]
    fn the_spare_one() {
        let mut d = Desk::new(&["mic", "uc02", "phones"], "mic");
        d.k.memory.spare = "phones".into();
        d.program(1, "discord", "uc02");
        d.program(2, "game", "mic");
        d.settle();
        d.unplug("mic", "uc02");
        d.settle();
        assert_eq!((d.usual.as_str(), d.at(1), d.at(2)), ("phones", "uc02", "phones"));
        // A program that opens meanwhile, and one that closes and opens
        d.program(3, "video", "phones");
        d.unplug("uc02", "phones");
        d.settle();
        assert_eq!(d.at(1), "phones");
        d.there.extend(["mic", "uc02"]);
        d.settle();
        assert_eq!((d.usual.as_str(), d.at(1), d.at(2), d.at(3)), ("mic", "uc02", "mic", "mic"));
        assert_eq!(d.k.memory.main, "mic");
        // Both are missing: nothing to do
        d.unplug("phones", "mic");
        d.unplug("mic", "uc02");
        d.settle();
        assert_eq!(d.usual, "uc02");
        d.there.push("mic");
        d.settle();
        assert_eq!(d.usual, "mic");
    }

    #[test]
    fn a_program_that_opens_while_it_is_missing() {
        let mut d = Desk::new(&["mic", "uc02"], "uc02");
        d.program(1, "discord", "mic");
        d.settle();
        d.unplug("mic", "uc02");
        d.streams.clear();
        d.settle();
        d.program(2, "discord", "uc02");
        d.settle();
        assert_eq!(d.at(2), "uc02");
        d.there.push("mic");
        d.settle();
        assert_eq!(d.at(2), "mic");
    }

    #[test]
    fn after_starting_again() {
        let mut d = Desk::new(&["mic", "uc02", "phones"], "mic");
        d.k.memory.spare = "phones".into();
        d.settle();
        d.unplug("mic", "uc02");
        d.settle();
        let memory = serde_json::from_str(&serde_json::to_string(&d.k.memory).unwrap()).unwrap();
        d.k = Keeper { memory, ..Keeper::default() };
        d.there.push("mic");
        d.settle();
        assert_eq!((d.usual.as_str(), d.k.memory.main.as_str()), ("mic", "mic"));
    }

    #[test]
    fn what_the_user_chooses_elsewhere() {
        let mut d = Desk::new(&["mic", "uc02", "phones"], "uc02");
        d.program(1, "discord", "mic");
        d.program(2, "game", "uc02");
        d.settle();
        d.streams[0].device = "phones".into();
        d.settle();
        assert_eq!((d.at(1), d.k.memory.apps["discord"].as_str()), ("phones", "phones"));
        // Another one for everything: who follows it is not tied to it
        d.usual = "mic".into();
        d.streams[1].device = "mic".into();
        d.settle();
        assert_eq!((d.k.memory.main.as_str(), d.k.memory.apps.len()), ("mic", 1));
    }

    #[test]
    fn what_is_chosen_in_the_panel() {
        let mut d = Desk::new(&["mic", "uc02", "phones"], "uc02");
        d.program(1, "discord", "uc02");
        d.settle();
        d.k.choose_app(1, "discord", Some("mic".into()));
        d.settle();
        assert_eq!(d.at(1), "mic");
        d.k.choose_main("phones");
        d.settle();
        assert_eq!((d.usual.as_str(), d.at(1)), ("phones", "mic"));
        d.k.choose_app(1, "discord", None);
        d.settle();
        assert_eq!((d.at(1), d.k.memory.apps.len()), ("phones", 0));
        // While the main one is missing
        d.k.memory.spare = "uc02".into();
        d.unplug("phones", "mic");
        d.settle();
        assert_eq!(d.usual, "uc02");
        d.k.memory.spare = "mic".into();
        d.settle();
        assert_eq!(d.usual, "mic");
        d.k.choose_main("uc02");
        d.settle();
        d.there.push("phones");
        d.settle();
        assert_eq!(d.usual, "uc02");
    }

    #[test]
    fn who_refuses_and_who_asked() {
        let mut d = Desk::new(&["mic", "uc02"], "uc02");
        d.streams.push(Stream { id: 1, key: "paplay".into(), device: "mic".into(), asked: Some("mic".into()) });
        d.program(2, "stubborn", "uc02");
        d.k.memory.apps.insert("stubborn".into(), "mic".into());
        let mut orders = 0;
        for _ in 0..20 {
            orders += d.look().len();
            d.streams[1].device = "uc02".into();
            d.now += Duration::from_secs(2);
        }
        assert_eq!(orders, TRIES as usize);
        assert!(!d.k.memory.apps.contains_key("paplay"));
    }

    #[test]
    fn devices_of_programs() {
        let mut d = Desk::new(&["mic", "uc02", "fake"], "uc02");
        d.program(1, "discord", "mic");
        d.settle();
        d.streams[0].device = "fake".into();
        d.settle();
        assert_eq!((d.at(1), d.k.memory.apps["discord"].as_str()), ("fake", "mic"));
        d.usual = "fake".into();
        d.settle();
        assert_eq!((d.usual.as_str(), d.k.memory.main.as_str()), ("fake", "uc02"));
    }

    #[test]
    fn what_wireplumber_knew() {
        let text = "[stream-target]\nOutput/Audio:application.name:PipeWire\\sALSA\\s\\orustcord\\c={\"target\":\"alsa_output.usb-B\"}\n\
                    Input/Audio:application.name:Brave={\"target\":\"alsa_input.x\"}\nOutput/Audio:media.name:a={\"target\":\"easyeffects_sink\"}\n";
        let (out, input) = known_before(text);
        assert_eq!((out.len(), out["application.name:PipeWire ALSA [rustcord]"].as_str()), (1, "alsa_output.usb-B"));
        assert_eq!(input["application.name:Brave"], "alsa_input.x");
    }

    #[test]
    fn what_pactl_says() {
        let devices = serde_json::json!([
            {"index":1,"name":"a","description":"Uno","active_port":"p","ports":[{"name":"p","availability":"not available"}],"properties":{"device.api":"alsa"}},
            {"index":2,"name":"b","active_port":null,"ports":[],"properties":{}},
            {"index":3,"name":"b.monitor","properties":{}}]);
        let streams = serde_json::json!([
            {"index":7,"sink":1,"properties":{"application.name":"Brave","target.object":"55"}},
            {"index":8,"sink":2,"properties":{"application.name":"paplay","target.object":"a"}},
            {"index":9,"sink":3,"properties":{"application.name":"gsr"}}]);
        let s = seen(&devices, &streams, "sink", "a".into());
        assert_eq!(s.devices.iter().map(|d| (d.ready, d.real)).collect::<Vec<_>>(), [(false, true), (true, false)]);
        assert_eq!(s.streams.len(), 2);
        assert_eq!((s.streams[0].key.as_str(), s.streams[0].device.as_str(), s.streams[0].asked.clone()), ("application.name:Brave", "a", None));
        assert_eq!(s.streams[1].asked.as_deref(), Some("a"));
        assert!(matters("Event 'new' on sink-input #5") == Some(Wake::Now) && matters("Event 'change' on sink #5") == Some(Wake::Soon));
        assert!(matters("Event 'new' on client #5").is_none() && matters("").is_none());
    }
}
