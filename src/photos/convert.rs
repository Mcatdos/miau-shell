//! From any format to any other. What has one picture is written by the libraries of the system, or by
//! ImageMagick when nobody else knows; what moves is written by ffmpeg.

use super::decode::{self, extension, Kind};
use super::pixels::Pixels;
use super::{files, meta, motion, save};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub struct Format {
    pub ext: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// It keeps what is transparent.
    pub alpha: bool,
    /// It can move, and if it only makes sense that way.
    pub moves: bool,
    pub only_moves: bool,
    /// It has a quality to choose.
    pub lossy: bool,
}

const fn still(ext: &'static str, name: &'static str, about: &'static str, alpha: bool, lossy: bool) -> Format {
    Format { ext, name, about, alpha, moves: false, only_moves: false, lossy }
}

const fn moving(ext: &'static str, name: &'static str, about: &'static str, lossy: bool) -> Format {
    Format { ext, name, about, alpha: true, moves: true, only_moves: false, lossy }
}

const fn film(ext: &'static str, name: &'static str, about: &'static str) -> Format {
    Format { ext, name, about, alpha: false, moves: true, only_moves: true, lossy: true }
}

pub const FORMATS: [Format; 24] = [
    still("jpg", "JPEG", "Se abre en todos lados y pesa poco. No guarda transparencia.", false, true),
    moving("png", "PNG", "Sin pérdida y con transparencia. También guarda animaciones.", false),
    moving("webp", "WebP", "Pesa menos que JPEG y PNG, con transparencia y animación.", true),
    moving("avif", "AVIF", "De los que menos pesan. Tarda más en guardarse.", true),
    still("heic", "HEIC", "El de los iPhone. Pesa la mitad que JPEG.", true, true),
    moving("jxl", "JPEG XL", "La mejor calidad por su peso. Pocos programas lo abren todavía.", true),
    moving("gif", "GIF", "Animaciones que se ven en cualquier lado. Solo 256 colores.", false),
    film("mp4", "MP4", "Video que se abre en todos lados; mucho más ligero que un GIF."),
    film("webm", "WebM", "Video para páginas web."),
    still("tiff", "TIFF", "Sin pérdida, para imprenta y escaneos.", true, false),
    still("bmp", "BMP", "Sin comprimir, para programas viejos.", true, false),
    still("ico", "ICO", "Icono de Windows, con todos sus tamaños.", true, false),
    still("icns", "ICNS", "Icono de Mac, con todos sus tamaños.", true, false),
    still("pdf", "PDF", "Una página con la imagen.", false, true),
    still("jp2", "JPEG 2000", "Para archivo y cine.", true, true),
    still("psd", "PSD", "Para seguir en Photoshop o Krita.", true, false),
    still("tga", "TGA", "Texturas de juegos.", true, false),
    still("dds", "DDS", "Texturas de juegos, listas para la tarjeta gráfica.", true, false),
    still("exr", "EXR", "Para 3D y efectos.", true, false),
    still("hdr", "HDR", "Iluminación para 3D.", false, false),
    still("qoi", "QOI", "Sin pérdida y muy rápido de abrir.", true, false),
    still("ppm", "PPM", "El más simple de todos, para programar.", false, false),
    still("pcx", "PCX", "De los tiempos de MS-DOS.", false, false),
    still("xpm", "XPM", "Iconos de Linux de antes.", true, false),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    Same,
    /// Of what it measures.
    Part(f64),
    /// Longest side. Nothing grows.
    Longest(usize),
}

impl Size {
    fn of(self, (w, h): (usize, usize)) -> (usize, usize) {
        let k = match self {
            Size::Same => 1.0,
            Size::Part(k) => k,
            Size::Longest(most) => (most as f64 / w.max(h).max(1) as f64).min(1.0),
        };
        let side = |v: usize| ((v as f64 * k).round() as usize).max(1);
        (side(w), side(h))
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub ext: &'static str,
    /// From 1 to 100; 100 loses nothing where that is possible.
    pub quality: u8,
    pub size: Size,
    /// What moves keeps moving, if the format can.
    pub animation: bool,
    /// Frames per second; as they come if there is none.
    pub rate: Option<u32>,
    /// Under what was transparent, when the format does not have that.
    pub ground: [u8; 3],
    /// Camera data, place, stars and labels.
    pub notes: bool,
    /// The folder of each file if there is none.
    pub folder: Option<PathBuf>,
}

pub fn format(ext: &str) -> Option<&'static Format> {
    FORMATS.iter().find(|f| f.ext == ext)
}

