//! Pictures that move: GIF, PNG, WebP, and the AVIF and JPEG XL that ffmpeg knows. They are read ahead in
//! another thread, and the ones that fit in memory are read only once, so repeating them costs nothing.

use super::native::{self, WebPFrames};
use gtk4::prelude::*;
use gtk4::{cairo, gdk, glib};
use std::io::{BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::time::Duration;

/// Bytes of the frames of one that are kept to repeat it.
const KEEP: usize = 72 << 20;
/// Finished frames that wait for their turn.
const AHEAD: usize = 4;

#[derive(Clone)]
pub struct Frame {
    pub texture: gdk::Texture,
    pub lasts: Duration,
}

enum Said {
    Frame(Frame),
    /// That was all, and whoever listens has everything.
    Done,
}

/// The frames of one, over and over.
pub struct Player {
    from: Receiver<Said>,
    kept: Vec<Frame>,
    weight: usize,
    complete: bool,
    at: usize,
}

pub enum Turn {
    Ready(Frame),
    NotYet,
    Never,
}

impl Player {
    pub fn new(file: &Path) -> Self {
        // Nobody will hear the ones that are left when this goes away, and the thread ends
        let (send, from) = sync_channel(AHEAD);
        let file = file.to_path_buf();
        std::thread::spawn(move || {
            if let Some(frames) = std::fs::read(&file).ok().and_then(|data| frames_of(data, Some(&file))) {
                read(frames, &send, true);
            }
        });
        Self { from, kept: Vec::new(), weight: 0, complete: false, at: 0 }
    }

    /// Only once, without keeping anything: after the last one there is nothing else.
    pub fn once(data: Vec<u8>) -> Self {
        let (send, from) = sync_channel(AHEAD);
        std::thread::spawn(move || {
            if let Some(frames) = frames_of(data, None) {
                read(frames, &send, false);
            }
        });
        // It is already over what can be kept
        Self { from, kept: Vec::new(), weight: KEEP, complete: false, at: 0 }
    }

    pub fn next(&mut self) -> Turn {
        if !self.complete {
            match self.from.try_recv() {
                Ok(Said::Frame(f)) => {
                    self.weight += weight(&f.texture);
                    if self.weight <= KEEP {
                        self.kept.push(f.clone());
                    } else {
                        self.kept = Vec::new();
                    }
                    return Turn::Ready(f);
                }
                Ok(Said::Done) if self.kept.len() > 1 => self.complete = true,
                Err(std::sync::mpsc::TryRecvError::Empty) => return Turn::NotYet,
                _ => return Turn::Never,
            }
        }
        let f = self.kept[self.at % self.kept.len()].clone();
        self.at = (self.at + 1) % self.kept.len();
        Turn::Ready(f)
    }
}

fn weight(t: &gdk::Texture) -> usize {
    t.width() as usize * t.height() as usize * 4
}

/// Where something changed: x, y, width and height.
type Patch = (usize, usize, usize, usize);

/// A frame over the ones before.
trait Frames: Send {
    fn size(&self) -> (usize, usize);
    /// Leaves the next one in `canvas`. Says what changed and how long it lasts.
    fn next(&mut self, canvas: &mut [u8]) -> Option<(Patch, u32)>;
    fn start_over(&mut self) -> bool;
}

fn read(mut frames: Box<dyn Frames>, send: &SyncSender<Said>, again: bool) {
    let (w, h) = frames.size();
    if w == 0 || h == 0 || w.checked_mul(h).is_none_or(|n| n > 100_000_000) {
        return;
    }
    let mut last: Option<gdk::Texture> = None;
    loop {
        let mut canvas = vec![0u8; w * h * 4];
        let mut given = 0;
        while let Some((patch, ms)) = frames.next(&mut canvas) {
            // Browsers slow down the ones that ask for the impossible, and so are they made
            let ms = if ms > 10 { ms } else { 100 };
            let texture = texture(&canvas, (w, h), patch, last.as_ref().filter(|_| given > 0));
            last = Some(texture.clone());
            given += 1;
            if send.send(Said::Frame(Frame { texture, lasts: Duration::from_millis(ms as u64) })).is_err() {
                return;
            }
        }
        // It is all on the other side, or there is nothing to repeat
        if !again || given < 2 || given * w * h * 4 <= KEEP {
            let _ = send.send(Said::Done);
            return;
        }
        if !frames.start_over() {
            return;
        }
    }
}

/// Says what is different from the one before, so that only that is drawn again.
fn texture(canvas: &[u8], (w, h): (usize, usize), patch: Patch, before: Option<&gdk::Texture>) -> gdk::Texture {
    let mut b = gdk::MemoryTextureBuilder::new()
        .set_bytes(Some(&glib::Bytes::from_owned(canvas.to_vec())))
        .set_width(w as i32)
        .set_height(h as i32)
        .set_stride(w * 4)
        .set_format(super::pixels::format(canvas));
    if let Some(before) = before {
        let area = cairo::RectangleInt::new(patch.0 as i32, patch.1 as i32, patch.2 as i32, patch.3 as i32);
        b = b.set_update_texture(Some(before)).set_update_region(Some(&cairo::Region::create_rectangle(&area)));
    }
    b.build().upcast()
}

/// Without `file`, only of the kinds that are read here.
fn frames_of(data: Vec<u8>, file: Option<&Path>) -> Option<Box<dyn Frames>> {
    if data.starts_with(b"GIF8") {
        return Some(Box::new(Gif::new(data)?));
    }
    if data.starts_with(b"\x89PNG") {
        return Some(Box::new(Apng::new(data)?));
    }
    if data.get(8..12) == Some(b"WEBP") {
        return match WebPFrames::new(data.clone()) {
            Some(w) => Some(Box::new(w)),
            None => Some(Box::new(SlowWebP::new(data)?)),
        };
    }
    Some(Box::new(Piped::new(file?)?))
}

/// Whether it has more than one frame, without reading them.
pub fn moves(data: &[u8]) -> bool {
    if data.starts_with(b"GIF8") {
        let mut options = gif::DecodeOptions::new();
        options.skip_frame_decoding(true);
        return options.read_info(Cursor::new(data)).is_ok_and(|mut d| (0..2).all(|_| matches!(d.next_frame_info(), Ok(Some(_)))));
    }
    if data.starts_with(b"\x89PNG") {
        // It is said before the first pixels
        let mut at = 8;
        while let Some(head) = data.get(at..at + 8) {
            match &head[4..] {
                b"acTL" => return data.get(at + 8..at + 12).is_some_and(|n| n != [0, 0, 0, 0] && n != [0, 0, 0, 1]),
                b"IDAT" => return false,
                _ => at += 12 + u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize,
            }
        }
        return false;
    }
    if data.get(8..12) == Some(b"WEBP") {
        return data.get(12..16) == Some(b"VP8X") && data.get(20).is_some_and(|flags| flags & 2 != 0);
    }
    native::is_heif(data) == Some(true) || jxl_head(data).is_some_and(|h| h.1)
}

/// Size of a JPEG XL and whether it moves. They are in its first bits, and asking somebody else would take
/// longer than opening it.
pub fn jxl_head(data: &[u8]) -> Option<((u32, u32), bool)> {
    let mut code = data;
    if data.starts_with(b"\0\0\0\x0cJXL ") {
        // Boxes with a name: the picture may be in one, or in several
        let mut at = 0;
        code = loop {
            let head = data.get(at..at + 8)?;
            let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
            match &head[4..] {
                b"jxlc" => break &data[at + 8..],
                b"jxlp" => break data.get(at + 12..)?,
                _ if size < 8 => return None,
                _ => at += size,
            }
        };
    }
    let mut left = code.strip_prefix(&[0xFF, 0x0A])?.iter().flat_map(|b| (0..8).map(move |n| (b >> n & 1) as u32));
    let mut bits = |n: u32| (0..n).try_fold(0, |all, k| left.next().map(|b| all | b << k));
    fn size(bits: &mut impl FnMut(u32) -> Option<u32>) -> Option<(u32, u32)> {
        let small = bits(1)? == 1;
        let side = |bits: &mut dyn FnMut(u32) -> Option<u32>| {
            if small {
                return Some((bits(5)? + 1) * 8);
            }
            let long = [9, 13, 18, 30][bits(2)? as usize];
            Some(bits(long)? + 1)
        };
        let h = side(bits)?;
        let part = |a: u64, b: u64| (h as u64 * a / b) as u32;
        let w = match bits(3)? {
            0 => side(bits)?,
            1 => h,
            2 => part(12, 10),
            3 => part(4, 3),
            4 => part(3, 2),
            5 => part(16, 9),
            6 => part(5, 4),
            _ => part(2, 1),
        };
        Some((w, h))
    }
    let (w, h) = size(&mut bits)?;
    // Whether everything is as usual, and whether there is something else to say
    if bits(1)? == 1 || bits(1)? == 0 {
        return Some(((w, h), false));
    }
    let turned = bits(3)? >= 4;
    if bits(1)? == 1 {
        size(&mut bits)?;
    }
    let preview = bits(1)? == 1;
    let moves = !preview && bits(1)? == 1;
    Some((if turned { (h, w) } else { (w, h) }, moves))
}

// --------------------------------------------------------------------- GIF

struct Gif {
    data: glib::Bytes,
    decoder: gif::Decoder<Cursor<glib::Bytes>>,
    size: (usize, usize),
    colors: Vec<[u8; 4]>,
    pixels: Vec<u8>,
    /// What to do with the last one before the next.
    after: Option<(gif::DisposalMethod, Patch)>,
    under: Vec<u8>,
}

impl Gif {
    fn new(data: Vec<u8>) -> Option<Self> {
        let data = glib::Bytes::from_owned(data);
        let (decoder, colors) = Self::open(&data)?;
        let size = (decoder.width() as usize, decoder.height() as usize);
        Some(Self { data, decoder, size, colors, pixels: Vec::new(), after: None, under: Vec::new() })
    }

    fn open(data: &glib::Bytes) -> Option<(gif::Decoder<Cursor<glib::Bytes>>, Vec<[u8; 4]>)> {
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::Indexed);
        let decoder = options.read_info(Cursor::new(data.clone())).ok()?;
        let colors = table(decoder.global_palette().unwrap_or_default());
        Some((decoder, colors))
    }
}

