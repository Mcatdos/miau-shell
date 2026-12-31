//! A picture in memory, and the few things that are drawn on it. Everything is given in points: `scale` says how
//! many pixels each one has.

use ab_glyph::{point, Font, FontVec, Point, ScaleFont};
use ab_glyph::{Glyph, PxScale};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Color(pub u32, pub f32);

pub const WHITE: Color = Color(0xffffff, 1.0);

impl Color {
    pub const fn fade(self, a: f32) -> Self {
        Self(self.0, self.1 * a)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

pub struct Fonts {
    pub plain: FontVec,
    pub bold: FontVec,
}

impl Fonts {
    /// The ones that the system uses.
    pub fn load() -> Option<Self> {
        let one = |what: &str| {
            let said = crate::system::said("fc-match", &["-f", "%{file}\n%{index}", what])?;
            let (file, index) = said.split_once('\n')?;
            // The upper half of the number is the variant of a variable font
            let index = index.trim().parse::<u32>().unwrap_or(0) & 0xffff;
            FontVec::try_from_vec_and_index(std::fs::read(file).ok()?, index).ok()
        };
        let plain = one("sans-serif:lang=es")?;
        let bold = one("sans-serif:bold:lang=es").or_else(|| one("sans-serif:lang=es"))?;
        Some(Self { plain, bold })
    }

    pub fn get(&self, bold: bool) -> &FontVec {
        if bold { &self.bold } else { &self.plain }
    }

    /// The letters of a line in their place, and its width.
    fn line(&self, bold: bool, size: f32, text: &str) -> (Vec<Glyph>, f32) {
        let font = self.get(bold);
        // `size` is the one of the letters, like everywhere else, not the one of the line
        let units = font.units_per_em().unwrap_or(1000.0);
        let scaled = font.as_scaled(PxScale::from(size * font.height_unscaled() / units));
        let (mut x, mut before, mut all) = (0.0, None, Vec::new());
        for c in text.chars() {
            let id = scaled.glyph_id(c);
            if let Some(b) = before {
                x += scaled.kern(b, id);
            }
            all.push(id.with_scale_and_position(scaled.scale(), point(x, 0.0)));
            x += scaled.h_advance(id);
            before = Some(id);
        }
        (all, x)
    }

    pub fn width(&self, bold: bool, size: f32, text: &str) -> f32 {
        self.line(bold, size, text).1
    }

    /// The text in lines that fit in `width`.
    pub fn wrap(&self, size: f32, text: &str, width: f32) -> Vec<String> {
        let mut lines: Vec<String> = vec![String::new()];
        for word in text.split_whitespace() {
            let Some(last) = lines.last_mut() else { break };
            let longer = if last.is_empty() { word.to_string() } else { format!("{last} {word}") };
            if last.is_empty() || self.width(false, size, &longer) <= width {
                *last = longer;
            } else {
                lines.push(word.to_string());
            }
        }
        lines
    }

    /// Cut with "…" if it does not fit.
    pub fn cut(&self, size: f32, text: &str, width: f32) -> String {
        if self.width(false, size, text) <= width {
            return text.to_string();
        }
        let mut short: String = text.to_string();
        while !short.is_empty() && self.width(false, size, &format!("{short}…")) > width {
            short.pop();
        }
        format!("{}…", short.trim_end())
    }
}

pub struct Canvas<'a> {
    /// Blue, green, red and opacity of each pixel.
    pub pixels: &'a mut [u8],
    pub width: usize,
    pub height: usize,
    pub scale: f32,
    pub fonts: &'a Fonts,
}

/// A line that closes on itself, made of straight and curved pieces.
#[derive(Default)]
pub struct Shape {
    pieces: Vec<[Point; 4]>,
    at: Point2,
    from: Point2,
}

type Point2 = (f32, f32);

impl Shape {
    pub fn to(mut self, x: f32, y: f32) -> Self {
        self.close();
        (self.at, self.from) = ((x, y), (x, y));
        self
    }

    fn curve_to(&mut self, a: Point2, b: Point2, to: Point2) {
        let p = |(x, y): Point2| point(x, y);
        self.pieces.push([p(self.at), p(a), p(b), p(to)]);
        self.at = to;
    }

    pub fn line(mut self, x: f32, y: f32) -> Self {
        let from = self.at;
        self.curve_to(from, (x, y), (x, y));
        self
    }

    pub fn curve(mut self, a: Point2, b: Point2, to: Point2) -> Self {
        self.curve_to(a, b, to);
        self
    }

    fn close(&mut self) {
        if self.at != self.from {
            let (at, to) = (self.at, self.from);
            self.curve_to(at, to, to);
        }
    }

    pub fn round(r: Rect, radius: f32) -> Self {
        let q = radius.min(r.w / 2.0).min(r.h / 2.0);
        // What makes a quarter of circle of a curve
        let k = q * 0.4477;
        let (l, t, rr, b) = (r.x, r.y, r.x + r.w, r.y + r.h);
        Self::default()
            .to(l + q, t)
            .line(rr - q, t)
            .curve((rr - k, t), (rr, t + k), (rr, t + q))
            .line(rr, b - q)
            .curve((rr, b - k), (rr - k, b), (rr - q, b))
            .line(l + q, b)
            .curve((l + k, b), (l, b - k), (l, b - q))
            .line(l, t + q)
            .curve((l, t + k), (l + k, t), (l + q, t))
    }

