//! What is drawn on top of the picture: lines, arrows, words, numbers and covered parts. Each thing is
//! kept apart until it is saved, so it can be moved, changed or taken away.

use super::pixels::Pixels;
use super::shape::Area;
use gtk4::cairo::{self, Context, Matrix};
use gtk4::pango;
use std::cell::RefCell;
use std::collections::HashMap;

type Point = (f64, f64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Select,
    Pen,
    Marker,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Text,
    Number,
    Mosaic,
    Blur,
    Eraser,
}

impl Tool {
    pub const ALL: [(Tool, &'static str, &'static str); 12] = [
        (Tool::Select, "pointer", "Mover"),
        (Tool::Pen, "pen", "Lápiz"),
        (Tool::Marker, "marker", "Marcador"),
        (Tool::Eraser, "eraser", "Borrador"),
        (Tool::Line, "line", "Línea"),
        (Tool::Arrow, "arrow", "Flecha"),
        (Tool::Rect, "rect", "Rectángulo"),
        (Tool::Ellipse, "ellipse", "Elipse"),
        (Tool::Text, "text", "Texto"),
        (Tool::Number, "number", "Número"),
        (Tool::Mosaic, "mosaic", "Pixelar"),
        (Tool::Blur, "drop", "Difuminar"),
    ];
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Pen(Vec<Point>),
    Marker(Vec<Point>),
    Line(Point, Point),
    Arrow(Point, Point),
    Rect(Point, Point),
    Ellipse(Point, Point),
    Mosaic(Point, Point),
    Blur(Point, Point),
    Text(Point, String),
    Number(Point, u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub color: [f64; 3],
    pub width: f64,
    /// Inside of the closed shapes, and behind the words.
    pub fill: Option<[f64; 3]>,
    pub shadow: bool,
    /// Height of the letters.
    pub letters: f64,
    pub bold: bool,
    /// Size of the squares, or of the blur.
    pub cover: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub id: u64,
    pub kind: Kind,
    pub style: Style,
    /// From how it was drawn to the picture: it stays upright as seen when it was made.
    pub place: [f64; 6],
}

fn far((ax, ay): Point, (bx, by): Point) -> f64 {
    (ax - bx).hypot(ay - by)
}

fn from_line(p: Point, a: Point, b: Point) -> f64 {
    let l = far(a, b).powi(2);
    if l < 1e-9 {
        return far(p, a);
    }
    let k = (((p.0 - a.0) * (b.0 - a.0) + (p.1 - a.1) * (b.1 - a.1)) / l).clamp(0.0, 1.0);
    far(p, (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k))
}

impl Mark {
    pub fn matrix(&self) -> Matrix {
        let [a, b, c, d, e, f] = self.place;
        Matrix::new(a, b, c, d, e, f)
    }

    pub fn set_matrix(&mut self, m: Matrix) {
        self.place = [m.xx(), m.yx(), m.xy(), m.yy(), m.x0(), m.y0()];
    }

    /// The two points that give it its size, for the shapes that have them.
    pub fn ends(&self) -> Option<(Point, Point)> {
        match &self.kind {
            Kind::Line(a, b) | Kind::Arrow(a, b) | Kind::Rect(a, b) | Kind::Ellipse(a, b) | Kind::Mosaic(a, b) | Kind::Blur(a, b) => Some((*a, *b)),
            _ => None,
        }
    }

    pub fn set_ends(&mut self, a: Point, b: Point) {
        match &mut self.kind {
            Kind::Line(p, q) | Kind::Arrow(p, q) | Kind::Rect(p, q) | Kind::Ellipse(p, q) | Kind::Mosaic(p, q) | Kind::Blur(p, q) => (*p, *q) = (a, b),
            _ => {}
        }
    }

    pub fn covers(&self) -> bool {
        matches!(self.kind, Kind::Mosaic(..) | Kind::Blur(..))
    }

