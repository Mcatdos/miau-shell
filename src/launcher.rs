use crate::context_menu::{ContextMenuEntry, GlassContextMenu};
use crate::launch_anim::LaunchAnimator;
use crate::liquid_glass::{render_liquid_panel_alpha, DesktopWidgetKind, GlassMaterial, Surface};
use crate::state::{
    image_buf_to_texture, make_app_icon, notify_pins_change, notify_widgets_change, SharedState,
};
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::rc::Rc;

const LAUNCHER_W: i32 = 680;
const LAUNCHER_H: i32 = 470;
const LAUNCHER_MARGIN_BOTTOM: i32 = 86;

pub fn build_launcher(
    app: &gtk4::Application,
    state: SharedState,
    ctx_menu: GlassContextMenu,
    animator: LaunchAnimator,
    on_open_settings: Rc<dyn Fn()>,
) -> gtk4::Window {
    // Fullscreen transparent Overlay layer so clicking ANYWHERE outside the launcher card
    // reliably dismisses it on both KWin Wayland and Hyprland!
    let win = gtk4::Window::builder()
        .application(app)
        .title("Aplicaciones — MiauShell")
        .decorated(false)
        .resizable(false)
        .build();
    win.add_css_class("transparent-window");

    if gtk4_layer_shell::is_supported() {
        win.init_layer_shell();
        win.set_namespace(Some("miau-shell-launcher"));
        win.set_layer(Layer::Overlay);
        win.set_anchor(Edge::Top, true);
        win.set_anchor(Edge::Bottom, true);
        win.set_anchor(Edge::Left, true);
        win.set_anchor(Edge::Right, true);
        win.set_exclusive_zone(-1);
        win.set_keyboard_mode(KeyboardMode::OnDemand);
    }

    // Fullscreen transparent backdrop container that catches outside clicks
    let backdrop_catcher = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    backdrop_catcher.set_hexpand(true);
    backdrop_catcher.set_vexpand(true);

    let overlay = gtk4::Overlay::new();
    overlay.set_halign(gtk4::Align::Center);
    overlay.set_valign(gtk4::Align::End);
    overlay.set_margin_bottom(LAUNCHER_MARGIN_BOTTOM);
    overlay.set_size_request(LAUNCHER_W, LAUNCHER_H);
    overlay.set_vexpand(true);

    // Click anywhere outside the launcher card -> close launcher (and any context menu)
    {
        let outside_click = gtk4::GestureClick::new();
        outside_click.set_button(0);
        let win_o = win.clone();
        let menu_o = ctx_menu.clone();
        let card_o = overlay.clone();
        outside_click.connect_pressed(move |_, _, x, y| {
            let inside_card = card_o
                .compute_bounds(&win_o)
                .map(|r| {
                    let xf = x as f32;
                    let yf = y as f32;
                    xf >= r.x() && xf <= r.x() + r.width() && yf >= r.y() && yf <= r.y() + r.height()
                })
                .unwrap_or(false);
            if !inside_card {
                menu_o.hide();
                win_o.set_visible(false);
            }
        });
        backdrop_catcher.add_controller(outside_click);
    }

    // Liquid Glass background panel (samples REAL live windows behind the launcher!)
    let glass_bg = gtk4::DrawingArea::new();
    glass_bg.set_content_width(LAUNCHER_W);
    glass_bg.set_content_height(LAUNCHER_H);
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
        let panel_x = ((st.screen_w as f32) - (w as f32)) * 0.5;
        let panel_y = (st.screen_h as f32) - (h as f32) - (LAUNCHER_MARGIN_BOTTOM as f32);
        let lg_type = st.config.type_for(Surface::Launcher).cloned();
        let veil = st.config.veil_rgba(GlassMaterial::Thin);
        let backdrop = st.active_glass_backdrop();
        let int_a = st.glass_interior_alpha();
        let rendered = render_liquid_panel_alpha(
            &backdrop,
            panel_x,
            panel_y,
            w,
            h,
            26.0,
            lg_type.as_ref(),
            veil,
            int_a,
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

    // Foreground launcher UI
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    vbox.set_margin_start(20);
    vbox.set_margin_end(20);
    vbox.set_margin_top(18);
    vbox.set_margin_bottom(18);

    // Header row: SearchEntry + Settings shortcut + Close button
    let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let search = gtk4::SearchEntry::new();
    search.set_hexpand(true);
    search.set_placeholder_text(Some("Buscar aplicaciones..."));
    search.add_css_class("launcher-search");
    header.append(&search);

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
    header.append(&settings_btn);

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
    header.append(&close_btn);
    vbox.append(&header);

    // Hint label
    let hint = gtk4::Label::new(Some(
        "Clic para abrir · Clic derecho para fijar · Clic fuera o Esc para cerrar",
    ));
    hint.add_css_class("launcher-hint");
    hint.set_halign(gtk4::Align::Start);
    vbox.append(&hint);

    // Scrollable FlowBox grid of installed applications
    let flow = gtk4::FlowBox::new();
    flow.set_valign(gtk4::Align::Start);
    flow.set_max_children_per_line(5);
    flow.set_min_children_per_line(4);
    flow.set_homogeneous(true);
    flow.set_row_spacing(10);
    flow.set_column_spacing(10);
    flow.set_selection_mode(gtk4::SelectionMode::None);

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .child(&flow)
        .build();
    scroll.add_css_class("launcher-scroll");
    vbox.append(&scroll);

    let current_query = Rc::new(RefCell::new(String::new()));

    let populate: Rc<dyn Fn()> = {
        let state_p = state.clone();
        let flow_c = flow.clone();
        let win_c = win.clone();
        let menu_c = ctx_menu.clone();
        let anim_c = animator.clone();
        let q_ref = current_query.clone();
        Rc::new(move || {
            while let Some(child) = flow_c.first_child() {
                flow_c.remove(&child);
            }
            let query = q_ref.borrow().clone();
            let (apps, pinned_set) = {
                let st = state_p.borrow();
                let list = st
                    .apps
                    .iter()
                    .filter(|a| a.matches_query(&query))
                    .cloned()
                    .collect::<Vec<_>>();
                (list, st.config.pinned_apps.clone())
            };

            for app_entry in apps {
                let is_pinned = pinned_set.iter().any(|p| p == &app_entry.id);
                let tile = gtk4::Button::new();
                tile.add_css_class("app-tile");
                if is_pinned {
                    tile.add_css_class("app-tile-pinned");
                }
                let tip = if app_entry.comment.is_empty() {
                    app_entry.name.clone()
                } else {
                    format!("{}\n{}", app_entry.name, app_entry.comment)
                };
                tile.set_tooltip_text(Some(&tip));

                let tile_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
                tile_box.set_halign(gtk4::Align::Center);
                tile_box.set_valign(gtk4::Align::Center);
                tile_box.set_margin_top(8);
                tile_box.set_margin_bottom(8);
                tile_box.set_margin_start(6);
                tile_box.set_margin_end(6);

                let icon = make_app_icon(&app_entry.icon, 42);
                tile_box.append(&icon);

                let label_text = if is_pinned {
                    format!("★ {}", app_entry.name)
                } else {
                    app_entry.name.clone()
                };
                let lbl = gtk4::Label::new(Some(&label_text));
                lbl.add_css_class("app-tile-label");
                lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                lbl.set_max_width_chars(12);
                lbl.set_lines(1);
                tile_box.append(&lbl);

                tile.set_child(Some(&tile_box));

                // Left click: launch app with custom curve/color animation and hide launcher
                let app_to_run = app_entry.clone();
                let win_hide = win_c.clone();
                let menu_h = menu_c.clone();
                let anim_l = anim_c.clone();
                let st_l = state_p.clone();
                let tile_l = tile.clone();
                tile.connect_clicked(move |_| {
                    menu_h.hide();
                    let (sw, sh) = {
                        let st = st_l.borrow();
                        (st.screen_w as f64, st.screen_h as f64)
                    };
                    let (ox, oy) = tile_l
                        .compute_bounds(&win_hide)
                        .map(|r| {
                            (
                                r.x() as f64 + r.width() as f64 * 0.5,
                                r.y() as f64 + r.height() as f64 * 0.5,
                            )
                        })
                        .unwrap_or((sw * 0.5, sh * 0.5));
                    win_hide.set_visible(false);
                    anim_l.launch_app(app_to_run.clone(), ox, oy, 46.0);
                });

                // Right click: PlasmaShell-style Liquid Glass Context Menu!
                let right_click = gtk4::GestureClick::new();
                right_click.set_button(3);
                let st_r = state_p.clone();
                let menu_r = menu_c.clone();
                let win_r = win_c.clone();
                let tile_r = tile.clone();
                let app_r = app_entry.clone();
                right_click.connect_pressed(move |g, _, x, y| {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    let (tx, ty) = tile_r
                        .compute_bounds(&win_r)
                        .map(|r| (r.x() as i32 + x as i32, r.y() as i32 + y as i32))
                        .unwrap_or((340, 240));

                    let pinned_now = st_r.borrow().is_pinned(&app_r.id);
                    let entries = vec![
                        ContextMenuEntry::Header {
                            icon: app_r.icon.clone(),
                            title: app_r.name.clone(),
                            subtitle: if app_r.generic_name.is_empty() {
                                None
                            } else {
                                Some(app_r.generic_name.clone())
                            },
                        },
                        ContextMenuEntry::Separator,
                        ContextMenuEntry::Action {
                            icon: "system-run".into(),
                            label: "Abrir aplicación".into(),
                            destructive: false,
                            on_click: {
                                let a = app_r.clone();
                                let w = win_r.clone();
                                Box::new(move || {
                                    a.launch();
                                    w.set_visible(false);
                                })
                            },
                        },
                        ContextMenuEntry::Action {
                            icon: if pinned_now {
                                "window-unpin".into()
                            } else {
                                "window-pin".into()
                            },
                            label: if pinned_now {
                                "Desfijar de la barra de tareas".into()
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
                tile.add_controller(right_click);

                flow_c.insert(&tile, -1);
            }
        })
    };

    populate();

    // Live search filtering
    {
        let q_ref = current_query.clone();
        let pop = populate.clone();
        search.connect_search_changed(move |entry| {
            *q_ref.borrow_mut() = entry.text().to_string();
            pop();
        });
    }

    // Enter launches the first matching app
    {
        let state_e = state.clone();
        let q_ref = current_query.clone();
        let win_e = win.clone();
        let anim_e = animator.clone();
        search.connect_activate(move |_| {
            let query = q_ref.borrow().clone();
            let (first, sw, sh) = {
                let st = state_e.borrow();
                let a = st
                    .apps
                    .iter()
                    .find(|a| a.matches_query(&query))
                    .cloned();
                (a, st.screen_w as f64, st.screen_h as f64)
            };
            if let Some(a) = first {
                win_e.set_visible(false);
                anim_e.launch_app(a, sw * 0.5, sh * 0.5, 48.0);
            }
        });
    }

    // Escape closes launcher
    let key_ctrl = gtk4::EventControllerKey::new();
    {
        let win_k = win.clone();
        let menu_k = ctx_menu.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                menu_k.hide();
                win_k.set_visible(false);
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    win.add_controller(key_ctrl);

    // Pause live screen capture while Launcher is open so it never captures itself!
    {
        let search_f = search.clone();
        let glass_f = glass_bg.clone();
        let st_s = state.clone();
        win.connect_show(move |_| {
            st_s.borrow().live_worker.set_paused(true);
            search_f.set_text("");
            search_f.grab_focus();
            glass_f.queue_draw();
        });
    }
    {
        let st_h = state.clone();
        win.connect_hide(move |_| {
            let st = st_h.borrow();
            st.live_worker.set_paused(false);
            st.live_worker.trigger_refresh();
        });
    }

    overlay.set_child(Some(&glass_bg));
    overlay.add_overlay(&vbox);
    backdrop_catcher.append(&overlay);
    win.set_child(Some(&backdrop_catcher));

    // React to theme/glass changes & pin changes
    {
        let glass_c = glass_bg.clone();
        let win_c = win.clone();
        let st_c = state.clone();
        let on_vis = Rc::new(move || {
            let dark = st_c.borrow().config.dark;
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
        st.on_pins_change.push(populate.clone());
        st.on_layout_change.push(populate);
    }

    win
}
