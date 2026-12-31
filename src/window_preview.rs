use crate::bubble_physics::{BubbleDragHandle, BubblePhysicsTuning};
use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::kwin_capture::capture_window_thumbnail;
use crate::kwin_glass_bridge as kwin;
use crate::state::{make_app_icon, rgb_buf_to_texture, trim_heap, SharedState};
use crate::wallpaper::RgbBuf;
use crate::windows::OpenWindow;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

const THUMB_W: i32 = 204;
const THUMB_H: i32 = 122;
/// Free space at both sides of the screen.
const SIDE_GAP: i32 = 12;

/// Floating Liquid Glass taskbar hover preview popup (`Layer::Overlay`, `KeyboardMode::None`).
/// Hovering any open app in the taskbar displays live KWin thumbnails for EVERY open window
/// of that app (e.g. multiple Dolphin windows), with 1-click focus and per-window `✕` close!
#[derive(Clone)]
pub struct WindowPreviewPopup {
    win: gtk4::Window,
    glass: GlassPanel,
    root_box: gtk4::Box,
    /// Comes in like the context menu does.
    bubble: BubbleDragHandle,
    state: SharedState,
    anchor: Rc<Cell<(i32, i32)>>,
    /// Middle of the icon it belongs to.
    middle: Rc<Cell<i32>>,
    pointer_inside: Rc<Cell<bool>>,
    hover_gen: Rc<Cell<u64>>,
    capture_gen: Arc<AtomicU64>,
    current_group_key: Rc<RefCell<String>>,
}

