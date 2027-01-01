//! Where the games are drawn. It keeps which one is chosen and moves everything softly towards it; how they
//! are placed is said by a view (`views/`), and which one is said by the theme.

use super::art::Store;
use super::games::Game;
use super::pad::Act;
use super::theme::{Cards, Look, Theme, ViewKind};
use super::veil::Loop;
use super::views;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk, pango};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub struct Group {
    pub name: String,
    pub icon: &'static str,
    pub games: Vec<Rc<Game>>,
}

/// What is chosen, and where the animation is on its way there.
#[derive(Default)]
pub struct Scene {
    pub groups: Vec<Group>,
    pub group: usize,
    /// The one chosen in each group.
    pub items: Vec<usize>,
    pub group_at: f64,
    pub items_at: Vec<f64>,
    /// For the views that slide without following the chosen one. `scroll_to` is given by the view.
    pub scroll: f64,
    pub scroll_to: Cell<f64>,
    /// How chosen each one looks, in walls: the one that is, and the ones that were.
    lit: Vec<((usize, usize), f64)>,
    /// Seconds left for the cards to finish coming in.
    entering: f64,
}

/// Seconds between a card and the next one, and how many wait for their turn.
const WAVE: f32 = 0.035;
const WAITING: usize = 12;

/// How much of a card has come in, from 0 to 1: `age` seconds since the first one, `place` cards from it.
fn come_in(age: f32, place: usize, lasts: f32) -> f32 {
    let t = ((age - place.min(WAITING) as f32 * WAVE) / lasts.max(0.01)).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

impl Scene {
    pub fn game(&self) -> Option<&Rc<Game>> {
        self.groups.get(self.group)?.games.get(self.items[self.group])
    }

    pub fn count(&self) -> usize {
        self.groups.get(self.group).map_or(0, |g| g.games.len())
    }

    /// How chosen one is when they pass by one after the other, from 0 to 1.
    pub fn near(&self, group: usize, item: usize) -> f64 {
        let own = (1.0 - (self.items_at[group] - item as f64).abs()).max(0.0);
        own * (1.0 - (self.group_at - group as f64).abs()).max(0.0)
    }

    pub fn lit(&self, group: usize, item: usize) -> f64 {
        self.lit.iter().find(|l| l.0 == (group, item)).map_or(0.0, |l| l.1)
    }

    /// Moves to another item of this group. Says whether there is one.
    pub fn step(&mut self, by: isize) -> bool {
        let (now, count) = (self.items.get(self.group).copied().unwrap_or(0) as isize, self.count() as isize);
        let next = (now + by).clamp(0, (count - 1).max(0));
        if count > 0 {
            self.items[self.group] = next as usize;
        }
        next != now
    }

    pub fn step_group(&mut self, by: isize) -> bool {
        let next = self.group as isize + by;
        let there = next >= 0 && (next as usize) < self.groups.len();
        if there {
            self.group = next as usize;
        }
        there
    }

    /// One frame closer. Says whether there is still something to move.
    fn advance(&mut self, dt: f64) -> bool {
        let mut moving = false;
        let mut to = |at: &mut f64, goal: f64, speed: f64| {
            *at += (goal - *at) * (1.0 - (-dt * speed).exp());
            if (goal - *at).abs() < 0.0015 {
                *at = goal;
            } else {
                moving = true;
            }
        };
        to(&mut self.group_at, self.group as f64, 13.0);
        for (at, goal) in self.items_at.iter_mut().zip(&self.items) {
            to(at, *goal as f64, 15.0);
        }
        to(&mut self.scroll, self.scroll_to.get(), 13.0);
        let now = (self.group, self.items.get(self.group).copied().unwrap_or(0));
        if !self.lit.iter().any(|l| l.0 == now) {
            self.lit.push((now, 0.0));
        }
        for (who, at) in &mut self.lit {
            to(at, if *who == now { 1.0 } else { 0.0 }, 18.0);
        }
        self.lit.retain(|l| l.0 == now || l.1 > 0.0);
        moving
    }

    /// Without animation.
    fn arrive(&mut self) {
        self.group_at = self.group as f64;
        self.items_at = self.items.iter().map(|i| *i as f64).collect();
        self.scroll = self.scroll_to.get();
        self.lit.clear();
        self.advance(10.0);
    }
}

/// What a view needs to draw. The measures are for a screen 800 high.
pub struct Paint<'a> {
    pub to: &'a gtk4::Snapshot,
    pub w: f32,
    pub h: f32,
    pub theme: &'a Theme,
    pub look: &'a Look,
    art: &'a Store,
    stage: &'a gtk4::Widget,
    /// Pixels of the screen for each unit.
    unit: f32,
    /// Something is still coming in.
    coming: Cell<bool>,
    places: RefCell<Vec<(graphene::Rect, usize, usize)>>,
    /// Seconds since the cards began to come in, while they do.
    age: Option<f32>,
    chosen: (usize, usize),
    /// What goes over the chosen one.
    frame: Option<gdk::Texture>,
}

