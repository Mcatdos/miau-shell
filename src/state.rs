use crate::apps::{pick_default_pinned, scan_applications, DesktopApp};
use crate::icons::{apply_kde_icon_theme, make_themed_icon};
use crate::liquid_glass::{DesktopWidgetConfig, DesktopWidgetKind, DispMapCache, ShellConfig};
use crate::live_backdrop::LiveBackdropWorker;
use crate::plasma_import::read_plasma_pinned_apps;
use crate::plasmoids::{scan_kde_plasmoids, KdePlasmoidInfo};
use crate::wallpaper::{BackdropPyramid, ImageBuf};
use crate::windows::{OpenWindow, WindowTracker};
use gtk4::gdk;
use gtk4::glib;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub type SharedState = Rc<RefCell<AppState>>;

pub struct AppState {
    pub config: ShellConfig,
    pub backdrop: Arc<BackdropPyramid>,
    pub live_backdrop: Option<Arc<BackdropPyramid>>,
    pub live_worker: LiveBackdropWorker,
    pub visual_version: u64,
    pub screen_w: u32,
    pub screen_h: u32,
    pub apps: Vec<DesktopApp>,
    pub plasmoids: Vec<KdePlasmoidInfo>,
    pub kde_icon_theme: String,
    pub window_tracker: WindowTracker,
    pub open_windows: Vec<OpenWindow>,
    pub disp_cache: DispMapCache,
    pub on_change: Vec<Rc<dyn Fn()>>,
    pub on_pins_change: Vec<Rc<dyn Fn()>>,
    pub on_layout_change: Vec<Rc<dyn Fn()>>,
    pub on_widgets_change: Vec<Rc<dyn Fn()>>,
    pub on_windows_change: Vec<Rc<dyn Fn()>>,
    pub on_monitor_change: Vec<Rc<dyn Fn(&gdk::Monitor)>>,
}

impl AppState {
    pub fn new(mon_x: i32, mon_y: i32, screen_w: u32, screen_h: u32) -> SharedState {
        let kde_icon_theme = apply_kde_icon_theme();
        let mut config = ShellConfig::load();
        let apps = scan_applications();
        let plasmoids = scan_kde_plasmoids();
        if config.pinned_apps.is_empty() {
            let from_plasma = read_plasma_pinned_apps(&apps);
            config.pinned_apps = if !from_plasma.is_empty() {
                from_plasma
            } else {
                pick_default_pinned(&apps)
            };
            config.save();
        }
        let backdrop = Arc::new(BackdropPyramid::load_for_screen(
            screen_w,
            screen_h,
            config.custom_wallpaper.as_deref(),
        ));
        let live_worker = LiveBackdropWorker::start(
            mon_x,
            mon_y,
            screen_w,
            screen_h,
            config.live_backdrop_enabled,
            backdrop.clone(),
        );
        let window_tracker = WindowTracker::start();
        let (_, open_windows) = window_tracker.snapshot();

        Rc::new(RefCell::new(Self {
            config,
            backdrop,
            live_backdrop: None,
            live_worker,
            visual_version: 1,
            screen_w,
            screen_h,
            apps,
            plasmoids,
            kde_icon_theme,
            window_tracker,
            open_windows,
            disp_cache: DispMapCache::default(),
            on_change: Vec::new(),
            on_pins_change: Vec::new(),
            on_layout_change: Vec::new(),
            on_widgets_change: Vec::new(),
            on_windows_change: Vec::new(),
            on_monitor_change: Vec::new(),
        }))
    }

    pub fn set_monitor_geometry(
        &mut self,
        mon_x: i32,
        mon_y: i32,
        w: u32,
        h: u32,
        connector: Option<String>,
    ) {
        self.screen_w = w.max(640);
        self.screen_h = h.max(480);
        self.config.monitor_connector = connector;
        self.config.save();
        self.backdrop = Arc::new(BackdropPyramid::load_for_screen(
            self.screen_w,
            self.screen_h,
            self.config.custom_wallpaper.as_deref(),
        ));
        self.live_backdrop = None;
        self.visual_version += 1;
        self.live_worker
            .update_wallpaper_fallback(self.backdrop.clone());
        self.live_worker
            .update_monitor_rect(mon_x, mon_y, self.screen_w, self.screen_h);
    }

