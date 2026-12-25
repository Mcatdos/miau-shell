//! The strip of small pictures of the folder, below the big one.

use super::decode::Kind;
use super::files::Item;
use super::look;
use super::thumbs::Thumbs;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SIDE: f32 = 50.0;
const STEP: f32 = 56.0;
const HEIGHT: i32 = 72;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Strip {
        pub items: RefCell<Vec<Item>>,
        pub thumbs: RefCell<Option<Thumbs>>,
        pub now: Cell<usize>,
        /// Distance from the start to the middle, now and where it is going.
        pub at: Cell<f32>,
        pub to: Cell<f32>,
        pub ticking: Cell<bool>,
        pub hover: Cell<Option<usize>>,
        pub on_pick: RefCell<Option<Rc<dyn Fn(usize)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Strip {
        const NAME: &'static str = "MiauPhotoStrip";
        type Type = super::Strip;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Strip {}

    impl WidgetImpl for Strip {
        fn measure(&self, o: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) {
            if o == gtk4::Orientation::Horizontal { (100, 400, -1, -1) } else { (HEIGHT, HEIGHT, -1, -1) }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.obj().paint(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct Strip(ObjectSubclass<imp::Strip>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Strip {
    pub fn new(thumbs: &Thumbs, pick: impl Fn(usize) + 'static) -> Self {
        let me: Self = glib::Object::new();
        me.set_overflow(gtk4::Overflow::Hidden);
        *me.imp().thumbs.borrow_mut() = Some(thumbs.clone());
        *me.imp().on_pick.borrow_mut() = Some(Rc::new(pick));
        {
            let me = me.downgrade();
            thumbs.connect_ready(move || {
                if let Some(me) = me.upgrade().filter(|m| m.is_mapped()) {
                    me.queue_draw();
                }
            });
        }
        let click = gtk4::GestureClick::new();
        {
            let me = me.downgrade();
            click.connect_released(move |_, _, x, _| {
                let Some(me) = me.upgrade() else { return };
                let pick = me.imp().on_pick.borrow().clone();
                if let (Some(n), Some(pick)) = (me.under(x), pick) {
                    pick(n);
                }
            });
        }
        me.add_controller(click);
        let motion = gtk4::EventControllerMotion::new();
        {
            let me = me.downgrade();
            motion.connect_motion(move |_, x, _| {
                let Some(me) = me.upgrade() else { return };
                let n = me.under(x);
                if me.imp().hover.replace(n) != n {
                    let name = n.and_then(|n| me.imp().items.borrow().get(n).map(|i| i.name()));
                    me.set_tooltip_text(name.as_deref());
                    me.queue_draw();
                }
            });
        }
        {
            let me = me.downgrade();
            motion.connect_leave(move |_| {
                if let Some(me) = me.upgrade() {
                    me.imp().hover.set(None);
                    me.queue_draw();
                }
            });
        }
        me.add_controller(motion);
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
        {
            let me = me.downgrade();
            scroll.connect_scroll(move |c, dx, dy| {
                if let Some(me) = me.upgrade() {
                    let k = if c.unit() == gdk::ScrollUnit::Surface { 1.0 } else { STEP as f64 * 2.0 };
                    let most = me.imp().items.borrow().len().saturating_sub(1) as f32 * STEP;
                    me.go((me.imp().to.get() + ((dx + dy) * k) as f32).clamp(0.0, most));
                }
                glib::Propagation::Stop
            });
        }
        me.add_controller(scroll);
        me
    }

    pub fn set(&self, items: Vec<Item>, now: usize) {
        let i = self.imp();
        *i.items.borrow_mut() = items;
        i.now.set(now);
        i.at.set(now as f32 * STEP);
        i.to.set(now as f32 * STEP);
        self.queue_draw();
    }

    pub fn set_now(&self, now: usize) {
        self.imp().now.set(now);
        self.go(now as f32 * STEP);
        self.queue_draw();
    }

    fn go(&self, to: f32) {
        let i = self.imp();
        i.to.set(to);
        if !self.is_mapped() {
            i.at.set(to);
            return;
        }
        if i.ticking.replace(true) {
            return;
        }
        self.add_tick_callback(|me, _| {
            let i = me.imp();
            let left = i.to.get() - i.at.get();
            me.queue_draw();
            if left.abs() < 0.5 {
                i.at.set(i.to.get());
                i.ticking.set(false);
                return glib::ControlFlow::Break;
            }
            i.at.set(i.at.get() + left * 0.24);
            glib::ControlFlow::Continue
        });
    }

    fn under(&self, x: f64) -> Option<usize> {
        let i = self.imp();
        let n = ((x as f32 - self.width() as f32 / 2.0 + i.at.get()) / STEP).round();
        (n >= 0.0 && (n as usize) < i.items.borrow().len()).then_some(n as usize)
    }

    fn paint(&self, snapshot: &gtk4::Snapshot) {
        let i = self.imp();
        let Some(thumbs) = i.thumbs.borrow().clone() else { return };
        thumbs.start_over();
        let items = i.items.borrow();
        let (middle, y) = (self.width() as f32 / 2.0, HEIGHT as f32 / 2.0);
        let ink = self.color();
        let half = (middle / STEP).ceil() as i64 + 1;
        let around = (i.at.get() / STEP).round() as i64;
        for n in (around - half).max(0)..(around + half + 1).min(items.len() as i64) {
            let n = n as usize;
            let x = middle + n as f32 * STEP - i.at.get();
            let now = n == i.now.get();
            let side = if now { SIDE + 6.0 } else { SIDE };
            let area = graphene::Rect::new(x - side / 2.0, y - side / 2.0, side, side);
            let shape = gsk::RoundedRect::from_rect(area, 5.0);
            snapshot.push_rounded_clip(&shape);
            snapshot.append_color(&gdk::RGBA::new(ink.red(), ink.green(), ink.blue(), 0.08), &area);
            if let Some(t) = thumbs.get(&items[n].path) {
                let k = side / t.width().min(t.height()).max(1) as f32;
                let (w, h) = (t.width() as f32 * k, t.height() as f32 * k);
                snapshot.append_scaled_texture(&t, gsk::ScalingFilter::Trilinear, &graphene::Rect::new(x - w / 2.0, y - h / 2.0, w, h));
            }
            if !now && i.hover.get() != Some(n) {
                snapshot.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, 0.22), &area);
            }
            if items[n].kind == Kind::Video {
                if let Ok(p) = gsk::Path::parse("M-4 -6 L6 0 L-4 6 Z") {
                    snapshot.save();
                    snapshot.translate(&graphene::Point::new(x, y));
                    snapshot.append_fill(&p, gsk::FillRule::Winding, &gdk::RGBA::WHITE);
                    snapshot.restore();
                }
            }
            snapshot.pop();
            if now {
                snapshot.append_border(&shape, &[2.5; 4], &[look::accent(); 4]);
            }
        }
    }
}
