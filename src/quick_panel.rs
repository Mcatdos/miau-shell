use crate::bubble_physics::{BubbleDragHandle, BubblePhysicsTuning};
use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::icons::make_themed_icon;
use crate::notifications::NotificationCenter;
use crate::state::{trim_heap, SharedState};
use crate::sys_control::{self, AudioSnapshot, BluetoothSnapshot, NetworkSnapshot, PowerSnapshot};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const PANEL_W: i32 = 410;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickTab {
    Audio,
    Network,
    Power,
    Bluetooth,
    Notifications,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AudioSubTab {
    Devices,
    Applications,
}

#[derive(Clone)]
pub struct QuickPanel {
    win: gtk4::Window,
    backdrop_catcher: gtk4::Box,
    glass: GlassPanel,
    bubble: BubbleDragHandle,
    body_box: gtk4::Box,
    nav_buttons: Rc<RefCell<Vec<(QuickTab, gtk4::Button)>>>,
    active_tab: Rc<Cell<QuickTab>>,
    audio_subtab: Rc<Cell<AudioSubTab>>,
    state: SharedState,
    notifs: NotificationCenter,
    anchor: Rc<Cell<(i32, i32)>>,
    just_opened: Rc<Cell<bool>>,
    on_vis_change: Rc<RefCell<Vec<Rc<dyn Fn(bool)>>>>,
}

impl QuickPanel {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
        notifs: NotificationCenter,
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
            .title("MiauShell Quick Panel")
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
            win.set_namespace(Some("miau-quick-panel"));
            win.set_layer(Layer::Overlay);
            win.set_anchor(Edge::Top, true);
            win.set_anchor(Edge::Bottom, true);
            win.set_anchor(Edge::Left, true);
            win.set_anchor(Edge::Right, true);
            win.set_margin(Edge::Bottom, init_dock);
            win.set_exclusive_zone(-1);
            win.set_keyboard_mode(KeyboardMode::OnDemand);
        }

        let anchor = Rc::new(Cell::new((800i32, 160i32)));
        let just_opened = Rc::new(Cell::new(false));
        let active_tab = Rc::new(Cell::new(QuickTab::Audio));
        let audio_subtab = Rc::new(Cell::new(AudioSubTab::Devices));
        let on_vis_change: Rc<RefCell<Vec<Rc<dyn Fn(bool)>>>> = Rc::new(RefCell::new(Vec::new()));

        let fixed = gtk4::Fixed::new();
        fixed.set_hexpand(true);
        fixed.set_vexpand(true);

        // Zero-RAM CSS click-catcher behind panel -> instant click-outside dismiss!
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
                GlassPanelOptions::popup(22.0),
                Some(Rc::new(move |_w, _h| {
                    let (px, py) = anc_fb.get();
                    (px as f32, py as f32)
                })),
            )
        };

        let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        root_box.add_css_class("qp-shell");
        root_box.set_size_request(PANEL_W, -1);

        // Subtle soap-bubble drag pill indicator at top center
        let drag_pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        drag_pill.add_css_class("qp-drag-pill");
        drag_pill.set_halign(gtk4::Align::Center);
        drag_pill.set_tooltip_text(Some("Arrastra desde arriba para mover este panel"));
        root_box.append(&drag_pill);

        // Top tab strip (Audio | Red | Energía | Bluetooth | Avisos)
        let nav_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        nav_bar.add_css_class("qp-nav-bar");
        nav_bar.set_homogeneous(true);
        let nav_buttons: Rc<RefCell<Vec<(QuickTab, gtk4::Button)>>> =
            Rc::new(RefCell::new(Vec::new()));

        let body_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        body_box.set_hexpand(true);

        root_box.append(&nav_bar);
        root_box.append(&body_box);

        glass.set_content(&root_box);
        fixed.put(&glass.overlay, 800.0, 160.0);
        win.set_child(Some(&fixed));

        // VSync 60/120 FPS soap-bubble drag physics (grab top pill / header bar; clicks <6px still switch tabs!)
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
                (800.0, 160.0),
                BubblePhysicsTuning::popup(),
                move || {
                    let st = st_b.borrow();
                    (
                        st.screen_w as f64,
                        (st.screen_h as f64 - st.dock_reserved_bottom as f64).max(240.0),
                    )
                },
                |x, y, cx, cy, pw, _ph| x >= cx && x <= cx + pw && y >= cy && y <= cy + 62.0,
                Some(Rc::new(move || {
                    glass_d.set_dragging(true);
                })),
                Some(Rc::new(move |cx, cy, w, h, sx, sy, rot| {
                    glass_f.update_drag_pos(cx, cy);
                    crate::kwin_glass_bridge::set_panel_rect(
                        crate::kwin_glass_bridge::SLOT_QUICK_PANEL,
                        crate::kwin_glass_bridge::WIN_QUICK_PANEL,
                        2,
                        cx as f32,
                        cy as f32,
                        w as f32,
                        h as f32,
                        22.0,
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

        let panel = Self {
            win: win.clone(),
            backdrop_catcher,
            glass: glass.clone(),
            bubble,
            body_box: body_box.clone(),
            nav_buttons: nav_buttons.clone(),
            active_tab: active_tab.clone(),
            audio_subtab: audio_subtab.clone(),
            state: state.clone(),
            notifs: notifs.clone(),
            anchor: anchor.clone(),
            just_opened: just_opened.clone(),
            on_vis_change: on_vis_change.clone(),
        };

        // Populate top navigation buttons
        let tabs = [
            (QuickTab::Audio, "audio-volume-high-symbolic", "Audio"),
            (QuickTab::Network, "network-wireless-signal-excellent-symbolic", "Red"),
            (QuickTab::Power, "battery-good-symbolic", "Energía"),
            (QuickTab::Bluetooth, "bluetooth-active-symbolic", "BT"),
            (QuickTab::Notifications, "preferences-desktop-notification-symbolic", "Avisos"),
        ];
        for (tab, icon, label) in tabs {
            let btn = gtk4::Button::new();
            btn.add_css_class("qp-nav-btn");
            let b_in = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
            b_in.set_halign(gtk4::Align::Center);
            let ic = gtk4::Image::from_icon_name(icon);
            ic.set_pixel_size(15);
            let lb = gtk4::Label::new(Some(label));
            lb.add_css_class("qp-nav-label");
            b_in.append(&ic);
            b_in.append(&lb);
            btn.set_child(Some(&b_in));

            let p_c = panel.clone();
            btn.connect_clicked(move |_| {
                p_c.switch_tab(tab);
            });
            nav_bar.append(&btn);
            nav_buttons.borrow_mut().push((tab, btn));
        }

        // Escape dismisses quick panel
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

        // Dismiss when clicking outside to another app (unless focus moved to our own dropdown popover)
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
                        // Don't close if focus went to a GTK popover/child menu inside this app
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

        {
            let st_s = state.clone();
            let ov_s = on_vis_change.clone();
            win.connect_show(move |_| {
                st_s.borrow_mut().quick_panel_visible = true;
                for cb in ov_s.borrow().clone() {
                    cb(true);
                }
            });
        }

        {
            let body_h = body_box.clone();
            let st_h = state.clone();
            let ov_h = on_vis_change.clone();
            let glass_h = glass.clone();
            let bub_h = panel.bubble.clone();
            win.connect_hide(move |_| {
                bub_h.cancel_anim();
                st_h.borrow_mut().quick_panel_visible = false;
                crate::kwin_glass_bridge::clear_slot(crate::kwin_glass_bridge::SLOT_QUICK_PANEL);
                while let Some(c) = body_h.first_child() {
                    body_h.remove(&c);
                }
                glass_h.set_dragging(false);
                glass_h.clear_cache();
                for cb in ov_h.borrow().clone() {
                    cb(false);
                }
                trim_heap();
            });
        }

        // Refresh notifications tab live when a new notification arrives while open
        {
            let p_n = panel.clone();
            notifs.connect_changed(move || {
                if p_n.is_visible() && p_n.active_tab.get() == QuickTab::Notifications {
                    p_n.render_current_tab(false);
                }
            });
        }

        // React to monitor or visual config changes
        {
            let w_m = win.clone();
            let g_c = glass.clone();
            let st_c = state.clone();
            let mut st = state.borrow_mut();
            st.on_monitor_change.push(Rc::new(move |mon| {
                if gtk4_layer_shell::is_supported() {
                    w_m.set_visible(false);
                    w_m.set_monitor(Some(mon));
                }
            }));
            let w_v = win.clone();
            st.on_change.push(Rc::new(move || {
                let dark = st_c.borrow().config.dark;
                if dark {
                    w_v.remove_css_class("light-glass-text");
                } else {
                    w_v.add_css_class("light-glass-text");
                }
                g_c.sync_style();
            }));
        }

        panel
    }

    pub fn connect_visibility_changed(&self, cb: impl Fn(bool) + 'static) {
        self.on_vis_change.borrow_mut().push(Rc::new(cb));
    }

    pub fn is_visible(&self) -> bool {
        self.win.is_visible()
    }

    pub fn hide(&self) {
        self.win.set_visible(false);
    }

    pub fn toggle_at(&self, tab: QuickTab, anchor_x: i32, anchor_y_bottom: i32) {
        if self.win.is_visible() && self.active_tab.get() == tab {
            self.win.set_visible(false);
            return;
        }
        self.show_at(tab, anchor_x, anchor_y_bottom);
    }

    pub fn show_at(&self, tab: QuickTab, anchor_x: i32, _anchor_y_bottom: i32) {
        self.active_tab.set(tab);
        if tab == QuickTab::Notifications {
            self.notifs.mark_all_read();
        }

        let (sw, sh, dock_res, dark) = {
            let st = self.state.borrow();
            (
                st.screen_w as i32,
                st.screen_h as i32,
                st.dock_reserved_bottom.max(56),
                st.config.dark,
            )
        };
        if dark {
            self.win.remove_css_class("light-glass-text");
        } else {
            self.win.add_css_class("light-glass-text");
        }

        let usable_h = (sh - dock_res).max(240);
        if gtk4_layer_shell::is_supported() {
            self.win.set_margin(Edge::Bottom, dock_res);
        }
        self.backdrop_catcher.set_size_request(sw, usable_h);

        self.just_opened.set(true);
        let jo = self.just_opened.clone();
        glib::timeout_add_local_once(Duration::from_millis(320), move || {
            jo.set(false);
        });

        self.update_nav_styles();
        self.render_current_tab(false);

        let (_, nat) = self.glass.overlay.preferred_size();
        let pw = nat.width().max(PANEL_W + 28) as f64;
        let ph = (nat.height().max(260) as f64).min((usable_h - 16) as f64);
        let x = (anchor_x as f64 - pw * 0.5).clamp(12.0, (sw as f64 - pw - 12.0).max(12.0));
        let y = (usable_h as f64 - ph - 8.0).clamp(12.0, (usable_h as f64 - ph - 8.0).max(12.0));
        self.anchor.set((x.round() as i32, y.round() as i32));

        self.glass.sync_style();
        self.bubble.pop_in_at(x, y, pw, ph);
        self.win.present();
    }

    fn switch_tab(&self, tab: QuickTab) {
        self.active_tab.set(tab);
        if tab == QuickTab::Notifications {
            self.notifs.mark_all_read();
        }
        self.update_nav_styles();
        self.render_current_tab(false);
        self.glass.queue_draw();

        // Keep panel smoothly resting above the taskbar when tab height changes (unless user dragged it!)
        let p_c = self.clone();
        glib::idle_add_local_once(move || {
            if !p_c.win.is_visible() {
                return;
            }
            let (sw, sh, dock_res) = {
                let st = p_c.state.borrow();
                (
                    st.screen_w as f64,
                    st.screen_h as f64,
                    st.dock_reserved_bottom.max(56) as f64,
                )
            };
            let usable_h = (sh - dock_res).max(240.0);
            let (_, nat) = p_c.glass.overlay.preferred_size();
            let pw = nat.width().max(PANEL_W + 28) as f64;
            let ph = (nat.height().max(220) as f64).min((usable_h - 16.0).max(160.0));
            let (cur_x, cur_y) = p_c.bubble.pos();
            let nx = cur_x.clamp(12.0, (sw - pw - 12.0).max(12.0));
            let ny = if p_c.bubble.was_moved_by_user() {
                cur_y.clamp(12.0, (usable_h - ph - 8.0).max(12.0))
            } else {
                (usable_h - ph - 8.0).max(12.0)
            };
            p_c.anchor.set((nx.round() as i32, ny.round() as i32));
            p_c.bubble.glide_to(nx, ny, pw, ph);
        });
    }

    fn update_nav_styles(&self) {
        let cur = self.active_tab.get();
        for (t, btn) in self.nav_buttons.borrow().iter() {
            if *t == cur {
                btn.add_css_class("qp-nav-active");
            } else {
                btn.remove_css_class("qp-nav-active");
            }
        }
    }

    fn clear_body(&self) {
        while let Some(c) = self.body_box.first_child() {
            self.body_box.remove(&c);
        }
    }

    fn render_current_tab(&self, force_rescan: bool) {
        self.clear_body();
        match self.active_tab.get() {
            QuickTab::Audio => self.load_audio_tab(),
            QuickTab::Network => self.load_network_tab(force_rescan),
            QuickTab::Power => self.load_power_tab(),
            QuickTab::Bluetooth => self.load_bluetooth_tab(),
            QuickTab::Notifications => self.load_notifications_tab(),
        }
    }

    /// For reloads that arrive late: the user may have switched tab or closed the panel meanwhile.
    fn reload_if_active(&self, tab: QuickTab) {
        if self.is_visible() && self.active_tab.get() == tab {
            self.render_current_tab(false);
        }
    }

    fn show_loading(&self, msg: &str) {
        self.clear_body();
        let lbl = gtk4::Label::new(Some(msg));
        lbl.add_css_class("qp-muted");
        lbl.set_margin_top(24);
        lbl.set_margin_bottom(24);
        self.body_box.append(&lbl);
    }

    // ═══════════════════════════════════════════════════════════════════════════
    //  TAB 1: AUDIO (Dispositivos + Aplicaciones con volumen y salida individual)
    // ═══════════════════════════════════════════════════════════════════════════

    fn load_audio_tab(&self) {
        self.show_loading("Cargando dispositivos y aplicaciones de audio...");
        let panel = self.clone();
        let (tx, rx) = std::sync::mpsc::channel::<AudioSnapshot>();
        std::thread::spawn(move || {
            let _ = tx.send(sys_control::fetch_audio_snapshot());
        });
        glib::timeout_add_local(Duration::from_millis(25), move || {
            match rx.try_recv() {
                Ok(snap) => {
                    if panel.is_visible() && panel.active_tab.get() == QuickTab::Audio {
                        panel.build_audio_ui(snap);
                    }
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(_) => glib::ControlFlow::Break,
            }
        });
    }

    fn build_audio_ui(&self, snap: AudioSnapshot) {
        self.clear_body();

        // Sub-tabs header: [ Dispositivos ] [ Aplicaciones (N) ] + Refresh
        let sub_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let seg = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        seg.add_css_class("qp-seg-bar");
        seg.set_hexpand(true);
        seg.set_homogeneous(true);

        let dev_btn = gtk4::Button::with_label("Dispositivos");
        dev_btn.add_css_class("qp-seg-btn");
        let apps_label = if snap.app_streams.is_empty() {
            "Aplicaciones".to_string()
        } else {
            format!("Aplicaciones ({})", snap.app_streams.len())
        };
        let apps_btn = gtk4::Button::with_label(&apps_label);
        apps_btn.add_css_class("qp-seg-btn");

        if self.audio_subtab.get() == AudioSubTab::Devices {
            dev_btn.add_css_class("qp-seg-active");
        } else {
            apps_btn.add_css_class("qp-seg-active");
        }

        {
            let p = self.clone();
            dev_btn.connect_clicked(move |_| {
                p.audio_subtab.set(AudioSubTab::Devices);
                p.load_audio_tab();
            });
        }
        {
            let p = self.clone();
            apps_btn.connect_clicked(move |_| {
                p.audio_subtab.set(AudioSubTab::Applications);
                p.load_audio_tab();
            });
        }

        seg.append(&dev_btn);
        seg.append(&apps_btn);
        sub_row.append(&seg);

        let ref_btn = gtk4::Button::new();
        ref_btn.add_css_class("qp-icon-btn");
        ref_btn.set_icon_name("view-refresh-symbolic");
        ref_btn.set_tooltip_text(Some("Actualizar dispositivos y apps de audio"));
        {
            let p = self.clone();
            ref_btn.connect_clicked(move |_| p.load_audio_tab());
        }
        sub_row.append(&ref_btn);
        self.body_box.append(&sub_row);

        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .min_content_height(330)
            .max_content_height(360)
            .build();
        scroll.add_css_class("qp-scroll");

        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        list.set_margin_end(4);

        match self.audio_subtab.get() {
            AudioSubTab::Devices => {
                // Output devices (Sinks)
                let out_hdr = gtk4::Label::new(Some("SALIDA DE AUDIO (BOCINAS / AUDÍFONOS)"));
                out_hdr.add_css_class("qp-section");
                out_hdr.set_halign(gtk4::Align::Start);
                list.append(&out_hdr);

                if snap.sinks.is_empty() {
                    let e = gtk4::Label::new(Some("No se detectaron salidas de audio."));
                    e.add_css_class("qp-muted");
                    list.append(&e);
                }

                for sink in &snap.sinks {
                    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
                    card.add_css_class("qp-card");
                    if sink.is_default {
                        card.add_css_class("qp-card-active");
                    }

                    let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                    let radio_btn = gtk4::Button::with_label(if sink.is_default { "●" } else { "○" });
                    radio_btn.add_css_class("qp-radio-btn");
                    if sink.is_default {
                        radio_btn.add_css_class("qp-radio-on");
                    }
                    radio_btn.set_tooltip_text(Some("Usar como salida predeterminada"));
                    {
                        let sname = sink.name.clone();
                        let p = self.clone();
                        radio_btn.connect_clicked(move |_| {
                            sys_control::set_default_sink(&sname);
                            let p2 = p.clone();
                            glib::timeout_add_local_once(Duration::from_millis(140), move || {
                                p2.reload_if_active(QuickTab::Audio);
                            });
                        });
                    }
                    top.append(&radio_btn);

                    let ic = make_themed_icon(&sink.icon_name, 20);
                    top.append(&ic);

                    let title_col = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                    title_col.set_hexpand(true);
                    let name_lbl = gtk4::Label::new(Some(&sink.description));
                    name_lbl.add_css_class("qp-item-title");
                    name_lbl.set_halign(gtk4::Align::Start);
                    name_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    title_col.append(&name_lbl);
                    if let Some(ref pd) = sink.port_desc {
                        let sub = gtk4::Label::new(Some(pd));
                        sub.add_css_class("qp-muted-sm");
                        sub.set_halign(gtk4::Align::Start);
                        sub.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                        title_col.append(&sub);
                    }
                    top.append(&title_col);
                    card.append(&top);

                    // Volume row: mute button + slider + percentage
                    let vol_row = build_volume_slider_row(
                        sink.volume_pct,
                        sink.muted,
                        false,
                        {
                            let sname = sink.name.clone();
                            move |pct| sys_control::set_sink_volume(&sname, pct)
                        },
                        {
                            let sname = sink.name.clone();
                            move || sys_control::toggle_sink_mute(&sname)
                        },
                    );
                    card.append(&vol_row);
                    list.append(&card);
                }

                // Input devices (Microphones)
                if !snap.sources.is_empty() {
                    let in_hdr = gtk4::Label::new(Some("ENTRADA (MICRÓFONOS)"));
                    in_hdr.add_css_class("qp-section");
                    in_hdr.set_halign(gtk4::Align::Start);
                    in_hdr.set_margin_top(6);
                    list.append(&in_hdr);

                    for src in &snap.sources {
                        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
                        card.add_css_class("qp-card");
                        if src.is_default {
                            card.add_css_class("qp-card-active");
                        }

                        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                        let radio_btn =
                            gtk4::Button::with_label(if src.is_default { "●" } else { "○" });
                        radio_btn.add_css_class("qp-radio-btn");
                        if src.is_default {
                            radio_btn.add_css_class("qp-radio-on");
                        }
                        radio_btn.set_tooltip_text(Some("Usar como micrófono predeterminado"));
                        {
                            let sname = src.name.clone();
                            let p = self.clone();
                            radio_btn.connect_clicked(move |_| {
                                sys_control::set_default_source(&sname);
                                let p2 = p.clone();
                                glib::timeout_add_local_once(Duration::from_millis(140), move || {
                                    p2.reload_if_active(QuickTab::Audio);
                                });
                            });
                        }
                        top.append(&radio_btn);

                        let ic = make_themed_icon(&src.icon_name, 18);
                        top.append(&ic);

                        let name_lbl = gtk4::Label::new(Some(&src.description));
                        name_lbl.add_css_class("qp-item-title");
                        name_lbl.set_halign(gtk4::Align::Start);
                        name_lbl.set_hexpand(true);
                        name_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                        top.append(&name_lbl);
                        card.append(&top);

                        let vol_row = build_volume_slider_row(
                            src.volume_pct,
                            src.muted,
                            true,
                            {
                                let sname = src.name.clone();
                                move |pct| sys_control::set_source_volume(&sname, pct)
                            },
                            {
                                let sname = src.name.clone();
                                move || sys_control::toggle_source_mute(&sname)
                            },
                        );
                        card.append(&vol_row);
                        list.append(&card);
                    }
                }
            }
            AudioSubTab::Applications => {
                let hdr = gtk4::Label::new(Some("VOLUMEN Y SALIDA INDIVIDUAL POR APP"));
                hdr.add_css_class("qp-section");
                hdr.set_halign(gtk4::Align::Start);
                list.append(&hdr);

                if snap.app_streams.is_empty() {
                    let empty_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
                    empty_card.add_css_class("qp-card");
                    let l1 = gtk4::Label::new(Some("Ninguna aplicación está reproduciendo audio ahora"));
                    l1.add_css_class("qp-item-title");
                    l1.set_wrap(true);
                    let l2 = gtk4::Label::new(Some(
                        "Reproduce audio en Discord, Brave, Spotify o un juego y aquí podrás ajustar su volumen y elegir su salida individual.",
                    ));
                    l2.add_css_class("qp-muted");
                    l2.set_wrap(true);
                    l2.set_max_width_chars(44);
                    empty_card.append(&l1);
                    empty_card.append(&l2);
                    list.append(&empty_card);
                }

                // Prepare sink names & descriptions for the per-app output selector
                let sink_labels: Vec<String> = snap
                    .sinks
                    .iter()
                    .map(|s| match &s.port_desc {
                        Some(p) if !s.description.contains(p) => format!("{} ({})", s.description, p),
                        _ => s.description.clone(),
                    })
                    .collect();
                let sink_str_refs: Vec<&str> = sink_labels.iter().map(|s| s.as_str()).collect();
                let sink_names: Vec<String> = snap.sinks.iter().map(|s| s.name.clone()).collect();
                let sink_indices: Vec<u32> = snap.sinks.iter().map(|s| s.index).collect();

                for stream in &snap.app_streams {
                    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
                    card.add_css_class("qp-card");

                    let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                    let ic = make_themed_icon(&stream.icon_name, 22);
                    top.append(&ic);

                    let tcol = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                    tcol.set_hexpand(true);
                    let app_lbl = gtk4::Label::new(Some(&stream.app_name));
                    app_lbl.add_css_class("qp-item-title");
                    app_lbl.set_halign(gtk4::Align::Start);
                    app_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    tcol.append(&app_lbl);

                    if !stream.media_name.is_empty() && stream.media_name != stream.app_name {
                        let sub = gtk4::Label::new(Some(&stream.media_name));
                        sub.add_css_class("qp-muted-sm");
                        sub.set_halign(gtk4::Align::Start);
                        sub.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                        tcol.append(&sub);
                    }
                    top.append(&tcol);
                    card.append(&top);

                    // Per-app output device selector (e.g., Discord -> BIGFOOT, Brave -> Intel Headphones!)
                    if !sink_str_refs.is_empty() {
                        let route_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                        let out_lbl = gtk4::Label::new(Some("Salida:"));
                        out_lbl.add_css_class("qp-muted-sm");
                        route_row.append(&out_lbl);

                        let dd = gtk4::DropDown::from_strings(&sink_str_refs);
                        dd.add_css_class("qp-dropdown");
                        dd.set_hexpand(true);
                        if let Some(pos) = sink_indices.iter().position(|&idx| idx == stream.sink_index) {
                            dd.set_selected(pos as u32);
                        }
                        {
                            let idx = stream.index;
                            let names_c = sink_names.clone();
                            let jo_c = self.just_opened.clone();
                            dd.connect_selected_notify(move |d| {
                                // Keep panel alive briefly while dropdown popover closes
                                jo_c.set(true);
                                let jo2 = jo_c.clone();
                                glib::timeout_add_local_once(Duration::from_millis(250), move || {
                                    jo2.set(false);
                                });
                                let sel = d.selected() as usize;
                                if let Some(target_sink) = names_c.get(sel) {
                                    sys_control::move_app_to_sink(idx, target_sink);
                                }
                            });
                        }
                        route_row.append(&dd);
                        card.append(&route_row);
                    }

                    // Individual volume slider + mute
                    let vol_row = build_volume_slider_row(
                        stream.volume_pct,
                        stream.muted,
                        false,
                        {
                            let idx = stream.index;
                            move |pct| sys_control::set_app_volume(idx, pct)
                        },
                        {
                            let idx = stream.index;
                            move || sys_control::toggle_app_mute(idx)
                        },
                    );
                    card.append(&vol_row);
                    list.append(&card);
                }
            }
        }

        scroll.set_child(Some(&list));
        self.body_box.append(&scroll);
    }

    // ═══════════════════════════════════════════════════════════════════════════
    //  TAB 2: NETWORK (Wi-Fi + Ethernet)
    // ═══════════════════════════════════════════════════════════════════════════

    fn load_network_tab(&self, rescan: bool) {
        self.show_loading(if rescan {
            "Escaneando redes Wi-Fi cercanas..."
        } else {
            "Cargando estado de red..."
        });
        let panel = self.clone();
        let (tx, rx) = std::sync::mpsc::channel::<NetworkSnapshot>();
        std::thread::spawn(move || {
            let _ = tx.send(sys_control::fetch_network_snapshot(rescan));
        });
        glib::timeout_add_local(Duration::from_millis(30), move || {
            match rx.try_recv() {
                Ok(snap) => {
                    if panel.is_visible() && panel.active_tab.get() == QuickTab::Network {
                        panel.build_network_ui(snap);
                    }
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(_) => glib::ControlFlow::Break,
            }
        });
    }

    fn build_network_ui(&self, snap: NetworkSnapshot) {
        self.clear_body();

        // Status header + Wi-Fi master switch + Rescan
        let hdr_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        hdr_card.add_css_class("qp-card");

        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let tcol = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
        tcol.set_hexpand(true);
        let title = gtk4::Label::new(Some(&snap.active_summary));
        title.add_css_class("qp-item-title");
        title.set_halign(gtk4::Align::Start);
        title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        tcol.append(&title);

        if !snap.ip_address.is_empty() {
            let ip = gtk4::Label::new(Some(&format!("IP local: {}", snap.ip_address)));
            ip.add_css_class("qp-muted-sm");
            ip.set_halign(gtk4::Align::Start);
            tcol.append(&ip);
        }
        top.append(&tcol);

        let wifi_lbl = gtk4::Label::new(Some("Wi-Fi"));
        wifi_lbl.add_css_class("qp-muted-sm");
        top.append(&wifi_lbl);

        let wifi_sw = gtk4::Switch::new();
        wifi_sw.set_active(snap.wifi_enabled);
        wifi_sw.set_valign(gtk4::Align::Center);
        {
            let p = self.clone();
            wifi_sw.connect_state_set(move |_, active| {
                sys_control::set_wifi_enabled(active);
                let p2 = p.clone();
                glib::timeout_add_local_once(Duration::from_millis(600), move || {
                    if p2.is_visible() && p2.active_tab.get() == QuickTab::Network {
                        p2.load_network_tab(false);
                    }
                });
                glib::Propagation::Proceed
            });
        }
        top.append(&wifi_sw);

        let scan_btn = gtk4::Button::new();
        scan_btn.add_css_class("qp-icon-btn");
        scan_btn.set_icon_name("view-refresh-symbolic");
        scan_btn.set_tooltip_text(Some("Escanear redes Wi-Fi"));
        {
            let p = self.clone();
            scan_btn.connect_clicked(move |_| p.load_network_tab(true));
        }
        top.append(&scan_btn);
        hdr_card.append(&top);

        // Active interfaces quick disconnect
        for dev in &snap.devices {
            if dev.state == "connected" {
                let drow = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                let ic = gtk4::Image::from_icon_name(if dev.kind == "ethernet" {
                    "network-wired-symbolic"
                } else {
                    "network-wireless-signal-excellent-symbolic"
                });
                ic.set_pixel_size(15);
                drow.append(&ic);
                let dl = gtk4::Label::new(Some(&format!("{} ({})", dev.connection, dev.device)));
                dl.add_css_class("qp-body");
                dl.set_halign(gtk4::Align::Start);
                dl.set_hexpand(true);
                dl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                drow.append(&dl);

                let disc = gtk4::Button::with_label("Desconectar");
                disc.add_css_class("qp-pill-btn");
                {
                    let dname = dev.device.clone();
                    let p = self.clone();
                    disc.connect_clicked(move |_| {
                        sys_control::disconnect_device(&dname);
                        let p2 = p.clone();
                        glib::timeout_add_local_once(Duration::from_millis(450), move || {
                            p2.reload_if_active(QuickTab::Network);
                        });
                    });
                }
                drow.append(&disc);
                hdr_card.append(&drow);
            }
        }
        self.body_box.append(&hdr_card);

        // Feedback label (for password prompts / connection errors)
        let status_lbl = gtk4::Label::new(None);
        status_lbl.add_css_class("qp-muted");
        status_lbl.set_halign(gtk4::Align::Start);
        status_lbl.set_wrap(true);
        status_lbl.set_visible(false);
        self.body_box.append(&status_lbl);

        // Optional inline password prompt box (hidden until needed)
        let pw_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        pw_box.add_css_class("qp-card");
        pw_box.set_visible(false);
        let pw_entry = gtk4::PasswordEntry::new();
        pw_entry.set_hexpand(true);
        pw_entry.set_show_peek_icon(true);
        pw_entry.set_placeholder_text(Some("Contraseña Wi-Fi..."));
        let pw_connect_btn = gtk4::Button::with_label("Conectar");
        pw_connect_btn.add_css_class("qp-accent-btn");
        let target_ssid: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
        {
            let ssid_c = target_ssid.clone();
            let entry_w = pw_entry.downgrade();
            let st_w = status_lbl.downgrade();
            let pb_w = pw_box.downgrade();
            let p = self.clone();
            let do_connect = Rc::new(move || {
                let s = ssid_c.borrow().clone();
                let Some(entry_c) = entry_w.upgrade() else {
                    return;
                };
                let pw = entry_c.text().to_string();
                if s.is_empty() {
                    return;
                }
                if let Some(st_l) = st_w.upgrade() {
                    st_l.set_text(&format!("Conectando a {s}..."));
                    st_l.set_visible(true);
                }
                let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
                sys_control::connect_wifi_async(s, Some(pw), move |r| {
                    let _ = tx.send(r);
                });
                let st_w2 = st_w.clone();
                let pb_w2 = pb_w.clone();
                let p2 = p.clone();
                glib::timeout_add_local(Duration::from_millis(40), move || match rx.try_recv() {
                    Ok(Ok(())) => {
                        if let Some(pb2) = pb_w2.upgrade() {
                            pb2.set_visible(false);
                        }
                        if let Some(st_l2) = st_w2.upgrade() {
                            st_l2.set_text("Conectado correctamente");
                        }
                        p2.reload_if_active(QuickTab::Network);
                        glib::ControlFlow::Break
                    }
                    Ok(Err(e)) => {
                        if let Some(st_l2) = st_w2.upgrade() {
                            st_l2.set_text(&e);
                            st_l2.set_visible(true);
                        }
                        glib::ControlFlow::Break
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    Err(_) => glib::ControlFlow::Break,
                });
            });
            let dc1 = do_connect.clone();
            pw_connect_btn.connect_clicked(move |_| dc1());
            let dc2 = do_connect;
            pw_entry.connect_activate(move |_| dc2());
        }
        pw_box.append(&pw_entry);
        pw_box.append(&pw_connect_btn);
        self.body_box.append(&pw_box);

        // Available Wi-Fi networks list
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .min_content_height(240)
            .max_content_height(270)
            .build();
        scroll.add_css_class("qp-scroll");

        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 5);
        list.set_margin_end(4);

        if !snap.wifi_enabled {
            let off = gtk4::Label::new(Some("El Wi-Fi está desactivado."));
            off.add_css_class("qp-muted");
            list.append(&off);
        } else if snap.wifi_networks.is_empty() {
            let empty = gtk4::Label::new(Some("No se encontraron redes Wi-Fi. Pulsa el botón actualizar."));
            empty.add_css_class("qp-muted");
            empty.set_wrap(true);
            list.append(&empty);
        } else {
            for net in &snap.wifi_networks {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                row.add_css_class("qp-row-item");
                if net.in_use {
                    row.add_css_class("qp-card-active");
                }

                let sig_icon = if net.signal >= 75 {
                    "network-wireless-signal-excellent-symbolic"
                } else if net.signal >= 50 {
                    "network-wireless-signal-good-symbolic"
                } else if net.signal >= 25 {
                    "network-wireless-signal-ok-symbolic"
                } else {
                    "network-wireless-signal-weak-symbolic"
                };
                let ic = gtk4::Image::from_icon_name(sig_icon);
                ic.set_pixel_size(18);
                row.append(&ic);

                let col = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                col.set_hexpand(true);
                let name = gtk4::Label::new(Some(&net.ssid));
                name.add_css_class("qp-item-title");
                name.set_halign(gtk4::Align::Start);
                name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                col.append(&name);

                let sec_txt = if net.security.is_empty() {
                    format!("Abierta · {}%", net.signal)
                } else {
                    format!("{} · {}%", net.security, net.signal)
                };
                let sub = gtk4::Label::new(Some(&sec_txt));
                sub.add_css_class("qp-muted-sm");
                sub.set_halign(gtk4::Align::Start);
                col.append(&sub);
                row.append(&col);

                if net.in_use {
                    let tag = gtk4::Label::new(Some("Conectada"));
                    tag.add_css_class("qp-badge-ok");
                    row.append(&tag);
                } else {
                    let btn = gtk4::Button::with_label("Conectar");
                    btn.add_css_class("qp-pill-btn");
                    let ssid = net.ssid.clone();
                    let secured = !net.security.is_empty();
                    let st_l = status_lbl.clone();
                    let pb = pw_box.clone();
                    let pe = pw_entry.clone();
                    let ts = target_ssid.clone();
                    let p = self.clone();
                    btn.connect_clicked(move |_| {
                        st_l.set_text(&format!("Conectando a {ssid}..."));
                        st_l.set_visible(true);
                        let s_for_err = ssid.clone();
                        let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
                        sys_control::connect_wifi_async(ssid.clone(), None, move |r| {
                            let _ = tx.send(r);
                        });
                        let st_l2 = st_l.clone();
                        let pb2 = pb.clone();
                        let pe2 = pe.clone();
                        let ts2 = ts.clone();
                        let p2 = p.clone();
                        glib::timeout_add_local(Duration::from_millis(40), move || {
                            match rx.try_recv() {
                                Ok(Ok(())) => {
                                    st_l2.set_visible(false);
                                    p2.reload_if_active(QuickTab::Network);
                                    glib::ControlFlow::Break
                                }
                                Ok(Err(e)) => {
                                    if secured {
                                        *ts2.borrow_mut() = s_for_err.clone();
                                        pe2.set_text("");
                                        pe2.set_placeholder_text(Some(&format!(
                                            "Contraseña para {s_for_err}..."
                                        )));
                                        pb2.set_visible(true);
                                        pe2.grab_focus();
                                        st_l2.set_text("Introduce la contraseña para esta red:");
                                    } else {
                                        st_l2.set_text(&e);
                                    }
                                    st_l2.set_visible(true);
                                    glib::ControlFlow::Break
                                }
                                Err(std::sync::mpsc::TryRecvError::Empty) => {
                                    glib::ControlFlow::Continue
                                }
                                Err(_) => glib::ControlFlow::Break,
                            }
                        });
                    });
                    row.append(&btn);
                }

                list.append(&row);
            }
        }

        scroll.set_child(Some(&list));
        self.body_box.append(&scroll);
    }

    // ═══════════════════════════════════════════════════════════════════════════
    //  TAB 3: POWER (Batería + Modos de Rendimiento + Brillo + Sesión)
    // ═══════════════════════════════════════════════════════════════════════════

    fn load_power_tab(&self) {
        self.show_loading("Cargando energía y modos de rendimiento...");
        let panel = self.clone();
        let (tx, rx) = std::sync::mpsc::channel::<PowerSnapshot>();
        std::thread::spawn(move || {
            let _ = tx.send(sys_control::fetch_power_snapshot());
        });
        glib::timeout_add_local(Duration::from_millis(25), move || match rx.try_recv() {
            Ok(snap) => {
                if panel.is_visible() && panel.active_tab.get() == QuickTab::Power {
                    panel.build_power_ui(snap);
                }
                glib::ControlFlow::Break
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(_) => glib::ControlFlow::Break,
        });
    }

    fn build_power_ui(&self, snap: PowerSnapshot) {
        self.clear_body();

        // 1. Battery card
        let bat_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        bat_card.add_css_class("qp-card");
        let btop = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let charging = snap.battery.status.eq_ignore_ascii_case("charging")
            || snap.battery.status.eq_ignore_ascii_case("full")
            || snap.battery.ac_online;
        let bic = gtk4::Image::from_icon_name(sys_control::battery_icon_name(
            snap.battery.capacity,
            charging,
        ));
        bic.set_pixel_size(28);
        btop.append(&bic);

        let bcol = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
        bcol.set_hexpand(true);
        let title_txt = if snap.battery.present {
            format!("Batería · {}%", snap.battery.capacity)
        } else {
            "Alimentación por corriente AC".into()
        };
        let btitle = gtk4::Label::new(Some(&title_txt));
        btitle.add_css_class("qp-title-sm");
        btitle.set_halign(gtk4::Align::Start);
        bcol.append(&btitle);

        let st_es = match snap.battery.status.as_str() {
            "Charging" => "Cargando",
            "Discharging" => "Usando batería",
            "Full" => "Carga completa",
            "Not charging" => "Conectado (sin cargar)",
            other => other,
        };
        let sub_txt = match snap.battery.power_watts {
            Some(w) if w > 0.1 => format!("{st_es} · {:.1} W", w),
            _ => st_es.to_string(),
        };
        let bsub = gtk4::Label::new(Some(&sub_txt));
        bsub.add_css_class("qp-muted");
        bsub.set_halign(gtk4::Align::Start);
        bcol.append(&bsub);
        btop.append(&bcol);
        bat_card.append(&btop);

        if snap.battery.present {
            let pb = gtk4::ProgressBar::new();
            pb.add_css_class("qp-bat-bar");
            pb.set_fraction((snap.battery.capacity as f64 / 100.0).clamp(0.0, 1.0));
            bat_card.append(&pb);
        }
        self.body_box.append(&bat_card);

        // 2. Performance Modes (power-saver / balanced / performance)
        let perf_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        perf_card.add_css_class("qp-card");
        let phdr = gtk4::Label::new(Some("MODO DE RENDIMIENTO"));
        phdr.add_css_class("qp-section");
        phdr.set_halign(gtk4::Align::Start);
        perf_card.append(&phdr);

        let prof_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        prof_row.set_homogeneous(true);
        let prof_defs = [
            ("power-saver", "🍃", "Ahorro"),
            ("balanced", "⚖️", "Equilibrado"),
            ("performance", "🚀", "Rendimiento"),
        ];
        for (key, emoji, label) in prof_defs {
            if !snap.profiles.iter().any(|p| p == key) {
                continue;
            }
            let btn = gtk4::Button::new();
            btn.add_css_class("qp-mode-btn");
            if snap.active_profile == key {
                btn.add_css_class("qp-mode-active");
            }
            let vb = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
            vb.set_halign(gtk4::Align::Center);
            let em = gtk4::Label::new(Some(emoji));
            em.add_css_class("qp-mode-emoji");
            let lb = gtk4::Label::new(Some(label));
            lb.add_css_class("qp-mode-label");
            vb.append(&em);
            vb.append(&lb);
            btn.set_child(Some(&vb));

            let key_s = key.to_string();
            let p = self.clone();
            btn.connect_clicked(move |_| {
                sys_control::set_power_profile(&key_s);
                let p2 = p.clone();
                glib::timeout_add_local_once(Duration::from_millis(160), move || {
                    p2.reload_if_active(QuickTab::Power);
                });
            });
            prof_row.append(&btn);
        }
        perf_card.append(&prof_row);
        self.body_box.append(&perf_card);

        // 3. Display Brightness slider
        if let Some(br) = snap.brightness_pct {
            let br_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
            br_card.add_css_class("qp-card");
            let bhdr = gtk4::Label::new(Some("BRILLO DE PANTALLA"));
            bhdr.add_css_class("qp-section");
            bhdr.set_halign(gtk4::Align::Start);
            br_card.append(&bhdr);

            let brow = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            let bic = gtk4::Image::from_icon_name("display-brightness-symbolic");
            bic.set_pixel_size(18);
            brow.append(&bic);

            let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 5.0, 100.0, 1.0);
            scale.add_css_class("qp-slider");
            scale.set_hexpand(true);
            scale.set_draw_value(false);
            scale.set_value(br as f64);

            let pct_lbl = gtk4::Label::new(Some(&format!("{br}%")));
            pct_lbl.add_css_class("qp-pct");
            pct_lbl.set_width_chars(4);
            pct_lbl.set_xalign(1.0);

            {
                let pl = pct_lbl.downgrade();
                let pending_br = Rc::new(Cell::new(br));
                let br_gen = Rc::new(Cell::new(0u64));
                scale.connect_value_changed(move |s| {
                    let v = s.value().round() as u32;
                    if let Some(lbl) = pl.upgrade() {
                        lbl.set_text(&format!("{v}%"));
                    }
                    pending_br.set(v);
                    let g = br_gen.get().wrapping_add(1);
                    br_gen.set(g);
                    let pb = pending_br.clone();
                    let bg = br_gen.clone();
                    glib::timeout_add_local_once(Duration::from_millis(35), move || {
                        if bg.get() == g {
                            sys_control::set_brightness_pct(pb.get());
                        }
                    });
                });
            }
            brow.append(&scale);
            brow.append(&pct_lbl);
            br_card.append(&brow);
            self.body_box.append(&br_card);
        }

        // 4. Quick Session controls
        let sess_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        sess_card.add_css_class("qp-card");
        let shdr = gtk4::Label::new(Some("SESIÓN"));
        shdr.add_css_class("qp-section");
        shdr.set_halign(gtk4::Align::Start);
        sess_card.append(&shdr);

        let srow = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        srow.set_homogeneous(true);
        let actions = [
            ("lock", "system-lock-screen-symbolic", "Bloquear", false),
            ("suspend", "system-suspend-symbolic", "Suspender", false),
            ("reboot", "system-reboot-symbolic", "Reiniciar", true),
            ("poweroff", "system-shutdown-symbolic", "Apagar", true),
        ];
        for (act, icon, label, confirm) in actions {
            let btn = gtk4::Button::new();
            btn.add_css_class("qp-pill-btn");
            let vb = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            vb.set_halign(gtk4::Align::Center);
            let ic = gtk4::Image::from_icon_name(icon);
            ic.set_pixel_size(16);
            let lb = gtk4::Label::new(Some(label));
            lb.add_css_class("qp-muted-sm");
            vb.append(&ic);
            vb.append(&lb);
            btn.set_child(Some(&vb));

            let armed = Rc::new(Cell::new(false));
            let act_s = act.to_string();
            let lb_c = lb.clone();
            let orig_l = label.to_string();
            let win_c = self.win.clone();
            btn.connect_clicked(move |b| {
                if confirm && !armed.get() {
                    armed.set(true);
                    lb_c.set_text("¿Seguro?");
                    b.add_css_class("qp-danger-btn");
                    let a2 = armed.clone();
                    let l2 = lb_c.clone();
                    let b2 = b.clone();
                    let ol2 = orig_l.clone();
                    glib::timeout_add_local_once(Duration::from_secs(3), move || {
                        a2.set(false);
                        l2.set_text(&ol2);
                        b2.remove_css_class("qp-danger-btn");
                    });
                    return;
                }
                win_c.set_visible(false);
                sys_control::run_session_action(&act_s);
            });
            srow.append(&btn);
        }
        sess_card.append(&srow);
        self.body_box.append(&sess_card);
    }

    // ═══════════════════════════════════════════════════════════════════════════
    //  TAB 4: BLUETOOTH
    // ═══════════════════════════════════════════════════════════════════════════

    fn load_bluetooth_tab(&self) {
        self.show_loading("Cargando dispositivos Bluetooth...");
        let panel = self.clone();
        let (tx, rx) = std::sync::mpsc::channel::<BluetoothSnapshot>();
        std::thread::spawn(move || {
            let _ = tx.send(sys_control::fetch_bluetooth_snapshot());
        });
        glib::timeout_add_local(Duration::from_millis(25), move || match rx.try_recv() {
            Ok(snap) => {
                if panel.is_visible() && panel.active_tab.get() == QuickTab::Bluetooth {
                    panel.build_bluetooth_ui(snap);
                }
                glib::ControlFlow::Break
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(_) => glib::ControlFlow::Break,
        });
    }

    fn build_bluetooth_ui(&self, snap: BluetoothSnapshot) {
        self.clear_body();

        let hdr_card = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        hdr_card.add_css_class("qp-card");
        let ic = gtk4::Image::from_icon_name("bluetooth-active-symbolic");
        ic.set_pixel_size(20);
        hdr_card.append(&ic);

        let title = gtk4::Label::new(Some(if !snap.available {
            "Adaptador Bluetooth no detectado"
        } else if snap.powered {
            "Bluetooth encendido"
        } else {
            "Bluetooth apagado"
        }));
        title.add_css_class("qp-item-title");
        title.set_halign(gtk4::Align::Start);
        title.set_hexpand(true);
        hdr_card.append(&title);

        if snap.available {
            let sw = gtk4::Switch::new();
            sw.set_active(snap.powered);
            sw.set_valign(gtk4::Align::Center);
            let p = self.clone();
            sw.connect_state_set(move |_, active| {
                sys_control::set_bt_power(active);
                let p2 = p.clone();
                glib::timeout_add_local_once(Duration::from_millis(450), move || {
                    if p2.is_visible() && p2.active_tab.get() == QuickTab::Bluetooth {
                        p2.load_bluetooth_tab();
                    }
                });
                glib::Propagation::Proceed
            });
            hdr_card.append(&sw);
        }
        self.body_box.append(&hdr_card);

        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .min_content_height(260)
            .max_content_height(300)
            .build();
        scroll.add_css_class("qp-scroll");

        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        if !snap.available || !snap.powered {
            let l = gtk4::Label::new(Some("Enciende el Bluetooth para conectar dispositivos emparejados."));
            l.add_css_class("qp-muted");
            l.set_wrap(true);
            list.append(&l);
        } else if snap.devices.is_empty() {
            let l = gtk4::Label::new(Some("No hay dispositivos emparejados."));
            l.add_css_class("qp-muted");
            list.append(&l);
        } else {
            for dev in &snap.devices {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                row.add_css_class("qp-row-item");
                if dev.connected {
                    row.add_css_class("qp-card-active");
                }
                let col = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                col.set_hexpand(true);
                let nm = gtk4::Label::new(Some(&dev.name));
                nm.add_css_class("qp-item-title");
                nm.set_halign(gtk4::Align::Start);
                nm.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                let sub = gtk4::Label::new(Some(if dev.connected {
                    "Conectado"
                } else {
                    &dev.mac
                }));
                sub.add_css_class("qp-muted-sm");
                sub.set_halign(gtk4::Align::Start);
                col.append(&nm);
                col.append(&sub);
                row.append(&col);

                let btn = gtk4::Button::with_label(if dev.connected {
                    "Desconectar"
                } else {
                    "Conectar"
                });
                btn.add_css_class("qp-pill-btn");
                let mac = dev.mac.clone();
                let want_conn = !dev.connected;
                let p = self.clone();
                btn.connect_clicked(move |_| {
                    sys_control::bt_toggle_connect(&mac, want_conn);
                    let p2 = p.clone();
                    glib::timeout_add_local_once(Duration::from_millis(900), move || {
                        if p2.is_visible() && p2.active_tab.get() == QuickTab::Bluetooth {
                            p2.load_bluetooth_tab();
                        }
                    });
                });
                row.append(&btn);
                list.append(&row);
            }
        }

        scroll.set_child(Some(&list));
        self.body_box.append(&scroll);
    }

    // ═══════════════════════════════════════════════════════════════════════════
    //  TAB 5: NOTIFICATIONS + MPRIS MEDIA PLAYER
    // ═══════════════════════════════════════════════════════════════════════════

    fn load_notifications_tab(&self) {
        self.clear_body();

        // 1. Async MPRIS media controls placeholder (0ms UI block while querying D-Bus!)
        let media_slot = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        self.body_box.append(&media_slot);
        {
            let slot_w = media_slot.downgrade();
            let p_m = self.clone();
            let (tx, rx) = std::sync::mpsc::channel::<Option<sys_control::MediaInfo>>();
            std::thread::spawn(move || {
                let _ = tx.send(sys_control::fetch_mpris_info());
            });
            glib::timeout_add_local(Duration::from_millis(25), move || match rx.try_recv() {
                Ok(Some(media)) => {
                    if let Some(slot) = slot_w.upgrade() {
                        if p_m.is_visible() && p_m.active_tab.get() == QuickTab::Notifications {
                            let mcard = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                            mcard.add_css_class("qp-card");
                            mcard.add_css_class("qp-card-active");

                            let mic = gtk4::Image::from_icon_name("audio-x-generic-symbolic");
                            mic.set_pixel_size(22);
                            mcard.append(&mic);

                            let mcol = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
                            mcol.set_hexpand(true);
                            let t = gtk4::Label::new(Some(if media.title.is_empty() {
                                &media.player_name
                            } else {
                                &media.title
                            }));
                            t.add_css_class("qp-item-title");
                            t.set_halign(gtk4::Align::Start);
                            t.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                            mcol.append(&t);

                            let sub_s = if media.artist.is_empty() {
                                media.player_name.clone()
                            } else {
                                format!("{} · {}", media.artist, media.player_name)
                            };
                            let s = gtk4::Label::new(Some(&sub_s));
                            s.add_css_class("qp-muted-sm");
                            s.set_halign(gtk4::Align::Start);
                            s.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                            mcol.append(&s);
                            mcard.append(&mcol);

                            let prev = gtk4::Button::new();
                            prev.add_css_class("qp-icon-btn");
                            prev.set_icon_name("media-skip-backward-symbolic");
                            {
                                let b = media.bus_name.clone();
                                prev.connect_clicked(move |_| sys_control::mpris_action(&b, "Previous"));
                            }
                            let play = gtk4::Button::new();
                            play.add_css_class("qp-icon-btn");
                            play.set_icon_name(if media.status == "Playing" {
                                "media-playback-pause-symbolic"
                            } else {
                                "media-playback-start-symbolic"
                            });
                            {
                                let b = media.bus_name.clone();
                                let p = p_m.clone();
                                play.connect_clicked(move |_| {
                                    sys_control::mpris_action(&b, "PlayPause");
                                    let p2 = p.clone();
                                    glib::timeout_add_local_once(Duration::from_millis(180), move || {
                                        if p2.is_visible() && p2.active_tab.get() == QuickTab::Notifications {
                                            p2.load_notifications_tab();
                                        }
                                    });
                                });
                            }
                            let next = gtk4::Button::new();
                            next.add_css_class("qp-icon-btn");
                            next.set_icon_name("media-skip-forward-symbolic");
                            {
                                let b = media.bus_name.clone();
                                next.connect_clicked(move |_| sys_control::mpris_action(&b, "Next"));
                            }
                            mcard.append(&prev);
                            mcard.append(&play);
                            mcard.append(&next);
                            slot.append(&mcard);
                        }
                    }
                    glib::ControlFlow::Break
                }
                Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            });
        }

        // 2. DND switch + Clear All header
        let ctl = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        ctl.add_css_class("qp-card");
        let dnd_lbl = gtk4::Label::new(Some("No molestar"));
        dnd_lbl.add_css_class("qp-item-title");
        dnd_lbl.set_halign(gtk4::Align::Start);
        dnd_lbl.set_hexpand(true);
        ctl.append(&dnd_lbl);

        let dnd_sw = gtk4::Switch::new();
        dnd_sw.set_active(self.notifs.is_dnd());
        dnd_sw.set_valign(gtk4::Align::Center);
        {
            let nc = self.notifs.clone();
            dnd_sw.connect_state_set(move |_, active| {
                nc.set_dnd(active);
                glib::Propagation::Proceed
            });
        }
        ctl.append(&dnd_sw);

        let clear_btn = gtk4::Button::with_label("Limpiar todo");
        clear_btn.add_css_class("qp-pill-btn");
        {
            let nc = self.notifs.clone();
            clear_btn.connect_clicked(move |_| nc.clear_all());
        }
        ctl.append(&clear_btn);
        self.body_box.append(&ctl);

        // 3. Notifications history list
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .min_content_height(240)
            .max_content_height(290)
            .build();
        scroll.add_css_class("qp-scroll");

        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let items = self.notifs.items();
        if items.is_empty() {
            let empty = gtk4::Label::new(Some("No tienes notificaciones pendientes."));
            empty.add_css_class("qp-muted");
            empty.set_margin_top(26);
            list.append(&empty);
        } else {
            for item in items {
                let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                card.add_css_class("qp-card");

                let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                let icon_name = if item.app_icon.is_empty() {
                    "preferences-desktop-notification"
                } else {
                    &item.app_icon
                };
                top.append(&make_themed_icon(icon_name, 18));

                let app_l = gtk4::Label::new(Some(&item.app_name));
                app_l.add_css_class("qp-muted-sm");
                app_l.set_halign(gtk4::Align::Start);
                app_l.set_hexpand(true);
                top.append(&app_l);

                let tm = gtk4::Label::new(Some(&item.time_str));
                tm.add_css_class("qp-muted-sm");
                top.append(&tm);

                let rm = gtk4::Button::with_label("✕");
                rm.add_css_class("qp-icon-btn");
                {
                    let nc = self.notifs.clone();
                    let id = item.id;
                    rm.connect_clicked(move |_| nc.remove(id));
                }
                top.append(&rm);
                card.append(&top);

                let sum = gtk4::Label::new(Some(&item.summary));
                sum.add_css_class("qp-item-title");
                sum.set_halign(gtk4::Align::Start);
                sum.set_wrap(true);
                sum.set_max_width_chars(44);
                card.append(&sum);

                if !item.body.is_empty() {
                    let bd = gtk4::Label::new(Some(&item.body));
                    bd.add_css_class("qp-body");
                    bd.set_halign(gtk4::Align::Start);
                    bd.set_wrap(true);
                    bd.set_max_width_chars(44);
                    card.append(&bd);
                }
                list.append(&card);
            }
        }
        scroll.set_child(Some(&list));
        self.body_box.append(&scroll);
    }
}

fn build_volume_slider_row<FV, FM>(
    initial_pct: u32,
    initial_muted: bool,
    is_mic: bool,
    on_volume: FV,
    on_mute: FM,
) -> gtk4::Box
where
    FV: Fn(u32) + 'static,
    FM: Fn() + 'static,
{
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let muted_cell = Rc::new(Cell::new(initial_muted));

    let mute_btn = gtk4::Button::new();
    mute_btn.add_css_class("qp-icon-btn");
    let icon_for = |pct: u32, muted: bool, mic: bool| -> &'static str {
        if mic {
            if muted || pct == 0 {
                "microphone-sensitivity-muted-symbolic"
            } else {
                "audio-input-microphone-symbolic"
            }
        } else {
            sys_control::volume_icon_name(pct, muted)
        }
    };
    mute_btn.set_icon_name(icon_for(initial_pct, initial_muted, is_mic));
    mute_btn.set_tooltip_text(Some("Silenciar / activar"));

    let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 150.0, 1.0);
    scale.add_css_class("qp-slider");
    scale.set_hexpand(true);
    scale.set_draw_value(false);
    scale.add_mark(100.0, gtk4::PositionType::Bottom, None);
    scale.set_value(initial_pct as f64);

    let pct_lbl = gtk4::Label::new(Some(&format!("{initial_pct}%")));
    pct_lbl.add_css_class("qp-pct");
    pct_lbl.set_width_chars(4);
    pct_lbl.set_xalign(1.0);

    {
        let pl = pct_lbl.downgrade();
        let mb = mute_btn.downgrade();
        let mc = muted_cell.clone();
        let on_vol = Rc::new(on_volume);
        let pending_v = Rc::new(Cell::new(initial_pct));
        let vol_gen = Rc::new(Cell::new(0u64));
        scale.connect_value_changed(move |s| {
            let v = s.value().round() as u32;
            if let Some(lbl) = pl.upgrade() {
                lbl.set_text(&format!("{v}%"));
            }
            if let Some(btn) = mb.upgrade() {
                btn.set_icon_name(icon_for(v, mc.get(), is_mic));
            }
            // Coalesce rapid slider drag events (35ms trailing) -> zero pactl process storm!
            pending_v.set(v);
            let g = vol_gen.get().wrapping_add(1);
            vol_gen.set(g);
            let pv = pending_v.clone();
            let vg = vol_gen.clone();
            let cb = on_vol.clone();
            glib::timeout_add_local_once(Duration::from_millis(35), move || {
                if vg.get() == g {
                    cb(pv.get());
                }
            });
        });
    }

    {
        let mc = muted_cell.clone();
        let sc = scale.downgrade();
        mute_btn.connect_clicked(move |b| {
            let next = !mc.get();
            mc.set(next);
            let v = sc
                .upgrade()
                .map(|s| s.value().round() as u32)
                .unwrap_or(initial_pct);
            b.set_icon_name(icon_for(v, next, is_mic));
            on_mute();
        });
    }

    row.append(&mute_btn);
    row.append(&scale);
    row.append(&pct_lbl);
    row
}
