use crate::context_menu::{ContextMenuEntry, GlassContextMenu};
use crate::icons::make_first_available_icon;
use crate::launch_anim::LaunchAnimator;
use crate::liquid_glass::{render_liquid_panel_alpha, DesktopWidgetKind, GlassMaterial, Surface};
use crate::state::{
    image_buf_to_texture, make_app_icon, notify_layout_change, notify_pins_change,
    notify_widgets_change, SharedState,
};
use crate::windows::OpenWindow;
use chrono::Local;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

pub fn build_taskbar(
    app: &gtk4::Application,
    state: SharedState,
    monitor: Option<&gdk::Monitor>,
    ctx_menu: GlassContextMenu,
    animator: LaunchAnimator,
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
        if let Some(m) = monitor {
            win.set_monitor(Some(m));
        }
        // KWin 6 classifies layer-shell namespace "dock" as WindowType::Dock (w.dock == true),
        // enabling automatic panel collision with Natsuki Pet and Plasma/KWin tools!
        win.set_namespace(Some("dock"));
        win.set_layer(Layer::Top);
        win.set_anchor(Edge::Bottom, true);
        let mb = state.borrow().config.dock_margin_bottom;
        win.set_margin(Edge::Bottom, mb);
        win.set_keyboard_mode(KeyboardMode::None);
        win.auto_exclusive_zone_enable();
    }

    let overlay = gtk4::Overlay::new();

    // Cached Liquid Glass background texture (0 CPU / 0 RAM allocations on hover or scroll!)
    let glass_bg = gtk4::DrawingArea::new();
    glass_bg.set_hexpand(true);
    glass_bg.set_vexpand(true);

    let dock_tex_cache: Rc<RefCell<Option<((u64, i32, i32), gdk::MemoryTexture)>>> =
        Rc::new(RefCell::new(None));
    let state_draw = state.clone();
    glass_bg.set_draw_func(move |_area, cr, width, height| {
        if width < 4 || height < 4 {
            return;
        }
        let vis_ver = state_draw.borrow().visual_version;
        let cache_key = (vis_ver, width, height);

        let texture = {
            let mut cache = dock_tex_cache.borrow_mut();
            if let Some((k, t)) = cache.as_ref() {
                if *k == cache_key {
                    t.clone()
                } else {
                    let t = render_dock_tex(&state_draw, width, height);
                    *cache = Some((cache_key, t.clone()));
                    t
                }
            } else {
                let t = render_dock_tex(&state_draw, width, height);
                *cache = Some((cache_key, t.clone()));
                t
            }
        };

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

    // Right-click on the panel itself -> PlasmaShell panel context menu with Liquid Glass!
    {
        let panel_rc = gtk4::GestureClick::new();
        panel_rc.set_button(3);
        let st_p = state.clone();
        let menu_p = ctx_menu.clone();
        let win_p = win.clone();
        let cb_widgets = on_open_widgets.clone();
        let cb_settings = on_open_settings.clone();
        panel_rc.connect_pressed(move |_, _, x, _| {
            let (sw, sh, mb, titles) = {
                let st = st_p.borrow();
                (
                    st.screen_w as i32,
                    st.screen_h as i32,
                    st.config.dock_margin_bottom,
                    st.config.show_window_titles,
                )
            };
            let dock_w = win_p.width().max(300);
            let dock_h = win_p.height().max(52);
            let dock_left = (sw - dock_w) / 2;
            let sx = dock_left + (x as i32) - 120;
            let sy = sh - mb - dock_h - 10;

            let entries = vec![
                ContextMenuEntry::Header {
                    icon: "configure".into(),
                    title: "Barra de tareas".into(),
                    subtitle: Some("MiauShell Liquid Glass".into()),
                },
                ContextMenuEntry::Separator,
                ContextMenuEntry::Action {
                    icon: "list-add".into(),
                    label: "Agregar widgets...".into(),
                    destructive: false,
                    on_click: {
                        let cb = cb_widgets.clone();
                        Box::new(move || cb())
                    },
                },
                ContextMenuEntry::Action {
                    icon: "configure".into(),
                    label: "Configurar barra y Cristal Líquido...".into(),
                    destructive: false,
                    on_click: {
                        let cb = cb_settings.clone();
                        Box::new(move || cb())
                    },
                },
                ContextMenuEntry::Action {
                    icon: "view-list-text".into(),
                    label: if titles {
                        "Ocultar títulos en pestañas".into()
                    } else {
                        "Mostrar títulos en pestañas".into()
                    },
                    destructive: false,
                    on_click: {
                        let st = st_p.clone();
                        Box::new(move || {
                            {
                                let mut s = st.borrow_mut();
                                s.config.show_window_titles = !s.config.show_window_titles;
                                s.config.save();
                            }
                            notify_layout_change(&st);
                        })
                    },
                },
                ContextMenuEntry::Separator,
                ContextMenuEntry::Action {
                    icon: "document-import".into(),
                    label: "Importar apps fijadas de PlasmaShell".into(),
                    destructive: false,
                    on_click: {
                        let st = st_p.clone();
                        Box::new(move || {
                            st.borrow_mut().import_plasma_pinned(true);
                            notify_pins_change(&st);
                        })
                    },
                },
                ContextMenuEntry::Action {
                    icon: "view-refresh".into(),
                    label: "Recargar tema de iconos KDE".into(),
                    destructive: false,
                    on_click: {
                        let st = st_p.clone();
                        Box::new(move || {
                            st.borrow_mut().reload_kde_icons();
                            notify_layout_change(&st);
                            notify_widgets_change(&st);
                        })
                    },
                },
            ];
            menu_p.show_at(sx, sy, true, entries);
        });
        bar.add_controller(panel_rc);
    }

    // 1. App Launcher (Home) circular end-cap button nested cleanly inside Liquid Glass pill
    let apps_btn = gtk4::Button::new();
    apps_btn.add_css_class("dock-btn");
    apps_btn.add_css_class("dock-cap-btn");
    apps_btn.set_valign(gtk4::Align::Center);
    apps_btn.set_tooltip_text(Some("Abrir aplicaciones (Tecla Windows / Meta)"));
    {
        let cb = on_toggle_launcher.clone();
        let menu_h = ctx_menu.clone();
        apps_btn.connect_clicked(move |_| {
            menu_h.hide();
            cb();
        });
    }
    bar.append(&apps_btn);

    let sep1 = gtk4::Separator::new(gtk4::Orientation::Vertical);
    sep1.add_css_class("dock-sep");
    bar.append(&sep1);

    // 2. Scrollable carousel strip for Pinned Apps + Open Windows (smooth mouse wheel + pop-up!)
    let tasks_strip = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
    tasks_strip.set_valign(gtk4::Align::Center);
    // Breathing room above & below so pop-up scale/lift animations never clip!
    tasks_strip.set_margin_top(6);
    tasks_strip.set_margin_bottom(3);
    tasks_strip.set_margin_start(4);
    tasks_strip.set_margin_end(4);

    let tasks_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::External)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_width(true)
        .propagate_natural_height(true)
        .hexpand(true)
        .child(&tasks_strip)
        .build();
    tasks_scroll.add_css_class("dock-scroll");

    // Smooth 60 FPS inertia mouse-wheel carousel + pop-up wave when scrolling over apps!
    let target_scroll_x = Rc::new(Cell::new(0.0f64));
    let scroll_anim_running = Rc::new(Cell::new(false));
    let scroll_pop_gen = Rc::new(Cell::new(0u32));

    let trigger_smooth_scroll: Rc<dyn Fn(f64)> = {
        let sc = tasks_scroll.clone();
        let strip_pop = tasks_strip.clone();
        let target = target_scroll_x.clone();
        let running = scroll_anim_running.clone();
        let pop_gen = scroll_pop_gen.clone();
        Rc::new(move |delta_px: f64| {
            let hadj = sc.hadjustment();
            let max_v = (hadj.upper() - hadj.page_size()).max(hadj.lower());
            let base = if running.get() {
                target.get()
            } else {
                hadj.value()
            };
            let next_target = (base + delta_px).clamp(hadj.lower(), max_v);
            target.set(next_target);

            // Trigger a subtle pop-up animation wave on the scrolling icons
            let my_gen = pop_gen.get().wrapping_add(1);
            pop_gen.set(my_gen);
            strip_pop.add_css_class("dock-scrolling-pop");
            {
                let strip_end = strip_pop.clone();
                let gen_end = pop_gen.clone();
                glib::timeout_add_local_once(Duration::from_millis(210), move || {
                    if gen_end.get() == my_gen {
                        strip_end.remove_css_class("dock-scrolling-pop");
                    }
                });
            }

            if !running.get() {
                running.set(true);
                let sc_a = sc.clone();
                let tgt_a = target.clone();
                let run_a = running.clone();
                glib::timeout_add_local(Duration::from_millis(16), move || {
                    let hadj = sc_a.hadjustment();
                    let cur = hadj.value();
                    let goal = tgt_a.get();
                    let diff = goal - cur;
                    if diff.abs() < 0.8 {
                        hadj.set_value(goal);
                        run_a.set(false);
                        glib::ControlFlow::Break
                    } else {
                        // Smooth ease-out glide
                        hadj.set_value(cur + diff * 0.28);
                        glib::ControlFlow::Continue
                    }
                });
            }
        })
    };

    // Capture phase ensures hovering directly over ANY app button still scrolls horizontally!
    let wheel = gtk4::EventControllerScroll::new(
        gtk4::EventControllerScrollFlags::VERTICAL | gtk4::EventControllerScrollFlags::HORIZONTAL,
    );
    wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let glide = trigger_smooth_scroll.clone();
        wheel.connect_scroll(move |_, dx, dy| {
            let delta = if dy.abs() > dx.abs() { dy } else { dx };
            glide(delta * 92.0);
            glib::Propagation::Stop
        });
    }
    tasks_scroll.add_controller(wheel);

    // Subtle left/right carousel buttons (auto-visible when there are more apps to scroll)
    let left_arrow = gtk4::Button::with_label("‹");
    left_arrow.add_css_class("dock-scroll-arrow");
    left_arrow.set_tooltip_text(Some("Desplazar apps a la izquierda (o usa la rueda del ratón)"));
    {
        let glide = trigger_smooth_scroll.clone();
        left_arrow.connect_clicked(move |_| glide(-180.0));
    }
    let right_arrow = gtk4::Button::with_label("›");
    right_arrow.add_css_class("dock-scroll-arrow");
    right_arrow.set_tooltip_text(Some("Desplazar apps a la derecha (o usa la rueda del ratón)"));
    {
        let glide = trigger_smooth_scroll.clone();
        right_arrow.connect_clicked(move |_| glide(180.0));
    }

    let update_arrows: Rc<dyn Fn()> = {
        let sc = tasks_scroll.clone();
        let la = left_arrow.clone();
        let ra = right_arrow.clone();
        Rc::new(move || {
            let hadj = sc.hadjustment();
            let overflow = hadj.upper() - hadj.page_size() > 4.0;
            la.set_visible(overflow && hadj.value() > hadj.lower() + 2.0);
            ra.set_visible(overflow && hadj.value() < (hadj.upper() - hadj.page_size() - 2.0));
        })
    };
    {
        let hadj = tasks_scroll.hadjustment();
        let ua1 = update_arrows.clone();
        hadj.connect_value_changed(move |_| ua1());
        let ua2 = update_arrows.clone();
        hadj.connect_changed(move |_| ua2());
    }

    bar.append(&left_arrow);
    bar.append(&tasks_scroll);
    bar.append(&right_arrow);

    let sep2 = gtk4::Separator::new(gtk4::Orientation::Vertical);
    sep2.add_css_class("dock-sep");
    bar.append(&sep2);

    // 3. Widgets gallery quick button
    let widgets_btn = gtk4::Button::new();
    widgets_btn.add_css_class("dock-btn");
    widgets_btn.set_tooltip_text(Some("Widgets de KDE y Escritorio"));
    {
        let cb = on_open_widgets.clone();
        let menu_h = ctx_menu.clone();
        widgets_btn.connect_clicked(move |_| {
            menu_h.hide();
            cb();
        });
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

    // 5. Settings circular end-cap button nested cleanly inside Liquid Glass pill
    let settings_btn = gtk4::Button::new();
    settings_btn.add_css_class("dock-btn");
    settings_btn.add_css_class("dock-cap-btn");
    settings_btn.set_valign(gtk4::Align::Center);
    settings_btn.set_tooltip_text(Some("Configuración de Cristal Líquido y Barra"));
    {
        let cb = on_open_settings.clone();
        let menu_h = ctx_menu.clone();
        settings_btn.connect_clicked(move |_| {
            menu_h.hide();
            cb();
        });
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

            // Concentric end-cap padding so circular Home (left) and Settings (right) buttons
            // sit 100% INSIDE the curved semicircular ends of the Liquid Glass capsule!
            bar_l.set_margin_top(pad.max(4));
            bar_l.set_margin_bottom(pad.max(4));
            bar_l.set_margin_start((pad + 10).max(14));
            bar_l.set_margin_end((pad + 10).max(14));

            let sys_icon_sz = (icon_sz - 6).clamp(16, 36);
            let cap_sz = (sys_icon_sz + 14).max(30);
            apps_btn_l.set_size_request(cap_sz, cap_sz);
            settings_btn_l.set_size_request(cap_sz, cap_sz);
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
                &["configure", "preferences-system", "emblem-system-symbolic"],
                sys_icon_sz,
            )));

            if gtk4_layer_shell::is_supported() {
                win_l.set_margin(Edge::Bottom, margin_b);
            }

            let max_w = (screen_w - 16).max(320);
            if dock_w <= 0 {
                // Compact auto mode: keeps the taskbar sleek (~9-10 icons visible) so you can
                // smoothly wheel-scroll through 30+ pinned apps without stretching the dock!
                let compact_viewport = ((icon_sz + 18) * 10).clamp(320, (max_w - 250).max(220));
                bar_l.set_size_request(-1, -1);
                scroll_l.set_propagate_natural_width(true);
                scroll_l.set_max_content_width(compact_viewport);
                scroll_l.set_min_content_width(-1);
                win_l.set_default_size(-1, -1);
            } else {
                let target = dock_w.clamp(280, screen_w);
                bar_l.set_size_request(target, -1);
                scroll_l.set_propagate_natural_width(false);
                scroll_l.set_min_content_width((target - 260).max(120));
                scroll_l.set_max_content_width((target - 240).max(140));
                win_l.set_default_size(target, -1);
            }
        })
    };

    // Rebuild pinned apps + open windows with PlasmaShell-style Liquid Glass context menus!
    let rebuild_tasks: Rc<dyn Fn()> = {
        let state_p = state.clone();
        let strip_c = tasks_strip.clone();
        let win_c = win.clone();
        let menu_c = ctx_menu.clone();
        let anim_c = animator.clone();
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

            // A) Pinned apps
            for (pin_idx, pin_id) in pinned_ids.iter().enumerate() {
                let desktop_app = { state_p.borrow().app_by_id(pin_id).cloned() };
                let Some(desktop_app) = desktop_app else {
                    continue;
                };

                let matching: Vec<OpenWindow> = open_windows
                    .iter()
                    .filter(|w| window_matches_desktop_app(w, &desktop_app))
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
                btn.set_tooltip_text(Some(&title_text));

                // Left click: focus/minimize if running, else launch with custom animation!
                {
                    let st_l = state_p.clone();
                    let app_l = desktop_app.clone();
                    let win_id = matching.first().map(|w| w.id.clone());
                    let menu_h = menu_c.clone();
                    let anim_l = anim_c.clone();
                    let win_l = win_c.clone();
                    let btn_l = btn.clone();
                    btn.connect_clicked(move |_| {
                        menu_h.hide();
                        if let Some(wid) = &win_id {
                            st_l.borrow().window_tracker.toggle_or_activate(wid);
                        } else {
                            let (ox, oy) = compute_dock_icon_center(&st_l, &win_l, &btn_l);
                            anim_l.launch_app(app_l.clone(), ox, oy, icon_sz as f64);
                        }
                    });
                }

                // Middle click: close if running, else launch new window with animation
                {
                    let mid = gtk4::GestureClick::new();
                    mid.set_button(2);
                    let st_m = state_p.clone();
                    let app_m = desktop_app.clone();
                    let first_wid = matching.first().map(|w| w.id.clone());
                    let anim_m = anim_c.clone();
                    let win_m = win_c.clone();
                    let btn_m = btn.clone();
                    mid.connect_pressed(move |g, _, _, _| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        if let Some(wid) = &first_wid {
                            st_m.borrow().window_tracker.close(wid);
                        } else {
                            let (ox, oy) = compute_dock_icon_center(&st_m, &win_m, &btn_m);
                            anim_m.launch_app(app_m.clone(), ox, oy, icon_sz as f64);
                        }
                    });
                    btn.add_controller(mid);
                }

                // Right click: PlasmaShell-style Liquid Glass Context Menu!
                {
                    let rc = gtk4::GestureClick::new();
                    rc.set_button(3);
                    let st_r = state_p.clone();
                    let menu_r = menu_c.clone();
                    let win_r = win_c.clone();
                    let btn_r = btn.clone();
                    let app_r = desktop_app.clone();
                    let matching_r = matching.clone();
                    let total_pins = pinned_ids.len();
                    rc.connect_pressed(move |g, _, _, _| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        let (sx, sy) = compute_dock_anchor(&st_r, &win_r, &btn_r);
                        let mut entries = Vec::new();
                        let sub = if matching_r.is_empty() {
                            Some("Fijada en la barra".to_string())
                        } else {
                            Some(format!(
                                "{} ventana{} abierta{}",
                                matching_r.len(),
                                if matching_r.len() > 1 { "s" } else { "" },
                                if matching_r.len() > 1 { "s" } else { "" }
                            ))
                        };
                        entries.push(ContextMenuEntry::Header {
                            icon: app_r.icon.clone(),
                            title: app_r.name.clone(),
                            subtitle: sub,
                        });
                        entries.push(ContextMenuEntry::Separator);

                        if let Some(first_w) = matching_r.first() {
                            let wid = first_w.id.clone();
                            let active_now = first_w.active && !first_w.minimized;
                            let st_act = st_r.clone();
                            entries.push(ContextMenuEntry::Action {
                                icon: if active_now {
                                    "window-minimize".into()
                                } else {
                                    "window-restore".into()
                                },
                                label: if active_now {
                                    "Minimizar".into()
                                } else {
                                    "Activar ventana".into()
                                },
                                destructive: false,
                                on_click: Box::new(move || {
                                    st_act.borrow().window_tracker.toggle_or_activate(&wid);
                                }),
                            });
                        }

                        {
                            let app_open = app_r.clone();
                            entries.push(ContextMenuEntry::Action {
                                icon: "window-new".into(),
                                label: if matching_r.is_empty() {
                                    format!("Abrir {}", app_r.name)
                                } else {
                                    "Abrir nueva ventana".into()
                                },
                                destructive: false,
                                on_click: Box::new(move || app_open.launch()),
                            });
                        }

                        if pin_idx > 0 {
                            let st_mv = st_r.clone();
                            let id_mv = app_r.id.clone();
                            entries.push(ContextMenuEntry::Action {
                                icon: "go-previous".into(),
                                label: "Mover a la izquierda".into(),
                                destructive: false,
                                on_click: Box::new(move || {
                                    st_mv.borrow_mut().move_pinned(&id_mv, -1);
                                    notify_pins_change(&st_mv);
                                }),
                            });
                        }
                        if pin_idx + 1 < total_pins {
                            let st_mv = st_r.clone();
                            let id_mv = app_r.id.clone();
                            entries.push(ContextMenuEntry::Action {
                                icon: "go-next".into(),
                                label: "Mover a la derecha".into(),
                                destructive: false,
                                on_click: Box::new(move || {
                                    st_mv.borrow_mut().move_pinned(&id_mv, 1);
                                    notify_pins_change(&st_mv);
                                }),
                            });
                        }

                        {
                            let st_d = st_r.clone();
                            let id_d = app_r.id.clone();
                            entries.push(ContextMenuEntry::Action {
                                icon: "user-desktop".into(),
                                label: "Agregar al escritorio".into(),
                                destructive: false,
                                on_click: Box::new(move || {
                                    st_d.borrow_mut().add_desktop_widget(
                                        DesktopWidgetKind::AppShortcut { app_id: id_d.clone() },
                                        112,
                                        118,
                                    );
                                    notify_widgets_change(&st_d);
                                }),
                            });
                        }

                        entries.push(ContextMenuEntry::Separator);

                        {
                            let st_u = st_r.clone();
                            let id_u = app_r.id.clone();
                            entries.push(ContextMenuEntry::Action {
                                icon: "window-unpin".into(),
                                label: "Desfijar de la barra".into(),
                                destructive: false,
                                on_click: Box::new(move || {
                                    st_u.borrow_mut().toggle_pin(&id_u);
                                    notify_pins_change(&st_u);
                                }),
                            });
                        }

                        if !matching_r.is_empty() {
                            let st_cl = st_r.clone();
                            let wids: Vec<String> = matching_r.iter().map(|w| w.id.clone()).collect();
                            entries.push(ContextMenuEntry::Action {
                                icon: "window-close".into(),
                                label: if wids.len() > 1 {
                                    format!("Cerrar todas ({})", wids.len())
                                } else {
                                    "Cerrar ventana".into()
                                },
                                destructive: true,
                                on_click: Box::new(move || {
                                    let st = st_cl.borrow();
                                    for wid in &wids {
                                        st.window_tracker.close(wid);
                                    }
                                }),
                            });
                        }

                        menu_r.show_at(sx, sy, true, entries);
                    });
                    btn.add_controller(rc);
                }

                // Drag-and-drop reordering of pinned icons on the taskbar!
                {
                    let drag_src = gtk4::DragSource::new();
                    drag_src.set_actions(gdk::DragAction::MOVE);
                    let drag_id = desktop_app.id.clone();
                    drag_src.connect_prepare(move |_, _, _| {
                        Some(gdk::ContentProvider::for_value(&drag_id.to_value()))
                    });
                    let drag_icon = desktop_app.icon.clone();
                    drag_src.connect_drag_begin(move |src, _| {
                        if let Some(display) = gdk::Display::default() {
                            let theme = gtk4::IconTheme::for_display(&display);
                            let paintable = theme.lookup_icon(
                                &drag_icon,
                                &[],
                                36,
                                1,
                                gtk4::TextDirection::Ltr,
                                gtk4::IconLookupFlags::empty(),
                            );
                            src.set_icon(Some(&paintable), 18, 18);
                        }
                    });
                    btn.add_controller(drag_src);

                    let drop_target =
                        gtk4::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
                    let btn_enter = btn.clone();
                    drop_target.connect_enter(move |_, _, _| {
                        btn_enter.add_css_class("dock-drop-target");
                        gdk::DragAction::MOVE
                    });
                    let btn_leave = btn.clone();
                    drop_target.connect_leave(move |_| {
                        btn_leave.remove_css_class("dock-drop-target");
                    });
                    let st_drop = state_p.clone();
                    let target_id = desktop_app.id.clone();
                    let btn_drop = btn.clone();
                    drop_target.connect_drop(move |_, value, _, _| {
                        btn_drop.remove_css_class("dock-drop-target");
                        if let Ok(from_id) = value.get::<String>() {
                            let moved = st_drop.borrow_mut().reorder_pinned(&from_id, &target_id);
                            if moved {
                                notify_pins_change(&st_drop);
                                return true;
                            }
                        }
                        false
                    });
                    btn.add_controller(drop_target);
                }

                strip_c.append(&btn);
            }

            // B) Unpinned open windows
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
                let (icon_name, matched_app) = {
                    let st = state_p.borrow();
                    if let Some(app_entry) = st.find_app_for_window(&w.app_id) {
                        (app_entry.icon.clone(), Some(app_entry.clone()))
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
                btn.set_tooltip_text(Some(&label));

                // Left click: focus / minimize
                {
                    let st_c = state_p.clone();
                    let wid = w.id.clone();
                    let menu_h = menu_c.clone();
                    btn.connect_clicked(move |_| {
                        menu_h.hide();
                        st_c.borrow().window_tracker.toggle_or_activate(&wid);
                    });
                }

                // Middle click: close window
                {
                    let mid = gtk4::GestureClick::new();
                    mid.set_button(2);
                    let st_m = state_p.clone();
                    let wid = w.id.clone();
                    mid.connect_pressed(move |g, _, _, _| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        st_m.borrow().window_tracker.close(&wid);
                    });
                    btn.add_controller(mid);
                }

                // Right click: PlasmaShell-style Liquid Glass context menu (with Fijar en la barra!)
                {
                    let rc = gtk4::GestureClick::new();
                    rc.set_button(3);
                    let st_r = state_p.clone();
                    let menu_r = menu_c.clone();
                    let win_r = win_c.clone();
                    let btn_r = btn.clone();
                    let w_r = w.clone();
                    let icon_r = icon_name.clone();
                    let matched_r = matched_app.clone();
                    rc.connect_pressed(move |g, _, _, _| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        let (sx, sy) = compute_dock_anchor(&st_r, &win_r, &btn_r);
                        let mut entries = Vec::new();

                        let header_title = matched_r
                            .as_ref()
                            .map(|a| a.name.clone())
                            .unwrap_or_else(|| label.clone());
                        let header_sub = if w_r.title != header_title && !w_r.title.is_empty() {
                            Some(w_r.title.clone())
                        } else {
                            Some("Ventana abierta".to_string())
                        };
                        entries.push(ContextMenuEntry::Header {
                            icon: icon_r.clone(),
                            title: header_title,
                            subtitle: header_sub,
                        });
                        entries.push(ContextMenuEntry::Separator);

                        let active_now = w_r.active && !w_r.minimized;
                        {
                            let st_act = st_r.clone();
                            let wid = w_r.id.clone();
                            entries.push(ContextMenuEntry::Action {
                                icon: if active_now {
                                    "window-minimize".into()
                                } else {
                                    "window-restore".into()
                                },
                                label: if active_now {
                                    "Minimizar".into()
                                } else {
                                    "Activar ventana".into()
                                },
                                destructive: false,
                                on_click: Box::new(move || {
                                    st_act.borrow().window_tracker.toggle_or_activate(&wid);
                                }),
                            });
                        }

                        if let Some(app_entry) = matched_r.clone() {
                            {
                                let a_open = app_entry.clone();
                                entries.push(ContextMenuEntry::Action {
                                    icon: "window-new".into(),
                                    label: "Abrir nueva ventana".into(),
                                    destructive: false,
                                    on_click: Box::new(move || a_open.launch()),
                                });
                            }
                            {
                                let st_pin = st_r.clone();
                                let id_pin = app_entry.id.clone();
                                entries.push(ContextMenuEntry::Action {
                                    icon: "window-pin".into(),
                                    label: "Fijar en la barra de tareas".into(),
                                    destructive: false,
                                    on_click: Box::new(move || {
                                        st_pin.borrow_mut().toggle_pin(&id_pin);
                                        notify_pins_change(&st_pin);
                                    }),
                                });
                            }
                            {
                                let st_d = st_r.clone();
                                let id_d = app_entry.id.clone();
                                entries.push(ContextMenuEntry::Action {
                                    icon: "user-desktop".into(),
                                    label: "Agregar al escritorio".into(),
                                    destructive: false,
                                    on_click: Box::new(move || {
                                        st_d.borrow_mut().add_desktop_widget(
                                            DesktopWidgetKind::AppShortcut { app_id: id_d.clone() },
                                            112,
                                            118,
                                        );
                                        notify_widgets_change(&st_d);
                                    }),
                                });
                            }
                        }

                        entries.push(ContextMenuEntry::Separator);
                        {
                            let st_cl = st_r.clone();
                            let wid = w_r.id.clone();
                            entries.push(ContextMenuEntry::Action {
                                icon: "window-close".into(),
                                label: "Cerrar ventana".into(),
                                destructive: true,
                                on_click: Box::new(move || {
                                    st_cl.borrow().window_tracker.close(&wid);
                                }),
                            });
                        }

                        menu_r.show_at(sx, sy, true, entries);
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
        let ov_c = overlay.clone();
        let state_c = state.clone();
        let update_blur_css = {
            let ov = ov_c.clone();
            let st = state_c.clone();
            Rc::new(move || {
                let s = st.borrow();
                let is_flat = s.config.dock_width >= (s.screen_w as i32 - 8)
                    && s.config.dock_margin_bottom == 0;
                ov.remove_css_class("live-blur-dock");
                ov.remove_css_class("live-blur-dock-flat");
                if s.use_live_gpu_blur() {
                    ov.add_css_class(if is_flat {
                        "live-blur-dock-flat"
                    } else {
                        "live-blur-dock"
                    });
                }
            })
        };
        let on_vis = {
            let ub = update_blur_css.clone();
            Rc::new(move || {
                let dark = state_c.borrow().config.dark;
                if dark {
                    win_c.remove_css_class("light-glass-text");
                } else {
                    win_c.add_css_class("light-glass-text");
                }
                ub();
                glass_c.queue_draw();
            })
        };
        on_vis();
        let mut st = state.borrow_mut();
        st.on_change.push(on_vis);
        st.on_pins_change.push(rebuild_tasks.clone());
        st.on_windows_change.push(rebuild_tasks.clone());
        let apply_and_rebuild: Rc<dyn Fn()> = {
            let al = apply_layout.clone();
            let rt = rebuild_tasks.clone();
            let g = glass_bg.clone();
            let ub = update_blur_css;
            Rc::new(move || {
                al();
                rt();
                ub();
                g.queue_draw();
            })
        };
        st.on_layout_change.push(apply_and_rebuild);

        // Live monitor switching without restarting!
        let win_m = win.clone();
        let glass_m = glass_bg.clone();
        st.on_monitor_change.push(Rc::new(move |mon| {
            if gtk4_layer_shell::is_supported() {
                win_m.set_visible(false);
                win_m.set_monitor(Some(mon));
                win_m.present();
                glass_m.queue_draw();
            }
        }));
    }

    win
}

fn render_dock_tex(
    state: &SharedState,
    width: i32,
    height: i32,
) -> gdk::MemoryTexture {
    let mut st = state.borrow_mut();
    let w = width as u32;
    let h = height as u32;
    let margin_b = st.config.dock_margin_bottom as f32;
    let panel_x = ((st.screen_w as f32) - (w as f32)) * 0.5;
    let panel_y = (st.screen_h as f32) - (h as f32) - margin_b;
    let is_flat =
        st.config.dock_width >= (st.screen_w as i32 - 8) && st.config.dock_margin_bottom == 0;
    let radius = if is_flat { 0.0 } else { -1.0 };

    let lg_type = st.config.type_for(Surface::Taskbar).cloned();
    let veil = st.config.veil_rgba(GlassMaterial::Thin);
    let backdrop = st.backdrop.clone();
    let int_a = st.glass_interior_alpha();
    let rendered = render_liquid_panel_alpha(
        &backdrop,
        panel_x,
        panel_y,
        w,
        h,
        radius,
        lg_type.as_ref(),
        veil,
        int_a,
        &mut st.disp_cache,
    );
    drop(st);
    image_buf_to_texture(&rendered)
}

fn compute_dock_icon_center(
    state: &SharedState,
    win: &gtk4::ApplicationWindow,
    btn: &gtk4::Button,
) -> (f64, f64) {
    let (sw, sh, mb) = {
        let st = state.borrow();
        (
            st.screen_w as f64,
            st.screen_h as f64,
            st.config.dock_margin_bottom as f64,
        )
    };
    let dock_w = win.width().max(300) as f64;
    let dock_h = win.height().max(52) as f64;
    let dock_left = (sw - dock_w) * 0.5;
    let dock_top = sh - mb - dock_h;
    if let Some(r) = btn.compute_bounds(win) {
        (
            dock_left + r.x() as f64 + r.width() as f64 * 0.5,
            dock_top + r.y() as f64 + r.height() as f64 * 0.5,
        )
    } else {
        (sw * 0.5, dock_top + dock_h * 0.5)
    }
}

fn compute_dock_anchor(
    state: &SharedState,
    win: &gtk4::ApplicationWindow,
    btn: &gtk4::Button,
) -> (i32, i32) {
    let (sw, sh, mb) = {
        let st = state.borrow();
        (
            st.screen_w as i32,
            st.screen_h as i32,
            st.config.dock_margin_bottom,
        )
    };
    let dock_w = win.width().max(300);
    let dock_h = win.height().max(52);
    let dock_left = (sw - dock_w) / 2;
    let btn_x = btn
        .compute_bounds(win)
        .map(|r| r.x() as i32 + (r.width() as i32 / 2))
        .unwrap_or(dock_w / 2);
    let sx = dock_left + btn_x - 130;
    let sy = sh - mb - dock_h - 10;
    (sx, sy)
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

fn window_matches_desktop_app(w: &OpenWindow, app: &crate::apps::DesktopApp) -> bool {
    if w.app_id.is_empty() {
        return false;
    }
    let desk = app
        .id
        .to_lowercase()
        .strip_suffix(".desktop")
        .unwrap_or(&app.id.to_lowercase())
        .to_string();
    let app_l = w.app_id.to_lowercase();
    if app_l == desk {
        return true;
    }
    let wm_l = app.wm_class.to_lowercase();
    if !wm_l.is_empty() && wm_l == app_l {
        return true;
    }
    let desk_short = desk.rsplit('.').next().unwrap_or(&desk);
    let app_short = app_l.rsplit('.').next().unwrap_or(&app_l);
    if desk_short == app_short {
        return true;
    }
    let exec_bin = app
        .exec
        .split_whitespace()
        .next()
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_lowercase();
    !exec_bin.is_empty() && (exec_bin == app_l || exec_bin == app_short)
}
