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
    Separator,
}

/// Singleton Liquid Glass context menu window (`Layer::Overlay`) styled like PlasmaShell
/// with real-time 60 FPS KWin GPU blur + MiauLauncher optical Liquid Glass rim.
#[derive(Clone)]
pub struct GlassContextMenu {
    win: gtk4::Window,
    content_box: gtk4::Box,
    glass: GlassPanel,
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
        let win = gtk4::Window::builder()
            .application(app)
            .title("MiauShell Menu")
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
            win.set_namespace(Some("miau-shell-menu"));
            win.set_layer(Layer::Overlay);
            win.set_anchor(Edge::Left, true);
            win.set_anchor(Edge::Top, true);
            win.set_keyboard_mode(KeyboardMode::OnDemand);
        }

        let pos = Rc::new(Cell::new((100i32, 100i32)));
        let just_opened = Rc::new(Cell::new(false));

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
        win.set_child(Some(&glass.overlay));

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
            win.connect_hide(move |_| {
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
            content_box,
            glass,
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

        let mut est_h = 20i32;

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
                    est_h += 42;
                }
                ContextMenuEntry::Separator => {
                    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
                    sep.add_css_class("glass-ctx-sep");
                    sep.set_margin_top(3);
                    sep.set_margin_bottom(3);
                    self.content_box.append(&sep);
                    est_h += 9;
                }
                ContextMenuEntry::Action {
                    icon,
                    label,
                    destructive,
                    on_click,
                } => {
                    let btn = gtk4::Button::new();
                    btn.add_css_class("glass-ctx-item");
                    if destructive {
                        btn.add_css_class("glass-ctx-destructive");
                    }
                    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
                    row.set_valign(gtk4::Align::Center);
                    if !icon.is_empty() {
                        row.append(&make_themed_icon(&icon, 18));
                    }
                    let lbl = gtk4::Label::new(Some(&label));
                    lbl.set_halign(gtk4::Align::Start);
                    lbl.set_hexpand(true);
                    row.append(&lbl);
                    btn.set_child(Some(&row));

                    let win_h = self.win.clone();
                    btn.connect_clicked(move |_| {
                        win_h.set_visible(false);
                        on_click();
                    });
                    self.content_box.append(&btn);
                    est_h += 36;
                }
            }
        }

        let (sw, sh) = {
            let st = self.state.borrow();
            (st.screen_w as i32, st.screen_h as i32)
        };
        let est_w = 270;
        let x = screen_x.clamp(8, (sw - est_w - 8).max(8));
        let y = if anchor_above {
            (screen_y - est_h).clamp(8, (sh - est_h - 8).max(8))
        } else {
            screen_y.clamp(8, (sh - est_h - 8).max(8))
        };
        self.pos.set((x, y));

        self.win.set_visible(false);
        if gtk4_layer_shell::is_supported() {
            if anchor_above {
                self.win.set_anchor(Edge::Top, false);
                self.win.set_anchor(Edge::Bottom, true);
                let mb = (sh - screen_y).clamp(10, (sh - 64).max(10));
                self.win.set_margin(Edge::Left, x);
                self.win.set_margin(Edge::Bottom, mb);
                self.win.set_margin(Edge::Top, 0);
            } else {
                self.win.set_anchor(Edge::Bottom, false);
                self.win.set_anchor(Edge::Top, true);
                self.win.set_margin(Edge::Left, x);
                self.win.set_margin(Edge::Top, y);
                self.win.set_margin(Edge::Bottom, 0);
            }
        }

        self.just_opened.set(true);
        let jo = self.just_opened.clone();
        glib::timeout_add_local_once(Duration::from_millis(260), move || {
            jo.set(false);
        });

        self.glass.sync_style();
        self.win.present();
    }

    pub fn is_visible(&self) -> bool {
        self.win.is_visible()
    }
}
