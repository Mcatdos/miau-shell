//! Opens pictures. The common formats are read here; the rest go through the loaders of the system, and
//! those nobody else knows (Photoshop, Krita, camera raws) give the finished picture they carry inside.

use super::meta::{self, Exif};
use super::pixels::Pixels;
use gtk4::{gdk, gdk_pixbuf, glib};
use image::{AnimationDecoder, ImageDecoder, ImageFormat};
use std::io::{BufReader, Cursor};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver};
use std::time::Duration;

pub struct Opened {
    pub pixels: Pixels,
    /// What it measures; a drawing without pixels has been given some.
    pub natural: (usize, usize),
    /// "JPEG", "PNG"...
    pub format: String,
    pub animated: bool,
    pub alpha: bool,
    pub exif: Option<Exif>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Picture,
    Video,
}

const PICTURES: &[&str] = &[
    "png", "apng", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "bmp", "dib", "ico", "cur", "tif", "tiff", "tga", "pbm", "pgm", "ppm", "pnm", "qoi", "hdr",
    "svg", "svgz", "avif", "heic", "heif", "jxl", "psd", "psb", "ora", "kra", "xcf", "dds", "exr", "jp2", "j2k", "eps", "xpm", "xbm", "icns", "pcx",
    "cr2", "cr3", "nef", "arw", "dng", "raf", "rw2", "orf", "pef", "srw",
];
const RAWS: &[&str] = &["cr2", "cr3", "nef", "arw", "dng", "raf", "rw2", "orf", "pef", "srw"];
const VIDEOS: &[&str] = &["mp4", "m4v", "mkv", "webm", "mov", "avi", "mpg", "mpeg", "ogv", "3gp", "wmv", "flv", "ts", "m2ts"];

pub fn extension(file: &Path) -> String {
    file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn kind(file: &Path) -> Option<Kind> {
    let e = extension(file);
    if PICTURES.contains(&e.as_str()) {
        Some(Kind::Picture)
    } else if VIDEOS.contains(&e.as_str()) {
        Some(Kind::Video)
    } else {
        None
    }
}

/// Whether what is drawn can be written back to the same file.
pub fn can_be_saved(file: &Path) -> bool {
    matches!(extension(file).as_str(), "png" | "jpg" | "jpeg" | "jpe" | "jfif" | "webp" | "bmp" | "tif" | "tiff" | "tga" | "qoi")
}

/// Side given to a drawing without pixels.
const DRAWING: usize = 2048;

pub fn open(file: &Path) -> Result<Opened, String> {
    let ext = extension(file);
    let failed = |e: &dyn std::fmt::Display| format!("No se pudo abrir: {e}");
    if matches!(ext.as_str(), "svg" | "svgz") {
        return drawing(file, DRAWING).ok_or_else(|| "Este dibujo tiene un error".into());
    }
    let data = std::fs::read(file).map_err(|e| failed(&e))?;
    if data.is_empty() {
        return Err("El archivo está vacío".into());
    }
    let format = image::guess_format(&data).ok().or_else(|| match ext.as_str() {
        "tga" => Some(ImageFormat::Tga),
        _ => None,
    });
    // A raw is a TIFF too, but with the picture of the sensor
    if let Some(format) = format.filter(|_| !RAWS.contains(&ext.as_str())) {
        if let Some(done) = known(&data, format) {
            return Ok(done);
        }
    }
    if data.starts_with(b"8BPS") {
        if let Some(pixels) = photoshop(&data) {
            return Ok(plain(pixels, "PSD", meta::exif_anywhere(&data)));
        }
    }
    if matches!(ext.as_str(), "ora" | "kra") {
        for inside in ["mergedimage.png", "preview.png", "Thumbnails/thumbnail.png"] {
            if let Some(img) = from_zip(file, inside).and_then(|png| image::load_from_memory(&png).ok()) {
                return Ok(plain(Pixels::from_image(img), &ext.to_uppercase(), None));
            }
        }
    }
    if RAWS.contains(&ext.as_str()) {
        if let Some((pixels, exif)) = inside_raw(&data) {
            return Ok(plain(pixels, &format!("RAW {}", ext.to_uppercase()), exif));
        }
    }
    let exif = meta::exif_anywhere(&data);
    drop(data);
    let name = if ext.is_empty() { "Imagen".to_string() } else { ext.to_uppercase() };
    // These already come straight
    if let Some(pixels) = gdk_pixbuf::Pixbuf::from_file(file).ok().and_then(|p| from_pixbuf(&p)) {
        return Ok(plain(pixels, &name, exif));
    }
    converted(file).map(|p| plain(p, &name, exif)).ok_or_else(|| "No reconozco este formato, o el archivo está dañado".into())
}

/// A small copy. For photos, which are most, it needs half the memory of opening them.
pub fn small(file: &Path, side: usize) -> Option<Pixels> {
    let ext = extension(file);
    if matches!(ext.as_str(), "svg" | "svgz") {
        return Some(drawing(file, side)?.pixels);
    }
    if let Some(p) = small_jpeg(file, side) {
        return Some(p);
    }
    let data = std::fs::read(file).ok()?;
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        if let Ok(image::DynamicImage::ImageRgb8(img)) = image::load_from_memory_with_format(&data, ImageFormat::Jpeg) {
            let exif = meta::exif_of_jpeg(&data);
            drop(data);
            let p = Pixels::shrunk_from_rgb(&img, img.width() as usize, img.height() as usize, side);
            let orientation = exif.map_or(1, |e| e.orientation());
            return Some(super::shape::Geometry { orientation, ..Default::default() }.apply(p));
        }
        return None;
    }
    drop(data);
    Some(open(file).ok()?.pixels.shrunk(side))
}