/// Whether it has something to say about each file: only a part is read.
pub fn is_moving(file: &Path) -> bool {
    match decode::kind(file) {
        Some(Kind::Video) => true,
        Some(Kind::Picture) if matches!(extension(file).as_str(), "gif" | "png" | "apng" | "webp" | "avif" | "jxl") => {
            let mut head = Vec::new();
            // The first two frames of a GIF may be long
            let most = if extension(file) == "gif" { 16 << 20 } else { 1 << 20 };
            std::fs::File::open(file).is_ok_and(|f| f.take(most).read_to_end(&mut head).is_ok()) && motion::moves(&head)
        }
        _ => false,
    }
}

/// Makes the new file beside the old one, or where asked. `tell` hears from 0 to 1 how much is done.
pub fn convert(file: &Path, o: &Options, stop: &AtomicBool, tell: &dyn Fn(f64)) -> Result<PathBuf, String> {
    let format = format(o.ext).ok_or("No conozco ese formato")?;
    let video = decode::kind(file) == Some(Kind::Video);
    let moving = video || (format.moves && (o.animation || format.only_moves) && is_moving(file));
    if format.only_moves && !moving {
        return Err("No es animación ni video".into());
    }
    let folder = o.folder.clone().or_else(|| file.parent().map(Path::to_path_buf)).ok_or("Ruta sin carpeta")?;
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let to = if moving && format.moves && (o.animation || format.only_moves) {
        // ffmpeg writes in a file of its own, that takes its name when it is complete
        let part = folder.join(format!(".{stem}.{}.{}.tmp", std::process::id(), o.ext));
        let done = film_to(file, &part, o, stop, tell).and_then(|()| {
            let to = files::claim(&folder, &stem, o.ext).map_err(|e| save::told(&e))?;
            std::fs::rename(&part, &to).map(|()| to).map_err(|e| save::told(&e))
        });
        if done.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        done?
    } else {
        let (pixels, exif) = if video {
            (frame_of(file).ok_or("No se pudo leer el video")?, None)
        } else {
            let opened = decode::open(file)?;
            (opened.pixels, opened.exif)
        };
        tell(0.4);
        let (w, h) = o.size.of((pixels.w, pixels.h));
        let mut pixels = if (w, h) == (pixels.w, pixels.h) { pixels } else { pixels.resized(w, h) };
        if !format.alpha {
            over(&mut pixels, o.ground);
        }
        if stop.load(Relaxed) {
            return Err(STOPPED.into());
        }
        let data = save::encode(&pixels, o.ext, o.quality, exif.as_ref().filter(|_| o.notes))?;
        drop(pixels);
        if stop.load(Relaxed) {
            return Err(STOPPED.into());
        }
        let to = files::claim(&folder, &stem, o.ext).map_err(|e| save::told(&e))?;
        save::replace(&to, &data).inspect_err(|_| {
            let _ = std::fs::remove_file(&to);
        })?;
        to
    };
    if o.notes {
        meta::copy_notes(file, &to);
    }
    tell(1.0);
    Ok(to)
}

pub const STOPPED: &str = "Cancelado";

/// Paints what is transparent.
fn over(p: &mut Pixels, ground: [u8; 3]) {
    for px in p.data.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] != 255) {
        let a = px[3] as u32;
        for c in 0..3 {
            px[c] = ((px[c] as u32 * a + ground[c] as u32 * (255 - a)) / 255) as u8;
        }
        px[3] = 255;
    }
}

