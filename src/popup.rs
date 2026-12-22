//! Window shared by every panel that opens from the taskbar (sound, network, clipboard...) and by the
//! context menu: a fullscreen transparent layer surface with one glass panel on it, soap-bubble drag,
//! dismissal, and the only place that decides where a panel goes and how big it is.

use crate::bubble_physics::{BubbleDragHandle, BubblePhysicsTuning};
use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::kwin_glass_bridge as kwin;
use crate::state::{trim_heap, SharedState};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Space between a panel and the taskbar, and between a panel and the other screen edges.
const GAP: f64 = 8.0;

pub struct PopupSpec {
    pub title: &'static str,
    pub namespace: &'static str,
    /// Position in the shared memory read by the KWin effect, and window id it is matched with.
    pub slot: usize,
    pub win_id: u32,
    pub glass: GlassPanelOptions,
    /// Whether a drag may start at `(x, y)` of a panel of size `(w, h)`.
    pub drag_zone: fn(x: f64, y: f64, w: f64, h: f64) -> bool,
    /// Close as soon as the focus leaves, even if it goes to another window of the shell.
    pub strict_focus: bool,
    /// Take the keyboard at once, so that typing works without clicking first.
    pub grab_keyboard: bool,
}

#[derive(Clone, Copy)]
enum Place {
    /// Centered on `x`, resting on the taskbar: it grows upwards.
    AboveDock { x: f64 },
    /// Where the user left it, or in the middle of the screen.
    Free { saved: Option<(f64, f64)> },
    /// At a point of the screen; `above` puts the bottom edge there instead of the top one.
    At { x: f64, y: f64, above: bool },
}

#[derive(Clone)]
pub struct Popup {
    pub win: gtk4::Window,
    glass: GlassPanel,
    bubble: BubbleDragHandle,
    backdrop: gtk4::Box,
    state: SharedState,
    place: Rc<Cell<Place>>,
    just_opened: Rc<Cell<bool>>,
    on_visibility: Rc<RefCell<Vec<Rc<dyn Fn(bool)>>>>,
    on_moved: Rc<RefCell<Option<Rc<dyn Fn(f64, f64)>>>>,
    /// Extra reasons to stay open when the focus leaves.
    keep_open: Rc<RefCell<Option<Rc<dyn Fn() -> bool>>>>,
}

impl Popup {
    pub fn new(
        app: &gtk4::Application,
        state: &SharedState,
        monitor: Option<&gdk::Monitor>,
        spec: PopupSpec,
        content: &impl IsA<gtk4::Widget>,
    ) -> Self {
        let win = gtk4::Window::builder()
            .application(app)
            .title(spec.title)
            .decorated(false)
            .build();
        win.set_hide_on_close(true);
        win.add_css_class("transparent-window");
        if gtk4_layer_shell::is_supported() {
            win.init_layer_shell();
            win.set_monitor(monitor);
            win.set_namespace(Some(spec.namespace));
            win.set_layer(Layer::Overlay);
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                win.set_anchor(edge, true);
            }
            win.set_exclusive_zone(-1);
            win.set_keyboard_mode(if spec.grab_keyboard {
                KeyboardMode::Exclusive
            } else {
                KeyboardMode::OnDemand
            });
        }

        let fixed = gtk4::Fixed::new();
        fixed.set_hexpand(true);
        fixed.set_vexpand(true);

        // Behind the panel: a click anywhere else closes it
        let backdrop = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        backdrop.add_css_class("launcher-click-catcher");
        {
            let outside = gtk4::GestureClick::new();
            outside.set_button(0);
            let win_o = win.clone();
            outside.connect_pressed(move |g, _, _, _| {
                g.set_state(gtk4::EventSequenceState::Claimed);
                win_o.set_visible(false);
            });
            backdrop.add_controller(outside);
        }
        fixed.put(&backdrop, 0.0, 0.0);

        let pos = Rc::new(Cell::new((0.0f64, 0.0f64)));
        let glass = {
            let pos = pos.clone();
            GlassPanel::new(
                state.clone(),
                spec.glass,
                Some(Rc::new(move |_, _| {
                    let (x, y) = pos.get();
                    (x as f32, y as f32)
                })),
            )
        };
        glass.set_content(content);
        fixed.put(&glass.overlay, 0.0, 0.0);
        win.set_child(Some(&fixed));

