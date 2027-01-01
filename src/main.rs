mod app_search;
mod activities;
mod app_facts;
mod apps;
mod audio_home;
mod bluetooth;
mod bubble_physics;
mod calc;
mod calendar;
mod capture;
mod clipboard;
mod clock;
mod context_menu;
mod controls;
mod desktop;
mod desktop_icons;
mod disks;
mod flock;
mod games;
mod glass_panel;
mod hints;
mod hotkey;
mod icons;
mod jobs;
mod kde_look;
mod kwin_capture;
mod kwin_glass_bridge;
mod launcher;
mod liquid_glass;
mod magnet;
mod menubar;
mod mixer;
mod monitor;
mod notifications;
mod osd;
mod overflow_drawer;
mod phone;
mod photos;
mod plasma_import;
mod popup;
mod plasmoids;
mod quick_panel;
mod recents;
mod recorder;
mod screens;
mod settings;
mod setup;
mod shortcuts;
mod slides;
mod state;
mod switcher;
mod sys_control;
mod taskbar;
mod theme;
mod tile_grid;
mod tile_rows;
mod tools;
mod tray;
mod tv;
mod ui;
mod update;
mod wallpaper;
mod weather;
mod window_preview;
mod windows;
mod workspaces;

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::LayerShell;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

const APP_ID: &str = "dev.obed.MiauShell";