/// One of the first frames of a video.
fn frame_of(file: &Path) -> Option<Pixels> {
    ["1", "0"].iter().find_map(|at| {
        let mut run = Command::new("ffmpeg");
        run.args(["-v", "error", "-nostdin", "-ss", at, "-i"]).arg(file).args(["-frames:v", "1", "-c:v", "bmp", "-f", "image2pipe", "-"]);
        let out = run.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        image::load_from_memory(&out.stdout).ok().map(Pixels::from_image)
    })
}

// ------------------------------------------------------------------ ffmpeg

struct Source {
    stream: usize,
    size: (usize, usize),
    seconds: f64,
}

fn ask(file: &Path) -> Option<Source> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v", "-show_entries", "stream=index,width,height,duration,nb_frames:format=duration", "-of", "compact"])
        .arg(file)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    source(&String::from_utf8_lossy(&out.stdout))
}

fn source(text: &str) -> Option<Source> {
    let value = |line: &str, name: &str| line.split('|').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')?.parse::<f64>().ok());
    let all = text.lines().find(|l| l.starts_with("format|")).and_then(|l| value(l, "duration"));
    let streams = text.lines().filter(|l| l.starts_with("stream|")).filter_map(|l| {
        let (w, h) = (value(l, "width")? as usize, value(l, "height")? as usize);
        Some(Source { stream: value(l, "index")? as usize, size: (w, h), seconds: value(l, "duration").or(all).unwrap_or(0.0) })
    });
    // The first one, except for AVIF, that has a still copy before the one that moves
    let mut streams: Vec<Source> = streams.collect();
    let moving = (streams.len() == 2 && streams[0].size == streams[1].size && streams[1].seconds > 0.0 && text.contains("nb_frames=1|")) as usize;
    (moving < streams.len()).then(|| streams.swap_remove(moving))
}

