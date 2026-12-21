use gtk4::{gdk, glib};
use image::{DynamicImage, RgbImage};
use std::fs;
use std::path::{Path, PathBuf};

/// Flat RGBA8 image (used for rendered glass panels with alpha corners).
#[derive(Clone)]
pub struct ImageBuf {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl ImageBuf {
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            w: w.max(1),
            h: h.max(1),
            data: vec![0; (w.max(1) * h.max(1) * 4) as usize],
        }
    }
}

/// Compact 3-byte RGB8 image for opaque wallpapers & blur pyramids (25% less RAM than RGBA8!).
#[derive(Clone)]
pub struct RgbBuf {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl RgbBuf {
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            w: w.max(1),
            h: h.max(1),
            data: vec![0; (w.max(1) * h.max(1) * 3) as usize],
        }
    }

    pub fn from_rgb_image(img: RgbImage) -> Self {
        let (w, h) = img.dimensions();
        Self {
            w,
            h,
            data: img.into_raw(),
        }
    }

    /// Bilinear sample at floating-point pixel coordinates `(x, y)` in `[0, w) x [0, h)`.
    /// Returns `[r, g, b]` in `0.0..=1.0`.
    #[inline(always)]
    pub fn sample_rgb(&self, x: f32, y: f32) -> [f32; 3] {
        let max_x = (self.w as f32) - 1.0;
        let max_y = (self.h as f32) - 1.0;
        let cx = x.clamp(0.0, max_x);
        let cy = y.clamp(0.0, max_y);

        let x0 = cx.floor() as u32;
        let y0 = cy.floor() as u32;
        let x1 = (x0 + 1).min(self.w - 1);
        let y1 = (y0 + 1).min(self.h - 1);
        let fx = cx - x0 as f32;
        let fy = cy - y0 as f32;

        let stride = (self.w * 3) as usize;
        let i00 = (y0 as usize) * stride + (x0 as usize) * 3;
        let i10 = (y0 as usize) * stride + (x1 as usize) * 3;
        let i01 = (y1 as usize) * stride + (x0 as usize) * 3;
        let i11 = (y1 as usize) * stride + (x1 as usize) * 3;

        let d = &self.data;
        let w00 = (1.0 - fx) * (1.0 - fy);
        let w10 = fx * (1.0 - fy);
        let w01 = (1.0 - fx) * fy;
        let w11 = fx * fy;

        const INV255: f32 = 1.0 / 255.0;
        [
            (d[i00] as f32 * w00 + d[i10] as f32 * w10 + d[i01] as f32 * w01 + d[i11] as f32 * w11)
                * INV255,
            (d[i00 + 1] as f32 * w00
                + d[i10 + 1] as f32 * w10
                + d[i01 + 1] as f32 * w01
                + d[i11 + 1] as f32 * w11)
                * INV255,
            (d[i00 + 2] as f32 * w00
                + d[i10 + 2] as f32 * w10
                + d[i01 + 2] as f32 * w01
                + d[i11 + 2] as f32 * w11)
                * INV255,
        ]
    }
}

/// Zero-copy ref-counted 3-byte RGB8 image backed directly by `glib::Bytes`.
/// Shared directly between `BackdropPyramid` and `gdk::MemoryTexture` with ZERO copies!
#[derive(Clone)]
pub struct SharedRgbBuf {
    pub w: u32,
    pub h: u32,
    pub bytes: glib::Bytes,
}

impl SharedRgbBuf {
    pub fn from_rgb_buf(buf: RgbBuf) -> Self {
        Self {
            w: buf.w,
            h: buf.h,
            bytes: glib::Bytes::from_owned(buf.data),
        }
    }

    pub fn to_rgb_buf(&self) -> RgbBuf {
        RgbBuf {
            w: self.w,
            h: self.h,
            data: self.bytes.as_ref().to_vec(),
        }
    }

    /// Zero-copy `gdk::MemoryTexture` sharing the exact same underlying `glib::Bytes` buffer!
    pub fn to_texture(&self) -> gdk::MemoryTexture {
        gdk::MemoryTexture::new(
            self.w as i32,
            self.h as i32,
            gdk::MemoryFormat::R8g8b8,
            &self.bytes,
            (self.w * 3) as usize,
        )
    }

    #[inline(always)]
    pub fn sample_rgb(&self, x: f32, y: f32) -> [f32; 3] {
        sample_rgb_slice(self.bytes.as_ref(), self.w, self.h, x, y)
    }
}