/// Sixteen colors or all of them; an index out of the table is black.
fn table(colors: &[u8]) -> Vec<[u8; 4]> {
    let mut out = vec![[0, 0, 0, 255]; 256];
    out.iter_mut().zip(colors.as_chunks::<3>().0).for_each(|(to, c)| *to = [c[0], c[1], c[2], 255]);
    out
}

/// What is inside of the canvas.
fn inside((x, y, w, h): Patch, (cw, ch): (usize, usize)) -> Patch {
    let (x, y) = (x.min(cw), y.min(ch));
    (x, y, w.min(cw - x), h.min(ch - y))
}

fn union(a: Patch, b: Patch) -> Patch {
    if a.2 == 0 || a.3 == 0 {
        return b;
    }
    if b.2 == 0 || b.3 == 0 {
        return a;
    }
    let (x, y) = (a.0.min(b.0), a.1.min(b.1));
    (x, y, (a.0 + a.2).max(b.0 + b.2) - x, (a.1 + a.3).max(b.1 + b.3) - y)
}

fn clear(canvas: &mut [u8], cw: usize, (x, y, w, h): Patch) {
    for row in y..y + h {
        canvas[(row * cw + x) * 4..][..w * 4].fill(0);
    }
}

fn copy_out(canvas: &[u8], cw: usize, (x, y, w, h): Patch) -> Vec<u8> {
    (y..y + h).flat_map(|row| canvas[(row * cw + x) * 4..][..w * 4].iter().copied()).collect()
}