/// Where a text goes with respect to its x.
#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Left,
    Middle,
}

pub struct Words<'a> {
    pub text: &'a str,
    pub at: (f32, f32),
    pub size: f32,
    pub bold: bool,
    pub color: gdk::RGBA,
    pub side: Side,
    /// Cut there with an ellipsis.
    pub most: f32,
}

pub fn fade(color: gdk::RGBA, alpha: f32) -> gdk::RGBA {
    gdk::RGBA::new(color.red(), color.green(), color.blue(), color.alpha() * alpha.clamp(0.0, 1.0))
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> graphene::Rect {
    graphene::Rect::new(x, y, w, h)
}

/// Where a picture goes so that it covers `area`.
pub fn cover(t: &gdk::Texture, area: &graphene::Rect) -> graphene::Rect {
    let (tw, th) = (t.width() as f32, t.height() as f32);
    let k = (area.width() / tw).max(area.height() / th);
    let (w, h) = (tw * k, th * k);
    rect(area.x() + (area.width() - w) / 2.0, area.y() + (area.height() - h) / 2.0, w, h)
}

impl Paint<'_> {
    /// Says how high it is.
    pub fn words(&self, w: Words) -> f32 {
        let l = self.stage.create_pango_layout(Some(w.text));
        let mut font = self.stage.pango_context().font_description().unwrap_or_default();
        font.set_absolute_size(w.size as f64 * pango::SCALE as f64);
        if w.bold {
            font.set_weight(pango::Weight::Bold);
        }
        l.set_font_description(Some(&font));
        l.set_width((w.most * pango::SCALE as f32) as i32);
        l.set_ellipsize(pango::EllipsizeMode::End);
        l.set_alignment(match w.side {
            Side::Left => pango::Alignment::Left,
            Side::Middle => pango::Alignment::Center,
        });
        let x = w.at.0 - if w.side == Side::Left { 0.0 } else { w.most / 2.0 };
        self.to.save();
        self.to.translate(&graphene::Point::new(x, w.at.1));
        self.to.append_layout(&l, &w.color);
        self.to.restore();
        l.pixel_size().1 as f32
    }

    /// A picture that covers `area`. Says whether it was there.
    pub fn picture(&self, file: Option<&std::path::PathBuf>, area: &graphene::Rect, alpha: f32) -> bool {
        let Some(file) = file else { return false };
        // By steps, not to read it again for each size
        let longest = area.width().max(area.height()) * self.unit;
        let side = [256, 512, 960, 1920].into_iter().find(|s| *s as f32 >= longest * 0.9).unwrap_or(1920);
        let Some((t, seen)) = self.art.get(file, side) else { return false };
        if seen < 1.0 {
            self.coming.set(true);
        }
        let alpha = alpha * seen;
        if alpha < 1.0 {
            self.to.push_opacity(alpha as f64);
        }
        self.to.push_clip(area);
        self.to.append_scaled_texture(&t, gsk::ScalingFilter::Trilinear, &cover(&t, area));
        self.to.pop();
        if alpha < 1.0 {
            self.to.pop();
        }
        seen >= 1.0
    }

    /// All of a picture inside of `area`, against its bottom left corner.
    pub fn logo(&self, file: &std::path::Path, area: &graphene::Rect, alpha: f32) -> bool {
        let Some((t, seen)) = self.art.get(file, 512) else { return false };
        if seen < 1.0 {
            self.coming.set(true);
        }
        let k = (area.width() / t.width() as f32).min(area.height() / t.height() as f32);
        let (w, h) = (t.width() as f32 * k, t.height() as f32 * k);
        self.to.push_opacity((alpha * seen) as f64);
        self.to.append_scaled_texture(&t, gsk::ScalingFilter::Trilinear, &rect(area.x(), area.y() + area.height() - h, w, h));
        self.to.pop();
        true
    }

    /// The card of a game. `chosen` goes from 0 to 1. Clicking on it is heard as well.
    pub fn card(&self, game: &Game, area: graphene::Rect, chosen: f32, who: (usize, usize)) {
        let look = self.look;
        self.places.borrow_mut().push((area, who.0, who.1));
        let motion = &self.theme.motion;
        let far = if who.0 == self.chosen.0 { who.1.abs_diff(self.chosen.1) } else { who.1 + 3 * who.0.abs_diff(self.chosen.0) };
        let seen = self.age.map_or(1.0, |age| come_in(age, far, motion.cards_ms as f32 / 1000.0));
        if seen <= 0.0 {
            return;
        }
        let area = if motion.cards == Cards::Rise { rect(area.x(), area.y() + 70.0 * (1.0 - seen), area.width(), area.height()) } else { area };
        if seen < 1.0 {
            self.to.push_opacity(seen as f64);
        }
        let grow = (1.0 + look.grow * chosen) * if motion.cards == Cards::Zoom { lerp(0.72, 1.0, seen) } else { 1.0 };
        let (w, h) = (area.width() * grow, area.height() * grow);
        let area = rect(area.x() - (w - area.width()) / 2.0, area.y() - (h - area.height()) / 2.0, w, h);
        let shape = gsk::RoundedRect::from_rect(area, look.radius.min(h / 2.0));
        let focus = self.theme.colors.focus.to_rgba();
        if look.glow > 0.0 && chosen > 0.01 {
            self.to.append_outset_shadow(&shape, &fade(focus, 0.45 * chosen), 0.0, 0.0, look.ring, look.glow);
        }
        self.to.append_outset_shadow(&shape, &gdk::RGBA::new(0.0, 0.0, 0.0, 0.30), 0.0, 4.0, 0.0, 12.0);
        self.to.push_rounded_clip(&shape);
        self.face(game, &area);
        if look.dim > 0.0 && chosen < 1.0 {
            self.to.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, look.dim * (1.0 - chosen)), &area);
        }
        self.to.pop();
        if look.ring > 0.0 && chosen > 0.01 {
            let out = look.ring + 2.0;
            let edge = gsk::RoundedRect::from_rect(rect(area.x() - out, area.y() - out, w + 2.0 * out, h + 2.0 * out), if look.radius > 0.0 { look.radius + out } else { 0.0 });
            self.to.append_border(&edge, &[look.ring; 4], &[fade(focus, chosen); 4]);
        }
        if let Some(t) = self.frame.as_ref().filter(|_| chosen > 0.01) {
            let out = motion.frame_out * h;
            self.to.push_opacity(chosen as f64);
            self.to.append_scaled_texture(t, gsk::ScalingFilter::Linear, &rect(area.x() - out, area.y() - out, w + 2.0 * out, h + 2.0 * out));
            self.to.pop();
        }
        if seen < 1.0 {
            self.to.pop();
        }
    }

    /// What a card has inside: the best of its pictures for that shape, or its name over a color.
    fn face(&self, game: &Game, area: &graphene::Rect) {
        let long = area.width() / area.height();
        let a = &game.art;
        if long < 0.9 && self.picture(a.portrait.as_ref(), area, 1.0) {
            return;
        }
        // Nothing is missing, it is only on its way
        let coming = if long < 0.9 { a.portrait.is_some() } else { a.hero.is_some() || a.wide.is_some() };
        let (top, bottom) = own_colors(&game.name);
        self.to.append_linear_gradient(
            area,
            &graphene::Point::new(area.x(), area.y()),
            &graphene::Point::new(area.x() + area.width() * 0.4, area.y() + area.height()),
            &[gsk::ColorStop::new(0.0, top), gsk::ColorStop::new(1.0, bottom)],
        );
        if long >= 0.9 {
            // Small, the one with the title is enough; big, it would look blurred
            let small = area.width() * self.unit < 480.0;
            let order = if small && long > 1.5 { [a.wide.as_ref(), a.hero.as_ref()] } else { [a.hero.as_ref(), a.wide.as_ref()] };
            let which = order.iter().flatten().next().copied();
            self.picture(which, area, 1.0);
            if which.is_some() && which == a.hero.as_ref() {
                self.shadow_under(area, 0.6);
                if let Some(logo) = &a.logo {
                    let m = area.height() * 0.09;
                    self.logo(logo, &rect(area.x() + m, area.y() + m, area.width() * 0.52, area.height() - 2.0 * m), 1.0);
                    return;
                }
                // In the others it is already written beside
                if self.look.view == ViewKind::Wall && !self.look.names {
                    self.name_in(game, area);
                }
            }
        }
        if coming {
            return;
        }
        let side = (area.width().min(area.height()) * 0.42).min(128.0);
        let place = rect(area.x() + (area.width() - side) / 2.0, area.y() + area.height() * 0.40 - side / 2.0, side, side);
        self.icon(game, &place);
        self.name_in(game, area);
    }

    /// Its icon, from a file or from the ones of the system.
    pub fn icon(&self, game: &Game, place: &graphene::Rect) {
        if game.art.icon.is_some() {
            self.picture(game.art.icon.as_ref(), place, 1.0);
            return;
        }
        let theme = gtk4::IconTheme::for_display(&self.stage.display());
        let name = if theme.has_icon(&game.icon) { game.icon.as_str() } else { "applications-games" };
        let found = theme.lookup_icon(name, &[], (place.width() * self.unit) as i32, 1, gtk4::TextDirection::Ltr, gtk4::IconLookupFlags::empty());
        self.to.save();
        self.to.translate(&place.top_left());
        found.snapshot(self.to, place.width() as f64, place.height() as f64);
        self.to.restore();
    }

    fn name_in(&self, game: &Game, area: &graphene::Rect) {
        let size = (area.height() * 0.13).clamp(11.0, 26.0);
        self.words(Words {
            text: &game.name,
            at: (area.x() + area.width() / 2.0, area.y() + area.height() - size * 2.0),
            size,
            bold: true,
            color: gdk::RGBA::WHITE,
            side: Side::Middle,
            most: area.width() * 0.9,
        });
    }

    /// Darker at the bottom, to read what is over it.
    pub fn shadow_under(&self, area: &graphene::Rect, strength: f32) {
        self.to.append_linear_gradient(
            area,
            &graphene::Point::new(0.0, area.y() + area.height() * 0.35),
            &graphene::Point::new(0.0, area.y() + area.height()),
            &[gsk::ColorStop::new(0.0, gdk::RGBA::TRANSPARENT), gsk::ColorStop::new(1.0, gdk::RGBA::new(0.0, 0.0, 0.0, strength))],
        );
    }

    /// Hours and last time, in one line.
    pub fn about(game: &Game) -> String {
        let parts = [game.played().map(|p| format!("{p} jugadas")), game.last_time(), (game.source != "Steam").then(|| game.source.to_string())];
        parts.into_iter().flatten().collect::<Vec<_>>().join("  ·  ")
    }
}