#[inline(always)]
fn sample_rgb_slice(d: &[u8], w: u32, h: u32, x: f32, y: f32) -> [f32; 3] {
    let max_x = (w as f32) - 1.0;
    let max_y = (h as f32) - 1.0;
    let cx = x.clamp(0.0, max_x);
    let cy = y.clamp(0.0, max_y);

    let x0 = cx.floor() as u32;
    let y0 = cy.floor() as u32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = cx - x0 as f32;
    let fy = cy - y0 as f32;

    let stride = (w * 3) as usize;
    let i00 = (y0 as usize) * stride + (x0 as usize) * 3;
    let i10 = (y0 as usize) * stride + (x1 as usize) * 3;
    let i01 = (y1 as usize) * stride + (x0 as usize) * 3;
    let i11 = (y1 as usize) * stride + (x1 as usize) * 3;

    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    const INV255: f32 = 1.0 / 255.0;
    [
        (d[i00] as f32 * w00 + d[i10] as f32 * w10 + d[i01] as f32 * w01 + d[i11] as f32 * w11)
            * INV255,
        (d[i00 + 1] as f32 * w00
            + d[i10 + 1] as f32 * w10
            + d[i01 + 1] as f32 * w01
            + d[i11 + 1] as f32 * w11)
            * INV255,
        (d[i00 + 2] as f32 * w00
            + d[i10 + 2] as f32 * w10
            + d[i01 + 2] as f32 * w01
            + d[i11 + 2] as f32 * w11)
            * INV255,
    ]
}

/// Three-level RGB backdrop pyramid matching MiauLauncher's `Glass.kt` (3 bytes/px, zero-copy sharp!):
/// - `sharp`: full resolution center-cropped wallpaper (shared zero-copy with `gtk4::Picture`!)
/// - `soft`: 1/3 downscale + 2 passes box blur (radius 1)
/// - `blur`: 1/8 downscale + 3 passes box blur (radius 4) + visionOS vibrancy
#[derive(Clone)]
pub struct BackdropPyramid {
    pub sharp: SharedRgbBuf,
    pub soft: RgbBuf,
    pub blur: RgbBuf,
    pub source_label: String,
}

impl BackdropPyramid {
    pub fn from_sharp(sharp: RgbBuf, source_label: String) -> Self {
        let soft = soft_of(&sharp);
        let blur = blur_of(&sharp);
        Self {
            sharp: SharedRgbBuf::from_rgb_buf(sharp),
            soft,
            blur,
            source_label,
        }
    }

    pub fn load_for_screen(w: u32, h: u32, custom_path: Option<&str>) -> Self {
        let (sharp, label) = load_sharp_for_screen(w, h, custom_path);
        Self::from_sharp(sharp, label)
    }
}

/// Loads ONLY the cropped sharp RGB wallpaper (skipping soft/blur pyramids for wallpaper-only monitors!).
pub fn load_sharp_for_screen(w: u32, h: u32, custom_path: Option<&str>) -> (RgbBuf, String) {
    if let Some(p) = custom_path {
        if let Some(cropped) = load_cropped(Path::new(p), w, h) {
            return (cropped, p.to_string());
        }
    }
    if let Some((path, cropped)) = detect_system_wallpaper_cropped(w, h) {
        return (cropped, path.display().to_string());
    }
    (paint_waves(w, h), "Ondas (generado)".to_string())
}

fn load_cropped(path: &Path, w: u32, h: u32) -> Option<RgbBuf> {
    let resolved = resolve_wallpaper_file(path)?;
    let img = image::open(resolved).ok()?;
    Some(center_crop(&img, w, h))
}

fn detect_system_wallpaper_cropped(w: u32, h: u32) -> Option<(PathBuf, RgbBuf)> {
    let (path, img) = detect_system_wallpaper()?;
    let cropped = center_crop(&img, w, h);
    drop(img);
    Some((path, cropped))
}

/// Center-crop an image to exact `w x h` dimensions (3-byte RGB8).
pub fn center_crop(src: &DynamicImage, w: u32, h: u32) -> RgbBuf {
    let w = w.max(1);
    let h = h.max(1);
    let resized = src.resize_to_fill(w, h, image::imageops::FilterType::Triangle);
    RgbBuf::from_rgb_image(resized.to_rgb8())
}

