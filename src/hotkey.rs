use gtk4::{gio, glib};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

const EV_KEY: u16 = 0x01;
const KEY_V: u16 = 47;
const KEY_LEFTMETA: u16 = 125;
const KEY_RIGHTMETA: u16 = 126;

#[repr(C)]
#[derive(Clone, Copy)]
struct InputEvent {
    tv_sec: i64,
    tv_usec: i64,
    type_: u16,
    code: u16,
    value: i32,
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

const POLLIN: i16 = 0x0001;
const POLLERR: i16 = 0x0008;
const POLLHUP: i16 = 0x0010;
const POLLNVAL: i16 = 0x0020;

const PLASMASHELL_XML: &str = r#"
<node>
  <interface name='org.kde.PlasmaShell'>
    <method name='activateLauncherMenu'/>
  </interface>
</node>
"#;

/// `struct input_mask`
#[repr(C)]
struct InputMask {
    kind: u32,
    size: u32,
    codes: u64,
}

const EVIOCSMASK: std::ffi::c_ulong = 0x4010_4593;

/// Asks the kernel for the keys only. A mouse has buttons too, and otherwise it would wake us up with each
/// movement, hundreds of times per second.
fn only_keys(file: &File) {
    // One bit for each kind of event: as the kind 0, it says which kinds are let through
    let kinds: u64 = 1 << EV_KEY;
    let mask = InputMask { kind: 0, size: 8, codes: &kinds as *const u64 as u64 };
    // Safety: the kernel copies it before returning. Older ones say no, and send everything
    unsafe { ioctl(file.as_raw_fd(), EVIOCSMASK, &mask as *const InputMask) };
}

extern "C" {
    fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
}

struct OpenedKbd {
    path: PathBuf,
    dev_ino: (u64, u64),
    file: File,
}

/// What was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    /// Meta is down: maybe the first half of `Launcher`.
    Soon,
    /// Meta, pressed and released alone.
    Launcher,
    /// Meta + V.
    Clipboard,
}

/// Who says it. Both notice the same press, one a bit later than the other.
#[derive(Clone, Copy)]
pub enum Source {
    Keyboard,
    Desktop,
    /// As one of the shortcuts of System Settings.
    Shortcut,
}

/// Tells presses from echoes. A second press is never too fast: each source counts its own, and only
/// going beyond what was already done is something new.
#[derive(Default)]
struct Presses {
    from: [u32; 3],
    done: u32,
    last: Option<Instant>,
}

impl Presses {
    fn is_new(&mut self, source: Source, now: Instant) -> bool {
        if self.last.is_none_or(|t| now.duration_since(t) > Duration::from_millis(900)) {
            // One of the two may have missed some: they start even again
            *self = Self::default();
        }
        self.last = Some(now);
        let count = &mut self.from[source as usize];
        *count += 1;
        let new = *count > self.done;
        self.done = self.done.max(*count);
        new
    }
}

thread_local! {
    static LISTENER: RefCell<Option<Rc<dyn Fn(Tap)>>> = const { RefCell::new(None) };
    static PRESSES: RefCell<[Presses; 2]> = RefCell::default();
}

/// Call on the main thread.
pub fn heard(tap: Tap, source: Source) {
    let new = match tap {
        Tap::Soon => true,
        Tap::Launcher => PRESSES.with_borrow_mut(|p| p[0].is_new(source, Instant::now())),
        Tap::Clipboard => PRESSES.with_borrow_mut(|p| p[1].is_new(source, Instant::now())),
    };
    if let Some(listener) = LISTENER.with_borrow(|l| l.clone()).filter(|_| new) {
        listener(tap);
    }
}

fn tell(tap: Tap) {
    glib::MainContext::default().invoke_with_priority(glib::Priority::HIGH, move || heard(tap, Source::Keyboard));
}

/// Hotplug-safe evdev + KWin D-Bus (`org.kde.PlasmaShell.activateLauncherMenu`) Meta/Windows tap listener.
/// - Automatically recovers from suspend/resume and USB/Bluetooth keyboard reconnects (NO deleted-fd busy loop!).
/// - Triggers Launcher ONLY on a clean Meta press+release without other keys pressed in between
///   (so Meta+Tab, Meta+D, Meta+L, etc. keep working untouched).
/// - Also listens for `Meta + V` (`Win + V`) to toggle the Liquid Glass Clipboard History popup!
pub fn listen(on_tap: impl Fn(Tap) + 'static) {
    LISTENER.set(Some(Rc::new(on_tap)));

    // 1. Hotplug-aware evdev background thread (recovers cleanly from suspend/resume & USB reconnect!)
    thread::spawn(move || {
        let mut devices: Vec<OpenedKbd> = open_keyboard_devices();
        let mut last_rescan = Instant::now();
        let mut meta_down = false;
        let mut other_key_used = false;
        let mut buf = [0u8; std::mem::size_of::<InputEvent>()];

        loop {
            // If no keyboards currently open (e.g. mid-resume), wait gently and rescan
            if devices.is_empty() {
                thread::sleep(Duration::from_millis(500));
                devices = open_keyboard_devices();
                last_rescan = Instant::now();
                meta_down = false;
                other_key_used = false;
                continue;
            }

            let mut pfds: Vec<PollFd> = devices
                .iter()
                .map(|d| PollFd {
                    fd: d.file.as_raw_fd(),
                    events: POLLIN,
                    revents: 0,
                })
                .collect();

            let ret = unsafe { poll(pfds.as_mut_ptr(), pfds.len(), 1000) };

            let mut had_dead_fd = false;
            if ret > 0 {
                for (i, pfd) in pfds.iter().enumerate() {
                    if (pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 {
                        had_dead_fd = true;
                        continue;
                    }
                    if (pfd.revents & POLLIN) == 0 {
                        continue;
                    }
                    if devices[i].file.read_exact(&mut buf).is_err() {
                        had_dead_fd = true;
                        continue;
                    }
                    let ev: InputEvent =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr() as *const InputEvent) };
                    if ev.type_ != EV_KEY {
                        continue;
                    }

                    let is_meta = ev.code == KEY_LEFTMETA || ev.code == KEY_RIGHTMETA;
                    match ev.value {
                        1 => {
                            if is_meta {
                                meta_down = true;
                                other_key_used = false;
                                tell(Tap::Soon);
                            } else if meta_down {
                                other_key_used = true;
                                if ev.code == KEY_V {
                                    tell(Tap::Clipboard);
                                }
                            }
                        }
                        0 => {
                            if is_meta {
                                if meta_down && !other_key_used {
                                    tell(Tap::Launcher);
                                }
                                meta_down = false;
                                other_key_used = false;
                            }
                        }
                        _ => {}
                    }
                }
            }

            // Immediately drop dead/unplugged FDs & rescan, or gently check every 2.5s for hotplugged keyboards!
            if had_dead_fd {
                devices = open_keyboard_devices();
                last_rescan = Instant::now();
                meta_down = false;
                other_key_used = false;
                // Brief pause if a device is mid-teardown to prevent tight retry loops
                thread::sleep(Duration::from_millis(120));
            } else if last_rescan.elapsed() >= Duration::from_millis(2500) {
                last_rescan = Instant::now();
                if sync_keyboard_devices(&mut devices) {
                    meta_down = false;
                    other_key_used = false;
                }
            }
        }
    });

    // 2. Native KWin 6 D-Bus Meta-key receiver (`org.kde.PlasmaShell.activateLauncherMenu`):
    //    KWin calls this automatically whenever the user taps Meta/Windows alone!
    register_kwin_launcher_dbus();
}