/// Two dark colors, always the same ones for the same name.
fn own_colors(name: &str) -> (gdk::RGBA, gdk::RGBA) {
    let sum = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let hue = (sum % 360) as f32;
    let color = |hue: f32, v: f32| {
        let f = |n: f32| {
            let k = (n + hue / 60.0).rem_euclid(6.0);
            v - v * 0.55 * k.min(4.0 - k).clamp(0.0, 1.0)
        };
        gdk::RGBA::new(f(5.0), f(3.0), f(1.0), 1.0)
    };
    (color(hue, 0.50), color(hue + 40.0, 0.24))
}

type Heard = Rc<dyn Fn()>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Stage {
        pub scene: RefCell<Scene>,
        pub theme: RefCell<Rc<Theme>>,
        pub look: RefCell<Look>,
        pub art: RefCell<Store>,
        pub places: RefCell<Vec<(graphene::Rect, usize, usize)>>,
        pub last: Cell<i64>,
        pub ticking: Cell<bool>,
        /// Everything is in its place, and it has been drawn there.
        pub still: Cell<bool>,
        pub frame: RefCell<Option<Loop>>,
        pub on_change: RefCell<Option<Heard>>,
        pub on_open: RefCell<Option<Heard>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Stage {
        const NAME: &'static str = "MiauTvStage";
        type Type = super::Stage;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Stage {}

    impl WidgetImpl for Stage {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let me = self.obj();
            let (w, h) = (me.width() as f32, me.height() as f32);
            if w < 10.0 || h < 10.0 {
                return;
            }
            let unit = super::super::unit(w, h);
            let (theme, look, art) = (self.theme.borrow().clone(), self.look.borrow().clone(), self.art.borrow().clone());
            snapshot.save();
            snapshot.scale(unit, unit);
            let scene = self.scene.borrow();
            let paint = Paint {
                to: snapshot,
                w: w / unit,
                h: h / unit,
                theme: &theme,
                look: &look,
                art: &art,
                stage: me.upcast_ref(),
                unit,
                coming: Cell::new(false),
                places: RefCell::default(),
                age: (scene.entering > 0.0).then(|| me.enter_time() - scene.entering as f32),
                chosen: (scene.group, scene.items.get(scene.group).copied().unwrap_or(0)),
                frame: self.frame.borrow().as_ref().and_then(|f| f.shown.clone()),
            };
            let before = scene.scroll_to.get();
            views::of(look.view).draw(&paint, &scene);
            // Where to slide is known when drawing
            let more = paint.coming.get() || scene.scroll_to.get() != before;
            snapshot.restore();
            *self.places.borrow_mut() = paint.places.into_inner();
            drop(scene);
            if more {
                me.wake();
            }
        }
    }
}

