//! Pictures in memory and what the editor does to their colors. Nothing here knows about windows, so the
//! preview and the saved file come out of the same code.

use gtk4::{gdk, glib};

/// Red, green, blue and transparency, without multiplying.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pixels {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

impl Pixels {
    pub fn new(w: usize, h: usize) -> Self {
        Self { w, h, data: vec![0; w * h * 4] }
    }

    pub fn from_image(img: image::DynamicImage) -> Self {
        let img = img.into_rgba8();
        let (w, h) = img.dimensions();
        Self { w: w as usize, h: h as usize, data: img.into_raw() }
    }

    pub fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.w + x) * 4;
        [self.data[i], self.data[i + 1], self.data[i + 2], self.data[i + 3]]
    }

    /// The nearest one when it is outside.
    pub fn near(&self, x: f64, y: f64) -> [u8; 4] {
        let clamp = |v: f64, most: usize| (v.max(0.0) as usize).min(most.saturating_sub(1));
        self.at(clamp(x, self.w), clamp(y, self.h))
    }

    pub fn has_alpha(&self) -> bool {
        self.data.as_chunks::<4>().0.iter().any(|p| p[3] != 255)
    }

    /// Without copying them.
    pub fn into_texture(self) -> gdk::MemoryTexture {
        gdk::MemoryTexture::new(self.w as i32, self.h as i32, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(self.data), self.w * 4)
    }

    pub fn part(&self, x: usize, y: usize, w: usize, h: usize) -> Pixels {
        let mut out = Vec::with_capacity(w * h * 4);
        for row in y..y + h {
            let start = (row * self.w + x) * 4;
            out.extend_from_slice(&self.data[start..start + w * 4]);
        }
        Pixels { w, h, data: out }
    }

    pub fn paste(&mut self, other: &Pixels, x: usize, y: usize) {
        for row in 0..other.h.min(self.h.saturating_sub(y)) {
            let width = other.w.min(self.w.saturating_sub(x)) * 4;
            let (to, from) = ((((y + row) * self.w) + x) * 4, row * other.w * 4);
            self.data[to..to + width].copy_from_slice(&other.data[from..from + width]);
        }
    }

    /// Smaller, averaging what falls on each pixel, so that neither side is longer than `most`.
    pub fn shrunk(&self, most: usize) -> Pixels {
        let longest = self.w.max(self.h);
        if longest <= most || longest == 0 {
            return self.clone();
        }
        let side = |v: usize| (v * most / longest).max(1);
        averaged(&self.data, (self.w, self.h), (side(self.w), side(self.h)), |p: &[u8; 4]| *p)
    }

    /// Straight from what a photo gives, without making it bigger first.
    pub fn shrunk_from_rgb(data: &[u8], w: usize, h: usize, most: usize) -> Pixels {
        let longest = w.max(h).max(1);
        let side = |v: usize| if longest <= most { v } else { (v * most / longest).max(1) };
        averaged(data, (w, h), (side(w), side(h)), |p: &[u8; 3]| [p[0], p[1], p[2], 255])
    }

    /// Any size, with a good filter.
    pub fn resized(&self, w: usize, h: usize) -> Pixels {
        if (w, h) == (self.w, self.h) {
            return self.clone();
        }
        let Some(img) = image::RgbaImage::from_raw(self.w as u32, self.h as u32, self.data.clone()) else {
            return self.clone();
        };
        let out = image::imageops::resize(&img, w.max(1) as u32, h.max(1) as u32, image::imageops::FilterType::Lanczos3);
        Pixels { w: w.max(1), h: h.max(1), data: out.into_raw() }
    }

    /// How many pixels there are of each level: red, green, blue and brightness.
    pub fn histogram(&self) -> [[u32; 256]; 4] {
        let mut out = [[0u32; 256]; 4];
        // One of every few is enough for a drawing
        let step = (self.w * self.h / 400_000).max(1);
        for p in self.data.as_chunks::<4>().0.iter().step_by(step).filter(|p| p[3] > 0) {
            for c in 0..3 {
                out[c][p[c] as usize] += 1;
            }
            out[3][((p[0] as u32 * 54 + p[1] as u32 * 183 + p[2] as u32 * 19) >> 8) as usize] += 1;
        }
        out
    }
}

