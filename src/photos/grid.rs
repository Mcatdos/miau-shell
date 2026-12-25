//! The wall of pictures of the gallery, in rows of the same height. Only what is in sight is drawn, so a
//! folder with thousands costs the same as one with ten.

use super::decode::Kind;
use super::files::Item;
use super::look;
use super::thumbs::Thumbs;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, gio, glib, graphene, gsk, pango};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

const GAP: f32 = 8.0;

#[derive(Clone, Debug)]
pub struct Tile {
    pub item: Item,
    /// Width for each unit of height. Zero until it is known.
    pub aspect: f32,
    pub rating: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Rows as wide as there is room, with heights near `row`.
pub fn river(aspects: &[f32], width: f32, row: f32) -> (Vec<Place>, f32) {
    let mut out = Vec::with_capacity(aspects.len());
    let (mut y, mut from) = (0.0, 0);
    let good = |a: f32| if a > 0.0 { a.clamp(0.4, 3.2) } else { 1.33 };
    while from < aspects.len() {
        let (mut to, mut sum) = (from, 0.0);
        while to < aspects.len() && (to == from || sum * row + GAP * ((to - from) as f32) < width) {
            sum += good(aspects[to]);
            to += 1;
        }
        let room = width - GAP * (to - from - 1) as f32;
        // The last row is not stretched
        let h = if to == aspects.len() && sum * row < room { row } else { (room / sum).min(row * 1.6) };
        let mut x = 0.0;
        for a in &aspects[from..to] {
            let w = good(*a) * h;
            out.push(Place { x, y, w, h });
            x += w + GAP;
        }
        y += h + GAP;
        from = to;
    }
    (out, (y - GAP).max(0.0))
}

type On<T> = RefCell<Option<Rc<dyn Fn(T)>>>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Grid {
        pub tiles: RefCell<Vec<Tile>>,
        pub places: RefCell<Vec<Place>>,
        pub laid: Cell<(i32, f32)>,
        pub height: Cell<f32>,
        pub row: Cell<f32>,
        pub hover: Cell<Option<usize>>,
        pub cursor: Cell<Option<usize>>,
        pub chosen: RefCell<HashSet<PathBuf>>,
        pub anchor: Cell<usize>,
        pub thumbs: RefCell<Option<Thumbs>>,
        pub drawn: Cell<(f32, f32)>,
        pub on_open: On<usize>,
        pub on_choose: On<()>,
        pub on_menu: On<(f64, f64)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Grid {
        const NAME: &'static str = "MiauPhotoGrid";
        type Type = super::Grid;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Grid {
        fn constructed(&self) {
            self.parent_constructed();
            self.row.set(190.0);
        }
    }

    impl WidgetImpl for Grid {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk4::Orientation, other: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk4::Orientation::Horizontal {
                return (200, 800, -1, -1);
            }
            self.obj().arrange(if other > 0 { other } else { 800 });
            let h = self.height.get().ceil() as i32;
            (h, h, -1, -1)
        }

        fn size_allocate(&self, w: i32, _: i32, _: i32) {
            self.obj().arrange(w);
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.obj().paint(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct Grid(ObjectSubclass<imp::Grid>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Grid {
    pub fn new(thumbs: &Thumbs, row: f64) -> Self {
        let me: Self = glib::Object::new();
        me.set_focusable(true);
        me.set_hexpand(true);
        me.imp().row.set(row as f32);
        *me.imp().thumbs.borrow_mut() = Some(thumbs.clone());
        {
            let me = me.downgrade();
            thumbs.connect_ready(move || {
                if let Some(me) = me.upgrade() {
                    me.learn_sizes();
                    me.queue_draw();
                }
            });
        }
        me.listen();
        me
    }

    pub fn set_tiles(&self, tiles: Vec<Tile>) {
        let i = self.imp();
        {
            let mut chosen = i.chosen.borrow_mut();
            chosen.retain(|p| tiles.iter().any(|t| t.item.path == *p));
        }
        *i.tiles.borrow_mut() = tiles;
        i.hover.set(None);
        i.cursor.set(None);
        i.anchor.set(0);
        i.laid.set((0, 0.0));
        self.queue_resize();
        self.queue_draw();
        self.told();
    }

    pub fn update(&self, change: impl FnOnce(&mut Vec<Tile>)) {
        change(&mut self.imp().tiles.borrow_mut());
        self.queue_draw();
    }

    pub fn set_row(&self, row: f64) {
        self.imp().row.set(row as f32);
        self.queue_resize();
        self.queue_draw();
    }

    pub fn items(&self) -> Vec<Item> {
        self.imp().tiles.borrow().iter().map(|t| t.item.clone()).collect()
    }

    pub fn count(&self) -> usize {
        self.imp().tiles.borrow().len()
    }

    pub fn chosen(&self) -> Vec<PathBuf> {
        let i = self.imp();
        let chosen = i.chosen.borrow();
        i.tiles.borrow().iter().filter(|t| chosen.contains(&t.item.path)).map(|t| t.item.path.clone()).collect()
    }

    /// What an order is about: the chosen ones, or the one under the cursor.
    pub fn meant(&self) -> Vec<PathBuf> {
        let chosen = self.chosen();
        if !chosen.is_empty() {
            return chosen;
        }
        let i = self.imp();
        i.cursor.get().and_then(|c| i.tiles.borrow().get(c).map(|t| t.item.path.clone())).into_iter().collect()
    }

    pub fn choose_all(&self) {
        let all = self.imp().tiles.borrow().iter().map(|t| t.item.path.clone()).collect();
        *self.imp().chosen.borrow_mut() = all;
        self.told();
    }

    pub fn choose_none(&self) {
        if !self.imp().chosen.take().is_empty() {
            self.told();
        }
    }

    pub fn connect_open(&self, cb: impl Fn(usize) + 'static) {
        *self.imp().on_open.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn connect_choose(&self, cb: impl Fn() + 'static) {
        *self.imp().on_choose.borrow_mut() = Some(Rc::new(move |()| cb()));
    }

    pub fn connect_menu(&self, cb: impl Fn((f64, f64)) + 'static) {
        *self.imp().on_menu.borrow_mut() = Some(Rc::new(cb));
    }

    fn told(&self) {
        self.queue_draw();
        let cb = self.imp().on_choose.borrow().clone();
        if let Some(cb) = cb {
            cb(());
        }
    }

    fn arrange(&self, width: i32) {
        let i = self.imp();
        if i.laid.replace((width, i.row.get())) == (width, i.row.get()) {
            return;
        }
        let aspects: Vec<f32> = i.tiles.borrow().iter().map(|t| t.aspect).collect();
        let (places, height) = river(&aspects, width as f32, i.row.get());
        *i.places.borrow_mut() = places;
        i.height.set(height);
    }

    /// The formats that do not say their size until they are opened.
    fn learn_sizes(&self) {
        let i = self.imp();
        let Some(thumbs) = i.thumbs.borrow().clone() else { return };
        let mut some = false;
        for t in i.tiles.borrow_mut().iter_mut().filter(|t| t.aspect == 0.0) {
            if let Some(p) = thumbs.peek(&t.item.path) {
                t.aspect = p.width() as f32 / p.height().max(1) as f32;
                some = true;
            }
        }
        if some {
            i.laid.set((0, 0.0));
            self.queue_resize();
        }
    }

    pub fn place(&self, n: usize) -> Option<Place> {
        self.imp().places.borrow().get(n).copied()
    }

    /// The first one that is not completely above `y`.
    pub fn first_at(&self, y: f32) -> usize {
        self.imp().places.borrow().partition_point(|p| p.y + p.h < y)
    }

    fn at(&self, x: f64, y: f64) -> Option<usize> {
        let (x, y) = (x as f32, y as f32);
        let places = self.imp().places.borrow();
        let from = places.partition_point(|p| p.y + p.h < y);
        places[from..].iter().take_while(|p| p.y <= y).position(|p| x >= p.x && x <= p.x + p.w).map(|n| n + from)
    }

    /// The part that the scroll lets see, with something more on each side.
    fn seen(&self) -> (f32, f32) {
        let port = self.ancestor(gtk4::ScrolledWindow::static_type());
        let whole = (0.0, self.height() as f32);
        let Some(port) = port else { return whole };
        let Some(b) = port.compute_bounds(self) else { return whole };
        (b.y() - 220.0, b.y() + b.height() + 220.0)
    }

    /// The scroll moved: draws again if something new comes into sight.
    pub fn scrolled(&self) {
        let ((a, b), (from, to)) = (self.seen(), self.imp().drawn.get());
        if a + 200.0 < from || b - 200.0 > to {
            self.queue_draw();
        }
    }

    fn paint(&self, snapshot: &gtk4::Snapshot) {
        let i = self.imp();
        let (from, to) = self.seen();
        i.drawn.set((from, to));
        let (places, tiles, chosen) = (i.places.borrow(), i.tiles.borrow(), i.chosen.borrow());
        let Some(thumbs) = i.thumbs.borrow().clone() else { return };
        let ink = self.color();
        let shade = |a: f32| gdk::RGBA::new(ink.red(), ink.green(), ink.blue(), a);
        let black = |a: f32| gdk::RGBA::new(0.0, 0.0, 0.0, a);
        let white = gdk::RGBA::WHITE;
        thumbs.start_over();
        let start = places.partition_point(|p| p.y + p.h < from);
        let mut end = start;
        // From the last to the first: the first ones are prepared before
        while end < places.len() && places[end].y <= to {
            end += 1;
        }
        let ready: Vec<Option<gdk::Texture>> = (start..end).rev().map(|n| thumbs.get(&tiles[n].item.path)).collect();
        for (n, texture) in (start..end).zip(ready.into_iter().rev()) {
            let (p, t) = (places[n], &tiles[n]);
            let area = graphene::Rect::new(p.x, p.y, p.w, p.h);
            let shape = gsk::RoundedRect::from_rect(area, 7.0);
            let on = chosen.contains(&t.item.path);
            let hover = i.hover.get() == Some(n);
            snapshot.push_rounded_clip(&shape);
            snapshot.append_color(&shade(0.06), &area);
            if let Some(texture) = texture {
                // It covers its place, without deforming
                let a = texture.width() as f32 / texture.height().max(1) as f32;
                let (w, h) = if a > p.w / p.h { (p.h * a, p.h) } else { (p.w, p.w / a) };
                let inside = graphene::Rect::new(p.x + (p.w - w) / 2.0, p.y + (p.h - h) / 2.0, w, h);
                snapshot.append_scaled_texture(&texture, gsk::ScalingFilter::Trilinear, &inside);
            }
            if hover {
                let low = graphene::Rect::new(p.x, p.y + p.h - 34.0, p.w, 34.0);
                let point = |y: f32| graphene::Point::new(p.x, y);
                let stops = [gsk::ColorStop::new(0.0, black(0.0)), gsk::ColorStop::new(1.0, black(0.75))];
                snapshot.append_linear_gradient(&low, &point(low.y()), &point(low.y() + low.height()), &stops);
                let l = self.create_pango_layout(Some(&t.item.name()));
                l.set_width(((p.w - 20.0 - if t.rating > 0 { 22.0 } else { 0.0 }).max(10.0) * pango::SCALE as f32) as i32);
                l.set_ellipsize(pango::EllipsizeMode::Middle);
                l.set_font_description(Some(&small_font(self)));
                snapshot.save();
                snapshot.translate(&graphene::Point::new(p.x + 10.0, p.y + p.h - 23.0));
                snapshot.append_layout(&l, &white);
                snapshot.restore();
            }
            if t.item.kind == Kind::Video {
                let b = graphene::Rect::new(p.x + 8.0, p.y + 8.0, 26.0, 26.0);
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(b, 6.0));
                snapshot.append_color(&black(0.55), &b);
                snapshot.pop();
                symbol(snapshot, PLAY, (b.x() + 3.0, b.y() + 3.0), &white, true);
            }
            if t.rating >= crate::photos::meta::FAVOURITE {
                symbol(snapshot, STAR, (p.x + p.w - 28.0, p.y + p.h - 28.0), &white, true);
            }
            if on {
                snapshot.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, 0.25), &area);
            }
            snapshot.pop();
            if on || i.cursor.get() == Some(n) && self.has_visible_focus() {
                snapshot.append_border(&shape, &[3.0; 4], &[if on { look::accent() } else { white }; 4]);
            }
            if on || hover {
                let b = tick(p);
                let r = gsk::RoundedRect::from_rect(b, 5.0);
                snapshot.push_rounded_clip(&r);
                snapshot.append_color(&if on { look::accent() } else { black(0.45) }, &b);
                snapshot.pop();
                if on {
                    symbol(snapshot, CHECK, (b.x() + 1.0, b.y() + 1.0), &black(0.9), false);
                } else {
                    snapshot.append_border(&r, &[1.3; 4], &[gdk::RGBA::new(1.0, 1.0, 1.0, 0.85); 4]);
                }
            }
        }
    }

    // ------------------------------------------------------------- pointer

    fn toggle(&self, n: usize) {
        let i = self.imp();
        let Some(path) = i.tiles.borrow().get(n).map(|t| t.item.path.clone()) else { return };
        {
            let mut chosen = i.chosen.borrow_mut();
            if !chosen.remove(&path) {
                chosen.insert(path);
            }
        }
        i.anchor.set(n);
        self.told();
    }

    fn choose_until(&self, n: usize) {
        let i = self.imp();
        let a = i.anchor.get().min(self.count().saturating_sub(1));
        let range = a.min(n)..=a.max(n);
        i.chosen.borrow_mut().extend(i.tiles.borrow()[range].iter().map(|t| t.item.path.clone()));
        self.told();
    }

    fn open(&self, n: usize) {
        let cb = self.imp().on_open.borrow().clone();
        if let Some(cb) = cb {
            cb(n);
        }
    }

    fn listen(&self) {
        let motion = gtk4::EventControllerMotion::new();
        let hover = {
            let me = self.downgrade();
            move |at: Option<(f64, f64)>| {
                if let Some(me) = me.upgrade() {
                    let now = at.and_then(|(x, y)| me.at(x, y));
                    if me.imp().hover.replace(now) != now {
                        me.queue_draw();
                    }
                }
            }
        };
        {
            let hover = hover.clone();
            motion.connect_motion(move |_, x, y| hover(Some((x, y))));
        }
        motion.connect_leave(move |_| hover(None));
        self.add_controller(motion);

        let click = gtk4::GestureClick::new();
        {
            let me = self.downgrade();
            click.connect_released(move |g, _, x, y| {
                let Some(me) = me.upgrade() else { return };
                me.grab_focus();
                let Some(n) = me.at(x, y) else { return me.choose_none() };
                let keys = g.current_event_state();
                me.imp().cursor.set(Some(n));
                let on_tick = me.place(n).is_some_and(|p| tick(p).inset_r(-5.0, -5.0).contains_point(&graphene::Point::new(x as f32, y as f32)));
                if keys.contains(gdk::ModifierType::SHIFT_MASK) {
                    me.choose_until(n);
                } else if on_tick || keys.contains(gdk::ModifierType::CONTROL_MASK) || !me.imp().chosen.borrow().is_empty() {
                    me.toggle(n);
                } else {
                    me.open(n);
                }
            });
        }
        self.add_controller(click);

        let other = gtk4::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        {
            let me = self.downgrade();
            other.connect_pressed(move |_, _, x, y| {
                let Some(me) = me.upgrade() else { return };
                let i = me.imp();
                let n = me.at(x, y);
                let inside = n.and_then(|n| i.tiles.borrow().get(n).map(|t| i.chosen.borrow().contains(&t.item.path))).unwrap_or(false);
                if !inside {
                    me.choose_none();
                }
                i.cursor.set(n);
                me.queue_draw();
                let cb = i.on_menu.borrow().clone();
                if let Some(cb) = cb {
                    cb((x, y));
                }
            });
        }
        self.add_controller(other);

        let drag = gtk4::DragSource::builder().actions(gdk::DragAction::COPY | gdk::DragAction::MOVE | gdk::DragAction::LINK).build();
        {
            let me = self.downgrade();
            drag.connect_prepare(move |d, x, y| {
                let me = me.upgrade()?;
                let i = me.imp();
                let path = i.tiles.borrow().get(me.at(x, y)?)?.item.path.clone();
                let mut all = me.chosen();
                if !all.contains(&path) {
                    all = vec![path.clone()];
                }
                if let Some(t) = i.thumbs.borrow().as_ref().and_then(|t| t.peek(&path)) {
                    d.set_icon(Some(&shrunk(&t, 96.0)), -10, -10);
                }
                Some(files_to_give(&all))
            });
        }
        self.add_controller(drag);

        let keys = gtk4::EventControllerKey::new();
        {
            let me = self.downgrade();
            keys.connect_key_pressed(move |_, key, _, state| {
                let Some(me) = me.upgrade().filter(|m| m.count() > 0) else { return glib::Propagation::Proceed };
                let i = me.imp();
                let control = state.contains(gdk::ModifierType::CONTROL_MASK);
                let (n, last) = (i.cursor.get(), me.count() - 1);
                let to = match key {
                    gdk::Key::Right => n.map_or(0, |n| (n + 1).min(last)),
                    gdk::Key::Left => n.map_or(0, |n| n.saturating_sub(1)),
                    gdk::Key::Down | gdk::Key::Up => me.beside(n, key == gdk::Key::Down),
                    gdk::Key::Home => 0,
                    gdk::Key::End => last,
                    gdk::Key::Return | gdk::Key::KP_Enter => {
                        me.open(n.unwrap_or(0));
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::space => {
                        me.toggle(n.unwrap_or(0));
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::a if control => {
                        me.choose_all();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Escape if !i.chosen.borrow().is_empty() => {
                        me.choose_none();
                        return glib::Propagation::Stop;
                    }
                    _ => return glib::Propagation::Proceed,
                };
                i.cursor.set(Some(to));
                if state.contains(gdk::ModifierType::SHIFT_MASK) {
                    me.choose_until(to);
                } else {
                    i.anchor.set(to);
                }
                me.reveal(to);
                me.queue_draw();
                glib::Propagation::Stop
            });
        }
        self.add_controller(keys);
    }

    /// The one above or below, in the same column.
    fn beside(&self, n: Option<usize>, down: bool) -> usize {
        let places = self.imp().places.borrow();
        let Some((n, p)) = n.and_then(|n| Some((n, *places.get(n)?))) else { return 0 };
        let x = p.x + p.w / 2.0;
        let y = if down { p.y + p.h + GAP + 2.0 } else { p.y - GAP - 2.0 };
        drop(places);
        let near = [x, x - 20.0, x + 20.0];
        near.iter().find_map(|x| self.at(*x as f64, y as f64)).unwrap_or(if down && y < self.imp().height.get() { self.count() - 1 } else { n })
    }

    /// Scrolls until it is in sight.
    pub fn reveal(&self, n: usize) {
        let Some(port) = self.ancestor(gtk4::ScrolledWindow::static_type()).and_downcast::<gtk4::ScrolledWindow>() else { return };
        let (Some(p), Some(b)) = (self.place(n), self.compute_bounds(&port)) else { return };
        let a = port.vadjustment();
        let (top, bottom) = (b.y() + p.y, b.y() + p.y + p.h);
        if top < 8.0 {
            a.set_value(a.value() + top as f64 - 8.0);
        } else if bottom > port.height() as f32 - 8.0 {
            a.set_value(a.value() + (bottom - port.height() as f32) as f64 + 8.0);
        }
    }
}

fn tick(p: Place) -> graphene::Rect {
    graphene::Rect::new(p.x + p.w - 30.0, p.y + 8.0, 22.0, 22.0)
}

fn small_font(w: &impl IsA<gtk4::Widget>) -> pango::FontDescription {
    let mut f = w.pango_context().font_description().unwrap_or_default();
    f.set_absolute_size(11.5 * pango::SCALE as f64);
    f
}

const STAR: &str = "M10 3 L12.2 7.6 L17.2 8.2 L13.5 11.7 L14.5 16.7 L10 14.2 L5.5 16.7 L6.5 11.7 L2.8 8.2 L7.8 7.6 Z";
const PLAY: &str = "M7.5 5 L15 10 L7.5 15 Z";
const CHECK: &str = "M4.5 10.5 L8.4 14.4 L15.5 6.3";

fn symbol(snapshot: &gtk4::Snapshot, path: &str, (x, y): (f32, f32), color: &gdk::RGBA, full: bool) {
    let Ok(path) = gsk::Path::parse(path) else { return };
    snapshot.save();
    snapshot.translate(&graphene::Point::new(x, y));
    if full {
        snapshot.append_fill(&path, gsk::FillRule::Winding, color);
    } else {
        let s = gsk::Stroke::new(2.0);
        s.set_line_cap(gsk::LineCap::Round);
        snapshot.append_stroke(&path, &s, color);
    }
    snapshot.restore();
}

/// The same picture, saying that it is smaller.
pub fn shrunk(t: &gdk::Texture, side: f32) -> gdk::Paintable {
    let k = side / t.width().max(t.height()).max(1) as f32;
    let (w, h) = (t.width() as f32 * k, t.height() as f32 * k);
    let s = gtk4::Snapshot::new();
    s.append_scaled_texture(t, gsk::ScalingFilter::Trilinear, &graphene::Rect::new(0.0, 0.0, w, h));
    s.to_paintable(Some(&graphene::Size::new(w, h))).unwrap_or_else(|| t.clone().upcast())
}

/// Files, for dragging them out of here.
pub fn files_to_give(paths: &[PathBuf]) -> gdk::ContentProvider {
    let files: Vec<gio::File> = paths.iter().map(gio::File::for_path).collect();
    gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_fill_the_width() {
        let aspects = [1.5, 0.7, 1.78, 1.0, 1.33, 0.0, 9.0, 0.56, 1.5];
        for width in [300.0, 700.0, 1300.0] {
            let (places, height) = river(&aspects, width, 180.0);
            assert_eq!(places.len(), aspects.len());
            let last = places.last().unwrap();
            assert!((last.y + last.h - height).abs() < 0.01);
            for w in places.windows(2) {
                if w[1].y > w[0].y {
                    // The end of a row
                    assert!(w[0].x + w[0].w <= width + 0.1 && (w[0].h > 280.0 || w[0].x + w[0].w > width - 0.1), "{w:?}");
                } else {
                    assert!(w[1].x > w[0].x && w[1].h == w[0].h);
                }
            }
        }
        assert_eq!(river(&[], 500.0, 180.0), (vec![], 0.0));
        assert_eq!(river(&[1.5], 900.0, 180.0).0[0].h, 180.0);
    }
}
