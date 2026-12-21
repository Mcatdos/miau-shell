use crate::bubble_physics::{BubbleDragHandle, BubblePhysicsTuning};
use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::icons::make_themed_icon;
use crate::state::{trim_heap, SharedState};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

pub enum ContextMenuEntry {
    Header {
        icon: String,
        title: String,
        subtitle: Option<String>,
    },
    Action {
        icon: String,
        label: String,
        destructive: bool,
        on_click: Box<dyn Fn()>,
    },
    /// Like `Action`, but the menu stays open because `on_click` replaces its entries.
    Submenu {
        icon: String,
        label: String,
        on_click: Box<dyn Fn()>,
    },
    Separator,
}

/// Singleton Liquid Glass context menu window (`Layer::Overlay`) styled like PlasmaShell
/// with real-time 60 FPS KWin GPU blur, soap-bubble pop-in & drag physics, and instant click-outside dismiss.
#[derive(Clone)]
pub struct GlassContextMenu {
    win: gtk4::Window,
    backdrop_catcher: gtk4::Box,
    content_box: gtk4::Box,
    glass: GlassPanel,
    bubble: BubbleDragHandle,
    state: SharedState,
    pos: Rc<Cell<(i32, i32)>>,
    just_opened: Rc<Cell<bool>>,
}