glib::wrapper! {
    pub struct Stage(ObjectSubclass<imp::Stage>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Stage {
    pub fn new(art: &Store) -> Self {
        let me: Self = glib::Object::new();
        me.set_hexpand(true);
        me.set_vexpand(true);
        *me.imp().art.borrow_mut() = art.clone();
        // What moves by itself stops when it is not seen
        me.connect_map(|me| me.wake());
        let click = gtk4::GestureClick::new();
        click.set_button(1);
        {
            let me = me.downgrade();
            click.connect_released(move |_, _, x, y| {
                let Some(me) = me.upgrade() else { return };
                let Some((group, item)) = me.at(x, y) else { return };
                let same = {
                    let s = me.imp().scene.borrow();
                    s.group == group && s.items[group] == item
                };
                if same {
                    let run = me.imp().on_open.borrow().clone();
                    if let Some(run) = run {
                        run();
                    }
                } else {
                    let mut s = me.imp().scene.borrow_mut();
                    s.group = group;
                    s.items[group] = item;
                    drop(s);
                    me.changed();
                }
            });
        }
        me.add_controller(click);
        let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES | gtk4::EventControllerScrollFlags::DISCRETE);
        {
            let me = me.downgrade();
            wheel.connect_scroll(move |_, dx, dy| {
                if let Some(me) = me.upgrade() {
                    let by = if dx.abs() > dy.abs() { dx } else { dy };
                    me.act(match (me.imp().look.borrow().view, by > 0.0) {
                        (ViewKind::Row, true) => Act::Right,
                        (ViewKind::Row, false) => Act::Left,
                        (_, true) => Act::Down,
                        (_, false) => Act::Up,
                    });
                }
                glib::Propagation::Stop
            });
        }
        me.add_controller(wheel);
        me
    }

    /// The game that is under a point.
    fn at(&self, x: f64, y: f64) -> Option<(usize, usize)> {
        let unit = super::unit(self.width() as f32, self.height() as f32);
        let p = graphene::Point::new(x as f32 / unit, y as f32 / unit);
        self.imp().places.borrow().iter().rev().find(|(r, ..)| r.contains_point(&p)).map(|(_, g, i)| (*g, *i))
    }

    pub fn dress(&self, theme: &Rc<Theme>, look: &Look) {
        // The same one again does not start its animation over
        let same = Rc::ptr_eq(&self.imp().theme.borrow(), theme);
        *self.imp().theme.borrow_mut() = theme.clone();
        *self.imp().look.borrow_mut() = look.clone();
        self.imp().scene.borrow_mut().arrive();
        if !same {
            *self.imp().frame.borrow_mut() = Loop::open(theme, "elegido.webp");
        }
        self.wake();
    }

    fn enter_time(&self) -> f32 {
        self.imp().theme.borrow().motion.cards_ms as f32 / 1000.0 + WAITING as f32 * WAVE
    }

    /// The cards come in one after the other, if the theme wants it and the system moves things.
    pub fn enter(&self) {
        let wanted = self.imp().theme.borrow().motion.cards != Cards::None;
        if wanted && self.settings().is_gtk_enable_animations() {
            self.imp().scene.borrow_mut().entering = self.enter_time() as f64;
            self.wake();
        }
    }

    /// The one over the chosen card moves only while somebody is looking.
    fn move_frame(&self, dt: f64) -> bool {
        let mut frame = self.imp().frame.borrow_mut();
        let Some(f) = frame.as_mut() else { return false };
        if !f.moves() || !self.is_mapped() || !self.root().and_downcast::<gtk4::Window>().is_some_and(|w| w.is_active()) {
            return false;
        }
        if f.advance(dt) {
            self.queue_draw();
        }
        true
    }

    /// Keeps the chosen one, if it is still there.
    pub fn set_groups(&self, groups: Vec<Group>) {
        let mut s = self.imp().scene.borrow_mut();
        let (name, game) = (s.groups.get(s.group).map(|g| g.name.clone()), s.game().map(|g| g.id.clone()));
        s.items = vec![0; groups.len()];
        s.group = groups.iter().position(|g| Some(&g.name) == name.as_ref()).unwrap_or(0);
        s.groups = groups;
        if let Some(at) = s.groups.get(s.group).and_then(|g| g.games.iter().position(|g| Some(&g.id) == game.as_ref())) {
            let group = s.group;
            s.items[group] = at;
        }
        s.arrive();
        drop(s);
        self.changed();
    }

    pub fn game(&self) -> Option<Rc<Game>> {
        self.imp().scene.borrow().game().cloned()
    }

    pub fn is_empty(&self) -> bool {
        self.imp().scene.borrow().groups.iter().all(|g| g.games.is_empty())
    }

    pub fn act(&self, act: Act) -> bool {
        let view = self.imp().look.borrow().view;
        let look = self.imp().look.borrow().clone();
        let unit = super::unit(self.width() as f32, self.height() as f32);
        let done = views::of(view).act(&mut self.imp().scene.borrow_mut(), act, &look, self.width() as f32 / unit);
        if done {
            self.changed();
        }
        done
    }

    pub fn connect_changed(&self, run: impl Fn() + 'static) {
        *self.imp().on_change.borrow_mut() = Some(Rc::new(run));
    }

    pub fn connect_open(&self, run: impl Fn() + 'static) {
        *self.imp().on_open.borrow_mut() = Some(Rc::new(run));
    }

    fn changed(&self) {
        self.wake();
        let run = self.imp().on_change.borrow().clone();
        if let Some(run) = run {
            run();
        }
    }

    /// Draws until everything is in its place, and then nothing more.
    pub fn wake(&self) {
        self.imp().still.set(false);
        self.queue_draw();
        if self.imp().ticking.replace(true) {
            return;
        }
        self.imp().last.set(0);
        self.add_tick_callback(|me, clock| {
            let i = me.imp();
            let now = clock.frame_time();
            let dt = if i.last.get() == 0 { 1.0 / 60.0 } else { ((now - i.last.get()) as f64 / 1e6).clamp(0.001, 0.05) };
            i.last.set(now);
            let speed = i.theme.borrow().motion.speed as f64;
            let moving = {
                let mut scene = i.scene.borrow_mut();
                let entering = scene.entering > 0.0;
                scene.entering = (scene.entering - dt).max(0.0);
                scene.advance(dt * speed) || entering
            };
            if !i.still.replace(!moving) || moving {
                me.queue_draw();
            }
            if me.move_frame(dt) || moving {
                return glib::ControlFlow::Continue;
            }
            i.ticking.set(false);
            glib::ControlFlow::Break
        });
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::tv::games::{Art, Start};

    pub fn scene(counts: &[usize]) -> Scene {
        let game = |n: usize| {
            Rc::new(Game { id: n.to_string(), name: format!("Juego {n}"), source: "Steam", art: Art::default(), icon: String::new(), last: 0, minutes: 0, bytes: 0, start: Start::Steam(n as u64) })
        };
        let groups = counts.iter().map(|c| Group { name: format!("De {c}"), icon: "star", games: (0..*c).map(game).collect() }).collect();
        let mut s = Scene { groups, items: vec![0; counts.len()], ..Default::default() };
        s.arrive();
        s
    }

    #[test]
    fn cards_come_in_by_turns() {
        assert_eq!((come_in(0.0, 0, 0.3), come_in(0.3, 0, 0.3), come_in(0.035, 1, 0.3)), (0.0, 1.0, 0.0));
        assert!(come_in(0.1, 0, 0.3) > come_in(0.1, 2, 0.3));
        // The last ones also arrive before it ends
        assert!(come_in(0.3 + WAITING as f32 * WAVE, 500, 0.3) > 0.9999);
    }

    #[test]
    fn it_arrives_and_stops() {
        let mut s = scene(&[5, 0]);
        assert!(s.step(1) && s.step(2) && s.step(9) && !s.step(1));
        assert_eq!(s.items[0], 4);
        let mut frames = 0;
        while s.advance(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 90);
        }
        assert_eq!((s.items_at[0], s.near(0, 4), s.lit(0, 4), s.lit(0, 0)), (4.0, 1.0, 1.0, 0.0));
        assert!(s.step_group(1) && !s.step_group(1));
        assert!(!s.step(1) && s.game().is_none());
    }
}
