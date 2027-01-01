use crate::apps::{pick_default_pinned, scan_applications, AppFolders, DesktopApp};
use crate::icons::{apply_kde_icon_theme, make_themed_icon};
use crate::liquid_glass::{DesktopWidgetConfig, DesktopWidgetKind, DispMapCache, ShellConfig};
use crate::plasma_import::read_plasma_pinned_apps;
use crate::wallpaper::{BackdropPyramid, ImageBuf, RgbBuf};
use crate::windows::{OpenWindow, WindowTracker};
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::glib;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

extern "C" {
    fn malloc_trim(pad: usize) -> i32;
    fn mallopt(param: i32, value: i32) -> i32;
    fn madvise(start: *mut std::ffi::c_void, length: usize, advice: i32) -> i32;
}

/// Tunes glibc malloc before GTK/Wayland spawn threads so temporary buffers return
/// immediately to the OS kernel instead of lingering in fragmented heap arenas.
pub fn configure_low_ram_allocator() {
    const M_TRIM_THRESHOLD: i32 = -1;
    const M_MMAP_THRESHOLD: i32 = -3;
    const M_ARENA_MAX: i32 = -8;
    unsafe {
        let _ = mallopt(M_ARENA_MAX, 2);
        let _ = mallopt(M_TRIM_THRESHOLD, 64 * 1024);
        let _ = mallopt(M_MMAP_THRESHOLD, 64 * 1024);
    }
}