    /// A stroke through these points, with round ends.
    pub fn stroke(points: &[Point2], wide: f32) -> Vec<Self> {
        let r = wide / 2.0;
        let dot = |(x, y): Point2| Self::round(Rect::new(x - r, y - r, wide, wide), r);
        let mut all: Vec<Self> = points.iter().map(|p| dot(*p)).collect();
        for w in points.windows(2) {
            let ((ax, ay), (bx, by)) = (w[0], w[1]);
            let long = (bx - ax).hypot(by - ay).max(0.001);
            let (nx, ny) = (-(by - ay) / long * r, (bx - ax) / long * r);
            all.push(Self::default().to(ax + nx, ay + ny).line(bx + nx, by + ny).line(bx - nx, by - ny).line(ax - nx, ay - ny));
        }
        all
    }
}

impl Canvas<'_> {
    pub fn clear(&mut self, c: Color) {
        let [_, r, g, b] = c.0.to_be_bytes();
        for p in self.pixels.chunks_exact_mut(4) {
            p.copy_from_slice(&[b, g, r, 255]);
        }
    }

    fn blend(&mut self, x: i32, y: i32, c: Color, cover: f32) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return;
        }
        let at = (y as usize * self.width + x as usize) * 4;
        let a = (c.1 * cover.min(1.0)).clamp(0.0, 1.0);
        let [_, r, g, b] = c.0.to_be_bytes();
        for (old, new) in self.pixels[at..at + 3].iter_mut().zip([b, g, r]) {
            *old = (f32::from(*old) + (f32::from(new) - f32::from(*old)) * a).round() as u8;
        }
    }

    pub fn fill(&mut self, shape: Shape, c: Color) {
        self.fill_all(vec![shape], c);
    }

    /// All of them as a single one: where they are one on another it is not painted twice.
    pub fn fill_all(&mut self, shapes: Vec<Shape>, c: Color) {
        let s = self.scale;
        let mut whole: Vec<f32> = Vec::new();
        let mut area: Option<(i32, i32, usize, usize)> = None;
        let pieces: Vec<Vec<[Point; 4]>> = shapes
            .into_iter()
            .map(|mut shape| {
                shape.close();
                shape.pieces.iter().map(|p| p.map(|q| point(q.x * s, q.y * s))).collect()
            })
            .collect();
        let points = || pieces.iter().flatten().flatten();
        let least = points().fold((f32::MAX, f32::MAX), |m, p| (m.0.min(p.x), m.1.min(p.y)));
        let most = points().fold((f32::MIN, f32::MIN), |m, p| (m.0.max(p.x), m.1.max(p.y)));
        if least.0 > most.0 {
            return;
        }
        let (left, top) = (least.0.floor(), least.1.floor());
        let (w, h) = ((most.0 - left).ceil() as usize + 1, (most.1 - top).ceil() as usize + 1);
        for one in &pieces {
            let mut r = ab_glyph_rasterizer::Rasterizer::new(w, h);
            for p in one {
                let [a, b, c, d] = p.map(|q| ab_glyph_rasterizer::point(q.x - left, q.y - top));
                r.draw_cubic(a, b, c, d);
            }
            whole.resize(w * h, 0.0);
            r.for_each_pixel(|i, cover| {
                if let Some(old) = whole.get_mut(i) {
                    *old = old.max(cover);
                }
            });
            area = Some((left as i32, top as i32, w, h));
        }
        let Some((x, y, w, _)) = area else { return };
        for (i, cover) in whole.into_iter().enumerate().filter(|(_, c)| *c > 0.003) {
            self.blend(x + (i % w) as i32, y + (i / w) as i32, c, cover);
        }
    }

    pub fn round(&mut self, r: Rect, radius: f32, c: Color) {
        self.fill(Shape::round(r, radius), c);
    }

    pub fn stroke(&mut self, points: &[(f32, f32)], wide: f32, c: Color) {
        self.fill_all(Shape::stroke(points, wide), c);
    }

    /// `y` is where the letters rest. Returns the width.
    pub fn text(&mut self, x: f32, y: f32, size: f32, bold: bool, c: Color, text: &str) -> f32 {
        let s = self.scale;
        let fonts = self.fonts;
        let (glyphs, width) = fonts.line(bold, size * s, text);
        // On whole pixels it is sharper
        let base = (y * s).round();
        for mut g in glyphs {
            g.position.x += x * s;
            g.position.y = base;
            let Some(drawn) = fonts.get(bold).outline_glyph(g) else { continue };
            let at = drawn.px_bounds().min;
            drawn.draw(|px, py, cover| self.blend(at.x as i32 + px as i32, at.y as i32 + py as i32, c, cover));
        }
        width / s
    }

    pub fn centered(&mut self, x: f32, y: f32, size: f32, bold: bool, c: Color, text: &str) {
        let w = self.fonts.width(bold, size, text);
        self.text(x - w / 2.0, y, size, bold, c, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_and_letters() {
        let Some(fonts) = Fonts::load() else { return };
        assert!(fonts.width(false, 14.0, "miau") > 20.0 && fonts.width(false, 14.0, "miau") < 45.0);
        assert!(fonts.wrap(14.0, "una línea que no cabe entera", 80.0).len() > 2);
        assert!(fonts.cut(14.0, "una línea que no cabe entera", 80.0).ends_with('…'));
        let mut pixels = vec![0; 40 * 40 * 4];
        let mut c = Canvas { pixels: &mut pixels, width: 40, height: 40, scale: 2.0, fonts: &fonts };
        c.clear(Color(0, 1.0));
        c.round(Rect::new(5.0, 5.0, 10.0, 10.0), 3.0, WHITE);
        // The middle is full, the corner of the square is not, and outside there is nothing
        let at = |c: &Canvas, x: usize, y: usize| c.pixels[(y * 40 + x) * 4];
        assert_eq!((at(&c, 20, 20), at(&c, 4, 20), at(&c, 10, 10)), (255, 0, 0));
        c.text(18.0, 30.0, 12.0, false, WHITE, "fuera");
    }
}