/// A JPEG can be opened directly at an eighth, a quarter or half of its size, ten times faster. The program
/// that knows how comes with the library that GTK itself uses.
fn small_jpeg(file: &Path, side: usize) -> Option<Pixels> {
    let mut from = BufReader::with_capacity(4096, std::fs::File::open(file).ok()?);
    let (w, h) = size_of_jpeg(&mut from)?;
    let part = [8, 4, 2].into_iter().find(|k| (w.max(h) / k) as usize >= side)?;
    let out = Command::new("djpeg").args(["-scale", &format!("1/{part}"), "-ppm"]).arg(file).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let (w, h, pixels) = ppm(&out.stdout)?;
    let mut head = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(file).ok()?, 256 << 10), &mut head).ok()?;
    let orientation = meta::exif_of_jpeg(&head).map_or(1, |e| e.orientation());
    Some(super::shape::Geometry { orientation, ..Default::default() }.apply(Pixels::shrunk_from_rgb(pixels, w, h, side)))
}

/// Width, height and colors: "P6 640 480 255" and then the pixels.
fn ppm(data: &[u8]) -> Option<(usize, usize, &[u8])> {
    let mut at = data.starts_with(b"P6").then_some(2)?;
    let mut number = || {
        while data.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        let from = at;
        while data.get(at)?.is_ascii_digit() {
            at += 1;
        }
        std::str::from_utf8(&data[from..at]).ok()?.parse::<usize>().ok()
    };
    let (w, h, most) = (number()?, number()?, number()?);
    let pixels = data.get(at + 1..at + 1 + w.checked_mul(h)?.checked_mul(3)?)?;
    (most == 255 && w > 0 && h > 0).then_some((w, h, pixels))
}

fn plain(pixels: Pixels, format: &str, exif: Option<Exif>) -> Opened {
    Opened { natural: (pixels.w, pixels.h), alpha: pixels.has_alpha(), format: format.into(), animated: false, exif, pixels }
}