static RENDERER_IS_OURS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Draws the shell on the CPU. The glass, the only expensive part, is painted by the KWin effect;
/// what is left is icons and text, which keep 60 FPS this way too. The OpenGL driver alone costs
/// ~50 MB of private memory plus as much again in GPU buffers. Override with GSK_RENDERER.
pub fn choose_renderer() {
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
        RENDERER_IS_OURS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// For the windows with pictures, that are moved and zoomed all the time.
pub fn draw_everything_with_gpu() {
    if std::env::var_os("GSK_RENDERER").is_none() {
        // Not "gl": GTK 4.24 loses its own context when a second video is opened. It is lighter, too
        std::env::set_var("GSK_RENDERER", "vulkan");
        RENDERER_IS_OURS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The dialogs to open and save, and to print, are the ones of the desktop: here, the same as in Dolphin.
/// Only if there is somebody to show them.
pub fn use_dialogs_of_the_desktop() {
    use gtk4::gio;
    const WHO: &str = "org.freedesktop.portal.Desktop";
    let there = || {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        ["NameHasOwner", "ListActivatableNames"].iter().find_map(|method| {
            let args = (*method == "NameHasOwner").then(|| (WHO,).to_variant());
            let flags = gio::DBusCallFlags::NONE;
            let reply = bus.call_sync(Some("org.freedesktop.DBus"), "/", "org.freedesktop.DBus", method, args.as_ref(), None, flags, 1000, gio::Cancellable::NONE).ok()?;
            let said = reply.child_value(0);
            (said.get::<bool>() == Some(true) || said.get::<Vec<String>>().is_some_and(|names| names.iter().any(|n| n == WHO))).then_some(())
        })
    };
    if std::env::var_os("GDK_DEBUG").is_none() && there().is_some() {
        std::env::set_var("GDK_DEBUG", "portals");
        PORTALS_ARE_OURS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

static PORTALS_ARE_OURS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What we have put in our environment and is not for the others.
pub fn own_variables() -> Vec<&'static str> {
    let ours = |b: &std::sync::atomic::AtomicBool| b.load(std::sync::atomic::Ordering::Relaxed);
    [(ours(&RENDERER_IS_OURS), "GSK_RENDERER"), (ours(&PORTALS_ARE_OURS), "GDK_DEBUG")].into_iter().filter(|(on, _)| *on).map(|(_, n)| n).collect()
}

/// Makes `win` draw with the graphics card, unlike the rest of the shell. For what moves, scrolls and
/// changes size: drawing on the CPU, GTK 4.24 tells KWin in every frame that the whole window changed
/// (its two buffers keep marking each other as outdated), and KWin copies and blurs it all again.
pub fn draw_with_gpu(win: &gtk4::Window) {
    if win.is_realized() || !RENDERER_IS_OURS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    with_gpu(&WidgetExt::display(win), || WidgetExt::realize(win));
}

/// The windows realized meanwhile draw with the graphics card.
pub fn with_gpu(display: &gdk::Display, realize: impl FnOnce()) {
    const KEY: &str = "gsk-renderer";
    let ours = RENDERER_IS_OURS.load(std::sync::atomic::Ordering::Relaxed);
    if ours {
        // GTK reads this as a C string when it gives a window its renderer, before GSK_RENDERER.
        // Safety: glib keeps the array in a box, so the stored pointer is the one to its first byte.
        unsafe { display.set_data(KEY, *b"gl\0") };
    }
    realize();
    if ours {
        unsafe { display.steal_data::<[u8; 3]>(KEY) };
    }
}

/// Command that starts something for the user. Our renderer choice is not theirs to inherit.
pub fn user_command(program: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    for name in own_variables() {
        cmd.env_remove(name);
    }
    cmd
}

/// Returns unused glibc heap pages back to Linux immediately so idle RAM stays minimal.
/// How the system calls this process, for the ones that are not the shell although they are the same program.
pub fn call_process(name: &std::ffi::CStr) {
    // SAFETY: the name is a string with its end, and it only changes how this process is called.
    unsafe { libc::prctl(libc::PR_SET_NAME, name.as_ptr()) };
}

pub fn trim_heap() {
    unsafe {
        let _ = malloc_trim(0);
    }
}

/// A while after the last call, gives back the parts of the program and its libraries that are in memory
/// just because they were used once: the graphics driver alone brings 25 MB to start. What is needed again
/// comes from the disk cache by itself, in microseconds.
pub fn release_code_soon() {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static TURN: AtomicU32 = AtomicU32::new(0);
    let turn = TURN.fetch_add(1, Relaxed) + 1;
    glib::timeout_add_local_once(std::time::Duration::from_secs(8), move || {
        if TURN.load(Relaxed) == turn {
            std::thread::spawn(release_code);
        }
    });
}

fn release_code() {
    const DONTNEED: i32 = 4;
    let maps = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default();
    for (start, length) in untouched(&maps) {
        // Safety: they are read-only and identical to the file they come from, which is read again when needed
        unsafe { madvise(start as *mut _, length, DONTNEED) };
    }
}

/// Start and length of the big pieces of files that nobody can have changed in memory.
fn untouched(maps: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut now = None;
    let mut present = 0;
    for line in maps.lines() {
        let mut words = line.split_ascii_whitespace();
        let (Some(first), Some(second)) = (words.next(), words.next()) else {
            continue;
        };
        if let Some((start, end)) = first.split_once('-') {
            let range = usize::from_str_radix(start, 16).ok().zip(usize::from_str_radix(end, 16).ok());
            let of_a_file = line.split_ascii_whitespace().nth(5).is_some_and(|f| f.starts_with('/'));
            now = range.filter(|_| of_a_file && matches!(second, "r--p" | "r-xp"));
            present = 0;
        } else if first == "Rss:" {
            present = second.parse().unwrap_or(0);
        } else if first == "Anonymous:" {
            // Those pages are ours: the addresses the loader wrote in them would be lost
            if let Some((start, end)) = now.take().filter(|_| second == "0" && present >= 512) {
                found.push((start, end - start));
            }
        }
    }
    found
}

pub type SharedState = Rc<RefCell<AppState>>;

pub struct AppState {
    pub config: ShellConfig,
    pub backdrop: Arc<BackdropPyramid>,
    pub primary_connector: Option<String>,
    pub visual_version: u64,
    pub wallpaper_version: u64,
    pub mon_x: i32,
    pub mon_y: i32,
    pub screen_w: u32,
    pub screen_h: u32,
    pub apps: Vec<DesktopApp>,
    app_folders: AppFolders,
    pub kde_icon_theme: String,
    pub window_tracker: WindowTracker,
    pub open_windows: Vec<OpenWindow>,
    pub disp_cache: DispMapCache,
    pub launcher_visible: bool,
    pub quick_panel_visible: bool,
    pub clipboard_visible: bool,
    pub dock_reserved_bottom: i32,
    /// The TV mode or one of its games is in front, and the taskbar would be in the way.
    pub tv_in_front: bool,
    pub last_dock_click: Option<Instant>,
    pub save_gen: u64,
    pub on_change: Vec<Rc<dyn Fn()>>,
    pub on_pins_change: Vec<Rc<dyn Fn()>>,
    pub on_layout_change: Vec<Rc<dyn Fn()>>,
    pub on_widgets_change: Vec<Rc<dyn Fn()>>,
    pub on_windows_change: Vec<Rc<dyn Fn()>>,
    pub on_monitor_change: Vec<Rc<dyn Fn(&gdk::Monitor)>>,
    pub on_secondary_change: Vec<Rc<dyn Fn()>>,
    pub on_dock_overlay_change: Vec<Rc<dyn Fn(bool)>>,
    pub on_dock_away_change: Vec<Rc<dyn Fn()>>,
    /// Volume, network, energy... may have changed.
    pub on_status_change: Vec<Rc<dyn Fn()>>,
    pub on_marks_change: Vec<Rc<dyn Fn()>>,
    pub on_weather_change: Vec<Rc<dyn Fn()>>,
    /// Counters and progress of applications, by the name of their `.desktop`.
    pub task_marks: std::collections::HashMap<String, crate::jobs::TaskMark>,
    /// Does the same as a click on that application of the taskbar, counting from 0.
    pub press_task: Option<Rc<dyn Fn(usize)>>,
}

/// Whether that monitor is connected right now. Windows of an unplugged monitor stay in memory and
/// must not be shown again: the compositor would place them on another screen.
pub fn connector_is_live(connector: &str) -> bool {
    let Some(display) = gdk::Display::default() else {
        return false;
    };
    let monitors = display.monitors();
    (0..monitors.n_items())
        .filter_map(|i| monitors.item(i).and_downcast::<gdk::Monitor>())
        .filter(|m| m.is_valid())
        // Without a name we cannot tell them apart ("Monitor N" is our own label)
        .any(|m| m.connector().is_none_or(|c| c == connector))
}

impl AppState {
    pub fn new(
        mut config: ShellConfig,
        mon_x: i32,
        mon_y: i32,
        screen_w: u32,
        screen_h: u32,
        primary_connector: Option<String>,
    ) -> SharedState {
        let kde_icon_theme = apply_kde_icon_theme();
        let (apps, app_folders) = scan_applications();
        if config.pinned_apps.is_empty() {
            let from_plasma = read_plasma_pinned_apps(&apps);
            config.pinned_apps = if !from_plasma.is_empty() {
                from_plasma
            } else {
                pick_default_pinned(&apps)
            };
            config.save();
        }
        let primary_wall = config
            .wallpaper_for_monitor(primary_connector.as_deref())
            .map(|s| s.to_string());
        let backdrop = Arc::new(BackdropPyramid::load_for_screen(
            screen_w,
            screen_h,
            primary_wall.as_deref(),
        ));
        if config.theme_from_wallpaper {
            let (accent, tint) = crate::theme::from_wallpaper(&backdrop.sharp);
            (config.theme.accent, config.theme.tint) = (accent, tint);
        }
        let window_tracker = WindowTracker::start();
        let (_, open_windows) = window_tracker.snapshot();

        trim_heap();

        Rc::new(RefCell::new(Self {
            config,
            backdrop,
            primary_connector,
            visual_version: 1,
            wallpaper_version: 1,
            mon_x,
            mon_y,
            screen_w,
            screen_h,
            apps,
            app_folders,
            kde_icon_theme,
            window_tracker,
            open_windows,
            disp_cache: DispMapCache::default(),
            launcher_visible: false,
            quick_panel_visible: false,
            clipboard_visible: false,
            dock_reserved_bottom: 72,
            tv_in_front: false,
            last_dock_click: None,
            save_gen: 0,
            on_change: Vec::new(),
            on_pins_change: Vec::new(),
            on_layout_change: Vec::new(),
            on_widgets_change: Vec::new(),
            on_windows_change: Vec::new(),
            on_monitor_change: Vec::new(),
            on_secondary_change: Vec::new(),
            on_dock_overlay_change: Vec::new(),
            on_dock_away_change: Vec::new(),
            on_status_change: Vec::new(),
            press_task: None,
            task_marks: Default::default(),
            on_marks_change: Vec::new(),
            on_weather_change: Vec::new(),
        }))
    }

    /// Explicit user monitor choice from Settings: updates BOTH active monitor AND persisted preference!
    pub fn set_monitor_geometry(
        &mut self,
        mon_x: i32,
        mon_y: i32,
        w: u32,
        h: u32,
        connector: Option<String>,
    ) {
        self.mon_x = mon_x;
        self.mon_y = mon_y;
        self.screen_w = w.max(640);
        self.screen_h = h.max(480);
        self.primary_connector = connector.clone();
        self.config.monitor_connector = connector;
        self.config.save();
        self.reload_wallpaper();
    }

    /// Automatic monitor fallback / return on hotplug: moves the active primary shell windows
    /// WITHOUT overwriting `config.monitor_connector`, so when the originally programmed screen
    /// reconnects, the taskbar returns to it automatically!
    pub fn apply_active_monitor_geometry(
        &mut self,
        mon_x: i32,
        mon_y: i32,
        w: u32,
        h: u32,
        connector: Option<String>,
    ) {
        self.mon_x = mon_x;
        self.mon_y = mon_y;
        self.screen_w = w.max(640);
        self.screen_h = h.max(480);
        self.primary_connector = connector;
        self.reload_wallpaper();
    }

    pub fn reload_wallpaper(&mut self) {
        let wall = self
            .config
            .wallpaper_for_monitor(self.primary_connector.as_deref())
            .map(|s| s.to_string());
        self.backdrop = Arc::new(BackdropPyramid::load_for_screen(
            self.screen_w,
            self.screen_h,
            wall.as_deref(),
        ));
        self.disp_cache.clear();
        self.follow_wallpaper_colors();
        self.visual_version += 1;
        self.wallpaper_version += 1;
        trim_heap();
    }

    /// Takes the colors from the wallpaper, if the user wants that.
    pub fn follow_wallpaper_colors(&mut self) {
        if self.config.theme_from_wallpaper {
            let (accent, tint) = crate::theme::from_wallpaper(&self.backdrop.sharp);
            (self.config.theme.accent, self.config.theme.tint) = (accent, tint);
        }
    }

    /// Sets or clears an independent wallpaper for a specific monitor connector (e.g. "eDP-1", "HDMI-A-1").
    pub fn set_monitor_wallpaper(&mut self, connector: &str, path: Option<String>) {
        match path {
            Some(p) if !p.is_empty() => {
                self.config
                    .monitor_wallpapers
                    .insert(connector.to_string(), p);
            }
            _ => {
                self.config.monitor_wallpapers.remove(connector);
            }
        }
        self.config.save();
        if self.primary_connector.as_deref() == Some(connector) {
            let wall = self
                .config
                .wallpaper_for_monitor(Some(connector))
                .map(|s| s.to_string());
            self.backdrop = Arc::new(BackdropPyramid::load_for_screen(
                self.screen_w,
                self.screen_h,
                wall.as_deref(),
            ));
        }
        self.follow_wallpaper_colors();
        self.visual_version += 1;
        self.wallpaper_version += 1;
        trim_heap();
    }

    /// Puts a wallpaper that has already been read.
    pub fn show_wallpaper(&mut self, path: String, picture: Arc<BackdropPyramid>) {
        let own = self.primary_connector.clone().filter(|c| self.config.monitor_wallpapers.contains_key(c));
        match own {
            Some(c) => {
                self.config.monitor_wallpapers.insert(c, path);
            }
            None => self.config.custom_wallpaper = Some(path),
        }
        self.config.save();
        self.backdrop = picture;
        self.disp_cache.clear();
        self.follow_wallpaper_colors();
        self.visual_version += 1;
        self.wallpaper_version += 1;
        trim_heap();
    }

    /// Whether live KWin GPU blur (via GTK 4.24 CSS `backdrop-filter` -> `ext_background_effect_v1`) is active.
    /// Under the windows. With the applications or a panel open it is needed, whoever is in front.
    pub fn dock_is_away(&self) -> bool {
        self.tv_in_front && !self.dock_is_raised()
    }

    pub fn dock_is_raised(&self) -> bool {
        self.launcher_visible || self.quick_panel_visible || self.clipboard_visible
    }

    pub fn use_live_gpu_blur(&self) -> bool {
        self.config.live_backdrop_enabled
    }

    pub fn reload_kde_icons(&mut self) -> String {
        self.kde_icon_theme = apply_kde_icon_theme();
        self.kde_icon_theme.clone()
    }

    /// Reads the applications again if something was installed or removed. Says whether it was.
    pub fn refresh_apps(&mut self) -> bool {
        let changed = self.app_folders.changed();
        if changed {
            (self.apps, self.app_folders) = scan_applications();
            crate::icons::forget_all();
        }
        changed
    }

    pub fn app_by_id(&self, id: &str) -> Option<&DesktopApp> {
        self.apps.iter().find(|a| a.id == id)
    }

    pub fn find_app_for_window(&self, app_id: &str) -> Option<&DesktopApp> {
        if app_id.is_empty() {
            return None;
        }
        // Every page of the settings runs the same program, which has its own entry
        let apps = || self.apps.iter().filter(|a| !a.is_setting());
        let needle = app_id.to_lowercase();
        let with_desktop = format!("{needle}.desktop");
        let short = needle.rsplit('.').next().unwrap_or(&needle);

        if let Some(a) = apps().find(|a| {
            let id_l = a.id.to_lowercase();
            let wm_l = a.wm_class.to_lowercase();
            id_l == with_desktop
                || id_l == needle
                || (!wm_l.is_empty() && (wm_l == needle || wm_l == short))
        }) {
            return Some(a);
        }

        if let Some(a) = apps().find(|a| {
            let id_l = a.id.to_lowercase();
            let exec_bin = a
                .exec
                .split_whitespace()
                .next()
                .unwrap_or("")
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_lowercase();
            id_l == format!("{short}.desktop")
                || id_l.ends_with(&format!(".{short}.desktop"))
                || (!exec_bin.is_empty() && (exec_bin == needle || exec_bin == short))
        }) {
            return Some(a);
        }

        apps().find(|a| a.name.to_lowercase() == short || a.name.to_lowercase() == needle)
    }

    /// The window that follows the one in use, or the one before, as they are in the taskbar.
    pub fn next_window(&self, forward: bool) -> Option<String> {
        let place = |w: &OpenWindow| {
            let app = self.find_app_for_window(&w.app_id).map(|a| a.id.clone());
            app.and_then(|id| self.config.pinned_apps.iter().position(|p| *p == id)).unwrap_or(usize::MAX)
        };
        let mut all: Vec<&OpenWindow> = self.open_windows.iter().collect();
        all.sort_by_cached_key(|w| place(w));
        let n = all.len();
        let now = all.iter().position(|w| w.active);
        let next = match (now, forward) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, _) => 0,
        };
        all.get(next).map(|w| w.id.clone())
    }

    /// Moves the application in use along the taskbar, if it has a place of its own there.
    pub fn move_active(&mut self, by: isize) -> bool {
        let app = self.open_windows.iter().find(|w| w.active).and_then(|w| self.find_app_for_window(&w.app_id)).map(|a| a.id.clone());
        let Some(id) = app.filter(|id| self.is_pinned(id)) else { return false };
        self.move_pinned(&id, by);
        true
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.config.pinned_apps.iter().any(|p| p == id)
    }

    pub fn toggle_pin(&mut self, id: &str) -> bool {
        if let Some(pos) = self.config.pinned_apps.iter().position(|p| p == id) {
            self.config.pinned_apps.remove(pos);
            self.config.save();
            false
        } else {
            self.config.pinned_apps.push(id.to_string());
            self.config.save();
            true
        }
    }

    pub fn move_pinned(&mut self, id: &str, delta: isize) {
        if let Some(pos) = self.config.pinned_apps.iter().position(|p| p == id) {
            let target = (pos as isize + delta)
                .clamp(0, (self.config.pinned_apps.len().saturating_sub(1)) as isize)
                as usize;
            if target != pos {
                let item = self.config.pinned_apps.remove(pos);
                self.config.pinned_apps.insert(target, item);
                self.config.save();
            }
        }
    }

    pub fn reorder_pinned(&mut self, from_id: &str, to_id: &str) -> bool {
        if from_id == to_id {
            return false;
        }
        let Some(from_idx) = self.config.pinned_apps.iter().position(|p| p == from_id) else {
            return false;
        };
        let Some(to_idx) = self.config.pinned_apps.iter().position(|p| p == to_id) else {
            return false;
        };
        let item = self.config.pinned_apps.remove(from_idx);
        self.config.pinned_apps.insert(to_idx, item);
        self.config.save();
        true
    }

    pub fn import_plasma_pinned(&mut self, replace: bool) -> usize {
        let imported = read_plasma_pinned_apps(&self.apps);
        if imported.is_empty() {
            return 0;
        }
        if replace {
            let count = imported.len();
            self.config.pinned_apps = imported;
            self.config.save();
            return count;
        }
        let mut added = 0;
        for id in imported {
            if !self.config.pinned_apps.contains(&id) {
                self.config.pinned_apps.push(id);
                added += 1;
            }
        }
        if added > 0 {
            self.config.save();
        }
        added
    }

    pub fn add_desktop_widget(&mut self, kind: DesktopWidgetKind, w: i32, h: i32) {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let idx = self.config.desktop_widgets.len() as f64;
        let x =
            (40.0 + (idx * 34.0) % 360.0).min((self.screen_w as f64 - w as f64 - 24.0).max(24.0));
        let y =
            (40.0 + (idx * 28.0) % 260.0).min((self.screen_h as f64 - h as f64 - 96.0).max(24.0));
        self.config.desktop_widgets.push(DesktopWidgetConfig {
            id: format!("w-{ts:x}"),
            x,
            y,
            w,
            h,
            kind,
        });
        self.config.save();
    }

    pub fn remove_desktop_widget(&mut self, id: &str) {
        self.config.desktop_widgets.retain(|w| w.id != id);
        self.config.save();
    }

    pub fn move_desktop_widget(&mut self, id: &str, x: f64, y: f64) {
        if let Some(w) = self.config.desktop_widgets.iter_mut().find(|w| w.id == id) {
            w.x = x;
            w.y = y;
            self.config.save();
        }
    }

    pub fn update_note_widget(&mut self, id: &str, text: String) {
        if let Some(w) = self.config.desktop_widgets.iter_mut().find(|w| w.id == id) {
            if let DesktopWidgetKind::Note { text: ref mut t } = w.kind {
                *t = text;
            }
        }
    }
}

/// Debounced atomic `config.json` save (350ms trailing edge): eliminates disk thrashing
/// while dragging sliders in Settings or typing in desktop sticky notes!
pub fn schedule_config_save(state: &SharedState) {
    let gen = {
        let mut st = state.borrow_mut();
        st.save_gen = st.save_gen.wrapping_add(1);
        st.save_gen
    };
    let st_c = state.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
        let st = st_c.borrow();
        if st.save_gen == gen {
            st.config.save();
        }
    });
}

