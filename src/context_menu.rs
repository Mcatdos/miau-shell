use crate::icons::make_themed_icon;
use crate::liquid_glass::{render_liquid_panel_alpha, GlassMaterial, Surface};
use crate::state::{image_buf_to_texture, trim_heap, SharedState};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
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
/// with real MiauLauncher Liquid Glass refraction behind it.
#[derive(Clone)]
pub struct GlassContextMenu {
    win: gtk4::Window,
    content_box: gtk4::Box,
    glass_bg: gtk4::DrawingArea,
    state: SharedState,
    pos: Rc<RefCell<(i32, i32)>>,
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

        let pos = Rc::new(RefCell::new((100i32, 100i32)));
        let just_opened = Rc::new(Cell::new(false));

        let overlay = gtk4::Overlay::new();
        let glass_bg = gtk4::DrawingArea::new();
        glass_bg.set_hexpand(true);
        glass_bg.set_vexpand(true);
        let tex_cache: Rc<RefCell<Option<((u64, i32, i32, i32, i32), gdk::MemoryTexture)>>> =
            Rc::new(RefCell::new(None));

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
                            let new_t = render_ctx_tex(&st_d, mx, my, width, height);
                            *cache = Some((key, new_t.clone()));
                            new_t
                        }
                    } else {
                        let new_t = render_ctx_tex(&st_d, mx, my, width, height);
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

        let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
        content_box.add_css_class("glass-ctx-box");
        content_box.set_margin_top(10);
        content_box.set_margin_bottom(10);
        content_box.set_margin_start(10);
        content_box.set_margin_end(10);
        content_box.set_size_request(248, -1);

        overlay.set_child(Some(&glass_bg));
        overlay.add_overlay(&content_box);
        overlay.set_measure_overlay(&content_box, true);
        win.set_child(Some(&overlay));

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
            let st_h = state.clone();
            let cache_h = tex_cache.clone();
            win.connect_hide(move |_| {
                while let Some(c) = box_h.first_child() {
                    box_h.remove(&c);
                }
                *cache_h.borrow_mut() = None;
                st_h.borrow_mut().clear_live_menu();
                trim_heap();
            });
        }

        // Theme + live GPU blur listener
        {
            let w_c = win.clone();
            let ov_c = overlay.clone();
            let g_c = glass_bg.clone();
            let st_c = state.clone();
            let on_vis = Rc::new(move || {
                let (dark, blur_on) = {
                    let s = st_c.borrow();
                    (s.config.dark, s.use_live_gpu_blur())
                };
                if dark {
                    w_c.remove_css_class("light-glass-text");
                } else {
                    w_c.add_css_class("light-glass-text");
                }
                if blur_on {
                    ov_c.add_css_class("live-blur-menu");
                } else {
                    ov_c.remove_css_class("live-blur-menu");
                }
                if w_c.is_visible() {
                    g_c.queue_draw();
                }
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
            glass_bg,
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
    pub fn show_at(&self, screen_x: i32, screen_y: i32, anchor_above: bool, entries: Vec<ContextMenuEntry>) {
        while let Some(child) = self.content_box.first_child() {
            self.content_box.remove(&child);
        }

        // Estimate height so clamping & anchor_above stay cleanly on screen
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

        *self.pos.borrow_mut() = (x, y);

        if gtk4_layer_shell::is_supported() {
            self.win.set_margin(Edge::Left, x);
            self.win.set_margin(Edge::Top, y);
        }

        self.just_opened.set(true);
        let jo = self.just_opened.clone();
        glib::timeout_add_local_once(Duration::from_millis(260), move || {
            jo.set(false);
        });

        self.win.set_visible(false);
        // Capture real pixels directly behind the context menu (~2.5 ms, 0 child processes!)
        self.state.borrow_mut().capture_live_menu_area(
            x,
            y,
            (est_w as u32).min(sw as u32),
            (est_h.max(64) as u32 + 40).min(sh as u32),
        );
        self.win.present();
        self.glass_bg.queue_draw();
    }

    pub fn is_visible(&self) -> bool {
        self.win.is_visible()
    }
}

fn render_ctx_tex(
    state: &SharedState,
    mx: i32,
    my: i32,
    width: i32,
    height: i32,
) -> gdk::MemoryTexture {
    let mut st = state.borrow_mut();
    let lg_type = st.config.type_for(Surface::Menus).cloned();
    let veil = st.config.veil_rgba(GlassMaterial::Thin);
    let (backdrop, sample_x, sample_y, int_a) =
        if let Some((live_pyr, ox, oy)) = st.live_menu_backdrop.clone() {
            (live_pyr, (mx - ox) as f32, (my - oy) as f32, 1.0)
        } else {
            (st.backdrop.clone(), mx as f32, my as f32, st.glass_interior_alpha())
        };
    let rendered = render_liquid_panel_alpha(
        &backdrop,
        sample_x,
        sample_y,
        width as u32,
        height as u32,
        18.0,
        lg_type.as_ref(),
        veil,
        int_a,
        &mut st.disp_cache,
    );
    drop(st);
    image_buf_to_texture(&rendered)
}
