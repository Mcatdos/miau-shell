//! Writes pictures. The file that was there is only replaced once the new one is complete, and keeps its
//! stars, labels and camera data.

use super::decode::extension;
use super::meta::{self, Exif, Turn};
use super::native;
use super::pixels::Pixels;
use super::shape::Geometry;
use image::ExtendedColorType::{Rgb8, Rgba8};
use image::ImageEncoder;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Formats to choose from. The last ones need ImageMagick.
pub const FORMATS: [(&str, &str); 7] =
    [("png", "PNG"), ("jpg", "JPEG"), ("webp", "WebP"), ("bmp", "BMP"), ("tiff", "TIFF"), ("avif", "AVIF"), ("jxl", "JPEG XL")];

pub fn formats() -> Vec<(&'static str, &'static str)> {
    let more = crate::tools::has("magick");
    FORMATS.into_iter().filter(|(e, _)| more || !matches!(*e, "avif" | "jxl")).collect()
}

fn opaque(p: &Pixels) -> Vec<u8> {
    p.data
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|c| {
            let a = c[3] as u32;
            // Over white, like paper
            [c[0], c[1], c[2]].map(|v| ((v as u32 * a + 255 * (255 - a)) / 255) as u8)
        })
        .collect()
}

/// `quality` goes from 1 to 100. What can be kept without losing anything is, at 100.
pub fn encode(p: &Pixels, format: &str, quality: u8, exif: Option<&Exif>) -> Result<Vec<u8>, String> {
    let (w, h) = (p.w as u32, p.h as u32);
    let mut out = Vec::new();
    let failed = |e: image::ImageError| format!("No se pudo guardar: {e}");
    match format {
        "jpg" | "jpeg" | "jpe" | "jfif" => {
            let rgb = opaque(p);
            let four = |rgb: &[u8]| rgb.as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect::<Vec<u8>>();
            // The colors of what is drawn need more care than the ones of a photo
            out = match native::to_jpeg(&if p.has_alpha() { four(&rgb) } else { p.data.clone() }, (p.w, p.h), quality, quality >= 90) {
                Some(done) => done,
                None => {
                    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode(&rgb, w, h, Rgb8).map_err(failed)?;
                    out
                }
            };
            if let Some(e) = exif {
                out = meta::with_exif(&out, &e.straight());
            }
        }
        "webp" if quality < 100 && exif.is_none() => match native::to_webp(p, quality) {
            Some(done) => out = done,
            None => return encode(p, format, 100, exif),
        },
        "webp" if quality < 100 => out = magick(p, format, quality, exif).or_else(|_| encode(p, format, 100, exif))?,
        "png" | "webp" | "bmp" | "tif" | "tiff" | "tga" | "qoi" | "ppm" => {
            let rgb;
            let (data, color) = if p.has_alpha() && format != "ppm" {
                (&p.data[..], Rgba8)
            } else {
                rgb = opaque(p);
                (&rgb[..], Rgb8)
            };
            let mut to = std::io::Cursor::new(&mut out);
            match format {
                "png" => {
                    let mut e = image::codecs::png::PngEncoder::new(&mut to);
                    if let Some(x) = exif {
                        let _ = e.set_exif_metadata(x.straight());
                    }
                    e.write_image(data, w, h, color)
                }
                "webp" => image::codecs::webp::WebPEncoder::new_lossless(&mut to).write_image(data, w, h, color),
                "bmp" => image::codecs::bmp::BmpEncoder::new(&mut to).write_image(data, w, h, color),
                "tga" => image::codecs::tga::TgaEncoder::new(&mut to).write_image(data, w, h, color),
                "qoi" => image::codecs::qoi::QoiEncoder::new(&mut to).write_image(data, w, h, color),
                "ppm" => image::codecs::pnm::PnmEncoder::new(&mut to).write_image(data, w, h, color),
                _ => image::codecs::tiff::TiffEncoder::new(&mut to).write_image(data, w, h, color),
            }
            .map_err(failed)?;
        }
        "gif" => {
            let size = |v: usize| u16::try_from(v).map_err(|_| "Es demasiado grande para un GIF".to_string());
            let (w, h) = (size(p.w)?, size(p.h)?);
            let frame = gif::Frame::from_rgba_speed(w, h, &mut p.data.clone(), 8);
            let mut e = gif::Encoder::new(&mut out, w, h, &[]).map_err(|e| e.to_string())?;
            e.write_frame(&frame).map_err(|e| e.to_string())?;
            drop(e);
        }
        "hdr" => {
            let light = opaque(p).as_chunks::<3>().0.iter().map(|c| image::Rgb(c.map(to_light))).collect::<Vec<_>>();
            image::codecs::hdr::HdrEncoder::new(&mut out).encode(&light, p.w, p.h).map_err(failed)?;
        }
        "ico" => {
            use image::codecs::ico::{IcoEncoder, IcoFrame};
            let frames = icon_sizes(p, &[16, 24, 32, 48, 64, 128, 256])
                .iter()
                .map(|i| IcoFrame::as_png(&i.data, i.w as u32, i.h as u32, Rgba8))
                .collect::<Result<Vec<_>, _>>()
                .map_err(failed)?;
            IcoEncoder::new(&mut out).encode_images(&frames).map_err(failed)?;
        }
        "icns" => {
            out.extend(b"icns\0\0\0\0");
            for i in icon_sizes(p, &[16, 32, 64, 128, 256, 512, 1024]) {
                let name: &[u8] = match i.w {
                    16 => b"icp4",
                    32 => b"icp5",
                    64 => b"icp6",
                    128 => b"ic07",
                    256 => b"ic08",
                    512 => b"ic09",
                    _ => b"ic10",
                };
                let png = encode(&i, "png", 100, None)?;
                out.extend(name);
                out.extend((png.len() as u32 + 8).to_be_bytes());
                out.extend(png);
            }
            let all = (out.len() as u32).to_be_bytes();
            out[4..8].copy_from_slice(&all);
        }
        "avif" | "jxl" | "heic" | "jp2" | "pdf" | "psd" | "exr" | "dds" | "pcx" | "xpm" => out = magick(p, format, quality, exif)?,
        other => return Err(format!("No sé guardar en formato {}", other.to_uppercase())),
    }
    Ok(out)
}