fn known(data: &[u8], format: ImageFormat) -> Option<Opened> {
    let mut reader = image::ImageReader::with_format(Cursor::new(data), format);
    // Panoramas are big: the usual limit is 512 MB
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(2 << 30);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let exif = decoder.exif_metadata().ok().flatten().and_then(|e| Exif::new(&e));
    let profile = decoder.icc_profile().ok().flatten();
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(o) = exif.as_ref().and_then(|e| image::metadata::Orientation::from_exif(e.orientation())) {
        img.apply_orientation(o);
    }
    let mut pixels = Pixels::from_image(img);
    if let Some(profile) = profile {
        to_screen_colors(&mut pixels, &profile);
    }
    let name = match format {
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::WebP => "WebP",
        ImageFormat::Tiff => "TIFF",
        ImageFormat::Pnm => "PNM",
        ImageFormat::Hdr => "HDR",
        other => &other.extensions_str()[0].to_uppercase(),
    };
    let mut out = plain(pixels, name, exif);
    out.animated = is_animated(data, format);
    Some(out)
}

fn is_animated(data: &[u8], format: ImageFormat) -> bool {
    match format {
        ImageFormat::Gif => image::codecs::gif::GifDecoder::new(Cursor::new(data)).is_ok_and(|d| d.into_frames().take(2).filter(Result::is_ok).count() > 1),
        ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(data)).is_ok_and(|d| d.has_animation()),
        ImageFormat::Png => image::codecs::png::PngDecoder::new(Cursor::new(data)).is_ok_and(|d| d.is_apng().unwrap_or(false)),
        _ => false,
    }
}

/// Pictures made for other kinds of screens, with the colors of this one.
fn to_screen_colors(p: &mut Pixels, profile: &[u8]) {
    use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};
    let Ok(from) = ColorProfile::new_from_slice(profile) else {
        return;
    };
    // The most common one is already this one
    let srgb = ColorProfile::new_srgb();
    let close = |a: &moxcms::Xyzd, b: &moxcms::Xyzd| (a.x - b.x).abs() < 0.004 && (a.y - b.y).abs() < 0.004 && (a.z - b.z).abs() < 0.004;
    let same = close(&from.red_colorant, &srgb.red_colorant) && close(&from.green_colorant, &srgb.green_colorant) && close(&from.blue_colorant, &srgb.blue_colorant);
    if from.color_space != DataColorSpace::Rgb || same {
        return;
    }
    let Ok(change) = from.create_transform_8bit(Layout::Rgba, &srgb, Layout::Rgba, TransformOptions::default()) else {
        return;
    };
    super::pixels::rows(&mut p.data, p.w * 4, |_, line| {
        let before = line.to_vec();
        let _ = change.transform(&before, line);
    });
}

pub fn from_pixbuf(p: &gdk_pixbuf::Pixbuf) -> Option<Pixels> {
    let (w, h, stride, n) = (p.width() as usize, p.height() as usize, p.rowstride() as usize, p.n_channels() as usize);
    let bytes = p.read_pixel_bytes();
    let mut data = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let line = bytes.get(y * stride..y * stride + w * n)?;
        if n == 4 {
            data.extend_from_slice(line);
        } else {
            line.chunks_exact(3).for_each(|c| data.extend_from_slice(&[c[0], c[1], c[2], 255]));
        }
    }
    Some(Pixels { w, h, data })
}

/// An SVG, with its longest side as asked.
pub fn drawing(file: &Path, side: usize) -> Option<Opened> {
    let (_, w, h) = gdk_pixbuf::Pixbuf::file_info(file)?;
    let (w, h) = (w.max(1), h.max(1));
    let k = side as f64 / w.max(h) as f64;
    let size = |v: i32| (v as f64 * k).round().max(1.0) as i32;
    let pixbuf = gdk_pixbuf::Pixbuf::from_file_at_scale(file, size(w), size(h), true).ok()?;
    let mut out = plain(from_pixbuf(&pixbuf)?, "SVG", None);
    out.natural = (w as usize, h as usize);
    Some(out)
}