    pub fn move_by(&mut self, dx: f64, dy: f64) {
        let go = |p: &mut Point| *p = (p.0 + dx, p.1 + dy);
        match &mut self.kind {
            Kind::Pen(v) | Kind::Marker(v) => v.iter_mut().for_each(go),
            Kind::Line(a, b) | Kind::Arrow(a, b) | Kind::Rect(a, b) | Kind::Ellipse(a, b) | Kind::Mosaic(a, b) | Kind::Blur(a, b) => {
                go(a);
                go(b);
            }
            Kind::Text(p, _) | Kind::Number(p, _) => go(p),
        }
    }

    /// Where it is, as it was drawn.
    pub fn area(&self) -> Area {
        let s = &self.style;
        match &self.kind {
            Kind::Pen(v) | Kind::Marker(v) => {
                let (mut a, mut b) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
                for p in v {
                    a = (a.0.min(p.0), a.1.min(p.1));
                    b = (b.0.max(p.0), b.1.max(p.1));
                }
                let wide = if matches!(self.kind, Kind::Marker(_)) { MARKER } else { 1.0 };
                if v.is_empty() { Area::default() } else { Area::between(a, b).grown(s.width * wide / 2.0) }
            }
            Kind::Line(a, b) | Kind::Rect(a, b) | Kind::Ellipse(a, b) => Area::between(*a, *b).grown(s.width / 2.0),
            Kind::Arrow(a, b) => Area::between(*a, *b).grown(s.width * 2.4),
            Kind::Mosaic(a, b) | Kind::Blur(a, b) => Area::between(*a, *b),
            Kind::Text(p, t) => {
                let (w, h) = text_size(t, s);
                Area { x: p.0, y: p.1, w: w.max(s.letters * 0.5), h }.grown(s.letters * 0.15)
            }
            Kind::Number(p, _) => Area::around(*p, s.letters * 1.7, s.letters * 1.7),
        }
    }

    /// Whether a point, as it was drawn, touches it.
    pub fn touched(&self, p: Point, reach: f64) -> bool {
        let near = self.style.width / 2.0 + reach;
        match &self.kind {
            Kind::Pen(v) | Kind::Marker(v) => {
                let near = if matches!(self.kind, Kind::Marker(_)) { self.style.width * MARKER / 2.0 + reach } else { near };
                v.len() == 1 && far(p, v[0]) <= near || v.windows(2).any(|w| from_line(p, w[0], w[1]) <= near)
            }
            Kind::Line(a, b) | Kind::Arrow(a, b) => from_line(p, *a, *b) <= near + self.style.width,
            Kind::Rect(a, b) if self.style.fill.is_none() => {
                let c = Area::between(*a, *b).corners();
                (0..4).any(|i| from_line(p, c[i], c[(i + 1) % 4]) <= near)
            }
            Kind::Ellipse(a, b) if self.style.fill.is_none() => {
                let area = Area::between(*a, *b);
                let (c, rx, ry) = (area.center(), (area.w / 2.0).max(1.0), (area.h / 2.0).max(1.0));
                let k = ((p.0 - c.0) / rx).hypot((p.1 - c.1) / ry);
                (k - 1.0).abs() * rx.min(ry) <= near
            }
            _ => self.area().grown(reach).has(p),
        }
    }

