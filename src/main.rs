mod apps;
mod context_menu;
mod desktop;
mod hotkey;
mod icons;
mod kwin_capture;
mod launch_anim;
mod launcher;
mod liquid_glass;
mod plasma_import;
mod plasmoids;
mod settings;
mod state;
mod taskbar;
mod tray;
mod wallpaper;
mod windows;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const APP_ID: &str = "dev.obed.MiauShell";

const APP_CSS: &str = r#"
window.transparent-window {
    background: transparent;
}

.live-blur-dock {
    background: transparent;
    backdrop-filter: blur(2px);
    border-radius: 9999px;
}

.live-blur-dock-flat {
    background: transparent;
    backdrop-filter: blur(2px);
    border-radius: 0px;
}

.live-blur-launcher {
    background: transparent;
    backdrop-filter: blur(2px);
    border-radius: 26px;
}

.live-blur-menu {
    background: transparent;
    backdrop-filter: blur(2px);
    border-radius: 18px;
}

gridview.launcher-grid {
    background: transparent;
}

gridview.launcher-grid > child {
    background: transparent;
    padding: 4px;
}

gridview.launcher-grid > child:hover,
gridview.launcher-grid > child:selected {
    background: transparent;
}

.tray-box {
    padding: 0 2px;
}

.tray-btn {
    background: transparent;
    border: none;
    border-radius: 9999px;
    padding: 4px;
    min-width: 26px;
    min-height: 26px;
    transition: transform 140ms ease, background 120ms ease;
}

.tray-btn:hover {
    background: rgba(255, 255, 255, 0.22);
    transform: scale(1.14);
}

.dock-dragging-source {
    opacity: 0.16;
    transform: scale(0.70);
}

.dock-drag-ghost {
    background: rgba(56, 189, 248, 0.28);
    border: 1.5px solid rgba(125, 211, 252, 0.85);
    border-radius: 14px;
    padding: 5px;
    box-shadow: 0 10px 24px rgba(0, 0, 0, 0.45), 0 0 14px rgba(56, 189, 248, 0.45);
    transform: scale(1.16);
}

.dock-scroll {
    background: transparent;
}

.dock-btn {
    background: transparent;
    border: none;
    border-radius: 12px;
    padding: 4px 6px;
    color: rgba(255, 255, 255, 0.95);
    transition: transform 180ms cubic-bezier(0.22, 1.0, 0.36, 1.0), background 140ms ease;
}

.dock-btn:hover {
    background: rgba(255, 255, 255, 0.20);
}

.dock-cap-btn {
    border-radius: 9999px;
    padding: 4px;
}

.dock-cap-btn:hover {
    background: rgba(255, 255, 255, 0.24);
    transform: scale(1.06);
}

.launcher-click-catcher {
    background: rgba(0, 0, 0, 0.01);
}

.task-btn {
    transition: transform 190ms cubic-bezier(0.22, 1.0, 0.36, 1.0), background 140ms ease, box-shadow 160ms ease;
}

.task-btn:hover {
    transform: translateY(-5px) scale(1.22);
    background: rgba(255, 255, 255, 0.24);
    box-shadow: 0 6px 14px rgba(0, 0, 0, 0.28);
}

.dock-scrolling-pop .task-btn {
    transform: translateY(-3px) scale(1.08);
}

.dock-scrolling-pop .task-btn:hover {
    transform: translateY(-7px) scale(1.26);
}

.dock-scroll-arrow {
    background: rgba(255, 255, 255, 0.14);
    border: none;
    border-radius: 10px;
    min-width: 22px;
    min-height: 28px;
    padding: 0 4px;
    font-size: 16px;
    font-weight: 800;
    color: rgba(255, 255, 255, 0.92);
    transition: all 120ms ease;
}

.dock-scroll-arrow:hover {
    background: rgba(255, 255, 255, 0.28);
    transform: scale(1.10);
}

.dock-scroll-arrow-dim {
    opacity: 0.24;
}

.light-glass-text .dock-scroll-arrow {
    background: rgba(0, 0, 0, 0.08);
    color: rgba(20, 20, 24, 0.90);
}

.dock-btn:active {
    background: rgba(255, 255, 255, 0.28);
}

.task-running {
    background: rgba(255, 255, 255, 0.08);
}

