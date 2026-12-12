use crate::liquid_glass::{render_liquid_panel, GlassMaterial, Surface};
use crate::state::{image_buf_to_texture, make_app_icon, notify_pins_change, SharedState};
use chrono::Local;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::rc::Rc;

const DOCK_MARGIN_BOTTOM: i32 = 12;

pub fn build_taskbar(
    app: &gtk4::Application,
    state: SharedState,
    on_toggle_launcher: Rc<dyn Fn()>,
    on_open_settings: Rc<dyn Fn()>,
) -> gtk4::ApplicationWindow {
    let win = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("MiauShell Taskbar")
        .decorated(false)
        .resizable(false)
        .build();
    win.add_css_class("transparent-window");

    // Configure Wayland layer-shell bottom floating dock
    if gtk4_layer_shell::is_supported() {
        win.init_layer_shell();
        win.set_namespace(Some("miau-shell-taskbar"));
        win.set_layer(Layer::Top);
        win.set_anchor(Edge::Bottom, true);
        win.set_margin(Edge::Bottom, DOCK_MARGIN_BOTTOM);
        win.set_keyboard_mode(KeyboardMode::None);
        win.auto_exclusive_zone_enable();
    }

    let overlay = gtk4::Overlay::new();

    // Liquid Glass background surface (drawn via gtk4::Picture backed by our MemoryTexture)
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
        let panel_x = ((st.screen_w as f32) - (w as f32)) * 0.5;
        let panel_y = (st.screen_h as f32) - (h as f32) - (DOCK_MARGIN_BOTTOM as f32);
        let lg_type = st.config.type_for(Surface::Taskbar).cloned();
        let veil = st.config.veil_rgba(GlassMaterial::Thin);
        let backdrop = st.backdrop.clone();
        let rendered = render_liquid_panel(
            &backdrop,
            panel_x,
            panel_y,
            w,
            h,
            -1.0, // capsule pill radius = height / 2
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
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    bar.add_css_class("dock-bar");
    bar.set_margin_start(14);
    bar.set_margin_end(14);
    bar.set_margin_top(8);
    bar.set_margin_bottom(8);
    bar.set_valign(gtk4::Align::Center);

    // 1. App Launcher button
    let apps_btn = gtk4::Button::new();
    apps_btn.add_css_class("dock-btn");
    apps_btn.add_css_class("dock-apps-btn");
    apps_btn.set_tooltip_text(Some("Abrir aplicaciones"));
    let apps_icon = gtk4::Image::from_icon_name("view-app-grid-symbolic");
    apps_icon.set_pixel_size(26);
    apps_btn.set_child(Some(&apps_icon));
    {
        let cb = on_toggle_launcher.clone();
        apps_btn.connect_clicked(move |_| cb());
    }
    bar.append(&apps_btn);

    let sep1 = gtk4::Separator::new(gtk4::Orientation::Vertical);
    sep1.add_css_class("dock-sep");
    bar.append(&sep1);

    // 2. Pinned Apps container
    let pinned_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    pinned_box.set_valign(gtk4::Align::Center);
    bar.append(&pinned_box);

    let rebuild_pins: Rc<dyn Fn()> = {
        let state_p = state.clone();
        let pinned_box_c = pinned_box.clone();
        Rc::new(move || {
            while let Some(child) = pinned_box_c.first_child() {
                pinned_box_c.remove(&child);
            }
            let pinned_entries = {
                let st = state_p.borrow();
                st.config
                    .pinned_apps
                    .iter()
                    .filter_map(|id| st.app_by_id(id).cloned())
                    .collect::<Vec<_>>()
            };

            for desktop_app in pinned_entries {
                let btn = gtk4::Button::new();
                btn.add_css_class("dock-btn");
                btn.set_tooltip_text(Some(&format!(
                    "{}\n(Clic derecho para desfijar)",
                    desktop_app.name
                )));
                let icon = make_app_icon(&desktop_app.icon, 34);
                btn.set_child(Some(&icon));

                let app_launch = desktop_app.clone();
                btn.connect_clicked(move |_| {
                    app_launch.launch();
                });

                // Right-click to unpin from taskbar
                let right_click = gtk4::GestureClick::new();
                right_click.set_button(3);
                let st_unpin = state_p.clone();
                let id_unpin = desktop_app.id.clone();
                right_click.connect_pressed(move |_, _, _, _| {
                    st_unpin.borrow_mut().toggle_pin(&id_unpin);
                    notify_pins_change(&st_unpin);
                });
                btn.add_controller(right_click);

                pinned_box_c.append(&btn);
            }
        })
    };
    rebuild_pins();

    let sep2 = gtk4::Separator::new(gtk4::Orientation::Vertical);
    sep2.add_css_class("dock-sep");
    bar.append(&sep2);

    // 3. Live Clock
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

    // 4. Settings (Cristal Líquido) button
    let settings_btn = gtk4::Button::new();
    settings_btn.add_css_class("dock-btn");
    settings_btn.add_css_class("dock-settings-btn");
    settings_btn.set_tooltip_text(Some("Configuración de Cristal Líquido"));
    let gear_icon = gtk4::Image::from_icon_name("emblem-system-symbolic");
    gear_icon.set_pixel_size(24);
    settings_btn.set_child(Some(&gear_icon));
    {
        let cb = on_open_settings.clone();
        settings_btn.connect_clicked(move |_| cb());
    }
    bar.append(&settings_btn);

    overlay.set_child(Some(&glass_bg));
    overlay.add_overlay(&bar);
    overlay.set_measure_overlay(&bar, true);

    win.set_child(Some(&overlay));

    // Register repaint listeners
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
        state.borrow_mut().on_change.push(on_vis);
        state.borrow_mut().on_pins_change.push(rebuild_pins);
    }

    win
}