pub fn notify_visual_change(state: &SharedState) {
    crate::theme::apply(&state.borrow().config.theme);
    crate::kwin_glass_bridge::sync_config(&state.borrow().config);
    state.borrow_mut().visual_version += 1;
    let callbacks: Vec<Rc<dyn Fn()>> = state.borrow().on_change.clone();
    for cb in callbacks {
        cb();
    }
}

pub fn notify_pins_change(state: &SharedState) {
    let callbacks: Vec<Rc<dyn Fn()>> = state.borrow().on_pins_change.clone();
    for cb in callbacks {
        cb();
    }
    notify_visual_change(state);
}

pub fn notify_layout_change(state: &SharedState) {
    let callbacks: Vec<Rc<dyn Fn()>> = state.borrow().on_layout_change.clone();
    for cb in callbacks {
        cb();
    }
    notify_visual_change(state);
}

pub fn notify_widgets_change(state: &SharedState) {
    let callbacks: Vec<Rc<dyn Fn()>> = state.borrow().on_widgets_change.clone();
    for cb in callbacks {
        cb();
    }
}

pub fn notify_windows_change(state: &SharedState) {
    let callbacks: Vec<Rc<dyn Fn()>> = state.borrow().on_windows_change.clone();
    for cb in callbacks {
        cb();
    }
}

