//! What there is behind everything: the picture of the chosen game, waves, a net of light... Only what moves
//! by itself is drawn all the time, and only while somebody is looking.

use super::art::{Store, BLURRED};
use super::games::Game;
use super::stage::{cover, fade, rect};
use super::theme::{Behind, Theme};
use crate::photos::{decode, motion};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// From one picture to the next.
const CHANGE: f32 = 0.45;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Backdrop {
        pub theme: RefCell<Rc<Theme>>,
        pub art: RefCell<Store>,
        pub now: RefCell<Option<PathBuf>>,
        pub before: RefCell<Option<gdk::Texture>>,
        pub shown: RefCell<Option<gdk::Texture>>,
        pub since: Cell<Option<Instant>>,
        /// Seconds of movement, that stop when nobody looks.
        pub time: Cell<f64>,
        pub last: Cell<i64>,
        pub ticking: Cell<bool>,
        pub awake: Cell<bool>,
        pub still: RefCell<Option<gdk::Texture>>,
        pub player: RefCell<Option<motion::Player>>,
        pub until: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Backdrop {
        const NAME: &'static str = "MiauTvBackdrop";
        type Type = super::Backdrop;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Backdrop {}

    impl WidgetImpl for Backdrop {
        fn snapshot(&self, to: &gtk4::Snapshot) {
            let me = self.obj();
            let (w, h) = (me.width() as f32, me.height() as f32);
            if w < 4.0 || h < 4.0 {
                return;
            }
            let theme = self.theme.borrow().clone();
            let (c, b) = (&theme.colors, &theme.background);
            let all = rect(0.0, 0.0, w, h);
            let (ground, ground2) = (c.ground.to_rgba(), c.ground2.to_rgba());
            let slope = |from: gdk::RGBA, to: gdk::RGBA| [gsk::ColorStop::new(0.0, from), gsk::ColorStop::new(1.0, to)];
            to.append_linear_gradient(&all, &graphene::Point::new(0.0, 0.0), &graphene::Point::new(w * 0.35, h), &slope(ground, ground2));
            match b.kind {
                Behind::Hero | Behind::Blur => {
                    self.pictures(to, &all);
                    to.append_color(&fade(ground, b.shade), &all);
                    let low = rect(0.0, h * 0.45, w, h * 0.55);
                    to.append_linear_gradient(&low, &graphene::Point::new(0.0, h * 0.45), &graphene::Point::new(0.0, h), &slope(fade(ground, 0.0), fade(ground, 0.85)));
                }
                Behind::Image => {
                    if let Some(t) = &*self.still.borrow() {
                        to.append_scaled_texture(t, gsk::ScalingFilter::Linear, &cover(t, &all));
                    }
                    to.append_color(&fade(ground, b.shade), &all);
                }
                Behind::Waves => waves(to, (w, h), self.time.get() as f32),
                Behind::Grid => net(to, (w, h), self.time.get() as f32, c.accent.to_rgba(), c.focus.to_rgba()),
                Behind::Plain => {}
            }
            if b.scanlines > 0.0 {
                let line = (h / 800.0).max(1.0).round();
                to.push_repeat(&all, Some(&rect(0.0, 0.0, w, line * 3.0)));
                to.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, b.scanlines.min(1.0)), &rect(0.0, 0.0, w, line));
                to.pop();
            }
        }
    }

    impl Backdrop {
        fn pictures(&self, to: &gtk4::Snapshot, all: &graphene::Rect) {
            let gone = self.since.get().map_or(1.0, |s| (s.elapsed().as_secs_f32() / CHANGE).min(1.0));
            let put = |t: &gdk::Texture, alpha: f32| {
                to.push_opacity(alpha as f64);
                to.append_scaled_texture(t, gsk::ScalingFilter::Trilinear, &cover(t, all));
                to.pop();
            };
            if let Some(t) = self.before.borrow().as_ref().filter(|_| gone < 1.0) {
                // It stays under the new one: both half seen would let the ground through
                put(t, if self.shown.borrow().is_some() { 1.0 } else { 1.0 - gone });
            }
            if let Some(t) = &*self.shown.borrow() {
                put(t, gone);
            }
        }
    }
}

