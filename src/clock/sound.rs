//! The sound of an alarm. It has to wake somebody up, so it does not trust how things were left: it comes out of
//! every connected output, without mute and loud enough, and at the end leaves them as they were.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const FOLDERS: [&str; 2] = ["/usr/share/sounds/ocean/stereo", "/usr/share/sounds/freedesktop/stereo"];
const KNOWN: [(&str, &str, usize); 6] = [
    ("Océano", "alarm-clock-elapsed", 0),
    ("Clásica", "alarm-clock-elapsed", 1),
    ("Teléfono", "phone-incoming-call", 0),
    ("Teléfono antiguo", "phone-incoming-call", 1),
    ("Campana", "bell", 0),
    ("Aviso", "complete", 1),
];

/// Name and file of the ones there are. The own ones go in `~/.local/share/sounds`.
pub fn all() -> Vec<(String, PathBuf)> {
    let known = KNOWN.iter().map(|(name, file, n)| (name.to_string(), Path::new(FOLDERS[*n]).join(format!("{file}.oga"))));
    let own = dirs::data_dir().and_then(|d| std::fs::read_dir(d.join("sounds")).ok()).into_iter().flatten().flatten().map(|e| e.path());
    let own = own.filter(|p| p.extension().is_some_and(|e| ["oga", "ogg", "wav", "flac", "mp3"].iter().any(|k| e.eq_ignore_ascii_case(k))));
    let own = own.map(|p| (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p));
    known.chain(own).filter(|(_, p)| p.is_file()).collect()
}

struct Output {
    name: String,
    muted: bool,
    percent: u32,
}

/// Sounds until it is dropped, or until its time is over.
pub struct Ringing(Arc<AtomicBool>);

impl Drop for Ringing {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub struct How {
    pub file: String,
    /// From 0 to 100.
    pub volume: u32,
    pub everywhere: bool,
    /// Starts low, and grows for half a minute.
    pub gently: bool,
    pub lasts: Duration,
}

pub fn ring(how: How) -> Ringing {
    let stop = Arc::new(AtomicBool::new(false));
    let heard = stop.clone();
    std::thread::spawn(move || sound(&how, &heard));
    Ringing(stop)
}

fn sound(how: &How, stop: &AtomicBool) {
    let asked = Path::new(&how.file);
    let Some(file) = (if asked.is_file() { Some(asked.to_path_buf()) } else { all().into_iter().next().map(|s| s.1) }) else { return };
    let started = Instant::now();
    let mut before: Vec<Output> = Vec::new();
    while !stop.load(Ordering::Relaxed) && started.elapsed() < how.lasts {
        // Every time: headphones may have been plugged in meanwhile
        let now = outputs(how.everywhere);
        for o in now {
            if before.iter().any(|b| b.name == o.name) {
                continue;
            }
            if o.muted {
                pactl(&["set-sink-mute", &o.name, "0"]);
            }
            if o.percent < how.volume {
                pactl(&["set-sink-volume", &o.name, &format!("{}%", how.volume)]);
            }
            before.push(o);
        }
        let part = if how.gently { (0.35 + started.elapsed().as_secs_f32() / 30.0 * 0.65).min(1.0) } else { 1.0 };
        let level = format!("--volume={}", (65536.0 * part) as u32);
        let play = |device: Option<&str>| {
            let mut c = Command::new("paplay");
            c.args(device.map(|d| format!("--device={d}"))).arg(&level).arg(&file);
            c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
        };
        let mut playing: Vec<Child> = before.iter().filter_map(|o| play(Some(&o.name))).collect();
        if playing.is_empty() {
            playing.extend(play(None));
        }
        let from = Instant::now();
        while playing.iter_mut().any(|p| matches!(p.try_wait(), Ok(None))) {
            if stop.load(Ordering::Relaxed) || started.elapsed() > how.lasts {
                break;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
        for mut p in playing {
            let _ = p.kill();
            let _ = p.wait();
        }
        // Something that ends at once, or fails
        while from.elapsed() < Duration::from_millis(900) && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(60));
        }
    }
    for o in before {
        if o.percent < how.volume {
            pactl(&["set-sink-volume", &o.name, &format!("{}%", o.percent)]);
        }
        if o.muted {
            pactl(&["set-sink-mute", &o.name, "1"]);
        }
    }
}

fn pactl(args: &[&str]) {
    let _ = Command::new("pactl").args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

fn outputs(everywhere: bool) -> Vec<Output> {
    let ask = |args: &[&str]| Command::new("pactl").args(args).env("LC_ALL", "C").output().map(|o| o.stdout).unwrap_or_default();
    let usual = String::from_utf8_lossy(&ask(&["get-default-sink"])).trim().to_string();
    let mut found = read(&ask(&["-f", "json", "list", "sinks"]));
    if !everywhere {
        found.retain(|o| o.name == usual);
    }
    found
}

/// The ones that have something plugged in, or do not know.
fn read(json: &[u8]) -> Vec<Output> {
    let list: Vec<serde_json::Value> = serde_json::from_slice(json).unwrap_or_default();
    list.iter()
        .filter(|s| {
            let port = s["active_port"].as_str();
            let ports = s["ports"].as_array();
            !ports.into_iter().flatten().any(|p| p["name"].as_str() == port && p["availability"].as_str() == Some("not available"))
        })
        .filter_map(|s| {
            let percent = s["volume"].as_object()?.values().filter_map(|v| v["value_percent"].as_str()?.trim_end_matches('%').trim().parse().ok()).max()?;
            Some(Output { name: s["name"].as_str()?.to_string(), muted: s["mute"].as_bool().unwrap_or(false), percent })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn where_it_comes_out() {
        let json = br#"[
            {"name":"speakers","mute":true,"volume":{"front-left":{"value_percent":"40%"},"front-right":{"value_percent":"38%"}},"active_port":"a","ports":[{"name":"a","availability":"availability unknown"}]},
            {"name":"tv","mute":false,"volume":{"mono":{"value_percent":"100%"}},"active_port":"h","ports":[{"name":"h","availability":"not available"}]},
            {"name":"virtual","mute":false,"volume":{"mono":{"value_percent":"70%"}},"active_port":null,"ports":[]}]"#;
        let found: Vec<_> = super::read(json).into_iter().map(|o| (o.name, o.muted, o.percent)).collect();
        assert_eq!(found, [("speakers".into(), true, 40), ("virtual".into(), false, 70)]);
        assert!(super::read(b"nope").is_empty());
    }
}