pub fn notify_status_change(state: &SharedState) {
    let callbacks = state.borrow().on_status_change.clone();
    for cb in callbacks {
        cb();
    }
}

pub fn notify_marks_change(state: &SharedState) {
    let callbacks = state.borrow().on_marks_change.clone();
    for cb in callbacks {
        cb();
    }
}

/// The user chose another city.
pub fn notify_weather_change(state: &SharedState) {
    let callbacks = state.borrow().on_weather_change.clone();
    for cb in callbacks {
        cb();
    }
}

/// Permission for another program to come to the front, for having been asked with a click here.
pub fn activation_token() -> Option<String> {
    let context = gdk::Display::default()?.app_launch_context();
    let token = context.startup_notify_id(None::<&gtk4::gio::AppInfo>, &[])?;
    Some(token.to_string())
}

pub fn notify_monitor_change(state: &SharedState, mon: &gdk::Monitor) {
    let callbacks: Vec<Rc<dyn Fn(&gdk::Monitor)>> = state.borrow().on_monitor_change.clone();
    for cb in callbacks {
        cb(mon);
    }
    notify_layout_change(state);
    notify_secondary_change(state);
}

pub fn notify_secondary_change(state: &SharedState) {
    let callbacks: Vec<Rc<dyn Fn()>> = state.borrow().on_secondary_change.clone();
    for cb in callbacks {
        cb();
    }
}

