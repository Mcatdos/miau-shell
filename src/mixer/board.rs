//! The board of the mixer: columns of cards, and the cables between their ports, that are pulled from one to
//! another. It knows nothing of sound: who opens it says what each cable means.

use super::graph::{Cable, Node};
use crate::ui;
use gtk4::prelude::*;
use gtk4::{cairo, gdk, graphene};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How close the pointer has to be to a port to take it, and to let a cable go into it.
const TAKE: f64 = 17.0;
const LET_GO: f64 = 46.0;
/// And to a cable, to click on it.
const TOUCH: f64 = 9.0;

pub type Color = (f64, f64, f64);
type Point = (f64, f64);

pub struct Drawn {
    pub cable: Cable,
    pub color: Color,
    /// Something can sound through it now.
    pub live: bool,
}

struct Port {
    node: Node,
    /// A cable ends here, instead of beginning.
    input: bool,
    dot: gtk4::Box,
}

struct Pull {
    from: Node,
    color: Color,
    start: Point,
    now: Point,
    /// The cable that was taken from its end.
    old: Option<Cable>,
    onto: Option<Node>,
}

pub trait Hands {
    fn can_go(&self, from: &Node, to: &Node) -> bool;
    /// `old`: the one that it was before being moved.
    fn plugged(&self, from: &Node, to: &Node, old: Option<&Cable>);
    fn unplugged(&self, cable: &Cable);
    fn clicked(&self, cable: &Cable, x: f64, y: f64);
}

pub struct Board {
    pub root: gtk4::Overlay,
    area: gtk4::DrawingArea,
    pub columns: [gtk4::Box; 3],
    ports: RefCell<Vec<Port>>,
    cables: RefCell<Vec<Drawn>>,
    pull: RefCell<Option<Pull>>,
    over: Cell<Option<usize>>,
    hands: RefCell<Option<Rc<dyn Hands>>>,
}

/// The four points of the curve of a cable. It leaves and arrives level, and hangs a little.
fn curve(a: Point, b: Point) -> [Point; 4] {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    // Going back, it needs room to turn around
    let reach = if dx > 0.0 { (dx * 0.5).max(46.0) } else { 90.0 + (-dx * 0.35).min(160.0) };
    let sag = (dx.hypot(dy) * 0.07).min(28.0);
    [a, (a.0 + reach, a.1 + sag), (b.0 - reach, b.1 + sag), b]
}

fn along(c: &[Point; 4], t: f64) -> Point {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    let sum = |f: fn(&Point) -> f64| c.iter().zip(w).map(|(p, w)| f(p) * w).sum();
    (sum(|p| p.0), sum(|p| p.1))
}

/// Distance from a point to the curve, near enough.
fn distance(c: &[Point; 4], p: Point) -> f64 {
    const PARTS: usize = 28;
    let mut best = f64::MAX;
    let mut a = c[0];
    for i in 1..=PARTS {
        let b = along(c, i as f64 / PARTS as f64);
        let (vx, vy) = (b.0 - a.0, b.1 - a.1);
        let t = (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / (vx * vx + vy * vy).max(1e-9)).clamp(0.0, 1.0);
        best = best.min((p.0 - a.0 - vx * t).hypot(p.1 - a.1 - vy * t));
        a = b;
    }
    best
}

impl Board {
    pub fn new() -> Rc<Self> {
        let root = gtk4::Overlay::new();
        root.add_css_class("mix-board");
        let area = gtk4::DrawingArea::new();
        area.set_hexpand(true);
        area.set_vexpand(true);
        root.set_child(Some(&area));
        let row = ui::hbox(0);
        row.set_homogeneous(false);
        let columns = std::array::from_fn(|_| {
            let c = ui::vbox(12);
            c.set_valign(gtk4::Align::Start);
            c
        });
        for (i, c) in columns.iter().enumerate() {
            c.set_halign([gtk4::Align::Start, gtk4::Align::Center, gtk4::Align::End][i]);
            c.set_hexpand(true);
            row.append(c);
        }
        root.add_overlay(&row);
        root.set_measure_overlay(&row, true);
        let me = Rc::new(Self {
            root,
            area,
            columns,
            ports: RefCell::default(),
            cables: RefCell::default(),
            pull: RefCell::default(),
            over: Cell::new(None),
            hands: RefCell::default(),
        });
        let weak = Rc::downgrade(&me);
        me.area.set_draw_func(move |_, cr, _, _| {
            if let Some(me) = weak.upgrade() {
                me.draw(cr);
            }
        });
        me.listen();
        me
    }