/// Each pixel of the small one is the average of what falls on it.
fn averaged<const N: usize>(data: &[u8], (fw, fh): (usize, usize), (w, h): (usize, usize), color: impl Fn(&[u8; N]) -> [u8; 4] + Sync) -> Pixels {
    let mut out = Pixels::new(w, h);
    let edges = |i: usize, from: usize, to: usize| (i * from / to, ((i + 1) * from).div_ceil(to));
    rows(&mut out.data, w * 4, |y, line| {
        let (y0, y1) = edges(y, fh, h);
        for (x, to) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x0, x1) = edges(x, fw, w);
            let (mut sum, mut alpha, mut count) = ([0u32; 3], 0u32, 0u32);
            for row in y0..y1 {
                let start = row * fw * N;
                for p in data[start + x0 * N..start + x1 * N].as_chunks::<N>().0 {
                    let p = color(p);
                    let a = p[3] as u32;
                    for c in 0..3 {
                        sum[c] += p[c] as u32 * a;
                    }
                    alpha += a;
                    count += 1;
                }
            }
            if alpha > 0 {
                *to = [(sum[0] / alpha) as u8, (sum[1] / alpha) as u8, (sum[2] / alpha) as u8, (alpha / count) as u8];
            }
        }
    });
    out
}

/// Gives each row of `data` to `work`, using every core.
pub fn rows<T: Send>(data: &mut [T], width: usize, work: impl Fn(usize, &mut [T]) + Sync) {
    if width == 0 || data.is_empty() {
        return;
    }
    let count = data.len() / width;
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(8).min(count.max(1));
    let each = count.div_ceil(threads);
    if threads < 2 || data.len() < 40_000 {
        data.chunks_exact_mut(width).enumerate().for_each(|(y, line)| work(y, line));
        return;
    }
    std::thread::scope(|scope| {
        for (n, part) in data.chunks_mut(each * width).enumerate() {
            let work = &work;
            scope.spawn(move || {
                for (y, line) in part.chunks_exact_mut(width).enumerate() {
                    work(n * each + y, line);
                }
            });
        }
    });
}

/// What the sliders say, from -100 to 100. Zero changes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Adjust {
    pub auto: f32,
    pub exposure: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub gamma: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub vignette: f32,
    pub saturation: f32,
    pub warmth: f32,
    pub tint: f32,
    pub sharpness: f32,
    pub clarity: f32,
    pub noise: f32,
}

/// A look, made of the same few things.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Filter {
    pub name: &'static str,
    /// 1 leaves the colors as they are, 0 takes them out.
    color: f32,
    contrast: f32,
    /// Lifts the blacks, like an old print.
    fade: f32,
    /// Added to what is dark and to what is bright.
    dark: [f32; 3],
    bright: [f32; 3],
}

const fn filter(name: &'static str, color: f32, contrast: f32, fade: f32, dark: [f32; 3], bright: [f32; 3]) -> Filter {
    Filter { name, color, contrast, fade, dark, bright }
}