/// Keeps the taskbar elevated to `Layer::Overlay` (above fullscreen games/videos!)
/// whenever the App Launcher, Quick Panel, or Clipboard History is open, and returns it to
/// `Layer::Top` when all are closed.
pub fn sync_dock_overlay(state: &SharedState) {
    let (elevate, callbacks) = {
        let st = state.borrow();
        (
            st.dock_is_raised(),
            st.on_dock_overlay_change.clone(),
        )
    };
    for cb in callbacks {
        cb(elevate);
    }
    if state.borrow().tv_in_front {
        notify_dock_away(state);
    }
}

/// Takes the taskbars away, or brings them back.
pub fn set_tv_in_front(state: &SharedState, on: bool) {
    if std::mem::replace(&mut state.borrow_mut().tv_in_front, on) != on {
        notify_dock_away(state);
    }
}

fn notify_dock_away(state: &SharedState) {
    let callbacks = state.borrow().on_dock_away_change.clone();
    for cb in callbacks {
        cb();
    }
}

/// Zero-copy conversion of an owned RGBA8 `ImageBuf` into a `gdk::MemoryTexture`!
pub fn image_buf_to_texture(buf: ImageBuf) -> gdk::MemoryTexture {
    let w = buf.w as i32;
    let h = buf.h as i32;
    let stride = (buf.w * 4) as usize;
    let bytes = glib::Bytes::from_owned(buf.data);
    gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &bytes, stride)
}