impl WindowPreviewPopup {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
    ) -> Self {
        let win = gtk4::Window::builder()
            .application(app)
            .title("MiauShell Window Preview")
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
            win.set_namespace(Some("miau-window-preview"));
            win.set_layer(Layer::Overlay);
            win.set_anchor(Edge::Left, true);
            win.set_anchor(Edge::Bottom, true);
            // Hover preview MUST NOT steal keyboard focus from the user's active window!
            win.set_keyboard_mode(KeyboardMode::None);
        }

        let anchor = Rc::new(Cell::new((200i32, 74i32)));
        let pointer_inside = Rc::new(Cell::new(false));
        let hover_gen = Rc::new(Cell::new(0u64));
        let capture_gen = Arc::new(AtomicU64::new(0));
        let current_group_key = Rc::new(RefCell::new(String::new()));

        let glass = {
            let anc_fb = anchor.clone();
            let st_fb = state.clone();
            GlassPanel::new(
                state.clone(),
                GlassPanelOptions::popup(18.0),
                Some(Rc::new(move |_w, h| {
                    let (ml, mb) = anc_fb.get();
                    let sh = st_fb.borrow().screen_h as i32;
                    (ml as f32, (sh - mb - h).max(0) as f32)
                })),
            )
        };

        let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        root_box.add_css_class("wprev-shell");

        glass.set_content(&root_box);
        let fixed = gtk4::Fixed::new();
        fixed.put(&glass.overlay, 0.0, 0.0);
        win.set_child(Some(&fixed));
        let bubble = BubbleDragHandle::attach(
            &fixed,
            &glass.overlay,
            (0.0, 0.0),
            Some(kwin::WIN_PREVIEW),
            BubblePhysicsTuning::popup(),
            || (0.0, 0.0),
            // It does not leave its icon
            |_, _, _, _, _, _| false,
            None,
            Some(Rc::new(|x, y, w, h, sx, sy, rot| {
                // At rest it is the whole window: the volume indicator shares this place
                let (w, h) = if (x, y, sx, sy) == (0.0, 0.0, 1.0, 1.0) { (0.0, 0.0) } else { (w, h) };
                kwin::set_panel_rect(
                    kwin::SLOT_PREVIEW, kwin::WIN_PREVIEW, 2, x as f32, y as f32, w as f32, h as f32, 18.0,
                    sx as f32, sy as f32, rot as f32, 1.0,
                );
            })),
            None,
        );

        // Sync WindowPreview full-window glass slot with KWin GPU shader
        win.connect_show(|_| kwin::hold_whole_window(kwin::SLOT_PREVIEW, kwin::WIN_PREVIEW));
        {
            let bubble = bubble.clone();
            win.connect_hide(move |_| {
                bubble.cancel_anim();
                kwin::release_whole_window(kwin::SLOT_PREVIEW);
            });
        }

        let popup = Self {
            win: win.clone(),
            glass: glass.clone(),
            root_box: root_box.clone(),
            bubble,
            state: state.clone(),
            anchor: anchor.clone(),
            middle: Rc::new(Cell::new(0)),
            pointer_inside: pointer_inside.clone(),
            hover_gen: hover_gen.clone(),
            capture_gen: capture_gen.clone(),
            current_group_key: current_group_key.clone(),
        };

        // Keep popup open while mouse OR an external file drag glides into the preview cards!
        {
            let motion = gtk4::EventControllerMotion::new();
            let pi_e = pointer_inside.clone();
            let hg_e = hover_gen.clone();
            motion.connect_enter(move |_, _, _| {
                pi_e.set(true);
                hg_e.set(hg_e.get().wrapping_add(1));
            });
            let pi_l = pointer_inside.clone();
            let pop_l = popup.clone();
            motion.connect_leave(move |_| {
                pi_l.set(false);
                pop_l.schedule_hide();
            });
            win.add_controller(motion);

            let dnd_motion = gtk4::DropControllerMotion::new();
            let pi_de = pointer_inside.clone();
            let hg_de = hover_gen.clone();
            dnd_motion.connect_enter(move |_, _, _| {
                pi_de.set(true);
                hg_de.set(hg_de.get().wrapping_add(1));
            });
            let pi_dl = pointer_inside.clone();
            let pop_dl = popup.clone();
            dnd_motion.connect_leave(move |_| {
                pi_dl.set(false);
                pop_dl.schedule_hide();
            });
            win.add_controller(dnd_motion);
        }

        // Release ALL thumbnail textures & child widgets on hide -> 0 bytes idle RAM!
        {
            let rb_h = root_box.clone();
            let g_h = glass.clone();
            let pi_h = pointer_inside.clone();
            let cg_h = capture_gen.clone();
            let gk_h = current_group_key.clone();
            win.connect_hide(move |_| {
                pi_h.set(false);
                cg_h.fetch_add(1, Ordering::Relaxed);
                gk_h.borrow_mut().clear();
                while let Some(c) = rb_h.first_child() {
                    rb_h.remove(&c);
                }
                g_h.clear_cache();
                trim_heap();
            });
        }

        // Follow monitor & theme updates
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

        popup
    }

    pub fn is_visible(&self) -> bool {
        self.win.is_visible()
    }

    pub fn hide_now(&self) {
        self.hover_gen.set(self.hover_gen.get().wrapping_add(1));
        self.capture_gen.fetch_add(1, Ordering::Relaxed);
        self.pointer_inside.set(false);
        self.win.set_visible(false);
    }

    /// Schedules hiding the preview popup after a 360ms grace window so the user can smoothly
    /// move the cursor (or dragged files) from the taskbar button up onto the preview cards.
    pub fn schedule_hide(&self) {
        let gen = self.hover_gen.get().wrapping_add(1);
        self.hover_gen.set(gen);
        let hg = self.hover_gen.clone();
        let pi = self.pointer_inside.clone();
        let win = self.win.clone();
        glib::timeout_add_local_once(Duration::from_millis(360), move || {
            if hg.get() == gen && !pi.get() {
                win.set_visible(false);
            }
        });
    }

    /// Schedules showing live preview cards for `windows` anchored above `(anchor_x, anchor_y_bottom)`.
    /// Crisp 85ms initial hover delay (instant 0ms when gliding between open apps!).
    pub fn schedule_show(
        &self,
        group_key: String,
        app_name: String,
        app_icon: String,
        windows: Vec<OpenWindow>,
        anchor_x: i32,
        anchor_y_bottom: i32,
    ) {
        if windows.is_empty() {
            return;
        }
        let gen = self.hover_gen.get().wrapping_add(1);
        self.hover_gen.set(gen);

        // Already displaying this exact group? Keep open!
        if self.win.is_visible() && *self.current_group_key.borrow() == group_key {
            return;
        }

        if self.win.is_visible() {
            self.show_now(
                group_key,
                app_name,
                app_icon,
                windows,
                anchor_x,
                anchor_y_bottom,
            );
            return;
        }

        let pop = self.clone();
        let hg = self.hover_gen.clone();
        glib::timeout_add_local_once(Duration::from_millis(85), move || {
            if hg.get() != gen {
                return;
            }
            pop.show_now(
                group_key,
                app_name,
                app_icon,
                windows,
                anchor_x,
                anchor_y_bottom,
            );
        });
    }

    /// Immediately displays the preview popup when dragging files over a multi-window taskbar icon
    /// so the user can hover the dragged file over the exact target window card to raise it!
    pub fn show_for_dnd(
        &self,
        group_key: String,
        app_name: String,
        app_icon: String,
        windows: Vec<OpenWindow>,
        anchor_x: i32,
        anchor_y_bottom: i32,
    ) {
        if windows.is_empty() {
            return;
        }
        let gen = self.hover_gen.get().wrapping_add(1);
        self.hover_gen.set(gen);
        if self.win.is_visible() && *self.current_group_key.borrow() == group_key {
            return;
        }
        self.show_now(
            group_key,
            app_name,
            app_icon,
            windows,
            anchor_x,
            anchor_y_bottom,
        );
    }

    /// Gives the panel the size of what it has inside, and puts it over its icon.
    fn fit(&self) -> (f64, f64) {
        let sw = self.state.borrow().screen_w as i32;
        let panel = &self.glass.overlay;
        panel.set_size_request(-1, -1);
        let (_, natural) = panel.preferred_size();
        let (w, h) = (natural.width().min(sw - 2 * SIDE_GAP), natural.height());
        panel.set_size_request(w, h);
        let x = (self.middle.get() - w / 2).clamp(SIDE_GAP, (sw - w - SIDE_GAP).max(SIDE_GAP));
        let bottom = self.anchor.get().1;
        self.anchor.set((x, bottom));
        if gtk4_layer_shell::is_supported() {
            self.win.set_margin(Edge::Left, x);
            self.win.set_margin(Edge::Bottom, bottom);
        }
        (w as f64, h as f64)
    }

    fn show_now(
        &self,
        group_key: String,
        app_name: String,
        app_icon: String,
        windows: Vec<OpenWindow>,
        anchor_x: i32,
        anchor_y_bottom: i32,
    ) {
        while let Some(c) = self.root_box.first_child() {
            self.root_box.remove(&c);
        }
        *self.current_group_key.borrow_mut() = group_key;

        let (sw, sh, dark) = {
            let st = self.state.borrow();
            (st.screen_w as i32, st.screen_h as i32, st.config.dark)
        };
        if dark {
            self.win.remove_css_class("light-glass-text");
        } else {
            self.win.add_css_class("light-glass-text");
        }

        let count = windows.len();
        if count > 1 {
            let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            hdr.set_margin_start(4);
            hdr.set_margin_end(4);
            hdr.append(&make_app_icon(&app_icon, 18));
            let title = gtk4::Label::new(Some(&app_name));
            title.add_css_class("wprev-group-title");
            title.set_halign(gtk4::Align::Start);
            title.set_hexpand(true);
            hdr.append(&title);

            let badge = gtk4::Label::new(Some(&format!("{count} ventanas")));
            badge.add_css_class("wprev-count-badge");
            hdr.append(&badge);
            self.root_box.append(&hdr);
        }

        let cards_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        cards_row.set_valign(gtk4::Align::Center);

        let my_cap_gen = self.capture_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let mut thumb_slots: Vec<(String, glib::WeakRef<gtk4::Box>)> = Vec::with_capacity(count);

        for w in &windows {
            let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
            card.add_css_class("wprev-card");
            if w.active && !w.minimized {
                card.add_css_class("wprev-card-active");
            }
            if w.minimized {
                card.add_css_class("wprev-card-min");
            }

            // Card header: icon + window title + close `✕` button
            let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            top.set_valign(gtk4::Align::Center);
            let w_icon = if !w.icon_name.is_empty() {
                w.icon_name.as_str()
            } else {
                app_icon.as_str()
            };
            top.append(&make_app_icon(w_icon, 16));

            let title_txt = if !w.title.is_empty() {
                w.title.as_str()
            } else {
                app_name.as_str()
            };
            let title_lbl = gtk4::Label::new(Some(title_txt));
            title_lbl.add_css_class("wprev-card-title");
            title_lbl.set_halign(gtk4::Align::Start);
            title_lbl.set_hexpand(true);
            title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            title_lbl.set_max_width_chars(20);
            title_lbl.set_lines(1);
            top.append(&title_lbl);

            let close_btn = gtk4::Button::with_label("✕");
            close_btn.add_css_class("wprev-close-btn");
            close_btn.set_tooltip_text(Some("Cerrar esta ventana"));
            {
                let st_cl = self.state.clone();
                let wid_cl = w.id.clone();
                let card_w = card.downgrade();
                let row_w = cards_row.downgrade();
                let pop_cl = self.clone();
                close_btn.connect_clicked(move |_| {
                    st_cl.borrow().window_tracker.close(&wid_cl);
                    if let (Some(c), Some(r)) = (card_w.upgrade(), row_w.upgrade()) {
                        r.remove(&c);
                        if r.first_child().is_none() {
                            pop_cl.hide_now();
                        } else {
                            let (w, h) = pop_cl.fit();
                            pop_cl.bubble.reshape(0.0, 0.0, w, h);
                        }
                    }
                });
            }
            top.append(&close_btn);
            card.append(&top);

            // Live thumbnail area (starts with crisp app icon placeholder, swaps to live KWin capture!)
            let thumb_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
            thumb_box.set_size_request(THUMB_W, THUMB_H);
            thumb_box.set_halign(gtk4::Align::Center);
            thumb_box.set_valign(gtk4::Align::Center);

            let placeholder_ic = make_app_icon(w_icon, 44);
            placeholder_ic.set_halign(gtk4::Align::Center);
            placeholder_ic.set_valign(gtk4::Align::Center);
            placeholder_ic.set_vexpand(true);
            thumb_box.append(&placeholder_ic);

            if w.minimized {
                let min_lbl = gtk4::Label::new(Some("Minimizada"));
                min_lbl.add_css_class("wprev-min-pill");
                min_lbl.set_halign(gtk4::Align::Center);
                thumb_box.append(&min_lbl);
            }

            // Clicking thumbnail or card header activates this exact window and hides preview!
            let click_area = gtk4::Button::new();
            click_area.add_css_class("wprev-thumb-btn");
            click_area.set_child(Some(&thumb_box));
            {
                let st_a = self.state.clone();
                let wid_a = w.id.clone();
                let pop_a = self.clone();
                click_area.connect_clicked(move |_| {
                    st_a.borrow().window_tracker.activate(&wid_a);
                    pop_a.hide_now();
                });
            }
            card.append(&click_area);

            // Middle-click on card also closes this window
            {
                let mid = gtk4::GestureClick::new();
                mid.set_button(2);
                let st_m = self.state.clone();
                let wid_m = w.id.clone();
                let pop_m = self.clone();
                mid.connect_pressed(move |g, _, _, _| {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    st_m.borrow().window_tracker.close(&wid_m);
                    pop_m.hide_now();
                });
                card.add_controller(mid);
            }

            // Drag-and-drop spring-load: holding dragged files over a preview card for 280ms
            // raises that exact window to the front so you can drop the files right into it!
            {
                let dnd_card = gtk4::DropControllerMotion::new();
                let dnd_gen = Rc::new(Cell::new(0u64));
                let dg_e = dnd_gen.clone();
                let st_d = self.state.clone();
                let wid_d = w.id.clone();
                let pop_d = self.clone();
                dnd_card.connect_enter(move |_, _, _| {
                    let g = dg_e.get().wrapping_add(1);
                    dg_e.set(g);
                    let dg2 = dg_e.clone();
                    let st2 = st_d.clone();
                    let wid2 = wid_d.clone();
                    let pop2 = pop_d.clone();
                    glib::timeout_add_local_once(Duration::from_millis(280), move || {
                        if dg2.get() == g {
                            st2.borrow().window_tracker.activate(&wid2);
                            pop2.hide_now();
                        }
                    });
                });
                let dg_l = dnd_gen;
                dnd_card.connect_leave(move |_| {
                    dg_l.set(dg_l.get().wrapping_add(1));
                });
                card.add_controller(dnd_card);
            }

            thumb_slots.push((w.id.clone(), thumb_box.downgrade()));
            cards_row.append(&card);
        }

        // Scroll horizontally when > 4 windows so popup never overflows the screen!
        let max_popup_w = (sw - 24).max(260);
        let est_w = ((count as i32) * (THUMB_W + 24) + 22).min(max_popup_w);
        if count > 4 || est_w >= max_popup_w {
            let sc = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Automatic)
                .vscrollbar_policy(gtk4::PolicyType::Never)
                .propagate_natural_height(true)
                .propagate_natural_width(true)
                .max_content_width(max_popup_w - 20)
                .child(&cards_row)
                .build();
            sc.add_css_class("qp-scroll");
            self.root_box.append(&sc);
        } else {
            self.root_box.append(&cards_row);
        }

        self.middle.set(anchor_x);
        self.anchor.set((0, (sh - anchor_y_bottom).clamp(10, (sh - 160).max(10))));
        self.glass.sync_style();
        let (w, h) = self.fit();
        self.win.present();
        self.bubble.pop_in_at(0.0, 0.0, w, h);

        // Capture live window thumbnails asynchronously off-thread (never blocks GTK main thread!)
        let (tx, rx) = mpsc::channel::<(usize, RgbBuf)>();
        let uuids: Vec<(usize, String)> = thumb_slots
            .iter()
            .enumerate()
            .map(|(i, (id, _))| (i, id.clone()))
            .collect();
        let cg_worker = self.capture_gen.clone();
        std::thread::spawn(move || {
            for (idx, wid) in uuids {
                if cg_worker.load(Ordering::Relaxed) != my_cap_gen {
                    break;
                }
                if let Some(buf) = capture_window_thumbnail(&wid, THUMB_W as u32, THUMB_H as u32) {
                    if cg_worker.load(Ordering::Relaxed) != my_cap_gen {
                        break;
                    }
                    if tx.send((idx, buf)).is_err() {
                        break;
                    }
                }
            }
        });

        let cg_ui = self.capture_gen.clone();
        let win_ui = self.win.downgrade();
        glib::timeout_add_local(Duration::from_millis(25), move || {
            if cg_ui.load(Ordering::Relaxed) != my_cap_gen {
                return glib::ControlFlow::Break;
            }
            if win_ui.upgrade().map(|w| !w.is_visible()).unwrap_or(true) {
                return glib::ControlFlow::Break;
            }
            loop {
                match rx.try_recv() {
                    Ok((idx, buf)) => {
                        if let Some((_, weak_box)) = thumb_slots.get(idx) {
                            if let Some(tbox) = weak_box.upgrade() {
                                while let Some(c) = tbox.first_child() {
                                    tbox.remove(&c);
                                }
                                let tex = rgb_buf_to_texture(buf);
                                let pic = gtk4::Picture::for_paintable(&tex);
                                pic.set_content_fit(gtk4::ContentFit::Contain);
                                pic.set_can_shrink(true);
                                // As big as the picture itself, so the corners it rounds are its own
                                let (w, h) = (tex.width().max(1) as f64, tex.height().max(1) as f64);
                                let scale = (THUMB_W as f64 / w).min(THUMB_H as f64 / h);
                                pic.set_size_request((w * scale) as i32, (h * scale) as i32);
                                pic.set_overflow(gtk4::Overflow::Hidden);
                                pic.set_halign(gtk4::Align::Center);
                                pic.set_valign(gtk4::Align::Center);
                                pic.set_vexpand(true);
                                pic.add_css_class("wprev-thumb-img");
                                tbox.append(&pic);
                            }
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                    Err(mpsc::TryRecvError::Disconnected) => return glib::ControlFlow::Break,
                }
            }
        });
    }
}