/// Resize a `SharedRgbBuf` with bilinear filtering (used for Settings preview).
pub fn scale_shared_buf(src: &SharedRgbBuf, new_w: u32, new_h: u32) -> RgbBuf {
    let new_w = new_w.max(1);
    let new_h = new_h.max(1);
    let mut out = RgbBuf::new(new_w, new_h);
    let sx = src.w as f32 / new_w as f32;
    let sy = src.h as f32 / new_h as f32;
    for y in 0..new_h {
        let fy = (y as f32 + 0.5) * sy - 0.5;
        for x in 0..new_w {
            let fx = (x as f32 + 0.5) * sx - 0.5;
            let [r, g, b] = src.sample_rgb(fx, fy);
            let idx = ((y * new_w + x) * 3) as usize;
            out.data[idx] = (r * 255.0).round().clamp(0.0, 255.0) as u8;
            out.data[idx + 1] = (g * 255.0).round().clamp(0.0, 255.0) as u8;
            out.data[idx + 2] = (b * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// Resize an `RgbBuf` with bilinear filtering.
pub fn scale_buf(src: &RgbBuf, new_w: u32, new_h: u32) -> RgbBuf {
    let new_w = new_w.max(1);
    let new_h = new_h.max(1);
    let mut out = RgbBuf::new(new_w, new_h);
    let sx = src.w as f32 / new_w as f32;
    let sy = src.h as f32 / new_h as f32;
    for y in 0..new_h {
        let fy = (y as f32 + 0.5) * sy - 0.5;
        for x in 0..new_w {
            let fx = (x as f32 + 0.5) * sx - 0.5;
            let [r, g, b] = src.sample_rgb(fx, fy);
            let idx = ((y * new_w + x) * 3) as usize;
            out.data[idx] = (r * 255.0).round().clamp(0.0, 255.0) as u8;
            out.data[idx + 1] = (g * 255.0).round().clamp(0.0, 255.0) as u8;
            out.data[idx + 2] = (b * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// Light frost blur matching `Glass.softOf` (1/3 scale, 2 box-blur passes radius 1).
pub fn soft_of(sharp: &RgbBuf) -> RgbBuf {
    let w = (sharp.w / 3).max(8);
    let h = (sharp.h / 3).max(8);
    let mut small = scale_buf(sharp, w, h);
    let mut tmp = vec![0u8; small.data.len()];
    for _ in 0..2 {
        box_blur_rgb(&mut small.data, &mut tmp, w as usize, h as usize, 1);
    }
    small
}

/// Heavy frosted blur + vibrancy matching `Glass.makeBlur`.
pub fn blur_of(sharp: &RgbBuf) -> RgbBuf {
    let w = (sharp.w / 8).max(8);
    let h = (sharp.h / 8).max(8);
    let mut small = scale_buf(sharp, w, h);
    let mut tmp = vec![0u8; small.data.len()];
    for _ in 0..3 {
        box_blur_rgb(&mut small.data, &mut tmp, w as usize, h as usize, 4);
    }
    for px in small.data.chunks_exact_mut(3) {
        let r = px[0] as f32 / 255.0;
        let g = px[1] as f32 / 255.0;
        let b = px[2] as f32 / 255.0;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let sat = 1.45;
        let r = ((luma + (r - luma) * sat) * 1.04 + 6.0 / 255.0).clamp(0.0, 1.0);
        let g = ((luma + (g - luma) * sat) * 1.04 + 6.0 / 255.0).clamp(0.0, 1.0);
        let b = ((luma + (b - luma) * sat) * 1.04 + 6.0 / 255.0).clamp(0.0, 1.0);
        px[0] = (r * 255.0).round() as u8;
        px[1] = (g * 255.0).round() as u8;
        px[2] = (b * 255.0).round() as u8;
    }
    small
}

fn box_blur_rgb(px: &mut [u8], tmp: &mut [u8], w: usize, h: usize, r: usize) {
    let div = (2 * r + 1) as i32;
    let inv_div = ((1 << 16) + div / 2) / div;
    let r_i = r as i32;
    let w_i = w as i32;
    let h_i = h as i32;

    for y in 0..h {
        let mut sr = 0i32;
        let mut sg = 0i32;
        let mut sb = 0i32;
        let row = y * w;
        for i in -r_i..=r_i {
            let cx = i.clamp(0, w_i - 1) as usize;
            let idx = (row + cx) * 3;
            sr += px[idx] as i32;
            sg += px[idx + 1] as i32;
            sb += px[idx + 2] as i32;
        }
        for x in 0..w {
            let out_idx = (row + x) * 3;
            tmp[out_idx] = ((sr * inv_div) >> 16) as u8;
            tmp[out_idx + 1] = ((sg * inv_div) >> 16) as u8;
            tmp[out_idx + 2] = ((sb * inv_div) >> 16) as u8;

            let ax = (x as i32 - r_i).clamp(0, w_i - 1) as usize;
            let bx = (x as i32 + r_i + 1).clamp(0, w_i - 1) as usize;
            let ai = (row + ax) * 3;
            let bi = (row + bx) * 3;
            sr += px[bi] as i32 - px[ai] as i32;
            sg += px[bi + 1] as i32 - px[ai + 1] as i32;
            sb += px[bi + 2] as i32 - px[ai + 2] as i32;
        }
    }

    for x in 0..w {
        let mut sr = 0i32;
        let mut sg = 0i32;
        let mut sb = 0i32;
        for i in -r_i..=r_i {
            let cy = i.clamp(0, h_i - 1) as usize;
            let idx = (cy * w + x) * 3;
            sr += tmp[idx] as i32;
            sg += tmp[idx + 1] as i32;
            sb += tmp[idx + 2] as i32;
        }
        for y in 0..h {
            let out_idx = (y * w + x) * 3;
            px[out_idx] = ((sr * inv_div) >> 16) as u8;
            px[out_idx + 1] = ((sg * inv_div) >> 16) as u8;
            px[out_idx + 2] = ((sb * inv_div) >> 16) as u8;

            let ay = (y as i32 - r_i).clamp(0, h_i - 1) as usize;
            let by = (y as i32 + r_i + 1).clamp(0, h_i - 1) as usize;
            let ai = (ay * w + x) * 3;
            let bi = (by * w + x) * 3;
            sr += tmp[bi] as i32 - tmp[ai] as i32;
            sg += tmp[bi + 1] as i32 - tmp[ai + 1] as i32;
            sb += tmp[bi + 2] as i32 - tmp[ai + 2] as i32;
        }
    }
}

pub fn detect_system_wallpaper() -> Option<(PathBuf, DynamicImage)> {
    if let Some(cfg_dir) = dirs::config_dir() {
        let plasma_rc = cfg_dir.join("plasma-org.kde.plasma.desktop-appletsrc");
        if let Ok(text) = fs::read_to_string(&plasma_rc) {
            let mut candidates = Vec::new();
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("Image=") {
                    if !rest.trim().is_empty() {
                        candidates.push(path_from_uri(rest.trim()));
                    }
                }
            }
            for cand in candidates.into_iter().rev() {
                if let Some(resolved) = resolve_wallpaper_file(&cand) {
                    if let Ok(img) = image::open(&resolved) {
                        return Some((resolved, img));
                    }
                }
            }
        }

        let hyprpaper = cfg_dir.join("hypr/hyprpaper.conf");
        if let Ok(text) = fs::read_to_string(&hyprpaper) {
            for line in text.lines() {
                let t = line.trim();
                if let Some(rest) = t.strip_prefix("preload") {
                    if let Some((_, rhs)) = rest.split_once('=') {
                        let p = expand_tilde(rhs.trim());
                        if let Some(resolved) = resolve_wallpaper_file(&p) {
                            if let Ok(img) = image::open(&resolved) {
                                return Some((resolved, img));
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// Accepts a plain path or a `file://` URI (decoding `%20`, `%C3%B1`...).
pub fn path_from_uri(s: &str) -> PathBuf {
    if s.starts_with("file://") {
        if let Some(p) = gtk4::gio::prelude::FileExt::path(&gtk4::gio::File::for_uri(s)) {
            return p;
        }
    }
    PathBuf::from(s)
}

fn expand_tilde(s: &str) -> PathBuf {
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(s)
}

fn resolve_wallpaper_file(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    if path.is_dir() {
        let images_dir = path.join("contents/images");
        let search_dir = if images_dir.is_dir() {
            images_dir
        } else {
            path.to_path_buf()
        };
        let mut best: Option<(u64, PathBuf)> = None;
        if let Ok(entries) = fs::read_dir(search_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                    let ext_l = ext.to_lowercase();
                    if matches!(ext_l.as_str(), "png" | "jpg" | "jpeg" | "webp") {
                        let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                        if best.as_ref().map(|(bs, _)| size > *bs).unwrap_or(true) {
                            best = Some((size, p));
                        }
                    }
                }
            }
        }
        return best.map(|(_, p)| p);
    }
    None
}

// ------------------------------------------------------------------ procedural preview backdrops

pub fn paint_grid(w: u32, h: u32) -> RgbBuf {
    let mut buf = RgbBuf::new(w, h);
    let wf = w as f32;
    let hf = h as f32;
    let step = 46.0f32;

    for y in 0..h {
        let yf = y as f32;
        for x in 0..w {
            let xf = x as f32;
            let t = ((xf / wf) + (yf / hf)) * 0.5;
            let mut r = lerp(237.0, 142.0, t);
            let mut g = lerp(238.0, 149.0, t);
            let mut b = lerp(242.0, 162.0, t);

            let gx = ((xf - step * 0.5).rem_euclid(step) - step * 0.5).abs();
            let gy = ((yf - step * 0.5).rem_euclid(step) - step * 0.5).abs();
            if gx < 0.7 || gy < 0.7 {
                let a = 0x55 as f32 / 255.0;
                r = lerp(r, 48.0, a);
                g = lerp(g, 53.0, a);
                b = lerp(b, 64.0, a);
            }

            if inside_round_rect(xf, yf, -20.0, hf * 0.62, wf + 40.0, 40.0, 20.0) {
                let [rr, rg, rb] = rainbow_color((xf / wf).clamp(0.0, 1.0));
                r = rr;
                g = rg;
                b = rb;
            }
            if inside_round_rect(xf, yf, wf * 0.08, hf * 0.18, wf * 0.40, 56.0, 28.0) {
                r = 76.0;
                g = 200.0;
                b = 90.0;
            }
            if inside_round_rect(xf, yf, wf * 0.62, hf * 0.20, wf * 0.48, 22.0, 11.0) {
                r = 59.0;
                g = 140.0;
                b = 240.0;
            }

            let idx = ((y * w + x) * 3) as usize;
            buf.data[idx] = r.round().clamp(0.0, 255.0) as u8;
            buf.data[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            buf.data[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
        }
    }
    buf
}

pub fn paint_waves(w: u32, h: u32) -> RgbBuf {
    let mut buf = RgbBuf::new(w, h);
    let wf = w as f32;
    let hf = h as f32;
    let cols: [[f32; 3]; 4] = [
        [30.0, 79.0, 224.0],
        [58.0, 123.0, 255.0],
        [156.0, 194.0, 255.0],
        [14.0, 47.0, 168.0],
    ];

    for y in 0..h {
        let yf = y as f32;
        let ty = yf / hf;
        let bg_r = lerp(220.0, 185.0, ty);
        let bg_g = lerp(230.0, 201.0, ty);
        let bg_b = lerp(250.0, 242.0, ty);

        for x in 0..w {
            let xf = x as f32;
            let mut r = bg_r;
            let mut g = bg_g;
            let mut b = bg_b;

            for k in 0..4usize {
                let kf = k as f32;
                let amp = hf * (0.10 + 0.04 * kf);
                let base = hf * (0.38 + 0.12 * kf);
                let ph = kf * 0.9;
                let curve_y = base + amp * ((xf / wf) * 6.2 + ph).sin();
                let half_w = (26.0 - kf * 5.0) * 0.5;
                let dist = (yf - curve_y).abs();
                if dist < half_w + 1.5 {
                    let alpha = (half_w + 1.0 - dist).clamp(0.0, 1.0);
                    let tx = (xf / wf).clamp(0.0, 1.0);
                    let c0 = cols[k];
                    let c1 = cols[(k + 1) % 4];
                    let cr = lerp(c0[0], c1[0], tx);
                    let cg = lerp(c0[1], c1[1], tx);
                    let cb = lerp(c0[2], c1[2], tx);
                    r = lerp(r, cr, alpha);
                    g = lerp(g, cg, alpha);
                    b = lerp(b, cb, alpha);
                }
            }

            let idx = ((y * w + x) * 3) as usize;
            buf.data[idx] = r.round().clamp(0.0, 255.0) as u8;
            buf.data[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            buf.data[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
        }
    }
    buf
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn rainbow_color(t: f32) -> [f32; 3] {
    const STOPS: [[f32; 3]; 6] = [
        [47.0, 180.0, 240.0],
        [122.0, 77.0, 224.0],
        [224.0, 77.0, 176.0],
        [240.0, 74.0, 58.0],
        [240.0, 210.0, 58.0],
        [94.0, 211.0, 106.0],
    ];
    let scaled = t * (STOPS.len() - 1) as f32;
    let i = (scaled.floor() as usize).min(STOPS.len() - 2);
    let f = scaled - i as f32;
    [
        lerp(STOPS[i][0], STOPS[i + 1][0], f),
        lerp(STOPS[i][1], STOPS[i + 1][1], f),
        lerp(STOPS[i][2], STOPS[i + 1][2], f),
    ]
}

fn inside_round_rect(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> bool {
    let r = r.min(w * 0.5).min(h * 0.5);
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let qx = (px - cx).abs() - (w * 0.5 - r);
    let qy = (py - cy).abs() - (h * 0.5 - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r <= 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_and_paths() {
        assert_eq!(path_from_uri("file:///home/a/mi%20foto%C3%B1.png"), PathBuf::from("/home/a/mi fotoñ.png"));
        assert_eq!(path_from_uri("/usr/share/100%25.png"), PathBuf::from("/usr/share/100%25.png"));
    }
}
