use gtk4::glib;
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use wayland_client::protocol::wl_registry;
use wayland_client::{backend::WaylandError, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols_plasma::plasma_window_management::client::{
    org_kde_plasma_window::{self, OrgKdePlasmaWindow},
    org_kde_plasma_window_management::{self, OrgKdePlasmaWindowManagement},
};

const STATE_ACTIVE: u32 = 0x1;
const STATE_MINIMIZED: u32 = 0x2;
const STATE_FULLSCREEN: u32 = 0x8;
const STATE_DEMANDS_ATTENTION: u32 = 0x80;
const STATE_SKIP_TASKBAR: u32 = 0x1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenWindow {
    pub id: String,
    pub title: String,
    pub app_id: String,
    pub icon_name: String,
    pub active: bool,
    pub minimized: bool,
    pub urgent: bool,
    pub skip_taskbar: bool,
    pub fullscreen: bool,
    /// Service and path of its menus, if it gives them away.
    pub menu: Option<(String, String)>,
}

/// Where a window is and whose it is. It changes with every step of whoever drags it, and nobody is told.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub id: String,
    pub title: String,
    pub app_id: String,
    pub pid: u32,
    pub active: bool,
    pub minimized: bool,
    pub fullscreen: bool,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug)]
pub enum WindowCmd {
    ToggleOrActivate(String),
    Activate(String),
    Close(String),
    ToggleShowDesktopFallback,
}