/// One file of a zip. `bsdtar` comes with pacman.
fn from_zip(file: &Path, inside: &str) -> Option<Vec<u8>> {
    let run = |program: &str, before: &[&str]| {
        let out = Command::new(program).args(before).arg(file).arg(inside).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    };
    run("bsdtar", &["-xOf"]).or_else(|| run("unzip", &["-p"]))
}

/// The last resort: ImageMagick knows almost everything.
fn converted(file: &Path) -> Option<Pixels> {
    let mut first = file.as_os_str().to_owned();
    first.push("[0]");
    let out = Command::new("magick").arg(first).args(["-auto-orient", "png:-"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    image::load_from_memory(&out.stdout).ok().map(Pixels::from_image)
}

/// The finished picture that Photoshop leaves at the end of the file.
fn photoshop(d: &[u8]) -> Option<Pixels> {
    let short = |at: usize| Some(u16::from_be_bytes(d.get(at..at + 2)?.try_into().ok()?) as usize);
    let long = |at: usize| Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize);
    let big = short(4)? == 2;
    let (channels, h, w, depth, mode) = (short(12)?, long(14)?, long(18)?, short(22)?, short(24)?);
    if !matches!(depth, 8 | 16) || !matches!(mode, 1 | 3) || w == 0 || h == 0 || w.checked_mul(h)? > 400_000_000 {
        return None;
    }
    let mut at = 26;
    at += 4 + long(at)?;
    at += 4 + long(at)?;
    // The layers. Their first transparency tells whether the fourth channel is one
    let layers = if big { (long(at)? << 32) + long(at + 4)? } else { long(at)? };
    let head = at + if big { 8 } else { 4 };
    let see_through = layers > 0 && d.get(head + if big { 8 } else { 4 }).is_some_and(|b| b & 0x80 != 0);
    at = head.checked_add(layers)?;
    let packed = short(at)?;
    at += 2;
    let step = depth / 8;
    let used = if mode == 1 { 1 } else { 3 };
    let read = channels.min(if see_through { used + 1 } else { used });
    let mut planes: Vec<Vec<u8>> = Vec::new();
    match packed {
        0 => {
            for c in 0..read {
                let start = at + c * w * h * step;
                planes.push(d.get(start..start + w * h * step)?.iter().step_by(step).copied().collect());
            }
        }
        1 => {
            let size = if big { 4 } else { 2 };
            let mut data = at + channels * h * size;
            for c in 0..read {
                let mut plane = Vec::with_capacity(w * h);
                for y in 0..h {
                    let place = at + (c * h + y) * size;
                    let length = if big { long(place)? } else { short(place)? };
                    let line = unpack(d.get(data..data + length)?, w * step);
                    plane.extend(line.iter().step_by(step));
                    data += length;
                }
                planes.push(plane);
            }
        }
        _ => return None,
    }
    let mut out = Pixels::new(w, h);
    for (i, px) in out.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let c = |n: usize| planes[n].get(i).copied().unwrap_or(0);
        *px = if used == 1 { [c(0), c(0), c(0), 255] } else { [c(0), c(1), c(2), 255] };
        if read > used {
            px[3] = c(used);
            // It is painted over white
            if px[3] > 0 {
                let a = px[3] as i32;
                for v in &mut px[..3] {
                    *v = (((*v as i32 - 255) * 255 + 255 * a) / a).clamp(0, 255) as u8;
                }
            }
        }
    }
    Some(out)
}

/// "PackBits": repeated bytes are written once.
fn unpack(from: &[u8], size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(size);
    let mut i = 0;
    while i < from.len() && out.len() < size {
        let n = from[i] as i8 as i32;
        i += 1;
        if n >= 0 {
            let end = (i + n as usize + 1).min(from.len());
            out.extend_from_slice(&from[i..end]);
            i = end;
        } else if n > -128 {
            let Some(b) = from.get(i) else { break };
            out.extend(std::iter::repeat_n(*b, (1 - n) as usize));
            i += 1;
        }
    }
    out.resize(size, 0);
    out
}

