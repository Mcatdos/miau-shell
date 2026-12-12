use crate::icons::make_first_available_icon;
use crate::liquid_glass::{render_liquid_panel, GlassMaterial, Surface};
use crate::state::{image_buf_to_texture, make_app_icon, notify_pins_change, SharedState};
use crate::windows::OpenWindow;
use chrono::Local;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::collections::HashSet;
use std::rc::Rc;

pub fn build_taskbar(
    app: &gtk4::Application,
    state: SharedState,
    on_toggle_launcher: Rc<dyn Fn()>,
    on_open_widgets: Rc<dyn Fn()>,
    on_open_settings: Rc<dyn Fn()>,
) -> gtk4::ApplicationWindow {
    let win = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("MiauShell Taskbar")
        .decorated(false)
        .resizable(false)
        .build();
    win.add_css_class("transparent-window");

    if gtk4_layer_shell::is_supported() {
        win.init_layer_shell();
        win.set_namespace(Some("miau-shell-taskbar"));
        win.set_layer(Layer::Top);
        win.set_anchor(Edge::Bottom, true);
        let mb = state.borrow().config.dock_margin_bottom;
        win.set_margin(Edge::Bottom, mb);
        win.set_keyboard_mode(KeyboardMode::None);
        win.auto_exclusive_zone_enable();
    }

    let overlay = gtk4::Overlay::new();

    // Liquid Glass background surface
    let glass_bg = gtk4::DrawingArea::new();
    glass_bg.set_hexpand(true);
    glass_bg.set_vexpand(true);

    let state_draw = state.clone();
    glass_bg.set_draw_func(move |_area, cr, width, height| {
        if width < 4 || height < 4 {
            return;
        }
        let mut st = state_draw.borrow_mut();
        let w = width as u32;
        let h = height as u32;
        let margin_b = st.config.dock_margin_bottom as f32;
        let panel_x = ((st.screen_w as f32) - (w as f32)) * 0.5;
        let panel_y = (st.screen_h as f32) - (h as f32) - margin_b;
        let radius = if st.config.dock_width >= (st.screen_w as i32 - 8) && st.config.dock_margin_bottom == 0 {
            0.0 // full-width bottom bar like Plasma/Windows
        } else {
            -1.0 // capsule pill radius = height / 2
        };
        let lg_type = st.config.type_for(Surface::Taskbar).cloned();
        let veil = st.config.veil_rgba(GlassMaterial::Thin);
        let backdrop = st.backdrop.clone();
        let rendered = render_liquid_panel(
            &backdrop,
            panel_x,
            panel_y,
            w,
            h,
            radius,
            lg_type.as_ref(),
            veil,
            &mut st.disp_cache,
        );
        drop(st);

        let texture = image_buf_to_texture(&rendered);
        let snapshot = gtk4::Snapshot::new();
        snapshot.append_texture(
            &texture,
            &gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
        );
        if let Some(node) = snapshot.to_node() {
            node.draw(cr);
        }
    });

    // Foreground dock content
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bar.add_css_class("dock-bar");
    bar.set_valign(gtk4::Align::Center);

    // 1. App Launcher button (uses active KDE icon theme!)
    let apps_btn = gtk4::Button::new();
    apps_btn.add_css_class("dock-btn");
    apps_btn.set_tooltip_text(Some("Abrir aplicaciones"));
    {
        let cb = on_toggle_launcher.clone();
        apps_btn.connect_clicked(move |_| cb());
    }
    bar.append(&apps_btn);

    let sep1 = gtk4::Separator::new(gtk4::Orientation::Vertical);
    sep1.add_css_class("dock-sep");
    bar.append(&sep1);

    // 2. Scrollable strip for Pinned Apps + Open Windows (scroll with mouse wheel!)
    let tasks_strip = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
    tasks_strip.set_valign(gtk4::Align::Center);

    let tasks_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::External)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_width(true)
        .propagate_natural_height(true)
        .hexpand(true)
        .child(&tasks_strip)
        .build();
    tasks_scroll.add_css_class("dock-scroll");

    // Mouse-wheel vertical -> smooth horizontal scroll between apps/tabs!
    let wheel = gtk4::EventControllerScroll::new(
        gtk4::EventControllerScrollFlags::VERTICAL | gtk4::EventControllerScrollFlags::HORIZONTAL,
    );
    {
        let sc = tasks_scroll.clone();
        wheel.connect_scroll(move |_, dx, dy| {
            let hadj = sc.hadjustment();
            let delta = if dy.abs() > dx.abs() { dy } else { dx };
            let next = (hadj.value() + delta * 54.0)
                .clamp(hadj.lower(), (hadj.upper() - hadj.page_size()).max(hadj.lower()));
            hadj.set_value(next);
            glib::Propagation::Stop
        });
    }
    tasks_scroll.add_controller(wheel);
    bar.append(&tasks_scroll);

    let sep2 = gtk4::Separator::new(gtk4::Orientation::Vertical);
    sep2.add_css_class("dock-sep");
    bar.append(&sep2);

    // 3. Widgets gallery quick button
    let widgets_btn = gtk4::Button::new();
    widgets_btn.add_css_class("dock-btn");
    widgets_btn.set_tooltip_text(Some("Widgets de KDE y Escritorio"));
    {
        let cb = on_open_widgets.clone();
        widgets_btn.connect_clicked(move |_| cb());
    }
    bar.append(&widgets_btn);

    // 4. Live Clock
    let clock_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    clock_box.set_valign(gtk4::Align::Center);
    clock_box.add_css_class("dock-clock");
    let time_lbl = gtk4::Label::new(None);
    time_lbl.add_css_class("dock-time");
    let date_lbl = gtk4::Label::new(None);
    date_lbl.add_css_class("dock-date");
    clock_box.append(&time_lbl);
    clock_box.append(&date_lbl);
    bar.append(&clock_box);

    let update_clock = {
        let time_lbl = time_lbl.clone();
        let date_lbl = date_lbl.clone();
        move || {
            let now = Local::now();
            time_lbl.set_text(&now.format("%H:%M").to_string());
            date_lbl.set_text(&now.format("%d/%m").to_string());
        }
    };
    update_clock();
    glib::timeout_add_seconds_local(1, move || {
        update_clock();
        glib::ControlFlow::Continue
    });

    // 5. Settings button (KDE themed)
    let settings_btn = gtk4::Button::new();
    settings_btn.add_css_class("dock-btn");
    settings_btn.set_tooltip_text(Some("Configuración de Cristal Líquido y Barra"));
    {
        let cb = on_open_settings.clone();
        settings_btn.connect_clicked(move |_| cb());
    }
    bar.append(&settings_btn);

    overlay.set_child(Some(&glass_bg));
    overlay.add_overlay(&bar);
    overlay.set_measure_overlay(&bar, true);
    win.set_child(Some(&overlay));

    // Apply layout (icon size, padding, dock width, bottom margin, KDE system icons)
    let apply_layout: Rc<dyn Fn()> = {
        let state_l = state.clone();
        let win_l = win.clone();
        let bar_l = bar.clone();
        let scroll_l = tasks_scroll.clone();
        let apps_btn_l = apps_btn.clone();
        let widgets_btn_l = widgets_btn.clone();
        let settings_btn_l = settings_btn.clone();
        Rc::new(move || {
            let (icon_sz, pad, dock_w, margin_b, screen_w) = {
                let st = state_l.borrow();
                (
                    st.config.dock_icon_size.clamp(18, 56),
                    st.config.dock_padding.clamp(2, 18),
                    st.config.dock_width,
                    st.config.dock_margin_bottom.clamp(0, 48),
                    st.screen_w as i32,
                )
            };

            bar_l.set_margin_top(pad);
            bar_l.set_margin_bottom(pad);
            bar_l.set_margin_start((pad + 6).max(8));
            bar_l.set_margin_end((pad + 6).max(8));

            let sys_icon_sz = (icon_sz - 4).clamp(16, 40);
            apps_btn_l.set_child(Some(&make_first_available_icon(
                &[
                    "start-here-kde-plasma",
                    "start-here-kde",
                    "view-app-grid-symbolic",
                    "application-menu",
                ],
                sys_icon_sz,
            )));
            widgets_btn_l.set_child(Some(&make_first_available_icon(
                &[
                    "plasma",
                    "preferences-desktop-plasma",
                    "view-grid-symbolic",
                    "list-add",
                ],
                sys_icon_sz,
            )));
            settings_btn_l.set_child(Some(&make_first_available_icon(
                &[
                    "configure",
                    "preferences-system",
                    "emblem-system-symbolic",
                ],
                sys_icon_sz,
            )));

            if gtk4_layer_shell::is_supported() {
                win_l.set_margin(Edge::Bottom, margin_b);
            }

            // Compute width: 0 = compact auto-fit (capped at 92% of screen), >0 = user target width
            let max_w = (screen_w - 16).max(320);
            if dock_w <= 0 {
                bar_l.set_size_request(-1, -1);
                scroll_l.set_propagate_natural_width(true);
                scroll_l.set_max_content_width((max_w - 230).max(160));
                scroll_l.set_min_content_width(-1);
                win_l.set_default_size(-1, -1);
            } else {
                let target = dock_w.clamp(280, screen_w);
                bar_l.set_size_request(target, -1);
                scroll_l.set_propagate_natural_width(false);
                scroll_l.set_min_content_width((target - 240).max(120));
                scroll_l.set_max_content_width((target - 220).max(140));
                win_l.set_default_size(target, -1);
            }
        })
    };

    // Rebuild pinned apps + open windows (PlasmaShell / Windows style!)
    let rebuild_tasks: Rc<dyn Fn()> = {
        let state_p = state.clone();
        let strip_c = tasks_strip.clone();
        Rc::new(move || {
            while let Some(child) = strip_c.first_child() {
                strip_c.remove(&child);
            }

            let (pinned_ids, open_windows, icon_sz, show_titles) = {
                let st = state_p.borrow();
                (
                    st.config.pinned_apps.clone(),
                    st.open_windows.clone(),
                    st.config.dock_icon_size.clamp(18, 56),
                    st.config.show_window_titles,
                )
            };

            let mut matched_win_ids: HashSet<String> = HashSet::new();

            // A) Pinned apps (grouped with any matching open windows!)
            for pin_id in &pinned_ids {
                let desktop_app = { state_p.borrow().app_by_id(pin_id).cloned() };
                let Some(desktop_app) = desktop_app else {
                    continue;
                };

                // Find open windows belonging to this pinned app
                let matching: Vec<OpenWindow> = open_windows
                    .iter()
                    .filter(|w| window_matches_desktop_id(w, &desktop_app.id))
                    .cloned()
                    .collect();

                for m in &matching {
                    matched_win_ids.insert(m.id.clone());
                }

                let is_running = !matching.is_empty();
                let is_active = matching.iter().any(|w| w.active && !w.minimized);
                let is_minimized = is_running && matching.iter().all(|w| w.minimized);
                let title_text = matching
                    .first()
                    .map(|w| w.title.clone())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| desktop_app.name.clone());

                let btn = make_task_button(
                    &desktop_app.icon,
                    &title_text,
                    icon_sz,
                    is_running,
                    is_active,
                    is_minimized,
                    matching.len(),
                    show_titles && is_running,
                );

                let tip = if is_running {
                    format!(
                        "{} ({} abierta{})\nClic: enfocar/minimizar · Clic central: cerrar · Clic derecho: desfijar",
                        title_text,
                        matching.len(),
                        if matching.len() > 1 { "s" } else { "" }
                    )
                } else {
                    format!("{}\nClic: abrir · Clic derecho: desfijar", desktop_app.name)
                };
                btn.set_tooltip_text(Some(&tip));

                // Left click: if open -> focus/minimize; else -> launch app!
                {
                    let st_c = state_p.clone();
                    let app_l = desktop_app.clone();
                    let win_id = matching.first().map(|w| w.id.clone());
                    btn.connect_clicked(move |_| {
                        if let Some(wid) = &win_id {
                            st_c.borrow().window_tracker.toggle_or_activate(wid);
                        } else {
                            app_l.launch();
                        }
                    });
                }

                // Middle click: close running window (or launch new instance if not running)
                if let Some(first_w) = matching.first() {
                    let mid = gtk4::GestureClick::new();
                    mid.set_button(2);
                    let st_m = state_p.clone();
                    let wid = first_w.id.clone();
                    mid.connect_pressed(move |_, _, _, _| {
                        st_m.borrow().window_tracker.close(&wid);
                    });
                    btn.add_controller(mid);
                }

                // Right click: unpin
                {
                    let rc = gtk4::GestureClick::new();
                    rc.set_button(3);
                    let st_u = state_p.clone();
                    let id_u = desktop_app.id.clone();
                    rc.connect_pressed(move |_, _, _, _| {
                        st_u.borrow_mut().toggle_pin(&id_u);
                        notify_pins_change(&st_u);
                    });
                    btn.add_controller(rc);
                }

                strip_c.append(&btn);
            }

            // B) Unpinned open windows (just like PlasmaShell & Windows!)
            let unpinned_open: Vec<OpenWindow> = open_windows
                .into_iter()
                .filter(|w| !matched_win_ids.contains(&w.id))
                .collect();

            if !unpinned_open.is_empty() && !pinned_ids.is_empty() {
                let s = gtk4::Separator::new(gtk4::Orientation::Vertical);
                s.add_css_class("dock-sep");
                strip_c.append(&s);
            }

            for w in unpinned_open {
                let (icon_name, matched_desktop_id) = {
                    let st = state_p.borrow();
                    if let Some(app_entry) = st.find_app_for_window(&w.app_id) {
                        (app_entry.icon.clone(), Some(app_entry.id.clone()))
                    } else if !w.icon_name.is_empty() {
                        (w.icon_name.clone(), None)
                    } else if !w.app_id.is_empty() {
                        (w.app_id.clone(), None)
                    } else {
                        ("application-x-executable".to_string(), None)
                    }
                };

                let label = if !w.title.is_empty() {
                    w.title.clone()
                } else if !w.app_id.is_empty() {
                    w.app_id.clone()
                } else {
                    "Ventana".to_string()
                };

                let btn = make_task_button(
                    &icon_name,
                    &label,
                    icon_sz,
                    true,
                    w.active && !w.minimized,
                    w.minimized,
                    1,
                    show_titles,
                );
                let tip = if matched_desktop_id.is_some() {
                    format!("{label}\nClic: enfocar/minimizar · Clic central: cerrar · Clic derecho: fijar")
                } else {
                    format!("{label}\nClic: enfocar/minimizar · Clic central: cerrar")
                };
                btn.set_tooltip_text(Some(&tip));

                // Left click: focus / minimize
                {
                    let st_c = state_p.clone();
                    let wid = w.id.clone();
                    btn.connect_clicked(move |_| {
                        st_c.borrow().window_tracker.toggle_or_activate(&wid);
                    });
                }

                // Middle click: close window
                {
                    let mid = gtk4::GestureClick::new();
                    mid.set_button(2);
                    let st_m = state_p.clone();
                    let wid = w.id.clone();
                    mid.connect_pressed(move |_, _, _, _| {
                        st_m.borrow().window_tracker.close(&wid);
                    });
                    btn.add_controller(mid);
                }

                // Right click: pin to taskbar if matched to a .desktop app
                if let Some(desk_id) = matched_desktop_id {
                    let rc = gtk4::GestureClick::new();
                    rc.set_button(3);
                    let st_pin = state_p.clone();
                    rc.connect_pressed(move |_, _, _, _| {
                        st_pin.borrow_mut().toggle_pin(&desk_id);
                        notify_pins_change(&st_pin);
                    });
                    btn.add_controller(rc);
                }

                strip_c.append(&btn);
            }
        })
    };

    apply_layout();
    rebuild_tasks();

    // Register reactive callbacks
    {
        let glass_c = glass_bg.clone();
        let win_c = win.clone();
        let state_c = state.clone();
        let on_vis = Rc::new(move || {
            let dark = state_c.borrow().config.dark;
            if dark {
                win_c.remove_css_class("light-glass-text");
            } else {
                win_c.add_css_class("light-glass-text");
            }
            glass_c.queue_draw();
        });
        on_vis();
        let mut st = state.borrow_mut();
        st.on_change.push(on_vis);
        st.on_pins_change.push(rebuild_tasks.clone());
        st.on_windows_change.push(rebuild_tasks.clone());
        let apply_and_rebuild: Rc<dyn Fn()> = {
            let al = apply_layout.clone();
            let rt = rebuild_tasks.clone();
            let g = glass_bg.clone();
            Rc::new(move || {
                al();
                rt();
                g.queue_draw();
            })
        };
        st.on_layout_change.push(apply_and_rebuild);
    }

    win
}