    pub fn set_hands(&self, hands: Rc<dyn Hands>) {
        self.hands.replace(Some(hands));
    }

    pub fn clear(&self) {
        self.ports.borrow_mut().clear();
        self.cables.borrow_mut().clear();
        self.pull.replace(None);
        self.over.set(None);
        for c in &self.columns {
            ui::clear(c);
        }
    }

    /// A port for this node, to put beside its card.
    pub fn port(&self, node: &Node, input: bool) -> gtk4::Box {
        let dot = ui::hbox(0);
        dot.add_css_class("mix-port");
        dot.set_valign(gtk4::Align::Start);
        dot.set_tooltip_text(Some(if input { "Suelta aquí un cable" } else { "Arrastra un cable desde aquí" }));
        dot.set_cursor_from_name(Some("grab"));
        self.ports.borrow_mut().push(Port { node: node.clone(), input, dot: dot.clone() });
        dot
    }

    pub fn set_cables(&self, cables: Vec<Drawn>) {
        self.cables.replace(cables);
        self.redraw();
    }

    /// The same cables, with other volumes.
    pub fn refresh_legs(&self, new: &[Cable]) {
        for d in self.cables.borrow_mut().iter_mut() {
            if let Some(c) = new.iter().find(|c| c.from == d.cable.from && c.to == d.cable.to) {
                d.cable.leg.clone_from(&c.leg);
            }
        }
        self.redraw();
    }

    /// The cards may be about to change their size.
    pub fn redraw(&self) {
        self.area.queue_draw();
    }

    pub fn is_pulling(&self) -> bool {
        self.pull.borrow().is_some()
    }

    fn center(&self, dot: &gtk4::Box) -> Option<Point> {
        let middle = graphene::Point::new(dot.width() as f32 / 2.0, dot.height() as f32 / 2.0);
        dot.compute_point(&self.area, &middle).map(|p| (p.x() as f64, p.y() as f64))
    }

    fn place(&self, node: &Node, input: bool) -> Option<Point> {
        self.center(&self.ports.borrow().iter().find(|p| p.node == *node && p.input == input)?.dot)
    }

