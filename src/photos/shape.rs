//! How the picture is turned, straightened and cut. All of it is one matrix, so the screen can show it
//! without touching the pixels until it is saved.

use super::meta::{after, Turn};
use super::pixels::Pixels;
use gtk4::cairo::{self, Matrix};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Area {
    pub fn between(a: (f64, f64), b: (f64, f64)) -> Self {
        Self { x: a.0.min(b.0), y: a.1.min(b.1), w: (a.0 - b.0).abs(), h: (a.1 - b.1).abs() }
    }

    pub fn center(self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn around(center: (f64, f64), w: f64, h: f64) -> Self {
        Self { x: center.0 - w / 2.0, y: center.1 - h / 2.0, w, h }
    }

    pub fn grown(self, by: f64) -> Self {
        Self { x: self.x - by, y: self.y - by, w: self.w + by * 2.0, h: self.h + by * 2.0 }
    }

    pub fn has(self, (x, y): (f64, f64)) -> bool {
        x >= self.x && y >= self.y && x <= self.x + self.w && y <= self.y + self.h
    }

    pub fn corners(self) -> [(f64, f64); 4] {
        [(self.x, self.y), (self.x + self.w, self.y), (self.x + self.w, self.y + self.h), (self.x, self.y + self.h)]
    }

    fn between_two(self, other: Area, k: f64) -> Area {
        let mix = |a: f64, b: f64| a + (b - a) * k;
        Area { x: mix(self.x, other.x), y: mix(self.y, other.y), w: mix(self.w, other.w), h: mix(self.h, other.h) }
    }
}

/// The picture first turns by quarters or mirrors, then by degrees, and then is cut. The cut is measured
/// from its center.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// Like the one of the cameras, from 1 to 8.
    pub orientation: u8,
    pub degrees: f64,
    pub cut: Option<Area>,
}

impl Default for Geometry {
    fn default() -> Self {
        Self { orientation: 1, degrees: 0.0, cut: None }
    }
}

impl Geometry {
    /// Size once it is upright.
    pub fn upright(&self, (w, h): (f64, f64)) -> (f64, f64) {
        if self.orientation > 4 { (h, w) } else { (w, h) }
    }

    /// From the picture to where it is drawn, with the center in 0,0.
    pub fn matrix(&self, (w, h): (f64, f64)) -> Matrix {
        let [a, b, c, d] = super::meta::axes(self.orientation).map(f64::from);
        let mut m = Matrix::identity();
        m.rotate(self.degrees.to_radians());
        let m = Matrix::multiply(&Matrix::new(a, c, b, d, 0.0, 0.0), &m);
        let mut center = Matrix::identity();
        center.translate(-w / 2.0, -h / 2.0);
        Matrix::multiply(&center, &m)
    }

    /// What is left of the picture.
    pub fn area(&self, size: (f64, f64)) -> Area {
        self.cut.unwrap_or_else(|| self.whole(size, None))
    }

    /// The biggest cut without empty corners, with some proportion.
    pub fn whole(&self, size: (f64, f64), proportion: Option<f64>) -> Area {
        let (w, h) = self.upright(size);
        let p = proportion.unwrap_or(w / h);
        let (sin, cos) = (self.degrees.to_radians().sin().abs(), self.degrees.to_radians().cos().abs());
        // Of height 1 and width p
        let k = (w / (p * cos + sin)).min(h / (p * sin + cos));
        Area::around((0.0, 0.0), p * k, k)
    }

    pub fn fits(&self, size: (f64, f64), area: Area) -> bool {
        let (w, h) = self.upright(size);
        let (sin, cos) = (-self.degrees).to_radians().sin_cos();
        area.corners().iter().all(|(x, y)| (x * cos - y * sin).abs() <= w / 2.0 + 1e-6 && (x * sin + y * cos).abs() <= h / 2.0 + 1e-6)
    }