.task-active {
    background: rgba(255, 255, 255, 0.24);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.28);
}

.task-minimized {
    opacity: 0.65;
}

.dock-drop-target {
    background: rgba(56, 189, 248, 0.30);
    box-shadow: inset 3px 0 0 #38BDF8, 0 0 0 1px rgba(56, 189, 248, 0.65);
}

.task-title {
    font-size: 12px;
    font-weight: 500;
    color: rgba(255, 255, 255, 0.94);
}

.task-dot-active {
    min-width: 14px;
    min-height: 3px;
    border-radius: 2px;
    background: #38BDF8;
}

.task-dot-open {
    min-width: 5px;
    min-height: 3px;
    border-radius: 2px;
    background: rgba(255, 255, 255, 0.72);
}

.light-glass-text .dock-btn,
.light-glass-text .dock-time,
.light-glass-text .dock-date,
.light-glass-text .task-title,
.light-glass-text .app-tile-label,
.light-glass-text .launcher-hint,
.light-glass-text .desktop-widget-header,
.light-glass-text .widget-clock-time,
.light-glass-text .widget-clock-date,
.light-glass-text .widget-stat,
.light-glass-text .widget-media-title,
.light-glass-text .widget-media-artist {
    color: rgba(20, 20, 24, 0.92);
}

.light-glass-text .dock-btn:hover {
    background: rgba(0, 0, 0, 0.10);
}

.light-glass-text .task-active {
    background: rgba(0, 0, 0, 0.14);
}

.light-glass-text .task-dot-open {
    background: rgba(20, 20, 24, 0.55);
}

.dock-sep {
    background: rgba(255, 255, 255, 0.25);
    min-width: 1px;
    margin-top: 6px;
    margin-bottom: 6px;
}

.dock-clock {
    padding-left: 6px;
    padding-right: 6px;
}

.dock-time {
    font-weight: 700;
    font-size: 13px;
    color: rgba(255, 255, 255, 0.96);
}

.dock-date {
    font-size: 10px;
    color: rgba(255, 255, 255, 0.72);
}

.launcher-search {
    background: rgba(255, 255, 255, 0.16);
    color: white;
    border: 1px solid rgba(255, 255, 255, 0.24);
    border-radius: 14px;
    padding: 4px 10px;
    min-height: 36px;
}

.light-glass-text .launcher-search {
    background: rgba(255, 255, 255, 0.55);
    color: #1c1c1e;
    border-color: rgba(0, 0, 0, 0.16);
}

.launcher-pill-btn {
    background: rgba(255, 255, 255, 0.16);
    color: white;
    border: 1px solid rgba(255, 255, 255, 0.22);
    border-radius: 14px;
    padding: 4px 12px;
}

.launcher-pill-btn:hover {
    background: rgba(255, 255, 255, 0.26);
}

.light-glass-text .launcher-pill-btn {
    background: rgba(0, 0, 0, 0.08);
    color: #1c1c1e;
    border-color: rgba(0, 0, 0, 0.14);
}

.launcher-hint {
    font-size: 11px;
    color: rgba(255, 255, 255, 0.70);
}

.launcher-drag-bar {
    padding: 2px 4px;
}

.launcher-title {
    font-size: 15px;
    font-weight: 800;
    color: rgba(255, 255, 255, 0.96);
}

.launcher-chip {
    background: rgba(255, 255, 255, 0.12);
    color: rgba(255, 255, 255, 0.90);
    border: 1px solid rgba(255, 255, 255, 0.18);
    border-radius: 14px;
    padding: 3px 10px;
    font-size: 12px;
}

.launcher-chip:hover {
    background: rgba(255, 255, 255, 0.22);
}

.launcher-chip-active {
    background: #0A84FF;
    color: white;
    border-color: #38BDF8;
}

.launcher-cat-header {
    font-size: 13px;
    font-weight: 700;
    color: rgba(255, 255, 255, 0.88);
    margin-top: 6px;
}

.launcher-date-badge {
    font-size: 10px;
    color: rgba(255, 255, 255, 0.65);
}

.light-glass-text .launcher-title,
.light-glass-text .launcher-cat-header {
    color: rgba(20, 20, 24, 0.94);
}

