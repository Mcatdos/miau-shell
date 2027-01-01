use crate::clipboard::ClipboardPopup;
use crate::context_menu::{app_actions, recent_files, ContextMenuEntry, GlassContextMenu};
use crate::desktop_icons::item;
use crate::disks::Disks;
use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::icons::make_first_available_icon;
use crate::liquid_glass::{DesktopWidgetKind, DockVisibility, SectionMode};
use crate::notifications::NotificationCenter;
use crate::osd::Osd;
use crate::overflow_drawer::{OverflowDrawer, SystemButton};
use crate::phone::Phones;
use crate::quick_panel::{QuickPanel, QuickTab};
use crate::recorder::{self, Stage};
use crate::state::{
    make_app_icon, notify_layout_change, notify_pins_change, notify_widgets_change, SharedState,
};
use crate::sys_control::{self, TrayStatusSummary};
use crate::tools::{self, Tools};
use crate::tray::{make_tray_icon_widget, TrayItem, TrayManager};
use crate::window_preview::WindowPreviewPopup;
use crate::windows::OpenWindow;
use crate::workspaces::Pager;
use chrono::Local;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

#[allow(clippy::too_many_arguments)]
pub fn build_taskbar(
    app: &gtk4::Application,
    state: SharedState,
    monitor: Option<&gdk::Monitor>,
    tray_mgr: TrayManager,
    ctx_menu: GlassContextMenu,
    quick_panel: QuickPanel,
    overflow_drawer: OverflowDrawer,
    win_preview: WindowPreviewPopup,
    clipboard_popup: ClipboardPopup,
    notifs: NotificationCenter,
    disks: Disks,
    phones: Phones,
    osd: Osd,
    pager: Pager,
    tools: Tools,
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
    win.set_hide_on_close(true);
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

    // GPU-direct Liquid Glass dock panel (60 FPS KWin GPU blur + optical bevel rim, ZERO Cairo!)
    let initial_radius = {
        let s = state.borrow();
        if s.config.dock_width >= (s.screen_w as i32 - 8) && s.config.dock_margin_bottom == 0 {
            0.0
        } else {
            -1.0
        }
    };
    let glass = {
        let st_fb = state.clone();
        GlassPanel::new(
            state.clone(),
            GlassPanelOptions::dock(initial_radius),
            Some(Rc::new(move |w, h| {
                let st = st_fb.borrow();
                let mb = st.config.dock_margin_bottom as f32;
                (
                    ((st.screen_w as f32) - w as f32) * 0.5,
                    (st.screen_h as f32) - h as f32 - mb,
                )
            })),
        )
    };
    let overlay = glass.overlay.clone();

    // Foreground dock content
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bar.add_css_class("dock-bar");
    bar.set_valign(gtk4::Align::Center);

    // Passive click observer: records taskbar interactions so the App Launcher stays open
    // while you use the dock (even over fullscreen apps!) without consuming any click events.
    {
        let dock_touch = gtk4::GestureClick::new();
        dock_touch.set_button(0);
        dock_touch.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let st_touch = state.clone();
        dock_touch.connect_pressed(move |_, _, _, _| {
            st_touch.borrow_mut().last_dock_click = Some(std::time::Instant::now());
        });
        bar.add_controller(dock_touch);
    }

    // Right-click on the panel itself -> PlasmaShell panel context menu with Liquid Glass!
    {
        let panel_rc = gtk4::GestureClick::new();
        panel_rc.set_button(3);
        let st_p = state.clone();
        let menu_p = ctx_menu.clone();
        let win_p = win.clone();
        let cb_widgets = on_open_widgets.clone();
        let cb_settings = on_open_settings.clone();
        let pager = pager.clone();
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

            let mut entries = vec![
                ContextMenuEntry::Header {
                    icon: "configure".into(),
                    title: "Barra de tareas".into(),
                    subtitle: Some("MiauShell Liquid Glass".into()),
                },
                ContextMenuEntry::Separator,
                ContextMenuEntry::Action {
                    icon: "miaunitor".into(),
                    label: "Administrador de tareas".into(),
                    destructive: false,
                    on_click: {
                        let st = st_p.clone();
                        Box::new(move || crate::monitor::open(&st))
                    },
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
            entries.push(ContextMenuEntry::Separator);
            {
                let pager = pager.clone();
                entries.push(item("list-add", "Agregar escritorio virtual", move || pager.add()));
            }
            if pager.now().list.len() > 1 {
                let pager = pager.clone();
                entries.push(item("list-remove", "Quitar el último escritorio", move || pager.remove_last()));
            }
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
        let wp_s = win_preview.clone();
        wheel.connect_scroll(move |_, dx, dy| {
            wp_s.hide_now();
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
            // Keep BOTH arrows constantly visible whenever overflow exists so the dock NEVER
            // widens/shrinks sideways mid-scroll; just dim/disable when at an edge!
            la.set_visible(overflow);
            ra.set_visible(overflow);
            if overflow {
                let can_left = hadj.value() > hadj.lower() + 2.0;
                let can_right = hadj.value() < (hadj.upper() - hadj.page_size() - 2.0);
                la.set_sensitive(can_left);
                ra.set_sensitive(can_right);
                if can_left {
                    la.remove_css_class("dock-scroll-arrow-dim");
                } else {
                    la.add_css_class("dock-scroll-arrow-dim");
                }
                if can_right {
                    ra.remove_css_class("dock-scroll-arrow-dim");
                } else {
                    ra.add_css_class("dock-scroll-arrow-dim");
                }
            }
        })
    };
    {
        let hadj = tasks_scroll.hadjustment();
        let ua1 = update_arrows.clone();
        hadj.connect_value_changed(move |_| ua1());
        let ua2 = update_arrows.clone();
        let waiting = Rc::new(Cell::new(false));
        // This comes while GTK is giving each part its place: what is shown or hidden meanwhile gets none,
        // and the whole bar stays out of place
        hadj.connect_changed(move |_| {
            if !waiting.replace(true) {
                let (ua2, waiting) = (ua2.clone(), waiting.clone());
                glib::idle_add_local_once(move || {
                    waiting.set(false);
                    ua2();
                });
            }
        });
    }

    bar.append(&left_arrow);
    bar.append(&tasks_scroll);
    bar.append(&right_arrow);

    let sep2 = gtk4::Separator::new(gtk4::Orientation::Vertical);
    sep2.add_css_class("dock-sep");
    bar.append(&sep2);

    // 2b. System Tray (StatusNotifierItem + DBusMenu: MiauMouse, GPU Screen Recorder, Discord, etc.)
    //     + Collapsible Liquid Glass Overflow Tab `▴` for tray & any collapsed sections!
    //     Uses the single shared `tray_mgr` instance across all monitors!
    let tray_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    tray_box.add_css_class("tray-box");
    tray_box.set_valign(gtk4::Align::Center);

    let overflow_tray_items: Rc<RefCell<Vec<TrayItem>>> = Rc::new(RefCell::new(Vec::new()));
    let overflow_btn = gtk4::Button::new();
    overflow_btn.add_css_class("dock-overflow-tab");
    overflow_btn.set_valign(gtk4::Align::Center);
    overflow_btn.set_tooltip_text(Some("Red, sonido, batería, avisos y apps en segundo plano"));
    let overflow_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
    overflow_box.append(&gtk4::Image::from_icon_name("pan-up-symbolic"));
    // Notices to read, or how far a task has got
    let overflow_lbl = gtk4::Label::new(None);
    overflow_lbl.add_css_class("sys-notif-badge");
    overflow_lbl.set_visible(false);
    overflow_box.append(&overflow_lbl);
    overflow_btn.set_child(Some(&overflow_box));
    overflow_btn.set_visible(false);
    {
        let ov_d = overflow_drawer.clone();
        let ov_items = overflow_tray_items.clone();
        let tm_o = tray_mgr.clone();
        let st_o = state.clone();
        let win_o = win.clone();
        let menu_o = ctx_menu.clone();
        let qp_o = quick_panel.clone();
        let wp_o = win_preview.clone();
        let cp_o = clipboard_popup.clone();
        let cb_l = on_toggle_launcher.clone();
        let cb_w = on_open_widgets.clone();
        let cb_s = on_open_settings.clone();
        overflow_btn.connect_clicked(move |b| {
            menu_o.hide();
            qp_o.hide();
            wp_o.hide_now();
            cp_o.hide();
            let (sx, sy) = compute_dock_anchor(&st_o, &win_o, b);
            let cp_cb = cp_o.clone();
            let on_open_clip: Rc<dyn Fn(i32)> = Rc::new(move |ax| {
                cp_cb.toggle_at(ax);
            });
            ov_d.toggle_at(
                sx,
                sy,
                ov_items.borrow().clone(),
                tm_o.clone(),
                menu_o.clone(),
                qp_o.clone(),
                cb_l.clone(),
                on_open_clip,
                cb_w.clone(),
                cb_s.clone(),
            );
        });
    }

    let tray_sep = gtk4::Separator::new(gtk4::Orientation::Vertical);
    tray_sep.add_css_class("dock-sep");
    // The menus of the program in use
    let menus_btn = gtk4::Button::from_icon_name("application-menu-symbolic");
    menus_btn.add_css_class("sys-btn");
    menus_btn.set_valign(gtk4::Align::Center);
    menus_btn.set_visible(false);
    {
        let (st, win, menu) = (state.clone(), win.clone(), ctx_menu.clone());
        menus_btn.connect_clicked(move |b| {
            let found = {
                let s = st.borrow();
                s.open_windows.iter().find(|w| w.active).and_then(|w| {
                    let app = s.find_app_for_window(&w.app_id);
                    let face = app.map_or((w.app_id.clone(), "application-menu-symbolic".to_string()), |a| (a.name.clone(), a.icon.clone()));
                    Some((w.menu.clone()?, face))
                })
            };
            if let Some((at, face)) = found {
                let (sx, sy) = compute_dock_anchor(&st, &win, b);
                crate::menubar::show(&menu, at, face, (sx, sy), Vec::new());
            }
        });
        let (weak, st) = (menus_btn.downgrade(), state.clone());
        state.borrow_mut().on_windows_change.push(Rc::new(move || {
            let Some(b) = weak.upgrade() else { return };
            let s = st.borrow();
            let on = s.config.global_menu && s.open_windows.iter().any(|w| w.active && w.menu.is_some());
            // Our own menus take the focus: the button has to be there while they are used
            if on || s.open_windows.iter().any(|w| w.active) || !s.config.global_menu {
                b.set_visible(on);
            }
        }));
    }
    bar.append(&menus_btn);
    bar.append(&tray_box);
    bar.append(&overflow_btn);
    bar.append(&tray_sep);

    let rebuild_tray: Rc<dyn Fn()> = {
        let tm = tray_mgr.clone();
        let tb = tray_box.clone();
        let ts = tray_sep.clone();
        let ob = overflow_btn.clone();
        let ov_items = overflow_tray_items.clone();
        let st_t = state.clone();
        let win_t = win.clone();
        let menu_t = ctx_menu.clone();
        let ov_h = overflow_drawer.clone();
        Rc::new(move || {
            while let Some(c) = tb.first_child() {
                tb.remove(&c);
            }
            let (icon_sz_cfg, sec) = {
                let s = st_t.borrow();
                (s.config.dock_icon_size, s.config.dock_sections.clone())
            };
            let items = tm.items();

            let (inline_items, collapsed_items): (Vec<TrayItem>, Vec<TrayItem>) =
                match sec.tray_mode {
                    SectionMode::Hidden => (Vec::new(), Vec::new()),
                    SectionMode::Collapsed => (Vec::new(), items),
                    SectionMode::Visible => {
                        let max_in = sec.tray_max_inline.max(0) as usize;
                        if max_in > 0 && items.len() > max_in {
                            let mut all = items;
                            let rest = all.split_off(max_in);
                            (all, rest)
                        } else {
                            (items, Vec::new())
                        }
                    }
                };

            *ov_items.borrow_mut() = collapsed_items.clone();

            let other_collapsed = sec.launcher_mode == SectionMode::Collapsed
                || sec.sys_mode == SectionMode::Collapsed
                || sec.clipboard_mode == SectionMode::Collapsed
                || sec.tools_mode == SectionMode::Collapsed
                || sec.widgets_mode == SectionMode::Collapsed
                || sec.clock_mode == SectionMode::Collapsed
                || sec.settings_mode == SectionMode::Collapsed;
            let show_overflow = !collapsed_items.is_empty() || other_collapsed;
            ob.set_visible(show_overflow);

            let has_inline = !inline_items.is_empty();
            tb.set_visible(has_inline);
            ts.set_visible(has_inline || show_overflow);

            if !has_inline {
                return;
            }
            let base_tray = (icon_sz_cfg - 8).clamp(14, 24) as f32;
            let tray_sz = (base_tray * sec.tray_scale.clamp(0.60, 1.35)).round() as i32;
            for item in inline_items {
                let btn = gtk4::Button::new();
                btn.add_css_class("tray-btn");
                btn.set_valign(gtk4::Align::Center);
                btn.set_tooltip_text(Some(&item.tooltip));
                btn.set_child(Some(&make_tray_icon_widget(&item, tray_sz)));

                // Left-click: Activate (or open menu if ItemIsMenu)
                {
                    let tm_l = tm.clone();
                    let item_l = item.clone();
                    let st_l = st_t.clone();
                    let win_l = win_t.clone();
                    let menu_l = menu_t.clone();
                    let ov_l = ov_h.clone();
                    btn.connect_clicked(move |b| {
                        menu_l.hide();
                        ov_l.hide();
                        let (sx, sy) = compute_dock_anchor(&st_l, &win_l, b);
                        tm_l.activate(&item_l, sx, sy, &menu_l);
                    });
                }

                // Right-click: Live DBusMenu rendered in Liquid Glass!
                {
                    let rc = gtk4::GestureClick::new();
                    rc.set_button(3);
                    let tm_r = tm.clone();
                    let item_r = item.clone();
                    let st_r = st_t.clone();
                    let win_r = win_t.clone();
                    let btn_w = btn.downgrade();
                    let menu_r = menu_t.clone();
                    let ov_r = ov_h.clone();
                    rc.connect_pressed(move |g, _, _, _| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        ov_r.hide();
                        if let Some(b) = btn_w.upgrade() {
                            let (sx, sy) = compute_dock_anchor(&st_r, &win_r, &b);
                            tm_r.open_context_menu(&item_r, (sx, sy), true, &menu_r);
                        }
                    });
                    btn.add_controller(rc);
                }

                tb.append(&btn);
            }
        })
    };
    rebuild_tray();
    {
        let rt = rebuild_tray.clone();
        tray_mgr.connect_changed(move || rt());
    }
    // Lightweight periodic fallback refresh (event-driven D-Bus signals handle register/unregister;
    // TrayManager diffs fingerprints so unchanged icons cause ZERO widget rebuilds!)
    {
        let tm_p = tray_mgr.clone();
        let w_weak = win.downgrade();
        glib::timeout_add_seconds_local(12, move || {
            if w_weak.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            tm_p.refresh();
            glib::ControlFlow::Continue
        });
    }

    // 2c. PlasmaShell-style System Status Widgets (Internet, Audio + scroll, Bluetooth, Battery/Perf, Notifications)
    let sys_pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    sys_pill.add_css_class("sys-pill");
    sys_pill.set_valign(gtk4::Align::Center);

    // Network button
    let net_btn = gtk4::Button::new();
    net_btn.add_css_class("sys-btn");
    net_btn.set_valign(gtk4::Align::Center);
    net_btn.set_tooltip_text(Some("Internet (Wi-Fi / Ethernet)"));
    let net_icon = gtk4::Image::from_icon_name("network-wireless-signal-good-symbolic");
    net_icon.set_pixel_size(17);
    net_btn.set_child(Some(&net_icon));
    {
        let qp = quick_panel.clone();
        let st_n = state.clone();
        let win_n = win.clone();
        let menu_h = ctx_menu.clone();
        net_btn.connect_clicked(move |b| {
            menu_h.hide();
            let (sx, _) = compute_dock_anchor(&st_n, &win_n, b);
            qp.toggle_at(QuickTab::Network, sx);
        });
    }
    sys_pill.append(&net_btn);

    // Audio button (click -> Audio panel with Devices & Per-App Routing tabs, wheel -> volume, middle click -> mute)
    let vol_btn = gtk4::Button::new();
    vol_btn.add_css_class("sys-btn");
    vol_btn.set_valign(gtk4::Align::Center);
    vol_btn.set_tooltip_text(Some("Audio (rueda: volumen · clic medio: silenciar · clic: dispositivos y apps)"));
    let vol_icon = gtk4::Image::from_icon_name("audio-volume-medium-symbolic");
    vol_icon.set_pixel_size(17);
    vol_btn.set_child(Some(&vol_icon));
    {
        let qp = quick_panel.clone();
        let st_v = state.clone();
        let win_v = win.clone();
        let menu_h = ctx_menu.clone();
        vol_btn.connect_clicked(move |b| {
            menu_h.hide();
            let (sx, _) = compute_dock_anchor(&st_v, &win_v, b);
            qp.toggle_at(QuickTab::Audio, sx);
        });
    }
    // Middle click mutes immediately
    {
        let mid = gtk4::GestureClick::new();
        mid.set_button(2);
        mid.connect_pressed(move |g, _, _, _| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            sys_control::toggle_default_sink_mute();
        });
        vol_btn.add_controller(mid);
    }
    // Mouse wheel over volume button adjusts master volume smoothly (+/- 5%)
    {
        let vscroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        let vic_w = vol_icon.downgrade();
        let vbtn_w = vol_btn.downgrade();
        vscroll.connect_scroll(move |_, _, dy| {
            let delta = if dy < 0.0 { 5 } else { -5 };
            sys_control::bump_default_sink_volume(delta);
            let vic2 = vic_w.clone();
            let vbtn2 = vbtn_w.clone();
            let osd = osd.clone();
            glib::timeout_add_local_once(Duration::from_millis(90), move || {
                let (Some(vic), Some(vbtn)) = (vic2.upgrade(), vbtn2.upgrade()) else {
                    return;
                };
                let (pct, muted) = sys_control::fetch_default_volume_fast();
                osd.volume(pct, muted);
                vic.set_icon_name(Some(sys_control::volume_icon_name(pct, muted)));
                let st_txt = if muted {
                    format!("Audio: Silenciado ({pct}%) · Rueda para ajustar")
                } else {
                    format!("Audio: {pct}% · Rueda para ajustar · Clic: mezclador por app")
                };
                vbtn.set_tooltip_text(Some(&st_txt));
            });
            glib::Propagation::Stop
        });
        vol_btn.add_controller(vscroll);
    }
    sys_pill.append(&vol_btn);

    // Bluetooth button
    let bt_btn = gtk4::Button::new();
    bt_btn.add_css_class("sys-btn");
    bt_btn.set_valign(gtk4::Align::Center);
    bt_btn.set_tooltip_text(Some("Bluetooth"));
    let bt_icon = gtk4::Image::from_icon_name("network-bluetooth-activated-symbolic");
    bt_icon.set_pixel_size(16);
    bt_btn.set_child(Some(&bt_icon));
    {
        let qp = quick_panel.clone();
        let st_b = state.clone();
        let win_b = win.clone();
        let menu_h = ctx_menu.clone();
        bt_btn.connect_clicked(move |b| {
            menu_h.hide();
            let (sx, _) = compute_dock_anchor(&st_b, &win_b, b);
            qp.toggle_at(QuickTab::Bluetooth, sx);
        });
    }
    sys_pill.append(&bt_btn);

    // Battery + Performance Mode button
    let bat_btn = gtk4::Button::new();
    bat_btn.add_css_class("sys-btn");
    bat_btn.add_css_class("sys-bat-btn");
    bat_btn.set_valign(gtk4::Align::Center);
    bat_btn.set_tooltip_text(Some("Batería, Modos de rendimiento y Brillo"));
    let bat_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
    let bat_icon = gtk4::Image::from_icon_name("battery-good-symbolic");
    bat_icon.set_pixel_size(17);
    let bat_lbl = gtk4::Label::new(Some(""));
    bat_lbl.add_css_class("sys-bat-pct");
    bat_box.append(&bat_icon);
    bat_box.append(&bat_lbl);
    bat_btn.set_child(Some(&bat_box));
    {
        let qp = quick_panel.clone();
        let st_p = state.clone();
        let win_p = win.clone();
        let menu_h = ctx_menu.clone();
        bat_btn.connect_clicked(move |b| {
            menu_h.hide();
            let (sx, _) = compute_dock_anchor(&st_p, &win_p, b);
            qp.toggle_at(QuickTab::Power, sx);
        });
    }
    sys_pill.append(&bat_btn);

    // Only while there is something to take out
    let disk_btn = gtk4::Button::new();
    disk_btn.add_css_class("sys-btn");
    disk_btn.set_valign(gtk4::Align::Center);
    let disk_icon = gtk4::Image::from_icon_name("drive-removable-media-usb-symbolic");
    disk_btn.set_child(Some(&disk_icon));
    {
        let (qp, st, win, menu) = (quick_panel.clone(), state.clone(), win.clone(), ctx_menu.clone());
        disk_btn.connect_clicked(move |b| {
            menu.hide();
            let (sx, _) = compute_dock_anchor(&st, &win, b);
            qp.toggle_at(QuickTab::Disks, sx);
        });
        let (btn, d) = (disk_btn.clone(), disks.clone());
        let sync = move || {
            let names: Vec<String> = d.volumes().into_iter().map(|v| v.name).collect();
            btn.set_visible(!names.is_empty());
            btn.set_tooltip_text(Some(&format!("Unidades: {}", names.join(", "))));
        };
        sync();
        disks.connect_changed(sync);
    }
    sys_pill.append(&disk_btn);

    // Only while the phone is within reach
    let phone_btn = gtk4::Button::new();
    phone_btn.add_css_class("sys-btn");
    phone_btn.set_valign(gtk4::Align::Center);
    let phone_icon = gtk4::Image::from_icon_name("smartphone-symbolic");
    phone_btn.set_child(Some(&phone_icon));
    {
        let (qp, st, win, menu) = (quick_panel.clone(), state.clone(), win.clone(), ctx_menu.clone());
        phone_btn.connect_clicked(move |b| {
            menu.hide();
            let (sx, _) = compute_dock_anchor(&st, &win, b);
            qp.toggle_at(QuickTab::Phone, sx);
        });
        let (btn, icon, p) = (phone_btn.clone(), phone_icon.clone(), phones.clone());
        let sync = move || {
            let list = p.list();
            btn.set_visible(!list.is_empty());
            if let Some(first) = list.first() {
                icon.set_icon_name(Some(first.icon));
            }
            let text: Vec<String> = list
                .iter()
                .map(|p| p.battery.map_or_else(|| p.name.clone(), |b| format!("{}: {b}%", p.name)))
                .collect();
            btn.set_tooltip_text(Some(&text.join("\n")));
        };
        sync();
        phones.connect_changed(sync);
    }
    sys_pill.append(&phone_btn);

    // Someone is listening or watching
    let spy_btn = gtk4::Button::new();
    spy_btn.add_css_class("sys-btn");
    spy_btn.add_css_class("sys-spy");
    spy_btn.set_valign(gtk4::Align::Center);
    spy_btn.set_visible(false);
    let spy_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
    let mic_icon = gtk4::Image::from_icon_name("audio-input-microphone-symbolic");
    let cam_icon = gtk4::Image::from_icon_name("camera-web-symbolic");
    spy_box.append(&mic_icon);
    spy_box.append(&cam_icon);
    spy_btn.set_child(Some(&spy_box));
    {
        let (qp, st, win, menu) = (quick_panel.clone(), state.clone(), win.clone(), ctx_menu.clone());
        spy_btn.connect_clicked(move |b| {
            menu.hide();
            let (sx, _) = compute_dock_anchor(&st, &win, b);
            qp.toggle_at(QuickTab::Audio, sx);
        });
    }
    // These show up only when something is happening, and are seen even with the rest in the tab
    let live_pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    live_pill.add_css_class("sys-pill");
    live_pill.set_valign(gtk4::Align::Center);
    live_pill.set_visible(false);
    live_pill.append(&spy_btn);

    // A recording in progress: how long it is, and a click ends it
    let rec_btn = gtk4::Button::new();
    rec_btn.add_css_class("sys-btn");
    rec_btn.set_valign(gtk4::Align::Center);
    let rec_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let rec_icon = gtk4::Image::from_icon_name("media-record-symbolic");
    rec_icon.add_css_class("rec-dot");
    let rec_lbl = gtk4::Label::new(None);
    rec_lbl.add_css_class("sys-bat-pct");
    rec_lbl.add_css_class("rec-time");
    rec_box.append(&rec_icon);
    rec_box.append(&rec_lbl);
    rec_btn.set_child(Some(&rec_box));
    // The last seconds are being kept: a click saves them
    let replay_btn = gtk4::Button::new();
    replay_btn.add_css_class("sys-btn");
    replay_btn.set_valign(gtk4::Align::Center);
    let replay_icon = gtk4::Image::from_icon_name("media-seek-backward-symbolic");
    replay_btn.set_child(Some(&replay_icon));
    {
        let recorder = tools.recorder().clone();
        let time = {
            let (recorder, label) = (recorder.clone(), rec_lbl.clone());
            Rc::new(move || {
                if let Some((stage, length)) = recorder.status() {
                    label.set_text(&match stage {
                        Stage::Preparing | Stage::Saving => "…".to_string(),
                        _ => recorder::clock(length),
                    });
                }
            })
        };
        let sync = {
            let (recorder, time) = (recorder.clone(), time.clone());
            let (btn, icon, replay) = (rec_btn.clone(), rec_icon.clone(), replay_btn.clone());
            move || {
                let status = recorder.status();
                btn.set_visible(status.is_some());
                let paused = status.is_some_and(|(stage, _)| stage == Stage::Paused);
                icon.set_icon_name(Some(if paused { "media-playback-pause-symbolic" } else { "media-record-symbolic" }));
                btn.set_tooltip_text(Some(match status.map(|(stage, _)| stage) {
                    Some(Stage::Preparing) => "Preparando la grabación · Clic: cancelar",
                    Some(Stage::Saving) => "Guardando la grabación",
                    Some(Stage::Paused) => "Grabación en pausa · Clic: terminar · Clic derecho: continuar",
                    _ => "Grabando la pantalla · Clic: terminar · Clic derecho: pausar",
                }));
                replay.set_visible(recorder.is_replaying());
                let kept = recorder::seconds_text(recorder.config().replay_seconds);
                replay.set_tooltip_text(Some(&format!("Repetición encendida · Clic: guardar los últimos {kept}")));
                time();
            }
        };
        sync();
        recorder.connect_changed(sync);
        recorder.connect_tick(move || time());
        {
            let recorder = recorder.clone();
            rec_btn.connect_clicked(move |_| recorder.stop());
        }
        {
            let recorder = recorder.clone();
            replay_btn.connect_clicked(move |_| recorder.save_replay());
        }
        let right = gtk4::GestureClick::new();
        right.set_button(3);
        right.connect_pressed(move |g, _, _, _| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            recorder.toggle_pause();
        });
        rec_btn.add_controller(right);
    }
    live_pill.prepend(&replay_btn);
    live_pill.prepend(&rec_btn);
    {
        let buttons = [rec_btn.clone(), replay_btn.clone(), spy_btn.clone()];
        let pill = live_pill.downgrade();
        let sync = {
            let buttons = buttons.clone();
            move || {
                if let Some(pill) = pill.upgrade() {
                    pill.set_visible(buttons.iter().any(|b| b.get_visible()));
                }
            }
        };
        sync();
        for b in &buttons {
            let sync = sync.clone();
            b.connect_visible_notify(move |_| sync());
        }
    }

    // Notifications + Media button (with unread badge)
    let notif_btn = gtk4::Button::new();
    notif_btn.add_css_class("sys-btn");
    notif_btn.set_valign(gtk4::Align::Center);
    notif_btn.set_tooltip_text(Some("Notificaciones y Multimedia"));
    let notif_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
    let notif_icon = gtk4::Image::from_icon_name("preferences-desktop-notification-symbolic");
    notif_icon.set_pixel_size(17);
    let notif_badge = gtk4::Label::new(None);
    notif_badge.add_css_class("sys-notif-badge");
    notif_badge.set_visible(false);
    notif_box.append(&notif_icon);
    notif_box.append(&notif_badge);
    notif_btn.set_child(Some(&notif_box));
    {
        let qp = quick_panel.clone();
        let st_f = state.clone();
        let win_f = win.clone();
        let menu_h = ctx_menu.clone();
        notif_btn.connect_clicked(move |b| {
            menu_h.hide();
            let (sx, _) = compute_dock_anchor(&st_f, &win_f, b);
            qp.toggle_at(QuickTab::Notifications, sx);
        });
    }
    sys_pill.append(&notif_btn);

    // Update notification bell badge reactively
    {
        let nc_u = notifs.clone();
        let ni = notif_icon.clone();
        let nb = notif_badge.clone();
        let nbtn = notif_btn.clone();
        let (tab, in_tab) = (overflow_lbl.clone(), state.clone());
        let update_bell = Rc::new(move || {
            {
                let collapsed = in_tab.borrow().config.dock_sections.sys_mode == SectionMode::Collapsed;
                let unread = if nc_u.is_dnd() { 0 } else { nc_u.unread_count() };
                let text = match nc_u.task_progress() {
                    Some(p) => format!("{p}%"),
                    None if unread > 0 => unread.min(99).to_string(),
                    None => String::new(),
                };
                tab.set_text(&text);
                tab.set_visible(collapsed && !text.is_empty());
            }
            // A task in progress matters more than how many notices there are
            if let Some(p) = nc_u.task_progress() {
                ni.set_icon_name(Some("emblem-synchronizing-symbolic"));
                nb.set_text(&format!("{p}%"));
                nb.set_visible(true);
                nbtn.set_tooltip_text(Some("Tarea en progreso"));
                return;
            }
            let unread = nc_u.unread_count();
            let dnd = nc_u.is_dnd();
            if dnd {
                ni.set_icon_name(Some("notifications-disabled-symbolic"));
                nbtn.set_tooltip_text(Some("Notificaciones (No molestar activado)"));
            } else {
                ni.set_icon_name(Some("preferences-desktop-notification-symbolic"));
                nbtn.set_tooltip_text(Some(&if unread > 0 {
                    format!("Notificaciones ({unread} sin leer) y Multimedia")
                } else {
                    "Notificaciones y Multimedia".into()
                }));
            }
            if unread > 0 && !dnd {
                nb.set_text(&unread.min(99).to_string());
                nb.set_visible(true);
            } else {
                nb.set_visible(false);
            }
        });
        update_bell();
        {
            let update_bell = update_bell.clone();
            state.borrow_mut().on_layout_change.push(Rc::new(move || update_bell()));
        }
        let on_progress = update_bell.clone();
        notifs.connect_progress(move || on_progress());
        notifs.connect_changed(move || update_bell());
    }

    // Background async poll (every 3.5s on worker thread -> ZERO UI stutter!) for tray status icons
    {
        let (tx, rx) = std::sync::mpsc::channel::<TrayStatusSummary>();
        let busy = Rc::new(Cell::new(false));
        let trigger_poll = {
            let tx_c = tx.clone();
            let busy_c = busy.clone();
            Rc::new(move || {
                if busy_c.get() {
                    return;
                }
                busy_c.set(true);
                let tx2 = tx_c.clone();
                std::thread::spawn(move || {
                    let _ = tx2.send(sys_control::fetch_tray_status_summary());
                });
            })
        };
        trigger_poll();
        {
            // The volume keys: do not wait for the next turn. The answer may be on its way already
            let (tp, busy) = (trigger_poll.clone(), busy.clone());
            state.borrow_mut().on_status_change.push(Rc::new(move || {
                if !busy.get() {
                    tp();
                }
            }));
        }

        let tp = trigger_poll.clone();
        let w_weak1 = win.downgrade();
        glib::timeout_add_local(Duration::from_millis(5000), move || {
            if w_weak1.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            tp();
            glib::ControlFlow::Continue
        });

        let w_weak2 = win.downgrade();
        let busy_r = busy.clone();
        let st_bat_txt = state.clone();
        let last_sum: Rc<RefCell<Option<TrayStatusSummary>>> = Rc::new(RefCell::new(None));
        let ni_r = net_icon.clone();
        let nb_r = net_btn.clone();
        let vi_r = vol_icon.clone();
        let vb_r = vol_btn.clone();
        let bti_r = bt_icon.clone();
        let btb_r = bt_btn.clone();
        let bi_r = bat_icon.clone();
        let bl_r = bat_lbl.clone();
        let bb_r = bat_btn.clone();
        let (spy_r, mic_r, cam_r) = (spy_btn.clone(), mic_icon.clone(), cam_icon.clone());
        glib::timeout_add_local(Duration::from_millis(350), move || {
            if w_weak2.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            let mut latest = None;
            while let Ok(s) = rx.try_recv() {
                latest = Some(s);
            }
            if let Some(s) = latest {
                busy_r.set(false);
                if last_sum.borrow().as_ref() == Some(&s) {
                    return glib::ControlFlow::Continue;
                }
                *last_sum.borrow_mut() = Some(s.clone());
                ni_r.set_icon_name(Some(&s.net_icon));
                nb_r.set_tooltip_text(Some(&s.net_tooltip));

                vi_r.set_icon_name(Some(sys_control::volume_icon_name(s.vol_pct, s.vol_muted)));
                vb_r.set_tooltip_text(Some(&if s.vol_muted {
                    format!("Audio: Silenciado ({}%) · Rueda: volumen · Clic: apps/salidas", s.vol_pct)
                } else {
                    format!("Audio: {}% · Rueda: volumen · Clic: apps/salidas", s.vol_pct)
                }));

                btb_r.set_visible(s.bt_available);
                if s.bt_available {
                    bti_r.set_icon_name(Some(if s.bt_powered {
                        "network-bluetooth-activated-symbolic"
                    } else {
                        "network-bluetooth-inactive-symbolic"
                    }));
                    btb_r.set_tooltip_text(Some(&if !s.bt_powered {
                        "Bluetooth: Apagado".into()
                    } else if s.bt_connected_count > 0 {
                        format!("Bluetooth: {} conectado(s)", s.bt_connected_count)
                    } else {
                        "Bluetooth: Encendido".into()
                    }));
                }

                bi_r.set_icon_name(Some(sys_control::battery_icon_name(
                    s.bat_pct,
                    s.bat_charging,
                )));
                if s.bat_present && st_bat_txt.borrow().config.dock_sections.sys_show_bat_text {
                    bl_r.set_text(&format!("{}%", s.bat_pct));
                    bl_r.set_visible(true);
                } else {
                    bl_r.set_visible(false);
                }
                bb_r.set_tooltip_text(Some(&s.bat_tooltip));

                let listening = !s.microphone_users.is_empty();
                spy_r.set_visible(listening || s.camera_in_use);
                mic_r.set_visible(listening);
                cam_r.set_visible(s.camera_in_use);
                let mut who = Vec::new();
                if listening {
                    who.push(format!("Usando el micrófono: {}", s.microphone_users.join(", ")));
                }
                if s.camera_in_use {
                    who.push("La cámara está encendida".into());
                }
                spy_r.set_tooltip_text(Some(&who.join("\n")));
            }
            glib::ControlFlow::Continue
        });
    }

    bar.append(&live_pill);
    bar.append(&sys_pill);
    {
        // The same as the pill, for the tab
        let buttons = [
            (QuickTab::Network, net_btn.clone(), net_icon.clone(), "Red"),
            (QuickTab::Audio, vol_btn.clone(), vol_icon.clone(), "Sonido"),
            (QuickTab::Bluetooth, bt_btn.clone(), bt_icon.clone(), "Bluetooth"),
            (QuickTab::Power, bat_btn.clone(), bat_icon.clone(), "Energía"),
            (QuickTab::Disks, disk_btn.clone(), disk_icon.clone(), "Unidades"),
            (QuickTab::Phone, phone_btn.clone(), phone_icon.clone(), "Teléfono"),
            (QuickTab::Notifications, notif_btn.clone(), notif_icon.clone(), "Avisos"),
        ];
        let (charge, notifs) = (bat_lbl.clone(), notifs.clone());
        overflow_drawer.set_system(move || {
            let shown = buttons.iter().filter(|(_, b, _, _)| b.get_visible());
            shown
                .map(|(tab, b, icon, name)| {
                    let unread = notifs.unread_count();
                    let name = match tab {
                        QuickTab::Power if !charge.text().is_empty() => charge.text().to_string(),
                        QuickTab::Notifications if unread > 0 => format!("Avisos ({unread})"),
                        _ => name.to_string(),
                    };
                    SystemButton {
                        tab: *tab,
                        icon: icon.icon_name().map(|n| n.to_string()).unwrap_or_default(),
                        name,
                        detail: b.tooltip_text().map(|t| t.to_string()).unwrap_or_default(),
                    }
                })
                .collect()
        });
    }

    let sys_sep = gtk4::Separator::new(gtk4::Orientation::Vertical);
    sys_sep.add_css_class("dock-sep");
    bar.append(&sys_sep);

    // 2d. Clipboard History button (Win+V · Ctrl+C text & images!)
    let clip_btn = gtk4::Button::new();
    clip_btn.add_css_class("dock-btn");
    clip_btn.set_valign(gtk4::Align::Center);
    clip_btn.set_tooltip_text(Some(
        "Historial del portapapeles (Win + V · textos e imágenes)",
    ));
    {
        let cp = clipboard_popup.clone();
        let st_cp = state.clone();
        let win_cp = win.clone();
        let menu_h = ctx_menu.clone();
        let qp_h = quick_panel.clone();
        let ov_h = overflow_drawer.clone();
        let wp_h = win_preview.clone();
        clip_btn.connect_clicked(move |b| {
            menu_h.hide();
            qp_h.hide();
            ov_h.hide();
            wp_h.hide_now();
            let (sx, _) = compute_dock_anchor(&st_cp, &win_cp, b);
            cp.toggle_at(sx);
        });
    }
    bar.append(&clip_btn);

    // Screenshots, recordings, plugins...
    let tools_btn = gtk4::Button::new();
    tools_btn.add_css_class("dock-btn");
    tools_btn.set_valign(gtk4::Align::Center);
    {
        let (qp, st, win, menu) = (quick_panel.clone(), state.clone(), win.clone(), ctx_menu.clone());
        let clip = clipboard_popup.clone();
        tools_btn.connect_clicked(move |b| {
            menu.hide();
            clip.hide();
            let (sx, _) = compute_dock_anchor(&st, &win, b);
            qp.toggle_at(QuickTab::Tools, sx);
        });
        let (b, t) = (tools_btn.clone(), tools.clone());
        let sync = move || {
            let awake = t.is_awake();
            if awake {
                b.add_css_class("dock-btn-on");
            } else {
                b.remove_css_class("dock-btn-on");
            }
            b.set_tooltip_text(Some(if awake {
                "Herramientas · el equipo no se va a dormir"
            } else {
                "Herramientas: capturas, grabaciones y plugins"
            }));
        };
        sync();
        tools.connect_changed(sync);
    }
    bar.append(&tools_btn);
    let plugins_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    plugins_box.set_valign(gtk4::Align::Center);
    bar.append(&plugins_box);
    show_plugins(&plugins_box, &tools, &ctx_menu, &state, &win);

    // 3. Widgets gallery quick button
    let widgets_btn = gtk4::Button::new();
    widgets_btn.add_css_class("dock-btn");
    widgets_btn.set_tooltip_text(Some("Widgets de KDE y Escritorio"));
    {
        let cb = on_open_widgets.clone();
        let menu_h = ctx_menu.clone();
        let wp_h = win_preview.clone();
        let cp_h = clipboard_popup.clone();
        widgets_btn.connect_clicked(move |_| {
            menu_h.hide();
            wp_h.hide_now();
            cp_h.hide();
            cb();
        });
    }
    bar.append(&widgets_btn);

    // Virtual desktops, if there is more than one
    let pager_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
    pager_box.add_css_class("dock-pager");
    pager_box.set_valign(gtk4::Align::Center);
    {
        let (row, p) = (pager_box.clone(), pager.clone());
        let sync = move || {
            let now = p.now();
            while let Some(c) = row.first_child() {
                row.remove(&c);
            }
            row.set_visible(now.list.len() > 1);
            for (i, (id, name)) in now.list.iter().enumerate().filter(|_| now.list.len() > 1) {
                let b = gtk4::Button::with_label(&(i + 1).to_string());
                b.add_css_class("dock-desk");
                if *id == now.current {
                    b.add_css_class("dock-desk-on");
                }
                b.set_tooltip_text(Some(name));
                let (p, id) = (p.clone(), id.clone());
                b.connect_clicked(move |_| p.go(&id));
                row.append(&b);
            }
        };
        sync();
        pager.connect_changed(sync);
        let wheel = gtk4::EventControllerScroll::new(
            gtk4::EventControllerScrollFlags::VERTICAL | gtk4::EventControllerScrollFlags::DISCRETE,
        );
        wheel.connect_scroll(move |_, _, dy| {
            pager.step(if dy > 0.0 { 1 } else { -1 });
            glib::Propagation::Stop
        });
        pager_box.add_controller(wheel);
    }
    bar.append(&pager_box);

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
    {
        clock_box.add_css_class("dock-clock-btn");
        let click = gtk4::GestureClick::new();
        let (qp, st, win, menu) = (quick_panel.clone(), state.clone(), win.clone(), ctx_menu.clone());
        let (clip, clock) = (clipboard_popup.clone(), clock_box.downgrade());
        click.connect_released(move |_, _, _, _| {
            if let Some(clock) = clock.upgrade() {
                menu.hide();
                clip.hide();
                let (sx, _) = compute_dock_anchor(&st, &win, &clock);
                qp.toggle_at(QuickTab::Calendar, sx);
            }
        });
        clock_box.add_controller(click);
    }

    let update_clock = {
        let time_lbl = time_lbl.clone();
        let date_lbl = date_lbl.clone();
        let today = Cell::new(None);
        let clock_box = clock_box.clone();
        move || {
            let now = Local::now();
            if today.replace(Some(now.date_naive())) != Some(now.date_naive()) {
                clock_box.set_tooltip_text(Some(&crate::calendar::long_date(now.date_naive())));
            }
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
        let wp_h = win_preview.clone();
        let cp_h = clipboard_popup.clone();
        settings_btn.connect_clicked(move |_| {
            menu_h.hide();
            wp_h.hide_now();
            cp_h.hide();
            cb();
        });
    }
    bar.append(&settings_btn);

    // 6. Far-right Show Desktop toggle button (minimizes all windows; click again restores them!)
    let show_desk_sep = gtk4::Separator::new(gtk4::Orientation::Vertical);
    show_desk_sep.add_css_class("dock-sep");
    bar.append(&show_desk_sep);

    let show_desk_btn = gtk4::Button::new();
    show_desk_btn.add_css_class("dock-show-desktop-btn");
    show_desk_btn.set_valign(gtk4::Align::Center);
    show_desk_btn.set_tooltip_text(Some(
        "Mostrar escritorio (clic de nuevo para restaurar las ventanas abiertas)",
    ));
    let show_desk_ic = gtk4::Image::from_icon_name("user-desktop-symbolic");
    show_desk_ic.set_pixel_size(16);
    show_desk_btn.set_child(Some(&show_desk_ic));
    {
        let st_sd = state.clone();
        let menu_h = ctx_menu.clone();
        let qp_h = quick_panel.clone();
        let ov_h = overflow_drawer.clone();
        let wp_h = win_preview.clone();
        let cp_h = clipboard_popup.clone();
        show_desk_btn.connect_clicked(move |_| {
            menu_h.hide();
            qp_h.hide();
            ov_h.hide();
            wp_h.hide_now();
            cp_h.hide();
            st_sd.borrow().window_tracker.toggle_show_desktop();
        });
    }
    bar.append(&show_desk_btn);

    let sync_show_desk_style: Rc<dyn Fn()> = {
        let st_sd = state.clone();
        let btn_sd = show_desk_btn.clone();
        Rc::new(move || {
            let showing = st_sd.borrow().window_tracker.is_showing_desktop();
            if showing {
                btn_sd.add_css_class("dock-show-desktop-active");
                btn_sd.set_tooltip_text(Some("Restaurar ventanas abiertas"));
            } else {
                btn_sd.remove_css_class("dock-show-desktop-active");
                btn_sd.set_tooltip_text(Some(
                    "Mostrar escritorio (clic de nuevo para restaurar las ventanas abiertas)",
                ));
            }
        })
    };
    sync_show_desk_style();

    // Floating non-interactive drag overlay for iOS/Android lifted icon preview!
    let drag_overlay = gtk4::Fixed::new();
    drag_overlay.set_can_target(false);
    drag_overlay.set_hexpand(true);
    drag_overlay.set_vexpand(true);

    glass.set_content(&bar);
    overlay.add_overlay(&drag_overlay);
    win.set_child(Some(&overlay));

    // Dynamic CSS provider for exact pixel shift distance during iOS/Android push-aside drag preview
    let shift_css_provider = gtk4::CssProvider::new();
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &shift_css_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
    }

    // Pinned button registry for live hit-testing & push-aside reordering
    let pinned_buttons: Rc<RefCell<Vec<(String, String, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));

    // iOS / Android live push-aside reorder controller on stationary `tasks_strip`
    {
        struct DragReorderState {
            drag_idx: usize,
            drag_id: String,
            drag_icon: String,
            start_x: f64,
            slot_step: f64,
            active: bool,
            target_idx: usize,
            ghost: Option<gtk4::Box>,
        }
        let drag_st: Rc<RefCell<Option<DragReorderState>>> = Rc::new(RefCell::new(None));
        let drag_ctrl = gtk4::GestureDrag::new();
        drag_ctrl.set_button(1);
        drag_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);

        {
            let pbtns = pinned_buttons.clone();
            let strip_b = tasks_strip.clone();
            let dst = drag_st.clone();
            let css_p = shift_css_provider.clone();
            drag_ctrl.connect_drag_begin(move |_, x, _y| {
                let btns = pbtns.borrow();
                if btns.len() < 2 {
                    *dst.borrow_mut() = None;
                    return;
                }
                let mut found = None;
                let mut step = 44.0f64;
                let mut prev_cx: Option<f64> = None;
                for (i, (id, icon, btn)) in btns.iter().enumerate() {
                    if let Some(b) = btn.compute_bounds(&strip_b) {
                        let bx = b.x() as f64;
                        let bw = b.width() as f64;
                        let cx = bx + bw * 0.5;
                        if let Some(pcx) = prev_cx {
                            let d = (cx - pcx).abs();
                            if d > 16.0 {
                                step = d;
                            }
                        } else if bw > 16.0 {
                            step = bw + 4.0;
                        }
                        prev_cx = Some(cx);
                        if x >= bx - 2.0 && x <= bx + bw + 2.0 {
                            found = Some((i, id.clone(), icon.clone()));
                        }
                    }
                }
                if let Some((idx, id, icon)) = found {
                    let px = step.round() as i32;
                    css_p.load_from_string(&format!(
                        ".dock-shift-left {{ transform: translateX(-{px}px); }}\n\
                         .dock-shift-right {{ transform: translateX({px}px); }}\n"
                    ));
                    *dst.borrow_mut() = Some(DragReorderState {
                        drag_idx: idx,
                        drag_id: id,
                        drag_icon: icon,
                        start_x: x,
                        slot_step: step.max(24.0),
                        active: false,
                        target_idx: idx,
                        ghost: None,
                    });
                } else {
                    *dst.borrow_mut() = None;
                }
            });
        }

        {
            let pbtns = pinned_buttons.clone();
            let dst = drag_st.clone();
            let strip_u = tasks_strip.clone();
            let ov_u = overlay.clone();
            let dov_u = drag_overlay.clone();
            let st_u = state.clone();
            let menu_u = ctx_menu.clone();
            let wp_u = win_preview.clone();
            drag_ctrl.connect_drag_update(move |g, ox, _oy| {
                let mut guard = dst.borrow_mut();
                let Some(ds) = guard.as_mut() else {
                    return;
                };
                if !ds.active {
                    if ox.abs() < 6.0 {
                        return;
                    }
                    ds.active = true;
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    menu_u.hide();
                    wp_u.hide_now();

                    // Dim source slot and spawn lifted glowing floating icon!
                    let icon_sz = st_u.borrow().config.dock_icon_size.clamp(18, 56);
                    if let Some((_, _, src_btn)) = pbtns.borrow().get(ds.drag_idx) {
                        src_btn.add_css_class("dock-dragging-source");
                    }
                    let ghost = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                    ghost.add_css_class("dock-drag-ghost");
                    ghost.set_can_target(false);
                    ghost.append(&make_app_icon(&ds.drag_icon, icon_sz));
                    dov_u.put(&ghost, 0.0, 2.0);
                    ds.ghost = Some(ghost);
                }

                // Move lifted ghost icon smoothly with cursor at 60 FPS!
                let cur_x = ds.start_x + ox;
                if let Some(ref ghost) = ds.ghost {
                    let icon_sz = st_u.borrow().config.dock_icon_size.clamp(18, 56) as f64;
                    let ghost_w = icon_sz + 14.0;
                    if let Some((gx, _)) =
                        strip_u.translate_coordinates(&ov_u, cur_x, strip_u.height() as f64 * 0.5)
                    {
                        let max_x = (ov_u.width() as f64 - ghost_w).max(0.0);
                        let px = (gx - ghost_w * 0.5).clamp(0.0, max_x);
                        let py = ((ov_u.height() as f64 - ghost_w) * 0.5 - 3.0).max(0.0);
                        dov_u.move_(ghost, px, py);
                    }
                }

                // Compute live target slot and push neighboring apps aside (iOS/Android preview!)
                let btns = pbtns.borrow();
                let n = btns.len();
                let target = (ds.drag_idx as isize + (ox / ds.slot_step).round() as isize)
                    .clamp(0, (n.saturating_sub(1)) as isize) as usize;
                if target != ds.target_idx || ds.active {
                    ds.target_idx = target;
                    for (i, (_, _, b)) in btns.iter().enumerate() {
                        if i == ds.drag_idx {
                            b.remove_css_class("dock-shift-left");
                            b.remove_css_class("dock-shift-right");
                        } else if target > ds.drag_idx && i > ds.drag_idx && i <= target {
                            b.add_css_class("dock-shift-left");
                            b.remove_css_class("dock-shift-right");
                        } else if target < ds.drag_idx && i >= target && i < ds.drag_idx {
                            b.add_css_class("dock-shift-right");
                            b.remove_css_class("dock-shift-left");
                        } else {
                            b.remove_css_class("dock-shift-left");
                            b.remove_css_class("dock-shift-right");
                        }
                    }
                }
            });
        }

        {
            let pbtns = pinned_buttons.clone();
            let dst = drag_st.clone();
            let dov_e = drag_overlay.clone();
            let st_e = state.clone();
            drag_ctrl.connect_drag_end(move |_, _, _| {
                let finished = dst.borrow_mut().take();
                for (_, _, b) in pbtns.borrow().iter() {
                    b.remove_css_class("dock-dragging-source");
                    b.remove_css_class("dock-shift-left");
                    b.remove_css_class("dock-shift-right");
                }
                if let Some(ds) = finished {
                    if let Some(ghost) = ds.ghost {
                        dov_e.remove(&ghost);
                    }
                    if ds.active && ds.target_idx != ds.drag_idx {
                        // By id: pinned apps that are not installed have no button, so button
                        // positions do not match positions in the saved list
                        let to_id = pbtns.borrow().get(ds.target_idx).map(|(id, _, _)| id.clone());
                        let moved = to_id
                            .is_some_and(|to| st_e.borrow_mut().reorder_pinned(&ds.drag_id, &to));
                        if moved {
                            notify_pins_change(&st_e);
                        }
                    }
                }
            });
        }

        tasks_strip.add_controller(drag_ctrl);
    }

    // Apply layout (icon size, padding, dock width, bottom margin, per-section scales, shares & modes!)
    let apply_layout: Rc<dyn Fn()> = {
        let state_l = state.clone();
        let win_l = win.clone();
        let bar_l = bar.clone();
        let scroll_l = tasks_scroll.clone();
        let apps_btn_l = apps_btn.clone();
        let sep1_l = sep1.clone();
        let sys_pill_l = sys_pill.clone();
        let sys_sep_l = sys_sep.clone();
        let net_ic_l = net_icon.clone();
        let vol_ic_l = vol_icon.clone();
        let bt_ic_l = bt_icon.clone();
        let bat_ic_l = bat_icon.clone();
        let bat_lbl_l = bat_lbl.clone();
        let notif_ic_l = notif_icon.clone();
        let extra_icons = [disk_icon.clone(), phone_icon.clone(), mic_icon.clone(), cam_icon.clone(), rec_icon.clone(), replay_icon.clone()];
        let clip_btn_l = clip_btn.clone();
        let tools_btn_l = tools_btn.clone();
        let widgets_btn_l = widgets_btn.clone();
        let clock_box_l = clock_box.clone();
        let date_lbl_l = date_lbl.clone();
        let settings_btn_l = settings_btn.clone();
        let show_desk_btn_l = show_desk_btn.clone();
        let show_desk_sep_l = show_desk_sep.clone();
        let show_desk_ic_l = show_desk_ic.clone();
        Rc::new(move || {
            let (icon_sz, pad, dock_w, margin_b, screen_w, sec) = {
                let st = state_l.borrow();
                (
                    st.config.dock_icon_size.clamp(18, 56),
                    st.config.dock_padding.clamp(2, 18),
                    st.config.dock_width,
                    st.config.dock_margin_bottom.clamp(0, 48),
                    st.screen_w as i32,
                    st.config.dock_sections.clone(),
                )
            };

            // Concentric end-cap padding so circular Home (left) and Settings (right) buttons
            // sit 100% INSIDE the curved semicircular ends of the Liquid Glass capsule!
            bar_l.set_margin_top(pad.max(4));
            bar_l.set_margin_bottom(pad.max(4));
            bar_l.set_margin_start((pad + 10).max(14));
            bar_l.set_margin_end((pad + 10).max(14));

            let base_sys = (icon_sz - 6).clamp(16, 36) as f32;

            // 1. Launcher section
            let show_launcher = sec.launcher_mode == SectionMode::Visible;
            apps_btn_l.set_visible(show_launcher);
            sep1_l.set_visible(show_launcher);
            let l_ic_sz = (base_sys * sec.launcher_scale.clamp(0.65, 1.35)).round() as i32;
            let l_cap_sz = (l_ic_sz + 12).max(24);
            apps_btn_l.set_size_request(l_cap_sz, l_cap_sz);
            apps_btn_l.set_child(Some(&make_first_available_icon(
                &[
                    "start-here-kde-plasma",
                    "start-here-kde",
                    "view-app-grid-symbolic",
                    "application-menu",
                ],
                l_ic_sz,
            )));

            // 2. System Indicators section (Internet, Audio, BT, Battery, Notifications)
            let show_sys = sec.sys_mode == SectionMode::Visible;
            sys_pill_l.set_visible(show_sys);
            let sys_px = (17.0 * sec.sys_scale.clamp(0.65, 1.35)).round().clamp(11.0, 24.0) as i32;
            net_ic_l.set_pixel_size(sys_px);
            vol_ic_l.set_pixel_size(sys_px);
            bt_ic_l.set_pixel_size((sys_px - 1).max(11));
            bat_ic_l.set_pixel_size(sys_px);
            notif_ic_l.set_pixel_size(sys_px);
            for icon in &extra_icons {
                icon.set_pixel_size(sys_px);
            }
            if !sec.sys_show_bat_text {
                bat_lbl_l.set_visible(false);
            } else if !bat_lbl_l.text().is_empty() {
                bat_lbl_l.set_visible(true);
            }
            sys_pill_l.remove_css_class("sys-pill-compact");
            if sec.sys_scale <= 0.85 {
                sys_pill_l.add_css_class("sys-pill-compact");
            }

            // 2d. Clipboard History section
            let show_clip = sec.clipboard_mode == SectionMode::Visible;
            clip_btn_l.set_visible(show_clip);
            let c_ic_sz = (base_sys * sec.clipboard_scale.clamp(0.65, 1.35)).round() as i32;
            clip_btn_l.set_child(Some(&make_first_available_icon(
                &["edit-paste-symbolic", "klipper-symbolic", "edit-copy-symbolic"],
                c_ic_sz,
            )));

            let show_tools = sec.tools_mode == SectionMode::Visible;
            tools_btn_l.set_visible(show_tools);
            tools_btn_l.set_child(Some(&make_first_available_icon(
                &["applets-screenshooter-symbolic", "camera-photo-symbolic"],
                c_ic_sz,
            )));

            // 3. Widgets button section
            let show_widgets = sec.widgets_mode == SectionMode::Visible;
            widgets_btn_l.set_visible(show_widgets);
            let w_ic_sz = (base_sys * sec.widgets_scale.clamp(0.65, 1.35)).round() as i32;
            widgets_btn_l.set_child(Some(&make_first_available_icon(
                &[
                    "plasma",
                    "preferences-desktop-plasma",
                    "view-grid-symbolic",
                    "list-add",
                ],
                w_ic_sz,
            )));

            // 4. Clock & Date section
            let show_clock = sec.clock_mode == SectionMode::Visible;
            clock_box_l.set_visible(show_clock);
            date_lbl_l.set_visible(sec.clock_show_date);
            clock_box_l.remove_css_class("dock-clock-sm");
            clock_box_l.remove_css_class("dock-clock-lg");
            if sec.clock_scale < 0.88 {
                clock_box_l.add_css_class("dock-clock-sm");
            } else if sec.clock_scale > 1.12 {
                clock_box_l.add_css_class("dock-clock-lg");
            }

            // 5. Settings button section
            let show_settings = sec.settings_mode == SectionMode::Visible;
            settings_btn_l.set_visible(show_settings);
            let s_ic_sz = (base_sys * sec.settings_scale.clamp(0.65, 1.35)).round() as i32;
            let s_cap_sz = (s_ic_sz + 12).max(24);
            settings_btn_l.set_size_request(s_cap_sz, s_cap_sz);
            settings_btn_l.set_child(Some(&make_first_available_icon(
                &["configure", "preferences-system", "emblem-system-symbolic"],
                s_ic_sz,
            )));

            // 6. Far-right Show Desktop edge toggle button
            let show_desktop_btn = sec.show_desktop_mode == SectionMode::Visible;
            show_desk_btn_l.set_visible(show_desktop_btn);
            show_desk_sep_l.set_visible(show_desktop_btn);
            show_desk_ic_l.set_pixel_size((base_sys * 0.72).round().clamp(13.0, 22.0) as i32);

            sys_sep_l.set_visible(
                show_sys && (show_clip || show_widgets || show_clock || show_settings || show_desktop_btn),
            );

            if gtk4_layer_shell::is_supported() {
                win_l.set_margin(Edge::Bottom, margin_b);
            }

            // Estimate non-tasks chrome width so tasks section gets its exact share
            // while NEVER overflowing `screen_w - 12` (protects adjacent monitors from KWin strut leak!)
            let max_w = (screen_w - 16).max(320);
            let task_icon_sz =
                ((icon_sz as f32) * sec.tasks_scale.clamp(0.70, 1.40)).round().clamp(16.0, 58.0) as i32;
            let reserved_h = (task_icon_sz.max(icon_sz) + pad * 2 + 18 + margin_b).max(56);
            state_l.borrow_mut().dock_reserved_bottom = reserved_h;

            let horiz_margins = ((pad + 10).max(14)) * 2;
            let share_frac = (sec.tasks_share_pct.clamp(35, 92) as f32) / 100.0;
            let est_side_w = (if show_launcher { l_cap_sz + 16 } else { 0 })
                + (if show_sys {
                    ((165.0 * sec.sys_scale).round() as i32)
                        + if sec.sys_show_bat_text { 32 } else { 0 }
                } else {
                    0
                })
                + (if show_clip { c_ic_sz + 18 } else { 0 })
                + (if show_tools { c_ic_sz + 18 } else { 0 })
                + (if show_widgets { w_ic_sz + 18 } else { 0 })
                + (if show_clock {
                    (54.0 * sec.clock_scale).round() as i32
                } else {
                    0
                })
                + (if show_settings { s_cap_sz + 10 } else { 0 })
                + (if show_desktop_btn { 42 } else { 0 })
                + (if sec.tray_mode == SectionMode::Visible {
                    let n = if sec.tray_max_inline > 0 {
                        sec.tray_max_inline
                    } else {
                        4
                    };
                    n * ((26.0 * sec.tray_scale).round() as i32) + 28
                } else {
                    34
                })
                + 72;

            if dock_w <= 0 {
                let safe_max = (max_w - est_side_w).clamp(140, (max_w - 110).max(160));
                let desired = ((max_w as f32) * share_frac) as i32;
                let viewport = desired.clamp(140, safe_max);
                bar_l.set_size_request(-1, -1);
                scroll_l.set_propagate_natural_width(true);
                scroll_l.set_min_content_width(64);
                scroll_l.set_max_content_width(viewport);
                win_l.set_default_size(-1, -1);
            } else {
                let target = dock_w.clamp(380, (screen_w - 12).max(380));
                let inner_target = (target - horiz_margins).max(320);
                let max_tasks_w = ((inner_target as f32) * share_frac)
                    .round()
                    .clamp(120.0, (inner_target - 80).max(120) as f32) as i32;
                bar_l.set_size_request(inner_target, -1);
                scroll_l.set_propagate_natural_width(false);
                scroll_l.set_min_content_width(64);
                scroll_l.set_max_content_width(max_tasks_w);
                win_l.set_default_size(target, -1);
            }
        })
    };

    {
        let strip = tasks_strip.clone();
        state.borrow_mut().press_task = Some(Rc::new(move |wanted| {
            let mut child = strip.first_child();
            let mut tasks = std::iter::from_fn(|| {
                let c = child.take()?;
                child = c.next_sibling();
                Some(c)
            })
            .filter_map(|c| c.downcast::<gtk4::Button>().ok());
            if let Some(task) = tasks.nth(wanted) {
                task.emit_clicked();
            }
        }));
    }

    // Rebuild pinned apps + grouped open windows with PlasmaShell-style Liquid Glass context menus & live hover previews!
    let last_tasks_fp = Rc::new(Cell::new(0u64));
    let task_marks: Rc<RefCell<Vec<(String, MarkView)>>> = Rc::default();
    let sync_marks: Rc<dyn Fn()> = {
        let (views, st) = (task_marks.clone(), state.clone());
        Rc::new(move || {
            let st = st.borrow();
            for (id, view) in views.borrow().iter() {
                view.show(st.task_marks.get(id));
            }
        })
    };
    let rebuild_tasks: Rc<dyn Fn()> = {
        let state_p = state.clone();
        let strip_c = tasks_strip.clone();
        let win_c = win.clone();
        let menu_c = ctx_menu.clone();
        let wp_c = win_preview.clone();
        let pbtns_c = pinned_buttons.clone();
        let fp_c = last_tasks_fp.clone();
        let marks_c = task_marks.clone();
        let sync_m = sync_marks.clone();
        Rc::new(move || {
            let (pinned_ids, open_windows, icon_sz, show_titles, icon_theme) = {
                let st = state_p.borrow();
                let base_sz = st.config.dock_icon_size.clamp(18, 56) as f32;
                let scaled = (base_sz * st.config.dock_sections.tasks_scale.clamp(0.70, 1.40))
                    .round()
                    .clamp(16.0, 58.0) as i32;
                (
                    st.config.pinned_apps.clone(),
                    st.open_windows.clone(),
                    scaled,
                    st.config.show_window_titles,
                    st.kde_icon_theme.clone(),
                )
            };

            // Compute visual fingerprint: skip tearing down & recreating 15-25 buttons when
            // nothing visually changed (e.g. browser tab title changing in icon-only mode)!
            // Hover previews query live `state.open_windows` directly so titles are always fresh
            // without ever interrupting an active hover or file-drag gesture!
            let mut fp = 0xcbf29ce484222325u64;
            let mut mix = |bytes: &[u8]| {
                for &b in bytes {
                    fp ^= b as u64;
                    fp = fp.wrapping_mul(0x100000001b3);
                }
                fp ^= 0xfe;
            };
            mix(&icon_sz.to_le_bytes());
            mix(&[show_titles as u8]);
            mix(icon_theme.as_bytes());
            for id in &pinned_ids {
                mix(id.as_bytes());
            }
            for w in &open_windows {
                mix(w.id.as_bytes());
                mix(w.app_id.as_bytes());
                mix(&[w.active as u8, w.minimized as u8, w.urgent as u8]);
                if show_titles {
                    mix(w.title.as_bytes());
                }
            }
            if fp == fp_c.get() && strip_c.first_child().is_some() {
                return;
            }
            fp_c.set(fp);

            while let Some(child) = strip_c.first_child() {
                strip_c.remove(&child);
            }
            pbtns_c.borrow_mut().clear();
            marks_c.borrow_mut().clear();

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

                let (btn, mark) = make_task_button(
                    &desktop_app.icon,
                    &title_text,
                    icon_sz,
                    is_running,
                    is_active,
                    is_minimized,
                    matching.len(),
                    show_titles && is_running,
                );
                marks_c.borrow_mut().push((desktop_app.id.clone(), mark));
                if !is_running {
                    btn.set_tooltip_text(Some(&desktop_app.name));
                }

                // Hover preview + Drag-and-drop spring-load raise (like PlasmaShell!) for running apps
                if is_running {
                    let motion = gtk4::EventControllerMotion::new();
                    let wp_e = wp_c.clone();
                    let st_e = state_p.clone();
                    let win_e = win_c.clone();
                    let btn_w = btn.downgrade();
                    let gkey = format!("pin:{}", desktop_app.id);
                    let app_match = desktop_app.clone();
                    motion.connect_enter(move |_, _, _| {
                        let Some(b) = btn_w.upgrade() else {
                            return;
                        };
                        let live_wins: Vec<OpenWindow> = st_e
                            .borrow()
                            .open_windows
                            .iter()
                            .filter(|w| window_matches_desktop_app(w, &app_match))
                            .cloned()
                            .collect();
                        if live_wins.is_empty() {
                            return;
                        }
                        let (ax, ay) = compute_dock_anchor_center(&st_e, &win_e, &b);
                        wp_e.schedule_show(
                            gkey.clone(),
                            app_match.name.clone(),
                            app_match.icon.clone(),
                            live_wins,
                            ax,
                            ay,
                        );
                    });
                    let wp_l = wp_c.clone();
                    motion.connect_leave(move |_| {
                        wp_l.schedule_hide();
                    });
                    btn.add_controller(motion);

                    // Dragging files from Dolphin (or any app) over this taskbar icon:
                    // - 1 window open: raises/focuses that window after 320ms!
                    // - multiple windows open: pops up preview cards immediately so you can hover the exact window!
                    let dnd_motion = gtk4::DropControllerMotion::new();
                    let dnd_gen = Rc::new(Cell::new(0u64));
                    let dg_e = dnd_gen.clone();
                    let st_d = state_p.clone();
                    let win_d = win_c.clone();
                    let wp_d = wp_c.clone();
                    let btn_dw = btn.downgrade();
                    let gkey_d = format!("pin:{}", desktop_app.id);
                    let app_d = desktop_app.clone();
                    dnd_motion.connect_enter(move |_, _, _| {
                        let g = dg_e.get().wrapping_add(1);
                        dg_e.set(g);
                        let Some(b) = btn_dw.upgrade() else {
                            return;
                        };
                        let live_wins: Vec<OpenWindow> = st_d
                            .borrow()
                            .open_windows
                            .iter()
                            .filter(|w| window_matches_desktop_app(w, &app_d))
                            .cloned()
                            .collect();
                        if live_wins.len() == 1 {
                            let wid = live_wins[0].id.clone();
                            let dg2 = dg_e.clone();
                            let st2 = st_d.clone();
                            let wp2 = wp_d.clone();
                            glib::timeout_add_local_once(Duration::from_millis(320), move || {
                                if dg2.get() == g {
                                    wp2.hide_now();
                                    st2.borrow().window_tracker.activate(&wid);
                                }
                            });
                        } else if live_wins.len() > 1 {
                            let (ax, ay) = compute_dock_anchor_center(&st_d, &win_d, &b);
                            wp_d.show_for_dnd(
                                gkey_d.clone(),
                                app_d.name.clone(),
                                app_d.icon.clone(),
                                live_wins,
                                ax,
                                ay,
                            );
                        }
                    });
                    let dg_l = dnd_gen;
                    let wp_dl = wp_c.clone();
                    dnd_motion.connect_leave(move |_| {
                        dg_l.set(dg_l.get().wrapping_add(1));
                        wp_dl.schedule_hide();
                    });
                    btn.add_controller(dnd_motion);
                }

                // Left click: focus/cycle/minimize if running, else launch app immediately
                {
                    let st_l = state_p.clone();
                    let app_l = desktop_app.clone();
                    let m_wins = matching.clone();
                    let menu_h = menu_c.clone();
                    let wp_h = wp_c.clone();
                    btn.connect_clicked(move |_| {
                        menu_h.hide();
                        wp_h.hide_now();
                        if m_wins.len() == 1 {
                            st_l.borrow().window_tracker.toggle_or_activate(&m_wins[0].id);
                        } else if m_wins.len() > 1 {
                            // Cycle through multiple open windows cleanly!
                            let next_idx = m_wins
                                .iter()
                                .position(|w| w.active && !w.minimized)
                                .map(|i| (i + 1) % m_wins.len())
                                .unwrap_or(0);
                            st_l.borrow().window_tracker.activate(&m_wins[next_idx].id);
                        } else {
                            app_l.launch();
                        }
                    });
                }

                // Middle click: close if running, else launch new window
                {
                    let mid = gtk4::GestureClick::new();
                    mid.set_button(2);
                    let st_m = state_p.clone();
                    let app_m = desktop_app.clone();
                    let first_wid = matching.first().map(|w| w.id.clone());
                    mid.connect_pressed(move |g, _, _, _| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        if let Some(wid) = &first_wid {
                            st_m.borrow().window_tracker.close(wid);
                        } else {
                            app_m.launch();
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
                    let wp_r = wp_c.clone();
                    let win_r = win_c.clone();
                    let btn_w = btn.downgrade();
                    let app_r = desktop_app.clone();
                    let matching_r = matching.clone();
                    let total_pins = pinned_ids.len();
                    rc.connect_pressed(move |g, _, _, _| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        wp_r.hide_now();
                        let Some(b) = btn_w.upgrade() else {
                            return;
                        };
                        let (sx, sy) = compute_dock_anchor(&st_r, &win_r, &b);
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
                        entries.extend(app_actions(&app_r));
                        entries.extend(recent_files(&app_r));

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

                pbtns_c.borrow_mut().push((
                    desktop_app.id.clone(),
                    desktop_app.icon.clone(),
                    btn.clone(),
                ));
                strip_c.append(&btn);
            }

            // B) Unpinned open windows (grouped by app_id so multiple Dolphin/browser windows
            //    share one clean icon with multi-dots and show ALL windows on hover preview!)
            let unpinned_open: Vec<OpenWindow> = open_windows
                .into_iter()
                .filter(|w| !matched_win_ids.contains(&w.id))
                .collect();

            if !unpinned_open.is_empty() && !pinned_ids.is_empty() {
                let s = gtk4::Separator::new(gtk4::Orientation::Vertical);
                s.add_css_class("dock-sep");
                strip_c.append(&s);
            }

            let mut unpinned_groups: Vec<(String, Vec<OpenWindow>)> = Vec::new();
            for w in unpinned_open {
                let gk = if !w.app_id.is_empty() {
                    w.app_id.to_lowercase()
                } else {
                    w.id.clone()
                };
                if let Some((_, list)) = unpinned_groups.iter_mut().find(|(k, _)| *k == gk) {
                    list.push(w);
                } else {
                    unpinned_groups.push((gk, vec![w]));
                }
            }

            for (gk, group_wins) in unpinned_groups {
                let w = group_wins[0].clone();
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

                let app_label = matched_app
                    .as_ref()
                    .map(|a| a.name.clone())
                    .filter(|n| !n.is_empty())
                    .or_else(|| {
                        if !w.title.is_empty() {
                            Some(w.title.clone())
                        } else if !w.app_id.is_empty() {
                            Some(w.app_id.clone())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| "Ventana".to_string());

                let label = if !w.title.is_empty() {
                    w.title.clone()
                } else {
                    app_label.clone()
                };
                let is_active = group_wins.iter().any(|gw| gw.active && !gw.minimized);
                let is_minimized = group_wins.iter().all(|gw| gw.minimized);

                let (btn, mark) = make_task_button(
                    &icon_name,
                    &label,
                    icon_sz,
                    true,
                    is_active,
                    is_minimized,
                    group_wins.len(),
                    show_titles,
                );
                let mark_id = matched_app.as_ref().map_or_else(|| format!("{}.desktop", w.app_id), |a| a.id.clone());
                marks_c.borrow_mut().push((mark_id, mark));

                // Hover preview + Drag-and-drop spring-load raise showing ALL live windows in this group!
                {
                    let motion = gtk4::EventControllerMotion::new();
                    let wp_e = wp_c.clone();
                    let st_e = state_p.clone();
                    let win_e = win_c.clone();
                    let btn_w = btn.downgrade();
                    let gkey = format!("unp:{gk}");
                    let gk_match = gk.clone();
                    let aname = app_label.clone();
                    let aicon = icon_name.clone();
                    motion.connect_enter(move |_, _, _| {
                        let Some(b) = btn_w.upgrade() else {
                            return;
                        };
                        let live_wins: Vec<OpenWindow> = st_e
                            .borrow()
                            .open_windows
                            .iter()
                            .filter(|ow| {
                                let k = if !ow.app_id.is_empty() {
                                    ow.app_id.to_lowercase()
                                } else {
                                    ow.id.clone()
                                };
                                k == gk_match
                            })
                            .cloned()
                            .collect();
                        if live_wins.is_empty() {
                            return;
                        }
                        let (ax, ay) = compute_dock_anchor_center(&st_e, &win_e, &b);
                        wp_e.schedule_show(
                            gkey.clone(),
                            aname.clone(),
                            aicon.clone(),
                            live_wins,
                            ax,
                            ay,
                        );
                    });
                    let wp_l = wp_c.clone();
                    motion.connect_leave(move |_| {
                        wp_l.schedule_hide();
                    });
                    btn.add_controller(motion);

                    // Dragging files from Dolphin (or any app) over this unpinned taskbar icon
                    let dnd_motion = gtk4::DropControllerMotion::new();
                    let dnd_gen = Rc::new(Cell::new(0u64));
                    let dg_e = dnd_gen.clone();
                    let st_d = state_p.clone();
                    let win_d = win_c.clone();
                    let wp_d = wp_c.clone();
                    let btn_dw = btn.downgrade();
                    let gkey_d = format!("unp:{gk}");
                    let gk_d = gk.clone();
                    let aname_d = app_label.clone();
                    let aicon_d = icon_name.clone();
                    dnd_motion.connect_enter(move |_, _, _| {
                        let g = dg_e.get().wrapping_add(1);
                        dg_e.set(g);
                        let Some(b) = btn_dw.upgrade() else {
                            return;
                        };
                        let live_wins: Vec<OpenWindow> = st_d
                            .borrow()
                            .open_windows
                            .iter()
                            .filter(|ow| {
                                let k = if !ow.app_id.is_empty() {
                                    ow.app_id.to_lowercase()
                                } else {
                                    ow.id.clone()
                                };
                                k == gk_d
                            })
                            .cloned()
                            .collect();
                        if live_wins.len() == 1 {
                            let wid = live_wins[0].id.clone();
                            let dg2 = dg_e.clone();
                            let st2 = st_d.clone();
                            let wp2 = wp_d.clone();
                            glib::timeout_add_local_once(Duration::from_millis(320), move || {
                                if dg2.get() == g {
                                    wp2.hide_now();
                                    st2.borrow().window_tracker.activate(&wid);
                                }
                            });
                        } else if live_wins.len() > 1 {
                            let (ax, ay) = compute_dock_anchor_center(&st_d, &win_d, &b);
                            wp_d.show_for_dnd(
                                gkey_d.clone(),
                                aname_d.clone(),
                                aicon_d.clone(),
                                live_wins,
                                ax,
                                ay,
                            );
                        }
                    });
                    let dg_l = dnd_gen;
                    let wp_dl = wp_c.clone();
                    dnd_motion.connect_leave(move |_| {
                        dg_l.set(dg_l.get().wrapping_add(1));
                        wp_dl.schedule_hide();
                    });
                    btn.add_controller(dnd_motion);
                }

                // Left click: focus / cycle / minimize
                {
                    let st_c = state_p.clone();
                    let g_wins = group_wins.clone();
                    let menu_h = menu_c.clone();
                    let wp_h = wp_c.clone();
                    btn.connect_clicked(move |_| {
                        menu_h.hide();
                        wp_h.hide_now();
                        if g_wins.len() == 1 {
                            st_c.borrow().window_tracker.toggle_or_activate(&g_wins[0].id);
                        } else {
                            let next_idx = g_wins
                                .iter()
                                .position(|gw| gw.active && !gw.minimized)
                                .map(|i| (i + 1) % g_wins.len())
                                .unwrap_or(0);
                            st_c.borrow().window_tracker.activate(&g_wins[next_idx].id);
                        }
                    });
                }

                // Middle click: close first/active window
                {
                    let mid = gtk4::GestureClick::new();
                    mid.set_button(2);
                    let st_m = state_p.clone();
                    let wid = w.id.clone();
                    let wp_m = wp_c.clone();
                    mid.connect_pressed(move |g, _, _, _| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        wp_m.hide_now();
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
                    let wp_r = wp_c.clone();
                    let win_r = win_c.clone();
                    let btn_w = btn.downgrade();
                    let w_r = w.clone();
                    let g_all = group_wins.clone();
                    let icon_r = icon_name.clone();
                    let matched_r = matched_app.clone();
                    rc.connect_pressed(move |g, _, _, _| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        wp_r.hide_now();
                        let Some(b) = btn_w.upgrade() else {
                            return;
                        };
                        let (sx, sy) = compute_dock_anchor(&st_r, &win_r, &b);
                        let mut entries = Vec::new();

                        let header_title = matched_r
                            .as_ref()
                            .map(|a| a.name.clone())
                            .unwrap_or_else(|| label.clone());
                        let header_sub = if g_all.len() > 1 {
                            Some(format!("{} ventanas abiertas", g_all.len()))
                        } else if w_r.title != header_title && !w_r.title.is_empty() {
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
                            entries.extend(recent_files(&app_entry));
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
                            let wids: Vec<String> = g_all.iter().map(|gw| gw.id.clone()).collect();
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

                strip_c.append(&btn);
            }
            sync_m();
        })
    };

    apply_layout();
    rebuild_tasks();

    follow_visibility(&win, app, &state);

    // Register reactive callbacks
    {
        let glass_c = glass.clone();
        let win_c = win.clone();
        let state_c = state.clone();
        let update_glass_radius = {
            let g = glass_c.clone();
            let st = state_c.clone();
            Rc::new(move || {
                let s = st.borrow();
                let is_flat = s.config.dock_width >= (s.screen_w as i32 - 8)
                    && s.config.dock_margin_bottom == 0;
                g.set_radius(if is_flat { 0.0 } else { -1.0 });
                g.sync_style();
            })
        };
        let on_vis = {
            let ub = update_glass_radius.clone();
            Rc::new(move || {
                let dark = state_c.borrow().config.dark;
                if dark {
                    win_c.remove_css_class("light-glass-text");
                } else {
                    win_c.add_css_class("light-glass-text");
                }
                ub();
            })
        };
        on_vis();
        let mut st = state.borrow_mut();
        st.on_change.push(on_vis);
        st.on_pins_change.push(rebuild_tasks.clone());
        st.on_marks_change.push(sync_marks);
        let on_wins: Rc<dyn Fn()> = {
            let rt = rebuild_tasks.clone();
            let sd = sync_show_desk_style;
            Rc::new(move || {
                rt();
                sd();
            })
        };
        st.on_windows_change.push(on_wins);
        let apply_and_rebuild: Rc<dyn Fn()> = {
            let al = apply_layout.clone();
            let rtr = rebuild_tray.clone();
            let rt = rebuild_tasks.clone();
            let ub = update_glass_radius;
            Rc::new(move || {
                al();
                rtr();
                rt();
                ub();
            })
        };
        st.on_layout_change.push(apply_and_rebuild);

        // Live monitor switching without restarting!
        let win_m = win.clone();
        let glass_m = glass.clone();
        st.on_monitor_change.push(Rc::new(move |mon| {
            if gtk4_layer_shell::is_supported() {
                win_m.set_visible(false);
                win_m.set_monitor(Some(mon));
                win_m.present();
                glass_m.sync_style();
            }
        }));

        // Elevate taskbar to Layer::Overlay above fullscreen programs whenever Launcher, QuickPanel, or Clipboard is open!
        let win_ov = win.clone();
        st.on_dock_overlay_change.push(Rc::new(move |elevate| {
            if gtk4_layer_shell::is_supported() {
                win_ov.set_layer(if elevate { Layer::Overlay } else { Layer::Top });
            }
        }));
    }

    {
        let preview = win_preview.clone();
        crate::hints::watch(app, &state, &win, move || preview.is_visible());
    }

    win
}

/// Exact horizontal center of a dock button + Y coordinate directly above the taskbar
/// (used for centered hover window previews!).
fn compute_dock_anchor_center(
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
    let sx = dock_left + btn_x;
    let sy = sh - mb - dock_h - 6;
    (sx, sy)
}

fn compute_dock_anchor(
    state: &SharedState,
    win: &gtk4::ApplicationWindow,
    btn: &impl IsA<gtk4::Widget>,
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

/// Puts the plugins that ask for it on the taskbar, and brings up to date what they say.
fn show_plugins(row: &gtk4::Box, tools: &Tools, menu: &GlassContextMenu, state: &SharedState, win: &gtk4::ApplicationWindow) {
    let turn = Rc::new(Cell::new(0u32));
    let sync = {
        let (row, t, menu, state, win) = (row.clone(), tools.clone(), menu.clone(), state.clone(), win.clone());
        let shown = RefCell::new(Vec::new());
        move || {
            let plugins: Vec<_> = t.plugins().into_iter().filter(|p| p.bar).collect();
            row.set_visible(!plugins.is_empty());
            if *shown.borrow() == plugins {
                return;
            }
            // The readings of the previous ones stop
            let mine = turn.get().wrapping_add(1);
            turn.set(mine);
            while let Some(c) = row.first_child() {
                row.remove(&c);
            }
            for plugin in &plugins {
                let b = gtk4::Button::new();
                b.add_css_class("dock-btn");
                b.set_tooltip_text(Some(&plugin.name));
                let inside = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
                inside.append(&make_app_icon(&plugin.icon, 17));
                let text = gtk4::Label::new(None);
                text.add_css_class("sys-bat-pct");
                text.set_visible(false);
                inside.append(&text);
                b.set_child(Some(&inside));
                {
                    let p = plugin.clone();
                    b.connect_clicked(move |_| p.click());
                }
                if !plugin.menu.is_empty() {
                    let right = gtk4::GestureClick::new();
                    right.set_button(3);
                    let (p, menu, state, win, button) = (plugin.clone(), menu.clone(), state.clone(), win.clone(), b.downgrade());
                    right.connect_pressed(move |g, _, _, _| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        let Some(b) = button.upgrade() else {
                            return;
                        };
                        let mut entries = vec![
                            ContextMenuEntry::Header { icon: p.icon.clone(), title: p.name.clone(), subtitle: None },
                            ContextMenuEntry::Separator,
                        ];
                        for o in &p.menu {
                            let line = o.run.clone();
                            entries.push(item(&o.icon, &o.name, move || tools::run_line(&line)));
                        }
                        let (x, y) = compute_dock_anchor(&state, &win, &b);
                        menu.show_at(x, y, true, entries);
                    });
                    b.add_controller(right);
                }
                row.append(&b);
                if !plugin.text.is_empty() {
                    let (p, text, turn) = (plugin.clone(), text.downgrade(), turn.clone());
                    glib::spawn_future_local(async move {
                        while turn.get() == mine {
                            let said = p.read().await;
                            let Some(label) = text.upgrade() else {
                                return;
                            };
                            label.set_visible(said.is_some());
                            label.set_text(&said.unwrap_or_default());
                            drop(label);
                            glib::timeout_future_seconds(p.every).await;
                        }
                    });
                }
            }
            shown.replace(plugins);
        }
    };
    sync();
    tools.connect_changed(sync);
}

/// Hides the taskbar until the pointer touches the edge of the screen, or lets the windows cover it,
/// as the user prefers.
fn follow_visibility(win: &gtk4::ApplicationWindow, app: &gtk4::Application, state: &SharedState) {
    if !gtk4_layer_shell::is_supported() {
        return;
    }
    // A thin strip on the edge that waits for the pointer. Below the full screen windows: a game should
    // not bring the taskbar out
    let edge = gtk4::Window::builder().application(app).title("MiauShell Borde").decorated(false).build();
    edge.add_css_class("transparent-window");
    edge.init_layer_shell();
    edge.set_monitor(win.monitor().as_ref());
    edge.set_namespace(Some("miau-edge"));
    edge.set_layer(Layer::Top);
    for side in [Edge::Bottom, Edge::Left, Edge::Right] {
        edge.set_anchor(side, true);
    }
    edge.set_exclusive_zone(-1);
    edge.set_keyboard_mode(KeyboardMode::None);
    let strip = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    strip.set_size_request(-1, 3);
    strip.add_css_class("launcher-click-catcher");
    edge.set_child(Some(&strip));

    let over = Rc::new(Cell::new(false));
    let turn = Rc::new(Cell::new(0u32));
    let hide_later: Rc<dyn Fn()> = {
        let (win, state, over, turn) = (win.clone(), state.clone(), over.clone(), turn.clone());
        Rc::new(move || {
            let mine = turn.get().wrapping_add(1);
            turn.set(mine);
            let (win, state, over, turn) = (win.clone(), state.clone(), over.clone(), turn.clone());
            glib::timeout_add_local(Duration::from_millis(700), move || {
                let hidden = state.borrow().config.dock_visibility == DockVisibility::Hidden;
                if turn.get() != mine || !hidden {
                    return glib::ControlFlow::Break;
                }
                // Panels and menus come out of it: it stays as long as they do
                let panels = |w: &gtk4::Window| {
                    let passing = matches!(w.title().as_deref(), Some("MiauShell OSD" | "MiauShell Notification"));
                    w.is_visible() && w.is_layer_window() && w.layer() == Layer::Overlay && !passing
                };
                let busy = over.get() || win.application().is_some_and(|a| a.windows().iter().any(panels));
                if busy {
                    return glib::ControlFlow::Continue;
                }
                win.set_opacity(0.0);
                win.set_visible(false);
                glib::ControlFlow::Break
            });
        })
    };
    {
        // The pointer goes from the strip to the taskbar, and may stay in the strip
        let (win, o) = (win.clone(), over.clone());
        let pointer = gtk4::EventControllerMotion::new();
        pointer.connect_enter(move |_, _, _| {
            o.set(true);
            win.set_opacity(1.0);
            win.set_visible(true);
        });
        let (o, hide_later) = (over.clone(), hide_later.clone());
        pointer.connect_leave(move |_| {
            o.set(false);
            hide_later();
        });
        edge.add_controller(pointer);
    }
    {
        let pointer = gtk4::EventControllerMotion::new();
        let o = over.clone();
        pointer.connect_enter(move |_, _, _| o.set(true));
        let hide_later = hide_later.clone();
        pointer.connect_leave(move |_| {
            over.set(false);
            hide_later();
        });
        win.add_controller(pointer);
    }
    let last = Rc::new(Cell::new(None));
    let apply: Rc<dyn Fn()> = {
        let (win, edge, state, last) = (win.clone(), edge.clone(), state.clone(), last.clone());
        Rc::new(move || {
            if state.borrow().tv_in_front {
                return;
            }
            let how = state.borrow().config.dock_visibility;
            if last.replace(Some(how)) == Some(how) {
                return;
            }
            match how {
                DockVisibility::Always => win.auto_exclusive_zone_enable(),
                _ => win.set_exclusive_zone(0),
            }
            edge.set_visible(how == DockVisibility::Hidden);
            win.set_opacity(1.0);
            win.set_visible(true);
            if how == DockVisibility::Hidden {
                hide_later();
            }
        })
    };
    apply();
    {
        let (win, edge, apply) = (win.clone(), edge.clone(), apply.clone());
        let (before, st) = (Cell::new(false), state.clone());
        let follow = Rc::new(move || {
            let (tv, raised) = (st.borrow().tv_in_front, st.borrow().dock_is_raised());
            let usual = if tv { Layer::Bottom } else { Layer::Top };
            // Not hidden: KWin would give the keyboard to the desktop
            edge.set_layer(usual);
            win.set_layer(if raised { Layer::Overlay } else { usual });
            if before.replace(tv) == tv {
                return;
            }
            // Its room is for the game too
            if tv {
                win.set_exclusive_zone(0);
            } else {
                last.set(None);
                apply();
            }
        });
        state.borrow_mut().on_dock_away_change.push(follow);
    }
    let mut st = state.borrow_mut();
    st.on_layout_change.push(apply);
    st.on_monitor_change.push(Rc::new(move |mon| {
        let shown = edge.is_visible();
        edge.set_visible(false);
        edge.set_monitor(Some(mon));
        edge.set_visible(shown);
    }));
}

/// Counter and progress over the icon of an application.
struct MarkView {
    count: gtk4::Label,
    progress: gtk4::ProgressBar,
}

impl MarkView {
    fn show(&self, mark: Option<&crate::jobs::TaskMark>) {
        let count = mark.and_then(|m| m.count());
        self.count.set_visible(count.is_some());
        if let Some(n) = count {
            self.count.set_text(&if n > 99 { "99+".into() } else { n.to_string() });
        }
        let progress = mark.and_then(|m| m.progress());
        self.progress.set_visible(progress.is_some());
        if let Some(p) = progress {
            self.progress.set_fraction(p as f64 / 100.0);
        }
    }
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
) -> (gtk4::Button, MarkView) {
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

    let icon = gtk4::Overlay::new();
    icon.set_child(Some(&make_app_icon(icon_name, icon_sz)));
    let count = gtk4::Label::new(None);
    count.add_css_class("task-count");
    count.set_halign(gtk4::Align::End);
    count.set_valign(gtk4::Align::Start);
    let progress = gtk4::ProgressBar::new();
    progress.add_css_class("task-progress");
    progress.set_valign(gtk4::Align::End);
    let mark = MarkView { count, progress };
    mark.show(None);
    icon.add_overlay(&mark.progress);
    icon.add_overlay(&mark.count);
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
    (btn, mark)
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

/// Optional, fully customizable Liquid Glass taskbar for any secondary monitor!
/// Respects `config.secondary_dock` live (can show only clock, apps, widgets, tray, launcher, etc.,
/// or hide completely so the secondary monitor shows ONLY its independent wallpaper).
#[allow(clippy::too_many_arguments)]
pub fn build_secondary_taskbar(
    app: &gtk4::Application,
    state: SharedState,
    monitor: &gdk::Monitor,
    connector: String,
    tray_mgr: TrayManager,
    ctx_menu: GlassContextMenu,
    on_toggle_launcher: Rc<dyn Fn()>,
    on_open_widgets: Rc<dyn Fn()>,
    on_open_settings: Rc<dyn Fn()>,
) -> gtk4::ApplicationWindow {
    let geom = monitor.geometry();
    let mon_w = geom.width().max(640) as u32;
    let mon_h = geom.height().max(480) as u32;

    let win = gtk4::ApplicationWindow::builder()
        .application(app)
        .title(&format!("MiauShell Taskbar ({connector})"))
        .decorated(false)
        .resizable(false)
        .build();
    win.set_hide_on_close(true);
    win.add_css_class("transparent-window");

    if gtk4_layer_shell::is_supported() {
        win.init_layer_shell();
        win.set_monitor(Some(monitor));
        win.set_namespace(Some("dock"));
        win.set_layer(Layer::Top);
        win.set_anchor(Edge::Bottom, true);
        let mb = state.borrow().config.dock_margin_bottom;
        win.set_margin(Edge::Bottom, mb);
        win.set_keyboard_mode(KeyboardMode::None);
        // Start with 0 exclusive zone so a disabled secondary dock NEVER reserves bottom space!
        win.set_exclusive_zone(0);
    }

    let glass = {
        let st_fb = state.clone();
        GlassPanel::new(
            state.clone(),
            GlassPanelOptions::dock(-1.0),
            Some(Rc::new(move |w, h| {
                let mb = st_fb.borrow().config.dock_margin_bottom as f32;
                (
                    ((mon_w as f32) - w as f32) * 0.5,
                    (mon_h as f32) - h as f32 - mb,
                )
            })),
        )
    };

    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bar.add_css_class("dock-bar");
    bar.set_valign(gtk4::Align::Center);

    // 1. Optional Launcher button
    let apps_btn = gtk4::Button::new();
    apps_btn.add_css_class("dock-btn");
    apps_btn.add_css_class("dock-cap-btn");
    apps_btn.set_valign(gtk4::Align::Center);
    apps_btn.set_tooltip_text(Some("Abrir aplicaciones"));
    {
        let cb = on_toggle_launcher.clone();
        let m = ctx_menu.clone();
        apps_btn.connect_clicked(move |_| {
            m.hide();
            cb();
        });
    }
    bar.append(&apps_btn);

    let sep1 = gtk4::Separator::new(gtk4::Orientation::Vertical);
    sep1.add_css_class("dock-sep");
    bar.append(&sep1);

    // 2. Optional Pinned / Open windows strip
    let tasks_strip = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    tasks_strip.set_valign(gtk4::Align::Center);
    let tasks_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::External)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_width(true)
        .propagate_natural_height(true)
        .child(&tasks_strip)
        .build();
    tasks_scroll.add_css_class("dock-scroll");
    bar.append(&tasks_scroll);

    let sep2 = gtk4::Separator::new(gtk4::Orientation::Vertical);
    sep2.add_css_class("dock-sep");
    bar.append(&sep2);

    // 3. Optional Tray (reuses single shared `tray_mgr` -> 0 duplicate D-Bus calls!)
    let tray_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    tray_box.add_css_class("tray-box");
    tray_box.set_valign(gtk4::Align::Center);
    bar.append(&tray_box);

    // 4. Optional Widgets button
    let widgets_btn = gtk4::Button::new();
    widgets_btn.add_css_class("dock-btn");
    widgets_btn.set_tooltip_text(Some("Widgets"));
    {
        let cb = on_open_widgets.clone();
        let m = ctx_menu.clone();
        widgets_btn.connect_clicked(move |_| {
            m.hide();
            cb();
        });
    }
    bar.append(&widgets_btn);

    // 5. Optional Clock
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

    {
        let tl = time_lbl.downgrade();
        let dl = date_lbl.downgrade();
        let ww = win.downgrade();
        let tick = move || -> bool {
            let (Some(w), Some(t), Some(d)) = (ww.upgrade(), tl.upgrade(), dl.upgrade()) else {
                return false;
            };
            if !w.is_visible() {
                return true;
            }
            let now = Local::now();
            t.set_text(&now.format("%H:%M").to_string());
            d.set_text(&now.format("%d/%m").to_string());
            true
        };
        let now = Local::now();
        time_lbl.set_text(&now.format("%H:%M").to_string());
        date_lbl.set_text(&now.format("%d/%m").to_string());
        glib::timeout_add_seconds_local(1, move || {
            if tick() {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }

    // 6. Optional Settings button
    let settings_btn = gtk4::Button::new();
    settings_btn.add_css_class("dock-btn");
    settings_btn.add_css_class("dock-cap-btn");
    settings_btn.set_valign(gtk4::Align::Center);
    settings_btn.set_tooltip_text(Some("Configuración"));
    {
        let cb = on_open_settings.clone();
        let m = ctx_menu.clone();
        settings_btn.connect_clicked(move |_| {
            m.hide();
            cb();
        });
    }
    bar.append(&settings_btn);

    glass.set_content(&bar);
    win.set_child(Some(&glass.overlay));

    let rebuild_all: Rc<dyn Fn()> = {
        let st_r = state.clone();
        let win_r = win.clone();
        let bar_r = bar.clone();
        let sc_r = tasks_scroll.clone();
        let strip_r = tasks_strip.clone();
        let apps_r = apps_btn.clone();
        let sep1_r = sep1.clone();
        let sep2_r = sep2.clone();
        let tray_r = tray_box.clone();
        let tm_r = tray_mgr.clone();
        let wid_r = widgets_btn.clone();
        let clk_r = clock_box.clone();
        let set_r = settings_btn.clone();
        let glass_r = glass.clone();
        let menu_r = ctx_menu.clone();
        let conn_r = connector.clone();
        Rc::new(move || {
            let (tv, away) = (st_r.borrow().tv_in_front, st_r.borrow().dock_is_away());
            let (is_primary, sec, icon_sz, pad, mb, dark, pinned_ids, open_wins, show_titles) = {
                let st = st_r.borrow();
                (
                    st.primary_connector.as_deref() == Some(conn_r.as_str()),
                    st.config.secondary_dock.clone(),
                    st.config.dock_icon_size.clamp(18, 56),
                    st.config.dock_padding.clamp(2, 18),
                    st.config.dock_margin_bottom.clamp(0, 48),
                    st.config.dark,
                    st.config.pinned_apps.clone(),
                    st.open_windows.clone(),
                    st.config.show_window_titles,
                )
            };

            let any_content = sec.show_launcher
                || sec.show_pinned
                || sec.show_open_windows
                || sec.show_tray
                || sec.show_widgets
                || sec.show_clock
                || sec.show_settings;
            let show_win = sec.enabled
                && !is_primary
                && any_content
                && crate::state::connector_is_live(&conn_r);
            if !show_win {
                if gtk4_layer_shell::is_supported() {
                    win_r.set_exclusive_zone(0);
                }
                win_r.set_visible(false);
                glass_r.clear_cache();
                while let Some(c) = strip_r.first_child() {
                    strip_r.remove(&c);
                }
                while let Some(c) = tray_r.first_child() {
                    tray_r.remove(&c);
                }
                return;
            }
            if gtk4_layer_shell::is_supported() {
                win_r.set_layer(if away { Layer::Bottom } else { Layer::Top });
                if tv {
                    win_r.set_exclusive_zone(0);
                } else {
                    win_r.auto_exclusive_zone_enable();
                }
            }
            if !win_r.is_visible() {
                win_r.present();
            }

            if dark {
                win_r.remove_css_class("light-glass-text");
            } else {
                win_r.add_css_class("light-glass-text");
            }
            glass_r.sync_style();

            if gtk4_layer_shell::is_supported() {
                win_r.set_margin(Edge::Bottom, mb);
            }
            bar_r.set_margin_top(pad.max(4));
            bar_r.set_margin_bottom(pad.max(4));
            bar_r.set_margin_start((pad + 10).max(14));
            bar_r.set_margin_end((pad + 10).max(14));

            let sys_sz = (icon_sz - 6).clamp(16, 32);
            let cap_sz = (sys_sz + 12).max(28);
            apps_r.set_size_request(cap_sz, cap_sz);
            set_r.set_size_request(cap_sz, cap_sz);
            apps_r.set_child(Some(&make_first_available_icon(
                &["start-here-kde-plasma", "start-here-kde", "view-app-grid-symbolic"],
                sys_sz,
            )));
            wid_r.set_child(Some(&make_first_available_icon(
                &["plasma", "preferences-desktop-plasma", "view-grid-symbolic"],
                sys_sz,
            )));
            set_r.set_child(Some(&make_first_available_icon(
                &["configure", "preferences-system", "emblem-system-symbolic"],
                sys_sz,
            )));

            apps_r.set_visible(sec.show_launcher);
            wid_r.set_visible(sec.show_widgets);
            clk_r.set_visible(sec.show_clock);
            set_r.set_visible(sec.show_settings);

            // Rebuild tasks strip (pinned and/or open windows)
            while let Some(c) = strip_r.first_child() {
                strip_r.remove(&c);
            }
            let mut matched_wids: HashSet<String> = HashSet::new();
            let mut task_count = 0usize;

            if sec.show_pinned {
                for pin_id in &pinned_ids {
                    let Some(app_entry) = st_r.borrow().app_by_id(pin_id).cloned() else {
                        continue;
                    };
                    let matching: Vec<OpenWindow> = open_wins
                        .iter()
                        .filter(|w| window_matches_desktop_app(w, &app_entry))
                        .cloned()
                        .collect();
                    for m in &matching {
                        matched_wids.insert(m.id.clone());
                    }
                    let is_run = !matching.is_empty();
                    let is_act = matching.iter().any(|w| w.active && !w.minimized);
                    let is_min = is_run && matching.iter().all(|w| w.minimized);
                    let (btn, _) = make_task_button(
                        &app_entry.icon,
                        &app_entry.name,
                        icon_sz,
                        is_run,
                        is_act,
                        is_min,
                        matching.len(),
                        show_titles && is_run,
                    );
                    btn.set_tooltip_text(Some(&app_entry.name));
                    let st_c = st_r.clone();
                    let wid = matching.first().map(|w| w.id.clone());
                    let ae = app_entry.clone();
                    btn.connect_clicked(move |_| {
                        if let Some(id) = &wid {
                            st_c.borrow().window_tracker.toggle_or_activate(id);
                        } else {
                            ae.launch();
                        }
                    });
                    strip_r.append(&btn);
                    task_count += 1;
                }
            }

            if sec.show_open_windows {
                for w in &open_wins {
                    if matched_wids.contains(&w.id) {
                        continue;
                    }
                    let icon = {
                        let st = st_r.borrow();
                        if let Some(a) = st.find_app_for_window(&w.app_id) {
                            a.icon.clone()
                        } else if !w.icon_name.is_empty() {
                            w.icon_name.clone()
                        } else {
                            w.app_id.clone()
                        }
                    };
                    let lbl = if !w.title.is_empty() { w.title.clone() } else { w.app_id.clone() };
                    let (btn, _) = make_task_button(
                        &icon,
                        &lbl,
                        icon_sz,
                        true,
                        w.active && !w.minimized,
                        w.minimized,
                        1,
                        show_titles,
                    );
                    btn.set_tooltip_text(Some(&lbl));
                    let st_c = st_r.clone();
                    let wid = w.id.clone();
                    btn.connect_clicked(move |_| {
                        st_c.borrow().window_tracker.toggle_or_activate(&wid);
                    });
                    strip_r.append(&btn);
                    task_count += 1;
                }
            }

            let show_tasks = (sec.show_pinned || sec.show_open_windows) && task_count > 0;
            sc_r.set_visible(show_tasks);
            sc_r.set_max_content_width(((mon_w as i32) - 240).max(200));

            // Rebuild optional tray
            while let Some(c) = tray_r.first_child() {
                tray_r.remove(&c);
            }
            let mut has_tray = false;
            if sec.show_tray {
                let items = tm_r.items();
                has_tray = !items.is_empty();
                let tsz = (icon_sz - 10).clamp(16, 22);
                for item in items {
                    let b = gtk4::Button::new();
                    b.add_css_class("tray-btn");
                    b.set_tooltip_text(Some(&item.tooltip));
                    b.set_child(Some(&make_tray_icon_widget(&item, tsz)));
                    let tm_l = tm_r.clone();
                    let it_l = item.clone();
                    let mn_l = menu_r.clone();
                    b.connect_clicked(move |_| {
                        tm_l.activate(&it_l, (mon_w / 2) as i32, (mon_h - 60) as i32, &mn_l);
                    });
                    tray_r.append(&b);
                }
            }
            tray_r.set_visible(has_tray);

            let right_any = has_tray || sec.show_widgets || sec.show_clock || sec.show_settings;
            sep1_r.set_visible(sec.show_launcher && (show_tasks || right_any));
            sep2_r.set_visible(show_tasks && right_any);
            glass_r.queue_draw();
        })
    };

    rebuild_all();
    {
        let mut st = state.borrow_mut();
        st.on_change.push(rebuild_all.clone());
        st.on_pins_change.push(rebuild_all.clone());
        st.on_windows_change.push(rebuild_all.clone());
        st.on_layout_change.push(rebuild_all.clone());
        st.on_dock_away_change.push(rebuild_all.clone());
        st.on_secondary_change.push(rebuild_all.clone());
    }
    {
        let rb = rebuild_all;
        tray_mgr.connect_changed(move || rb());
    }

    crate::hints::watch(app, &state, &win, || false);

    win
}
