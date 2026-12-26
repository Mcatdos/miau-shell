//! The surface where a picture is seen: zoom around the pointer, drag to move, and a small map when it
//! does not fit. The editor paints its own content on it.

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

pub const MOST: f64 = 32.0;
pub const LEAST: f64 = 0.02;
const MAP: f64 = 150.0;

/// Where the picture is inside of the widget.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Placing {
    pub x: f64,
    pub y: f64,
    /// Points of the widget for each pixel of the picture.
    pub scale: f64,
}

impl Placing {
    pub fn to_widget(self, (x, y): (f64, f64)) -> (f64, f64) {
        (self.x + x * self.scale, self.y + y * self.scale)
    }

    pub fn to_picture(self, (x, y): (f64, f64)) -> (f64, f64) {
        ((x - self.x) / self.scale, (y - self.y) / self.scale)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// All of it, without making it bigger than it is.
    #[default]
    Fit,
    /// Without leaving empty borders.
    Fill,
    Free,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Press,
    Drag,
    Release,
    Hover,
    Leave,
}

#[derive(Clone, Copy, Debug)]
pub struct Touch {
    pub phase: Phase,
    /// In pixels of the picture.
    pub at: (f64, f64),
    /// In points of the widget.
    pub on: (f64, f64),
    pub keys: gdk::ModifierType,
}

type Painter = Rc<dyn Fn(&gtk4::Snapshot, Placing)>;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Dragging {
    #[default]
    Nothing,
    Tool,
    Moving,
    Map,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Canvas {
        pub texture: RefCell<Option<gdk::Texture>>,
        pub leaving: RefCell<Option<(gdk::Texture, (f64, f64), i64, i64)>>,
        pub painter: RefCell<Option<super::Painter>>,
        pub over: RefCell<Option<super::Painter>>,
        /// Of the picture, in its pixels.
        pub size: Cell<(f64, f64)>,
        pub mode: Cell<Mode>,
        /// 1 is one pixel of the picture for each one of the screen.
        pub zoom: Cell<f64>,
        /// Point of the picture in the middle of the widget.
        pub center: Cell<(f64, f64)>,
        pub margin: Cell<f64>,
        pub map: Cell<bool>,
        pub checks: Cell<bool>,
        pub alpha: Cell<bool>,
        /// It changes many times per second.
        pub moving: Cell<bool>,
        pub wheel_turns_pages: Cell<bool>,
        /// Where the zoom is going: value, point of the widget and point of the picture.
        pub going: Cell<Option<(f64, (f64, f64), (f64, f64))>>,
        pub ticking: Cell<bool>,
        pub dragging: Cell<Dragging>,
        pub drag_from: Cell<(f64, f64)>,
        pub tool: RefCell<Option<Rc<dyn Fn(Touch) -> bool>>>,
        pub on_change: RefCell<Vec<Rc<dyn Fn()>>>,
        pub on_page: RefCell<Option<Rc<dyn Fn(i32)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "MiauCanvas";
        type Type = super::Canvas;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Canvas {
        fn constructed(&self) {
            self.parent_constructed();
            self.zoom.set(1.0);
            self.map.set(true);
            self.obj().listen();
        }
    }

    impl WidgetImpl for Canvas {
        fn measure(&self, _: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (40, 320, -1, -1)
        }

        fn size_allocate(&self, w: i32, h: i32, baseline: i32) {
            self.parent_size_allocate(w, h, baseline);
            self.obj().settle();
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.obj().paint(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Canvas {
    pub fn new(margin: f64) -> Self {
        let me: Self = glib::Object::new();
        me.set_hexpand(true);
        me.set_vexpand(true);
        me.set_overflow(gtk4::Overflow::Hidden);
        me.imp().margin.set(margin);
        me
    }

    // ------------------------------------------------------------- content

    /// Another picture. `keep` leaves the zoom where it was, for the same picture with other colors.
    pub fn show(&self, texture: Option<gdk::Texture>, natural: (usize, usize), alpha: bool, keep: bool, fade: Duration) {
        let i = self.imp();
        let before = i.texture.replace(texture);
        if !fade.is_zero() {
            if let Some(t) = before {
                *i.leaving.borrow_mut() = Some((t, i.size.get(), 0, fade.as_micros() as i64));
                self.animate();
            }
        }
        i.alpha.set(alpha);
        self.set_size(natural, keep);
    }

    /// A picture that moves is not still enough to notice how it is made smaller, and the good way has to
    /// prepare several copies of each frame.
    pub fn set_moving(&self, on: bool) {
        self.imp().moving.set(on);
    }

    /// The same picture in better detail.
    pub fn sharpen(&self, texture: gdk::Texture) {
        *self.imp().texture.borrow_mut() = Some(texture);
        self.queue_draw();
    }

    pub fn set_size(&self, natural: (usize, usize), keep: bool) {
        let i = self.imp();
        let size = (natural.0 as f64, natural.1 as f64);
        let changed = i.size.replace(size) != size;
        if !keep {
            i.going.set(None);
            i.mode.set(Mode::Fit);
            i.center.set((size.0 / 2.0, size.1 / 2.0));
        } else if changed && i.mode.get() == Mode::Free {
            i.center.set((size.0 / 2.0, size.1 / 2.0));
        }
        self.settle();
        self.queue_draw();
    }

    pub fn texture(&self) -> Option<gdk::Texture> {
        self.imp().texture.borrow().clone()
    }

    pub fn set_painter(&self, painter: impl Fn(&gtk4::Snapshot, Placing) + 'static) {
        *self.imp().painter.borrow_mut() = Some(Rc::new(painter));
    }

    pub fn set_over(&self, painter: impl Fn(&gtk4::Snapshot, Placing) + 'static) {
        *self.imp().over.borrow_mut() = Some(Rc::new(painter));
    }

    /// Hears the pointer first; what it does not want moves the picture.
    pub fn set_tool(&self, tool: impl Fn(Touch) -> bool + 'static) {
        *self.imp().tool.borrow_mut() = Some(Rc::new(tool));
    }

    pub fn set_checks(&self, on: bool) {
        self.imp().checks.set(on);
        self.queue_draw();
    }

    pub fn set_map(&self, on: bool) {
        self.imp().map.set(on);
    }

    pub fn set_margin(&self, margin: f64) {
        if self.imp().margin.replace(margin) != margin {
            self.settle();
            self.queue_draw();
        }
    }

    pub fn set_wheel_turns_pages(&self, on: bool) {
        self.imp().wheel_turns_pages.set(on);
    }

    pub fn connect_changed(&self, cb: impl Fn() + 'static) {
        self.imp().on_change.borrow_mut().push(Rc::new(cb));
    }

    /// -1 or 1: the wheel asks for another picture.
    pub fn connect_page(&self, cb: impl Fn(i32) + 'static) {
        *self.imp().on_page.borrow_mut() = Some(Rc::new(cb));
    }

    fn changed(&self) {
        for cb in self.imp().on_change.borrow().clone() {
            cb();
        }
    }

    // ---------------------------------------------------------------- zoom

    /// Pixels of the screen for each point.
    fn density(&self) -> f64 {
        self.native().and_then(|n| n.surface()).map_or(self.scale_factor() as f64, |s| s.scale())
    }

    pub fn zoom(&self) -> f64 {
        self.imp().going.get().map_or(self.imp().zoom.get(), |g| g.0)
    }

    pub fn mode(&self) -> Mode {
        self.imp().mode.get()
    }

    fn zoom_for(&self, mode: Mode) -> f64 {
        let i = self.imp();
        let ((w, h), m, d) = (i.size.get(), i.margin.get() * 2.0, self.density());
        let (aw, ah) = ((self.width() as f64 - m).max(16.0) * d, (self.height() as f64 - m).max(16.0) * d);
        if w < 1.0 || h < 1.0 {
            return 1.0;
        }
        match mode {
            Mode::Fit => (aw / w).min(ah / h).min(1.0),
            Mode::Fill => (self.width() as f64 * d / w).max(self.height() as f64 * d / h),
            Mode::Free => i.zoom.get(),
        }
        .clamp(LEAST, MOST)
    }

    pub fn placing(&self) -> Placing {
        let i = self.imp();
        let scale = i.zoom.get() / self.density();
        let (cx, cy) = i.center.get();
        let (x, y) = (self.width() as f64 / 2.0 - cx * scale, self.height() as f64 / 2.0 - cy * scale);
        // On a whole pixel, or a picture at its size would look blurry
        let d = self.density();
        Placing { x: (x * d).round() / d, y: (y * d).round() / d, scale }
    }

    /// Keeps the zoom that corresponds and the picture inside.
    fn settle(&self) {
        let i = self.imp();
        if i.mode.get() != Mode::Free && i.going.get().is_none() {
            i.zoom.set(self.zoom_for(i.mode.get()));
        }
        self.hold();
        self.changed();
    }

    fn hold(&self) {
        let i = self.imp();
        let scale = i.zoom.get() / self.density();
        let (w, h) = i.size.get();
        let axis = |center: f64, size: f64, room: f64| {
            let half = room / 2.0 / scale;
            if size <= half * 2.0 { size / 2.0 } else { center.clamp(half, size - half) }
        };
        let c = i.center.get();
        i.center.set((axis(c.0, w, self.width() as f64), axis(c.1, h, self.height() as f64)));
    }

    /// `around` is a point of the widget that stays where it is; the middle if there is none.
    pub fn zoom_to(&self, zoom: f64, around: Option<(f64, f64)>) {
        self.go(zoom.clamp(LEAST, MOST), Mode::Free, around);
    }

    pub fn set_mode(&self, mode: Mode) {
        self.go(self.zoom_for(mode), mode, None);
    }

    pub fn step(&self, steps: f64, around: Option<(f64, f64)>) {
        self.zoom_to(self.zoom() * 1.25f64.powf(steps), around);
    }

    /// From fitting to its real size, and back.
    pub fn toggle(&self, around: Option<(f64, f64)>) {
        let fit = self.zoom_for(Mode::Fit);
        if self.mode() == Mode::Free && (self.zoom() - fit).abs() > 0.001 {
            self.set_mode(Mode::Fit);
        } else {
            self.zoom_to(if fit < 0.999 { 1.0 } else { 2.0 }, around);
        }
    }

    fn go(&self, zoom: f64, mode: Mode, around: Option<(f64, f64)>) {
        let i = self.imp();
        i.mode.set(mode);
        let on = around.unwrap_or((self.width() as f64 / 2.0, self.height() as f64 / 2.0));
        i.going.set(Some((zoom, on, self.placing().to_picture(on))));
        if !self.is_mapped() {
            self.arrive();
        } else {
            self.animate();
        }
        self.changed();
    }

    fn arrive(&self) {
        let i = self.imp();
        if let Some((zoom, on, at)) = i.going.take() {
            self.place(zoom, on, at);
        }
        self.queue_draw();
    }

    fn place(&self, zoom: f64, on: (f64, f64), at: (f64, f64)) {
        let i = self.imp();
        i.zoom.set(zoom);
        let scale = zoom / self.density();
        i.center.set((at.0 + (self.width() as f64 / 2.0 - on.0) / scale, at.1 + (self.height() as f64 / 2.0 - on.1) / scale));
        self.hold();
    }

    fn animate(&self) {
        let i = self.imp();
        if i.ticking.replace(true) {
            return;
        }
        let last = Cell::new(0i64);
        self.add_tick_callback(move |me, clock| {
            let i = me.imp();
            let now = clock.frame_time();
            let passed = if last.get() == 0 { 16_000 } else { (now - last.get()).clamp(1, 50_000) };
            last.set(now);
            let mut busy = false;
            if let Some((zoom, on, at)) = i.going.get() {
                let k = 1.0 - (-(passed as f64) / 38_000.0).exp();
                let next = i.zoom.get() * (zoom / i.zoom.get()).powf(k);
                if (next / zoom - 1.0).abs() < 0.002 {
                    i.going.set(None);
                    me.place(zoom, on, at);
                } else {
                    me.place(next, on, at);
                    busy = true;
                }
            }
            let ended = {
                let mut leaving = i.leaving.borrow_mut();
                if let Some(l) = leaving.as_mut() {
                    if l.2 == 0 {
                        l.2 = now;
                    }
                    busy |= now - l.2 < l.3;
                    now - l.2 >= l.3
                } else {
                    false
                }
            };
            if ended {
                i.leaving.take();
            }
            me.queue_draw();
            if busy {
                return glib::ControlFlow::Continue;
            }
            i.ticking.set(false);
            glib::ControlFlow::Break
        });
    }

    pub fn move_by(&self, dx: f64, dy: f64) {
        let i = self.imp();
        let scale = i.zoom.get() / self.density();
        let c = i.center.get();
        i.center.set((c.0 - dx / scale, c.1 - dy / scale));
        self.hold();
        self.queue_draw();
        self.changed();
    }

    /// Whether there is something out of sight.
    pub fn overflows(&self) -> bool {
        let i = self.imp();
        let scale = i.zoom.get() / self.density();
        let (w, h) = i.size.get();
        w * scale > self.width() as f64 + 1.0 || h * scale > self.height() as f64 + 1.0
    }

    /// The same view as another one, for comparing.
    pub fn follow(&self, other: &Canvas) {
        let (i, o) = (self.imp(), other.imp());
        let ((w, h), (ow, oh)) = (i.size.get(), o.size.get());
        if ow < 1.0 || oh < 1.0 {
            return;
        }
        i.going.set(None);
        i.mode.set(o.mode.get());
        let c = o.center.get();
        i.center.set((c.0 / ow * w, c.1 / oh * h));
        i.zoom.set(if o.mode.get() == Mode::Free { o.zoom.get() } else { self.zoom_for(o.mode.get()) });
        self.hold();
        self.queue_draw();
    }

    // ------------------------------------------------------------- drawing

    fn map_area(&self) -> Option<(graphene::Rect, f64)> {
        let i = self.imp();
        if !i.map.get() || i.texture.borrow().is_none() || !self.overflows() || self.width() < 500 {
            return None;
        }
        let (w, h) = i.size.get();
        let k = (MAP / w).min(MAP / h);
        let (mw, mh) = (w * k, h * k);
        Some((graphene::Rect::new((self.width() as f64 - mw - 20.0) as f32, (self.height() as f64 - mh - 20.0) as f32, mw as f32, mh as f32), k))
    }

    fn paint(&self, snapshot: &gtk4::Snapshot) {
        let i = self.imp();
        let p = self.placing();
        let rect = |p: Placing, (w, h): (f64, f64)| graphene::Rect::new(p.x as f32, p.y as f32, (w * p.scale) as f32, (h * p.scale) as f32);
        if let Some((t, size, since, lasts)) = &*i.leaving.borrow() {
            // The one that goes, as it fits
            let scale = ((self.width() as f64 / size.0).min(self.height() as f64 / size.1)).min(1.0 / self.density());
            let old = Placing { x: (self.width() as f64 - size.0 * scale) / 2.0, y: (self.height() as f64 - size.1 * scale) / 2.0, scale };
            let now = self.frame_clock().map_or(0, |c| c.frame_time());
            let k = if *since == 0 { 0.0 } else { ((now - since) as f64 / *lasts as f64).clamp(0.0, 1.0) };
            snapshot.push_opacity(1.0 - k);
            snapshot.append_scaled_texture(t, gsk::ScalingFilter::Trilinear, &rect(old, *size));
            snapshot.pop();
            snapshot.push_opacity(k);
        }
        let area = rect(p, i.size.get());
        if i.alpha.get() && i.checks.get() {
            checks(snapshot, &area);
        }
        if let Some(t) = &*i.texture.borrow() {
            let detail = t.width() as f64 / i.size.get().0.max(1.0);
            let filter = match filter_for(i.zoom.get(), detail) {
                gsk::ScalingFilter::Trilinear if i.moving.get() && i.zoom.get() > detail * 0.5 => gsk::ScalingFilter::Linear,
                other => other,
            };
            snapshot.append_scaled_texture(t, filter, &area);
        }
        let painter = i.painter.borrow().clone();
        if let Some(painter) = painter {
            painter(snapshot, p);
        }
        if i.leaving.borrow().is_some() {
            snapshot.pop();
        }
        let over = i.over.borrow().clone();
        if let Some(over) = over {
            over(snapshot, p);
        }
        if let (Some((area, k)), Some(t)) = (self.map_area(), &*i.texture.borrow()) {
            let color = |v: f32, a: f32| gdk::RGBA::new(v, v, v, a);
            let frame = gsk::RoundedRect::from_rect(area, 6.0);
            snapshot.append_outset_shadow(&frame, &color(0.0, 0.45), 0.0, 2.0, 0.0, 10.0);
            snapshot.push_rounded_clip(&frame);
            snapshot.append_scaled_texture(t, gsk::ScalingFilter::Trilinear, &area);
            snapshot.append_color(&color(0.0, 0.45), &area);
            let (x0, y0) = p.to_picture((0.0, 0.0));
            let (x1, y1) = p.to_picture((self.width() as f64, self.height() as f64));
            let (w, h) = i.size.get();
            let (x0, y0, x1, y1) = (x0.max(0.0) * k, y0.max(0.0) * k, x1.min(w) * k, y1.min(h) * k);
            let seen = graphene::Rect::new(area.x() + x0 as f32, area.y() + y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
            snapshot.push_clip(&seen);
            snapshot.append_scaled_texture(t, gsk::ScalingFilter::Trilinear, &area);
            snapshot.pop();
            snapshot.append_border(&gsk::RoundedRect::from_rect(seen, 2.0), &[1.5; 4], &[color(1.0, 0.95); 4]);
            snapshot.pop();
            snapshot.append_border(&frame, &[1.0; 4], &[color(1.0, 0.25); 4]);
        }
    }

    // ------------------------------------------------------------- pointer

    fn listen(&self) {
        let drag = gtk4::GestureDrag::new();
        drag.set_button(0);
        {
            let me = self.downgrade();
            drag.connect_drag_begin(move |g, x, y| {
                let Some(me) = me.upgrade() else { return };
                let button = g.current_button();
                if button == gdk::BUTTON_SECONDARY {
                    g.set_state(gtk4::EventSequenceState::Denied);
                    return;
                }
                let i = me.imp();
                i.drag_from.set((0.0, 0.0));
                let in_map = me.map_area().filter(|(a, _)| a.contains_point(&graphene::Point::new(x as f32, y as f32)));
                i.dragging.set(if in_map.is_some() {
                    Dragging::Map
                } else if button == gdk::BUTTON_PRIMARY && me.touch(Phase::Press, (x, y), g.current_event_state()) {
                    Dragging::Tool
                } else {
                    Dragging::Moving
                });
                if in_map.is_some() {
                    me.go_in_map(x, y);
                }
            });
        }
        {
            let me = self.downgrade();
            drag.connect_drag_update(move |g, dx, dy| {
                let (Some(me), Some((x, y))) = (me.upgrade(), g.start_point()) else { return };
                let i = me.imp();
                let last = i.drag_from.replace((dx, dy));
                match i.dragging.get() {
                    Dragging::Tool => {
                        me.touch(Phase::Drag, (x + dx, y + dy), g.current_event_state());
                    }
                    Dragging::Moving if me.overflows() => {
                        me.set_cursor_from_name(Some("grabbing"));
                        me.move_by(dx - last.0, dy - last.1);
                    }
                    Dragging::Map => me.go_in_map(x + dx, y + dy),
                    _ => {}
                }
            });
        }
        {
            let me = self.downgrade();
            drag.connect_drag_end(move |g, dx, dy| {
                let (Some(me), Some((x, y))) = (me.upgrade(), g.start_point()) else { return };
                match me.imp().dragging.take() {
                    Dragging::Tool => {
                        me.touch(Phase::Release, (x + dx, y + dy), g.current_event_state());
                    }
                    Dragging::Moving => me.set_cursor_from_name(None),
                    _ => {}
                }
            });
        }
        self.add_controller(drag);

        let click = gtk4::GestureClick::new();
        {
            let me = self.downgrade();
            click.connect_pressed(move |_, n, x, y| {
                let Some(me) = me.upgrade() else { return };
                if n == 2 && me.imp().dragging.get() != Dragging::Tool && me.imp().tool.borrow().is_none() {
                    me.toggle(Some((x, y)));
                }
            });
        }
        self.add_controller(click);

        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
        {
            let me = self.downgrade();
            let on = Rc::new(Cell::new(None::<(f64, f64)>));
            let motion = gtk4::EventControllerMotion::new();
            {
                let (me, on) = (me.clone(), on.clone());
                motion.connect_motion(move |c, x, y| {
                    on.set(Some((x, y)));
                    if let Some(me) = me.upgrade() {
                        if me.imp().dragging.get() == Dragging::Nothing {
                            me.touch(Phase::Hover, (x, y), c.current_event_state());
                        }
                    }
                });
            }
            {
                let (me, on) = (me.clone(), on.clone());
                motion.connect_leave(move |_| {
                    on.set(None);
                    if let Some(me) = me.upgrade() {
                        me.touch(Phase::Leave, (-1.0, -1.0), gdk::ModifierType::empty());
                    }
                });
            }
            self.add_controller(motion);
            let travelled = Cell::new(0.0);
            scroll.connect_scroll(move |c, dx, dy| {
                let Some(me) = me.upgrade() else { return glib::Propagation::Proceed };
                let control = c.current_event_state().contains(gdk::ModifierType::CONTROL_MASK);
                let fingers = c.unit() == gdk::ScrollUnit::Surface;
                if fingers && !control {
                    if me.overflows() {
                        me.move_by(-dx * 1.2, -dy * 1.2);
                    }
                } else if me.imp().wheel_turns_pages.get() && !control {
                    travelled.set(travelled.get() + dy);
                    if travelled.get().abs() >= 1.0 {
                        let page = me.imp().on_page.borrow().clone();
                        if let Some(page) = page {
                            page(travelled.get().signum() as i32);
                        }
                        travelled.set(0.0);
                    }
                } else {
                    me.step(-dy / if fingers { 40.0 } else { 1.0 }, on.get());
                }
                glib::Propagation::Stop
            });
        }
        self.add_controller(scroll);

        let pinch = gtk4::GestureZoom::new();
        {
            let me = self.downgrade();
            let from = Rc::new(Cell::new(1.0));
            {
                let (me, from) = (me.clone(), from.clone());
                pinch.connect_begin(move |_, _| {
                    if let Some(me) = me.upgrade() {
                        from.set(me.zoom());
                    }
                });
            }
            pinch.connect_scale_changed(move |g, k| {
                if let Some(me) = me.upgrade() {
                    me.zoom_to(from.get() * k, g.bounding_box_center());
                }
            });
        }
        self.add_controller(pinch);
    }

    fn go_in_map(&self, x: f64, y: f64) {
        if let Some((area, k)) = self.map_area() {
            self.imp().center.set(((x - area.x() as f64) / k, (y - area.y() as f64) / k));
            self.hold();
            self.queue_draw();
        }
    }

    fn touch(&self, phase: Phase, on: (f64, f64), keys: gdk::ModifierType) -> bool {
        let tool = self.imp().tool.borrow().clone();
        tool.is_some_and(|t| t(Touch { phase, at: self.placing().to_picture(on), on, keys }))
    }
}

/// Smooth when it is made smaller, square pixels when they are looked at from close.
pub fn filter_for(zoom: f64, detail: f64) -> gsk::ScalingFilter {
    if zoom < 0.999 * detail {
        gsk::ScalingFilter::Trilinear
    } else if zoom >= 3.0 {
        gsk::ScalingFilter::Nearest
    } else {
        gsk::ScalingFilter::Linear
    }
}

pub fn checks(snapshot: &gtk4::Snapshot, area: &graphene::Rect) {
    const SIDE: f32 = 8.0;
    let gray = |v: f32| gdk::RGBA::new(v, v, v, 1.0);
    snapshot.append_color(&gray(0.42), area);
    snapshot.push_repeat(area, Some(&graphene::Rect::new(area.x(), area.y(), SIDE * 2.0, SIDE * 2.0)));
    snapshot.append_color(&gray(0.32), &graphene::Rect::new(area.x(), area.y(), SIDE, SIDE));
    snapshot.append_color(&gray(0.32), &graphene::Rect::new(area.x() + SIDE, area.y() + SIDE, SIDE, SIDE));
    snapshot.pop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let p = Placing { x: 10.0, y: -4.0, scale: 0.5 };
        assert_eq!(p.to_widget((20.0, 8.0)), (20.0, 0.0));
        assert_eq!(p.to_picture(p.to_widget((33.0, 7.0))), (33.0, 7.0));
        assert_eq!(filter_for(0.5, 1.0), gsk::ScalingFilter::Trilinear);
        assert_eq!(filter_for(1.0, 1.0), gsk::ScalingFilter::Linear);
        assert_eq!(filter_for(8.0, 1.0), gsk::ScalingFilter::Nearest);
    }
}
