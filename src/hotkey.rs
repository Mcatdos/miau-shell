use gtk4::gio;
use gtk4::prelude::*;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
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

extern "C" {
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
}

struct OpenedKbd {
    path: PathBuf,
    dev_ino: (u64, u64),
    file: File,
}

/// Hotplug-safe evdev + KWin D-Bus (`org.kde.PlasmaShell.activateLauncherMenu`) Meta/Windows tap listener.
/// - Automatically recovers from suspend/resume and USB/Bluetooth keyboard reconnects (NO deleted-fd busy loop!).
/// - Triggers Launcher ONLY on a clean Meta press+release without other keys pressed in between
///   (so Meta+Tab, Meta+D, Meta+L, etc. keep working untouched).
/// - Also listens for `Meta + V` (`Win + V`) to toggle the Liquid Glass Clipboard History popup!
pub struct MetaKeyListener {
    pub trigger_count: Arc<AtomicU64>,
    pub clipboard_trigger_count: Arc<AtomicU64>,
    _dbus_owner: Option<gio::OwnerId>,
}

impl MetaKeyListener {
    pub fn start() -> Self {
        let trigger_count = Arc::new(AtomicU64::new(0));
        let clipboard_trigger_count = Arc::new(AtomicU64::new(0));

        // 1. Hotplug-aware evdev background thread (recovers cleanly from suspend/resume & USB reconnect!)
        let tc_evdev = trigger_count.clone();
        let cc_evdev = clipboard_trigger_count.clone();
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
                                } else if meta_down {
                                    other_key_used = true;
                                    if ev.code == KEY_V {
                                        cc_evdev.fetch_add(1, Ordering::Relaxed);
                                    }
                                }
                            }
                            0 => {
                                if is_meta {
                                    if meta_down && !other_key_used {
                                        tc_evdev.fetch_add(1, Ordering::Relaxed);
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
        let dbus_owner = register_kwin_launcher_dbus(trigger_count.clone());

        Self {
            trigger_count,
            clipboard_trigger_count,
            _dbus_owner: dbus_owner,
        }
    }

    pub fn count(&self) -> u64 {
        self.trigger_count.load(Ordering::Relaxed)
    }

    pub fn clipboard_count(&self) -> u64 {
        self.clipboard_trigger_count.load(Ordering::Relaxed)
    }
}

fn register_kwin_launcher_dbus(tc: Arc<AtomicU64>) -> Option<gio::OwnerId> {
    let node_info = gio::DBusNodeInfo::for_xml(PLASMASHELL_XML).ok()?;
    let iface_info = node_info.lookup_interface("org.kde.PlasmaShell")?;
    let reg_slot: std::rc::Rc<std::cell::RefCell<Option<gio::RegistrationId>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));

    let owner_id = gio::bus_own_name(
        gio::BusType::Session,
        "org.kde.plasmashell",
        gio::BusNameOwnerFlags::ALLOW_REPLACEMENT,
        move |conn, _name| {
            let tc_c = tc.clone();
            if let Ok(reg_id) = conn
                .register_object("/PlasmaShell", &iface_info)
                .method_call(move |_conn, _sender, _path, _iface, method, _params, inv| {
                    if method == "activateLauncherMenu" {
                        tc_c.fetch_add(1, Ordering::Relaxed);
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
    Some(owner_id)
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