impl GlassContextMenu {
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
            .title("MiauShell Menu")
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
            win.set_namespace(Some("miau-shell-menu"));
            win.set_layer(Layer::Overlay);
            win.set_anchor(Edge::Top, true);
            win.set_anchor(Edge::Bottom, true);
            win.set_anchor(Edge::Left, true);
            win.set_anchor(Edge::Right, true);
            win.set_margin(Edge::Bottom, init_dock);
            win.set_exclusive_zone(-1);
            win.set_keyboard_mode(KeyboardMode::OnDemand);
        }

        let pos = Rc::new(Cell::new((100i32, 100i32)));
        let just_opened = Rc::new(Cell::new(false));

        let fixed = gtk4::Fixed::new();
        fixed.set_hexpand(true);
        fixed.set_vexpand(true);

        // Zero-RAM CSS click-catcher behind the menu -> bulletproof click-outside dismiss!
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
            let pos_fb = pos.clone();
            GlassPanel::new(
                state.clone(),
                GlassPanelOptions::context_menu(),
                Some(Rc::new(move |_w, _h| {
                    let (mx, my) = pos_fb.get();
                    (mx as f32, my as f32)
                })),
            )
        };

        let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
        content_box.add_css_class("glass-ctx-box");
        content_box.set_margin_top(10);
        content_box.set_margin_bottom(10);
        content_box.set_margin_start(10);
        content_box.set_margin_end(10);
        content_box.set_size_request(248, -1);

        glass.set_content(&content_box);
        fixed.put(&glass.overlay, 100.0, 100.0);
        win.set_child(Some(&fixed));

        // Soap-bubble drag physics (dragging >= 6px anywhere on the menu floats it like a desktop bubble!)
        let bubble = {
            let st_b = state.clone();
            let pos_s = pos.clone();
            let glass_d = glass.clone();
            let glass_f = glass.clone();
            let glass_s = glass.clone();
            let st_s = state.clone();
            BubbleDragHandle::attach(
                &fixed,
                &glass.overlay,
                (100.0, 100.0),
                BubblePhysicsTuning::popup(),
                move || {
                    let st = st_b.borrow();
                    (
                        st.screen_w as f64,
                        (st.screen_h as f64 - st.dock_reserved_bottom as f64).max(200.0),
                    )
                },
                |x, y, cx, cy, pw, ph| x >= cx && x <= cx + pw && y >= cy && y <= cy + ph,
                Some(Rc::new(move || {
                    glass_d.set_dragging(true);
                })),
                Some(Rc::new(move |cx, cy, w, h, sx, sy, rot| {
                    glass_f.update_drag_pos(cx, cy);
                    crate::kwin_glass_bridge::set_panel_rect(
                        crate::kwin_glass_bridge::SLOT_CONTEXT_MENU,
                        crate::kwin_glass_bridge::WIN_CONTEXT_MENU,
                        2,
                        cx as f32,
                        cy as f32,
                        w as f32,
                        h as f32,
                        18.0,
                        sx as f32,
                        sy as f32,
                        rot as f32,
                        1.0,
                    );
                })),
                Some(Rc::new(move |nx, ny| {
                    pos_s.set((nx.round() as i32, ny.round() as i32));
                    glass_s.set_dragging(false);
                    if !st_s.borrow().use_live_gpu_blur() {
                        glass_s.clear_cache();
                        glass_s.queue_draw();
                    }
                })),
            )
        };

        // Escape dismisses the menu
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

        // Losing focus dismisses the menu (after brief open grace period)
        {
            let jo = just_opened.clone();
            win.connect_is_active_notify(move |w| {
                if !w.is_active() && !jo.get() && w.is_visible() {
                    w.set_visible(false);
                }
            });
        }
        {
            let box_h = content_box.clone();
            let glass_h = glass.clone();
            let bub_h = bubble.clone();
            win.connect_hide(move |_| {
                bub_h.cancel_anim();
                crate::kwin_glass_bridge::clear_slot(crate::kwin_glass_bridge::SLOT_CONTEXT_MENU);
                glass_h.set_dragging(false);
                while let Some(c) = box_h.first_child() {
                    box_h.remove(&c);
                }
                glass_h.clear_cache();
                trim_heap();
            });
        }

        // Theme + live GPU blur listener
        {
            let w_c = win.clone();
            let g_c = glass.clone();
            let st_c = state.clone();
            let on_vis = Rc::new(move || {
                let dark = st_c.borrow().config.dark;
                if dark {
                    w_c.remove_css_class("light-glass-text");
                } else {
                    w_c.add_css_class("light-glass-text");
                }
                g_c.sync_style();
            });
            on_vis();
            let mut st = state.borrow_mut();
            st.on_change.push(on_vis);
            let w_m = win.clone();
            st.on_monitor_change.push(Rc::new(move |mon| {
                if gtk4_layer_shell::is_supported() {
                    w_m.set_visible(false);
                    w_m.set_monitor(Some(mon));
                }
            }));
        }

        Self {
            win,
            backdrop_catcher,
            content_box,
            glass,
            bubble,
            state,
            pos,
            just_opened,
        }
    }

    pub fn hide(&self) {
        self.win.set_visible(false);
    }

    /// Shows the Liquid Glass context menu at screen coordinates `(screen_x, screen_y)`.
    /// If `anchor_above` is true, `(screen_x, screen_y)` represents the bottom edge where the menu should sit above.
    pub fn show_at(
        &self,
        screen_x: i32,
        screen_y: i32,
        anchor_above: bool,
        entries: Vec<ContextMenuEntry>,
    ) {
        while let Some(child) = self.content_box.first_child() {
            self.content_box.remove(&child);
        }

        for entry in entries {
            match entry {
                ContextMenuEntry::Header {
                    icon,
                    title,
                    subtitle,
                } => {
                    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
                    row.add_css_class("glass-ctx-header");
                    row.set_margin_start(6);
                    row.set_margin_end(6);
                    row.set_margin_top(2);
                    row.set_margin_bottom(4);
                    if !icon.is_empty() {
                        row.append(&make_themed_icon(&icon, 24));
                    }
                    let col = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
                    col.set_hexpand(true);
                    let tl = gtk4::Label::new(Some(&title));
                    tl.add_css_class("glass-ctx-title");
                    tl.set_halign(gtk4::Align::Start);
                    tl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    tl.set_max_width_chars(24);
                    col.append(&tl);
                    if let Some(sub) = subtitle {
                        if !sub.is_empty() {
                            let sl = gtk4::Label::new(Some(&sub));
                            sl.add_css_class("glass-ctx-subtitle");
                            sl.set_halign(gtk4::Align::Start);
                            sl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                            sl.set_max_width_chars(26);
                            col.append(&sl);
                        }
                    }
                    row.append(&col);
                    self.content_box.append(&row);
                }
                ContextMenuEntry::Separator => {
                    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
                    sep.add_css_class("glass-ctx-sep");
                    sep.set_margin_top(3);
                    sep.set_margin_bottom(3);
                    self.content_box.append(&sep);
                }
                ContextMenuEntry::Action {
                    icon,
                    label,
                    destructive,
                    on_click,
                } => {
                    let btn = make_item_button(&icon, &label, destructive);
                    let win_h = self.win.clone();
                    btn.connect_clicked(move |_| {
                        win_h.set_visible(false);
                        on_click();
                    });
                    self.content_box.append(&btn);
                }
                ContextMenuEntry::Submenu {
                    icon,
                    label,
                    on_click,
                } => {
                    let btn = make_item_button(&icon, &label, false);
                    let on_click: Rc<dyn Fn()> = on_click.into();
                    btn.connect_clicked(move |_| {
                        // Once the click is over: it removes this very button
                        let f = on_click.clone();
                        glib::idle_add_local_once(move || f());
                    });
                    self.content_box.append(&btn);
                }
            }
        }

        let (sw, sh, dock_res) = {
            let st = self.state.borrow();
            (
                st.screen_w as i32,
                st.screen_h as i32,
                st.dock_reserved_bottom.max(56),
            )
        };
        let usable_h = (sh - dock_res).max(200);
        if gtk4_layer_shell::is_supported() {
            self.win.set_margin(Edge::Bottom, dock_res);
        }
        self.backdrop_catcher.set_size_request(sw, usable_h);

        let (_, nat) = self.glass.overlay.preferred_size();
        let pw = nat.width().max(268) as f64;
        let ph = nat.height().max(90) as f64;

        let max_x = (sw as f64 - pw - 8.0).max(8.0);
        let max_y = (usable_h as f64 - ph - 8.0).max(8.0);
        let x = (screen_x as f64).clamp(8.0, max_x);
        let y = if anchor_above {
            (screen_y as f64 - ph).clamp(8.0, max_y)
        } else {
            (screen_y as f64).clamp(8.0, max_y)
        };

        self.pos.set((x.round() as i32, y.round() as i32));

        self.just_opened.set(true);
        let jo = self.just_opened.clone();
        glib::timeout_add_local_once(Duration::from_millis(260), move || {
            jo.set(false);
        });

        self.glass.sync_style();
        self.bubble.pop_in_at(x, y, pw, ph);
        self.win.present();
    }

    pub fn is_visible(&self) -> bool {
        self.win.is_visible()
    }
}

fn make_item_button(icon: &str, label: &str, destructive: bool) -> gtk4::Button {
    let btn = gtk4::Button::new();
    btn.add_css_class("glass-ctx-item");
    if destructive {
        btn.add_css_class("glass-ctx-destructive");
    }
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    row.set_valign(gtk4::Align::Center);
    if !icon.is_empty() {
        row.append(&make_themed_icon(icon, 18));
    }
    let lbl = gtk4::Label::new(Some(label));
    lbl.set_halign(gtk4::Align::Start);
    lbl.set_hexpand(true);
    row.append(&lbl);
    btn.set_child(Some(&row));
    btn
}