/// What ffmpeg has to be told, for each pass. The second one of a GIF uses the colors that the first found.
fn passes(file: &Path, to: &Path, o: &Options, from: &Source, colors: &Path) -> Vec<Vec<std::ffi::OsString>> {
    let (w, h) = o.size.of(from.size);
    let film = matches!(o.ext, "mp4" | "webm" | "avif");
    // These only know even sides
    let even = |v: usize| if film { (v / 2 * 2).max(2) } else { v };
    let mut filters = Vec::new();
    if let Some(rate) = o.rate {
        filters.push(format!("fps={rate}"));
    }
    if (even(w), even(h)) != from.size {
        filters.push(format!("scale={}:{}:flags=lanczos", even(w), even(h)));
    }
    let quality = o.quality.clamp(1, 100) as u32;
    // 100 is the best of each one, and 1 what can still be recognized
    let crf = |best: u32, worst: u32| (worst - (worst - best) * quality / 100).to_string();
    let begin = || -> Vec<std::ffi::OsString> {
        let mut v: Vec<std::ffi::OsString> = ["-v", "error", "-nostdin", "-y", "-progress", "pipe:1", "-i"].map(Into::into).to_vec();
        v.push(file.into());
        v
    };
    let stream = format!("0:{}", from.stream);
    let mut last = begin();
    let mut add = |args: &[&str]| last.extend(args.iter().map(Into::into));
    let mut all = Vec::new();
    if o.ext == "gif" {
        let mut find = begin();
        let look = [&filters[..], &["palettegen=stats_mode=diff:reserve_transparent=1".into()]].concat().join(",");
        find.extend(["-map", &stream, "-vf", &look, "-frames:v", "1", "-update", "1", "-c:v", "png", "-f", "image2"].map(Into::into));
        find.push(colors.into());
        all.push(find);
        add(&["-i"]);
        last.push(colors.into());
        let mut add = |args: &[&str]| last.extend(args.iter().map(Into::into));
        let chain = if filters.is_empty() { "null".to_string() } else { filters.join(",") };
        let chain = format!("[{stream}]{chain}[v];[v][1:v]paletteuse=dither=sierra2_4a:diff_mode=rectangle");
        add(&["-filter_complex", &chain, "-loop", "0", "-f", "gif"]);
    } else {
        add(&["-map", &stream]);
        if matches!(o.ext, "mp4" | "webm") {
            add(&["-map", "0:a?"]);
        }
        if !filters.is_empty() {
            add(&["-vf", &filters.join(",")]);
        }
        match o.ext {
            "png" => add(&["-c:v", "apng", "-pred", "mixed", "-plays", "0", "-f", "apng"]),
            "webp" if quality == 100 => add(&["-c:v", "libwebp_anim", "-lossless", "1", "-loop", "0", "-f", "webp"]),
            "webp" => add(&["-c:v", "libwebp_anim", "-quality", &quality.to_string(), "-loop", "0", "-f", "webp"]),
            "avif" => add(&["-c:v", "libaom-av1", "-crf", &crf(4, 60), "-cpu-used", "7", "-row-mt", "1", "-pix_fmt", "yuv420p", "-f", "avif"]),
            // From 0, that loses nothing, to 15
            "jxl" => add(&["-c:v", "libjxl_anim", "-distance", &format!("{:.1}", (100 - quality) as f64 * 0.1), "-f", "image2pipe"]),
            "mp4" => add(&["-c:v", "libx264", "-crf", &crf(12, 45), "-preset", "medium", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart", "-f", "mp4"]),
            _ => add(&["-c:v", "libvpx-vp9", "-crf", &crf(10, 60), "-b:v", "0", "-cpu-used", "4", "-row-mt", "1", "-pix_fmt", "yuv420p", "-c:a", "libopus", "-f", "webm"]),
        }
    }
    last.push(to.into());
    all.push(last);
    all
}

fn film_to(file: &Path, to: &Path, o: &Options, stop: &AtomicBool, tell: &dyn Fn(f64)) -> Result<(), String> {
    if !crate::tools::has("ffmpeg") {
        return Err("Falta instalar ffmpeg para las animaciones y los videos".into());
    }
    let from = ask(file).ok_or("No se pudo leer")?;
    let colors = std::env::temp_dir().join(format!("miau-colores-{}-{:?}.png", std::process::id(), std::thread::current().id()));
    let passes = passes(file, to, o, &from, &colors);
    let many = passes.len() as f64;
    let done = passes.into_iter().enumerate().try_for_each(|(n, args)| {
        run(&args, stop, &|seconds| tell((n as f64 + (seconds / from.seconds.max(0.1)).min(1.0)) / many))
    });
    let _ = std::fs::remove_file(&colors);
    done
}

/// Runs ffmpeg listening to how far it goes.
fn run(args: &[std::ffi::OsString], stop: &AtomicBool, tell: &dyn Fn(f64)) -> Result<(), String> {
    let mut child = Command::new("nice")
        .args(["-n", "8", "ffmpeg"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let errors = child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = e.read_to_string(&mut text);
            text
        })
    });
    for line in BufReader::new(child.stdout.take().ok_or("sin salida")?).lines().map_while(Result::ok) {
        if stop.load(Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(STOPPED.into());
        }
        if let Some(micro) = line.strip_prefix("out_time_us=").and_then(|t| t.parse::<f64>().ok()) {
            tell(micro.max(0.0) / 1e6);
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let text = errors.and_then(|e| e.join().ok()).unwrap_or_default();
    if status.success() {
        return Ok(());
    }
    if text.contains("No space left") {
        return Err("No queda espacio en el disco".into());
    }
    eprintln!("[MiauShell] ffmpeg: {}", text.trim());
    Err("ffmpeg no pudo con este archivo".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(ext: &'static str) -> Options {
        Options { ext, quality: 90, size: Size::Same, animation: true, rate: None, ground: [255; 3], notes: true, folder: None }
    }

    fn folder(name: &str) -> PathBuf {
        let f = std::env::temp_dir().join(format!("miau-convertir-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&f).unwrap();
        f
    }

    #[test]
    fn every_format_can_be_opened_again() {
        let folder = folder("fijas");
        let mut p = Pixels::new(64, 40);
        for (i, px) in p.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = [(i % 64 * 3) as u8, 120, (i / 64 * 5) as u8, 255];
        }
        let from = folder.join("a.png");
        save::write(&from, &p, 90, None).unwrap();
        let magick = crate::tools::has("magick");
        for f in FORMATS.iter().filter(|f| !f.only_moves) {
            let ours = matches!(f.ext, "jpg" | "png" | "webp" | "gif" | "tiff" | "bmp" | "ico" | "icns" | "tga" | "qoi" | "ppm" | "hdr");
            if !ours && !magick {
                continue;
            }
            let to = convert(&from, &options(f.ext), &AtomicBool::new(false), &|_| {}).unwrap_or_else(|e| panic!("{}: {e}", f.ext));
            assert_eq!(extension(&to), f.ext);
            // They are icons, or paper
            if matches!(f.ext, "ico" | "icns" | "pdf") {
                assert!(std::fs::metadata(&to).unwrap().len() > 100, "{}", f.ext);
                continue;
            }
            let back = decode::open(&to).unwrap_or_else(|e| panic!("{}: {e}", f.ext)).pixels;
            assert_eq!((back.w, back.h), (64, 40), "{}", f.ext);
            let (a, b) = (back.at(32, 20), p.at(32, 20));
            assert!((0..3).all(|c| a[c].abs_diff(b[c]) < 30), "{}: {a:?} {b:?}", f.ext);
        }
        assert!(convert(&from, &options("mp4"), &AtomicBool::new(false), &|_| {}).is_err());
        assert!(std::fs::read_dir(&folder).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".tmp")));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn what_moves_keeps_moving() {
        if !crate::tools::has("ffmpeg") {
            return;
        }
        let folder = folder("animadas");
        let from = folder.join("a.gif");
        {
            let mut e = gif::Encoder::new(std::fs::File::create(&from).unwrap(), 65, 41, &[255, 0, 0, 0, 0, 255]).unwrap();
            for n in 0..6u8 {
                let buffer = vec![n % 2; 65 * 41];
                e.write_frame(&gif::Frame { width: 65, height: 41, delay: 10, buffer: buffer.into(), ..Default::default() }).unwrap();
            }
        }
        assert!(is_moving(&from));
        for f in FORMATS.iter().filter(|f| f.moves) {
            let to = convert(&from, &options(f.ext), &AtomicBool::new(false), &|_| {}).unwrap_or_else(|e| panic!("{}: {e}", f.ext));
            assert!(is_moving(&to), "{}", f.ext);
        }
        let still = convert(&from, &Options { animation: false, size: Size::Longest(13), ..options("png") }, &AtomicBool::new(false), &|_| {}).unwrap();
        assert!(!is_moving(&still));
        assert_eq!(decode::size_of(&still), Some((13, 8)));
        assert_eq!(convert(&from, &options("webp"), &AtomicBool::new(true), &|_| {}), Err(STOPPED.into()));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn two_with_the_same_name_do_not_step_on_each_other() {
        let folder = folder("nombres");
        let p = Pixels { w: 2, h: 2, data: vec![255; 16] };
        for ext in ["bmp", "tga"] {
            save::write(&folder.join(format!("a.{ext}")), &p, 90, None).unwrap();
        }
        let all: Vec<_> = ["bmp", "tga"].map(|e| folder.join(format!("a.{e}"))).into_iter().cycle().take(8).collect();
        let made: Vec<PathBuf> = std::thread::scope(|s| {
            let each: Vec<_> = all.iter().map(|f| s.spawn(|| convert(f, &options("png"), &AtomicBool::new(false), &|_| {}).unwrap())).collect();
            each.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(made.iter().collect::<std::collections::HashSet<_>>().len(), 8);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn sizes_and_grounds() {
        assert_eq!(Size::Part(0.5).of((301, 1)), (151, 1));
        assert_eq!((Size::Longest(100).of((400, 200)), Size::Longest(900).of((400, 200))), ((100, 50), (400, 200)));
        let mut p = Pixels { w: 1, h: 1, data: vec![0, 0, 0, 0] };
        over(&mut p, [255, 10, 0]);
        assert_eq!(p.data, [255, 10, 0, 255]);
        let s = source("stream|index=0|width=8|height=6|duration=N/A|nb_frames=1|\nstream|index=1|width=8|height=6|duration=2.0|nb_frames=50\nformat|duration=2.0\n");
        assert_eq!(s.map(|s| s.stream), Some(1));
    }
}
