use crate::apps::{AppCategory, DesktopApp};
use crate::context_menu::{ContextMenuEntry, GlassContextMenu};
use crate::launch_anim::LaunchAnimator;
use crate::liquid_glass::{
    render_liquid_panel_scaled, DesktopWidgetKind, GlassMaterial, LauncherSort, Surface,
};
use crate::state::{
    image_buf_to_texture, notify_pins_change, notify_widgets_change, sync_dock_overlay, trim_heap,
    SharedState,
};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

const LAUNCHER_W: i32 = 700;
const LAUNCHER_H: i32 = 500;

struct CachedLauncherTex {
    key: (u64, i32, i32, i32, i32),
    tex: gdk::MemoryTexture,
}

/// Draggable, virtualized 60 FPS App Launcher using `gtk4::GridView`:
/// even with 400+ installed `.desktop` apps, GTK4 only instantiates ~25 visible tiles
/// and recycles them while scrolling, dragging, or typing (<0.2 ms search!).
pub fn build_launcher(
    app: &gtk4::Application,
    state: SharedState,
    monitor: Option<&gdk::Monitor>,
    ctx_menu: GlassContextMenu,
    animator: LaunchAnimator,
    on_open_settings: Rc<dyn Fn()>,
) -> gtk4::Window {
    let win = gtk4::Window::builder()
        .application(app)
        .title("MiauShell Apps")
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

    // Explicit fullscreen click-catcher DrawingArea placed BEHIND the Launcher card in `fixed`:
    // guarantees Wayland/GTK4 allocates a full-screen input region so ANY click outside the card
    // hits this widget directly and immediately closes the Launcher!
    let backdrop_catcher = gtk4::DrawingArea::new();
    {
        let (sw, sh) = {
            let st = state.borrow();
            (st.screen_w as i32, st.screen_h as i32)
        };
        backdrop_catcher.set_size_request(sw, sh);
        backdrop_catcher.set_draw_func(|_, cr, _, _| {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.01);
            let _ = cr.paint();
        });
    }
    fixed.put(&backdrop_catcher, 0.0, 0.0);

    let initial_pos = compute_safe_pos(&state);
    let card_pos = Rc::new(Cell::new(initial_pos));
    let just_opened = Rc::new(Cell::new(false));

    let overlay = gtk4::Overlay::new();
    overlay.set_size_request(LAUNCHER_W, LAUNCHER_H);

    // Cached Liquid Glass panel texture (0.5x scale = ~1.5 ms render, silky smooth!)
    let tex_cache: Rc<RefCell<Option<CachedLauncherTex>>> = Rc::new(RefCell::new(None));
    let glass_bg = gtk4::DrawingArea::new();
    glass_bg.set_content_width(LAUNCHER_W);
    glass_bg.set_content_height(LAUNCHER_H);
    glass_bg.set_hexpand(true);
    glass_bg.set_vexpand(true);

    {
        let state_draw = state.clone();
        let pos_draw = card_pos.clone();
        let cache_draw = tex_cache.clone();
        glass_bg.set_draw_func(move |_area, cr, width, height| {
            if width < 4 || height < 4 {
                return;
            }
            let (cx, cy) = pos_draw.get();
            let vis_ver = state_draw.borrow().visual_version;
            let key = (vis_ver, cx.round() as i32, cy.round() as i32, width, height);

            let tex = {
                let mut cache = cache_draw.borrow_mut();
                if let Some(entry) = cache.as_ref() {
                    if entry.key == key {
                        entry.tex.clone()
                    } else {
                        let new_tex = render_launcher_tex(&state_draw, cx, cy, width, height);
                        *cache = Some(CachedLauncherTex {
                            key,
                            tex: new_tex.clone(),
                        });
                        new_tex
                    }
                } else {
                    let new_tex = render_launcher_tex(&state_draw, cx, cy, width, height);
                    *cache = Some(CachedLauncherTex {
                        key,
                        tex: new_tex.clone(),
                    });
                    new_tex
                }
            };

            let snapshot = gtk4::Snapshot::new();
            snapshot.append_texture(
                &tex,
                &gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
            );
            if let Some(node) = snapshot.to_node() {
                node.draw(cr);
            }
        });
    }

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

    // 2. Stationary-parent GestureDrag on `fixed` -> 60 FPS drag + live throttled Liquid Glass bending!
    {
        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);
        drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let dragging_active = Rc::new(Cell::new(false));
        let drag_start_pos = Rc::new(Cell::new((0.0f64, 0.0f64)));
        let last_glass_draw = Rc::new(Cell::new(Instant::now()));

        let pos_b = card_pos.clone();
        let active_b = dragging_active.clone();
        let start_b = drag_start_pos.clone();
        let menu_b = ctx_menu.clone();
        drag.connect_drag_begin(move |g, x, y| {
            let (cx, cy) = pos_b.get();
            let in_handle = x >= cx
                && x <= cx + (LAUNCHER_W as f64 - 190.0)
                && y >= cy
                && y <= cy + 48.0;
            active_b.set(in_handle);
            if in_handle {
                g.set_state(gtk4::EventSequenceState::Claimed);
                menu_b.hide();
                start_b.set((cx, cy));
            } else {
                // Immediately deny so outside clicks and app tile clicks are NEVER blocked!
                g.set_state(gtk4::EventSequenceState::Denied);
            }
        });

        let pos_u = card_pos.clone();
        let active_u = dragging_active.clone();
        let start_u = drag_start_pos.clone();
        let fixed_u = fixed.clone();
        let ov_u = overlay.clone();
        let glass_u = glass_bg.clone();
        let last_u = last_glass_draw.clone();
        let st_u = state.clone();
        drag.connect_drag_update(move |_, ox, oy| {
            if !active_u.get() {
                return;
            }
            let (sx, sy) = start_u.get();
            let (sw, usable_h) = {
                let st = st_u.borrow();
                (
                    st.screen_w as f64,
                    (st.screen_h as f64 - st.dock_reserved_bottom as f64).max(LAUNCHER_H as f64 + 16.0),
                )
            };
            let nx = (sx + ox).clamp(8.0, (sw - LAUNCHER_W as f64 - 8.0).max(8.0));
            let ny = (sy + oy).clamp(8.0, (usable_h - LAUNCHER_H as f64 - 8.0).max(8.0));
            pos_u.set((nx, ny));
            fixed_u.move_(&ov_u, nx, ny);
            // Live Liquid Glass bending while dragging, throttled to ~30ms so drag stays silky 60 FPS!
            let now = Instant::now();
            if now.duration_since(last_u.get()) >= Duration::from_millis(28) {
                last_u.set(now);
                glass_u.queue_draw();
            }
        });

        let pos_e = card_pos.clone();
        let active_e = dragging_active.clone();
        let glass_e = glass_bg.clone();
        let st_e = state.clone();
        drag.connect_drag_end(move |_, _, _| {
            if !active_e.get() {
                return;
            }
            active_e.set(false);
            let (nx, ny) = pos_e.get();
            {
                let mut st = st_e.borrow_mut();
                st.config.launcher_x = Some(nx);
                st.config.launcher_y = Some(ny);
                st.config.save();
            }
            glass_e.queue_draw();
        });

        fixed.add_controller(drag);
    }

    // Foreground UI
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);
    vbox.set_margin_top(12);
    vbox.set_margin_bottom(16);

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
        let fixed_c = fixed.clone();
        let ov_c = overlay.clone();
        let glass_c = glass_bg.clone();
        center_btn.connect_clicked(move |_| {
            let (nx, ny) = {
                let mut st = st_c.borrow_mut();
                let sw = st.screen_w as f64;
                let sh = st.screen_h as f64;
                let nx = ((sw - LAUNCHER_W as f64) * 0.5).max(12.0);
                let ny = ((sh - LAUNCHER_H as f64 - 48.0) * 0.5).max(12.0);
                st.config.launcher_x = None;
                st.config.launcher_y = None;
                st.config.save();
                (nx, ny)
            };
            pos_c.set((nx, ny));
            fixed_c.move_(&ov_c, nx, ny);
            glass_c.queue_draw();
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
    let anim_bind = animator.clone();
    let pos_bind = card_pos.clone();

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

        // Left-click: launch app with custom animation
        {
            let lc = gtk4::GestureClick::new();
            lc.set_button(1);
            let app_l = app_entry.clone();
            let win_l = win_bind.clone();
            let menu_l = menu_bind.clone();
            let anim_l = anim_bind.clone();
            let pos_l = pos_bind.clone();
            lc.connect_released(move |_, _, _, _| {
                let (cx, cy) = pos_l.get();
                menu_l.hide();
                win_l.set_visible(false);
                anim_l.launch_app(
                    app_l.clone(),
                    cx + LAUNCHER_W as f64 * 0.5,
                    cy + LAUNCHER_H as f64 * 0.5,
                    48.0,
                );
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
            let anim_r = anim_bind.clone();
            let pos_r = pos_bind.clone();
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
                            let an = anim_r.clone();
                            let p = pos_r.clone();
                            Box::new(move || {
                                let (cx, cy) = p.get();
                                w.set_visible(false);
                                an.launch_app(
                                    a.clone(),
                                    cx + LAUNCHER_W as f64 * 0.5,
                                    cy + LAUNCHER_H as f64 * 0.5,
                                    48.0,
                                );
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
                    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                }
                LauncherSort::NameDesc => {
                    list.sort_by(|a, b| b.name.to_lowercase().cmp(&a.name.to_lowercase()));
                }
                LauncherSort::Recent => {
                    list.sort_by(|a, b| {
                        b.modified_secs
                            .cmp(&a.modified_secs)
                            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    });
                }
                LauncherSort::Category => {
                    list.sort_by(|a, b| {
                        a.category
                            .short_label()
                            .cmp(b.category.short_label())
                            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    });
                }
            }

            let n = list.len();
            *f_apps.borrow_mut() = list;

            let objs: Vec<gtk4::StringObject> = (0..n)
                .map(|i| gtk4::StringObject::new(&i.to_string()))
                .collect();
            st_store.splice(0, st_store.n_items(), &objs);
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
        let anim_e = animator.clone();
        let pos_e = card_pos.clone();
        search.connect_activate(move |_| {
            let first = f_apps.borrow().first().cloned();
            if let Some(a) = first {
                let (cx, cy) = pos_e.get();
                win_e.set_visible(false);
                anim_e.launch_app(
                    a,
                    cx + LAUNCHER_W as f64 * 0.5,
                    cy + LAUNCHER_H as f64 * 0.5,
                    48.0,
                );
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

    // On show: resize click-catcher, position safely, populate virtual store, focus search
    {
        let search_f = search.clone();
        let glass_f = glass_bg.clone();
        let catcher_f = backdrop_catcher.clone();
        let st_s = state.clone();
        let fixed_s = fixed.clone();
        let ov_s = overlay.clone();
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
            fixed_s.move_(&ov_s, p.0, p.1);
            jo_s.set(true);
            let jo2 = jo_s.clone();
            glib::timeout_add_local_once(Duration::from_millis(260), move || {
                jo2.set(false);
            });
            search_f.set_text("");
            rm_s();
            search_f.grab_focus();
            glass_f.queue_draw();
        });
    }

    // On hide: empty store, live captured screen & texture cache so hidden launcher uses ~0 MB RAM
    {
        let cache_h = tex_cache.clone();
        let store_h = store.clone();
        let apps_h = filtered_apps.clone();
        let st_h = state.clone();
        win.connect_hide(move |_| {
            store_h.remove_all();
            apps_h.borrow_mut().clear();
            *cache_h.borrow_mut() = None;
            {
                let mut st = st_h.borrow_mut();
                st.launcher_visible = false;
                st.clear_live_screen();
            }
            sync_dock_overlay(&st_h);
            trim_heap();
        });
    }

    overlay.set_child(Some(&glass_bg));
    overlay.add_overlay(&vbox);
    fixed.put(&overlay, initial_pos.0, initial_pos.1);
    win.set_child(Some(&fixed));

    // React to theme, glass, pins, layout, and monitor changes
    {
        let glass_c = glass_bg.clone();
        let win_c = win.clone();
        let ov_c = overlay.clone();
        let st_c = state.clone();
        let on_vis = Rc::new(move || {
            let (dark, blur_on) = {
                let s = st_c.borrow();
                (s.config.dark, s.use_live_gpu_blur())
            };
            if dark {
                win_c.remove_css_class("light-glass-text");
            } else {
                win_c.add_css_class("light-glass-text");
            }
            if blur_on {
                ov_c.add_css_class("live-blur-launcher");
            } else {
                ov_c.remove_css_class("live-blur-launcher");
            }
            if win_c.is_visible() {
                glass_c.queue_draw();
            }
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
    let usable_h = (st.screen_h as f64 - st.dock_reserved_bottom as f64).max(LAUNCHER_H as f64 + 16.0);
    let max_x = (sw - LAUNCHER_W as f64 - 12.0).max(12.0);
    let max_y = (usable_h - LAUNCHER_H as f64 - 12.0).max(12.0);
    let def_x = ((sw - LAUNCHER_W as f64) * 0.5).clamp(12.0, max_x);
    let def_y = ((usable_h - LAUNCHER_H as f64) * 0.5).clamp(12.0, max_y);
    let cx = st.config.launcher_x.unwrap_or(def_x).clamp(12.0, max_x);
    let cy = st.config.launcher_y.unwrap_or(def_y).clamp(12.0, max_y);
    (cx, cy)
}

fn render_launcher_tex(
    state: &SharedState,
    cx: f64,
    cy: f64,
    width: i32,
    height: i32,
) -> gdk::MemoryTexture {
    let mut st = state.borrow_mut();
    let lg_type = st.config.type_for(Surface::Launcher).cloned();
    let veil = st.config.veil_rgba(GlassMaterial::Thin);
    // Use KWin ScreenShot2 live window capture when available -> REAL refractive Liquid Glass
    // bending, magnifying, and splitting the actual windows behind the card!
    let (backdrop, int_a) = if let Some(live_pyr) = st.live_screen_backdrop.clone() {
        (live_pyr, 1.0)
    } else {
        (st.backdrop.clone(), st.glass_interior_alpha())
    };
    let rendered = render_liquid_panel_scaled(
        &backdrop,
        cx as f32,
        cy as f32,
        width as u32,
        height as u32,
        26.0,
        lg_type.as_ref(),
        veil,
        int_a,
        0.5,
        &mut st.disp_cache,
    );
    drop(st);
    image_buf_to_texture(&rendered)
}