        let on_moved: Rc<RefCell<Option<Rc<dyn Fn(f64, f64)>>>> = Rc::new(RefCell::new(None));
        let bubble = {
            let on_moved = on_moved.clone();
            let (slot, win_id, radius) = (spec.slot, spec.win_id, spec.glass.radius);
            let zone = spec.drag_zone;
            let st_bounds = state.clone();
            let (g_start, g_frame, g_end) = (glass.clone(), glass.clone(), glass.clone());
            let st_end = state.clone();
            let pos_frame = pos.clone();
            BubbleDragHandle::attach(
                &fixed,
                &glass.overlay,
                (0.0, 0.0),
                Some(win_id),
                BubblePhysicsTuning::popup(),
                move || {
                    let (w, h) = usable_area(&st_bounds);
                    (w as f64, h as f64)
                },
                move |x, y, cx, cy, w, h| {
                    let (x, y) = (x - cx, y - cy);
                    x >= 0.0 && x <= w && y >= 0.0 && y <= h && zone(x, y, w, h)
                },
                Some(Rc::new(move || g_start.set_dragging(true))),
                Some(Rc::new(move |x, y, w, h, sx, sy, rot| {
                    pos_frame.set((x, y));
                    g_frame.update_drag_pos(x, y);
                    kwin::set_panel_rect(
                        slot, win_id, 2, x as f32, y as f32, w as f32, h as f32, radius,
                        sx as f32, sy as f32, rot as f32, 1.0,
                    );
                })),
                Some(Rc::new(move |x, y| {
                    if let Some(cb) = on_moved.borrow().as_ref() {
                        cb(x, y);
                    }
                    g_end.set_dragging(false);
                    if !st_end.borrow().use_live_gpu_blur() {
                        g_end.clear_cache();
                        g_end.queue_draw();
                    }
                })),
            )
        };

        let popup = Self {
            win: win.clone(),
            glass: glass.clone(),
            bubble: bubble.clone(),
            backdrop,
            state: state.clone(),
            place: Rc::new(Cell::new(Place::AboveDock { x: 0.0 })),
            just_opened: Rc::new(Cell::new(false)),
            on_visibility: Rc::new(RefCell::new(Vec::new())),
            on_moved,
            keep_open: Rc::new(RefCell::new(None)),
        };