/// How much light there is in a color of the screen.
fn to_light(v: u8) -> f32 {
    let v = v as f32 / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// The same drawing in the middle of squares of those sides, up to the first that is as big as it.
fn icon_sizes(p: &Pixels, sides: &[usize]) -> Vec<Pixels> {
    let longest = p.w.max(p.h).max(1);
    let many = sides.iter().take_while(|s| **s < longest).count() + 1;
    let made = sides.iter().take(many).map(|side| {
        let size = |v: usize| ((v * side) as f64 / longest as f64).round().max(1.0) as usize;
        let small = if longest > *side { p.resized(size(p.w), size(p.h)) } else { p.clone() };
        let mut out = Pixels::new(*side, *side);
        out.paste(&small, (side - small.w) / 2, (side - small.h) / 2);
        out
    });
    made.collect()
}

/// ImageMagick writes what nobody else knows.
fn magick(p: &Pixels, format: &str, quality: u8, exif: Option<&Exif>) -> Result<Vec<u8>, String> {
    let size = format!("{}x{}", p.w, p.h);
    // Without camera data the pixels can go as they are, which is faster
    let (from, input): (&[&str], Vec<u8>) = match exif {
        Some(_) => (&["png:-"], encode(p, "png", 100, exif)?),
        None => (&["-size", &size, "-depth", "8", "rgba:-"], p.data.clone()),
    };
    let alpha: &[&str] = if p.has_alpha() { &[] } else { &["-alpha", "off"] };
    let mut child = Command::new("magick")
        .args(from)
        .args(alpha)
        .args(["-quality", &quality.to_string(), &format!("{format}:-")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Falta instalar ImageMagick para este formato")?;
    let mut to = child.stdin.take().ok_or("sin entrada")?;
    let writer = std::thread::spawn(move || to.write_all(&input));
    let done = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    if !done.status.success() || done.stdout.is_empty() {
        return Err(format!("ImageMagick no pudo escribir {}", format.to_uppercase()));
    }
    Ok(done.stdout)
}

/// What went wrong with a file, in words.
pub fn told(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::StorageFull => "No queda espacio en el disco".into(),
        std::io::ErrorKind::PermissionDenied => "No tienes permiso para escribir ahí".into(),
        _ => format!("No se pudo guardar: {e}"),
    }
}

/// Puts `data` in `file`, all or nothing.
pub fn replace(file: &Path, data: &[u8]) -> Result<(), String> {
    // A link keeps being one: what changes is where it goes
    let file = &std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let folder = file.parent().ok_or("Ruta sin carpeta")?;
    let part = folder.join(format!(".{}.{}.tmp", super::files::name_of(file), std::process::id()));
    let done = (|| {
        let mut f = std::fs::File::create(&part)?;
        f.write_all(data)?;
        if let Ok(m) = std::fs::metadata(file) {
            f.set_permissions(m.permissions())?;
        }
        f.sync_all()?;
        meta::copy_notes(file, &part);
        std::fs::rename(&part, file)
    })();
    done.map_err(|e: std::io::Error| {
        let _ = std::fs::remove_file(&part);
        told(&e)
    })
}

pub fn write(file: &Path, p: &Pixels, quality: u8, exif: Option<&Exif>) -> Result<(), String> {
    replace(file, &encode(p, &extension(file), quality, exif)?)
}

/// Turns or mirrors the file itself. A JPEG only gets a note about it, and loses nothing.
pub fn turn(file: &Path, turn: Turn, quality: u8) -> Result<(), String> {
    let data = std::fs::read(file).map_err(|e| e.to_string())?;
    if data.starts_with(&[0xFF, 0xD8]) {
        let now = meta::exif_of_jpeg(&data).map_or(1, |e| e.orientation());
        let out = meta::turned(&data, meta::after(now, turn));
        if !out.is_empty() {
            return replace(file, &out);
        }
    }
    if !super::decode::can_be_saved(file) {
        return Err(format!("Los {} no se pueden girar; guárdalo antes en otro formato", extension(file).to_uppercase()));
    }
    let opened = super::decode::open(file)?;
    if opened.animated {
        return Err("Girarla le quitaría la animación".into());
    }
    let p = Geometry::default().turned(turn).apply(opened.pixels);
    // Turning it four times must leave it as it was
    let quality = if extension(file) == "webp" { 100 } else { quality };
    write(file, &p, quality, opened.exif.as_ref())
}

/// A copy with another size or format. Returns where it is.
pub fn copy_as(file: &Path, format: &str, most: Option<(usize, usize)>, grow: bool, quality: u8) -> Result<PathBuf, String> {
    let opened = super::decode::open(file)?;
    let p = match most {
        Some((w, h)) => {
            let k = (w as f64 / opened.pixels.w as f64).min(h as f64 / opened.pixels.h as f64);
            // Only one that is alone grows: "up to" is a limit for the rest
            let k = if grow { k } else { k.min(1.0) };
            opened.pixels.resized((opened.pixels.w as f64 * k).round() as usize, (opened.pixels.h as f64 * k).round() as usize)
        }
        None => opened.pixels,
    };
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let to = super::files::free(file.parent().unwrap_or(Path::new(".")), &stem, format);
    write(&to, &p, quality, opened.exif.as_ref())?;
    meta::copy_notes(file, &to);
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_come_back_as_they_were() {
        let folder = std::env::temp_dir().join(format!("miau-fotos-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut p = Pixels::new(16, 8);
        for (i, px) in p.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = [i as u8, 255 - i as u8, 90, 255];
        }
        for (e, _) in FORMATS.iter().filter(|(e, _)| !matches!(*e, "avif" | "jxl" | "jpg")) {
            let file = folder.join(format!("a.{e}"));
            write(&file, &p, 100, None).unwrap();
            let back = super::super::decode::open(&file).unwrap();
            assert_eq!(back.pixels, p, "{e}");
        }
        let jpg = folder.join("a.jpg");
        write(&jpg, &p, 95, None).unwrap();
        turn(&jpg, Turn::Right, 95).unwrap();
        let o = super::super::decode::open(&jpg).unwrap();
        assert_eq!((o.pixels.w, o.pixels.h, o.exif.unwrap().orientation()), (8, 16, 6));
        assert_eq!(super::super::decode::size_of(&jpg), Some((8, 16)));
        let png = folder.join("a.png");
        turn(&png, Turn::Left, 95).unwrap();
        assert_eq!(super::super::decode::open(&png).unwrap().pixels.at(0, 15), p.at(0, 0));
        let small = copy_as(&png, "jpg", Some((4, 4)), false, 90).unwrap();
        assert_eq!((super::super::files::name_of(&small), super::super::decode::size_of(&small)), ("a (2).jpg".into(), Some((2, 4))));
        assert!(write(&folder.join("no/hay.png"), &p, 90, None).is_err());
        // Nothing half done is left behind
        assert!(std::fs::read_dir(&folder).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".tmp")));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