    /// Something that would not be seen.
    pub fn is_nothing(&self) -> bool {
        match &self.kind {
            Kind::Text(_, t) => t.trim().is_empty(),
            Kind::Pen(v) | Kind::Marker(v) => v.is_empty(),
            Kind::Number(..) => false,
            _ => self.ends().is_some_and(|(a, b)| far(a, b) < 2.0),
        }
    }
}

/// The marker is this much wider than the pencil.
const MARKER: f64 = 3.2;

fn letters(cr: &Context, text: &str, s: &Style) -> pango::Layout {
    let l = pangocairo::functions::create_layout(cr);
    let mut font = pango::FontDescription::from_string(FAMILY.get().map_or("Sans", String::as_str));
    font.set_absolute_size(s.letters.max(1.0) * pango::SCALE as f64);
    font.set_weight(if s.bold { pango::Weight::Bold } else { pango::Weight::Normal });
    l.set_font_description(Some(&font));
    l.set_text(text);
    l
}

/// The letters of the system. Asked once, at the start: the picture is saved from another thread.
pub static FAMILY: std::sync::OnceLock<String> = std::sync::OnceLock::new();

thread_local! {
    static RULER: Option<Context> = cairo::ImageSurface::create(cairo::Format::A8, 1, 1).ok().and_then(|s| Context::new(&s).ok());
}

fn text_size(text: &str, s: &Style) -> (f64, f64) {
    RULER.with(|cr| {
        let Some(cr) = cr else { return (0.0, 0.0) };
        let (w, h) = letters(cr, text, s).size();
        (w as f64 / pango::SCALE as f64, h as f64 / pango::SCALE as f64)
    })
}

/// Where the cursor goes: x, y and height, from the corner of the text.
pub fn caret(text: &str, at: usize, s: &Style) -> (f64, f64, f64) {
    RULER.with(|cr| {
        let Some(cr) = cr else { return (0.0, 0.0, s.letters) };
        let r = letters(cr, text, s).index_to_pos(at as i32);
        let k = pango::SCALE as f64;
        (r.x() as f64 / k, r.y() as f64 / k, r.height() as f64 / k)
    })
}

/// The covered parts already made: they do not change while other things are drawn.
#[derive(Default)]
pub struct Covers(RefCell<HashMap<u64, (Mark, u64, cairo::ImageSurface)>>);

impl Covers {
    fn get(&self, mark: &Mark, under: &Pixels, turn: u64, detail: f64) -> Option<cairo::ImageSurface> {
        if let Some((m, t, s)) = self.0.borrow().get(&mark.id) {
            if m == mark && *t == turn {
                return Some(s.clone());
            }
        }
        let s = cover(mark, under, detail)?;
        self.0.borrow_mut().insert(mark.id, (mark.clone(), turn, s.clone()));
        Some(s)
    }

    pub fn forget(&self, keep: &[Mark]) {
        self.0.borrow_mut().retain(|id, _| keep.iter().any(|m| m.id == *id));
    }
}

/// A tiny copy of what is under it. `detail` is how many pixels of `under` there are for each one of the
/// real picture.
fn cover(mark: &Mark, under: &Pixels, detail: f64) -> Option<cairo::ImageSurface> {
    let area = mark.area();
    let blur = matches!(mark.kind, Kind::Blur(..));
    let cell = mark.style.cover.max(2.0) / if blur { 3.0 } else { 1.0 };
    let (w, h) = ((area.w / cell).ceil().clamp(1.0, 3000.0) as usize, (area.h / cell).ceil().clamp(1.0, 3000.0) as usize);
    let m = mark.matrix();
    let mut small = Pixels::new(w, h);
    // Every pixel under it, or a regular pattern could be read between the ones that were skipped
    let tries = ((cell * detail).ceil() as usize).clamp(3, 16);
    super::pixels::rows(&mut small.data, w * 4, |y, line| {
        for (x, to) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut sum = [0u32; 4];
            for i in 0..tries * tries {
                let part = |n: usize| (n as f64 + 0.5) / tries as f64;
                let p = m.transform_point(area.x + (x as f64 + part(i % tries)) * cell, area.y + (y as f64 + part(i / tries)) * cell);
                for (s, v) in sum.iter_mut().zip(under.near(p.0 * detail, p.1 * detail)) {
                    *s += v as u32;
                }
            }
            *to = sum.map(|v| (v / (tries * tries) as u32) as u8);
        }
    });
    if blur {
        for _ in 0..2 {
            small = averaged(&small);
        }
    }
    super::shape::surface(&small)
}