fn copy_in(canvas: &mut [u8], cw: usize, (x, y, w, h): Patch, from: &[u8]) {
    for (row, line) in from.chunks_exact((w * 4).max(1)).take(h).enumerate() {
        canvas[((y + row) * cw + x) * 4..][..w * 4].copy_from_slice(line);
    }
}

impl Frames for Gif {
    fn size(&self) -> (usize, usize) {
        self.size
    }

    fn next(&mut self, canvas: &mut [u8]) -> Option<(Patch, u32)> {
        let cw = self.size.0;
        let info = self.decoder.next_frame_info().ok()??;
        let (fw, fh) = (info.width as usize, info.height as usize);
        let raw = (info.left as usize, info.top as usize, fw, fh);
        let (lasts, dispose, see_through) = (info.delay as u32 * 10, info.dispose, info.transparent);
        let own = info.palette.as_deref().map(table);
        let patch = inside(raw, self.size);
        let mut changed = patch;
        if let Some((what, place)) = self.after.take() {
            match what {
                gif::DisposalMethod::Background => {
                    clear(canvas, cw, place);
                    changed = union(changed, place);
                }
                gif::DisposalMethod::Previous => {
                    copy_in(canvas, cw, place, &self.under);
                    changed = union(changed, place);
                }
                _ => {}
            }
        }
        if dispose == gif::DisposalMethod::Previous {
            self.under = copy_out(canvas, cw, patch);
        }
        self.pixels.resize(self.decoder.buffer_size(), 0);
        self.decoder.read_into_buffer(&mut self.pixels).ok()?;
        let colors = own.as_ref().unwrap_or(&self.colors);
        for (row, line) in self.pixels.chunks_exact(fw.max(1)).take(patch.3).enumerate() {
            let to = &mut canvas[((patch.1 + row) * cw + patch.0) * 4..][..patch.2 * 4];
            for (px, n) in to.as_chunks_mut::<4>().0.iter_mut().zip(line) {
                if Some(*n) != see_through {
                    *px = colors[*n as usize];
                }
            }
        }
        self.after = Some((dispose, patch));
        Some((changed, lasts))
    }

