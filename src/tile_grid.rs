//! Scrolling grid of applications. Only the tiles in sight exist, and they are reused while scrolling:
//! `gtk4::GridView` keeps thirty rows of them alive and places every one again in each frame.

use crate::tile_rows::{Rows, Section};
use crate::ui;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Rows kept ready beyond each end of what is seen.
const SPARE_ROWS: i32 = 1;

mod imp {
    use super::*;

    /// Places its tiles and the titles of the sections; it asks for the height of all the rows, also of those
    /// without tiles.
    #[derive(Default)]
    pub struct TileCanvas {
        pub tiles: RefCell<Vec<Rc<Tile>>>,
        pub heads: RefCell<Vec<gtk4::Label>>,
        pub rows: RefCell<Rows>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TileCanvas {
        const NAME: &'static str = "MiauTileCanvas";
        type Type = super::TileCanvas;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for TileCanvas {
        fn dispose(&self) {
            for tile in self.tiles.take() {
                tile.root.unparent();
            }
            for head in self.heads.take() {
                head.unparent();
            }
        }
    }

    impl WidgetImpl for TileCanvas {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let size = match orientation {
                gtk4::Orientation::Vertical => self.rows.borrow().height(),
                _ => 0,
            };
            (size, size, -1, -1)
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let rows = self.rows.borrow();
            let columns = rows.columns.max(1);
            let (w, h) = (width / columns as i32, rows.row);
            // What does not divide evenly stays on both sides
            let left = (width - w * columns as i32) / 2;
            for tile in self.tiles.borrow().iter().filter(|t| t.root.is_child_visible()) {
                let (top, column) = rows.place(tile.index.get());
                // GTK wants every widget measured before giving it a place
                let _ = tile.root.measure(gtk4::Orientation::Horizontal, -1);
                let place = gtk4::Allocation::new(left + column as i32 * w, top, w, h);
                tile.root.size_allocate(&place, -1);
            }
            for (head, part) in self.heads.borrow().iter().zip(rows.parts()) {
                if head.is_child_visible() {
                    let _ = head.measure(gtk4::Orientation::Horizontal, -1);
                    head.size_allocate(&gtk4::Allocation::new(0, part.top, width, rows.head), -1);
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct TileCanvas(ObjectSubclass<imp::TileCanvas>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// The name below its icon.
    Icons,
    /// The name next to it.
    Names,
    /// One per row, with `FACTS` columns of data.
    Details,
}

/// Width of each column of data.
pub const FACTS: [i32; 3] = [112, 96, 84];

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TileLook {
    pub icon: i32,
    pub shape: Shape,
}

pub struct Tile {
    pub root: gtk4::Box,
    pub icon: gtk4::Image,
    pub name: gtk4::Label,
    /// Only with `Shape::Details`.
    pub facts: Vec<gtk4::Label>,
    /// Which element of the list it shows.
    index: Cell<usize>,
    stale: Cell<bool>,
}

/// What the grid needs to know about its elements.
pub struct TileActions {
    pub fill: Box<dyn Fn(&Tile, usize)>,
    pub open: Box<dyn Fn(usize)>,
    /// Secondary click at a point of the tile.
    pub options: Box<dyn Fn(usize, &gtk4::Widget, f64, f64)>,
}

#[derive(Clone)]
pub struct TileGrid {
    pub scroll: gtk4::ScrolledWindow,
    look: Rc<Cell<TileLook>>,
    canvas: TileCanvas,
    actions: Rc<RefCell<Option<Rc<TileActions>>>>,
    selected: Rc<Cell<Option<usize>>>,
    glide: Rc<Glide>,
}

impl TileGrid {
    pub fn new(look: TileLook) -> Self {
        let canvas: TileCanvas = glib::Object::new();
        let view = gtk4::Viewport::new(None::<&gtk4::Adjustment>, None::<&gtk4::Adjustment>);
        view.set_child(Some(&canvas));
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .child(&view)
            .build();
        scroll.add_css_class("p-scroll");
        let me = Self {
            glide: Glide::attach(&scroll),
            scroll,
            look: Rc::new(Cell::new(look)),
            canvas,
            actions: Rc::new(RefCell::new(None)),
            selected: Rc::new(Cell::new(None)),
        };
        let bar = me.scroll.vadjustment();
        {
            let me = me.clone();
            bar.connect_value_changed(move |_| me.update());
        }
        {
            // A new height arrives while GTK is placing widgets: the tiles have to wait until it ends
            let (me, waiting) = (me.clone(), Rc::new(Cell::new(false)));
            bar.connect_page_size_notify(move |_| {
                if !waiting.replace(true) {
                    let (me, waiting) = (me.clone(), waiting.clone());
                    glib::idle_add_local_full(glib::Priority::HIGH, move || {
                        waiting.set(false);
                        me.update();
                        glib::ControlFlow::Break
                    });
                }
            });
        }
        me
    }

    pub fn set_actions(&self, actions: TileActions) {
        *self.actions.borrow_mut() = Some(Rc::new(actions));
    }

    pub fn look(&self) -> TileLook {
        self.look.get()
    }

    /// Lets go of what it shows if it has to be drawn in another way. Says whether it did.
    pub fn set_look(&self, look: TileLook) -> bool {
        let new = self.look.replace(look) != look;
        if new {
            self.clear();
        }
        new
    }

    pub fn columns(&self) -> usize {
        self.canvas.imp().rows.borrow().columns
    }

    pub fn set_columns(&self, columns: usize) {
        let canvas = self.canvas.imp();
        if columns == self.columns() {
            return;
        }
        // The same applications stay in sight, although now they are in other rows
        let bar = self.scroll.vadjustment();
        let (to, height) = {
            let mut rows = canvas.rows.borrow_mut();
            let (first, _) = rows.between(bar.value(), bar.value() + bar.page_size());
            let below = bar.value() - rows.place(first).0 as f64;
            rows.columns = columns;
            (rows.place(first).0 as f64 + below, rows.height() as f64)
        };
        self.glide.stop();
        bar.set_upper(height.max(bar.page_size()));
        bar.set_value(to);
        self.canvas.queue_resize();
        self.update();
    }

    pub fn shows(&self, sections: &[Section]) -> bool {
        self.canvas.imp().rows.borrow().sections == sections
    }

    /// Shows a list from its beginning, in these parts.
    pub fn set_sections(&self, sections: Vec<Section>) {
        let canvas = self.canvas.imp();
        if canvas.tiles.borrow().is_empty() {
            self.add_tile();
        }
        // The font may have changed since the last time. With two lines of name there is room for any
        let first = canvas.tiles.borrow()[0].clone();
        first.name.set_text("A\nA");
        let row = first.root.preferred_size().1.height().max(1);
        {
            let mut heads = canvas.heads.borrow_mut();
            while heads.len() > sections.len() {
                heads.pop().inspect(|h| h.unparent());
            }
            while heads.len() < sections.len() {
                let head = ui::label("", "p-tile-head");
                head.set_parent(&self.canvas);
                heads.push(head);
            }
            for (head, section) in heads.iter().zip(&sections) {
                head.set_text(&section.title);
                head.set_child_visible(!section.title.is_empty());
            }
            let mut rows = canvas.rows.borrow_mut();
            rows.head = heads.first().map_or(0, |h| h.preferred_size().1.height());
            (rows.row, rows.sections) = (row, sections);
        }
        for tile in canvas.tiles.borrow().iter() {
            tile.stale.set(true);
        }
        self.canvas.queue_resize();
        self.to_top();
        self.update();
    }

    /// Lets go of every tile.
    pub fn clear(&self) {
        self.glide.stop();
        self.selected.set(None);
        let canvas = self.canvas.imp();
        canvas.rows.borrow_mut().sections.clear();
        for tile in canvas.tiles.take() {
            tile.root.unparent();
        }
        for head in canvas.heads.take() {
            head.unparent();
        }
    }

    pub fn to_top(&self) {
        self.glide.stop();
        self.scroll.vadjustment().set_value(0.0);
    }

    fn count(&self) -> usize {
        self.canvas.imp().rows.borrow().count()
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected.get()
    }

    pub fn select(&self, index: Option<usize>) {
        self.selected.set(index.filter(|i| *i < self.count()));
        for tile in self.canvas.imp().tiles.borrow().iter() {
            self.mark(tile);
        }
    }

    /// Moves the selection with the arrow keys, keeping it in sight. False if there is nowhere to go.
    pub fn move_selection(&self, key: gdk::Key) -> bool {
        let (next, top, height) = {
            let rows = self.canvas.imp().rows.borrow();
            let Some(next) = rows.step(self.selected.get(), key) else { return false };
            let (top, _) = rows.place(next);
            // With the title that it has above
            let head = if rows.parts().any(|p| p.tiles == top) { rows.head } else { 0 };
            (next, (top - head) as f64, (rows.row + head) as f64)
        };
        self.select(Some(next));
        self.glide.show(&self.scroll, top, top + height);
        true
    }

    fn mark(&self, tile: &Tile) {
        if self.selected.get() == Some(tile.index.get()) {
            tile.root.add_css_class("p-tile-selected");
        } else {
            tile.root.remove_css_class("p-tile-selected");
        }
    }

    /// Gives a tile to every element in sight.
    fn update(&self) {
        let Some(actions) = self.actions.borrow().clone() else {
            return;
        };
        let canvas = self.canvas.imp();
        let bar = self.scroll.vadjustment();
        // Before the first layout there is no height yet
        let page = if bar.page_size() > 1.0 { bar.page_size() } else { 400.0 };
        let (first, last) = {
            let rows = canvas.rows.borrow();
            let spare = (SPARE_ROWS * rows.row) as f64;
            rows.between(bar.value() - spare, bar.value() + page + spare)
        };

        let needed = last.saturating_sub(first);
        if canvas.tiles.borrow().len() < needed {
            while canvas.tiles.borrow().len() < needed {
                self.add_tile();
            }
            // Which tile shows each element depends on how many there are
            for tile in canvas.tiles.borrow().iter() {
                tile.stale.set(true);
            }
        }
        let tiles = canvas.tiles.borrow();
        let mut changed = false;
        for tile in tiles.iter() {
            let seen = !tile.stale.get() && (first..last).contains(&tile.index.get());
            if !seen && tile.root.is_child_visible() {
                tile.root.set_child_visible(false);
                changed = true;
            }
        }
        for index in first..last {
            let tile = &tiles[index % tiles.len()];
            if tile.stale.replace(false) || tile.index.get() != index {
                tile.index.set(index);
                (actions.fill)(tile, index);
                self.mark(tile);
            }
            if !tile.root.is_child_visible() {
                tile.root.set_child_visible(true);
                changed = true;
            }
        }
        if changed {
            self.canvas.queue_allocate();
        }
    }

    fn add_tile(&self) {
        let look = self.look.get();
        let below = look.shape == Shape::Icons;
        let root = if below { ui::vbox(6) } else { ui::hbox(10) };
        root.add_css_class("p-tile");
        let icon = gtk4::Image::new();
        icon.set_pixel_size(look.icon);
        root.append(&icon);
        let name = ui::label("", "p-tile-name");
        if below {
            name.set_xalign(0.5);
            name.set_max_width_chars(13);
            // Many begin the same way: the second line tells them apart
            name.set_wrap(true);
            name.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            name.set_lines(2);
            name.set_justify(gtk4::Justification::Center);
            name.set_yalign(0.0);
        } else {
            root.add_css_class("p-tile-line");
            name.set_hexpand(true);
        }
        root.append(&name);
        let columns: &[i32] = if look.shape == Shape::Details { &FACTS } else { &[] };
        let facts = columns
            .iter()
            .map(|width| {
                let fact = ui::label("", "p-detail");
                fact.set_size_request(*width, -1);
                fact.set_max_width_chars(1);
                root.append(&fact);
                fact
            })
            .collect();
        root.set_child_visible(false);
        root.set_parent(&self.canvas);
        let tile = Rc::new(Tile {
            root,
            icon,
            name,
            facts,
            index: Cell::new(0),
            stale: Cell::new(true),
        });

        let click = gtk4::GestureClick::new();
        click.set_button(1);
        let (actions, which) = (self.actions.clone(), Rc::downgrade(&tile));
        click.connect_released(move |g, _, x, y| {
            // Pressed here but released somewhere else: changed their mind
            let inside = g.widget().is_some_and(|w| w.contains(x, y));
            let actions = actions.borrow().clone();
            if let (true, Some(tile), Some(actions)) = (inside, which.upgrade(), actions) {
                (actions.open)(tile.index.get());
            }
        });
        tile.root.add_controller(click);

        let options = gtk4::GestureClick::new();
        options.set_button(3);
        let (actions, which) = (self.actions.clone(), Rc::downgrade(&tile));
        options.connect_pressed(move |g, _, x, y| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            let actions = actions.borrow().clone();
            if let (Some(tile), Some(actions)) = (which.upgrade(), actions) {
                (actions.options)(tile.index.get(), tile.root.upcast_ref(), x, y);
            }
        });
        tile.root.add_controller(options);
        self.canvas.imp().tiles.borrow_mut().push(tile);
    }
}

/// Wheel scrolling that glides to its target instead of jumping.
struct Glide {
    /// Where the view is. Not read back from it: GTK may round it to whole pixels, and near the end the
    /// steps are smaller than that, so it would never get there and redraw forever.
    at: Cell<f64>,
    target: Cell<f64>,
    tick: RefCell<Option<gtk4::TickCallbackId>>,
    last_us: Cell<i64>,
}

impl Glide {
    fn attach(scroll: &gtk4::ScrolledWindow) -> Rc<Self> {
        let me = Rc::new(Self {
            at: Cell::new(0.0),
            target: Cell::new(0.0),
            tick: RefCell::new(None),
            last_us: Cell::new(0),
        });
        let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let (glide, view) = (me.clone(), scroll.downgrade());
        wheel.connect_scroll(move |wheel, _, dy| {
            let Some(view) = view.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if wheel.unit() == gdk::ScrollUnit::Surface {
                // A touchpad already says how many pixels to move, and GTK adds its inertia
                glide.stop();
                return glib::Propagation::Proceed;
            }
            // A notch of the wheel is ±1; some mice send fractions of it
            let from = if glide.tick.borrow().is_some() { glide.target.get() } else { view.vadjustment().value() };
            glide.go_to(&view, from + dy * 118.0);
            glib::Propagation::Stop
        });
        scroll.add_controller(wheel);
        me
    }

    /// Scrolls just enough to have everything from `top` to `bottom` in sight.
    fn show(self: &Rc<Self>, view: &gtk4::ScrolledWindow, top: f64, bottom: f64) {
        let bar = view.vadjustment();
        let from = if self.tick.borrow().is_some() { self.target.get() } else { bar.value() };
        let to = from.min(top).max(bottom - bar.page_size());
        if to != from {
            self.go_to(view, to);
        }
    }

    fn go_to(self: &Rc<Self>, view: &gtk4::ScrolledWindow, to: f64) {
        let bar = view.vadjustment();
        let end = (bar.upper() - bar.page_size()).max(bar.lower());
        self.target.set(to.clamp(bar.lower(), end));
        if self.tick.borrow().is_none() {
            self.at.set(bar.value());
            self.last_us.set(0);
            let me = self.clone();
            let tick = view.add_tick_callback(move |view, clock| me.step(view, clock.frame_time()));
            *self.tick.borrow_mut() = Some(tick);
        }
    }

    fn stop(&self) {
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
    }

    fn step(&self, view: &gtk4::ScrolledWindow, now: i64) -> glib::ControlFlow {
        let last = self.last_us.replace(now);
        let frames = if last > 0 { ((now - last) as f64 / 16_666.7).clamp(0.4, 2.2) } else { 1.0 };
        let bar = view.vadjustment();
        let end = (bar.upper() - bar.page_size()).max(bar.lower());
        let goal = self.target.get().clamp(bar.lower(), end);
        let left = goal - self.at.get();
        if left.abs() < 0.6 {
            self.tick.take();
            bar.set_value(goal);
            return glib::ControlFlow::Break;
        }
        self.at.set(self.at.get() + left * (1.0 - 0.77f64.powf(frames)));
        bar.set_value(self.at.get());
        glib::ControlFlow::Continue
    }
}
