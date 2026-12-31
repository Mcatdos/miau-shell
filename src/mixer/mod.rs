//! Several outputs for one program, and several microphones as if they were one.
//!
//! A channel is an output that does not exist: what sounds in it is copied to as many real ones as the user
//! wants, each with its own volume. A combined microphone is the same the other way around. Both are modules
//! of PipeWire (`module-null-sink`, and one `module-loopback` for each copy), so they go on working if the
//! shell is not there. `plan` compares what there is with what there should be; it is asked every time that
//! something changes in the sound, from `audio_home`.
//!
//! A device that disappears with a program in it may stop that program (browsers pause their videos): ours
//! are not taken away until nobody is in them.

mod board;
mod graph;
mod window;

pub use window::Mixer;

use crate::audio_home::{self, Side};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Name of the copies as programs, to leave them out of recordings.
pub const COPIES: &str = "miau-shell mezclador";
const OUT: &str = "miau_out_";
const IN: &str = "miau_in_";
/// What a program has to leave a device of ours that is going to disappear.
const LEAVE: Duration = Duration::from_secs(3);
/// What a copy takes to be heard.
const START: Duration = Duration::from_millis(120);
/// Property that says which copy it is.
const LEG: &str = "miau.leg";

/// One of the devices of a channel, or one of the sources of a microphone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Leg {
    pub device: String,
    pub volume: u32,
    #[serde(default)]
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bus {
    pub id: String,
    pub name: String,
    pub side: Side,
    #[serde(default)]
    pub legs: Vec<Leg>,
    /// Made for only one program, with several cables: its key. The user does not see it as a mixer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own: Option<String>,
}

impl Bus {
    /// Its name as a device.
    pub fn node(&self) -> String {
        format!("{}{}", if self.side == Side::Out { OUT } else { IN }, self.id)
    }

    pub fn leg(&self, device: &str) -> Option<&Leg> {
        self.legs.iter().find(|l| l.device == device)
    }

    fn null_sink(&self) -> String {
        let mut name: String = self.name.chars().map(|c| if "\"'\\".contains(c) { ' ' } else { c }).collect();
        if self.own.is_some() {
            name.push_str(if self.side == Side::Out { " · salidas" } else { " · entradas" });
        }
        let class = if self.side == Side::In { "media.class=Audio/Source/Virtual channel_map=front-left,front-right " } else { "" };
        format!("sink_name={} {class}sink_properties='device.description=\"{name}\" node.virtual=true'", self.node())
    }

    fn copy(&self, device: &str) -> String {
        let (from, to) = match self.side {
            Side::Out => (format!("{}.monitor", self.node()), device.to_string()),
            Side::In => (device.to_string(), self.node()),
        };
        // Passive: with nothing sounding, everything goes to sleep
        let all = format!(
            "{LEG}={}/{device} node.passive=true state.restore-props=false state.restore-target=false \
             application.name=\"{COPIES}\" node.name=\"{COPIES}\"",
            self.id
        );
        format!(
            "source={from} sink={to} latency_msec=20 source_dont_move=true sink_dont_move=true \
             sink_input_properties='{all}' source_output_properties='{all}'"
        )
    }
}

/// Whether this device is one of ours.
pub fn is_ours(device: &str) -> bool {
    device.starts_with(OUT) || device.starts_with(IN)
}

pub fn is_copy(properties: &Value) -> bool {
    properties[LEG].is_string()
}

#[derive(Default)]
struct State {
    buses: Vec<Bus>,
    /// Number of each copy as a stream, to change its volume at once.
    copies: HashMap<String, u32>,
    /// Devices that are not wanted any more, with somebody still in them, and since when.
    leaving: HashMap<String, Instant>,
    loaded: bool,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> MutexGuard<'static, State> {
    let mut s = STATE.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner());
    if !s.loaded {
        s.loaded = true;
        s.buses = std::fs::read(file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    }
    s
}