    fn start_over(&mut self) -> bool {
        self.after = None;
        Self::open(&self.data).map(|(d, _)| self.decoder = d).is_some()
    }
}

// --------------------------------------------------------------------- PNG

struct Apng {
    data: glib::Bytes,
    reader: png::Reader<Cursor<glib::Bytes>>,
    size: (usize, usize),
    left: u32,
    buffer: Vec<u8>,
    after: Option<(png::DisposeOp, Patch)>,
    under: Vec<u8>,
}

impl Apng {
    fn new(data: Vec<u8>) -> Option<Self> {
        let data = glib::Bytes::from_owned(data);
        let reader = Self::open(&data)?;
        let info = reader.info();
        let (size, left) = ((info.width as usize, info.height as usize), info.animation_control?.num_frames);
        Some(Self { data, reader, size, left, buffer: Vec::new(), after: None, under: Vec::new() })
    }

    fn open(data: &glib::Bytes) -> Option<png::Reader<Cursor<glib::Bytes>>> {
        let mut decoder = png::Decoder::new(Cursor::new(data.clone()));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        decoder.ignore_checksums(true);
        let mut reader = decoder.read_info().ok()?;
        // The first one may be only for those who do not understand the rest
        if reader.info().frame_control.is_none() {
            let mut skipped = vec![0; reader.output_buffer_size()?];
            reader.next_frame(&mut skipped).ok()?;
        }
        Some(reader)
    }
}

impl Frames for Apng {
    fn size(&self) -> (usize, usize) {
        self.size
    }

    fn next(&mut self, canvas: &mut [u8]) -> Option<(Patch, u32)> {
        self.left = self.left.checked_sub(1)?;
        let cw = self.size.0;
        self.buffer.resize(self.reader.output_buffer_size()?, 0);
        let out = self.reader.next_frame(&mut self.buffer).ok()?;
        let f = *self.reader.info().frame_control()?;
        let patch = inside((f.x_offset as usize, f.y_offset as usize, f.width as usize, f.height as usize), self.size);
        let mut changed = patch;
        if let Some((what, place)) = self.after.take() {
            match what {
                png::DisposeOp::Background => {
                    clear(canvas, cw, place);
                    changed = union(changed, place);
                }
                png::DisposeOp::Previous => {
                    copy_in(canvas, cw, place, &self.under);
                    changed = union(changed, place);
                }
                png::DisposeOp::None => {}
            }
        }
        if f.dispose_op == png::DisposeOp::Previous {
            self.under = copy_out(canvas, cw, patch);
        }
        let over = f.blend_op == png::BlendOp::Over;
        for (row, line) in self.buffer.chunks_exact(out.line_size).take(patch.3).enumerate() {
            let to = &mut canvas[((patch.1 + row) * cw + patch.0) * 4..][..patch.2 * 4];
            let to = to.as_chunks_mut::<4>().0.iter_mut();
            match out.color_type {
                png::ColorType::Rgba if !over => to.zip(line.as_chunks::<4>().0).for_each(|(t, p)| *t = *p),
                png::ColorType::Rgba => to.zip(line.as_chunks::<4>().0).for_each(|(t, p)| put(t, *p)),
                png::ColorType::Rgb => to.zip(line.as_chunks::<3>().0).for_each(|(t, p)| *t = [p[0], p[1], p[2], 255]),
                png::ColorType::GrayscaleAlpha => to.zip(line.as_chunks::<2>().0).for_each(|(t, p)| {
                    let p = [p[0], p[0], p[0], p[1]];
                    if over { put(t, p) } else { *t = p }
                }),
                _ => to.zip(line).for_each(|(t, p)| *t = [*p, *p, *p, 255]),
            }
        }
        self.after = Some((f.dispose_op, patch));
        let per = if f.delay_den == 0 { 100 } else { f.delay_den as u32 };
        Some((changed, f.delay_num as u32 * 1000 / per))
    }

