//! Icons that move together: they lean, stretch and settle as one, like the windows of the shell.

use crate::bubble_physics::BubblePhysicsTuning;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How far the icons may fall behind the pointer.
const LAG: f64 = 16.0;

/// How something held by a point is deformed. With all of it at rest nothing changes.
#[derive(Clone, Copy, Debug)]
pub struct Wobble {
    sx: f64,
    sy: f64,
    rot: f64,
    vsx: f64,
    vsy: f64,
    vrot: f64,
    /// What is still missing to reach the pointer.
    lag: (f64, f64),
    speed: (f64, f64),
}

impl Wobble {
    pub const REST: Self = Self { sx: 1.0, sy: 1.0, rot: 0.0, vsx: 0.0, vsy: 0.0, vrot: 0.0, lag: (0.0, 0.0), speed: (0.0, 0.0) };

    /// Just taken from where it was.
    fn lifted() -> Self {
        Self { vsx: 0.032, vsy: 0.032, ..Self::REST }
    }

    /// Someone touched it.
    pub fn pushed() -> Self {
        Self { sx: 1.12, sy: 1.12, ..Self::REST }
    }

    /// Just let go.
    fn dropped(self) -> Self {
        Self { vsx: self.vsx - 0.022, vsy: self.vsy + 0.022, ..self }
    }

    /// Next frame. `moved` is what the pointer has moved since the last one, `dt` the frames of a 60 Hz
    /// screen that have passed, and `gentle` goes from 0 to 1: big groups lean less.
    fn step(&mut self, moved: (f64, f64), dt: f64, held: bool, gentle: f64) {
        let t = BubblePhysicsTuning::popup();
        let stays = (1.0 - if held { 0.44 } else { 0.25_f64 }).powf(dt);
        let axis = |lag: &mut f64, speed: &mut f64, moved: f64| {
            let behind = *lag - moved;
            let left = behind * stays;
            *speed = *speed * 0.45 + (left - behind) / dt * 0.55;
            *lag = left.clamp(-LAG, LAG);
        };
        axis(&mut self.lag.0, &mut self.speed.0, moved.0);
        axis(&mut self.lag.1, &mut self.speed.1, moved.1);
        let (goal_x, goal_y, goal_rot) = if held {
            let (vx, vy) = (self.speed.0.abs() * gentle, self.speed.1.abs() * gentle);
            let stretch = |a: f64, b: f64| ((a - b * 0.62) * t.stretch_gain).clamp(-t.max_stretch * 0.8, t.max_stretch);
            let lean = (self.speed.0 * t.tilt_gain).clamp(-t.max_tilt_deg, t.max_tilt_deg) * gentle;
            (t.lift_scale + stretch(vx, vy), t.lift_scale + stretch(vy, vx), lean)
        } else {
            (1.0, 1.0, 0.0)
        };
        let stiff = if held { 0.28 } else { 0.23 };
        let damping = if held { 0.68_f64 } else { 0.72 }.powf(dt);
        let spring = |now: &mut f64, speed: &mut f64, goal: f64| {
            *speed = (*speed + (goal - *now) * stiff * dt) * damping;
            *now += *speed * dt;
        };
        spring(&mut self.sx, &mut self.vsx, goal_x);
        spring(&mut self.sy, &mut self.vsy, goal_y);
        spring(&mut self.rot, &mut self.vrot, goal_rot);
        self.sx = self.sx.clamp(0.86, 1.20);
        self.sy = self.sy.clamp(0.86, 1.20);
        self.rot = self.rot.clamp(-9.0, 9.0);
    }

    /// Whether the next frame would look the same, if the pointer does not move.
    fn is_still(&self, held: bool) -> bool {
        let goal = if held { BubblePhysicsTuning::popup().lift_scale } else { 1.0 };
        let near = |v: f64, most: f64| v.abs() < most;
        near(self.lag.0, 0.3)
            && near(self.lag.1, 0.3)
            && near(self.sx - goal, 0.0025)
            && near(self.sy - goal, 0.0025)
            && near(self.rot, 0.08)
            && [self.vsx, self.vsy].iter().all(|v| near(*v, 0.002))
            && near(self.vrot, 0.08)
    }

    /// The deformation, around the point `by` which it is held.
    fn around(&self, by: (f64, f64)) -> gsk::Transform {
        let point = |x: f64, y: f64| graphene::Point::new(x as f32, y as f32);
        gsk::Transform::new()
            .translate(&point(by.0 + self.lag.0, by.1 + self.lag.1))
            .rotate(self.rot as f32)
            .scale(self.sx as f32, self.sy as f32)
            .translate(&point(-by.0, -by.1))
    }
}

/// Something this far from the point it is held by moves a lot with a small turn.
fn gentle(size: (f64, f64)) -> f64 {
    (260.0 / size.0.max(size.1).max(1.0)).clamp(0.12, 1.0)
}