fn file() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("miau-shell/mezclador.json")
}

fn save(buses: &[Bus]) {
    let (file, new) = (file(), file().with_extension("json.new"));
    let _ = file.parent().map(std::fs::create_dir_all);
    let Ok(text) = serde_json::to_string_pretty(buses) else { return };
    if std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &file)).is_err() {
        let _ = std::fs::remove_file(new);
    }
}

// ------------------------------------------------------------------- for the user

/// The ones that the user has made.
pub fn buses(side: Side) -> Vec<Bus> {
    state().buses.iter().filter(|b| b.side == side && b.own.is_none()).cloned().collect()
}

fn all() -> Vec<Bus> {
    state().buses.clone()
}

/// Whether this device is the hidden one of a program.
pub fn is_own(device: &str) -> bool {
    state().buses.iter().any(|b| b.own.is_some() && b.node() == device)
}

/// The program is somewhere else now: its hidden channel is not needed.
pub fn drop_own(side: Side, key: &str, device: Option<&str>) {
    let old = state().buses.iter().find(|b| b.side == side && b.own.as_deref() == Some(key)).map(Bus::node);
    if let Some(node) = old.filter(|n| Some(n.as_str()) != device) {
        change(|all| {
            all.retain(|b| b.node() != node);
            // Whoever was listening to it does not have it any more
            let heard = format!("{node}.monitor");
            all.iter_mut().for_each(|b| b.legs.retain(|l| l.device != heard));
        });
    }
}

fn free_id(all: &[Bus]) -> String {
    (1..).map(|n: u32| n.to_string()).find(|id| !all.iter().any(|b| b.id == *id)).unwrap_or_default()
}

pub fn any() -> bool {
    !state().buses.is_empty()
}

/// How the user calls one of our devices.
pub fn name_of(device: &str) -> Option<String> {
    state().buses.iter().find(|b| b.node() == device).map(|b| b.name.clone())
}

fn change(how: impl FnOnce(&mut Vec<Bus>)) {
    {
        let mut s = state();
        how(&mut s.buses);
        save(&s.buses);
    }
    audio_home::look_again();
}

/// The device of the new one.
pub fn add(side: Side, name: &str, devices: &[String]) -> String {
    let legs = devices.iter().map(|d| Leg { device: d.clone(), volume: 100, muted: false }).collect();
    let mut node = String::new();
    change(|all| {
        let bus = Bus { id: free_id(all), name: name.into(), side, legs, own: None };
        node = bus.node();
        all.push(bus);
    });
    node
}

/// The hidden one of a program.
fn add_own(side: Side, key: &str, legs: Vec<Leg>) -> String {
    let name = key.split_once(':').map_or(key, |(_, name)| name).to_string();
    let mut node = String::new();
    change(|all| {
        all.retain(|b| b.side != side || b.own.as_deref() != Some(key));
        let bus = Bus { id: free_id(all), name, side, legs, own: Some(key.into()) };
        node = bus.node();
        all.push(bus);
    });
    node
}

pub fn remove(node: &str) {
    let side = if node.starts_with(OUT) { Side::Out } else { Side::In };
    audio_home::forget_device(side, node);
    change(|all| {
        all.retain(|b| b.node() != node);
        let heard = format!("{node}.monitor");
        all.iter_mut().for_each(|b| b.legs.retain(|l| l.device != node && l.device != heard));
    });
}

pub fn rename(node: &str, name: &str) {
    change(|all| all.iter_mut().filter(|b| b.node() == node).for_each(|b| b.name = name.into()));
}

/// Adds a device to it, or takes it out.
pub fn use_device(node: &str, device: &str, on: bool) {
    change(|all| {
        for b in all.iter_mut().filter(|b| b.node() == node) {
            b.legs.retain(|l| l.device != device);
            if on {
                b.legs.push(Leg { device: device.into(), volume: 100, muted: false });
            }
        }
    });
}