pub const FILTERS: [Filter; 16] = [
    filter("Original", 1.0, 1.0, 0.0, [0.0; 3], [0.0; 3]),
    filter("Vívido", 1.45, 1.12, 0.0, [0.0; 3], [0.01, 0.01, 0.0]),
    filter("Radiante", 1.2, 1.02, 0.0, [0.03, 0.03, 0.03], [0.07, 0.06, 0.03]),
    filter("Cálido", 1.1, 1.0, 0.0, [0.02, 0.0, -0.02], [0.08, 0.03, -0.07]),
    filter("Frío", 1.0, 1.02, 0.0, [-0.03, 0.0, 0.04], [-0.05, 0.01, 0.06]),
    filter("Atardecer", 1.2, 1.05, 0.0, [0.05, -0.02, 0.03], [0.12, 0.02, -0.10]),
    filter("Cine", 1.05, 1.12, 0.02, [-0.06, 0.02, 0.06], [0.09, 0.02, -0.08]),
    filter("Dramático", 0.7, 1.4, 0.0, [0.0; 3], [0.0; 3]),
    filter("Película", 0.85, 0.95, 0.07, [0.0, 0.01, 0.03], [0.03, 0.02, -0.03]),
    filter("Desvanecido", 0.65, 0.85, 0.12, [0.02, 0.01, 0.03], [0.0; 3]),
    filter("Bosque", 1.05, 1.05, 0.02, [-0.03, 0.03, 0.0], [0.02, 0.05, -0.05]),
    filter("Rosa", 1.05, 0.97, 0.04, [0.05, -0.01, 0.04], [0.06, -0.02, 0.02]),
    filter("Noche", 0.75, 1.15, 0.0, [-0.05, -0.03, 0.05], [-0.10, -0.06, 0.02]),
    filter("Sepia", 0.0, 1.0, 0.03, [0.05, 0.0, -0.05], [0.09, 0.02, -0.13]),
    filter("Blanco y negro", 0.0, 1.08, 0.0, [0.0; 3], [0.0; 3]),
    filter("Tinta", 0.0, 1.6, 0.0, [0.0; 3], [0.0; 3]),
];

