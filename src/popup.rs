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

/// How far from an edge the pointer can grab it, outside and inside the panel, and how much of each
/// side counts as its corner.
const GRAB_OUT: f64 = 9.0;
const GRAB_IN: f64 = 5.0;
const GRAB_CORNER: f64 = 24.0;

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
    /// Opened and closed all the time: a short entrance, and ready for the next one for a while.
    pub quick: bool,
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

/// Sides of the panel being dragged: -1 left or top, 1 right or bottom, 0 none.
type Sides = (i8, i8);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// How a panel with adjustable size reacts to it.
pub struct Resizing {
    /// Smallest size that makes sense for the content.
    pub smallest: Box<dyn Fn() -> (i32, i32)>,
    /// Gives the content a new size; called at most once per frame.
    pub apply: Box<dyn Fn(i32, i32)>,
    /// The user let go: position and size to remember.
    pub done: Box<dyn Fn(f64, f64, i32, i32)>,
}

#[derive(Clone)]
pub struct Popup {
    pub win: gtk4::Window,
    fixed: gtk4::Fixed,
    resizable: Rc<Cell<bool>>,
    /// Size set from outside, instead of the one the content would like.
    size: Rc<Cell<Option<(i32, i32)>>>,
    glass: GlassPanel,
    bubble: BubbleDragHandle,
    backdrop: gtk4::Box,
    state: SharedState,
    place: Rc<Cell<Place>>,
    just_opened: Rc<Cell<bool>>,
    /// How long it keeps what it needs to draw after closing.
    rest_after: Duration,
    /// Closed or opened since then: the last count is the good one.
    rests: Rc<Cell<u32>>,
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
        let resizable = Rc::new(Cell::new(false));
        let bubble = {
            let resizable = resizable.clone();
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
                BubblePhysicsTuning { quick_entrance: spec.quick, ..BubblePhysicsTuning::popup() },
                move || {
                    let (w, h) = usable_area(&st_bounds);
                    (w as f64, h as f64)
                },
                move |x, y, cx, cy, w, h| {
                    if resizable.get() && sides_at(x, y, Bounds { x: cx, y: cy, w, h }) != (0, 0) {
                        return false;
                    }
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
            fixed: fixed.clone(),
            resizable,
            size: Rc::new(Cell::new(None)),
            glass: glass.clone(),
            bubble: bubble.clone(),
            backdrop,
            state: state.clone(),
            place: Rc::new(Cell::new(Place::AboveDock { x: 0.0 })),
            just_opened: Rc::new(Cell::new(false)),
            rest_after: Duration::from_millis(if spec.quick { 45_000 } else { 400 }),
            rests: Rc::default(),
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
            let me = popup.clone();
            win.connect_hide(move |_| {
                bubble.cancel_anim();
                kwin::clear_slot(slot);
                for cb in callbacks.borrow().clone() {
                    cb(false);
                }
                glass.set_dragging(false);
                glass.clear_cache();
                me.rest();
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

    /// Lets the user change the size of the panel by dragging its edges and corners.
    pub fn make_resizable(&self, how: Resizing) {
        self.resizable.set(true);
        let how = Rc::new(how);

        let pointer = gtk4::EventControllerMotion::new();
        pointer.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let held: Rc<Cell<Option<(Sides, Bounds)>>> = Rc::new(Cell::new(None));
        {
            let (me, held) = (self.clone(), held.clone());
            let shown = Cell::new((0i8, 0i8));
            pointer.connect_motion(move |_, x, y| {
                let sides = held.get().map_or_else(|| sides_at(x, y, me.bounds()), |(sides, _)| sides);
                if shown.replace(sides) != sides {
                    me.fixed.set_cursor_from_name(cursor_for(sides));
                }
            });
        }
        self.fixed.add_controller(pointer);

        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);
        drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let (me, held) = (self.clone(), held.clone());
            drag.connect_drag_begin(move |g, x, y| {
                let bounds = me.bounds();
                let sides = sides_at(x, y, bounds);
                if sides == (0, 0) {
                    g.set_state(gtk4::EventSequenceState::Denied);
                    return;
                }
                held.set(Some((sides, bounds)));
                // Also keeps the click outside from closing the panel
                g.set_state(gtk4::EventSequenceState::Claimed);
            });
        }
        // The mouse reports its position many times per frame: only the last one is worth a layout
        let wanted: Rc<Cell<Option<Bounds>>> = Rc::new(Cell::new(None));
        let moved = Rc::new(Cell::new(false));
        {
            let (me, held, wanted, moved, how) = (self.clone(), held.clone(), wanted.clone(), moved.clone(), how.clone());
            drag.connect_drag_update(move |_, dx, dy| {
                let Some((sides, from)) = held.get() else {
                    return;
                };
                let next = resized(from, sides, (dx, dy), (how.smallest)(), usable_area(&me.state));
                if next == from && !moved.get() {
                    return;
                }
                if !moved.replace(true) {
                    me.glass.set_dragging(true);
                }
                if wanted.replace(Some(next)).is_none() {
                    let (me, wanted, how) = (me.clone(), wanted.clone(), how.clone());
                    me.fixed.clone().add_tick_callback(move |_, _| {
                        if let Some(b) = wanted.take() {
                            me.take_size(b, &how);
                        }
                        glib::ControlFlow::Break
                    });
                }
            });
        }
        drag.connect_drag_end({
            let me = self.clone();
            move |_, _, _| {
                if held.take().is_none() || !moved.replace(false) {
                    return;
                }
                if let Some(b) = wanted.take() {
                    me.take_size(b, &how);
                }
                me.glass.set_dragging(false);
                let b = me.bounds();
                (how.done)(b.x, b.y, b.w as i32, b.h as i32);
            }
        });
        self.fixed.add_controller(drag);
    }

    /// Where the panel is and how big it is.
    fn bounds(&self) -> Bounds {
        let (x, y) = self.bubble.pos();
        let (w, h) = self.glass.overlay.size_request();
        Bounds { x, y, w: w as f64, h: h as f64 }
    }

    pub fn top(&self) -> i32 {
        self.bubble.pos().1 as i32
    }

    fn take_size(&self, b: Bounds, how: &Resizing) {
        (how.apply)(b.w as i32, b.h as i32);
        self.size.set(Some((b.w as i32, b.h as i32)));
        self.glass.overlay.set_size_request(b.w as i32, b.h as i32);
        self.bubble.set_moved_by_user();
        self.bubble.reshape(b.x, b.y, b.w, b.h);
    }

    /// Loads what is needed to draw with the graphics card, so that the first time does not wait for it.
    pub fn prepare(&self) {
        if !self.win.is_realized() {
            crate::state::draw_with_gpu(&self.win);
            self.rest();
        }
    }

    /// The window lets go of its renderer and its buffers in the graphics card, and gets others when it
    /// opens again.
    fn rest(&self) {
        let turn = self.rests.get().wrapping_add(1);
        self.rests.set(turn);
        let (win, rests) = (self.win.clone(), self.rests.clone());
        glib::timeout_add_local_once(self.rest_after, move || {
            if rests.get() != turn {
                return;
            }
            if !win.is_visible() {
                WidgetExt::unrealize(&win);
            }
            trim_heap();
            crate::state::release_code_soon();
        });
    }

    /// Fixes the size of the panel, used the next time it opens or is centered.
    pub fn set_size(&self, w: i32, h: i32) {
        self.size.set(Some((w, h)));
    }

    /// Biggest panel that fits on the screen.
    pub fn largest(&self) -> (i32, i32) {
        let (w, h) = usable_area(&self.state);
        (w - 2 * GAP as i32, h - 2 * GAP as i32)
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
        let b = self.bounds();
        let before = (b.w, b.h);
        let (x, y, w, h) = self.layout();
        if (w, h) != before {
            // A size to go back to as well: that cannot be animated
            self.bubble.reshape(x, y, w, h);
        }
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
        crate::state::draw_with_gpu(&self.win);

        let (x, y, w, h) = self.layout();
        if self.is_visible() {
            // Another panel in the same window: it takes its place at once, without coming in again
            self.bubble.settle_at(x, y, w, h);
            return;
        }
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
        let (least, natural) = panel.preferred_size();
        let (w, h) = match self.size.get() {
            Some((w, h)) => (w.max(least.width()), h.max(least.height())),
            None => (natural.width(), natural.height()),
        };
        let h = h.min(area_h - 2 * GAP as i32);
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

/// Edges of the panel within reach of the pointer at `(px, py)`.
fn sides_at(px: f64, py: f64, b: Bounds) -> Sides {
    let near = |at: f64, size: f64, margin: f64| -> i8 {
        if at < margin {
            -1
        } else if at > size - margin {
            1
        } else {
            0
        }
    };
    let (x, y) = (px - b.x, py - b.y);
    if x < -GRAB_OUT || y < -GRAB_OUT || x > b.w + GRAB_OUT || y > b.h + GRAB_OUT {
        return (0, 0);
    }
    match (near(x, b.w, GRAB_IN), near(y, b.h, GRAB_IN)) {
        (0, 0) => (0, 0),
        (sx, 0) => (sx, near(y, b.h, GRAB_CORNER)),
        (0, sy) => (near(x, b.w, GRAB_CORNER), sy),
        corner => corner,
    }
}

fn cursor_for(sides: Sides) -> Option<&'static str> {
    match sides {
        (0, 0) => None,
        (_, 0) => Some("ew-resize"),
        (0, _) => Some("ns-resize"),
        (x, y) if x == y => Some("nwse-resize"),
        _ => Some("nesw-resize"),
    }
}

/// `from` after dragging `sides` by `(dx, dy)`: the opposite edges stay where they are.
fn resized(from: Bounds, sides: Sides, (dx, dy): (f64, f64), smallest: (i32, i32), area: (i32, i32)) -> Bounds {
    let along = |pos: f64, size: f64, side: i8, by: f64, least: i32, area: i32| -> (f64, f64) {
        let (pos, size, least) = (pos.round(), size.round(), least as f64);
        let end = pos + size;
        match side {
            -1 => {
                let start = (pos + by.round()).min(end - least).max(GAP);
                (start, end - start)
            }
            1 => (pos, (size + by.round()).min(area as f64 - GAP - pos).max(least)),
            _ => (pos, size),
        }
    };
    let (x, w) = along(from.x, from.w, sides.0, dx, smallest.0, area.0);
    let (y, h) = along(from.y, from.h, sides.1, dy, smallest.1, area.1);
    Bounds { x, y, w, h }
}

fn clamp_to(pos: f64, size: f64, area: i32) -> f64 {
    pos.clamp(GAP, (area as f64 - size - GAP).max(GAP))
}

#[cfg(test)]
mod tests {
    use super::{clamp_to, resized, sides_at, Bounds};

    const PANEL: Bounds = Bounds { x: 100.0, y: 100.0, w: 600.0, h: 400.0 };

    #[test]
    fn edges_and_corners() {
        assert_eq!(sides_at(400.0, 300.0, PANEL), (0, 0));
        assert_eq!(sides_at(96.0, 300.0, PANEL), (-1, 0));
        assert_eq!(sides_at(704.0, 300.0, PANEL), (1, 0));
        assert_eq!(sides_at(400.0, 98.0, PANEL), (0, -1));
        // Close to the end of an edge both change
        assert_eq!(sides_at(690.0, 98.0, PANEL), (1, -1));
        assert_eq!(sides_at(80.0, 300.0, PANEL), (0, 0));
    }

    #[test]
    fn resizing_keeps_the_other_edge_and_the_limits() {
        let area = (1366, 712);
        let to = |sides, by| resized(PANEL, sides, by, (400, 300), area);
        assert_eq!(to((0, -1), (50.0, -40.0)), Bounds { y: 60.0, h: 440.0, ..PANEL });
        assert_eq!(to((1, 0), (120.0, 9.0)), Bounds { w: 720.0, ..PANEL });
        assert_eq!(to((-1, 0), (900.0, 0.0)), Bounds { x: 300.0, w: 400.0, ..PANEL });
        assert_eq!(to((-1, -1), (-900.0, -900.0)), Bounds { x: 8.0, y: 8.0, w: 692.0, h: 492.0 });
        assert_eq!(to((1, 1), (9000.0, 9000.0)), Bounds { w: 1258.0, h: 604.0, ..PANEL });
    }

    #[test]
    fn panels_stay_inside_the_area() {
        assert_eq!(clamp_to(500.0, 200.0, 1000), 500.0);
        assert_eq!(clamp_to(950.0, 200.0, 1000), 792.0);
        assert_eq!(clamp_to(-40.0, 200.0, 1000), 8.0);
        // Bigger than the screen: pinned to the start instead of panicking
        assert_eq!(clamp_to(50.0, 2000.0, 1000), 8.0);
    }
}