    /// As near to `to` as possible, coming from a cut that is right.
    pub fn towards(&self, size: (f64, f64), from: Area, to: Area) -> Area {
        if self.fits(size, to) {
            return to;
        }
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..24 {
            let k = (low + high) / 2.0;
            if self.fits(size, from.between_two(to, k)) { low = k } else { high = k }
        }
        from.between_two(to, low)
    }

    /// Another angle. The cut shrinks if a corner would be left empty.
    pub fn with_degrees(mut self, size: (f64, f64), degrees: f64) -> Self {
        self.degrees = degrees;
        if let Some(cut) = self.cut {
            if !self.fits(size, cut) {
                let (cx, cy) = cut.center();
                let dot = Area { x: cx, y: cy, w: 0.0, h: 0.0 };
                let start = if self.fits(size, dot) { dot } else { Area::default() };
                self.cut = Some(self.towards(size, start, cut));
            }
        }
        self
    }

    pub fn turned(mut self, turn: Turn) -> Self {
        self.orientation = after(self.orientation, turn);
        self.degrees = if matches!(turn, Turn::Mirror | Turn::Flip) { -self.degrees } else { self.degrees };
        self.cut = self.cut.map(|a| match turn {
            Turn::Right => Area { x: -a.y - a.h, y: a.x, w: a.h, h: a.w },
            Turn::Left => Area { x: a.y, y: -a.x - a.w, w: a.h, h: a.w },
            Turn::Mirror => Area { x: -a.x - a.w, ..a },
            Turn::Flip => Area { y: -a.y - a.h, ..a },
        });
        self
    }

    /// Size of the result, in whole pixels.
    pub fn result(&self, size: (f64, f64)) -> (usize, usize) {
        let a = self.area(size);
        ((a.w.round() as usize).max(1), (a.h.round() as usize).max(1))
    }

    /// From the picture to the result.
    pub fn to_result(&self, size: (f64, f64)) -> Matrix {
        let a = self.area(size);
        let mut m = Matrix::identity();
        m.translate(-a.x, -a.y);
        Matrix::multiply(&self.matrix(size), &m)
    }

    pub fn apply(&self, p: Pixels) -> Pixels {
        if *self == Self::default() {
            return p;
        }
        let size = (p.w as f64, p.h as f64);
        let (w, h) = self.result(size);
        let m = self.to_result(size);
        if self.degrees == 0.0 {
            // Pixel by pixel: nothing is lost
            let Ok(back) = m.try_invert() else { return p };
            let mut out = Pixels::new(w, h);
            super::pixels::rows(&mut out.data, w * 4, |y, line| {
                for (x, to) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let (sx, sy) = back.transform_point(x as f64 + 0.5, y as f64 + 0.5);
                    *to = p.near(sx, sy);
                }
            });
            return out;
        }
        painted(w, h, |cr| {
            cr.transform(m);
            if let Some(s) = surface(&p) {
                let _ = cr.set_source_surface(&s, 0.0, 0.0);
                cr.source().set_filter(cairo::Filter::Best);
                cr.source().set_extend(cairo::Extend::Pad);
                let _ = cr.paint();
            }
        })
        .unwrap_or(p)
    }
}

/// Draws on an empty picture.
pub fn painted(w: usize, h: usize, draw: impl FnOnce(&cairo::Context)) -> Option<Pixels> {
    let mut s = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32).ok()?;
    let cr = cairo::Context::new(&s).ok()?;
    draw(&cr);
    drop(cr);
    s.flush();
    let stride = s.stride() as usize;
    let data = s.data().ok()?;
    let mut out = Pixels::new(w, h);
    super::pixels::rows(&mut out.data, w * 4, |y, line| {
        for (to, from) in line.as_chunks_mut::<4>().0.iter_mut().zip(data[y * stride..].as_chunks::<4>().0) {
            let v = u32::from_ne_bytes(*from);
            let a = v >> 24;
            let plain = |c: u32| if a == 0 { 0 } else { ((c & 255) * 255 + a / 2).div_euclid(a).min(255) as u8 };
            *to = [plain(v >> 16), plain(v >> 8), plain(v), a as u8];
        }
    });
    Some(out)
}