impl Adjust {
    pub fn is_nothing(&self) -> bool {
        *self == Self::default()
    }
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The level of each channel that the "automatic" button would leave as black and as white, and how much
/// to bend what is in between.
fn auto_levels(p: &Pixels) -> [[f32; 256]; 3] {
    let histogram = p.histogram();
    let total: u32 = histogram[3].iter().sum();
    let edge = (total as f32 * 0.004) as u32;
    let find = |h: &[u32; 256], up: bool| {
        let mut sum = 0;
        let mut levels: Box<dyn Iterator<Item = usize>> = if up { Box::new(0..256) } else { Box::new((0..256).rev()) };
        levels
            .find(|l| {
                sum += h[*l];
                sum > edge
            })
            .unwrap_or(if up { 0 } else { 255 }) as f32
            / 255.0
    };
    let (low, high) = (find(&histogram[3], true).min(0.35), find(&histogram[3], false).max(0.55));
    let mean = histogram[3].iter().enumerate().map(|(l, n)| l as f64 * *n as f64).sum::<f64>() / total.max(1) as f64 / 255.0;
    let middle = ((mean as f32 - low) / (high - low).max(0.05)).clamp(0.05, 0.95);
    // A picture that is dark on purpose stays rather dark
    let bend = (0.46f32.ln() / middle.ln()).clamp(0.72, 1.3);
    std::array::from_fn(|c| {
        // Each color a little on its own takes away the tint of the light
        let (l, h) = (find(&histogram[c], true).min(0.35), find(&histogram[c], false).max(0.55));
        let (l, h) = (low * 0.7 + l * 0.3, high * 0.7 + h * 0.3);
        std::array::from_fn(|i| ((i as f32 / 255.0 - l) / (h - l).max(0.05)).clamp(0.0, 1.0).powf(bend))
    })
}

/// The picture with everything applied. `scale` is how much smaller than the real one it is, so that what
/// depends on size looks the same in the preview.
pub fn apply(source: &Pixels, a: &Adjust, look: (usize, f32), scale: f64) -> Pixels {
    let mut p = if a.noise > 0.0 { denoised(source, a.noise / 100.0) } else { source.clone() };
    let filter = FILTERS[look.0.min(FILTERS.len() - 1)];
    let strength = if look.0 == 0 { 0.0 } else { look.1 / 100.0 };
    let plain = Adjust { sharpness: 0.0, clarity: 0.0, noise: 0.0, ..*a }.is_nothing() && strength == 0.0;
    if !plain {
        recolor(&mut p, a, filter, strength);
    }
    // What is a pixel in the real picture is less than one here
    if a.clarity != 0.0 {
        unsharp(&mut p, (30.0 * scale).max(1.0) as usize, a.clarity / 100.0 * 0.7, 0.35);
    }
    if a.sharpness != 0.0 {
        let radius = if scale > 0.6 { 1 } else { 0 };
        if radius > 0 {
            unsharp(&mut p, radius, a.sharpness / 100.0 * if a.sharpness > 0.0 { 1.6 } else { 0.95 }, 1.0);
        }
    }
    p
}

fn recolor(p: &mut Pixels, a: &Adjust, filter: Filter, strength: f32) {
    let auto = (a.auto > 0.0).then(|| auto_levels(p));
    let to_linear = |v: f32| v.powf(2.2);
    let gain = 2f32.powf(a.exposure / 50.0);
    // Between a third and three times as steep
    let slope = 3f32.powf(a.contrast / 100.0);
    let gamma = 2.2f32.powf(-a.gamma / 100.0);
    let warm = [1.0 + a.warmth * 0.0022, 1.0, 1.0 - a.warmth * 0.0026];
    let tint = [1.0 + a.tint * 0.0009, 1.0 - a.tint * 0.0018, 1.0 + a.tint * 0.0009];
    let levels: [[f32; 256]; 3] = std::array::from_fn(|c| {
        std::array::from_fn(|i| {
            let mut v = i as f32 / 255.0;
            if let Some(auto) = &auto {
                v += (auto[c][i] - v) * a.auto / 100.0;
            }
            v = to_linear(v) * gain * warm[c] * tint[c];
            // Beyond white it bends instead of breaking
            if v > 0.8 && gain > 1.0 {
                v = 0.8 + 0.2 * (1.0 - (-(v - 0.8) / 0.2).exp());
            }
            v = v.max(0.0).powf(1.0 / 2.2).powf(gamma);
            v += a.brightness * 0.0028;
            (v - 0.5) * slope + 0.5
        })
    });
    // By how much to multiply each brightness
    let light: [f32; 256] = std::array::from_fn(|i| {
        let y = (i as f32 / 255.0).max(1.0 / 255.0);
        let low = y * (1.0 - y).powi(3) * 1.9 * a.shadows / 100.0;
        let high = y.powi(3) * (1.0 - y * 0.55) * 0.62 * a.highlights / 100.0;
        ((y + low + high).max(0.0)) / y
    });
    let color = 1.0 + a.saturation / 100.0 * if a.saturation > 0.0 { 1.2 } else { 1.0 } + a.auto * 0.0012;
    let (w, h) = (p.w, p.h);
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let vignette = a.vignette / 100.0;
    let toned = a.shadows != 0.0 || a.highlights != 0.0;
    rows(&mut p.data, w * 4, |y, line| {
        let dy = (y as f32 - cy) / cy.max(1.0);
        for (x, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut c: [f32; 3] = std::array::from_fn(|i| levels[i][px[i] as usize]);
            if toned {
                let k = light[(luma(c).clamp(0.0, 1.0) * 255.0) as usize];
                c = c.map(|v| v * k);
            }
            if color != 1.0 {
                let l = luma(c);
                c = c.map(|v| l + (v - l) * color);
            }
            if strength > 0.0 {
                let l = luma(c).clamp(0.0, 1.0);
                for i in 0..3 {
                    let mut v = l + (c[i] - l) * filter.color;
                    v = (v - 0.5) * filter.contrast + 0.5;
                    v = filter.fade + v * (1.0 - filter.fade);
                    v += filter.dark[i] * (1.0 - l) + filter.bright[i] * l;
                    c[i] += (v - c[i]) * strength;
                }
            }
            if vignette != 0.0 {
                let dx = (x as f32 - cx) / cx.max(1.0);
                let far = ((dx * dx + dy * dy) * 0.5).powf(1.3);
                if vignette > 0.0 {
                    c = c.map(|v| v * (1.0 - far * vignette * 0.95));
                } else {
                    c = c.map(|v| v + (1.0 - v) * far * -vignette * 0.9);
                }
            }
            for i in 0..3 {
                px[i] = (c[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    });
}

/// Takes away, or gives, the difference with a blurred copy. `most` limits how much a pixel may change.
fn unsharp(p: &mut Pixels, radius: usize, amount: f32, most: f32) {
    let (w, h) = (p.w, p.h);
    let mut bright: Vec<f32> = vec![0.0; w * h];
    {
        let data = &p.data;
        rows(&mut bright, w, |y, line| {
            for (v, px) in line.iter_mut().zip(data[y * w * 4..].as_chunks::<4>().0) {
                *v = luma([px[0] as f32, px[1] as f32, px[2] as f32]);
            }
        });
    }
    let soft = blurred(&blurred(&bright, w, h, radius), w, h, radius);
    let most = most * 255.0;
    rows(&mut p.data, w * 4, |y, line| {
        for (x, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let i = y * w + x;
            let change = ((bright[i] - soft[i]) * amount).clamp(-most, most);
            for c in &mut px[..3] {
                *c = (*c as f32 + change + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    });
}

/// Average of the square around each point.
fn blurred(from: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    // By rows and turned around, twice: the columns are done as rows too
    let pass = |from: &[f32], w: usize, h: usize| {
        let mut out = vec![0.0f32; w * h];
        rows(&mut out, h, |x, column| {
            let at = |y: isize| from[y.clamp(0, h as isize - 1) as usize * w + x];
            let r = radius as isize;
            let mut sum: f32 = (-r..=r).map(at).sum();
            for (y, v) in column.iter_mut().enumerate() {
                *v = sum / (2 * r + 1) as f32;
                sum += at(y as isize + r + 1) - at(y as isize - r);
            }
        });
        out
    };
    let turned = pass(from, w, h);
    pass(&turned, h, w)
}

/// Each pixel becomes the average of the ones around that look like it.
fn denoised(p: &Pixels, amount: f32) -> Pixels {
    let mut out = p.clone();
    let reach = if amount > 0.5 { 3isize } else { 2 };
    let limit = 6.0 + amount * 44.0;
    // How much a difference counts, up to 255 times 3
    let weight: Vec<f32> = (0..766).map(|d| (-(d as f32 / 3.0 / limit).powi(2)).exp()).collect();
    let (w, h) = (p.w, p.h);
    rows(&mut out.data, w * 4, |y, line| {
        for (x, to) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let here = p.at(x, y);
            let (mut sum, mut total) = ([0.0f32; 3], 0.0f32);
            for dy in -reach..=reach {
                let yy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                for dx in -reach..=reach {
                    let xx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                    let other = p.at(xx, yy);
                    let apart: usize = (0..3).map(|c| here[c].abs_diff(other[c]) as usize).sum();
                    let k = weight[apart];
                    for c in 0..3 {
                        sum[c] += other[c] as f32 * k;
                    }
                    total += k;
                }
            }
            for c in 0..3 {
                to[c] = (sum[c] / total + 0.5) as u8;
            }
        }
    });
    out
}

/// Takes the red out of the pupils inside a circle.
pub fn without_red_eye(p: &mut Pixels, (cx, cy): (f64, f64), radius: f64) {
    let range = |c: f64, most: usize| ((c - radius).floor().max(0.0) as usize, ((c + radius).ceil().max(0.0) as usize + 1).min(most));
    let ((x0, x1), (y0, y1)) = (range(cx, p.w), range(cy, p.h));
    for y in y0..y1 {
        for x in x0..x1 {
            let far = (x as f64 + 0.5 - cx).hypot(y as f64 + 0.5 - cy) / radius;
            let i = (y * p.w + x) * 4;
            let [r, g, b] = [p.data[i], p.data[i + 1], p.data[i + 2]].map(|v| v as f64);
            let rest = (g + b) / 2.0;
            // Skin is reddish too: only what is clearly red
            let red = ((r - rest) / r.max(1.0) - 0.34) / 0.2;
            let k = red.clamp(0.0, 1.0) * ((1.0 - far) / 0.25).clamp(0.0, 1.0);
            p.data[i] = (r + (rest * 0.9 - r) * k) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp() -> Pixels {
        let mut p = Pixels::new(64, 8);
        for y in 0..8 {
            for x in 0..64 {
                let i = (y * 64 + x) * 4;
                p.data[i..i + 4].copy_from_slice(&[(x * 4) as u8, (x * 3) as u8, 128, 255]);
            }
        }
        p
    }

    #[test]
    fn nothing_changes_nothing() {
        let p = ramp();
        assert_eq!(apply(&p, &Adjust::default(), (0, 100.0), 1.0), p);
        assert_eq!(apply(&p, &Adjust::default(), (5, 0.0), 1.0), p);
    }

    #[test]
    fn sliders_go_where_they_say() {
        let p = ramp();
        let mean = |p: &Pixels| p.data.as_chunks::<4>().0.iter().map(|c| c[0] as u32 + c[1] as u32 + c[2] as u32).sum::<u32>() as f64 / (p.w * p.h) as f64;
        let with = |a: Adjust| mean(&apply(&p, &a, (0, 100.0), 1.0));
        let before = mean(&p);
        for a in [
            Adjust { exposure: 40.0, ..Default::default() },
            Adjust { brightness: 40.0, ..Default::default() },
            Adjust { gamma: 40.0, ..Default::default() },
            Adjust { shadows: 60.0, ..Default::default() },
            Adjust { highlights: 60.0, ..Default::default() },
            Adjust { vignette: -60.0, ..Default::default() },
        ] {
            assert!(with(a) > before + 3.0, "{a:?}");
        }
        assert!(with(Adjust { vignette: 60.0, ..Default::default() }) < before - 3.0);
        let gray = apply(&p, &Adjust { saturation: -100.0, ..Default::default() }, (0, 100.0), 1.0);
        assert!(gray.data.as_chunks::<4>().0.iter().all(|c| c[0].abs_diff(c[1]) <= 1 && c[1].abs_diff(c[2]) <= 1));
        let ink = apply(&p, &Adjust::default(), (15, 100.0), 1.0);
        assert!(ink.data.as_chunks::<4>().0.iter().all(|c| c[0].abs_diff(c[2]) <= 1));
    }

    #[test]
    fn details() {
        let mut p = Pixels::new(20, 20);
        for (i, px) in p.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let v = if i % 20 < 10 { 100 } else { 150 };
            *px = [v, v, v, 255];
        }
        let sharp = apply(&p, &Adjust { sharpness: 80.0, ..Default::default() }, (0, 100.0), 1.0);
        assert!(sharp.at(9, 10)[0] < 100 && sharp.at(10, 10)[0] > 150 && sharp.at(2, 10)[0] == 100);
        p.data[(10 * 20 + 4) * 4] = 112;
        let clean = apply(&p, &Adjust { noise: 60.0, ..Default::default() }, (0, 100.0), 1.0);
        assert!(clean.at(4, 10)[0] < 104 && clean.at(9, 10)[0] < 112);
    }

    #[test]
    fn sizes() {
        let p = ramp();
        let s = p.shrunk(16);
        assert_eq!((s.w, s.h), (16, 2));
        assert!(s.at(0, 0)[0].abs_diff(6) <= 1 && s.at(15, 1)[0].abs_diff(246) <= 1);
        let part = p.part(10, 2, 3, 2);
        assert_eq!(part.at(1, 1), p.at(11, 3));
        let mut q = Pixels::new(64, 8);
        q.paste(&part, 62, 7);
        assert_eq!((q.at(63, 7), q.at(61, 7)), (p.at(11, 2), [0; 4]));
        assert_eq!(p.resized(128, 16).w, 128);
        let rgb: Vec<u8> = p.data.as_chunks::<4>().0.iter().flat_map(|c| [c[0], c[1], c[2]]).collect();
        assert_eq!(Pixels::shrunk_from_rgb(&rgb, 64, 8, 16), s);
        assert_eq!(Pixels::shrunk_from_rgb(&rgb, 64, 8, 500), p);
    }

    #[test]
    fn red_eyes_lose_the_red_and_skin_stays() {
        let mut p = Pixels::new(20, 10);
        for (i, px) in p.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = if i % 20 < 10 { [200, 40, 50, 255] } else { [220, 170, 150, 255] };
        }
        without_red_eye(&mut p, (10.0, 5.0), 9.0);
        assert!(p.at(6, 5)[0] < 60, "{:?}", p.at(6, 5));
        assert_eq!(p.at(13, 5), [220, 170, 150, 255]);
    }
}