fn register_kwin_launcher_dbus() {
    let node_info = gio::DBusNodeInfo::for_xml(PLASMASHELL_XML).ok();
    let Some(iface_info) = node_info.and_then(|n| n.lookup_interface("org.kde.PlasmaShell")) else {
        return;
    };
    let reg_slot: std::rc::Rc<std::cell::RefCell<Option<gio::RegistrationId>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));

    gio::bus_own_name(
        gio::BusType::Session,
        "org.kde.plasmashell",
        gio::BusNameOwnerFlags::ALLOW_REPLACEMENT,
        move |conn, _name| {
            if let Ok(reg_id) = conn
                .register_object("/PlasmaShell", &iface_info)
                .method_call(move |_conn, _sender, _path, _iface, method, _params, inv| {
                    if method == "activateLauncherMenu" {
                        heard(Tap::Launcher, Source::Desktop);
                    }
                    inv.return_value(None);
                })
                .build()
            {
                *reg_slot.borrow_mut() = Some(reg_id);
            }
        },
        |_conn, _name| {},
        |_conn, _name| {},
    );
}

fn list_keyboard_candidates() -> Vec<(PathBuf, (u64, u64))> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/dev/input") else {
        return out;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("event") {
            continue;
        }
        let cap_path = format!("/sys/class/input/{name}/device/capabilities/key");
        let is_kbd = fs::read_to_string(&cap_path)
            .map(|s| s.split_whitespace().count() >= 3)
            .unwrap_or(false);
        if !is_kbd {
            continue;
        }
        let path = e.path();
        if let Ok(meta) = fs::metadata(&path) {
            out.push((path, (meta.dev(), meta.ino())));
        }
    }
    out
}

/// Opens all `/dev/input/event*` devices that look like keyboards.
fn open_keyboard_devices() -> Vec<OpenedKbd> {
    let mut out = Vec::new();
    for (path, dev_ino) in list_keyboard_candidates() {
        if let Ok(file) = File::open(&path) {
            only_keys(&file);
            out.push(OpenedKbd {
                path,
                dev_ino,
                file,
            });
        }
    }
    out
}

/// Incrementally adds newly plugged keyboards and drops unplugged/replaced ones without disturbing live ones.
/// Returns `true` if the set of open keyboard devices changed.
fn sync_keyboard_devices(current: &mut Vec<OpenedKbd>) -> bool {
    let candidates = list_keyboard_candidates();
    let cand_map: HashMap<PathBuf, (u64, u64)> = candidates.iter().cloned().collect();

    let prev_len = current.len();
    current.retain(|d| cand_map.get(&d.path).copied() == Some(d.dev_ino));
    let mut changed = current.len() != prev_len;

    for (path, dev_ino) in candidates {
        let already_open = current
            .iter()
            .any(|d| d.path == path && d.dev_ino == dev_ino);
        if !already_open {
            if let Ok(file) = File::open(&path) {
                only_keys(&file);
                current.push(OpenedKbd {
                    path,
                    dev_ino,
                    file,
                });
                changed = true;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echoes_are_not_presses() {
        let (mut p, start) = (Presses::default(), Instant::now());
        let mut at = |ms: u64, source| p.is_new(source, start + Duration::from_millis(ms));
        use Source::{Desktop, Keyboard};
        assert!(at(0, Keyboard) && !at(6, Desktop));
        // Three in a row, as fast as they come, with the second echo after the third press
        assert!(at(90, Keyboard) && at(150, Keyboard));
        assert!(!at(155, Desktop) && !at(160, Desktop));
        // Only one of them notices
        assert!(at(300, Desktop) && at(400, Desktop) && !at(410, Keyboard));
        assert!(at(5000, Keyboard) && !at(5010, Desktop) && at(5100, Desktop) && !at(5101, Keyboard));
    }
}