.light-glass-text .launcher-chip {
    background: rgba(0, 0, 0, 0.08);
    color: #1c1c1e;
    border-color: rgba(0, 0, 0, 0.14);
}

.light-glass-text .launcher-chip-active {
    background: #0A84FF;
    color: white;
}

.light-glass-text .launcher-date-badge {
    color: rgba(20, 20, 24, 0.62);
}

.launcher-scroll {
    background: transparent;
}

.app-tile {
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 16px;
    padding: 4px;
    transition: background 80ms ease;
}

.app-tile:hover {
    background: rgba(255, 255, 255, 0.20);
    border-color: rgba(255, 255, 255, 0.30);
}

.app-tile-pinned {
    border-color: rgba(10, 132, 255, 0.65);
}

.app-tile-label {
    font-size: 12px;
    color: rgba(255, 255, 255, 0.94);
}

.desktop-widget-header {
    font-size: 11px;
    font-weight: 700;
    color: rgba(255, 255, 255, 0.72);
}

.desktop-widget-close {
    background: transparent;
    border: none;
    min-width: 20px;
    min-height: 20px;
    padding: 0 5px;
    border-radius: 10px;
    color: rgba(255, 255, 255, 0.65);
}

.desktop-widget-close:hover {
    background: rgba(255, 69, 58, 0.75);
    color: white;
}

.widget-clock-time {
    font-size: 38px;
    font-weight: 800;
    color: rgba(255, 255, 255, 0.98);
}

.widget-clock-date {
    font-size: 13px;
    color: rgba(255, 255, 255, 0.80);
}

.widget-stat {
    font-size: 14px;
    font-weight: 600;
    color: rgba(255, 255, 255, 0.92);
}

.widget-media-title {
    font-size: 14px;
    font-weight: 700;
    color: rgba(255, 255, 255, 0.96);
}

.widget-media-artist {
    font-size: 12px;
    color: rgba(255, 255, 255, 0.76);
}

.widget-note-view {
    background: transparent;
    color: rgba(255, 255, 255, 0.94);
    font-size: 13px;
}

.widget-note-view text {
    background: transparent;
    color: inherit;
}

.settings-title {
    font-size: 24px;
    font-weight: 800;
}

.settings-section {
    font-size: 13px;
    font-weight: 700;
    color: #0A84FF;
}

.settings-sub {
    font-size: 14px;
    font-weight: 700;
    opacity: 0.85;
}

.settings-hint, .settings-subtext, .settings-value {
    font-size: 12px;
    opacity: 0.72;
}

.preview-frame {
    border-radius: 16px;
}

.chip-btn {
    border-radius: 18px;
    padding: 5px 13px;
    border: 1px solid #0A84FF;
    color: #0A84FF;
    background: transparent;
}

.chip-selected {
    background: #0A84FF;
    color: white;
}

.link-btn {
    color: #0A84FF;
    border-radius: 12px;
}

.danger-btn {
    color: #FF453A;
    border-radius: 12px;
}

.glass-ctx-title {
    font-size: 13px;
    font-weight: 700;
    color: rgba(255, 255, 255, 0.96);
}

.glass-ctx-subtitle {
    font-size: 11px;
    color: rgba(255, 255, 255, 0.68);
}

.glass-ctx-sep {
    background: rgba(255, 255, 255, 0.20);
    min-height: 1px;
}

.glass-ctx-item {
    background: transparent;
    border: none;
    border-radius: 10px;
    padding: 7px 10px;
    color: rgba(255, 255, 255, 0.94);
    font-size: 13px;
    transition: all 100ms ease;
}

.glass-ctx-item:hover {
    background: rgba(255, 255, 255, 0.20);
}

.glass-ctx-destructive {
    color: #FF6961;
}

.glass-ctx-destructive:hover {
    background: rgba(255, 69, 58, 0.28);
    color: white;
}

.light-glass-text .glass-ctx-title,
.light-glass-text .glass-ctx-item {
    color: rgba(20, 20, 24, 0.94);
}

.light-glass-text .glass-ctx-subtitle {
    color: rgba(20, 20, 24, 0.64);
}

.light-glass-text .glass-ctx-sep {
    background: rgba(0, 0, 0, 0.14);
}

.light-glass-text .glass-ctx-item:hover {
    background: rgba(0, 0, 0, 0.10);
}

