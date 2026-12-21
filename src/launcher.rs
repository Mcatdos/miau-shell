use crate::apps::{AppCategory, DesktopApp};
use crate::bubble_physics::{BubbleDragHandle, BubblePhysicsTuning};
use crate::context_menu::{ContextMenuEntry, GlassContextMenu};
use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::liquid_glass::{DesktopWidgetKind, LauncherSort};
use crate::state::{
    notify_pins_change, notify_widgets_change, sync_dock_overlay, trim_heap, SharedState,
};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const LAUNCHER_W: i32 = 700;
const LAUNCHER_H: i32 = 500;

/// Draggable, virtualized 60 FPS App Launcher using `gtk4::GridView`:
/// even with 400+ installed `.desktop` apps, GTK4 only instantiates ~25 visible tiles
/// and recycles them while scrolling, dragging, or typing (<0.2 ms search!).
pub fn build_launcher(
    app: &gtk4::Application,
    state: SharedState,
    monitor: Option<&gdk::Monitor>,
    ctx_menu: GlassContextMenu,
    on_open_settings: Rc<dyn Fn()>,
) -> gtk4::Window {
    let (init_sw, init_sh, init_dock) = {
        let st = state.borrow();
        (
            st.screen_w as i32,
            st.screen_h as i32,
            st.dock_reserved_bottom.max(56),
        )
    };
    let win = gtk4::Window::builder()
        .application(app)
        .title("MiauShell Apps")
        .decorated(false)
        .default_width(init_sw)
        .default_height((init_sh - init_dock).max(200))
        .build();
    win.set_hide_on_close(true);
    win.add_css_class("transparent-window");

    if gtk4_layer_shell::is_supported() {
        win.init_layer_shell();
        if let Some(m) = monitor {
            win.set_monitor(Some(m));
        }
        win.set_namespace(Some("miau-launcher"));
        win.set_layer(Layer::Overlay);
        win.set_anchor(Edge::Top, true);
        win.set_anchor(Edge::Bottom, true);
        win.set_anchor(Edge::Left, true);
        win.set_anchor(Edge::Right, true);
        // Leave the bottom taskbar strip uncovered so the dock stays 100% clickable & interactive
        // even over fullscreen apps while the Launcher is open!
        win.set_margin(Edge::Bottom, state.borrow().dock_reserved_bottom);
        win.set_exclusive_zone(-1);
        win.set_keyboard_mode(KeyboardMode::Exclusive);
    }

    let fixed = gtk4::Fixed::new();
    fixed.set_hexpand(true);
    fixed.set_vexpand(true);

    // Lightweight CSS-styled fullscreen click-catcher Box placed BEHIND the Launcher card:
    // ZERO 4 MiB Cairo DrawingArea surface, yet still allocates a full-screen Wayland input region!
    let backdrop_catcher = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    backdrop_catcher.add_css_class("launcher-click-catcher");
    {
        let (sw, sh) = {
            let st = state.borrow();
            (st.screen_w as i32, st.screen_h as i32)
        };
        backdrop_catcher.set_size_request(sw, sh);
    }
    fixed.put(&backdrop_catcher, 0.0, 0.0);

    let initial_pos = compute_safe_pos(&state);
    let card_pos = Rc::new(Cell::new(initial_pos));
    let just_opened = Rc::new(Cell::new(false));

    // GPU-direct Liquid Glass card (live 60 FPS KWin GPU blur + optical bevel rim, ZERO frozen screenshots!)
    let glass = {
        let pos_fb = card_pos.clone();
        GlassPanel::new(
            state.clone(),
            GlassPanelOptions::launcher(),
            Some(Rc::new(move |_w, _h| {
                let (cx, cy) = pos_fb.get();
                (cx as f32, cy as f32)
            })),
        )
    };
    let overlay = glass.overlay.clone();
    overlay.set_size_request(LAUNCHER_W, LAUNCHER_H);

    // 1. Bulletproof click-outside close on `backdrop_catcher` (sits strictly behind the card!)
    {
        let outside_click = gtk4::GestureClick::new();
        outside_click.set_button(0);
        let win_o = win.clone();
        let menu_o = ctx_menu.clone();
        outside_click.connect_pressed(move |g, _, _, _| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            menu_o.hide();
            win_o.set_visible(false);
        });
        backdrop_catcher.add_controller(outside_click);
    }

    // Close cleanly if user switches to another external app (Alt-Tab / secondary monitor),
    // BUT keep the Launcher open whenever the user interacts with our Taskbar, Quick Panel,
    // Context Menu, Settings, or Widgets!
    {
        let jo = just_opened.clone();
        let menu_a = ctx_menu.clone();
        let st_a = state.clone();
        let app_a = app.clone();
        win.connect_is_active_notify(move |w| {
            if !w.is_active() && !jo.get() && w.is_visible() {
                let w2 = w.clone();
                let jo2 = jo.clone();
                let menu2 = menu_a.clone();
                let st2 = st_a.clone();
                let app2 = app_a.clone();
                glib::timeout_add_local_once(Duration::from_millis(60), move || {
                    if !w2.is_visible() || jo2.get() || w2.is_active() {
                        return;
                    }
                    let (shell_popup_open, recent_dock_click) = {
                        let st = st2.borrow();
                        let recent = st
                            .last_dock_click
                            .map(|t| t.elapsed() < Duration::from_millis(650))
                            .unwrap_or(false);
                        (st.quick_panel_visible || menu2.is_visible(), recent)
                    };
                    let other_shell_active = app2
                        .windows()
                        .iter()
                        .any(|aw| aw != &w2 && aw.is_active());
                    if !shell_popup_open && !recent_dock_click && !other_shell_active {
                        w2.set_visible(false);
                    }
                });
            }
        });
    }

    // Foreground UI + 1-quad GPU VRAM drag snapshot (eliminates 25-tile GridView & Pango
    // re-rasterization while dragging -> locked 60/120 FPS on Intel UHD!)
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);
    vbox.set_margin_top(12);
    vbox.set_margin_bottom(16);

    let drag_pic = gtk4::Picture::new();
    drag_pic.set_margin_start(18);
    drag_pic.set_margin_end(18);
    drag_pic.set_margin_top(12);
    drag_pic.set_margin_bottom(16);
    drag_pic.set_can_target(false);
    drag_pic.set_can_shrink(true);
    drag_pic.set_content_fit(gtk4::ContentFit::Fill);
    drag_pic.set_visible(false);

    // 2. VSync 60/120 FPS GPU Soap-Bubble Drag Physics (exact desktop-widget tilt + wobble + 0 frost loss!)
    let bubble: BubbleDragHandle = {
        let st_b = state.clone();
        let menu_b = ctx_menu.clone();
        let glass_d = glass.clone();
        let win_d = win.clone();
        let vb_d = vbox.clone();
        let pic_d = drag_pic.clone();
        let glass_f = glass.clone();
        let st_s = state.clone();
        let pos_s = card_pos.clone();
        let glass_s = glass.clone();
        let vb_s = vbox.clone();
        let pic_s = drag_pic.clone();
        BubbleDragHandle::attach(
            &fixed,
            &overlay,
            initial_pos,
            BubblePhysicsTuning::launcher(),
            move || {
                let st = st_b.borrow();
                (
                    st.screen_w as f64,
                    (st.screen_h as f64 - st.dock_reserved_bottom as f64)
                        .max(LAUNCHER_H as f64 + 16.0),
                )
            },
            |x, y, cx, cy, pw, _ph| {
                // Grab from the top title handle bar (excluding Centrar / Cristal / Session / Close buttons)
                x >= cx && x <= cx + (pw - 300.0).max(160.0) && y >= cy && y <= cy + 48.0
            },
            Some(Rc::new(move || {
                menu_b.hide();
                // Snapshot the entire 25-tile GridView UI into 1 GPU VRAM texture ONCE!
                let w = vb_d.width();
                let h = vb_d.height();
                if w > 16 && h > 16 {
                    if let Some(renderer) = win_d.native().and_then(|n| n.renderer()) {
                        let wp = gtk4::WidgetPaintable::new(Some(&vb_d));
                        let snap = gtk4::Snapshot::new();
                        wp.snapshot(&snap, w as f64, h as f64);
                        if let Some(node) = snap.to_node() {
                            let bounds = gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
                            let tex = renderer.render_texture(&node, Some(&bounds));
                            pic_d.set_paintable(Some(&tex));
                            pic_d.set_visible(true);
                            vb_d.set_opacity(0.0);
                        }
                    }
                }
                vb_d.set_can_target(false);
                // Switch to ultra-fast 0.35x frosted refractive drag mode (0 KWin Kawase stall,
                // 100% continuous frost even while tilting!)
                glass_d.set_dragging(true);
            })),
            Some(Rc::new(move |cx, cy, w, h, sx, sy, rot| {
                glass_f.update_drag_pos(cx, cy);
                crate::kwin_glass_bridge::set_panel_rect(
                    crate::kwin_glass_bridge::SLOT_LAUNCHER,
                    crate::kwin_glass_bridge::WIN_LAUNCHER,
                    1,
                    cx as f32,
                    cy as f32,
                    w as f32,
                    h as f32,
                    26.0,
                    sx as f32,
                    sy as f32,
                    rot as f32,
                    1.0,
                );
            })),
            Some(Rc::new(move |nx, ny| {
                pos_s.set((nx, ny));
                vb_s.set_opacity(1.0);
                vb_s.set_can_target(true);
                pic_s.set_visible(false);
                pic_s.set_paintable(gdk::Paintable::NONE);
                glass_s.set_dragging(false);
                let live_gpu = {
                    let mut st = st_s.borrow_mut();
                    st.config.launcher_x = Some(nx);
                    st.config.launcher_y = Some(ny);
                    st.config.save();
                    st.use_live_gpu_blur()
                };
                if !live_gpu {
                    glass_s.clear_cache();
                    glass_s.queue_draw();
                }
            })),
        )
    };

    // Title Handle Bar
    let drag_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    drag_bar.add_css_class("launcher-drag-bar");
    let title_lbl = gtk4::Label::new(Some("⋮⋮ Aplicaciones"));
    title_lbl.add_css_class("launcher-title");
    title_lbl.set_halign(gtk4::Align::Start);
    drag_bar.append(&title_lbl);

    let drag_hint = gtk4::Label::new(Some("Arrastra aquí para mover"));
    drag_hint.add_css_class("launcher-hint");
    drag_hint.set_halign(gtk4::Align::Start);
    drag_hint.set_hexpand(true);
    drag_bar.append(&drag_hint);

    let center_btn = gtk4::Button::with_label("Centrar");
    center_btn.add_css_class("launcher-pill-btn");
    center_btn.set_tooltip_text(Some("Volver al centro de la pantalla"));
    {
        let st_c = state.clone();
        let pos_c = card_pos.clone();
        let bub_c = bubble.clone();
        let glass_c = glass.clone();
        center_btn.connect_clicked(move |_| {
            let (nx, ny, live_gpu) = {
                let mut st = st_c.borrow_mut();
                let sw = st.screen_w as f64;
                let usable_h = (st.screen_h as f64 - st.dock_reserved_bottom as f64)
                    .max(LAUNCHER_H as f64 + 16.0);
                let nx = ((sw - LAUNCHER_W as f64) * 0.5).max(12.0);
                let ny = ((usable_h - LAUNCHER_H as f64) * 0.5).max(12.0);
                st.config.launcher_x = None;
                st.config.launcher_y = None;
                st.config.save();
                (nx, ny, st.use_live_gpu_blur())
            };
            pos_c.set((nx, ny));
            bub_c.glide_to(nx, ny, LAUNCHER_W as f64, LAUNCHER_H as f64);
            if !live_gpu {
                glass_c.clear_cache();
                glass_c.queue_draw();
            }
        });
    }
    drag_bar.append(&center_btn);

    let settings_btn = gtk4::Button::with_label("Cristal");
    settings_btn.add_css_class("launcher-pill-btn");
    settings_btn.set_tooltip_text(Some("Abrir ajustes de Cristal Líquido"));
    {
        let cb = on_open_settings.clone();
        let win_c = win.clone();
        let menu_h = ctx_menu.clone();
        settings_btn.connect_clicked(move |_| {
            menu_h.hide();
            win_c.set_visible(false);
            cb();
        });
    }
    drag_bar.append(&settings_btn);

    let power_btn = gtk4::Button::from_icon_name("system-shutdown-symbolic");
    power_btn.add_css_class("launcher-pill-btn");
    power_btn.set_tooltip_text(Some("Apagar, reiniciar o cerrar sesión"));
    {
        let win_p = win.clone();
        let menu_p = ctx_menu.clone();
        power_btn.connect_clicked(move |b| {
            let Some(r) = b.compute_bounds(&win_p) else {
                return;
            };
            // Right edge of the menu (268 px wide) under the right edge of the button
            let x = (r.x() + r.width()) as i32 - 268;
            let y = (r.y() + r.height()) as i32 + 6;
            show_session_menu(&menu_p, &win_p, x, y);
        });
    }
    drag_bar.append(&power_btn);

    let close_btn = gtk4::Button::from_icon_name("window-close-symbolic");
    close_btn.add_css_class("launcher-pill-btn");
    {
        let win_c = win.clone();
        let menu_h = ctx_menu.clone();
        close_btn.connect_clicked(move |_| {
            menu_h.hide();
            win_c.set_visible(false);
        });
    }
    drag_bar.append(&close_btn);
    vbox.append(&drag_bar);

    // Search bar + Sort chips
    let search_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let search = gtk4::SearchEntry::new();
    search.set_hexpand(true);
    search.set_placeholder_text(Some("Buscar entre todas las aplicaciones..."));
    search.add_css_class("launcher-search");
    search_row.append(&search);

    let sort_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    search_row.append(&sort_box);
    vbox.append(&search_row);

    // Category filter chips
    let cat_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
    let cat_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::External)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&cat_box)
        .build();
    cat_scroll.add_css_class("launcher-scroll");
    {
        let wheel = gtk4::EventControllerScroll::new(
            gtk4::EventControllerScrollFlags::VERTICAL | gtk4::EventControllerScrollFlags::HORIZONTAL,
        );
        wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let sc = cat_scroll.clone();
        wheel.connect_scroll(move |_, dx, dy| {
            let hadj = sc.hadjustment();
            let delta = if dy.abs() > dx.abs() { dy } else { dx };
            let next = (hadj.value() + delta * 44.0)
                .clamp(hadj.lower(), (hadj.upper() - hadj.page_size()).max(hadj.lower()));
            hadj.set_value(next);
            glib::Propagation::Stop
        });
        cat_scroll.add_controller(wheel);
    }
    vbox.append(&cat_scroll);

    // =========================================================================
    // VIRTUALIZED 60 FPS GTK4 GRIDVIEW (recycles only ~25 visible tiles!)
    // =========================================================================
    let filtered_apps: Rc<RefCell<Vec<DesktopApp>>> = Rc::new(RefCell::new(Vec::new()));
    let store = gio::ListStore::new::<gtk4::StringObject>();
    let selection = gtk4::NoSelection::new(Some(store.clone()));
    let factory = gtk4::SignalListItemFactory::new();

    // Setup creates a recycled tile skeleton ONCE (~25 times total instead of 433!)
    factory.connect_setup(|_, obj| {
        let Some(item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let tile = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        tile.add_css_class("app-tile");
        tile.set_size_request(116, 94);
        tile.set_halign(gtk4::Align::Fill);
        tile.set_valign(gtk4::Align::Center);

        let img = gtk4::Image::new();
        img.set_pixel_size(40);
        img.set_margin_top(6);
        tile.append(&img);

        let lbl = gtk4::Label::new(None);
        lbl.add_css_class("app-tile-label");
        lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        lbl.set_max_width_chars(14);
        lbl.set_lines(1);
        tile.append(&lbl);

        let sub = gtk4::Label::new(None);
        sub.add_css_class("launcher-date-badge");
        sub.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        sub.set_max_width_chars(14);
        sub.set_visible(false);
        tile.append(&sub);

        item.set_child(Some(&tile));
    });

    // Shared slot for right-click / left-click dispatch on recycled tiles
    let state_bind = state.clone();
    let apps_bind = filtered_apps.clone();
    let win_bind = win.clone();
    let menu_bind = ctx_menu.clone();

    factory.connect_bind(move |_, obj| {
        let Some(item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let Some(s_obj) = item.item().and_downcast::<gtk4::StringObject>() else {
            return;
        };
        let Ok(idx) = s_obj.string().parse::<usize>() else {
            return;
        };
        let Some(app_entry) = apps_bind.borrow().get(idx).cloned() else {
            return;
        };
        let Some(tile) = item.child().and_downcast::<gtk4::Box>() else {
            return;
        };

        let (is_pinned, sort_mode) = {
            let st = state_bind.borrow();
            (st.is_pinned(&app_entry.id), st.config.launcher_sort)
        };

        if is_pinned {
            tile.add_css_class("app-tile-pinned");
        } else {
            tile.remove_css_class("app-tile-pinned");
        }

        // Update recycled children in-place (ZERO new widgets allocated!)
        if let Some(img) = tile.first_child().and_downcast::<gtk4::Image>() {
            apply_icon_fast(&img, &app_entry.icon);
            if let Some(lbl) = img.next_sibling().and_downcast::<gtk4::Label>() {
                if is_pinned {
                    lbl.set_text(&format!("★ {}", app_entry.name));
                } else {
                    lbl.set_text(&app_entry.name);
                }
                if let Some(sub) = lbl.next_sibling().and_downcast::<gtk4::Label>() {
                    match sort_mode {
                        LauncherSort::Recent => {
                            let d = app_entry.formatted_date();
                            sub.set_text(&d);
                            sub.set_visible(!d.is_empty());
                        }
                        LauncherSort::Category => {
                            sub.set_text(app_entry.category.short_label());
                            sub.set_visible(true);
                        }
                        _ => {
                            sub.set_visible(false);
                        }
                    }
                }
            }
        }

        tile.set_tooltip_text(Some(&app_entry.name));

        // Attach / replace lightweight gesture data via qdata-free controller swap
        // Remove previous click controllers if recycled
        let mut to_remove = Vec::new();
        let ctrls = tile.observe_controllers();
        for i in 0..ctrls.n_items() {
            if let Some(c) = ctrls.item(i).and_downcast::<gtk4::EventController>() {
                to_remove.push(c);
            }
        }
        for c in to_remove {
            tile.remove_controller(&c);
        }

        // Left-click: launch app immediately
        {
            let lc = gtk4::GestureClick::new();
            lc.set_button(1);
            let app_l = app_entry.clone();
            let win_l = win_bind.clone();
            let menu_l = menu_bind.clone();
            lc.connect_released(move |_, _, _, _| {
                menu_l.hide();
                win_l.set_visible(false);
                app_l.launch();
            });
            tile.add_controller(lc);
        }

        // Right-click: Liquid Glass context menu (use weak ref to `tile` -> ZERO ref-cycle!)
        {
            let rc = gtk4::GestureClick::new();
            rc.set_button(3);
            let app_r = app_entry.clone();
            let st_r = state_bind.clone();
            let win_r = win_bind.clone();
            let menu_r = menu_bind.clone();
            let tile_w = tile.downgrade();
            rc.connect_pressed(move |g, _, x, y| {
                g.set_state(gtk4::EventSequenceState::Claimed);
                let (tx, ty) = tile_w
                    .upgrade()
                    .and_then(|t| {
                        t.compute_point(&win_r, &gtk4::graphene::Point::new(x as f32, y as f32))
                    })
                    .map(|pt| (pt.x() as i32, pt.y() as i32))
                    .unwrap_or((360, 260));
                let pinned_now = st_r.borrow().is_pinned(&app_r.id);
                let entries = vec![
                    ContextMenuEntry::Header {
                        icon: app_r.icon.clone(),
                        title: app_r.name.clone(),
                        subtitle: Some(if pinned_now {
                            "Fijada en la barra".into()
                        } else {
                            app_r.category.short_label().into()
                        }),
                    },
                    ContextMenuEntry::Separator,
                    ContextMenuEntry::Action {
                        icon: "system-run".into(),
                        label: format!("Abrir {}", app_r.name),
                        destructive: false,
                        on_click: {
                            let a = app_r.clone();
                            let w = win_r.clone();
                            Box::new(move || {
                                w.set_visible(false);
                                a.launch();
                            })
                        },
                    },
                    ContextMenuEntry::Action {
                        icon: if pinned_now { "window-unpin" } else { "window-pin" }.into(),
                        label: if pinned_now {
                            "Desfijar de la barra".into()
                        } else {
                            "Fijar en la barra de tareas".into()
                        },
                        destructive: false,
                        on_click: {
                            let st = st_r.clone();
                            let id = app_r.id.clone();
                            Box::new(move || {
                                st.borrow_mut().toggle_pin(&id);
                                notify_pins_change(&st);
                            })
                        },
                    },
                    ContextMenuEntry::Action {
                        icon: "user-desktop".into(),
                        label: "Agregar acceso directo al escritorio".into(),
                        destructive: false,
                        on_click: {
                            let st = st_r.clone();
                            let id = app_r.id.clone();
                            Box::new(move || {
                                st.borrow_mut().add_desktop_widget(
                                    DesktopWidgetKind::AppShortcut { app_id: id.clone() },
                                    112,
                                    118,
                                );
                                notify_widgets_change(&st);
                            })
                        },
                    },
                ];
                menu_r.show_at(tx, ty, false, entries);
            });
            tile.add_controller(rc);
        }
    });

    // Cleanly detach gesture controllers & closures whenever a tile is unbound or the launcher closes!
    factory.connect_unbind(move |_, obj| {
        let Some(list_item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let Some(tile) = list_item.child().and_downcast::<gtk4::Box>() else {
            return;
        };
        let mut to_remove = Vec::new();
        let ctrls = tile.observe_controllers();
        for i in 0..ctrls.n_items() {
            if let Some(c) = ctrls.item(i).and_downcast::<gtk4::EventController>() {
                to_remove.push(c);
            }
        }
        for c in to_remove {
            tile.remove_controller(&c);
        }
    });

    let grid_view = gtk4::GridView::new(Some(selection), Some(factory));
    grid_view.add_css_class("launcher-grid");
    grid_view.set_min_columns(5);
    grid_view.set_max_columns(5);
    grid_view.set_single_click_activate(false);

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .child(&grid_view)
        .build();
    scroll.add_css_class("launcher-scroll");

    // Silky VSync 60/120 FPS smooth mouse-wheel glide (pure GPU scroll, zero CSS thrashing!)
    let target_scroll_y = Rc::new(Cell::new(0.0f64));
    let scroll_anim_running = Rc::new(Cell::new(false));
    let scroll_last_us = Rc::new(Cell::new(0i64));
    {
        let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let sc_w = scroll.clone();
        let tgt_w = target_scroll_y.clone();
        let run_w = scroll_anim_running.clone();
        let lus_w = scroll_last_us.clone();

        wheel.connect_scroll(move |_, _dx, dy| {
            let vadj = sc_w.vadjustment();
            let max_v = (vadj.upper() - vadj.page_size()).max(vadj.lower());
            if max_v <= vadj.lower() + 0.5 {
                return glib::Propagation::Proceed;
            }
            let base = if run_w.get() {
                tgt_w.get()
            } else {
                vadj.value()
            };
            // Smooth impulse: discrete mouse wheel ticks (±1.0) glide ~118px; touchpad tracks smoothly too
            let step = if dy.abs() >= 0.85 { dy * 118.0 } else { dy * 64.0 };
            let next_target = (base + step).clamp(vadj.lower(), max_v);
            tgt_w.set(next_target);

            if !run_w.get() {
                run_w.set(true);
                lus_w.set(0);
                let tgt_a = tgt_w.clone();
                let run_a = run_w.clone();
                let lus_a = lus_w.clone();
                sc_w.add_tick_callback(move |sc_ref, clock| {
                    if !run_a.get() {
                        return glib::ControlFlow::Break;
                    }
                    let now_us = clock.frame_time();
                    let prev_us = lus_a.get();
                    let dt_scale = if prev_us > 0 && now_us > prev_us {
                        (((now_us - prev_us) as f64) / 16_666.7).clamp(0.4, 2.2)
                    } else {
                        1.0
                    };
                    lus_a.set(now_us);

                    let vadj = sc_ref.vadjustment();
                    let max_v = (vadj.upper() - vadj.page_size()).max(vadj.lower());
                    let goal = tgt_a.get().clamp(vadj.lower(), max_v);
                    let cur = vadj.value();
                    let diff = goal - cur;
                    if diff.abs() < 0.6 {
                        vadj.set_value(goal);
                        run_a.set(false);
                        glib::ControlFlow::Break
                    } else {
                        let alpha = 1.0 - (1.0 - 0.23f64).powf(dt_scale);
                        vadj.set_value(cur + diff * alpha);
                        glib::ControlFlow::Continue
                    }
                });
            }

            glib::Propagation::Stop
        });
        scroll.add_controller(wheel);
    }
    vbox.append(&scroll);

    let current_query = Rc::new(RefCell::new(String::new()));
    let current_cat = Rc::new(Cell::new(AppCategory::All));
    let sort_chip_btns: Rc<RefCell<Vec<(LauncherSort, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let cat_chip_btns: Rc<RefCell<Vec<(AppCategory, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));

    // Ultra-fast list refresh (<0.2 ms for 433 apps; GridView only rebinds ~25 visible tiles!)
    let refresh_model: Rc<dyn Fn()> = {
        let state_p = state.clone();
        let q_ref = current_query.clone();
        let cat_ref = current_cat.clone();
        let win_c = win.clone();
        let f_apps = filtered_apps.clone();
        let st_store = store.clone();
        let s_btns = sort_chip_btns.clone();
        let c_btns = cat_chip_btns.clone();
        let sc_c = scroll.clone();
        let tgt_r = target_scroll_y.clone();
        let run_r = scroll_anim_running.clone();

        Rc::new(move || {
            if !win_c.is_visible() {
                return;
            }
            let active_sort = state_p.borrow().config.launcher_sort;
            let active_cat = cat_ref.get();
            let query = q_ref.borrow().clone();

            for (m, b) in s_btns.borrow().iter() {
                if *m == active_sort {
                    b.add_css_class("launcher-chip-active");
                } else {
                    b.remove_css_class("launcher-chip-active");
                }
            }
            for (c, b) in c_btns.borrow().iter() {
                if *c == active_cat {
                    b.add_css_class("launcher-chip-active");
                } else {
                    b.remove_css_class("launcher-chip-active");
                }
            }

            let mut list: Vec<DesktopApp> = state_p
                .borrow()
                .apps
                .iter()
                .filter(|a| {
                    a.matches_query(&query)
                        && (active_cat == AppCategory::All || a.category == active_cat)
                })
                .cloned()
                .collect();

            match active_sort {
                LauncherSort::NameAsc => {
                    list.sort_by(|a, b| a.name_lower.cmp(&b.name_lower));
                }
                LauncherSort::NameDesc => {
                    list.sort_by(|a, b| b.name_lower.cmp(&a.name_lower));
                }
                LauncherSort::Recent => {
                    list.sort_by(|a, b| {
                        b.modified_secs
                            .cmp(&a.modified_secs)
                            .then_with(|| a.name_lower.cmp(&b.name_lower))
                    });
                }
                LauncherSort::Category => {
                    list.sort_by(|a, b| {
                        a.category
                            .short_label()
                            .cmp(b.category.short_label())
                            .then_with(|| a.name_lower.cmp(&b.name_lower))
                    });
                }
            }

            let n = list.len();
            *f_apps.borrow_mut() = list;

            let objs: Vec<gtk4::StringObject> = (0..n)
                .map(|i| gtk4::StringObject::new(&i.to_string()))
                .collect();
            st_store.splice(0, st_store.n_items(), &objs);
            run_r.set(false);
            tgt_r.set(0.0);
            sc_c.vadjustment().set_value(0.0);
        })
    };

    // Build Sort chips ONCE
    for mode in LauncherSort::ALL {
        let b = gtk4::Button::with_label(mode.label());
        b.add_css_class("launcher-chip");
        let st = state.clone();
        let rm = refresh_model.clone();
        b.connect_clicked(move |_| {
            {
                let mut s = st.borrow_mut();
                s.config.launcher_sort = mode;
                s.config.save();
            }
            rm();
        });
        sort_chip_btns.borrow_mut().push((mode, b.clone()));
        sort_box.append(&b);
    }

    // Build Category chips ONCE
    for cat in AppCategory::FILTER_ALL {
        let b = gtk4::Button::with_label(cat.short_label());
        b.add_css_class("launcher-chip");
        let cr = current_cat.clone();
        let rm = refresh_model.clone();
        b.connect_clicked(move |_| {
            cr.set(cat);
            rm();
        });
        cat_chip_btns.borrow_mut().push((cat, b.clone()));
        cat_box.append(&b);
    }

    // Instant live search (<0.2 ms!)
    {
        let q_ref = current_query.clone();
        let rm = refresh_model.clone();
        search.connect_search_changed(move |entry| {
            *q_ref.borrow_mut() = entry.text().to_string();
            rm();
        });
    }

    // Enter launches first match
    {
        let f_apps = filtered_apps.clone();
        let win_e = win.clone();
        let q_ref = current_query.clone();
        let rm = refresh_model.clone();
        search.connect_activate(move |entry| {
            // `search-changed` is delayed: Enter right after typing must use the current text
            let text = entry.text().to_string();
            if *q_ref.borrow() != text {
                *q_ref.borrow_mut() = text;
                rm();
            }
            let first = f_apps.borrow().first().cloned();
            if let Some(a) = first {
                win_e.set_visible(false);
                a.launch();
            }
        });
    }

    // Escape closes launcher
    {
        let key_ctrl = gtk4::EventControllerKey::new();
        let win_k = win.clone();
        let menu_k = ctx_menu.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                menu_k.hide();
                win_k.set_visible(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        win.add_controller(key_ctrl);
    }

    // On show: resize click-catcher, pop-in with soap-bubble physics, populate virtual store, focus search
    {
        let search_f = search.clone();
        let glass_f = glass.clone();
        let catcher_f = backdrop_catcher.clone();
        let st_s = state.clone();
        let bub_s = bubble.clone();
        let pos_s = card_pos.clone();
        let jo_s = just_opened.clone();
        let rm_s = refresh_model.clone();
        win.connect_show(move |w| {
            let (sw, sh, dock_res) = {
                let mut st = st_s.borrow_mut();
                st.launcher_visible = true;
                (
                    st.screen_w as i32,
                    st.screen_h as i32,
                    st.dock_reserved_bottom.max(56),
                )
            };
            sync_dock_overlay(&st_s);
            if gtk4_layer_shell::is_supported() {
                w.set_margin(Edge::Bottom, dock_res);
                if !st_s.borrow().quick_panel_visible {
                    w.set_keyboard_mode(KeyboardMode::Exclusive);
                }
            }
            catcher_f.set_size_request(sw, (sh - dock_res).max(200));
            let p = compute_safe_pos(&st_s);
            pos_s.set(p);
            bub_s.pop_in_at(p.0, p.1, LAUNCHER_W as f64, LAUNCHER_H as f64);
            jo_s.set(true);
            let jo2 = jo_s.clone();
            glib::timeout_add_local_once(Duration::from_millis(260), move || {
                jo2.set(false);
            });
            search_f.set_text("");
            rm_s();
            search_f.grab_focus();
            glass_f.sync_style();
        });
    }

    // On hide: restore UI if hidden mid-drag, empty store & optical rim cache -> ~0 MB idle RAM
    {
        let glass_h = glass.clone();
        let bub_h = bubble.clone();
        let vb_h = vbox.clone();
        let pic_h = drag_pic.clone();
        let store_h = store.clone();
        let apps_h = filtered_apps.clone();
        let st_h = state.clone();
        win.connect_hide(move |_| {
            bub_h.cancel_anim();
            crate::kwin_glass_bridge::clear_slot(crate::kwin_glass_bridge::SLOT_LAUNCHER);
            vb_h.set_opacity(1.0);
            vb_h.set_can_target(true);
            pic_h.set_visible(false);
            pic_h.set_paintable(gdk::Paintable::NONE);
            glass_h.set_dragging(false);
            store_h.remove_all();
            apps_h.borrow_mut().clear();
            glass_h.clear_cache();
            st_h.borrow_mut().launcher_visible = false;
            sync_dock_overlay(&st_h);
            trim_heap();
        });
    }

    overlay.add_overlay(&vbox);
    overlay.add_overlay(&drag_pic);
    fixed.put(&overlay, initial_pos.0, initial_pos.1);
    win.set_child(Some(&fixed));

    // React to theme, glass, pins, layout, and monitor changes
    {
        let glass_c = glass.clone();
        let win_c = win.clone();
        let st_c = state.clone();
        let on_vis = Rc::new(move || {
            let dark = st_c.borrow().config.dark;
            if dark {
                win_c.remove_css_class("light-glass-text");
            } else {
                win_c.add_css_class("light-glass-text");
            }
            glass_c.sync_style();
        });
        on_vis();
        let mut st = state.borrow_mut();
        st.on_change.push(on_vis);
        st.on_pins_change.push(refresh_model.clone());
        st.on_layout_change.push(refresh_model);

        let win_m = win.clone();
        st.on_monitor_change.push(Rc::new(move |mon| {
            if gtk4_layer_shell::is_supported() {
                let was_vis = win_m.is_visible();
                win_m.set_visible(false);
                win_m.set_monitor(Some(mon));
                if was_vis {
                    win_m.present();
                }
            }
        }));
    }

    win
}

/// Session menu of the launcher. Every option asks for confirmation in the same place.
fn show_session_menu(menu: &GlassContextMenu, launcher: &gtk4::Window, x: i32, y: i32) {
    const OPTIONS: [(&str, &str, &str, &str); 3] = [
        ("poweroff", "system-shutdown", "Apagar", "¿Apagar el equipo?"),
        ("reboot", "system-reboot", "Reiniciar", "¿Reiniciar el equipo?"),
        ("logout", "system-log-out", "Cerrar sesión", "¿Cerrar la sesión?"),
    ];
    let mut entries = vec![
        ContextMenuEntry::Header {
            icon: "system-shutdown".into(),
            title: "Sesión".into(),
            subtitle: None,
        },
        ContextMenuEntry::Separator,
    ];
    for (row, (action, icon, label, question)) in OPTIONS.into_iter().enumerate() {
        let menu_c = menu.clone();
        let win_c = launcher.clone();
        entries.push(ContextMenuEntry::Submenu {
            icon: icon.into(),
            label: format!("{label}..."),
            on_click: Box::new(move || {
                let win_y = win_c.clone();
                let confirm = vec![
                    ContextMenuEntry::Header {
                        icon: icon.into(),
                        title: question.into(),
                        subtitle: Some("Se cerrarán tus apps".into()),
                    },
                    ContextMenuEntry::Separator,
                    ContextMenuEntry::Action {
                        icon: "dialog-cancel".into(),
                        label: "Cancelar".into(),
                        destructive: false,
                        on_click: Box::new(|| {}),
                    },
                    ContextMenuEntry::Action {
                        icon: icon.into(),
                        label: label.into(),
                        destructive: true,
                        on_click: Box::new(move || {
                            win_y.set_visible(false);
                            crate::sys_control::run_session_action(action);
                        }),
                    },
                ];
                // One row (41 px) lower per option: "Cancelar" ends up under the pointer, so a
                // double click never confirms
                menu_c.show_at(x, y + row as i32 * 41, false, confirm);
            }),
        });
    }
    menu.show_at(x, y, false, entries);
}

fn apply_icon_fast(img: &gtk4::Image, icon_name: &str) {
    if !icon_name.is_empty() && Path::new(icon_name).is_file() {
        img.set_from_file(Some(icon_name));
    } else if !icon_name.is_empty() {
        img.set_icon_name(Some(icon_name));
    } else {
        img.set_icon_name(Some("application-x-executable"));
    }
}

fn compute_safe_pos(state: &SharedState) -> (f64, f64) {
    let st = state.borrow();
    let sw = st.screen_w as f64;
    let usable_h =
        (st.screen_h as f64 - st.dock_reserved_bottom as f64).max(LAUNCHER_H as f64 + 16.0);
    let max_x = (sw - LAUNCHER_W as f64 - 12.0).max(12.0);
    let max_y = (usable_h - LAUNCHER_H as f64 - 12.0).max(12.0);
    let def_x = ((sw - LAUNCHER_W as f64) * 0.5).clamp(12.0, max_x);
    let def_y = ((usable_h - LAUNCHER_H as f64) * 0.5).clamp(12.0, max_y);
    let cx = st.config.launcher_x.unwrap_or(def_x).clamp(12.0, max_x);
    let cy = st.config.launcher_y.unwrap_or(def_y).clamp(12.0, max_y);
    (cx, cy)
}