/// Frames of a 60 Hz screen since `last`.
fn frames_since(last: &Cell<i64>, now: i64) -> f64 {
    let before = last.replace(now);
    if before > 0 && now > before {
        ((now - before) as f64 / 16_666.7).clamp(0.4, 2.2)
    } else {
        1.0
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Flock {
        /// Each icon and where it goes.
        pub icons: RefCell<Vec<(gdk::Paintable, graphene::Rect)>>,
        /// The point of the group which is under the pointer.
        pub held_by: Cell<(f64, f64)>,
        pub wobble: Cell<Option<Wobble>>,
        pub pointer: Cell<Option<(f64, f64)>>,
        pub seen: Cell<Option<(f64, f64)>>,
        pub moving: Cell<bool>,
        pub last_frame: Cell<i64>,
        pub on_shown: RefCell<Option<Box<dyn FnOnce()>>>,
        pub frames: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Flock {
        const NAME: &'static str = "MiauFlock";
        type Type = super::Flock;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Flock {}

    impl WidgetImpl for Flock {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let wobble = self.wobble.get().unwrap_or(Wobble::REST);
            snapshot.transform(Some(&wobble.around(self.held_by.get())));
            for (icon, at) in self.icons.borrow().iter() {
                snapshot.save();
                snapshot.translate(&graphene::Point::new(at.x(), at.y()));
                icon.snapshot(snapshot, at.width() as f64, at.height() as f64);
                snapshot.restore();
            }
        }
    }
}

glib::wrapper! {
    /// The icons being dragged, under the pointer.
    pub struct Flock(ObjectSubclass<imp::Flock>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Flock {
    /// `icons` with their places on the desktop, taken at `pointer`. Also says which point of it has to be
    /// under the pointer.
    pub fn new(icons: Vec<(gdk::Paintable, graphene::Rect)>, pointer: (f64, f64)) -> (Self, (i32, i32)) {
        let me: Self = glib::Object::new();
        let all = icons.iter().map(|(_, r)| *r).reduce(|a, b| a.union(&b)).unwrap_or_else(graphene::Rect::zero);
        // Room to lean and stretch without being cut
        let size = (all.width() as f64, all.height() as f64);
        let lean = 0.12 * gentle(size);
        let room = |along: f64, across: f64| (LAG + 6.0 + along * (0.05 + 0.13 * gentle(size)) + across * lean).ceil();
        let (mx, my) = (room(size.0, size.1), room(size.1, size.0));
        let (left, top) = (all.x() as f64 - mx, all.y() as f64 - my);
        let placed = icons.into_iter().map(|(p, r)| (p, r.offset_r(-left as f32, -top as f32))).collect();
        let held_by = ((pointer.0 - left).round(), (pointer.1 - top).round());
        let imp = me.imp();
        imp.icons.replace(placed);
        imp.held_by.set(held_by);
        imp.wobble.set(Some(Wobble::lifted()));
        me.set_size_request((size.0 + 2.0 * mx) as i32, (size.1 + 2.0 * my) as i32);
        me.set_overflow(gtk4::Overflow::Visible);
        me.connect_map(|me| me.run());
        (me, (held_by.0 as i32, held_by.1 as i32))
    }

    /// `run` is called once, when it is on the screen.
    pub fn connect_shown(&self, run: impl FnOnce() + 'static) {
        self.imp().on_shown.replace(Some(Box::new(run)));
    }

    /// The pointer is here now.
    pub fn follow(&self, x: f64, y: f64) {
        self.imp().pointer.set(Some((x, y)));
        self.run();
    }

    /// The pointer went somewhere else, where it cannot be seen.
    pub fn lose(&self) {
        self.imp().pointer.set(None);
        self.imp().seen.set(None);
    }

    pub fn wobble(&self) -> Wobble {
        self.imp().wobble.get().unwrap_or(Wobble::REST)
    }

    fn run(&self) {
        if !self.is_mapped() || self.imp().moving.replace(true) {
            return;
        }
        self.imp().last_frame.set(0);
        self.add_tick_callback(|me, clock| {
            let imp = me.imp();
            imp.frames.set(imp.frames.get() + 1);
            if imp.frames.get() == 2 {
                if let Some(run) = imp.on_shown.take() {
                    run();
                }
            }
            let dt = frames_since(&imp.last_frame, clock.frame_time());
            let now = imp.pointer.get();
            let moved = match (imp.seen.replace(now), now) {
                (Some(a), Some(b)) => (b.0 - a.0, b.1 - a.1),
                _ => (0.0, 0.0),
            };
            let mut w = me.wobble();
            let size = (me.width() as f64, me.height() as f64);
            w.step(moved, dt, true, gentle(size));
            imp.wobble.set(Some(w));
            me.queue_draw();
            if moved == (0.0, 0.0) && w.is_still(true) {
                imp.moving.set(false);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }
}

/// How `widget` looks now, as pixels: text that turns and grows would have to be drawn again in every frame.
pub fn photo(widget: &impl IsA<gtk4::Widget>) -> gdk::Paintable {
    let picture = gtk4::WidgetPaintable::new(Some(widget)).current_image();
    let (w, h) = (picture.intrinsic_width(), picture.intrinsic_height());
    let drawn = widget.native().and_then(|n| n.renderer()).and_then(|renderer| {
        let snapshot = gtk4::Snapshot::new();
        let sharp = widget.scale_factor() as f32;
        snapshot.scale(sharp, sharp);
        picture.snapshot(&snapshot, w as f64, h as f64);
        let area = graphene::Rect::new(0.0, 0.0, w as f32 * sharp, h as f32 * sharp);
        Some(renderer.render_texture(snapshot.to_node()?, Some(&area)))
    });
    drawn.map_or(picture, |texture| texture.upcast())
}

/// The icons `tiles`, already in their places on `layer`, end the movement they had when they were let go
/// at `pointer`.
pub fn land(layer: &gtk4::Fixed, tiles: Vec<(gtk4::Widget, (f64, f64))>, pointer: (f64, f64), from: Wobble, turn: &Rc<Cell<u32>>) {
    let mine = turn.get().wrapping_add(1);
    turn.set(mine);
    let turn = turn.clone();
    let wobble = Cell::new(from.dropped());
    let last = Cell::new(0);
    let place = move |layer: &gtk4::Fixed, w: &Wobble| {
        let around = w.around(pointer);
        for (tile, (x, y)) in tiles.iter().filter(|(t, _)| t.parent().as_ref() == Some(layer.upcast_ref())) {
            let at = graphene::Point::new(*x as f32, *y as f32);
            layer.set_child_transform(tile, Some(&around.clone().translate(&at)));
        }
    };
    place(layer, &wobble.get());
    layer.add_tick_callback(move |layer, clock| {
        // They were taken again
        let over = turn.get() != mine;
        let mut w = wobble.get();
        w.step((0.0, 0.0), frames_since(&last, clock.frame_time()), false, 1.0);
        if over || w.is_still(false) {
            place(layer, &Wobble::REST);
            return glib::ControlFlow::Break;
        }
        wobble.set(w);
        place(layer, &w);
        glib::ControlFlow::Continue
    });
}

/// Each icon goes by itself from one place to another.
pub fn glide(layer: &gtk4::Fixed, tiles: Vec<(gtk4::Widget, (i32, i32), (i32, i32))>, turn: &Rc<Cell<u32>>) {
    const LASTS: f64 = 260_000.0;
    let mine = turn.get().wrapping_add(1);
    turn.set(mine);
    let turn = turn.clone();
    let start = Cell::new(0);
    layer.add_tick_callback(move |layer, clock| {
        let now = clock.frame_time();
        if start.get() == 0 {
            start.set(now);
        }
        let over = turn.get() != mine;
        let part = if over { 1.0 } else { ((now - start.get()) as f64 / LASTS).min(1.0) };
        // Fast at first
        let part = 1.0 - (1.0 - part).powi(3);
        for (tile, from, to) in tiles.iter().filter(|(t, _, _)| t.parent().as_ref() == Some(layer.upcast_ref())) {
            let between = |a: i32, b: i32| a as f64 + (b - a) as f64 * part;
            layer.move_(tile, between(from.0, to.0), between(from.1, to.1));
        }
        if part >= 1.0 {
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_leans_while_it_moves_and_then_rests() {
        let mut w = Wobble::lifted();
        for _ in 0..20 {
            w.step((25.0, 0.0), 1.0, true, 1.0);
        }
        assert!(w.rot > 3.0 && w.sx > w.sy, "{w:?}");
        assert!(w.lag.0 < -10.0 && w.lag.0 >= -LAG, "{w:?}");
        let mut w = w.dropped();
        let frames = (1..200).find(|_| {
            w.step((0.0, 0.0), 1.0, false, 1.0);
            w.is_still(false)
        });
        assert!(frames.is_some_and(|n| n < 45), "{frames:?} {w:?}");
    }

    #[test]
    fn the_point_it_is_held_by_stays() {
        let w = Wobble { rot: 6.0, sx: 1.1, sy: 0.95, ..Wobble::REST };
        let p = w.around((40.0, 30.0)).transform_point(&graphene::Point::new(40.0, 30.0));
        assert!((p.x() - 40.0).abs() < 0.01 && (p.y() - 30.0).abs() < 0.01);
    }

    #[test]
    fn big_groups_are_gentle() {
        assert_eq!(gentle((100.0, 90.0)), 1.0);
        assert!(gentle((1300.0, 600.0)) < 0.25);
    }
}