        let keys = gtk4::EventControllerKey::new();
        {
            let win_k = win.clone();
            keys.connect_key_pressed(move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    win_k.set_visible(false);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        win.add_controller(keys);

        {
            let opened = popup.just_opened.clone();
            let app_f = app.clone();
            let strict = spec.strict_focus;
            let keep_open = popup.keep_open.clone();
            win.connect_is_active_notify(move |w| {
                if w.is_active() || opened.get() || !w.is_visible() {
                    return;
                }
                if strict {
                    w.set_visible(false);
                    return;
                }
                // The focus may be on its way to a dropdown or to another panel of the shell
                let (w, opened, app) = (w.clone(), opened.clone(), app_f.clone());
                let keep_open = keep_open.clone();
                glib::timeout_add_local_once(Duration::from_millis(60), move || {
                    let ours = app.windows().iter().any(|o| o.is_active())
                        || keep_open.borrow().as_ref().is_some_and(|f| f());
                    if w.is_visible() && !opened.get() && !ours {
                        w.set_visible(false);
                    }
                });
            });
        }

        {
            let callbacks = popup.on_visibility.clone();
            win.connect_show(move |_| {
                for cb in callbacks.borrow().clone() {
                    cb(true);
                }
            });
            let callbacks = popup.on_visibility.clone();
            let slot = spec.slot;
            win.connect_hide(move |_| {
                bubble.cancel_anim();
                kwin::clear_slot(slot);
                for cb in callbacks.borrow().clone() {
                    cb(false);
                }
                glass.set_dragging(false);
                glass.clear_cache();
                trim_heap();
            });
        }

        {
            let p = popup.clone();
            let restyle = Rc::new(move || p.sync_style());
            restyle();
            let mut st = state.borrow_mut();
            st.on_change.push(restyle);
            st.on_monitor_change.push(Rc::new(move |mon| {
                if gtk4_layer_shell::is_supported() {
                    win.set_visible(false);
                    win.set_monitor(Some(mon));
                }
            }));
        }
        popup
    }

    fn sync_style(&self) {
        if self.state.borrow().config.dark {
            self.win.remove_css_class("light-glass-text");
        } else {
            self.win.add_css_class("light-glass-text");
        }
        self.glass.sync_style();
    }

    /// `cb(true)` when it opens, `cb(false)` when it closes (release the content there).
    pub fn connect_visibility(&self, cb: impl Fn(bool) + 'static) {
        self.on_visibility.borrow_mut().push(Rc::new(cb));
    }

    /// Called with the new position when the user drags the panel somewhere else.
    pub fn connect_moved(&self, cb: impl Fn(f64, f64) + 'static) {
        *self.on_moved.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn keep_open_while(&self, cb: impl Fn() -> bool + 'static) {
        *self.keep_open.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn is_visible(&self) -> bool {
        self.win.is_visible()
    }

    pub fn hide(&self) {
        self.win.set_visible(false);
    }

    /// Ignores the next focus changes, for controls that open their own popover.
    pub fn hold_open(&self, ms: u64) {
        self.just_opened.set(true);
        let opened = self.just_opened.clone();
        glib::timeout_add_local_once(Duration::from_millis(ms), move || opened.set(false));
    }

    /// Opens resting on the taskbar, centered on `x`. The content must be in place already.
    pub fn open_above_dock(&self, x: i32) {
        self.open(Place::AboveDock { x: x as f64 });
    }

    pub fn open_free(&self, saved: Option<(f64, f64)>) {
        self.open(Place::Free { saved });
    }

    /// Back to the middle of the screen, gliding.
    pub fn center(&self) {
        self.place.set(Place::Free { saved: None });
        let (x, y, w, h) = self.layout();
        self.bubble.glide_to(x, y, w, h);
    }

    pub fn open_at(&self, x: i32, y: i32, above: bool) {
        self.open(Place::At {
            x: x as f64,
            y: y as f64,
            above,
        });
    }

    fn open(&self, place: Place) {
        self.place.set(place);
        self.hold_open(300);
        self.sync_style();

        let (area_w, area_h) = usable_area(&self.state);
        if gtk4_layer_shell::is_supported() {
            let dock = self.state.borrow().dock_reserved_bottom;
            self.win.set_margin(Edge::Bottom, dock);
        }
        self.backdrop.set_size_request(area_w, area_h);

        let (x, y, w, h) = self.layout();
        self.bubble.pop_in_at(x, y, w, h);
        self.win.present();
    }

    /// Call after changing the content while it is open: the panel takes its new size and keeps
    /// resting on the taskbar (or stays where the user dragged it).
    pub fn refit(&self) {
        if !self.is_visible() {
            return;
        }
        let (mut x, mut y, w, h) = self.layout();
        if self.bubble.was_moved_by_user() {
            let (area_w, area_h) = usable_area(&self.state);
            let (cur_x, cur_y) = self.bubble.pos();
            x = clamp_to(cur_x, w, area_w);
            y = clamp_to(cur_y, h, area_h);
        }
        self.bubble.reshape(x, y, w, h);
    }

    /// Size and position for the current content. `gtk4::Fixed` gives its children their *minimum*
    /// size, so the size we want is also set as the minimum: what is computed is what is drawn.
    fn layout(&self) -> (f64, f64, f64, f64) {
        let (area_w, area_h) = usable_area(&self.state);
        let panel = &self.glass.overlay;
        panel.set_size_request(-1, -1);
        let (_, natural) = panel.preferred_size();
        let w = natural.width();
        let h = natural.height().min(area_h - 2 * GAP as i32);
        panel.set_size_request(w, h);

        let (w, h) = (w as f64, h as f64);
        let (x, y) = match self.place.get() {
            Place::AboveDock { x } => (x - w * 0.5, area_h as f64 - h - GAP),
            Place::Free { saved } => saved.unwrap_or(((area_w as f64 - w) * 0.5, (area_h as f64 - h) * 0.5)),
            Place::At { x, y, above } => (x, if above { y - h } else { y }),
        };
        (clamp_to(x, w, area_w), clamp_to(y, h, area_h), w, h)
    }
}

/// Screen area above the taskbar, which is the size of the popup window.
fn usable_area(state: &SharedState) -> (i32, i32) {
    let st = state.borrow();
    (
        st.screen_w as i32,
        (st.screen_h as i32 - st.dock_reserved_bottom).max(240),
    )
}

fn clamp_to(pos: f64, size: f64, area: i32) -> f64 {
    pos.clamp(GAP, (area as f64 - size - GAP).max(GAP))
}

#[cfg(test)]
mod tests {
    use super::clamp_to;

    #[test]
    fn panels_stay_inside_the_area() {
        assert_eq!(clamp_to(500.0, 200.0, 1000), 500.0);
        assert_eq!(clamp_to(950.0, 200.0, 1000), 792.0);
        assert_eq!(clamp_to(-40.0, 200.0, 1000), 8.0);
        // Bigger than the screen: pinned to the start instead of panicking
        assert_eq!(clamp_to(50.0, 2000.0, 1000), 8.0);
    }
}
