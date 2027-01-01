//! What is open, by units of systemd: each application has its own, with everything it has started. It reads
//! hundreds of files, and waits to know how much each one works: not for the main thread.

use super::GameConfig;
use crate::monitor::sysinfo::{Load, SystemCollector};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

const ROOT: &str = "/sys/fs/cgroup";
/// How long they are watched to know whether they are working.
const WATCHED: Duration = Duration::from_millis(2500);

/// One of the windows that there are.
pub struct Window {
    pub pid: u32,
    pub name: String,
    /// Categories of its application: some are only a script, and their process says nothing.
    pub kinds: String,
    pub game: bool,
    /// On a screen that the game does not cover.
    pub seen: bool,
}

#[derive(Clone, Debug, Default)]
pub struct App {
    pub unit: String,
    pub folder: PathBuf,
    /// The one of its window or, without any, the one of the biggest application inside.
    pub name: String,
    pub others: Vec<String>,
    /// Everything it may be called, in lowercase.
    pub words: Vec<String>,
    /// Categories of the desktop, `A;B;`.
    pub kinds: String,
    pub load: Load,
    pub threads: usize,
    pub bytes: u64,
    pub windows: usize,
    pub seen: bool,
    pub sounds: bool,
    pub game: bool,
}

impl App {
    pub fn names(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.name).chain(&self.others)
    }

    /// Cores that it keeps busy.
    pub fn cores(&self) -> f64 {
        self.load.cpu * self.threads as f64 / 100.0
    }
}

/// Folder and name of the unit in a path like `/user.slice/…/user@1000.service/app.slice/app-x.scope`. Only
/// of the applications of the user: what the session needs to work is not even looked at.
fn unit_in(path: &str) -> Option<(PathBuf, String)> {
    let (_, inside) = path.split_once("/app.slice/")?;
    let unit = inside.rsplit('/').find(|p| p.ends_with(".scope") || p.ends_with(".service"))?;
    let end = path.rfind(unit)? + unit.len();
    Some((PathBuf::from(format!("{ROOT}{}", &path[..end])), unit.to_string()))
}

fn group_of(pid: u32) -> Option<String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    text.lines().find_map(|l| l.strip_prefix("0::")).map(str::to_string)
}

pub fn unit_of(pid: u32) -> Option<String> {
    unit_in(&group_of(pid)?).map(|(_, unit)| unit)
}

/// The names of its variables.
pub fn environment(pid: u32) -> Vec<String> {
    let all = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    all.split(|b| *b == 0).filter_map(|v| v.split(|b| *b == b'=').next()).map(|n| String::from_utf8_lossy(n).into_owned()).collect()
}

pub fn program(pid: u32) -> String {
    std::fs::read_link(format!("/proc/{pid}/exe")).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Who is playing or hearing something, or has it ready.
#[derive(Default)]
struct Sounding {
    pids: HashSet<u32>,
    /// Inside of a Flatpak the numbers are others.
    names: HashSet<String>,
}

impl Sounding {
    fn note(&mut self, stream: &serde_json::Value) {
        let says = |key: &str| stream["properties"][key].as_str().unwrap_or_default();
        self.pids.extend(says("application.process.id").parse::<u32>().ok());
        for key in ["application.name", "application.process.binary", "pipewire.access.portal.app_id"] {
            self.names.extend(Some(says(key).to_lowercase()).filter(|n| n.len() > 2));
        }
    }

    fn is(&self, app: &App) -> bool {
        self.names.iter().any(|n| app.words.contains(n) || n.contains('.') && app.unit.to_lowercase().contains(n.as_str()))
    }
}

/// None if nobody knows.
fn with_sound() -> Option<Sounding> {
    let mut all = Sounding::default();
    for what in ["sink-inputs", "source-outputs"] {
        let out = std::process::Command::new("pactl").args(["-f", "json", "list", what]).env("LC_ALL", "C").stderr(std::process::Stdio::null()).output().ok()?;
        let list: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).ok()?;
        list.iter().for_each(|s| all.note(s));
    }
    Some(all)
}

fn number(file: &Path) -> u64 {
    std::fs::read_to_string(file).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0)
}