const APP_CSS: &str = include_str!("style.css");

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

    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(a) if a == photos::WORD => return photos::run(args.collect()),
        Some(a) if a == tv::WORD => return tv::run(args.collect()),
        Some(a) if a == monitor::WORD => return monitor::run(args.collect()),
        Some(a) if a == games::WORD => return games::rehearse(),
        Some(a) if a == "--version" => return println!("miau-shell {}", update::VERSION),
        Some(a) if [setup::REPLACE, setup::GIVE_BACK, setup::PREPARE, setup::UNDO].iter().any(|w| a == *w) => {
            let more = args.next().unwrap_or_default();
            std::process::exit(setup::from_terminal(&a.to_string_lossy(), &more.to_string_lossy()))
        }
        _ => {}
    }
    state::choose_renderer();

    let app = gtk4::Application::builder().application_id(APP_ID).build();

    let started = Cell::new(false);
    app.connect_activate(move |app| {
        // Running `miau-shell` again activates this same process: do not build everything twice
        if started.replace(true) {
            return;
        }
        if let Some(display) = gdk::Display::default() {
            let provider = gtk4::CssProvider::new();
            provider.load_from_string(APP_CSS);
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let first_time = !liquid_glass::ShellConfig::config_path().exists();
        let pre_cfg = liquid_glass::ShellConfig::load();
        let (primary_mon, mx, my, sw, sh) =
            detect_primary_monitor(pre_cfg.monitor_connector.as_deref());
        let primary_conn = primary_mon
            .as_ref()
            .and_then(|m| m.connector().map(|s| s.to_string()));
        // Before looking for the applications: these are some of them. Almost always there is nothing to write
        monitor::install(pre_cfg.tasks_ours != Some(false));
        photos::install();
        tv::install();
        clock::install();
        let shared = state::AppState::new(pre_cfg, mx, my, sw, sh, primary_conn);
        let shared_tray = tray::TrayManager::new();
        let ctx_menu =
            context_menu::GlassContextMenu::new(app, shared.clone(), primary_mon.as_ref());
        let notif_center =
            notifications::NotificationCenter::new(app, shared.clone(), primary_mon.as_ref());

        theme::apply(&shared.borrow().config.theme);
        kde_look::follow(&shared);
        // Every blink of a text cursor redraws its whole window, 15 to 30 times per second
        if let Some(settings) = gtk4::Settings::default() {
            settings.set_gtk_cursor_blink(false);
        }

        // Initialize KWin 6 real-time GPU Liquid Glass shared-memory bridge & version watcher!
        kwin_glass_bridge::sync_config(&shared.borrow().config);
        match kwin_glass_bridge::check_kwin_plugin_status() {
            kwin_glass_bridge::KwinPluginStatus::InstalledInactive(_) => {
                kwin_glass_bridge::try_load_kwin_effect();
            }
            kwin_glass_bridge::KwinPluginStatus::NeedsUpdate {
                kwin_ver,
                plugin_ver,
            } => {
                let _ = std::process::Command::new("notify-send")
                    .args([
                        "-a",
                        "MiauShell",
                        "KWin se actualizó — Liquid Glass GPU",
                        &format!(
                            "KWin ahora es {kwin_ver} (el plugin era {plugin_ver}). Ábrelo en Ajustes de miau-shell → Cristal para compilarlo de nuevo."
                        ),
                    ])
                    .spawn();
            }
            _ => {}
        }
        jobs::serve(shared.clone(), notif_center.clone());
        slides::start(shared.clone());
        let disks = disks::Disks::watch();
        let phones = phone::Phones::watch();
        let osd = osd::Osd::new(app, shared.clone(), primary_mon.as_ref());
        let clock = clock::Clock::start(app, &shared, notif_center.clone());
        let controls = controls::Controls::start(app, &shared, &osd);
        let mixer = mixer::Mixer::start(app, &shared);
        let recorder = recorder::Recorder::new(shared.clone(), notif_center.clone(), osd.clone());
        let capture = capture::Capture::new(app, shared.clone(), notif_center.clone(), osd.clone(), recorder.clone());
        let tools = tools::Tools::new(notif_center.clone(), osd.clone(), capture.clone(), recorder.clone());
        // Once the desktop is up, not to make it wait
        {
            let recorder = recorder.clone();
            glib::timeout_add_local_once(Duration::from_secs(6), move || recorder.resume_replay());
        }
        let quick_panel = quick_panel::QuickPanel::new(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            notif_center.clone(),
            disks.clone(),
            phones.clone(),
            tools.clone(),
            clock.clone(),
        );
        {
            let panel = quick_panel.clone();
            audio_home::connect_changed(move |devices| {
                if devices {
                    panel.devices_changed();
                }
            });
            audio_home::start();
        }
        {
            let (notifs, all) = (notif_center.clone(), disks.clone());
            // Volume and notification about it: it goes away with what was plugged in
            let told: Rc<RefCell<Vec<(String, u32)>>> = Rc::default();
            {
                let (notifs, all, told) = (notif_center.clone(), disks.clone(), told.clone());
                disks.connect_changed(move || {
                    let here = all.volumes();
                    let gone: Vec<u32> = told.borrow().iter().filter(|(k, _)| !here.iter().any(|v| v.key() == k)).map(|t| t.1).collect();
                    told.borrow_mut().retain(|(_, id)| !gone.contains(id));
                    for id in gone {
                        notifs.remove(id);
                    }
                });
            }
            disks.connect_added(move |v| {
                let notice = notifications::Notice {
                    app_name: "Unidades".into(),
                    icon: v.icon.trim_end_matches("-symbolic").into(),
                    summary: v.name.clone(),
                    body: "Lista para usarse".into(),
                    actions: vec![("open".into(), "Abrir".into()), ("eject".into(), "Expulsar".into())],
                    transient: true,
                    ..Default::default()
                };
                // The password is asked for in the panel
                if v.locked {
                    return;
                }
                let key = v.key().to_string();
                let (all, v, answers) = (all.clone(), v.clone(), notifs.clone());
                let id = notifs.tell(notice, move |action| {
                    let (all, v, answers, open) = (all.clone(), v.clone(), answers.clone(), action == "open");
                    glib::spawn_future_local(async move {
                        let said = if open {
                            all.open(&v, None).await.map(|at| {
                                apps::show_folder(&at);
                                None
                            })
                        } else {
                            all.eject(&v).await.map(|()| Some("Ya puedes quitarla".to_string()))
                        };
                        if let Some(body) = said.unwrap_or_else(Some) {
                            let (summary, icon) = (v.name, v.icon.trim_end_matches("-symbolic").into());
                            let done = notifications::Notice {
                                app_name: "Unidades".into(),
                                icon,
                                summary,
                                body,
                                transient: true,
                                ..Default::default()
                            };
                            answers.tell(done, |_| {});
                        }
                    });
                });
                told.borrow_mut().push((key, id));
            });
        }
        let overflow_drawer =
            overflow_drawer::OverflowDrawer::new(app, shared.clone(), primary_mon.as_ref());
        let win_preview =
            window_preview::WindowPreviewPopup::new(app, shared.clone(), primary_mon.as_ref());
        let clipboard_mgr = clipboard::ClipboardManager::start();
        let clipboard_popup = clipboard::ClipboardPopup::new(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            clipboard_mgr,
        );

        // Lazy-create & destroy Settings and Widgets Gallery on demand so idle RAM stays minimal!
        let settings_slot: Rc<RefCell<Option<Rc<settings::Settings>>>> = Rc::default();
        {
            let slot = settings_slot.clone();
            audio_home::connect_changed(move |_| {
                let open = slot.borrow().clone();
                if let Some(settings) = open {
                    settings.sound_changed();
                }
            });
        }
        // In the section with this name, or in the one where it was
        let open_settings_at: Rc<dyn Fn(Option<&str>)> = {
            let (app, state, slot, panels) = (app.clone(), shared.clone(), settings_slot, quick_panel.clone());
            Rc::new(move |page| {
                let open = slot.borrow().clone();
                if let Some(settings) = open {
                    page.inspect(|p| settings.show_page(p));
                    return settings.win.present();
                }
                let settings = settings::Settings::build(&app, &state, &panels);
                page.inspect(|p| settings.show_page(p));
                let win = settings.win.clone();
                let kept = slot.clone();
                win.connect_unrealize(move |_| {
                    kept.take();
                });
                slot.replace(Some(settings));
                win.present();
            })
        };
        let on_open_settings: Rc<dyn Fn()> = {
            let open = open_settings_at.clone();
            Rc::new(move || open(None))
        };
        update::start(&shared, notif_center.clone());
        if first_time {
            setup::welcome(app, &shared);
        }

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
                w.connect_unrealize(move |_| {
                    *slot_d.borrow_mut() = None;
                    state::trim_heap();
                });
                *slot_c.borrow_mut() = Some(w.clone());
                w.present();
            })
        };

        let launcher = launcher::Launcher::new(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            ctx_menu.clone(),
        );
        // Keep taskbar elevated over fullscreen apps and allow typing in Quick Panel while Launcher is open!
        {
            let st = shared.clone();
            let launcher = launcher.clone();
            quick_panel.connect_visibility_changed(move |open| {
                state::sync_dock_overlay(&st);
                launcher.share_keyboard(open);
            });
        }
        let on_toggle_launcher: Rc<dyn Fn()> = {
            let launcher = launcher.clone();
            let menu_c = ctx_menu.clone();
            let qp_c = quick_panel.clone();
            let wp_c = win_preview.clone();
            let cb_c = clipboard_popup.clone();
            Rc::new(move || {
                menu_c.hide();
                wp_c.hide_now();
                cb_c.hide();
                qp_c.hide();
                launcher.toggle();
            })
        };

        // Opens a panel from outside, e.g. for a custom keyboard shortcut in System Settings:
        //   gapplication action dev.obed.MiauShell panel "'audio'"
        {
            let act = gio::SimpleAction::new("panel", Some(glib::VariantTy::STRING));
            let qp = quick_panel.clone();
            let cb = clipboard_popup.clone();
            let tl = on_toggle_launcher.clone();
            let hands = controls.clone();
            let shoot = capture.clone();
            let films = tools.clone();
            let st_a = shared.clone();
            act.connect_activate(move |_, param| {
                let mid = st_a.borrow().screen_w as i32 / 2;
                let tab = match param.and_then(|p| p.str()) {
                    Some("launcher") => return tl(),
                    Some("clipboard") => return cb.toggle_centered(),
                    Some(p) if p == "settings" || p.starts_with("settings:") => return open_settings_at(p.strip_prefix("settings:")),
                    Some("capture") => return shoot.choose(capture::Purpose::Picture),
                    Some("record") => return films.film(tools::Film::Region),
                    Some("record-screen") => return films.film(tools::Film::Screen),
                    Some("record-window") => return films.film(tools::Film::Window),
                    Some("record-sound") => return films.film(tools::Film::Sound),
                    Some("record-pause") => return films.recorder().toggle_pause(),
                    Some("replay") => return films.recorder().save_replay(),
                    Some("tv") => return tv::open(),
                    Some("controls") => return hands.open(None),
                    Some("mixer") => return mixer.open(),
                    Some("audio") => quick_panel::QuickTab::Audio,
                    Some("network") => quick_panel::QuickTab::Network,
                    Some("power") => quick_panel::QuickTab::Power,
                    Some("bluetooth") => quick_panel::QuickTab::Bluetooth,
                    Some("notifications") => quick_panel::QuickTab::Notifications,
                    Some("disks") => quick_panel::QuickTab::Disks,
                    Some("clock") => quick_panel::QuickTab::Clock,
                    Some("calendar") => quick_panel::QuickTab::Calendar,
                    Some("phone") => quick_panel::QuickTab::Phone,
                    Some("screens") => quick_panel::QuickTab::Screens,
                    Some("tools") => quick_panel::QuickTab::Tools,
                    _ => return,
                };
                qp.toggle_at(tab, mid);
            });
            app.add_action(&act);
        }

        // The buttons of one device, by something of its number
        {
            let act = gio::SimpleAction::new("controls", Some(glib::VariantTy::STRING));
            let panel = quick_panel.clone();
            act.connect_activate(move |_, param| {
                // It is asked for from there, and it would cover it
                panel.hide();
                controls.open(param.and_then(|p| p.str()).map(str::to_string));
            });
            app.add_action(&act);
        }

        // KWin tells it while the TV mode is open, see tv/front.js
        {
            let act = gio::SimpleAction::new("tv-front", Some(glib::VariantTy::STRING));
            let st = shared.clone();
            act.connect_activate(move |_, param| state::set_tv_in_front(&st, param.and_then(|p| p.str()) == Some("on")));
            app.add_action(&act);
            // However it ends, the taskbar comes back
            let st = shared.clone();
            gio::bus_watch_name(
                gio::BusType::Session,
                tv::APP_ID,
                gio::BusNameWatcherFlags::NONE,
                |_, _, _| {},
                move |_, _| state::set_tv_in_front(&st, false),
            );
        }

        // `gapplication action dev.obed.MiauShell alarm "'5:45 Despertar'"`
        {
            let act = gio::SimpleAction::new("alarm", Some(glib::VariantTy::STRING));
            act.connect_activate(move |_, param| {
                if let Some(text) = param.and_then(|p| p.str()) {
                    clock.quick_alarm(text);
                }
            });
            app.add_action(&act);
        }

        // The picture viewer is another process: `path of the picture`
        {
            let act = gio::SimpleAction::new("wallpaper", Some(glib::VariantTy::STRING));
            let st = shared.clone();
            act.connect_activate(move |_, param| {
                if let Some(path) = param.and_then(|p| p.str()).filter(|p| std::path::Path::new(p).is_file()) {
                    slides::put(&st, path.to_string());
                }
            });
            app.add_action(&act);
        }
        let desktop_win = desktop::build_desktop(
            app,
            shared.clone(),
            primary_mon.as_ref(),
            ctx_menu.clone(),
            notif_center.clone(),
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
            shared_tray.clone(),
            ctx_menu.clone(),
            quick_panel.clone(),
            overflow_drawer.clone(),
            win_preview.clone(),
            clipboard_popup.clone(),
            notif_center.clone(),
            disks,
            phones,
            osd.clone(),
            workspaces::Pager::watch(),
            tools.clone(),
            on_toggle_launcher.clone(),
            on_open_widgets.clone(),
            on_open_settings.clone(),
        );
        taskbar_win.present();

        // Track secondary desktop + taskbar windows lazily by connector:
        // - Never creates a redundant secondary desktop for the primary monitor
        // - Never creates hidden secondary taskbar windows when `secondary_dock.enabled == false`!
        let secondary_wins: Rc<
            RefCell<HashMap<String, (gdk::Monitor, Option<gtk4::Window>, Option<gtk4::ApplicationWindow>)>>,
        > = Rc::new(RefCell::new(HashMap::new()));
        let active_mon_ref: Rc<RefCell<Option<gdk::Monitor>>> =
            Rc::new(RefCell::new(primary_mon.clone()));
        let reconciling = Rc::new(Cell::new(false));

        let reconcile_monitors: Rc<dyn Fn()> = {
            let app_m = app.clone();
            let st_m = shared.clone();
            let tb_m = taskbar_win.clone();
            let tray_m = shared_tray.clone();
            let active_m = active_mon_ref.clone();
            let sec_map = secondary_wins.clone();
            let rec_guard = reconciling.clone();
            let menu_m = ctx_menu.clone();
            let cb_toggle = on_toggle_launcher.clone();
            let cb_widgets = on_open_widgets.clone();
            let cb_settings = on_open_settings.clone();
            Rc::new(move || {
                if rec_guard.get() {
                    return;
                }
                rec_guard.set(true);
                let Some(display) = gdk::Display::default() else {
                    rec_guard.set(false);
                    return;
                };
                let monitors = display.monitors();
                let mut valid_mons: Vec<(gdk::Monitor, String, gdk::Rectangle)> = Vec::new();
                for i in 0..monitors.n_items() {
                    if let Some(obj) = monitors.item(i) {
                        if let Ok(mon) = obj.downcast::<gdk::Monitor>() {
                            let g = mon.geometry();
                            if mon.is_valid() && g.width() > 0 && g.height() > 0 {
                                let conn = mon
                                    .connector()
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| format!("Monitor {}", i + 1));
                                valid_mons.push((mon, conn, g));
                            }
                        }
                    }
                }
                if valid_mons.is_empty() {
                    rec_guard.set(false);
                    return;
                }

                // 1. Determine active primary monitor first so we NEVER create wasted secondary windows for it!
                let (preferred, cur_conn, cur_x, cur_y, cur_w, cur_h, sec_dock_on) = {
                    let st = st_m.borrow();
                    (
                        st.config.monitor_connector.clone(),
                        st.primary_connector.clone(),
                        st.mon_x,
                        st.mon_y,
                        st.screen_w as i32,
                        st.screen_h as i32,
                        st.config.secondary_dock.enabled,
                    )
                };

                let chosen = preferred
                    .as_deref()
                    .and_then(|pref| valid_mons.iter().find(|(_, c, _)| c == pref))
                    .or_else(|| valid_mons.iter().find(|(_, _, g)| g.x() == 0 && g.y() == 0))
                    .or_else(|| valid_mons.first())
                    .cloned();

                let Some((target_mon, target_conn, tg)) = chosen else {
                    rec_guard.set(false);
                    return;
                };

                // 2. Lazily ensure secondary desktop (and optional secondary dock) ONLY for non-primary monitors
                let mut sec_changed = false;
                for (mon, conn, _) in &valid_mons {
                    if conn == &target_conn {
                        // Hide any existing secondary windows on the monitor that just became primary
                        if let Some((_, s_desk_opt, s_dock_opt)) = sec_map.borrow().get(conn) {
                            if let Some(sd) = s_desk_opt {
                                sd.set_visible(false);
                            }
                            if let Some(sk) = s_dock_opt {
                                sk.set_visible(false);
                            }
                        }
                        continue;
                    }
                    let mut map = sec_map.borrow_mut();
                    let entry = map
                        .entry(conn.clone())
                        .or_insert_with(|| (mon.clone(), None, None));
                    if &entry.0 != mon {
                        entry.0 = mon.clone();
                        sec_changed = true;
                        if gtk4_layer_shell::is_supported() {
                            if let Some(ref sd) = entry.1 {
                                sd.set_visible(false);
                                sd.set_monitor(Some(mon));
                            }
                            if let Some(ref sk) = entry.2 {
                                sk.set_visible(false);
                                sk.set_monitor(Some(mon));
                            }
                        }
                    }
                    if entry.1.is_none() {
                        sec_changed = true;
                        entry.1 = Some(desktop::build_secondary_desktop(
                            &app_m,
                            st_m.clone(),
                            mon,
                            conn.clone(),
                            menu_m.clone(),
                            cb_settings.clone(),
                        ));
                    }
                    if sec_dock_on && entry.2.is_none() {
                        sec_changed = true;
                        entry.2 = Some(taskbar::build_secondary_taskbar(
                            &app_m,
                            st_m.clone(),
                            mon,
                            conn.clone(),
                            tray_m.clone(),
                            menu_m.clone(),
                            cb_toggle.clone(),
                            cb_widgets.clone(),
                            cb_settings.clone(),
                        ));
                    }
                }

                // Hide secondary windows belonging to disconnected monitors
                {
                    let live_conns: std::collections::HashSet<&str> =
                        valid_mons.iter().map(|(_, c, _)| c.as_str()).collect();
                    for (conn, (_, s_desk_opt, s_dock_opt)) in sec_map.borrow().iter() {
                        if !live_conns.contains(conn.as_str()) {
                            if let Some(sd) = s_desk_opt {
                                if sd.is_visible() {
                                    sec_changed = true;
                                }
                                sd.set_visible(false);
                            }
                            if let Some(sk) = s_dock_opt {
                                if sk.is_visible() {
                                    sec_changed = true;
                                }
                                sk.set_visible(false);
                            }
                        }
                    }
                }

                let mon_obj_changed = active_m.borrow().as_ref() != Some(&target_mon);
                let geom_changed = cur_conn.as_deref() != Some(target_conn.as_str())
                    || cur_x != tg.x()
                    || cur_y != tg.y()
                    || cur_w != tg.width()
                    || cur_h != tg.height();
                // Hidden on purpose, it comes back by itself
                let on_purpose = st_m.borrow().config.dock_visibility == liquid_glass::DockVisibility::Hidden;
                let dock_hidden = !tb_m.is_visible() && !on_purpose;

                if mon_obj_changed || geom_changed || dock_hidden {
                    *active_m.borrow_mut() = Some(target_mon.clone());
                    st_m.borrow_mut().apply_active_monitor_geometry(
                        tg.x(),
                        tg.y(),
                        tg.width() as u32,
                        tg.height() as u32,
                        Some(target_conn),
                    );
                    state::notify_monitor_change(&st_m, &target_mon);
                } else if sec_changed {
                    state::notify_secondary_change(&st_m);
                }
                rec_guard.set(false);
            })
        };

        // Also trigger lazy creation immediately if user enables secondary dock in Settings!
        {
            let rec_sec = reconcile_monitors.clone();
            shared.borrow_mut().on_secondary_change.push(rec_sec);
        }

        // Initial secondary windows setup + react immediately to hotplug / monitor power off & on!
        reconcile_monitors();
        if let Some(display) = gdk::Display::default() {
            let monitors = display.monitors();
            let rec_ev = reconcile_monitors.clone();
            monitors.connect_items_changed(move |_, _, _, _| {
                rec_ev();
                // Follow-up check after 350ms once KWin finishes updating wl_output geometry
                let rec_later = rec_ev.clone();
                glib::timeout_add_local_once(Duration::from_millis(350), move || {
                    rec_later();
                });
            });
        }
        // Lightweight 1.5s safety reconciliation in case DPMS/kscreen toggles a monitor without items-changed
        {
            let rec_poll = reconcile_monitors.clone();
            glib::timeout_add_local(Duration::from_millis(1500), move || {
                rec_poll();
                glib::ControlFlow::Continue
            });
        }

        // Trim startup allocations (desktop files scan, initial wallpaper decode) after first paint,
        // and gently return freed glibc pages every 60s so long-running sessions stay <80 MiB!
        glib::timeout_add_seconds_local_once(2, || {
            state::trim_heap();
            state::release_code_soon();
        });
        glib::timeout_add_seconds_local(60, || {
            state::trim_heap();
            glib::ControlFlow::Continue
        });

        // Watch KWin GPU plugin live state (e.g. instant hot-switch after install or KWin upgrade!)
        {
            let st_kwin = shared.clone();
            glib::timeout_add_seconds_local(5, move || {
                let st_kwin = st_kwin.clone();
                glib::spawn_future_local(async move {
                    if kwin_glass_bridge::watch_kwin_plugin_active().await {
                        kwin_glass_bridge::sync_config(&st_kwin.borrow().config);
                        state::notify_visual_change(&st_kwin);
                    }
                });
                glib::ControlFlow::Continue
            });
        }

        // Global Windows / Meta key tap + `Win + V` clipboard history listener
        let menu_for_activities = ctx_menu.clone();
        menubar::turn(shared.borrow().config.global_menu);
        switcher::follow(&shared);
        {
            let toggle = on_toggle_launcher;
            let (menu, panel, preview) = (ctx_menu, quick_panel, win_preview);
            hotkey::listen(move |tap| match tap {
                hotkey::Tap::Soon => launcher.get_ready(),
                hotkey::Tap::Launcher => toggle(),
                hotkey::Tap::Clipboard => {
                    menu.hide();
                    panel.hide();
                    preview.hide_now();
                    launcher.hide();
                    clipboard_popup.toggle_centered();
                }
            });
        }
        {
            let (st, notifs, first) = (shared.clone(), notif_center.clone(), shared.clone());
            shortcuts::listen(move |pressed| match pressed {
                shortcuts::Shortcut::Task(i) => {
                    let press = st.borrow().press_task.clone();
                    if let Some(press) = press {
                        press(i);
                    }
                }
                // Also when it is Meta: whoever says it first wins
                shortcuts::Shortcut::Launcher => hotkey::heard(hotkey::Tap::Launcher, hotkey::Source::Shortcut),
                shortcuts::Shortcut::NextTask(forward) => {
                    let s = st.borrow();
                    if let Some(id) = s.next_window(forward) {
                        s.window_tracker.activate(&id);
                    }
                }
                shortcuts::Shortcut::MoveTask(forward) => {
                    let moved = st.borrow_mut().move_active(if forward { 1 } else { -1 });
                    if moved {
                        state::notify_pins_change(&st);
                    }
                }
                shortcuts::Shortcut::Activities => {
                    let (w, h) = (st.borrow().screen_w as i32, st.borrow().screen_h as i32);
                    activities::show_menu(&menu_for_activities, (w / 2 - 134, h / 3));
                }
                shortcuts::Shortcut::NextActivity(forward) => activities::step(forward),
                shortcuts::Shortcut::ShowDesktop => st.borrow().window_tracker.toggle_show_desktop(),
                shortcuts::Shortcut::DoNotDisturb => {
                    let on = !notifs.is_dnd();
                    notifs.set_dnd(on);
                    if on {
                        osd.message("notifications-disabled-symbolic", "No molestar activado");
                    } else {
                        osd.message("preferences-desktop-notification-symbolic", "No molestar desactivado");
                    }
                }
                shortcuts::Shortcut::ClearNotifications => notifs.clear_all(),
                shortcuts::Shortcut::NextWallpaper => slides::next(&st),
                shortcuts::Shortcut::Capture => capture.choose(capture::Purpose::Picture),
                shortcuts::Shortcut::Tasks => monitor::open(&st),
                shortcuts::Shortcut::RecordRegion => tools.film(tools::Film::Region),
                shortcuts::Shortcut::RecordScreen => tools.film(tools::Film::Screen),
                shortcuts::Shortcut::RecordWindow => tools.film(tools::Film::Window),
                shortcuts::Shortcut::SaveReplay => tools.recorder().save_replay(),
                // The keyboard itself is watched too
                shortcuts::Shortcut::Clipboard => hotkey::heard(hotkey::Tap::Clipboard, hotkey::Source::Desktop),
            }, move || {
                let st = first.clone();
                glib::spawn_future_local(async move {
                    let has = |keys: Option<bool>| keys.is_some();
                    let (captures, records, tasks) = {
                        let c = &st.borrow().config;
                        (has(c.capture_key_ours), has(c.recording.keys_ours), has(c.tasks_ours))
                    };
                    if !captures && shortcuts::give_keys(shortcuts::Keys::Capture, true).await {
                        st.borrow_mut().config.capture_key_ours = Some(true);
                        st.borrow().config.save();
                    }
                    if !tasks && shortcuts::give_keys(shortcuts::Keys::Tasks, true).await {
                        st.borrow_mut().config.tasks_ours = Some(true);
                        st.borrow().config.save();
                    }
                    if !records && recorder::available() && shortcuts::give_keys(shortcuts::Keys::Record, true).await {
                        st.borrow_mut().config.recording.keys_ours = Some(true);
                        st.borrow().config.save();
                    }
                });
            });
        }
        games::watch(&shared);
        {
            let st = shared.clone();
            windows::WindowTracker::listen(move || {
                let (_, list) = st.borrow().window_tracker.snapshot();
                st.borrow_mut().open_windows = list;
                state::notify_windows_change(&st);
            });
        }
    });

    app.run();
}
