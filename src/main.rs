mod apps;
mod context_menu;
mod desktop;
mod icons;
mod launch_anim;
mod launcher;
mod liquid_glass;
mod live_backdrop;
mod plasma_import;
mod plasmoids;
mod settings;
mod state;
mod taskbar;
mod wallpaper;
mod windows;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const APP_ID: &str = "dev.obed.MiauShell";

const APP_CSS: &str = r#"
window.transparent-window {
    background: transparent;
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
    transition: all 140ms ease;
}

.dock-btn:hover {
    background: rgba(255, 255, 255, 0.18);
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

.launcher-scroll {
    background: transparent;
}

.app-tile {
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 16px;
    padding: 4px;
    transition: all 120ms ease;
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

fn detect_primary_screen_size() -> (u32, u32) {
    if let Some(display) = gdk::Display::default() {
        let monitors = display.monitors();
        if let Some(obj) = monitors.item(0) {
            if let Ok(mon) = obj.downcast::<gdk::Monitor>() {
                let geom = mon.geometry();
                if geom.width() > 0 && geom.height() > 0 {
                    return (geom.width() as u32, geom.height() as u32);
                }
            }
        }
    }
    (1366, 768)
}

fn main() {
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

        let (sw, sh) = detect_primary_screen_size();
        let shared = state::AppState::new(sw, sh);
        let ctx_menu = context_menu::GlassContextMenu::new(app, shared.clone());
        let animator = launch_anim::LaunchAnimator::new(app, shared.clone());

        let settings_win =
            settings::build_settings_window(app, shared.clone(), animator.clone());
        let on_open_settings: Rc<dyn Fn()> = {
            let s_win = settings_win.clone();
            Rc::new(move || s_win.present())
        };

        let widgets_win = desktop::build_widgets_gallery(app, shared.clone());
        let on_open_widgets: Rc<dyn Fn()> = {
            let w_win = widgets_win.clone();
            Rc::new(move || w_win.present())
        };

        let launcher_win = launcher::build_launcher(
            app,
            shared.clone(),
            ctx_menu.clone(),
            animator.clone(),
            on_open_settings.clone(),
        );
        let on_toggle_launcher: Rc<dyn Fn()> = {
            let l_win = launcher_win.clone();
            Rc::new(move || {
                if l_win.is_visible() {
                    l_win.set_visible(false);
                } else {
                    l_win.present();
                }
            })
        };

        let desktop_win = desktop::build_desktop(
            app,
            shared.clone(),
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
            ctx_menu,
            animator,
            on_toggle_launcher,
            on_open_widgets,
            on_open_settings,
        );
        taskbar_win.present();

        // Sync open windows & live window backdrop captures into GTK UI
        let last_win_ver = Rc::new(Cell::new(0u64));
        let last_live_ver = Rc::new(Cell::new(0u64));
        let st_poll = shared.clone();
        glib::timeout_add_local(Duration::from_millis(120), move || {
            let (ver, list) = st_poll.borrow().window_tracker.snapshot();
            if ver != last_win_ver.get() {
                last_win_ver.set(ver);
                {
                    let mut st = st_poll.borrow_mut();
                    st.open_windows = list;
                    st.live_worker.trigger_refresh();
                }
                state::notify_windows_change(&st_poll);
            }

            let (lver, live_opt) = st_poll.borrow().live_worker.snapshot();
            if lver != last_live_ver.get() {
                last_live_ver.set(lver);
                if let Some(pyr) = live_opt {
                    st_poll.borrow_mut().live_backdrop = Some(pyr);
                    state::notify_visual_change(&st_poll);
                }
            }
            glib::ControlFlow::Continue
        });
    });

    app.run();
}
