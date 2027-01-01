//! Slows down units of systemd, puts them on hold and compresses their memory. Systemd does it for the user
//! without asking for a password, and it is all undone without leaving anything behind.

use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

const SYSTEMD: &str = "org.freedesktop.systemd1";
/// As much as all the others together when it is theirs; nothing when somebody else wants it.
const IDLE: u64 = 0;
const NOT_SET: u64 = u64::MAX;
/// What is asked of the kernel at once, so that it can be stopped in the middle.
const PIECE: u64 = 64 << 20;
/// With more of the memory free than this, nobody needs more.
const ENOUGH: f64 = 0.55;
/// Part of the swap that is always left.
const SWAP_LEFT: f64 = 0.12;

#[derive(Clone, Debug)]
pub struct Held {
    pub unit: String,
    pub folder: PathBuf,
    pub name: String,
    pub paused: bool,
}

async fn ask(bus: &gio::DBusConnection, method: &str, args: glib::Variant) -> bool {
    let path = "/org/freedesktop/systemd1";
    bus.call_future(Some(SYSTEMD), path, "org.freedesktop.systemd1.Manager", method, Some(&args), None, gio::DBusCallFlags::NONE, 5000).await.is_ok()
}

fn weights(unit: &str, cpu: u64, disk: u64) -> glib::Variant {
    let props: Vec<(String, glib::Variant)> = vec![("CPUWeight".into(), cpu.to_variant()), ("IOWeight".into(), disk.to_variant())];
    // For as long as it runs, without writing it in the configuration
    (unit, true, props).to_variant()
}

pub async fn hold(all: &[Held]) {
    let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else { return };
    for h in all {
        ask(&bus, "SetUnitProperties", weights(&h.unit, IDLE, 10)).await;
        if h.paused {
            ask(&bus, "FreezeUnit", (h.unit.as_str(),).to_variant()).await;
        }
    }
}

/// First they all run again, and then they get what they had.
pub async fn let_go(all: &[Held]) {
    let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else { return };
    for h in all.iter().filter(|h| h.paused) {
        ask(&bus, "ThawUnit", (h.unit.as_str(),).to_variant()).await;
    }
    for h in all {
        ask(&bus, "SetUnitProperties", weights(&h.unit, NOT_SET, NOT_SET)).await;
    }
}

// ------------------------------------------------------------------ memory

fn meminfo(names: [&str; 4]) -> [u64; 4] {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    names.map(|n| text.lines().find_map(|l| l.strip_prefix(n)?.strip_prefix(':')?.trim().split(' ').next()?.parse::<u64>().ok()).unwrap_or(0) << 10)
}

pub fn available() -> u64 {
    meminfo(["MemAvailable", "", "", ""])[0]
}

/// Compresses the memory of the ones on hold, and of the others what they have not used lately. It comes back
/// by itself when they ask for it.
pub fn empty(all: &[Held], stop: &AtomicBool) {
    // Behind everybody: the game is probably loading
    unsafe { libc::setpriority(libc::PRIO_PROCESS, libc::syscall(libc::SYS_gettid) as u32, 15) };
    let room = || {
        let [free, total, swap, swap_total] = meminfo(["MemAvailable", "MemTotal", "SwapFree", "SwapTotal"]);
        (free as f64) < total as f64 * ENOUGH && swap as f64 > swap_total as f64 * SWAP_LEFT
    };
    let (mut order, rest): (Vec<&Held>, Vec<&Held>) = all.iter().partition(|h| h.paused);
    order.extend(rest);
    for h in order {
        let now = std::fs::read_to_string(h.folder.join("memory.current")).ok().and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0);
        let mut left = if h.paused { now / 20 * 19 } else { now / 2 };
        while left > 4 << 20 && !stop.load(Relaxed) && room() {
            let piece = left.min(PIECE);
            // It says no when there is nothing else to take
            if std::fs::write(h.folder.join("memory.reclaim"), piece.to_string()).is_err() {
                break;
            }
            left -= piece;
        }
    }
    unsafe { libc::setpriority(libc::PRIO_PROCESS, libc::syscall(libc::SYS_gettid) as u32, 0) };
}

// ------------------------------------------------------------ if it goes wrong

/// The units that have to be let go, one on each line.
fn list() -> PathBuf {
    glib::user_runtime_dir().join("miau-juego.list")
}

const UNDO: &str = r#"
[ -s "$1" ] || exit 0
while IFS= read -r unit; do
    systemctl --user thaw "$unit"
    systemctl --user set-property --runtime "$unit" CPUWeight= IOWeight=
done < "$1"
rm -f "$1"
"#;

pub fn write_down(all: &[Held]) {
    let file = list();
    if all.is_empty() {
        let _ = std::fs::remove_file(file);
        return;
    }
    let text: String = all.iter().map(|h| format!("{}\n", h.unit)).collect();
    let _ = std::fs::write(file, text);
}

fn undo(before: &str, file: &Path, input: Stdio) -> std::io::Result<Child> {
    Command::new("sh").args(["-c", &format!("{before}{UNDO}"), "miau-juego"]).arg(file).stdin(input).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
}

/// Another process may have left them, before this one.
pub fn undo_leftovers() {
    let file = list();
    if file.exists() {
        if let Ok(mut child) = undo("", &file, Stdio::null()) {
            std::thread::spawn(move || child.wait());
        }
    }
}

/// Waits for the shell to end, however that happens, and lets go of what is still on the list.
pub struct Guard(Child, Option<ChildStdin>);

impl Guard {
    pub fn new() -> Option<Self> {
        // It hears nothing until the other end of the pipe is closed
        let mut child = undo("trap '' TERM INT HUP\ncat >/dev/null\n", &list(), Stdio::piped()).ok()?;
        let input = child.stdin.take();
        let mut guard = Self(child, input);
        if let Some(input) = &mut guard.1 {
            let _ = input.flush();
        }
        Some(guard)
    }
}

impl Drop for Guard {
    /// The list is gone by now, and there will be nothing to do.
    fn drop(&mut self) {
        self.1 = None;
        let _ = self.0.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_of_systemd() {
        let v = weights("app-x.scope", IDLE, 10);
        assert_eq!(v.type_().as_str(), "(sba(sv))");
        assert_eq!(v.child_value(2).child_value(0).child_value(1).as_variant().and_then(|v| v.get::<u64>()), Some(0));
    }

    #[test]
    fn the_memory_is_read() {
        let [free, total, ..] = meminfo(["MemAvailable", "MemTotal", "SwapFree", "SwapTotal"]);
        assert!(free > 0 && total > free);
    }
}
