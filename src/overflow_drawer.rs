use crate::bubble_physics::{BubbleDragHandle, BubblePhysicsTuning};
use crate::context_menu::GlassContextMenu;
use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::liquid_glass::SectionMode;
use crate::quick_panel::{QuickPanel, QuickTab};
use crate::state::{trim_heap, SharedState};
use crate::tray::{make_tray_icon_widget, TrayItem, TrayManager};
use chrono::Local;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// Floating Liquid Glass overflow drawer opened by clicking the `▴` tab on the taskbar.
/// Houses any sections the user chose to collapse with soap-bubble drag physics, live 60 FPS GPU blur & 0 idle RAM!
#[derive(Clone)]
pub struct OverflowDrawer {
    win: gtk4::Window,
    backdrop_catcher: gtk4::Box,
    content_box: gtk4::Box,
    glass: GlassPanel,
    bubble: BubbleDragHandle,
    state: SharedState,
    anchor: Rc<Cell<(i32, i32)>>,
    just_opened: Rc<Cell<bool>>,
}

impl OverflowDrawer {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
    ) -> Self {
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
            .title("MiauShell Overflow")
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
            win.set_namespace(Some("miau-overflow-drawer"));
            win.set_layer(Layer::Overlay);
            win.set_anchor(Edge::Top, true);
            win.set_anchor(Edge::Bottom, true);
            win.set_anchor(Edge::Left, true);
            win.set_anchor(Edge::Right, true);
            win.set_margin(Edge::Bottom, init_dock);
            win.set_exclusive_zone(-1);
            win.set_keyboard_mode(KeyboardMode::OnDemand);
        }

        let anchor = Rc::new(Cell::new((600i32, 260i32)));
        let just_opened = Rc::new(Cell::new(false));

        let fixed = gtk4::Fixed::new();
        fixed.set_hexpand(true);
        fixed.set_vexpand(true);

        let backdrop_catcher = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        backdrop_catcher.add_css_class("launcher-click-catcher");
        backdrop_catcher.set_size_request(init_sw, (init_sh - init_dock).max(200));
        {
            let outside = gtk4::GestureClick::new();
            outside.set_button(0);
            let win_o = win.clone();
            outside.connect_pressed(move |g, _, _, _| {
                g.set_state(gtk4::EventSequenceState::Claimed);
                win_o.set_visible(false);
            });
            backdrop_catcher.add_controller(outside);
        }
        fixed.put(&backdrop_catcher, 0.0, 0.0);

        let glass = {
            let anc_fb = anchor.clone();
            GlassPanel::new(
                state.clone(),
                GlassPanelOptions::popup(20.0),
                Some(Rc::new(move |_w, _h| {
                    let (px, py) = anc_fb.get();
                    (px as f32, py as f32)
                })),
            )
        };

        let wrapper = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        wrapper.add_css_class("qp-shell");
        wrapper.set_size_request(280, -1);

        let drag_pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        drag_pill.add_css_class("qp-drag-pill");
        drag_pill.set_halign(gtk4::Align::Center);
        drag_pill.set_tooltip_text(Some("Arrastra para mover este cajón"));
        wrapper.append(&drag_pill);

        let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        wrapper.append(&content_box);

        glass.set_content(&wrapper);
        fixed.put(&glass.overlay, 600.0, 260.0);
        win.set_child(Some(&fixed));

        let bubble = {
            let st_b = state.clone();
            let anc_s = anchor.clone();
            let glass_d = glass.clone();
            let glass_f = glass.clone();
            let glass_s = glass.clone();
            let st_s = state.clone();
            BubbleDragHandle::attach(
                &fixed,
                &glass.overlay,
                (600.0, 260.0),
                BubblePhysicsTuning::popup(),
                move || {
                    let st = st_b.borrow();
                    (
                        st.screen_w as f64,
                        (st.screen_h as f64 - st.dock_reserved_bottom as f64).max(200.0),
                    )
                },
                |x, y, cx, cy, pw, ph| x >= cx && x <= cx + pw && y >= cy && y <= cy + ph.min(56.0),
                Some(Rc::new(move || {
                    glass_d.set_dragging(true);
                })),
                Some(Rc::new(move |cx, cy, w, h, sx, sy, rot| {
                    glass_f.update_drag_pos(cx, cy);
                    crate::kwin_glass_bridge::set_panel_rect(
                        crate::kwin_glass_bridge::SLOT_OVERFLOW,
                        crate::kwin_glass_bridge::WIN_OVERFLOW,
                        2,
                        cx as f32,
                        cy as f32,
                        w as f32,
                        h as f32,
                        20.0,
                        sx as f32,
                        sy as f32,
                        rot as f32,
                        1.0,
                    );
                })),
                Some(Rc::new(move |nx, ny| {
                    anc_s.set((nx.round() as i32, ny.round() as i32));
                    glass_s.set_dragging(false);
                    if !st_s.borrow().use_live_gpu_blur() {
                        glass_s.clear_cache();
                        glass_s.queue_draw();
                    }
                })),
            )
        };

        // Escape dismisses
        let key_ctrl = gtk4::EventControllerKey::new();
        {
            let w_k = win.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    w_k.set_visible(false);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        win.add_controller(key_ctrl);

        // Dismiss on focus loss unless user clicked into a sub-menu / quick panel
        {
            let jo = just_opened.clone();
            let app_c = app.clone();
            win.connect_is_active_notify(move |w| {
                if !w.is_active() && !jo.get() && w.is_visible() {
                    let w2 = w.clone();
                    let jo2 = jo.clone();
                    let app2 = app_c.clone();
                    glib::timeout_add_local_once(Duration::from_millis(60), move || {
                        if !w2.is_visible() || jo2.get() || w2.is_active() {
                            return;
                        }
                        let other_shell_active = app2
                            .windows()
                            .iter()
                            .any(|aw| aw != &w2 && aw.is_active());
                        if !other_shell_active {
                            w2.set_visible(false);
                        }
                    });
                }
            });
        }

        // Release all child widgets & optical texture on hide -> 0 idle RAM!
        {
            let cb_h = content_box.clone();
            let glass_h = glass.clone();
            let bub_h = bubble.clone();
            win.connect_hide(move |_| {
                bub_h.cancel_anim();
                crate::kwin_glass_bridge::clear_slot(crate::kwin_glass_bridge::SLOT_OVERFLOW);
                glass_h.set_dragging(false);
                while let Some(c) = cb_h.first_child() {
                    cb_h.remove(&c);
                }
                glass_h.clear_cache();
                trim_heap();
            });
        }

        // Follow monitor & theme changes
        {
            let w_m = win.clone();
            let w_v = win.clone();
            let g_v = glass.clone();
            let st_v = state.clone();
            let mut st = state.borrow_mut();
            st.on_monitor_change.push(Rc::new(move |mon| {
                if gtk4_layer_shell::is_supported() {
                    w_m.set_visible(false);
                    w_m.set_monitor(Some(mon));
                }
            }));
            st.on_change.push(Rc::new(move || {
                let dark = st_v.borrow().config.dark;
                if dark {
                    w_v.remove_css_class("light-glass-text");
                } else {
                    w_v.add_css_class("light-glass-text");
                }
                g_v.sync_style();
            }));
        }

        Self {
            win,
            backdrop_catcher,
            content_box,
            glass,
            bubble,
            state,
            anchor,
            just_opened,
        }
    }

    pub fn hide(&self) {
        self.win.set_visible(false);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn toggle_at(
        &self,
        anchor_x: i32,
        anchor_y_bottom: i32,
        overflow_tray_items: Vec<TrayItem>,
        tray_mgr: TrayManager,
        ctx_menu: GlassContextMenu,
        quick_panel: QuickPanel,
        on_toggle_launcher: Rc<dyn Fn()>,
        on_open_clipboard: Rc<dyn Fn(i32, i32)>,
        on_open_widgets: Rc<dyn Fn()>,
        on_open_settings: Rc<dyn Fn()>,
    ) {
        if self.win.is_visible() {
            self.win.set_visible(false);
            return;
        }

        while let Some(c) = self.content_box.first_child() {
            self.content_box.remove(&c);
        }

        let (sw, sh, dark, sec) = {
            let st = self.state.borrow();
            (
                st.screen_w as i32,
                st.screen_h as i32,
                st.config.dark,
                st.config.dock_sections.clone(),
            )
        };
        if dark {
            self.win.remove_css_class("light-glass-text");
        } else {
            self.win.add_css_class("light-glass-text");
        }

        // 1. Collapsed background apps tray (MiauMouse, GPU Screen Recorder, Discord, etc.)
        if !overflow_tray_items.is_empty() {
            let hdr = gtk4::Label::new(Some("SEGUNDO PLANO (BANDEJA)"));
            hdr.add_css_class("qp-section");
            hdr.set_halign(gtk4::Align::Start);
            self.content_box.append(&hdr);

            let tray_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
            tray_card.add_css_class("qp-card");

            for item in overflow_tray_items {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                let btn = gtk4::Button::new();
                btn.add_css_class("overflow-item-btn");
                btn.set_hexpand(true);
                btn.set_tooltip_text(Some(&format!(
                    "{}\nClic izquierdo: abrir · Clic derecho: menú",
                    item.tooltip
                )));

                let inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                inner.append(&make_tray_icon_widget(&item, 20));
                let lbl = gtk4::Label::new(Some(&item.title));
                lbl.add_css_class("qp-item-title");
                lbl.set_halign(gtk4::Align::Start);
                lbl.set_hexpand(true);
                lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                inner.append(&lbl);
                btn.set_child(Some(&inner));

                // Left-click: Activate (or DBusMenu if ItemIsMenu)
                {
                    let tm_l = tray_mgr.clone();
                    let it_l = item.clone();
                    let mn_l = ctx_menu.clone();
                    let w_h = self.win.clone();
                    btn.connect_clicked(move |_| {
                        w_h.set_visible(false);
                        tm_l.activate(&it_l, anchor_x, anchor_y_bottom, &mn_l);
                    });
                }

                // Right-click: Live DBusMenu in Liquid Glass!
                {
                    let rc = gtk4::GestureClick::new();
                    rc.set_button(3);
                    let tm_r = tray_mgr.clone();
                    let it_r = item.clone();
                    let mn_r = ctx_menu.clone();
                    let w_h = self.win.clone();
                    rc.connect_pressed(move |g, _, _, _| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        w_h.set_visible(false);
                        tm_r.open_context_menu(&it_r, anchor_x, anchor_y_bottom, &mn_r);
                    });
                    btn.add_controller(rc);
                }

                // Dedicated quick menu button `⋮` for easy access to DBusMenu even with left-click!
                let menu_btn = gtk4::Button::with_label("⋮");
                menu_btn.add_css_class("qp-icon-btn");
                menu_btn.set_tooltip_text(Some("Abrir menú de esta app"));
                {
                    let tm_m = tray_mgr.clone();
                    let it_m = item.clone();
                    let mn_m = ctx_menu.clone();
                    let w_h = self.win.clone();
                    menu_btn.connect_clicked(move |_| {
                        w_h.set_visible(false);
                        tm_m.open_context_menu(&it_m, anchor_x, anchor_y_bottom, &mn_m);
                    });
                }

                row.append(&btn);
                row.append(&menu_btn);
                tray_card.append(&row);
            }
            self.content_box.append(&tray_card);
        }

        // 2. Collapsed System Indicators (Network, Audio, BT, Power, Notifications)
        if sec.sys_mode == SectionMode::Collapsed {
            let hdr = gtk4::Label::new(Some("SISTEMA"));
            hdr.add_css_class("qp-section");
            hdr.set_halign(gtk4::Align::Start);
            self.content_box.append(&hdr);

            let sys_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            sys_row.add_css_class("qp-card");
            sys_row.set_homogeneous(true);

            let tabs = [
                (QuickTab::Network, "network-wireless-signal-excellent-symbolic", "Red"),
                (QuickTab::Audio, "audio-volume-high-symbolic", "Audio"),
                (QuickTab::Bluetooth, "bluetooth-active-symbolic", "BT"),
                (QuickTab::Power, "battery-good-symbolic", "Energía"),
                (QuickTab::Notifications, "preferences-desktop-notification-symbolic", "Avisos"),
            ];
            for (tab, icon, label) in tabs {
                let b = gtk4::Button::new();
                b.add_css_class("qp-pill-btn");
                b.set_tooltip_text(Some(label));
                let vb = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                vb.set_halign(gtk4::Align::Center);
                let ic = gtk4::Image::from_icon_name(icon);
                ic.set_pixel_size(17);
                let lb = gtk4::Label::new(Some(label));
                lb.add_css_class("qp-muted-sm");
                vb.append(&ic);
                vb.append(&lb);
                b.set_child(Some(&vb));
                let qp_c = quick_panel.clone();
                let w_h = self.win.clone();
                b.connect_clicked(move |_| {
                    w_h.set_visible(false);
                    qp_c.show_at(tab, anchor_x, anchor_y_bottom);
                });
                sys_row.append(&b);
            }
            self.content_box.append(&sys_row);
        }

        // 3. Collapsed Clock
        if sec.clock_mode == SectionMode::Collapsed {
            let now = Local::now();
            let c_card = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            c_card.add_css_class("qp-card");
            let t_lbl = gtk4::Label::new(Some(&now.format("%H:%M").to_string()));
            t_lbl.add_css_class("qp-title-sm");
            let d_lbl = gtk4::Label::new(Some(&now.format("%A %d/%m/%Y").to_string()));
            d_lbl.add_css_class("qp-muted");
            d_lbl.set_hexpand(true);
            d_lbl.set_halign(gtk4::Align::End);
            c_card.append(&t_lbl);
            c_card.append(&d_lbl);
            self.content_box.append(&c_card);
        }

        // 4. Collapsed Quick Actions (Launcher, Clipboard, Widgets, Settings)
        let any_quick = sec.launcher_mode == SectionMode::Collapsed
            || sec.clipboard_mode == SectionMode::Collapsed
            || sec.widgets_mode == SectionMode::Collapsed
            || sec.settings_mode == SectionMode::Collapsed;
        if any_quick {
            let hdr = gtk4::Label::new(Some("ACCESOS DEL SHELL"));
            hdr.add_css_class("qp-section");
            hdr.set_halign(gtk4::Align::Start);
            self.content_box.append(&hdr);

            let q_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            q_row.add_css_class("qp-card");
            q_row.set_homogeneous(true);

            if sec.launcher_mode == SectionMode::Collapsed {
                let b = gtk4::Button::with_label("Apps");
                b.add_css_class("qp-pill-btn");
                let cb = on_toggle_launcher.clone();
                let w_h = self.win.clone();
                b.connect_clicked(move |_| {
                    w_h.set_visible(false);
                    cb();
                });
                q_row.append(&b);
            }
            if sec.clipboard_mode == SectionMode::Collapsed {
                let b = gtk4::Button::with_label("Copiar");
                b.add_css_class("qp-pill-btn");
                let cb = on_open_clipboard.clone();
                let w_h = self.win.clone();
                b.connect_clicked(move |_| {
                    w_h.set_visible(false);
                    cb(anchor_x, anchor_y_bottom);
                });
                q_row.append(&b);
            }
            if sec.widgets_mode == SectionMode::Collapsed {
                let b = gtk4::Button::with_label("Widgets");
                b.add_css_class("qp-pill-btn");
                let cb = on_open_widgets.clone();
                let w_h = self.win.clone();
                b.connect_clicked(move |_| {
                    w_h.set_visible(false);
                    cb();
                });
                q_row.append(&b);
            }
            if sec.settings_mode == SectionMode::Collapsed {
                let b = gtk4::Button::with_label("Ajustes");
                b.add_css_class("qp-pill-btn");
                let cb = on_open_settings.clone();
                let w_h = self.win.clone();
                b.connect_clicked(move |_| {
                    w_h.set_visible(false);
                    cb();
                });
                q_row.append(&b);
            }
            self.content_box.append(&q_row);
        }

        let dock_res = self.state.borrow().dock_reserved_bottom.max(56);
        let usable_h = (sh - dock_res).max(200);
        if gtk4_layer_shell::is_supported() {
            self.win.set_margin(Edge::Bottom, dock_res);
        }
        self.backdrop_catcher.set_size_request(sw, usable_h);

        let (_, nat) = self.glass.overlay.preferred_size();
        let pw = nat.width().max(304) as f64;
        let ph = (nat.height().max(96) as f64).min((usable_h - 16) as f64);
        let x = (anchor_x as f64 - pw * 0.5).clamp(12.0, (sw as f64 - pw - 12.0).max(12.0));
        let y = (usable_h as f64 - ph - 8.0).clamp(12.0, (usable_h as f64 - ph - 8.0).max(12.0));
        self.anchor.set((x.round() as i32, y.round() as i32));

        self.just_opened.set(true);
        let jo = self.just_opened.clone();
        glib::timeout_add_local_once(Duration::from_millis(280), move || {
            jo.set(false);
        });

        self.glass.sync_style();
        self.bubble.pop_in_at(x, y, pw, ph);
        self.win.present();
    }
}