    pub fn reload_wallpaper(&mut self) {
        self.backdrop = Arc::new(BackdropPyramid::load_for_screen(
            self.screen_w,
            self.screen_h,
            self.config.custom_wallpaper.as_deref(),
        ));
        self.visual_version += 1;
        self.live_worker
            .update_wallpaper_fallback(self.backdrop.clone());
    }

    /// Returns an `Arc<BackdropPyramid>` (zero cloning!) of the live screen capture when enabled.
    pub fn active_glass_backdrop(&self) -> Arc<BackdropPyramid> {
        if self.config.live_backdrop_enabled {
            if let Some(live) = &self.live_backdrop {
                return live.clone();
            }
        }
        self.backdrop.clone()
    }

    pub fn glass_interior_alpha(&self) -> f32 {
        if self.config.live_backdrop_enabled {
            self.config.live_passthrough_alpha.clamp(0.40, 1.0)
        } else {
            1.0
        }
    }

    pub fn reload_kde_icons(&mut self) -> String {
        self.kde_icon_theme = apply_kde_icon_theme();
        self.kde_icon_theme.clone()
    }

    pub fn app_by_id(&self, id: &str) -> Option<&DesktopApp> {
        self.apps.iter().find(|a| a.id == id)
    }

    /// Matches a Wayland `app_id` (and optional window title) to a `.desktop` entry
    /// using desktop ID, `StartupWMClass`, executable basename, or app name.
    pub fn find_app_for_window(&self, app_id: &str) -> Option<&DesktopApp> {
        if app_id.is_empty() {
            return None;
        }
        let needle = app_id.to_lowercase();
        let with_desktop = format!("{needle}.desktop");
        let short = needle.rsplit('.').next().unwrap_or(&needle);

        // 1. Exact ID or StartupWMClass match
        if let Some(a) = self.apps.iter().find(|a| {
            let id_l = a.id.to_lowercase();
            let wm_l = a.wm_class.to_lowercase();
            id_l == with_desktop
                || id_l == needle
                || (!wm_l.is_empty() && (wm_l == needle || wm_l == short))
        }) {
            return Some(a);
        }

        // 2. Short ID or Exec binary basename match
        if let Some(a) = self.apps.iter().find(|a| {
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

        // 3. Name match fallback
        self.apps
            .iter()
            .find(|a| a.name.to_lowercase() == short || a.name.to_lowercase() == needle)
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

    /// Reorders pinned apps via drag-and-drop: moves `from_id` to the position of `to_id`.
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

    /// Imports pinned apps from KDE PlasmaShell (`plasma-org.kde.plasma.desktop-appletsrc`).
    /// When `replace` is true, replaces `pinned_apps`; otherwise appends missing apps.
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
        let x = (40.0 + (idx * 34.0) % 360.0).min((self.screen_w as f64 - w as f64 - 24.0).max(24.0));
        let y = (40.0 + (idx * 28.0) % 260.0).min((self.screen_h as f64 - h as f64 - 96.0).max(24.0));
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
                self.config.save();
            }
        }
    }
}

pub fn notify_visual_change(state: &SharedState) {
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

pub fn notify_monitor_change(state: &SharedState, mon: &gdk::Monitor) {
    let callbacks: Vec<Rc<dyn Fn(&gdk::Monitor)>> = state.borrow().on_monitor_change.clone();
    for cb in callbacks {
        cb(mon);
    }
    notify_layout_change(state);
}

/// Converts an RGBA8 `ImageBuf` into a `gdk::MemoryTexture` for crisp GTK4 rendering.
pub fn image_buf_to_texture(buf: &ImageBuf) -> gdk::MemoryTexture {
    let bytes = glib::Bytes::from(&buf.data);
    gdk::MemoryTexture::new(
        buf.w as i32,
        buf.h as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        (buf.w * 4) as usize,
    )
}

/// Builds a `gtk4::Image` honoring the active KDE icon theme.
pub fn make_app_icon(icon_name: &str, pixel_size: i32) -> gtk4::Image {
    make_themed_icon(icon_name, pixel_size)
}