    fn start_over(&mut self) -> bool {
        self.after = None;
        let Some(reader) = Self::open(&self.data) else { return false };
        self.left = reader.info().animation_control.map_or(0, |a| a.num_frames);
        self.reader = reader;
        true
    }
}

/// One pixel over another, neither of them multiplied.
#[inline]
fn put(to: &mut [u8; 4], p: [u8; 4]) {
    match p[3] {
        255 => *to = p,
        0 => {}
        a => {
            let (a, b) = (a as u32, to[3] as u32);
            let under = b * (255 - a) / 255;
            let all = a + under;
            for c in 0..3 {
                to[c] = ((p[c] as u32 * a + to[c] as u32 * under) / all) as u8;
            }
            to[3] = all as u8;
        }
    }
}

// -------------------------------------------------------------------- WebP

impl Frames for WebPFrames {
    fn size(&self) -> (usize, usize) {
        (self.w, self.h)
    }

    fn next(&mut self, canvas: &mut [u8]) -> Option<(Patch, u32)> {
        let (w, h) = (self.w, self.h);
        let (pixels, lasts) = self.next_frame()?;
        // It does not say what changed, but looking costs less than drawing it all again
        let same = |y: &usize| canvas[y * w * 4..][..w * 4] == pixels[y * w * 4..][..w * 4];
        let top = (0..h).take_while(same).count();
        let bottom = (top..h).rev().take_while(same).count();
        let patch = (0, top.min(h.saturating_sub(1)), w, (h - top - bottom).max(1));
        canvas.copy_from_slice(pixels);
        Some((patch, lasts))
    }

    fn start_over(&mut self) -> bool {
        WebPFrames::start_over(self);
        true
    }
}