/// `how` changes the volume, or mutes it. It is heard at once.
pub fn change_leg(node: &str, device: &str, how: impl Fn(&mut Leg)) {
    let order = {
        let mut s = state();
        let Some(bus) = s.buses.iter_mut().find(|b| b.node() == node) else { return };
        let at = format!("{}/{device}", bus.node());
        let Some(leg) = bus.legs.iter_mut().find(|l| l.device == device) else { return };
        how(leg);
        let leg = leg.clone();
        save(&s.buses);
        s.copies.get(&at).map(|n| (*n, leg))
    };
    if let Some((n, leg)) = order {
        std::thread::spawn(move || {
            pactl(&["set-sink-input-volume", &n.to_string(), &format!("{}%", leg.volume.min(150))]);
            pactl(&["set-sink-input-mute", &n.to_string(), if leg.muted { "1" } else { "0" }]);
        });
    }
}

// --------------------------------------------------------------------- PipeWire

#[derive(Debug, Clone, PartialEq)]
struct Module {
    id: String,
    /// The device it makes, or the copy that it is.
    what: String,
    args: String,
}

#[derive(Debug, PartialEq)]
enum Act {
    Unload(String),
    Load(&'static str, String),
    Volume(u32, u32),
    Mute(u32, bool),
}

struct Copy {
    number: u32,
    /// `node/device`
    what: String,
    volume: u32,
    muted: bool,
}

/// What there is in the sound, as `plan` needs it.
#[derive(Default)]
struct Scene<'a> {
    modules: &'a [Module],
    /// The ones that exist, `.monitor` included.
    devices: &'a [String],
    copies: &'a [Copy],
    /// Devices of ours with programs in them: they cannot go now.
    busy: &'a [String],
    /// Where a program sounds and listens when none of its own devices is there.
    usual: [&'a str; 2],
}

/// What is missing and what is left over.
fn plan(buses: &[Bus], scene: &Scene) -> Vec<Act> {
    let Scene { modules, devices, copies, busy, usual } = scene;
    let mut acts = Vec::new();
    let mut wanted: HashMap<String, (&'static str, String)> = HashMap::new();
    let there = |d: &str| devices.iter().any(|x| x == d);
    for b in buses {
        let node = b.node();
        wanted.insert(node.clone(), ("module-null-sink", b.null_sink()));
        for l in &b.legs {
            if there(&l.device) || buses.iter().any(|b| b.node() == l.device.trim_end_matches(".monitor")) {
                wanted.insert(format!("{node}/{}", l.device), ("module-loopback", b.copy(&l.device)));
            }
        }
        // Like any other program, it does not become silent because something was unplugged
        let usual = usual[usize::from(b.side == Side::In)];
        let lost = b.own.is_some() && b.legs.iter().any(|l| !l.muted) && !b.legs.iter().any(|l| there(&l.device));
        if lost && there(usual) && usual != node {
            wanted.insert(format!("{node}/{usual}"), ("module-loopback", b.copy(usual)));
        }
    }
    let is_busy = |what: &str| {
        let node = what.split('/').next().unwrap_or_default();
        // One that goes, with its copies; or one that is only called something else now
        busy.iter().any(|b| b == node) && (what == node || !buses.iter().any(|b| b.node() == node))
    };
    let mut leftovers = Vec::new();
    let mut kept: Vec<&str> = Vec::new();
    for m in modules.iter() {
        let same = wanted.get(&m.what).is_some_and(|(_, args)| words(args) == words(&m.args));
        if (same || is_busy(&m.what)) && !kept.contains(&m.what.as_str()) {
            kept.push(&m.what);
        } else if wanted.contains_key(&m.what) {
            // It goes before the one that takes its place
            acts.push(Act::Unload(m.id.clone()));
        } else {
            leftovers.push(Act::Unload(m.id.clone()));
        }
    }
    let mut missing: Vec<_> = wanted.iter().filter(|(what, _)| !kept.contains(&what.as_str())).collect();
    // The channels first
    missing.sort_by_key(|(what, _)| (what.contains('/'), what.as_str()));
    acts.extend(missing.into_iter().map(|(_, (module, args))| Act::Load(module, args.clone())));
    acts.extend(leftovers);
    for c in *copies {
        let leg = buses.iter().find_map(|b| b.leg(c.what.strip_prefix(&b.node())?.strip_prefix('/')?));
        if let Some(leg) = leg {
            if leg.volume != c.volume {
                acts.push(Act::Volume(c.number, leg.volume));
            }
            if leg.muted != c.muted {
                acts.push(Act::Mute(c.number, leg.muted));
            }
        }
    }
    acts
}

fn words(args: &str) -> Vec<&str> {
    args.split_whitespace().collect()
}

/// A line of `pactl list modules short`, if it is one of ours.
fn module(line: &str) -> Option<Module> {
    let mut parts = line.split('\t');
    let (id, _, args) = (parts.next()?, parts.next()?, parts.next()?);
    let after = |key: &str| args.split_once(key).map(|(_, rest)| rest.split(|c: char| c.is_whitespace() || c == '\'').next().unwrap_or_default());
    let what = match after(&format!("{LEG}=")) {
        Some(leg) => {
            let (bus, device) = leg.split_once('/')?;
            let side = if args.contains(&format!("{OUT}{bus}.monitor")) { OUT } else { IN };
            format!("{side}{bus}/{device}")
        }
        None => after("sink_name=").filter(|n| is_ours(n))?.to_string(),
    };
    Some(Module { id: id.into(), what, args: args.trim().into() })
}

/// What `settle` has done.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settled {
    pub changed: bool,
    /// There is a new device: programs should wait for its copies before going into it.
    pub new_device: bool,
}

/// Devices of ours with somebody in them, besides our own copies.
fn occupied(all: &Value) -> Vec<String> {
    let mut found = Vec::new();
    for (devices, streams, place) in [("sinks", "sink_inputs", "sink"), ("sources", "source_outputs", "source")] {
        let list = |k: &str| all[k].as_array().into_iter().flatten();
        for s in list(streams).filter(|s| !is_copy(&s["properties"])) {
            let device = list(devices).find(|d| d["index"].is_u64() && d["index"] == s[place]);
            let name = device.and_then(|d| d["name"].as_str()).unwrap_or_default();
            if is_ours(name) && !name.ends_with(".monitor") && !found.iter().any(|f| f == name) {
                found.push(name.to_string());
            }
        }
    }
    found
}

/// Puts the sound as the user wants it, given `pactl list` and the main output and input.
pub fn settle(all: &Value, usual: [&str; 2]) -> Settled {
    let list = |k: &str| all[k].as_array().into_iter().flatten();
    let name = |v: &Value| v["name"].as_str().unwrap_or_default().to_string();
    let devices: Vec<String> = list("sinks").chain(list("sources")).map(name).collect();
    let buses = state().buses.clone();
    if buses.is_empty() && !devices.iter().any(|d| is_ours(d)) {
        return Settled::default();
    }
    let mut busy = occupied(all);
    let waiting = {
        let mut s = state();
        let gone = |node: &String| !buses.iter().any(|b| b.node() == *node);
        s.leaving.retain(|node, _| busy.contains(node) && gone(node));
        for node in busy.iter().filter(|n| gone(n)) {
            s.leaving.entry(node.clone()).or_insert_with(Instant::now);
        }
        // Some programs refuse to be moved
        busy.retain(|node| s.leaving.get(node).is_none_or(|since| since.elapsed() < LEAVE));
        busy.iter().any(gone)
    };
    let mut copies = Vec::new();
    for s in list("sink_inputs") {
        let Some((bus, device)) = s["properties"][LEG].as_str().and_then(|l| l.split_once('/')) else { continue };
        let Some(bus) = buses.iter().find(|b| b.id == bus) else { continue };
        copies.push(Copy {
            number: s["index"].as_u64().unwrap_or_default() as u32,
            what: format!("{}/{device}", bus.node()),
            volume: crate::sys_control::volume_of(s),
            muted: s["mute"].as_bool() == Some(true),
        });
    }
    state().copies = copies.iter().map(|c| (c.what.clone(), c.number)).collect();
    let Some(text) = pactl(&["list", "modules", "short"]) else { return Settled::default() };
    let modules: Vec<Module> = text.lines().filter_map(module).collect();
    let acts = plan(&buses, &Scene { modules: &modules, devices: &devices, copies: &copies, busy: &busy, usual });
    let mut starting = false;
    for act in &acts {
        if starting && matches!(act, Act::Unload(_)) {
            // The new copy sounds before the old one goes
            std::thread::sleep(START);
            starting = false;
        }
        starting |= matches!(act, Act::Load("module-loopback", _));
        match act {
            Act::Unload(id) => pactl(&["unload-module", id]),
            Act::Load(module, args) => pactl(&["load-module", module, args]),
            Act::Volume(n, v) => pactl(&["set-sink-input-volume", &n.to_string(), &format!("{v}%")]),
            Act::Mute(n, on) => pactl(&["set-sink-input-mute", &n.to_string(), if *on { "1" } else { "0" }]),
        };
    }
    Settled {
        changed: waiting || acts.iter().any(|a| matches!(a, Act::Load(..) | Act::Unload(_))),
        new_device: acts.iter().any(|a| matches!(a, Act::Load("module-null-sink", _))),
    }
}

/// Takes away the hidden channels that are not needed, of programs that are silent now.
pub fn tidy() {
    if state().buses.iter().any(|b| b.own.is_some() && b.legs.len() == 1) {
        graph::run(graph::World::now().spare_ones());
    }
}

fn pactl(args: &[&str]) -> Option<String> {
    let out = Command::new("pactl").args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bus(id: &str, side: Side, devices: &[&str]) -> Bus {
        let legs = devices.iter().map(|d| Leg { device: d.to_string(), volume: 100, muted: false }).collect();
        Bus { id: id.into(), name: "Mi 'canal'".into(), side, legs, own: None }
    }

    /// What `pactl` would list after doing it.
    fn done(acts: &[Act]) -> Vec<Module> {
        let lines = acts.iter().enumerate().filter_map(|(i, a)| match a {
            Act::Load(m, args) => Some(format!("{i}\t{m}\t{args}\t")),
            _ => None,
        });
        lines.filter_map(|l| module(&l)).collect()
    }

    #[test]
    fn it_ends_with_nothing_to_do() {
        let buses = [bus("1", Side::Out, &["phones", "speakers"]), bus("2", Side::In, &["mic", "phones.monitor"])];
        let there: Vec<String> = ["phones", "phones.monitor", "mic"].map(String::from).to_vec();
        let first = plan(&buses, &Scene { devices: &there, ..Scene::default() });
        // The speakers are not connected. The channels, before their copies
        assert_eq!(first.len(), 5, "{first:?}");
        assert!(first.iter().take(2).all(|a| matches!(a, Act::Load("module-null-sink", _))), "{first:?}");
        let modules = done(&first);
        assert_eq!(modules[2].what.split('/').count(), 2);
        let scene = Scene { modules: &modules, devices: &there, ..Scene::default() };
        assert!(plan(&buses, &scene).is_empty());
        // One out, and one channel less
        let fewer = [bus("1", Side::Out, &["phones"])];
        let acts = plan(&fewer, &scene);
        assert!(acts.len() == 3 && acts.iter().all(|a| matches!(a, Act::Unload(_))), "{acts:?}");
    }

    #[test]
    fn nothing_goes_with_a_program_in_it() {
        let there: Vec<String> = ["phones", "speakers"].map(String::from).to_vec();
        let mut one = bus("1", Side::Out, &["phones", "speakers"]);
        let modules = done(&plan(&[one.clone()], &Scene { devices: &there, ..Scene::default() }));
        let busy = ["miau_out_1".to_string()];
        let full = Scene { modules: &modules, devices: &there, busy: &busy, ..Scene::default() };
        let empty = Scene { modules: &modules, devices: &there, ..Scene::default() };
        // Deleted: it waits, with its copies
        assert!(plan(&[], &full).is_empty());
        assert_eq!(plan(&[], &empty).len(), 3);
        // Another name: the same
        one.name = "Otro".into();
        assert!(plan(&[one.clone()], &full).is_empty());
        assert_eq!(plan(&[one.clone()], &empty).len(), 2);
        // But a cable goes at once, and only it
        one.legs.remove(0);
        assert_eq!(plan(&[one], &full).len(), 1);
    }

    #[test]
    fn a_program_without_its_devices_goes_on() {
        let mut one = Bus { own: Some("juego".into()), ..bus("1", Side::Out, &["phones", "tv"]) };
        let there = |all: &[&str]| all.iter().map(|d| d.to_string()).collect::<Vec<_>>();
        let loads = |one: &Bus, modules: &[Module], devices: &[String]| plan(&[one.clone()], &Scene { modules, devices, usual: ["speakers", "mic"], ..Scene::default() });
        let modules = done(&loads(&one, &[], &there(&["speakers", "mic"])));
        assert_eq!(modules.iter().map(|m| m.what.as_str()).collect::<Vec<_>>(), ["miau_out_1", "miau_out_1/speakers"]);
        // One comes back: it sounds there before it stops here
        let acts = loads(&one, &modules, &there(&["speakers", "mic", "tv"]));
        assert!(matches!(acts.as_slice(), [Act::Load(..), Act::Unload(_)]), "{acts:?}");
        // The user wants silence
        one.legs.iter_mut().for_each(|l| l.muted = true);
        assert_eq!(done(&loads(&one, &[], &there(&["speakers"]))).len(), 1);
    }

    #[test]
    fn who_is_in_our_devices() {
        let all = serde_json::json!({
            "sinks": [{"index": 1, "name": "miau_out_1"}, {"index": 2, "name": "phones"}],
            "sources": [{"index": 3, "name": "miau_out_1.monitor"}, {"index": 4, "name": "miau_in_2"}],
            "sink_inputs": [{"sink": 1, "properties": {}}, {"sink": 2, "properties": {}}],
            "source_outputs": [{"source": 3, "properties": {}}, {"source": 4, "properties": {LEG: "2/x"}}],
        });
        assert_eq!(occupied(&all), ["miau_out_1"]);
    }

    #[test]
    fn volumes_are_the_ones_of_the_user() {
        let mut b = bus("1", Side::Out, &["phones"]);
        b.legs[0].volume = 40;
        let copy = |volume| [Copy { number: 7, what: "miau_out_1/phones".into(), volume, muted: false }];
        let volumes = |volume| plan(&[b.clone()], &Scene { copies: &copy(volume), ..Scene::default() }).into_iter().filter(|a| matches!(a, Act::Volume(..))).collect::<Vec<_>>();
        assert_eq!(volumes(100), [Act::Volume(7, 40)]);
        assert!(volumes(40).is_empty());
    }

    #[test]
    fn only_our_modules() {
        assert_eq!(module("5\tmodule-null-sink\tsink_name=otra\t"), None);
        assert_eq!(module("5\tmodule-always-sink\t"), None);
        let copy = bus("3", Side::In, &[]).copy("alsa_input.usb-x");
        assert_eq!(module(&format!("9\tmodule-loopback\t{copy}\t")).unwrap().what, "miau_in_3/alsa_input.usb-x");
    }
}