fn averaged(p: &Pixels) -> Pixels {
    let mut out = p.clone();
    super::pixels::rows(&mut out.data, p.w * 4, |y, line| {
        for (x, to) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut sum = [0u32; 4];
            for dy in -2..=2 {
                for dx in -2..=2 {
                    for (s, v) in sum.iter_mut().zip(p.near(x as f64 + dx as f64, y as f64 + dy as f64)) {
                        *s += v as u32;
                    }
                }
            }
            *to = sum.map(|v| (v / 25) as u8);
        }
    });
    out
}

fn set_color(cr: &Context, c: [f64; 3], alpha: f64) {
    cr.set_source_rgba(c[0], c[1], c[2], alpha);
}

/// Black or white, whichever is seen better on a color.
pub fn over(c: [f64; 3]) -> [f64; 3] {
    if 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2] > 0.6 { [0.08; 3] } else { [1.0; 3] }
}

fn through(cr: &Context, points: &[Point]) {
    let Some(first) = points.first() else { return };
    cr.move_to(first.0, first.1);
    if points.len() == 1 {
        cr.line_to(first.0 + 0.01, first.1);
        return;
    }
    // Curves between the middles: the hand does not go in straight lines
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let middle = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let from = cr.current_point().unwrap_or(a);
        let mix = |p: f64, q: f64| p + (q - p) * 2.0 / 3.0;
        cr.curve_to(mix(from.0, a.0), mix(from.1, a.1), mix(middle.0, a.0), mix(middle.1, a.1), middle.0, middle.1);
    }
    let last = points[points.len() - 1];
    cr.line_to(last.0, last.1);
}

/// Draws all of them, in order. `cr` measures in pixels of the picture.
pub fn draw(cr: &Context, marks: &[Mark], covers: &Covers, under: (&Pixels, u64, f64)) {
    for mark in marks {
        let _ = cr.save();
        cr.transform(mark.matrix());
        if mark.covers() {
            if let Some(s) = covers.get(mark, under.0, under.1, under.2) {
                let a = mark.area();
                cr.rectangle(a.x, a.y, a.w, a.h);
                cr.clip();
                cr.translate(a.x, a.y);
                let cell = mark.style.cover.max(2.0) / if matches!(mark.kind, Kind::Blur(..)) { 3.0 } else { 1.0 };
                cr.scale(cell, cell);
                let _ = cr.set_source_surface(&s, 0.0, 0.0);
                let smooth = matches!(mark.kind, Kind::Blur(..));
                cr.source().set_filter(if smooth { cairo::Filter::Bilinear } else { cairo::Filter::Nearest });
                cr.source().set_extend(cairo::Extend::Pad);
                let _ = cr.paint();
            }
        } else {
            if mark.style.shadow && !matches!(mark.kind, Kind::Marker(_)) {
                // A few soft copies instead of a real blur
                let step = (mark.style.width.max(mark.style.letters * 0.08) * 0.22).max(0.6);
                for (n, alpha) in [(3.0, 0.07), (2.0, 0.10), (1.0, 0.16)] {
                    let _ = cr.save();
                    cr.translate(step * 0.6, step * 1.4);
                    one(cr, mark, Some((alpha, step * n)));
                    let _ = cr.restore();
                }
            }
            one(cr, mark, None);
        }
        let _ = cr.restore();
    }
}