/// Three ribbons of silk.
fn waves(to: &gtk4::Snapshot, (w, h): (f32, f32), time: f32) {
    const STEPS: usize = 14;
    for (n, (y, size, speed, thick)) in [(0.56, 0.055, 0.20, 0.20), (0.62, 0.075, -0.14, 0.26), (0.70, 0.050, 0.27, 0.16)].into_iter().enumerate() {
        let edge = |i: usize, low: bool| {
            let x = i as f32 / STEPS as f32;
            let a = (x * 4.2 + time * speed + n as f32 * 1.9).sin() + 0.5 * (x * 8.3 - time * speed * 1.4 + n as f32).sin();
            let wide = thick * (0.55 + 0.45 * (x * 3.1 + time * speed * 0.7 + n as f32 * 2.3).sin());
            (x * w, (y + a * size + if low { wide.max(0.01) } else { 0.0 }) * h)
        };
        // Through all the points, without a corner in any of them
        let along = |path: &gsk::PathBuilder, points: &[(f32, f32)]| {
            let slope = |k: usize| {
                let (a, b) = (points[k.saturating_sub(1)], points[(k + 1).min(points.len() - 1)]);
                ((b.0 - a.0) / 6.0, (b.1 - a.1) / 6.0)
            };
            for k in 0..points.len() - 1 {
                let (a, b, from, to) = (points[k], points[k + 1], slope(k), slope(k + 1));
                path.cubic_to(a.0 + from.0, a.1 + from.1, b.0 - to.0, b.1 - to.1, b.0, b.1);
            }
        };
        let top: Vec<_> = (0..=STEPS).map(|i| edge(i, false)).collect();
        let low: Vec<_> = (0..=STEPS).rev().map(|i| edge(i, true)).collect();
        let (path, line) = (gsk::PathBuilder::new(), gsk::PathBuilder::new());
        for p in [&path, &line] {
            p.move_to(top[0].0, top[0].1);
            along(p, &top);
        }
        path.line_to(low[0].0, low[0].1);
        along(&path, &low);
        path.close();
        to.push_fill(&path.to_path(), gsk::FillRule::Winding);
        let area = rect(0.0, h * (y - 0.18), w, h * 0.62);
        to.append_linear_gradient(
            &area,
            &graphene::Point::new(0.0, area.y()),
            &graphene::Point::new(0.0, area.y() + area.height()),
            &[gsk::ColorStop::new(0.0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.20)), gsk::ColorStop::new(1.0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.0))],
        );
        to.pop();
        to.append_stroke(&line.to_path(), &gsk::Stroke::new(1.5), &gdk::RGBA::new(1.0, 1.0, 1.0, 0.32));
    }
}

/// A net that comes from the horizon, with a sun behind.
fn net(to: &gtk4::Snapshot, (w, h): (f32, f32), time: f32, near: gdk::RGBA, far: gdk::RGBA) {
    let sky = h * 0.64;
    let glow = rect(0.0, sky - h * 0.30, w, h * 0.30);
    to.append_linear_gradient(
        &glow,
        &graphene::Point::new(0.0, glow.y()),
        &graphene::Point::new(0.0, sky),
        &[gsk::ColorStop::new(0.0, fade(near, 0.0)), gsk::ColorStop::new(1.0, fade(near, 0.42))],
    );
    let lines = gsk::PathBuilder::new();
    for i in -14..=14 {
        let x = i as f32;
        lines.move_to(w / 2.0 + x * w * 0.035, sky);
        lines.line_to(w / 2.0 + x * w * 0.24, h);
    }
    for i in 0..14 {
        let z = (i as f32 + (time * 0.5).fract()) / 14.0;
        let y = sky + (h - sky) * z.powf(2.6);
        lines.move_to(0.0, y);
        lines.line_to(w, y);
    }
    let area = rect(0.0, sky, w, h - sky);
    to.push_stroke(&lines.to_path(), &gsk::Stroke::new((h / 560.0).max(1.0)));
    to.append_linear_gradient(
        &area,
        &graphene::Point::new(0.0, sky),
        &graphene::Point::new(0.0, h),
        &[gsk::ColorStop::new(0.0, fade(near, 0.25)), gsk::ColorStop::new(1.0, fade(near, 0.85))],
    );
    to.pop();
    to.append_color(&fade(far, 0.9), &rect(0.0, sky - 1.0, w, 2.0));
}