.light-glass-text .glass-ctx-destructive {
    color: #D70015;
}
"#;

fn detect_primary_monitor(preferred_connector: Option<&str>) -> (Option<gdk::Monitor>, i32, i32, u32, u32) {
    if let Some(display) = gdk::Display::default() {
        let monitors = display.monitors();
        let mut chosen: Option<gdk::Monitor> = None;

        // 1. Honor user's saved monitor preference from Settings
        if let Some(pref) = preferred_connector {
            for i in 0..monitors.n_items() {
                if let Some(obj) = monitors.item(i) {
                    if let Ok(mon) = obj.downcast::<gdk::Monitor>() {
                        if mon.connector().map(|c| c == pref).unwrap_or(false) {
                            chosen = Some(mon);
                            break;
                        }
                    }
                }
            }
        }

        // 2. Fallback to monitor at (0,0) or first valid monitor
        if chosen.is_none() {
            for i in 0..monitors.n_items() {
                if let Some(obj) = monitors.item(i) {
                    if let Ok(mon) = obj.downcast::<gdk::Monitor>() {
                        let g = mon.geometry();
                        if g.x() == 0 && g.y() == 0 && g.width() > 0 && g.height() > 0 {
                            chosen = Some(mon);
                            break;
                        }
                        if chosen.is_none() && g.width() > 0 && g.height() > 0 {
                            chosen = Some(mon);
                        }
                    }
                }
            }
        }

        if let Some(mon) = chosen {
            let g = mon.geometry();
            return (
                Some(mon),
                g.x(),
                g.y(),
                g.width().max(640) as u32,
                g.height().max(480) as u32,
            );
        }
    }
    (None, 0, 0, 1366, 768)
}