/// `shadow` is how dark and how much wider.
fn one(cr: &Context, mark: &Mark, shadow: Option<(f64, f64)>) {
    let s = &mark.style;
    let ink = |cr: &Context, c: [f64; 3]| match shadow {
        Some((alpha, _)) => cr.set_source_rgba(0.0, 0.0, 0.0, alpha),
        None => set_color(cr, c, 1.0),
    };
    let more = shadow.map_or(0.0, |s| s.1);
    cr.set_line_width(s.width + more);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    match &mark.kind {
        Kind::Pen(v) => {
            through(cr, v);
            ink(cr, s.color);
            let _ = cr.stroke();
        }
        Kind::Marker(v) => {
            through(cr, v);
            cr.set_line_width(s.width * MARKER);
            // Like ink on paper: what is dark below stays dark
            cr.set_operator(cairo::Operator::Multiply);
            set_color(cr, s.color.map(|c| 0.25 + c * 0.75), 0.75);
            let _ = cr.stroke();
        }
        Kind::Line(a, b) => {
            cr.move_to(a.0, a.1);
            cr.line_to(b.0, b.1);
            ink(cr, s.color);
            let _ = cr.stroke();
        }
        Kind::Arrow(a, b) => {
            let long = far(*a, *b).max(0.01);
            let (ux, uy) = ((b.0 - a.0) / long, (b.1 - a.1) / long);
            let head = (s.width * 5.0).min(long);
            let base = (b.0 - ux * head * 0.8, b.1 - uy * head * 0.8);
            ink(cr, s.color);
            cr.move_to(a.0, a.1);
            cr.line_to(base.0, base.1);
            let _ = cr.stroke();
            cr.set_line_width(s.width * 0.5 + more);
            let side = head * 0.46;
            let foot = (b.0 - ux * head, b.1 - uy * head);
            cr.move_to(b.0, b.1);
            cr.line_to(foot.0 - uy * side, foot.1 + ux * side);
            cr.line_to(base.0, base.1);
            cr.line_to(foot.0 + uy * side, foot.1 - ux * side);
            cr.close_path();
            let _ = cr.fill_preserve();
            let _ = cr.stroke();
        }
        Kind::Rect(a, b) | Kind::Ellipse(a, b) => {
            let r = Area::between(*a, *b);
            if matches!(mark.kind, Kind::Rect(..)) {
                cr.rectangle(r.x, r.y, r.w, r.h);
            } else {
                let _ = cr.save();
                let c = r.center();
                cr.translate(c.0, c.1);
                cr.scale((r.w / 2.0).max(0.01), (r.h / 2.0).max(0.01));
                cr.new_sub_path();
                cr.arc(0.0, 0.0, 1.0, 0.0, std::f64::consts::TAU);
                cr.close_path();
                let _ = cr.restore();
            }
            if let Some(f) = s.fill {
                ink(cr, f);
                let _ = cr.fill_preserve();
            }
            ink(cr, s.color);
            let _ = cr.stroke();
        }
        Kind::Text(p, t) => {
            if let Some(f) = s.fill {
                let r = mark.area().grown(s.letters * 0.1 + more / 2.0);
                rounded(cr, r, s.letters * 0.25);
                ink(cr, f);
                let _ = cr.fill();
                if shadow.is_some() {
                    return;
                }
            }
            cr.move_to(p.0, p.1);
            ink(cr, s.color);
            let l = letters(cr, t, s);
            if more > 0.0 {
                pangocairo::functions::layout_path(cr, &l);
                cr.set_line_width(more);
                let _ = cr.stroke();
            } else {
                pangocairo::functions::show_layout(cr, &l);
            }
        }
        Kind::Number(p, n) => {
            cr.new_sub_path();
            cr.arc(p.0, p.1, s.letters * 0.8 + more / 2.0, 0.0, std::f64::consts::TAU);
            ink(cr, s.color);
            let _ = cr.fill();
            if shadow.is_none() {
                let l = letters(cr, &n.to_string(), &Style { bold: true, ..*s });
                let (w, h) = l.size();
                let k = pango::SCALE as f64 * 2.0;
                cr.move_to(p.0 - w as f64 / k, p.1 - h as f64 / k);
                set_color(cr, over(s.color), 1.0);
                pangocairo::functions::show_layout(cr, &l);
            }
        }
        Kind::Mosaic(..) | Kind::Blur(..) => {}
    }
}