glib::wrapper! {
    pub struct Backdrop(ObjectSubclass<imp::Backdrop>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Backdrop {
    pub fn new(art: &Store) -> Self {
        let me: Self = glib::Object::new();
        me.set_can_target(false);
        *me.imp().art.borrow_mut() = art.clone();
        let weak = me.downgrade();
        art.connect_ready(move || {
            if let Some(me) = weak.upgrade() {
                me.look_for();
            }
        });
        me
    }

    pub fn dress(&self, theme: &Rc<Theme>) {
        let i = self.imp();
        *i.theme.borrow_mut() = theme.clone();
        *i.player.borrow_mut() = None;
        *i.still.borrow_mut() = None;
        i.until.set(0.0);
        if theme.background.kind == Behind::Image {
            if let Some(file) = theme.file(&theme.background.file) {
                if std::fs::read(&file).is_ok_and(|d| motion::moves(&d)) {
                    *i.player.borrow_mut() = Some(motion::Player::new(&file));
                } else {
                    *i.still.borrow_mut() = decode::small(&file, 1920).map(|p| p.into_texture().upcast());
                }
            }
        }
        self.run();
        self.queue_draw();
    }

    /// The game whose picture goes behind.
    pub fn set_game(&self, game: Option<&Game>) {
        let i = self.imp();
        let art = game.map(|g| &g.art);
        let blurred = i.theme.borrow().background.kind == Behind::Blur;
        let file = art.and_then(|a| if blurred { a.blur.clone().or_else(|| a.hero.clone()) } else { a.hero.clone() });
        if *i.now.borrow() == file {
            return;
        }
        *i.now.borrow_mut() = file.clone();
        if file.is_none() {
            self.change(None);
        }
        self.look_for();
    }

    /// Puts the picture, if it has already been read.
    fn look_for(&self) {
        let i = self.imp();
        let Some(file) = i.now.borrow().clone() else { return };
        if !matches!(i.theme.borrow().background.kind, Behind::Hero | Behind::Blur) {
            return;
        }
        let made_for_it = file.file_name().is_some_and(|n| n == "library_hero_blur.jpg");
        let side = match i.theme.borrow().background.kind {
            Behind::Blur if !made_for_it => BLURRED,
            _ if self.width() > 1920 => 2560,
            _ => 1920,
        };
        let found = i.art.borrow().get(&file, side);
        if let Some((t, _)) = found {
            if i.shown.borrow().as_ref() != Some(&t) {
                self.change(Some(t));
            }
        }
    }

    fn change(&self, to: Option<gdk::Texture>) {
        let i = self.imp();
        let before = i.shown.replace(to);
        *i.before.borrow_mut() = before;
        i.since.set(Some(Instant::now()));
        self.run();
        self.queue_draw();
    }

    /// Whether somebody is looking.
    pub fn set_awake(&self, on: bool) {
        self.imp().awake.set(on);
        self.run();
    }

    fn moves_alone(&self) -> bool {
        let kind = self.imp().theme.borrow().background.kind;
        self.imp().awake.get() && (matches!(kind, Behind::Waves | Behind::Grid) || self.imp().player.borrow().is_some())
    }

    fn run(&self) {
        let i = self.imp();
        if i.ticking.replace(true) {
            return;
        }
        i.last.set(0);
        self.add_tick_callback(|me, clock| {
            let i = me.imp();
            let now = clock.frame_time();
            let gone = if i.last.get() == 0 { 0.0 } else { (now - i.last.get()) as f64 / 1e6 };
            let changing = i.since.get().is_some_and(|s| s.elapsed() < Duration::from_secs_f32(CHANGE));
            if !changing {
                *i.before.borrow_mut() = None;
                if i.since.take().is_some() {
                    me.queue_draw();
                }
            }
            let alone = me.moves_alone();
            if !changing && !alone {
                i.ticking.set(false);
                return glib::ControlFlow::Break;
            }
            // Slow as they are, half of the frames are enough for them
            if i.last.get() == 0 || gone > 0.030 || changing {
                i.last.set(now);
                if alone {
                    i.time.set(i.time.get() + gone.min(0.1));
                    me.next_picture();
                }
                me.queue_draw();
            }
            glib::ControlFlow::Continue
        });
    }

    fn next_picture(&self) {
        let i = self.imp();
        if i.time.get() < i.until.get() {
            return;
        }
        let turn = i.player.borrow_mut().as_mut().map(|p| p.next());
        match turn {
            Some(motion::Turn::Ready(f)) => {
                i.until.set(i.until.get().max(i.time.get() - 0.1) + f.lasts.as_secs_f64());
                *i.still.borrow_mut() = Some(f.texture);
            }
            Some(motion::Turn::Never) => *i.player.borrow_mut() = None,
            _ => {}
        }
    }
}
