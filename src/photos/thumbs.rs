//! Small copies of the pictures. The ones KDE has already made are used as they are; the rest are kept in
//! a folder of ours, as JPEG, which takes a fifth of the space.

use super::decode::{self, Kind};
use super::pixels::Pixels;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Longest side.
const SIDE: usize = 512;
/// At the same time. Each one may need the whole picture in memory for a moment.
const WORKERS: usize = 2;
/// Bytes of pictures ready to be drawn.
const KEEP: usize = 72 << 20;
/// Bytes in the disk.
const FOLDER: u64 = 200 << 20;

#[derive(Default)]
struct Inner {
    ready: RefCell<HashMap<PathBuf, (Option<gdk::Texture>, u64)>>,
    waiting: RefCell<Vec<PathBuf>>,
    working: RefCell<Vec<PathBuf>>,
    turn: Cell<u64>,
    on_ready: RefCell<Vec<Rc<dyn Fn()>>>,
    told: Cell<bool>,
}

#[derive(Clone, Default)]
pub struct Thumbs(Rc<Inner>);

impl Thumbs {
    pub fn new() -> Self {
        std::thread::spawn(clean);
        Self::default()
    }

    /// What there is now. If there is nothing it is prepared, and `connect_ready` tells.
    pub fn get(&self, file: &Path) -> Option<gdk::Texture> {
        let i = &self.0;
        i.turn.set(i.turn.get() + 1);
        if let Some(found) = i.ready.borrow_mut().get_mut(file) {
            found.1 = i.turn.get();
            return found.0.clone();
        }
        if !i.working.borrow().iter().any(|f| f == file) {
            let mut waiting = i.waiting.borrow_mut();
            // The last ones asked for are the ones in sight
            if let Some(at) = waiting.iter().rposition(|f| f == file) {
                waiting.remove(at);
            }
            waiting.push(file.to_path_buf());
            let extra = waiting.len().saturating_sub(160);
            waiting.drain(..extra);
        }
        self.work();
        None
    }

    /// What was asked for and is not in sight any more is left. What is, is asked for again.
    pub fn start_over(&self) {
        self.0.waiting.borrow_mut().clear();
    }

    /// Without asking for it.
    pub fn peek(&self, file: &Path) -> Option<gdk::Texture> {
        self.0.ready.borrow().get(file).and_then(|f| f.0.clone())
    }

    pub fn forget(&self, file: &Path) {
        self.0.ready.borrow_mut().remove(file);
    }

    pub fn connect_ready(&self, cb: impl Fn() + 'static) {
        self.0.on_ready.borrow_mut().push(Rc::new(cb));
    }

    fn work(&self) {
        while self.0.working.borrow().len() < WORKERS {
            let Some(file) = self.0.waiting.borrow_mut().pop() else {
                return;
            };
            self.0.working.borrow_mut().push(file.clone());
            let me = self.clone();
            glib::spawn_future_local(async move {
                let path = file.clone();
                let made = gio::spawn_blocking(move || std::thread::spawn(move || small_and_quiet(&path)).join().ok().flatten()).await.ok().flatten();
                me.0.working.borrow_mut().retain(|f| *f != file);
                let texture = made.map(|p| p.into_texture().upcast());
                me.0.ready.borrow_mut().insert(file, (texture, me.0.turn.get()));
                me.make_room();
                me.tell();
                me.work();
            });
        }
    }

    /// Several at once, not to draw everything again for each one.
    fn tell(&self) {
        if self.0.told.replace(true) {
            return;
        }
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(30), move || {
            me.0.told.set(false);
            for cb in me.0.on_ready.borrow().clone() {
                cb();
            }
        });
    }

    fn make_room(&self) {
        let mut ready = self.0.ready.borrow_mut();
        let weight = |t: &Option<gdk::Texture>| t.as_ref().map_or(0, |t| t.width() as usize * t.height() as usize * 4);
        let mut total: usize = ready.values().map(|(t, _)| weight(t)).sum();
        if total <= KEEP {
            return;
        }
        let mut old: Vec<(u64, PathBuf)> = ready.iter().map(|(f, (_, used))| (*used, f.clone())).collect();
        old.sort();
        for (_, file) in old {
            if total <= KEEP * 3 / 4 {
                break;
            }
            total -= ready.remove(&file).map_or(0, |(t, _)| weight(&t));
        }
    }
}