#[allow(clippy::too_many_arguments)]
fn make_task_button(
    icon_name: &str,
    title: &str,
    icon_sz: i32,
    is_running: bool,
    is_active: bool,
    is_minimized: bool,
    instance_count: usize,
    show_title: bool,
) -> gtk4::Button {
    let btn = gtk4::Button::new();
    btn.add_css_class("dock-btn");
    btn.add_css_class("task-btn");
    if is_active {
        btn.add_css_class("task-active");
    } else if is_running {
        btn.add_css_class("task-running");
    }
    if is_minimized {
        btn.add_css_class("task-minimized");
    }

    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    vbox.set_halign(gtk4::Align::Center);
    vbox.set_valign(gtk4::Align::Center);

    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    row.set_valign(gtk4::Align::Center);
    row.set_halign(gtk4::Align::Center);

    let icon = make_app_icon(icon_name, icon_sz);
    row.append(&icon);

    if show_title {
        let lbl = gtk4::Label::new(Some(title));
        lbl.add_css_class("task-title");
        lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        lbl.set_max_width_chars(16);
        lbl.set_lines(1);
        row.append(&lbl);
    }

    vbox.append(&row);

    // Running / active indicator dot/pill underneath (like Windows 11 & Plasma 6!)
    let dots = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
    dots.set_halign(gtk4::Align::Center);
    dots.set_size_request(-1, 4);
    if is_running {
        let count = instance_count.clamp(1, 3);
        for _ in 0..count {
            let dot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            dot.add_css_class(if is_active {
                "task-dot-active"
            } else {
                "task-dot-open"
            });
            dots.append(&dot);
        }
    }
    vbox.append(&dots);

    btn.set_child(Some(&vbox));
    btn
}

fn window_matches_desktop_id(w: &OpenWindow, desktop_id: &str) -> bool {
    if w.app_id.is_empty() {
        return false;
    }
    let desk = desktop_id
        .to_lowercase()
        .strip_suffix(".desktop")
        .unwrap_or(&desktop_id.to_lowercase())
        .to_string();
    let app = w.app_id.to_lowercase();
    if app == desk {
        return true;
    }
    let desk_short = desk.rsplit('.').next().unwrap_or(&desk);
    let app_short = app.rsplit('.').next().unwrap_or(&app);
    desk_short == app_short
}