/// Cameras put a finished JPEG inside of the raw, usually as big as the picture.
fn inside_raw(d: &[u8]) -> Option<(Pixels, Option<Exif>)> {
    let mut best: Option<(usize, usize)> = None;
    for at in d.windows(3).enumerate().filter(|(_, w)| *w == [0xFF, 0xD8, 0xFF]).map(|(i, _)| i).take(40) {
        let size = image::ImageReader::with_format(Cursor::new(&d[at..]), ImageFormat::Jpeg).into_dimensions();
        if let Ok((w, h)) = size {
            let area = w as usize * h as usize;
            if best.is_none_or(|b| area > b.1) {
                best = Some((at, area));
            }
        }
    }
    let (at, area) = best?;
    if area < 640 * 480 {
        return None;
    }
    let mut img = image::load_from_memory_with_format(&d[at..], ImageFormat::Jpeg).ok()?;
    let exif = Exif::new(&d[..d.len().min(1 << 20)]).or_else(|| meta::exif_of_jpeg(&d[at..]));
    if let Some(o) = exif.as_ref().and_then(|e| image::metadata::Orientation::from_exif(e.orientation())) {
        img.apply_orientation(o);
    }
    Some((Pixels::from_image(img), exif))
}

/// Width and height of a JPEG, reading only the beginning of each block: a gallery asks for hundreds.
fn size_of_jpeg(from: &mut (impl std::io::Read + std::io::Seek)) -> Option<(u32, u32)> {
    let mut two = [0u8; 2];
    from.read_exact(&mut two).ok()?;
    if two != [0xFF, 0xD8] {
        return None;
    }
    let mut turned = false;
    loop {
        from.read_exact(&mut two).ok()?;
        while two[1] == 0xFF {
            from.read_exact(&mut two[1..]).ok()?;
        }
        let marker = two[1];
        from.read_exact(&mut two).ok()?;
        let length = (u16::from_be_bytes(two) as usize).checked_sub(2)?;
        match marker {
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                let mut b = [0u8; 5];
                from.read_exact(&mut b).ok()?;
                let (h, w) = (u16::from_be_bytes([b[1], b[2]]) as u32, u16::from_be_bytes([b[3], b[4]]) as u32);
                return (w > 0 && h > 0).then_some(if turned { (h, w) } else { (w, h) });
            }
            0xE1 => {
                let mut block = vec![0u8; length];
                from.read_exact(&mut block).ok()?;
                turned |= block.starts_with(b"Exif\0\0") && Exif::new(&block).is_some_and(|e| e.orientation() > 4);
            }
            0xD9 | 0xDA => return None,
            _ => {
                from.seek_relative(length as i64).ok()?;
            }
        }
    }
}

/// Width and height without opening it all, already straight.
pub fn size_of(file: &Path) -> Option<(u32, u32)> {
    let ext = extension(file);
    if let Some(size) = size_of_jpeg(&mut BufReader::with_capacity(4096, std::fs::File::open(file).ok()?)) {
        return Some(size);
    }
    let reader = image::ImageReader::new(BufReader::new(std::fs::File::open(file).ok()?)).with_guessed_format().ok()?;
    if reader.format().is_some() && !RAWS.contains(&ext.as_str()) {
        let mut decoder = reader.into_decoder().ok()?;
        let (w, h) = decoder.dimensions();
        let turned = decoder.exif_metadata().ok().flatten().and_then(|e| Exif::new(&e)).is_some_and(|e| e.orientation() > 4);
        return Some(if turned { (h, w) } else { (w, h) });
    }
    None
}

pub struct Frame {
    pub texture: gdk::Texture,
    pub lasts: Duration,
}