/// The picture, to draw with it.
pub fn surface(p: &Pixels) -> Option<cairo::ImageSurface> {
    let stride = p.w * 4;
    let mut data = vec![0u8; stride * p.h];
    super::pixels::rows(&mut data, stride, |y, line| {
        for (to, c) in line.as_chunks_mut::<4>().0.iter_mut().zip(p.data[y * stride..].as_chunks::<4>().0) {
            let a = c[3] as u32;
            let times = |v: u8| (v as u32 * a + 127) / 255;
            *to = (a << 24 | times(c[0]) << 16 | times(c[1]) << 8 | times(c[2])).to_ne_bytes();
        }
    });
    cairo::ImageSurface::create_for_data(data, cairo::Format::ARgb32, p.w as i32, p.h as i32, stride as i32).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f64, f64) = (400.0, 300.0);

    #[test]
    fn a_turn_and_its_opposite() {
        let g = Geometry { orientation: 1, degrees: 7.0, cut: Some(Area { x: -100.0, y: -50.0, w: 120.0, h: 80.0 }) };
        for turn in [Turn::Right, Turn::Left, Turn::Mirror, Turn::Flip] {
            let t = g.turned(turn);
            assert!(t.fits(SIZE, t.cut.unwrap()));
            let back = match turn {
                Turn::Right => Turn::Left,
                Turn::Left => Turn::Right,
                same => same,
            };
            assert_eq!(t.turned(back), g);
        }
        // The same point of the picture is still in the same place of the result
        let (m, r) = (g.to_result(SIZE), g.turned(Turn::Right).to_result(SIZE));
        let (p, q) = (m.transform_point(150.0, 140.0), r.transform_point(150.0, 140.0));
        assert!((q.0 - (80.0 - p.1)).abs() < 1e-6 && (q.1 - p.0).abs() < 1e-6, "{p:?} {q:?}");
    }

    #[test]
    fn no_empty_corners() {
        for degrees in [-45.0, -10.0, 0.0, 3.0, 45.0] {
            for proportion in [None, Some(1.0), Some(16.0 / 9.0), Some(0.5)] {
                let g = Geometry { degrees, ..Default::default() };
                let a = g.whole(SIZE, proportion);
                assert!(g.fits(SIZE, a));
                assert!(!g.fits(SIZE, a.grown(1.0)));
            }
        }
        let g = Geometry { cut: Some(Area { x: 100.0, y: 50.0, w: 100.0, h: 100.0 }), ..Default::default() }.with_degrees(SIZE, 20.0);
        let cut = g.cut.unwrap();
        assert!(g.fits(SIZE, cut) && cut.w > 5.0 && (cut.w - cut.h).abs() < 1e-6);
        let far = Geometry::default().towards(SIZE, Area::around((0.0, 0.0), 100.0, 100.0), Area::around((900.0, 0.0), 100.0, 100.0));
        assert!((far.x + 100.0 - 200.0).abs() < 0.1);
    }

    #[test]
    fn pixels_are_moved_and_not_changed() {
        let mut p = Pixels::new(4, 3);
        for (i, px) in p.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = [i as u8 * 20, 7, 9, 255];
        }
        let right = Geometry::default().turned(Turn::Right).apply(p.clone());
        assert_eq!((right.w, right.h), (3, 4));
        assert_eq!((right.at(2, 0), right.at(0, 0), right.at(0, 3)), (p.at(0, 0), p.at(0, 2), p.at(3, 2)));
        let cut = Geometry { cut: Some(Area { x: 0.0, y: -1.5, w: 2.0, h: 2.0 }), ..Default::default() }.apply(p.clone());
        assert_eq!((cut.w, cut.h, cut.at(0, 0), cut.at(1, 1)), (2, 2, p.at(2, 0), p.at(3, 1)));
        let all = painted(4, 3, |cr| {
            cr.set_source_surface(surface(&p).unwrap(), 0.0, 0.0).unwrap();
            cr.paint().unwrap();
        });
        assert_eq!(all.unwrap(), p);
    }
}
