use crate::context_menu::GlassContextMenu;
use crate::liquid_glass::{render_liquid_panel_alpha, GlassMaterial, SectionMode, Surface};
use crate::quick_panel::{QuickPanel, QuickTab};
use crate::state::{image_buf_to_texture, trim_heap, SharedState};
use crate::tray::{make_tray_icon_widget, TrayItem, TrayManager};
use chrono::Local;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Floating Liquid Glass overflow drawer opened by clicking the `▴` tab on the taskbar.
/// Houses any sections the user chose to collapse (MiauMouse / GPU Screen Recorder tray apps,
/// System indicators, Clock, Widgets, Launcher, Settings) with full interactivity & 0 idle RAM!
#[derive(Clone)]
pub struct OverflowDrawer {
    win: gtk4::Window,
    content_box: gtk4::Box,
    glass_bg: gtk4::DrawingArea,
    state: SharedState,
    pos: Rc<RefCell<(i32, i32)>>,
    just_opened: Rc<Cell<bool>>,
}

impl OverflowDrawer {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
    ) -> Self {
        let win = gtk4::Window::builder()
            .application(app)
            .title("MiauShell Overflow")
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
            win.set_namespace(Some("miau-overflow-drawer"));
            win.set_layer(Layer::Overlay);
            win.set_anchor(Edge::Left, true);
            win.set_anchor(Edge::Top, true);
            win.set_keyboard_mode(KeyboardMode::OnDemand);
        }

        let pos = Rc::new(RefCell::new((600i32, 480i32)));
        let just_opened = Rc::new(Cell::new(false));
        let tex_cache: Rc<RefCell<Option<((u64, i32, i32, i32, i32), gdk::MemoryTexture)>>> =
            Rc::new(RefCell::new(None));

        let overlay = gtk4::Overlay::new();
        overlay.add_css_class("live-blur-menu");

        let glass_bg = gtk4::DrawingArea::new();
        glass_bg.set_hexpand(true);
        glass_bg.set_vexpand(true);

        {
            let st_d = state.clone();
            let pos_d = pos.clone();
            let cache_d = tex_cache.clone();
            glass_bg.set_draw_func(move |_area, cr, width, height| {
                if width < 4 || height < 4 {
                    return;
                }
                let (mx, my) = *pos_d.borrow();
                let vis_ver = st_d.borrow().visual_version;
                let key = (vis_ver, mx, my, width, height);

                let tex = {
                    let mut cache = cache_d.borrow_mut();
                    if let Some((k, t)) = cache.as_ref() {
                        if *k == key {
                            t.clone()
                        } else {
                            let new_t = render_drawer_tex(&st_d, mx, my, width, height);
                            *cache = Some((key, new_t.clone()));
                            new_t
                        }
                    } else {
                        let new_t = render_drawer_tex(&st_d, mx, my, width, height);
                        *cache = Some((key, new_t.clone()));
                        new_t
                    }
                };

                let snap = gtk4::Snapshot::new();
                snap.append_texture(
                    &tex,
                    &gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
                );
                if let Some(node) = snap.to_node() {
                    node.draw(cr);
                }
            });
        }

        let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        content_box.add_css_class("qp-shell");
        content_box.set_size_request(280, -1);

        overlay.set_child(Some(&glass_bg));
        overlay.add_overlay(&content_box);
        overlay.set_measure_overlay(&content_box, true);
        win.set_child(Some(&overlay));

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

        // Release all child widgets & textures on hide -> 0 idle RAM!
        {
            let cb_h = content_box.clone();
            let cache_h = tex_cache.clone();
            let st_h = state.clone();
            win.connect_hide(move |_| {
                while let Some(c) = cb_h.first_child() {
                    cb_h.remove(&c);
                }
                *cache_h.borrow_mut() = None;
                st_h.borrow_mut().clear_live_menu();
                trim_heap();
            });
        }

        // Follow monitor & theme changes
        {
            let w_m = win.clone();
            let w_v = win.clone();
            let g_v = glass_bg.clone();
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
                if w_v.is_visible() {
                    g_v.queue_draw();
                }
            }));
        }

        Self {
            win,
            content_box,
            glass_bg,
            state,
            pos,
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

        let mut est_h = 34i32;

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
                est_h += 38;
            }
            self.content_box.append(&tray_card);
            est_h += 32;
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
            est_h += 76;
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
            est_h += 48;
        }

        // 4. Collapsed Quick Actions (Launcher, Widgets, Settings)
        let any_quick = sec.launcher_mode == SectionMode::Collapsed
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
            est_h += 62;
        }

        let panel_w = 304;
        let panel_h = est_h.clamp(84, (sh - 96).max(160));
        let x = (anchor_x - panel_w / 2).clamp(12, (sw - panel_w - 12).max(12));
        let y = (anchor_y_bottom - panel_h).clamp(12, (sh - panel_h - 12).max(12));
        *self.pos.borrow_mut() = (x, y);

        if gtk4_layer_shell::is_supported() {
            self.win.set_margin(Edge::Left, x);
            self.win.set_margin(Edge::Top, y);
        }

        // Capture real window pixels right behind the drawer (~2.5 ms, 0 spectacle!)
        let cap_x = (x - 12).max(0);
        let cap_y = (y - 12).max(0);
        let cap_w = ((panel_w + 24).min(sw - cap_x)).max(16) as u32;
        let cap_h = ((panel_h + 64).min(sh - cap_y)).max(16) as u32;
        self.state
            .borrow_mut()
            .capture_live_menu_area(cap_x, cap_y, cap_w, cap_h);

        self.just_opened.set(true);
        let jo = self.just_opened.clone();
        glib::timeout_add_local_once(Duration::from_millis(280), move || {
            jo.set(false);
        });

        self.glass_bg.queue_draw();
        self.win.present();
    }
}

fn render_drawer_tex(
    state: &SharedState,
    mx: i32,
    my: i32,
    width: i32,
    height: i32,
) -> gdk::MemoryTexture {
    let mut st = state.borrow_mut();
    let lg_type = st.config.type_for(Surface::Menus).cloned();
    let mut veil = st.config.veil_rgba(GlassMaterial::Regular);
    veil[3] = veil[3].clamp(0.48, 0.78);
    let (backdrop, sample_x, sample_y, int_a) =
        if let Some((live_pyr, ox, oy)) = st.live_menu_backdrop.clone() {
            (live_pyr, (mx - ox) as f32, (my - oy) as f32, 1.0)
        } else {
            (st.backdrop.clone(), mx as f32, my as f32, 1.0)
        };
    let rendered = render_liquid_panel_alpha(
        &backdrop,
        sample_x,
        sample_y,
        width as u32,
        height as u32,
        20.0,
        lg_type.as_ref(),
        veil,
        int_a,
        &mut st.disp_cache,
    );
    drop(st);
    image_buf_to_texture(&rendered)
}