/// Zero-copy conversion of an owned 3-byte RGB8 `RgbBuf` into a `gdk::MemoryTexture`!
pub fn rgb_buf_to_texture(buf: RgbBuf) -> gdk::MemoryTexture {
    let w = buf.w as i32;
    let h = buf.h as i32;
    let stride = (buf.w * 3) as usize;
    let bytes = glib::Bytes::from_owned(buf.data);
    gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8, &bytes, stride)
}

pub fn make_app_icon(icon_name: &str, pixel_size: i32) -> gtk4::Image {
    make_themed_icon(icon_name, pixel_size)
}

#[cfg(test)]
mod memory_tests {
    use super::*;

    #[test]
    fn only_what_can_be_read_again_is_released() {
        let piece = |range: &str, perms: &str, file: &str, rss: u32, anonymous: u32| {
            format!("{range} {perms} 00000000 08:01 12 {file}\nSize: 4000 kB\nRss: {rss} kB\nAnonymous: {anonymous} kB\nVmFlags: rd mr\n")
        };
        let maps = [
            piece("1000-3000", "r-xp", "/usr/lib/a.so", 2000, 0),
            piece("3000-4000", "r--p", "/usr/lib/a.so", 2000, 8),
            piece("4000-5000", "rw-p", "/usr/lib/a.so", 2000, 0),
            piece("5000-6000", "r--p", "/usr/lib/small.so", 100, 0),
            piece("6000-7000", "r--s", "/usr/share/cache", 2000, 0),
            piece("7000-8000", "r-xp", "", 2000, 0),
            piece("8000-9000", "r--p", "/usr/lib/b.so", 600, 0),
        ];
        assert_eq!(untouched(&maps.concat()), [(0x1000, 0x2000), (0x8000, 0x1000)]);
        release_code();
        assert_eq!("still".to_uppercase(), "STILL");
    }
}