/// The frames of an animation, over and over. Only two wait in memory; it ends when nobody listens.
pub fn play(file: &Path) -> Receiver<Frame> {
    let (send, receive) = sync_channel(2);
    let file = file.to_path_buf();
    std::thread::spawn(move || {
        let Ok(data) = std::fs::read(&file) else { return };
        let data = glib::Bytes::from_owned(data);
        loop {
            let from = Cursor::new(data.clone());
            let frames = match image::guess_format(&data) {
                Ok(ImageFormat::Gif) => image::codecs::gif::GifDecoder::new(from).ok().map(|d| d.into_frames()),
                Ok(ImageFormat::WebP) => image::codecs::webp::WebPDecoder::new(from).ok().map(|d| d.into_frames()),
                Ok(ImageFormat::Png) => image::codecs::png::PngDecoder::new(from).and_then(|d| d.apng()).ok().map(|d| d.into_frames()),
                _ => None,
            };
            let mut shown = 0;
            for frame in frames.into_iter().flatten().map_while(Result::ok) {
                let (n, d) = frame.delay().numer_denom_ms();
                // Browsers slow down the ones that say nothing, and so are they made
                let ms = Some(n / d.max(1)).filter(|ms| *ms > 10).unwrap_or(100);
                let pixels = Pixels::from_image(frame.into_buffer().into());
                shown += 1;
                if send.send(Frame { texture: pixels.into_texture().into(), lasts: Duration::from_millis(ms as u64) }).is_err() {
                    return;
                }
            }
            if shown < 2 {
                return;
            }
        }
    });
    receive
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photoshop_files() {
        let mut d = b"8BPS\0\x01\0\0\0\0\0\0".to_vec();
        d.extend([0, 3]);
        d.extend(2u32.to_be_bytes());
        d.extend(4u32.to_be_bytes());
        d.extend([0, 8, 0, 3]);
        d.extend([0; 12]);
        let mut packed = d.clone();
        d.extend([0, 0]);
        d.extend([10; 8]);
        d.extend([20; 8]);
        d.extend([1, 2, 3, 4, 5, 6, 7, 8]);
        let p = photoshop(&d).unwrap();
        assert_eq!((p.w, p.h, p.at(1, 1)), (4, 2, [10, 20, 6, 255]));
        packed.extend([0, 1]);
        packed.extend([0, 2, 0, 2, 0, 2, 0, 2, 0, 5, 0, 3]);
        packed.extend([0xFD, 10, 0xFD, 11, 0xFD, 20, 0xFD, 21, 3, 1, 2, 3, 4, 0xFD, 9, 0]);
        let p = photoshop(&packed).unwrap();
        assert_eq!((p.at(2, 0), p.at(3, 1)), ([10, 20, 3, 255], [11, 21, 9, 255]));
        for end in 0..packed.len() {
            let _ = photoshop(&packed[..end]);
        }
    }

    #[test]
    fn size_of_a_jpeg_from_its_beginning() {
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::new(37, 21).write_to(&mut out, ImageFormat::Jpeg).unwrap();
        let plain = out.into_inner();
        assert_eq!(size_of_jpeg(&mut Cursor::new(&plain)), Some((37, 21)));
        let turned = meta::turned(&plain, 6);
        assert_eq!(size_of_jpeg(&mut Cursor::new(&turned)), Some((21, 37)));
        for end in 0..200 {
            let _ = size_of_jpeg(&mut Cursor::new(&turned[..end]));
        }
    }

    #[test]
    fn pictures_from_another_program() {
        assert_eq!(ppm(b"P6\n2 1\n255\nabcdef"), Some((2, 1, &b"abcdef"[..])));
        assert_eq!(ppm(b"P6\n2 1\n255\nabcde"), None);
        assert_eq!(ppm(b"P5\n2 1\n255\nab"), None);
        assert_eq!(ppm(b"P6\n2"), None);
    }

    #[test]
    fn kinds() {
        assert_eq!(kind(Path::new("/a/Foto.JPG")), Some(Kind::Picture));
        assert_eq!(kind(Path::new("/a/v.mkv")), Some(Kind::Video));
        assert_eq!(kind(Path::new("/a/nota.txt")), None);
        assert!(can_be_saved(Path::new("a.jpeg")) && !can_be_saved(Path::new("a.psd")));
    }
}