thread_local! {
    static LISTENER: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Notes a change and tells the interface about it. Some programs change their title all the time: what
/// comes together is told only once.
fn changed(version: &AtomicU64) {
    static WAITING: AtomicBool = AtomicBool::new(false);
    version.fetch_add(1, Ordering::Release);
    if !WAITING.swap(true, Ordering::AcqRel) {
        glib::MainContext::default().invoke(|| {
            glib::timeout_add_local_once(Duration::from_millis(30), || {
                WAITING.store(false, Ordering::Release);
                if let Some(listener) = LISTENER.with_borrow(|l| l.clone()) {
                    listener();
                }
            });
        });
    }
}

pub struct WindowTracker {
    pub windows: Arc<Mutex<Vec<OpenWindow>>>,
    pub version: Arc<AtomicU64>,
    pub showing_desktop: Arc<AtomicBool>,
    places: Arc<Mutex<Vec<Place>>>,
    cmd_tx: Sender<WindowCmd>,
}

impl WindowTracker {
    pub fn start() -> Self {
        let windows = Arc::new(Mutex::new(Vec::new()));
        let version = Arc::new(AtomicU64::new(0));
        let showing_desktop = Arc::new(AtomicBool::new(
            query_kwin_showing_desktop().unwrap_or(false),
        ));
        let places = Arc::new(Mutex::new(Vec::new()));
        let (cmd_tx, cmd_rx) = mpsc::channel();

        // Live-sync `showing_desktop` via KWin D-Bus signal (tracks button clicks, Meta+D, and window focus!)
        subscribe_kwin_showing_desktop(showing_desktop.clone(), version.clone());

        let w_clone = windows.clone();
        let v_clone = version.clone();
        let sd_clone = showing_desktop.clone();
        let p_clone = places.clone();
        thread::spawn(move || {
            if run_kwin_wayland_tracker(w_clone.clone(), p_clone, v_clone.clone(), sd_clone.clone(), &cmd_rx)
                .is_err()
            {
                // Fallback to Hyprland IPC if running under Hyprland
                run_hyprland_tracker(w_clone, v_clone, &cmd_rx);
            }
        });

        Self {
            windows,
            version,
            showing_desktop,
            places,
            cmd_tx,
        }
    }

    /// All the windows, the ones that are not in the taskbar too.
    pub fn places(&self) -> Vec<Place> {
        self.places.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// `run` is called now and after every change, on the main thread.
    pub fn listen(run: impl Fn() + 'static) {
        run();
        LISTENER.set(Some(Rc::new(run)));
    }

    pub fn is_showing_desktop(&self) -> bool {
        self.showing_desktop.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> (u64, Vec<OpenWindow>) {
        let ver = self.version.load(Ordering::Acquire);
        let list = self
            .windows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        (ver, list)
    }

    pub fn toggle_or_activate(&self, id: &str) {
        let _ = self.cmd_tx.send(WindowCmd::ToggleOrActivate(id.to_string()));
    }

    /// Always focuses and unminimizes the chosen window (used when clicking a window preview card).
    pub fn activate(&self, id: &str) {
        let _ = self.cmd_tx.send(WindowCmd::Activate(id.to_string()));
    }

    pub fn close(&self, id: &str) {
        let _ = self.cmd_tx.send(WindowCmd::Close(id.to_string()));
    }

    /// Toggles "Show Desktop" (minimizes all open windows to reveal the desktop; clicking again
    /// restores the exact previously open windows). Uses KWin 6 D-Bus `org.kde.KWin /KWin showDesktop`
    /// with seamless fallback to Wayland window-state minimize/restore.
    pub fn toggle_show_desktop(&self) {
        let tx_fb = self.cmd_tx.clone();
        let sd = self.showing_desktop.clone();
        let ver = self.version.clone();
        thread::spawn(move || {
            if let Some(next_state) = kwin_toggle_show_desktop_dbus() {
                sd.store(next_state, Ordering::Release);
                changed(&ver);
            } else {
                let _ = tx_fb.send(WindowCmd::ToggleShowDesktopFallback);
            }
        });
    }
}

/// Queries KWin 6's `org.kde.KWin.showingDesktop` property synchronously (fast ~0.5 ms local D-Bus).
pub fn query_kwin_showing_desktop() -> Option<bool> {
    use gtk4::gio;
    use gtk4::prelude::*;
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let reply = conn
        .call_sync(
            Some("org.kde.KWin"),
            "/KWin",
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&("org.kde.KWin", "showingDesktop").to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            400,
            gio::Cancellable::NONE,
        )
        .ok()?;
    let inner = reply.child_value(0).get::<gtk4::glib::Variant>()?;
    inner.get::<bool>()
}

fn kwin_toggle_show_desktop_dbus() -> Option<bool> {
    use gtk4::gio;
    use gtk4::prelude::*;
    let cur = query_kwin_showing_desktop()?;
    let next = !cur;
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    conn.call_sync(
        Some("org.kde.KWin"),
        "/KWin",
        "org.kde.KWin",
        "showDesktop",
        Some(&(next,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        600,
        gio::Cancellable::NONE,
    )
    .ok()?;
    Some(next)
}

/// Subscribes to KWin's `showingDesktopChanged` D-Bus signal so the taskbar Show Desktop button
/// stays live-synced even with `Meta+D` or window activations!
fn subscribe_kwin_showing_desktop(showing_desktop: Arc<AtomicBool>, version: Arc<AtomicU64>) {
    use gtk4::gio;
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return;
    };
    conn.signal_subscribe(
        Some("org.kde.KWin"),
        Some("org.kde.KWin"),
        Some("showingDesktopChanged"),
        Some("/KWin"),
        None,
        gio::DBusSignalFlags::NONE,
        move |_, _, _, _, _, params| {
            let showing = if params.n_children() > 0 {
                params
                    .child_value(0)
                    .get::<bool>()
                    .or_else(query_kwin_showing_desktop)
                    .unwrap_or(false)
            } else {
                query_kwin_showing_desktop().unwrap_or(false)
            };
            showing_desktop.store(showing, Ordering::Release);
            changed(&version);
        },
    );
}

// ------------------------------------------------------------------ KWin Wayland backend

struct PlasmaEntry {
    proxy: OrgKdePlasmaWindow,
    info: OpenWindow,
    pid: u32,
    /// Left, top, width and height.
    area: (i32, i32, i32, i32),
}

struct PlasmaWaylandState {
    manager: Option<OrgKdePlasmaWindowManagement>,
    order: Vec<String>,
    entries: HashMap<String, PlasmaEntry>,
    shared_windows: Arc<Mutex<Vec<OpenWindow>>>,
    shared_places: Arc<Mutex<Vec<Place>>>,
    shared_version: Arc<AtomicU64>,
    dirty: bool,
    moved: bool,
}

impl PlasmaWaylandState {
    fn sync_shared(&mut self) {
        if self.dirty || self.moved {
            self.moved = false;
            let place = |e: &PlasmaEntry| {
                let (i, (x, y, w, h)) = (&e.info, e.area);
                let (id, title, app_id) = (i.id.clone(), i.title.clone(), i.app_id.clone());
                Place { id, title, app_id, pid: e.pid, active: i.active, minimized: i.minimized, fullscreen: i.fullscreen, x, y, w, h }
            };
            let places = self.order.iter().filter_map(|k| self.entries.get(k)).map(place).collect();
            *self.shared_places.lock().unwrap_or_else(|e| e.into_inner()) = places;
        }
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let list: Vec<OpenWindow> = self
            .order
            .iter()
            .filter_map(|k| self.entries.get(k).map(|e| e.info.clone()))
            .filter(|w| {
                !w.skip_taskbar
                    && !w.app_id.eq_ignore_ascii_case("dev.obed.MiauShell")
                    && !w.app_id.eq_ignore_ascii_case("miau-shell")
                    && !w.title.starts_with("MiauShell")
            })
            .collect();
        *self.shared_windows.lock().unwrap_or_else(|e| e.into_inner()) = list;
        changed(&self.shared_version);
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for PlasmaWaylandState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            if interface == "org_kde_plasma_window_management" {
                let bind_ver = version.min(18);
                let mgr = registry.bind::<OrgKdePlasmaWindowManagement, _, _>(
                    name,
                    bind_ver,
                    qh,
                    (),
                );
                state.manager = Some(mgr);
            }
        }
    }
}

impl Dispatch<OrgKdePlasmaWindowManagement, ()> for PlasmaWaylandState {
    fn event(
        state: &mut Self,
        mgr: &OrgKdePlasmaWindowManagement,
        event: org_kde_plasma_window_management::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            org_kde_plasma_window_management::Event::WindowWithUuid { id: _, uuid } => {
                if state.entries.contains_key(&uuid) {
                    return;
                }
                let proxy = mgr.get_window_by_uuid(uuid.clone(), qh, uuid.clone());
                state.order.push(uuid.clone());
                state.entries.insert(
                    uuid.clone(),
                    PlasmaEntry {
                        proxy,
                        info: OpenWindow {
                            id: uuid,
                            title: String::new(),
                            app_id: String::new(),
                            icon_name: String::new(),
                            active: false,
                            minimized: false,
                            urgent: false,
                            skip_taskbar: false,
                            fullscreen: false,
                            menu: None,
                        },
                        pid: 0,
                        area: Default::default(),
                    },
                );
                state.dirty = true;
            }
            org_kde_plasma_window_management::Event::Window { id } => {
                // Only used if compositor is older than v13
                if mgr.version() >= 13 {
                    return;
                }
                let key = format!("id-{id}");
                if state.entries.contains_key(&key) {
                    return;
                }
                let proxy = mgr.get_window(id, qh, key.clone());
                state.order.push(key.clone());
                state.entries.insert(
                    key.clone(),
                    PlasmaEntry {
                        proxy,
                        info: OpenWindow {
                            id: key,
                            title: String::new(),
                            app_id: String::new(),
                            icon_name: String::new(),
                            active: false,
                            minimized: false,
                            urgent: false,
                            skip_taskbar: false,
                            fullscreen: false,
                            menu: None,
                        },
                        pid: 0,
                        area: Default::default(),
                    },
                );
                state.dirty = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<OrgKdePlasmaWindow, String> for PlasmaWaylandState {
    fn event(
        state: &mut Self,
        proxy: &OrgKdePlasmaWindow,
        event: org_kde_plasma_window::Event,
        key: &String,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            org_kde_plasma_window::Event::TitleChanged { title } => {
                if let Some(e) = state.entries.get_mut(key) {
                    if e.info.title != title {
                        e.info.title = title;
                        state.dirty = true;
                    }
                }
            }
            org_kde_plasma_window::Event::AppIdChanged { app_id } => {
                if let Some(e) = state.entries.get_mut(key) {
                    if e.info.app_id != app_id {
                        e.info.app_id = app_id;
                        state.dirty = true;
                    }
                }
            }
            org_kde_plasma_window::Event::ThemedIconNameChanged { name } => {
                if let Some(e) = state.entries.get_mut(key) {
                    if e.info.icon_name != name {
                        e.info.icon_name = name;
                        state.dirty = true;
                    }
                }
            }
            org_kde_plasma_window::Event::StateChanged { flags } => {
                if let Some(e) = state.entries.get_mut(key) {
                    let active = (flags & STATE_ACTIVE) != 0;
                    let minimized = (flags & STATE_MINIMIZED) != 0;
                    let urgent = (flags & STATE_DEMANDS_ATTENTION) != 0;
                    let skip_taskbar = (flags & STATE_SKIP_TASKBAR) != 0;
                    let fullscreen = (flags & STATE_FULLSCREEN) != 0;
                    if e.info.active != active
                        || e.info.minimized != minimized
                        || e.info.urgent != urgent
                        || e.info.skip_taskbar != skip_taskbar
                        || e.info.fullscreen != fullscreen
                    {
                        e.info.active = active;
                        e.info.minimized = minimized;
                        e.info.urgent = urgent;
                        e.info.skip_taskbar = skip_taskbar;
                        e.info.fullscreen = fullscreen;
                        state.dirty = true;
                    }
                }
            }
            org_kde_plasma_window::Event::PidChanged { pid } => {
                if let Some(e) = state.entries.get_mut(key) {
                    e.pid = pid;
                    state.moved = true;
                }
            }
            org_kde_plasma_window::Event::Geometry { x, y, width, height } => {
                if let Some(e) = state.entries.get_mut(key) {
                    let area = (x, y, width as i32, height as i32);
                    // Some games cover the screen without saying that they are in full screen, and the ones that
                    // are not being dragged change of screen at once
                    state.dirty |= if e.info.active { (area.2, area.3) != (e.area.2, e.area.3) } else { area != e.area };
                    e.area = area;
                    state.moved = true;
                }
            }
            org_kde_plasma_window::Event::ApplicationMenu { service_name, object_path } => {
                if let Some(e) = state.entries.get_mut(key) {
                    e.info.menu = Some((service_name, object_path)).filter(|(s, p)| !s.is_empty() && !p.is_empty());
                    state.dirty = true;
                }
            }
            org_kde_plasma_window::Event::Unmapped => {
                state.entries.remove(key);
                state.order.retain(|k| k != key);
                proxy.destroy();
                state.dirty = true;
            }
            _ => {}
        }
    }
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

fn run_kwin_wayland_tracker(
    shared_windows: Arc<Mutex<Vec<OpenWindow>>>,
    shared_places: Arc<Mutex<Vec<Place>>>,
    shared_version: Arc<AtomicU64>,
    showing_desktop: Arc<AtomicBool>,
    cmd_rx: &Receiver<WindowCmd>,
) -> Result<(), ()> {
    let conn = Connection::connect_to_env().map_err(|_| ())?;
    let display = conn.display();
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();

    let mut state = PlasmaWaylandState {
        manager: None,
        order: Vec::new(),
        entries: HashMap::new(),
        shared_windows,
        shared_places,
        shared_version,
        dirty: false,
        moved: false,
    };

    let _registry = display.get_registry(&qh, ());
    queue.roundtrip(&mut state).map_err(|_| ())?;

    if state.manager.is_none() {
        return Err(());
    }

    // Second roundtrip populates initial windows & metadata
    let _ = queue.roundtrip(&mut state);
    state.sync_shared();

    let mut fallback_minimized: Vec<String> = Vec::new();
    loop {
        // 1. Handle UI commands (activate / minimize / close / fallback show-desktop)
        let mut sent_req = false;
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                WindowCmd::ToggleOrActivate(id) => {
                    if let Some(entry) = state.entries.get(&id) {
                        if entry.info.active && !entry.info.minimized {
                            entry.proxy.set_state(STATE_MINIMIZED, STATE_MINIMIZED);
                        } else {
                            entry
                                .proxy
                                .set_state(STATE_ACTIVE | STATE_MINIMIZED, STATE_ACTIVE);
                        }
                        sent_req = true;
                    }
                }
                WindowCmd::Activate(id) => {
                    if let Some(entry) = state.entries.get(&id) {
                        entry
                            .proxy
                            .set_state(STATE_ACTIVE | STATE_MINIMIZED, STATE_ACTIVE);
                        sent_req = true;
                    }
                }
                WindowCmd::Close(id) => {
                    if let Some(entry) = state.entries.get(&id) {
                        entry.proxy.close();
                        sent_req = true;
                    }
                }
                WindowCmd::ToggleShowDesktopFallback => {
                    if !fallback_minimized.is_empty() {
                        for wid in fallback_minimized.drain(..) {
                            if let Some(entry) = state.entries.get(&wid) {
                                entry.proxy.set_state(STATE_MINIMIZED, 0);
                                sent_req = true;
                            }
                        }
                        showing_desktop.store(false, Ordering::Release);
                        state.dirty = true;
                    } else {
                        for (wid, entry) in &state.entries {
                            if !entry.info.skip_taskbar && !entry.info.minimized {
                                entry.proxy.set_state(STATE_MINIMIZED, STATE_MINIMIZED);
                                fallback_minimized.push(wid.clone());
                                sent_req = true;
                            }
                        }
                        showing_desktop.store(!fallback_minimized.is_empty(), Ordering::Release);
                        state.dirty = true;
                    }
                }
            }
        }
        if sent_req {
            let _ = conn.flush();
        }

        // 2. Dispatch pending Wayland events & wait up to 50ms for new ones
        let _ = queue.dispatch_pending(&mut state);
        state.sync_shared();
        let _ = conn.flush();

        if let Some(guard) = conn.prepare_read() {
            let fd = guard.connection_fd().as_raw_fd();
            let mut pfd = PollFd {
                fd,
                events: POLLIN,
                revents: 0,
            };
            let ret = unsafe { poll(&mut pfd as *mut PollFd, 1, 100) };
            if ret > 0 && (pfd.revents & POLLIN) != 0 {
                match guard.read() {
                    Ok(_) => {}
                    Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(_) => return Ok(()),
                }
            } else {
                drop(guard);
                if ret > 0 {
                    // POLLHUP / POLLERR: the compositor is gone, looping would burn a whole core
                    return Ok(());
                }
            }
        } else {
            thread::sleep(Duration::from_millis(20));
        }

        if queue.dispatch_pending(&mut state).is_err() {
            return Ok(());
        }
        state.sync_shared();
    }
}

// ------------------------------------------------------------------ Hyprland IPC fallback

fn run_hyprland_tracker(
    shared_windows: Arc<Mutex<Vec<OpenWindow>>>,
    shared_version: Arc<AtomicU64>,
    cmd_rx: &Receiver<WindowCmd>,
) {
    if std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_err() {
        return;
    }

    let mut last_snapshot: Vec<OpenWindow> = Vec::new();
    loop {
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                WindowCmd::ToggleOrActivate(addr) | WindowCmd::Activate(addr) => {
                    let _ = Command::new("hyprctl")
                        .args(["dispatch", "focuswindow", &format!("address:{addr}")])
                        .output();
                }
                WindowCmd::Close(addr) => {
                    let _ = Command::new("hyprctl")
                        .args(["dispatch", "closewindow", &format!("address:{addr}")])
                        .output();
                }
                WindowCmd::ToggleShowDesktopFallback => {
                    let _ = Command::new("hyprctl")
                        .args(["dispatch", "togglespecialworkspace", "desktop"])
                        .output();
                }
            }
        }

        if let Some(list) = poll_hyprland_clients() {
            if list != last_snapshot {
                last_snapshot = list.clone();
                *shared_windows.lock().unwrap_or_else(|e| e.into_inner()) = list;
                changed(&shared_version);
            }
        }
        thread::sleep(Duration::from_millis(350));
    }
}

fn poll_hyprland_clients() -> Option<Vec<OpenWindow>> {
    let clients_out = Command::new("hyprctl").args(["-j", "clients"]).output().ok()?;
    let active_out = Command::new("hyprctl")
        .args(["-j", "activewindow"])
        .output()
        .ok();
    let active_addr = active_out
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
        .and_then(|v| v.get("address")?.as_str().map(|s| s.to_string()))
        .unwrap_or_default();

    let arr = serde_json::from_slice::<serde_json::Value>(&clients_out.stdout).ok()?;
    let items = arr.as_array()?;
    let mut out = Vec::new();
    for item in items {
        let addr = item.get("address").and_then(|v| v.as_str()).unwrap_or("");
        let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let class = item.get("class").and_then(|v| v.as_str()).unwrap_or("");
        let mapped = item.get("mapped").and_then(|v| v.as_bool()).unwrap_or(true);
        if !mapped || addr.is_empty() || class.eq_ignore_ascii_case("dev.obed.MiauShell") {
            continue;
        }
        out.push(OpenWindow {
            id: addr.to_string(),
            title: title.to_string(),
            app_id: class.to_string(),
            icon_name: class.to_lowercase(),
            active: addr == active_addr,
            minimized: false,
            urgent: false,
            skip_taskbar: false,
            fullscreen: false,
            menu: None,
        });
    }
    Some(out)
}
