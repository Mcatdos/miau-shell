use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;

const EV_KEY: u16 = 0x01;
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

extern "C" {
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
}

/// Lightweight read-only evdev Meta/Windows tap listener.
/// Triggers ONLY when Left/Right Meta is pressed and released WITHOUT any other key
/// pressed in between — so Meta+Tab, Meta+D, Meta+L, etc. keep working untouched!
pub struct MetaKeyListener {
    pub trigger_count: Arc<AtomicU64>,
}

impl MetaKeyListener {
    pub fn start() -> Self {
        let trigger_count = Arc::new(AtomicU64::new(0));
        let tc = trigger_count.clone();

        thread::spawn(move || {
            let mut files = open_keyboard_devices();
            if files.is_empty() {
                return;
            }

            let mut meta_down = false;
            let mut other_key_used = false;
            let mut buf = [0u8; std::mem::size_of::<InputEvent>()];

            loop {
                let mut pfds: Vec<PollFd> = files
                    .iter()
                    .map(|f| PollFd {
                        fd: f.as_raw_fd(),
                        events: POLLIN,
                        revents: 0,
                    })
                    .collect();

                let ret = unsafe { poll(pfds.as_mut_ptr(), pfds.len(), 1000) };
                if ret <= 0 {
                    continue;
                }

                for (i, pfd) in pfds.iter().enumerate() {
                    if (pfd.revents & POLLIN) == 0 {
                        continue;
                    }
                    if files[i].read_exact(&mut buf).is_err() {
                        continue;
                    }
                    let ev: InputEvent = unsafe { std::ptr::read_unaligned(buf.as_ptr() as *const InputEvent) };
                    if ev.type_ != EV_KEY {
                        continue;
                    }

                    let is_meta = ev.code == KEY_LEFTMETA || ev.code == KEY_RIGHTMETA;
                    match ev.value {
                        1 => {
                            // Key press
                            if is_meta {
                                meta_down = true;
                                other_key_used = false;
                            } else if meta_down {
                                other_key_used = true;
                            }
                        }
                        0 => {
                            // Key release
                            if is_meta {
                                if meta_down && !other_key_used {
                                    tc.fetch_add(1, Ordering::Relaxed);
                                }
                                meta_down = false;
                                other_key_used = false;
                            }
                        }
                        _ => {}
                    }
                }
            }
        });

        Self { trigger_count }
    }

    pub fn count(&self) -> u64 {
        self.trigger_count.load(Ordering::Relaxed)
    }
}

/// Opens all `/dev/input/event*` devices that look like keyboards (checks sysfs EV/KEY bits).
fn open_keyboard_devices() -> Vec<File> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/dev/input") else {
        return out;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("event") {
            continue;
        }
        // Check sysfs key capability to filter for real keyboards (has KEY_LEFTMETA bit 125)
        let cap_path = format!("/sys/class/input/{name}/device/capabilities/key");
        let is_kbd = fs::read_to_string(&cap_path)
            .map(|s| {
                // Keyboards have long key capability bitmasks (multiple hex words)
                s.split_whitespace().count() >= 3
            })
            .unwrap_or(false);
        if !is_kbd {
            continue;
        }
        if let Ok(f) = File::open(e.path()) {
            out.push(f);
        }
    }
    out
}
