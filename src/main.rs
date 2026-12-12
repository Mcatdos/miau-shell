mod apps;
mod launcher;
mod liquid_glass;
mod settings;
mod state;
mod taskbar;
mod wallpaper;

use gtk4::gdk;
use gtk4::prelude::*;
use std::rc::Rc;

const APP_ID: &str = "dev.obed.MiauShell";

const APP_CSS: &str = r#"
window.transparent-window {
    background: transparent;
}

.dock-btn {
    background: transparent;
    border: none;
    border-radius: 14px;
    padding: 6px;
    min-width: 42px;
    min-height: 42px;
    color: rgba(255, 255, 255, 0.95);
    transition: all 140ms ease;
}

.dock-btn:hover {
    background: rgba(255, 255, 255, 0.18);
}

.dock-btn:active {
    background: rgba(255, 255, 255, 0.28);
}

.light-glass-text .dock-btn,
.light-glass-text .dock-time,
.light-glass-text .dock-date,
.light-glass-text .app-tile-label,
.light-glass-text .launcher-hint {
    color: rgba(20, 20, 24, 0.92);
}

.light-glass-text .dock-btn:hover {
    background: rgba(0, 0, 0, 0.10);
}

.dock-sep {
    background: rgba(255, 255, 255, 0.25);
    min-width: 1px;
    margin-top: 8px;
    margin-bottom: 8px;
}

.dock-clock {
    padding-left: 6px;
    padding-right: 6px;
}

.dock-time {
    font-weight: 700;
    font-size: 14px;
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

        let settings_win = settings::build_settings_window(app, shared.clone());
        let on_open_settings: Rc<dyn Fn()> = {
            let s_win = settings_win.clone();
            Rc::new(move || {
                s_win.present();
            })
        };

        let launcher_win =
            launcher::build_launcher(app, shared.clone(), on_open_settings.clone());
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

        let taskbar_win = taskbar::build_taskbar(
            app,
            shared.clone(),
            on_toggle_launcher,
            on_open_settings,
        );
        taskbar_win.present();
    });

    app.run();
}