fn folder() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("miau-shell/fotos"))
}

fn digest(text: &str) -> String {
    glib::compute_checksum_for_string(glib::ChecksumType::Md5, text).map(|s| s.to_string()).unwrap_or_default()
}

extern "C" {
    fn nice(more: i32) -> i32;
}

/// Letting everything else go first. In a thread of its own, because there is no way back.
fn small_and_quiet(file: &Path) -> Option<Pixels> {
    be_quiet();
    small(file)
}

/// From now on this thread lets everything else go first.
pub fn be_quiet() {
    // Safety: it only changes the priority of this thread
    unsafe { nice(12) };
}

fn small(file: &Path) -> Option<Pixels> {
    let changed = std::fs::metadata(file).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let uri = gio::File::for_path(file).uri().to_string();
    if let Some(p) = from_kde(&digest(&uri), changed) {
        return Some(p);
    }
    let ours = folder()?.join(format!("{}.jpg", digest(&format!("{uri}#{changed}"))));
    if let Ok(img) = std::fs::read(&ours).map_err(|_| ()).and_then(|d| image::load_from_memory(&d).map_err(|_| ())) {
        return Some(Pixels::from_image(img));
    }
    if decode::kind(file) == Some(Kind::Video) {
        return from_video(file, &ours);
    }
    let p = decode::small(file, SIDE)?;
    // JPEG has no transparency, and what is that small opens at once anyway
    if !p.has_alpha() && std::fs::metadata(file).is_ok_and(|m| m.len() > 60_000) {
        let _ = std::fs::create_dir_all(ours.parent()?);
        let rgb: Vec<u8> = p.data.as_chunks::<4>().0.iter().flat_map(|c| [c[0], c[1], c[2]]).collect();
        let mut out = Vec::new();
        let done = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 84).encode(&rgb, p.w as u32, p.h as u32, image::ExtendedColorType::Rgb8);
        if done.is_ok() {
            // The program may end in the middle of it
            let part = ours.with_extension(format!("{}.tmp", std::process::id()));
            let _ = std::fs::write(&part, out).and_then(|()| std::fs::rename(&part, &ours));
        }
    }
    Some(p)
}

/// In the folder that all programs share. Only the sizes that look good.
fn from_kde(name: &str, changed: u64) -> Option<Pixels> {
    let folder = dirs::cache_dir()?.join("thumbnails");
    ["x-large", "xx-large"].iter().find_map(|size| {
        let data = std::fs::read(folder.join(size).join(format!("{name}.png"))).ok()?;
        let reader = png::Decoder::new(std::io::Cursor::new(&data)).read_info().ok()?;
        let texts = &reader.info().uncompressed_latin1_text;
        let when = texts.iter().find(|t| t.keyword == "Thumb::MTime")?.text.trim().parse::<u64>().ok()?;
        (when == changed).then_some(())?;
        image::load_from_memory(&data).ok().map(|i| Pixels::from_image(i).shrunk(SIDE))
    })
}

fn from_video(file: &Path, ours: &Path) -> Option<Pixels> {
    std::fs::create_dir_all(ours.parent()?).ok()?;
    let take = |at: &str| {
        Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-ss", at, "-i"])
            .arg(file)
            .args(["-frames:v", "1", "-vf", &format!("scale={SIDE}:{SIDE}:force_original_aspect_ratio=decrease"), "-q:v", "4"])
            .arg(ours)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
            && ours.exists()
    };
    // Very short ones have nothing at the first second
    if !take("1") && !take("0") {
        return None;
    }
    image::open(ours).ok().map(Pixels::from_image)
}

/// The oldest ones go away when there are too many.
fn clean() {
    let Some(entries) = folder().and_then(|f| std::fs::read_dir(f).ok()) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= FOLDER {
        return;
    }
    files.sort();
    for (_, size, file) in files {
        if total <= FOLDER / 2 {
            break;
        }
        if std::fs::remove_file(file).is_ok() {
            total -= size;
        }
    }
}