    fn port_near(&self, at: Point, reach: f64, fits: impl Fn(&Port) -> bool) -> Option<(Node, bool, Point)> {
        let ports = self.ports.borrow();
        let near = ports.iter().filter(|p| fits(p)).filter_map(|p| {
            let c = self.center(&p.dot)?;
            Some(((c.0 - at.0).hypot(c.1 - at.1), p, c))
        });
        near.filter(|n| n.0 <= reach).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, p, c)| (p.node.clone(), p.input, c))
    }

    fn cable_at(&self, at: Point) -> Option<usize> {
        // On a card, the card is what is touched
        let mut under = self.root.pick(at.0, at.1, gtk4::PickFlags::DEFAULT);
        while let Some(w) = under {
            if w.has_css_class("mix-node") {
                return None;
            }
            under = w.parent();
        }
        let cables = self.cables.borrow();
        let near = cables.iter().enumerate().filter_map(|(i, d)| {
            let c = curve(self.place(&d.cable.from, false)?, self.place(&d.cable.to, true)?);
            Some((distance(&c, at), i))
        });
        near.filter(|n| n.0 <= TOUCH).min_by(|a, b| a.0.total_cmp(&b.0)).map(|n| n.1)
    }

    fn listen(self: &Rc<Self>) {
        let drag = gtk4::GestureDrag::new();
        drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        drag.connect_drag_begin(move |g, x, y| {
            if !me.upgrade().is_some_and(|me| me.take((x, y))) {
                g.set_state(gtk4::EventSequenceState::Denied);
                return;
            }
            g.set_state(gtk4::EventSequenceState::Claimed);
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_update(move |g, dx, dy| {
            if let (Some(me), Some((x, y))) = (me.upgrade(), g.start_point()) {
                me.move_to((x + dx, y + dy));
            }
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_end(move |_, dx, dy| {
            if let Some(me) = me.upgrade() {
                me.let_go(dx.hypot(dy) > 4.0);
            }
        });
        self.root.add_controller(drag);

        let click = gtk4::GestureClick::new();
        click.set_button(0);
        let me = Rc::downgrade(self);
        click.connect_released(move |_, _, x, y| {
            let Some(me) = me.upgrade().filter(|me| !me.is_pulling()) else { return };
            let cable = me.cable_at((x, y)).and_then(|i| Some(me.cables.borrow().get(i)?.cable.clone()));
            let hands = me.hands.borrow().clone();
            if let (Some(cable), Some(hands)) = (cable, hands) {
                hands.clicked(&cable, x, y);
            }
        });
        self.root.add_controller(click);

        let pointer = gtk4::EventControllerMotion::new();
        let me = Rc::downgrade(self);
        pointer.connect_motion(move |_, x, y| {
            if let Some(me) = me.upgrade().filter(|me| !me.is_pulling()) {
                me.point_at(me.cable_at((x, y)));
            }
        });
        let me = Rc::downgrade(self);
        pointer.connect_leave(move |_| {
            if let Some(me) = me.upgrade() {
                me.point_at(None);
            }
        });
        self.root.add_controller(pointer);
    }

    fn point_at(&self, cable: Option<usize>) {
        if self.over.replace(cable) != cable {
            self.root.set_cursor_from_name(cable.map(|_| "pointer"));
            self.redraw();
        }
    }

    /// Takes the end of a cable, or a new one, from the port under the pointer.
    fn take(&self, at: Point) -> bool {
        let Some((node, input, center)) = self.port_near(at, TAKE, |_| true) else { return false };
        let pull = if input {
            // The last one that was plugged is the one on top
            let cables = self.cables.borrow();
            let Some(d) = cables.iter().rev().find(|d| d.cable.to == node) else { return false };
            let Some(start) = self.place(&d.cable.from, false) else { return false };
            Pull { from: d.cable.from.clone(), color: d.color, start, now: at, old: Some(d.cable.clone()), onto: None }
        } else {
            Pull { from: node, color: accent(&self.area), start: center, now: at, old: None, onto: None }
        };
        let hands = self.hands.borrow().clone();
        for p in self.ports.borrow().iter().filter(|p| p.input) {
            let back = pull.old.as_ref().is_some_and(|c| c.to == p.node);
            if back || hands.as_ref().is_some_and(|h| h.can_go(&pull.from, &p.node)) {
                p.dot.add_css_class("mix-port-open");
            }
        }
        self.pull.replace(Some(pull));
        self.point_at(None);
        self.redraw();
        true
    }

    fn move_to(&self, at: Point) {
        let onto = self.port_near(at, LET_GO, |p| p.input && p.dot.has_css_class("mix-port-open"));
        if let Some(pull) = &mut *self.pull.borrow_mut() {
            // It jumps into the port when it is close
            pull.now = onto.as_ref().map_or(at, |o| o.2);
            pull.onto = onto.map(|o| o.0);
        }
        self.redraw();
    }

    fn let_go(&self, moved: bool) {
        for p in self.ports.borrow().iter() {
            p.dot.remove_css_class("mix-port-open");
        }
        let Some(pull) = self.pull.take() else { return };
        self.redraw();
        let Some(hands) = self.hands.borrow().clone().filter(|_| moved) else { return };
        match (&pull.onto, &pull.old) {
            (Some(to), Some(old)) if *to == old.to => {}
            (Some(to), old) => hands.plugged(&pull.from, to, old.as_ref()),
            (None, Some(old)) => hands.unplugged(old),
            (None, None) => {}
        }
    }

    fn draw(&self, cr: &cairo::Context) {
        let cables = self.cables.borrow();
        let pull = self.pull.borrow();
        let over = self.over.get();
        // The one under the pointer, on top of the others
        let order = (0..cables.len()).filter(|i| Some(*i) != over).chain(over.filter(|i| *i < cables.len()));
        for i in order {
            let d = &cables[i];
            if pull.as_ref().is_some_and(|p| p.old.as_ref() == Some(&d.cable)) {
                continue;
            }
            let (Some(a), Some(b)) = (self.place(&d.cable.from, false), self.place(&d.cable.to, true)) else { continue };
            let (volume, muted) = d.cable.leg.as_ref().map_or((1.0, false), |(_, l)| (l.volume as f64 / 100.0, l.muted));
            let alpha = match (d.live, d.cable.follows) {
                (false, _) => 0.30,
                (_, true) => 0.62,
                _ => 1.0,
            };
            let width = 2.4 + 2.6 * volume.min(1.5) + if Some(i) == over { 2.0 } else { 0.0 };
            let color = if muted || volume == 0.0 { (0.5, 0.5, 0.55) } else { d.color };
            cable(cr, &curve(a, b), color, if Some(i) == over { 1.0 } else { alpha }, width, muted || d.cable.follows);
        }
        if let Some(p) = &*pull {
            cable(cr, &curve(p.start, p.now), p.color, 1.0, 5.0, false);
        }
    }
}

fn cable(cr: &cairo::Context, c: &[Point; 4], color: Color, alpha: f64, width: f64, dashed: bool) {
    let path = |dy: f64| {
        cr.new_path();
        cr.move_to(c[0].0, c[0].1 + dy);
        cr.curve_to(c[1].0, c[1].1 + dy, c[2].0, c[2].1 + dy, c[3].0, c[3].1 + dy);
    };
    cr.set_line_cap(cairo::LineCap::Round);
    // Its shadow, the cable and the light on it
    path(3.0);
    cr.set_line_width(width + 2.0);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.26 * alpha);
    let _ = cr.stroke();
    if dashed {
        cr.set_dash(&[width * 2.2, width * 2.0], 0.0);
    }
    path(0.0);
    cr.set_line_width(width);
    cr.set_source_rgba(color.0, color.1, color.2, alpha);
    let _ = cr.stroke();
    path(-width * 0.22);
    cr.set_line_width((width * 0.28).max(0.8));
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.38 * alpha);
    let _ = cr.stroke();
    cr.set_dash(&[], 0.0);
    // The plugs
    for (x, y) in [c[0], c[3]] {
        cr.new_path();
        cr.arc(x, y, 5.0, 0.0, std::f64::consts::TAU);
        cr.set_source_rgba(color.0, color.1, color.2, alpha.max(0.5));
        let _ = cr.fill();
    }
}

fn accent(of: &impl IsA<gtk4::Widget>) -> Color {
    // The color of the text of the area is the one of the accent
    let c: gdk::RGBA = of.color();
    (c.red() as f64, c.green() as f64, c.blue() as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cable_goes_from_end_to_end() {
        let c = curve((10.0, 20.0), (300.0, 200.0));
        assert_eq!((along(&c, 0.0), along(&c, 1.0)), ((10.0, 20.0), (300.0, 200.0)));
        assert!(distance(&c, along(&c, 0.37)) < 0.7 && distance(&c, (10.0, 200.0)) > 40.0);
        // Backwards it goes around
        let back = curve((300.0, 20.0), (10.0, 20.0));
        assert!(back[1].0 > 300.0 && back[2].0 < 10.0);
    }
}