fn rounded(cr: &Context, r: Area, radius: f64) {
    use std::f64::consts::FRAC_PI_2;
    let k = radius.min(r.w / 2.0).min(r.h / 2.0);
    cr.new_sub_path();
    for (i, (x, y)) in [(r.x + r.w - k, r.y + k), (r.x + r.w - k, r.y + r.h - k), (r.x + k, r.y + r.h - k), (r.x + k, r.y + k)].into_iter().enumerate() {
        let from = (i as f64 - 1.0) * FRAC_PI_2;
        cr.arc(x, y, k, from, from + FRAC_PI_2);
    }
    cr.close_path();
}

/// The picture with everything drawn on it.
pub fn stamped(p: Pixels, marks: &[Mark], to_result: Matrix, under: &Pixels) -> Pixels {
    if marks.is_empty() {
        return p;
    }
    super::shape::painted(p.w, p.h, |cr| {
        if let Some(s) = super::shape::surface(&p) {
            let _ = cr.set_source_surface(&s, 0.0, 0.0);
            let _ = cr.paint();
        }
        cr.transform(to_result);
        draw(cr, marks, &Covers::default(), (under, 0, 1.0));
    })
    .unwrap_or(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STYLE: Style = Style { color: [1.0, 0.0, 0.0], width: 4.0, fill: None, shadow: false, letters: 20.0, bold: false, cover: 10.0 };

    fn mark(kind: Kind) -> Mark {
        Mark { id: 1, kind, style: STYLE, place: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] }
    }

    #[test]
    fn what_the_pointer_touches() {
        let r = mark(Kind::Rect((10.0, 10.0), (50.0, 40.0)));
        assert!(r.touched((10.0, 25.0), 1.0) && !r.touched((30.0, 25.0), 1.0));
        let full = Mark { style: Style { fill: Some([0.0; 3]), ..STYLE }, ..r };
        assert!(full.touched((30.0, 25.0), 1.0));
        let e = mark(Kind::Ellipse((0.0, 0.0), (100.0, 60.0)));
        assert!(e.touched((100.0, 30.0), 1.0) && !e.touched((50.0, 30.0), 1.0) && !e.touched((3.0, 3.0), 1.0));
        let p = mark(Kind::Pen(vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]));
        assert!(p.touched((10.0, 6.0), 0.5) && !p.touched((3.0, 7.0), 0.5));
        assert!(mark(Kind::Line((5.0, 5.0), (5.5, 5.0))).is_nothing());
    }

    #[test]
    fn covered_parts_cannot_be_read() {
        let mut p = Pixels::new(100, 100);
        for (i, px) in p.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let v = if (i % 100 + i / 100) % 2 == 0 { 255 } else { 0 };
            *px = [v, v, v, 255];
        }
        for kind in [Kind::Mosaic((20.0, 20.0), (80.0, 80.0)), Kind::Blur((20.0, 20.0), (80.0, 80.0))] {
            let out = stamped(p.clone(), &[mark(kind)], Matrix::identity(), &p);
            assert_eq!(out.at(10, 10), p.at(10, 10));
            for (x, y) in [(30, 30), (31, 30), (55, 62)] {
                assert!((90..170).contains(&out.at(x, y)[0]), "{:?}", out.at(x, y));
            }
        }
    }

    #[test]
    fn a_line_leaves_its_color() {
        let white = Pixels { w: 60, h: 40, data: vec![255; 60 * 40 * 4] };
        let out = stamped(white.clone(), &[mark(Kind::Line((5.0, 20.0), (55.0, 20.0)))], Matrix::identity(), &white);
        assert_eq!((out.at(30, 20), out.at(30, 30)), ([255, 0, 0, 255], [255; 4]));
        let mut m = mark(Kind::Number((30.0, 20.0), 3));
        m.move_by(5.0, 0.0);
        assert_eq!(m.area().center(), (35.0, 20.0));
    }
}