/// When the library of the system is not there.
struct SlowWebP(glib::Bytes, image::Frames<'static>, (usize, usize));

// Safety: what is inside only has bytes of its own
unsafe impl Send for SlowWebP {}

impl SlowWebP {
    fn new(data: Vec<u8>) -> Option<Self> {
        let data = glib::Bytes::from_owned(data);
        let (frames, size) = Self::open(&data)?;
        Some(Self(data, frames, size))
    }

    fn open(data: &glib::Bytes) -> Option<(image::Frames<'static>, (usize, usize))> {
        use image::{AnimationDecoder, ImageDecoder};
        let d = image::codecs::webp::WebPDecoder::new(Cursor::new(data.clone())).ok()?;
        let (w, h) = d.dimensions();
        Some((d.into_frames(), (w as usize, h as usize)))
    }
}

impl Frames for SlowWebP {
    fn size(&self) -> (usize, usize) {
        self.2
    }

    fn next(&mut self, canvas: &mut [u8]) -> Option<(Patch, u32)> {
        let frame = self.1.next()?.ok()?;
        let (n, d) = frame.delay().numer_denom_ms();
        canvas.copy_from_slice(frame.buffer().as_raw().get(..canvas.len())?);
        Some(((0, 0, self.2 .0, self.2 .1), n / d.max(1)))
    }

    fn start_over(&mut self) -> bool {
        Self::open(&self.0).map(|(f, _)| self.1 = f).is_some()
    }
}

// ------------------------------------------------------------------ ffmpeg

/// The rest, as ffmpeg gives them.
struct Piped {
    file: PathBuf,
    child: Child,
    from: BufReader<std::process::ChildStdout>,
    asked: Asked,
    at: usize,
}

#[derive(Debug)]
struct Asked {
    /// An AVIF brings the first frame apart.
    stream: usize,
    size: (usize, usize),
    /// Of the first frames; the rest are like the last one.
    lasts: Vec<u32>,
}

impl Piped {
    fn asked(file: &Path) -> Option<Asked> {
        let out = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v", "-read_intervals", "%+#12"])
            .args(["-show_entries", "frame=stream_index,duration_time,width,height", "-of", "compact"])
            .arg(file)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        said(&String::from_utf8_lossy(&out.stdout))
    }

    fn new(file: &Path) -> Option<Self> {
        let asked = Self::asked(file)?;
        let (child, from) = Self::start(file, asked.stream)?;
        Some(Self { file: file.to_path_buf(), child, from, asked, at: 0 })
    }

    fn start(file: &Path, stream: usize) -> Option<(Child, BufReader<std::process::ChildStdout>)> {
        let mut child = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(file)
            .args(["-map", &format!("0:{stream}"), "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let from = BufReader::with_capacity(1 << 16, child.stdout.take()?);
        Some((child, from))
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// "frame|stream_index=1|duration_time=0.040000|width=800|height=600"
fn said(text: &str) -> Option<Asked> {
    let mut found: Vec<Asked> = Vec::new();
    for line in text.lines().filter(|l| l.starts_with("frame|")) {
        let value = |name: &str| line.split('|').find_map(|p| p.strip_prefix(name)?.strip_prefix('='));
        let number = |name: &str| value(name)?.parse::<usize>().ok();
        let (Some(stream), Some(w), Some(h)) = (number("stream_index"), number("width"), number("height")) else { continue };
        let ms = value("duration_time").and_then(|t| t.parse::<f64>().ok()).filter(|t| *t > 0.0).map_or(100, |t| (t * 1000.0).round().min(60_000.0) as u32);
        match found.iter_mut().find(|a| a.stream == stream) {
            Some(a) => a.lasts.push(ms),
            None => found.push(Asked { stream, size: (w, h), lasts: vec![ms] }),
        }
    }
    found.into_iter().max_by_key(|a| a.lasts.len())
}

impl Frames for Piped {
    fn size(&self) -> (usize, usize) {
        self.asked.size
    }

    fn next(&mut self, canvas: &mut [u8]) -> Option<(Patch, u32)> {
        self.from.read_exact(canvas).ok()?;
        let ms = self.asked.lasts.get(self.at).or(self.asked.lasts.last()).copied()?;
        self.at += 1;
        Some(((0, 0, self.asked.size.0, self.asked.size.1), ms))
    }

    fn start_over(&mut self) -> bool {
        self.stop();
        self.at = 0;
        match Self::start(&self.file, self.asked.stream) {
            Some((child, from)) => {
                (self.child, self.from) = (child, from);
                true
            }
            None => false,
        }
    }
}

impl Drop for Piped {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    fn all(frames: &mut dyn Frames) -> Vec<(Vec<u8>, Patch, u32)> {
        let (w, h) = frames.size();
        let mut canvas = vec![0; w * h * 4];
        let mut out = Vec::new();
        while let Some((patch, ms)) = frames.next(&mut canvas) {
            out.push((canvas.clone(), patch, ms));
        }
        out
    }

    #[test]
    fn a_gif_that_only_changes_a_corner() {
        let mut data = Vec::new();
        {
            let mut e = gif::Encoder::new(&mut data, 3, 2, &[255, 0, 0, 0, 0, 255]).unwrap();
            let frame = |left, top, w, h, n: u8, dispose, see_through| gif::Frame {
                left,
                top,
                width: w,
                height: h,
                delay: 5,
                dispose,
                transparent: see_through,
                buffer: Cow::Owned(vec![n; w as usize * h as usize]),
                ..Default::default()
            };
            use gif::DisposalMethod as D;
            e.write_frame(&frame(0, 0, 3, 2, 0, D::Keep, None)).unwrap();
            e.write_frame(&frame(2, 1, 1, 1, 1, D::Previous, None)).unwrap();
            e.write_frame(&frame(0, 0, 1, 1, 1, D::Background, None)).unwrap();
            e.write_frame(&frame(1, 0, 1, 1, 1, D::Keep, Some(1))).unwrap();
        }
        assert!(moves(&data));
        let mut g = Gif::new(data).unwrap();
        let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        let at = |f: &(Vec<u8>, Patch, u32), x: usize, y: usize| -> [u8; 4] { f.0[(y * 3 + x) * 4..][..4].try_into().unwrap() };
        let f = all(&mut g);
        assert_eq!((f.len(), f[0].1, f[0].2), (4, (0, 0, 3, 2), 50));
        assert_eq!((at(&f[1], 2, 1), at(&f[1], 1, 1), f[1].1), (blue, red, (2, 1, 1, 1)));
        // The corner goes back, and both places have to be drawn
        assert_eq!((at(&f[2], 2, 1), at(&f[2], 0, 0), f[2].1), (red, blue, (0, 0, 3, 2)));
        // Transparent: what was there stays, except for what is erased
        assert_eq!((at(&f[3], 1, 0), at(&f[3], 0, 0)), (red, [0; 4]));
        assert!(g.start_over());
        assert_eq!(all(&mut g).len(), 4);
    }

    #[test]
    fn a_png_that_moves() {
        let mut data = Vec::new();
        {
            let mut e = png::Encoder::new(&mut data, 2, 1);
            e.set_color(png::ColorType::Rgba);
            e.set_animated(2, 0).unwrap();
            e.set_frame_delay(1, 20).unwrap();
            e.set_blend_op(png::BlendOp::Over).unwrap();
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[200, 0, 0, 255, 0, 0, 0, 0]).unwrap();
            w.write_image_data(&[0, 200, 0, 128, 0, 0, 9, 255]).unwrap();
        }
        assert!(moves(&data));
        let mut p = Apng::new(data).unwrap();
        let f = all(&mut p);
        assert_eq!((f.len(), f[0].2), (2, 50));
        assert_eq!(f[0].0, [200, 0, 0, 255, 0, 0, 0, 0]);
        assert_eq!(f[1].0, [99, 100, 0, 255, 0, 0, 9, 255]);
        assert!(p.start_over());
        assert_eq!(all(&mut p).len(), 2);
    }


    #[test]
    fn the_first_bits_of_a_jpeg_xl() {
        // Written bit by bit, the first one is the lowest
        let pack = |fields: &[(u32, u32)]| {
            let bits: Vec<u8> = fields.iter().flat_map(|(v, n)| (0..*n).map(move |k| (v >> k & 1) as u8)).collect();
            let mut out = vec![0xFF, 0x0A];
            out.extend(bits.chunks(8).map(|c| c.iter().enumerate().fold(0, |b, (k, v)| b | v << k)));
            out
        };
        // 1920 x 1280 with nothing special
        let plain = pack(&[(0, 1), (1, 2), (1279, 13), (4, 3), (1, 1), (0, 8)]);
        assert_eq!(jxl_head(&plain), Some(((1920, 1280), false)));
        // 64 x 40, that moves
        let moving = pack(&[(1, 1), (4, 5), (0, 3), (7, 5), (0, 1), (1, 1), (0, 3), (0, 1), (0, 1), (1, 1), (0, 9)]);
        assert_eq!(jxl_head(&moving), Some(((64, 40), true)));
        let mut boxed = b"\0\0\0\x0cJXL \r\n\x87\n\0\0\0\x14ftypjxl \0\0\0\0jxl \0\0\0\0jxlc".to_vec();
        boxed.extend(&moving);
        assert_eq!(jxl_head(&boxed), Some(((64, 40), true)));
        assert_eq!((jxl_head(&plain[..3]), jxl_head(b"\xFF\xD8")), (None, None));
    }

    #[test]
    fn what_ffprobe_says() {
        // An AVIF: a copy of the first frame, and then all of them
        let a = said("frame|stream_index=0|duration_time=1.0|width=9|height=9\nframe|stream_index=1|duration_time=0.04|width=320|height=200\nframe|stream_index=1|duration_time=N/A|width=320|height=200\n");
        let a = a.unwrap();
        assert_eq!((a.stream, a.size, &a.lasts[..]), (1, (320, 200), &[40, 100][..]));
        assert!(said("").is_none());
        assert!(!moves(b"\x89PNG\r\n\x1a\n") && !moves(b"GIF8"));
    }
}