fn main() {
    // Tune glibc allocator before GTK/Wayland spawn threads: cap arenas to 2, mmap >=128 KiB
    // so temporary decoded images/buffers return immediately via munmap(), and trim eagerly.
    state::configure_low_ram_allocator();

    // Use GTK4's lightweight OpenGL GPU renderer ("gl", NOT Vulkan):
    // gives locked 60 FPS scrolling, dragging, and backdrop-filter blur on Intel UHD
    // while saving ~45 MiB compared to Vulkan! Override via GSK_RENDERER if desired.
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "gl");
    }

    let app = gtk4::Application::builder().application_id(APP_ID).build();

    app.connect_activate(|app| {
        if let Some(display) = gdk::Display::default() {
            let provider = gtk4::CssProvider::new();
            provider.load_from_string(APP_CSS);
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let pre_cfg = liquid_glass::ShellConfig::load();
        let (primary_mon, mx, my, sw, sh) =
            detect_primary_monitor(pre_cfg.monitor_connector.as_deref());
        let primary_conn = primary_mon
            .as_ref()
            .and_then(|m| m.connector().map(|s| s.to_string()));
        let shared = state::AppState::new(mx, my, sw, sh, primary_conn);
        let ctx_menu =
            context_menu::GlassContextMenu::new(app, shared.clone(), primary_mon.as_ref());
        let animator =
            launch_anim::LaunchAnimator::new(app, shared.clone(), primary_mon.as_ref());

        // Lazy-create & destroy Settings and Widgets Gallery on demand so idle RAM stays minimal!
        let settings_slot: Rc<RefCell<Option<gtk4::Window>>> = Rc::new(RefCell::new(None));
        let on_open_settings: Rc<dyn Fn()> = {
            let app_c = app.clone();
            let st_c = shared.clone();
            let anim_c = animator.clone();
            let slot_c = settings_slot.clone();
            Rc::new(move || {
                let existing = slot_c.borrow().clone();
                if let Some(w) = existing {
                    if w.is_visible() {
                        w.present();
                        return;
                    }
                }
                let w = settings::build_settings_window(&app_c, st_c.clone(), anim_c.clone());
                let slot_d = slot_c.clone();
                w.connect_destroy(move |_| {
                    *slot_d.borrow_mut() = None;
                    state::trim_heap();
                });
                *slot_c.borrow_mut() = Some(w.clone());
                w.present();
            })
        };

        let widgets_slot: Rc<RefCell<Option<gtk4::Window>>> = Rc::new(RefCell::new(None));
        let on_open_widgets: Rc<dyn Fn()> = {
            let app_c = app.clone();
            let st_c = shared.clone();
            let slot_c = widgets_slot.clone();
            Rc::new(move || {
                let existing = slot_c.borrow().clone();
                if let Some(w) = existing {
                    if w.is_visible() {
                        w.present();
                        return;
                    }
                }
                let w = desktop::build_widgets_gallery(&app_c, st_c.clone());
                let slot_d = slot_c.clone();
                w.connect_destroy(move |_| {
                    *slot_d.borrow_mut() = None;
                    state::trim_heap();
                });
                *slot_c.borrow_mut() = Some(w.clone());
                w.present();
            })
        };

        let launcher_win = launcher::build_launcher(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            ctx_menu.clone(),
            animator.clone(),
            on_open_settings.clone(),
        );
        let on_toggle_launcher: Rc<dyn Fn()> = {
            let l_win = launcher_win.clone();
            let menu_c = ctx_menu.clone();
            let st_t = shared.clone();
            Rc::new(move || {
                menu_c.hide();
                if l_win.is_visible() {
                    l_win.set_visible(false);
                } else {
                    // Capture real open windows right BEFORE showing Launcher (~6 ms, 0 child processes!)
                    // so MiauLauncher Liquid Glass refracts the actual windows underneath!
                    st_t.borrow_mut().capture_live_screen_now();
                    l_win.present();
                }
            })
        };

        let desktop_win = desktop::build_desktop(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            ctx_menu.clone(),
            animator.clone(),
            on_toggle_launcher.clone(),
            on_open_widgets.clone(),
            on_open_settings.clone(),
        );
        if shared.borrow().config.desktop_enabled {
            desktop_win.present();
        }

        let taskbar_win = taskbar::build_taskbar(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            ctx_menu.clone(),
            animator.clone(),
            on_toggle_launcher.clone(),
            on_open_widgets.clone(),
            on_open_settings.clone(),
        );
        taskbar_win.present();

        // Spawn independent wallpaper desktop + optional customizable taskbar for every monitor!
        // Each secondary window automatically hides itself if its monitor is currently primary.
        if let Some(display) = gdk::Display::default() {
            let monitors = display.monitors();
            for i in 0..monitors.n_items() {
                if let Some(obj) = monitors.item(i) {
                    if let Ok(mon) = obj.downcast::<gdk::Monitor>() {
                        let conn = mon
                            .connector()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| format!("Monitor {}", i + 1));
                        let _sec_desk = desktop::build_secondary_desktop(
                            app,
                            shared.clone(),
                            &mon,
                            conn.clone(),
                            ctx_menu.clone(),
                            on_open_settings.clone(),
                        );
                        let _sec_dock = taskbar::build_secondary_taskbar(
                            app,
                            shared.clone(),
                            &mon,
                            conn,
                            ctx_menu.clone(),
                            animator.clone(),
                            on_toggle_launcher.clone(),
                            on_open_widgets.clone(),
                            on_open_settings.clone(),
                        );
                    }
                }
            }
        }

        // Trim startup allocations (desktop files scan, initial wallpaper decode) after first paint
        glib::timeout_add_seconds_local_once(2, || {
            state::trim_heap();
        });

        // Global Windows / Meta key tap listener -> pops App Launcher above ALL windows!
        let meta_listener = hotkey::MetaKeyListener::start();
        let last_meta = Rc::new(Cell::new(meta_listener.count()));

        // Sync open windows and Windows/Meta key into GTK UI (0 child processes, 0 polling screenshots!)
        let last_win_ver = Rc::new(Cell::new(0u64));
        let st_poll = shared.clone();
        let toggle_meta = on_toggle_launcher;
        glib::timeout_add_local(Duration::from_millis(60), move || {
            let mcount = meta_listener.count();
            if mcount != last_meta.get() {
                last_meta.set(mcount);
                toggle_meta();
            }

            let (ver, list) = st_poll.borrow().window_tracker.snapshot();
            if ver != last_win_ver.get() {
                last_win_ver.set(ver);
                st_poll.borrow_mut().open_windows = list;
                state::notify_windows_change(&st_poll);
            }
            glib::ControlFlow::Continue
        });
    });

    app.run();
}