pub fn all(windows: &[Window], config: &GameConfig) -> Vec<App> {
    // Without knowing who sounds it would be easy to silence a call
    let Some(sounds) = with_sound().or_else(|| (!config.pause).then(Sounding::default)) else { return Vec::new() };
    let mut reader = SystemCollector::new();
    reader.collect(true);
    std::thread::sleep(WATCHED);
    let last = reader.collect(true);
    let now = &last.processes;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut units: BTreeMap<String, App> = BTreeMap::new();
    let place: HashMap<&str, (PathBuf, String)> = now.iter().filter_map(|p| Some((&*p.cgroup, unit_in(&p.cgroup)?))).collect();
    let mut biggest: HashMap<String, u64> = HashMap::new();
    for group in &last.groups {
        // Opened twice it is one application, but each one has its unit
        let mut parts: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for &m in &group.members {
            if let Some((_, unit)) = place.get(&*now[m].cgroup) {
                parts.entry(unit).or_default().push(m);
            }
        }
        for (unit, members) in parts {
            let folder = &place[&*now[members[0]].cgroup].0;
            let app = units.entry(unit.to_string()).or_insert_with(|| App {
                unit: unit.to_string(),
                folder: folder.clone(),
                threads,
                bytes: number(&folder.join("memory.current")),
                ..App::default()
            });
            app.words.push(group.name.to_lowercase());
            app.kinds.push_str(&group.kinds);
            app.kinds.push(';');
            let mut own = 0;
            for p in members.iter().map(|m| &now[*m]) {
                app.load.add(&p.load);
                app.words.push(p.name.to_lowercase());
                app.sounds |= sounds.pids.contains(&(p.pid as u32));
                own += p.own_bytes;
            }
            let most = biggest.entry(unit.to_string()).or_default();
            if app.name.is_empty() || own > *most {
                *most = own;
                let before = std::mem::replace(&mut app.name, group.name.to_string());
                app.others.extend(Some(before).filter(|n| !n.is_empty()));
            } else {
                app.others.push(group.name.to_string());
            }
        }
    }
    for w in windows {
        let Some(app) = unit_of(w.pid).and_then(|u| units.get_mut(&u)) else { continue };
        app.windows += 1;
        app.seen |= w.seen;
        app.game |= w.game;
        app.kinds.push_str(&w.kinds);
        app.kinds.push(';');
        app.words.push(w.name.to_lowercase());
        // As it is called in the taskbar
        let before = std::mem::replace(&mut app.name, w.name.clone());
        app.others.push(before);
    }
    units
        .into_values()
        .map(|mut a| {
            // With only one interval measured, the average has the first half empty
            let l = a.load;
            a.load = Load { cpu: l.cpu * 2.0, gpu: (l.gpu * 2.0).min(100.0), disk: l.disk * 2.0, net: l.net * 2.0 };
            a.words.push(a.unit.to_lowercase());
            a.words.sort();
            a.words.dedup();
            a.sounds |= sounds.is(&a);
            a
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_sounds() {
        let mut s = Sounding::default();
        s.note(&serde_json::json!({"properties": {"application.process.id": "42", "application.name": "Música", "pipewire.access.portal.app_id": "org.gnome.Podcasts"}}));
        s.note(&serde_json::json!({"properties": {}}));
        let app = |unit: &str, word: &str| App { unit: unit.into(), words: vec![word.into()], ..App::default() };
        assert!(s.pids.contains(&42) && s.names.len() == 2);
        assert!(s.is(&app("app-flatpak-org.gnome.Podcasts-7.scope", "x")) && s.is(&app("app-x", "música")) && !s.is(&app("app-x", "notas")));
    }

    #[test]
    fn units_of_the_applications() {
        let user = "/user.slice/user-1000.slice/user@1000.service";
        let (folder, unit) = unit_in(&format!("{user}/app.slice/app-brave\\x2dbrowser@6a.service")).unwrap();
        assert_eq!(unit, "app-brave\\x2dbrowser@6a.service");
        assert_eq!(folder, PathBuf::from(format!("{ROOT}{user}/app.slice/{unit}")));
        // What is inside of a unit belongs to it
        let (folder, unit) = unit_in(&format!("{user}/app.slice/app-x-1.scope/inner/more")).unwrap();
        assert!(unit == "app-x-1.scope" && folder.ends_with("app-x-1.scope"));
        assert!(unit_in(&format!("{user}/session.slice/plasma-kwin_wayland.service")).is_none());
        assert!(unit_in("/system.slice/docker.service").is_none());
    }
}
