//! The pictures of a folder, in order, and what the program remembers.

use super::decode::{self, Kind};
use super::meta;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    pub kind: Kind,
    /// Seconds since 1970.
    pub changed: i64,
    pub size: u64,
}

impl Item {
    pub fn read(path: &Path) -> Option<Self> {
        let kind = decode::kind(path)?;
        let m = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
        let changed = m.modified().ok()?.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        Some(Self { path: path.to_path_buf(), kind, changed, size: m.len() })
    }

    pub fn name(&self) -> String {
        name_of(&self.path)
    }
}

pub fn name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Order {
    #[default]
    Date,
    Name,
    Size,
    Kind,
    Rating,
}

impl Order {
    pub const ALL: [(Order, &'static str); 5] =
        [(Order::Date, "Fecha"), (Order::Name, "Nombre"), (Order::Size, "Tamaño"), (Order::Kind, "Tipo"), (Order::Rating, "Estrellas")];
}

/// "foto 9" before "foto 10".
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().flat_map(char::to_lowercase).peekable(), b.chars().flat_map(char::to_lowercase).peekable());
    loop {
        let (Some(x), Some(y)) = (a.peek().copied(), b.peek().copied()) else {
            return a.peek().is_some().cmp(&b.peek().is_some());
        };
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let (n, m) = (digits(&mut a), digits(&mut b));
            match n.len().cmp(&m.len()).then_with(|| n.cmp(&m)) {
                Ordering::Equal => continue,
                other => return other,
            }
        }
        match x.cmp(&y) {
            Ordering::Equal => {
                a.next();
                b.next();
            }
            other => return other,
        }
    }
}

fn digits(from: &mut std::iter::Peekable<impl Iterator<Item = char>>) -> String {
    let mut out = String::new();
    while let Some(c) = from.next_if(char::is_ascii_digit) {
        out.push(c);
    }
    out.trim_start_matches('0').to_string()
}

pub fn sort(items: &mut [Item], order: Order, backwards: bool) {
    let by_name = |a: &Item, b: &Item| natural(&a.name(), &b.name());
    match order {
        // The newest first, like every gallery
        Order::Date => items.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| by_name(a, b))),
        Order::Name => items.sort_by(by_name),
        Order::Size => items.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| by_name(a, b))),
        Order::Kind => items.sort_by(|a, b| decode::extension(&a.path).cmp(&decode::extension(&b.path)).then_with(|| by_name(a, b))),
        Order::Rating => {
            items.sort_by_cached_key(|i| (std::cmp::Reverse(meta::rating(&i.path)), std::cmp::Reverse(i.changed)));
        }
    }
    if backwards {
        items.reverse();
    }
}

/// The pictures and videos of a folder, and its subfolders if asked. Hidden things are left out.
pub fn list(folder: &Path, inside: bool) -> Vec<Item> {
    let mut out = Vec::new();
    let mut pending = vec![(folder.to_path_buf(), 0)];
    let mut seen = 0;
    while let Some((dir, depth)) = pending.pop() {
        // Somebody may choose the whole disk
        seen += 1;
        if seen > 20_000 || ["/proc", "/sys", "/dev"].iter().any(|d| dir == Path::new(d)) {
            continue;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = e.path();
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            if is_dir {
                if inside && depth < 8 {
                    pending.push((path, depth + 1));
                }
            } else if let Some(item) = Item::read(&path) {
                out.push(item);
            }
        }
    }
    out
}

/// Names of the folders inside of one.
pub fn folders(folder: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && !name_of(p).starts_with('.'))
        .collect();
    out.sort_by(|a, b| natural(&name_of(a), &name_of(b)));
    out
}

/// What it was like the last time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub strip: bool,
    pub info: bool,
    pub order: Order,
    pub backwards: bool,
    /// Height of each row of the gallery.
    pub row: f64,
    pub background: Background,
    pub wheel_turns_pages: bool,
    pub slide_seconds: f64,
    pub slide_loop: bool,
    pub slide_shuffle: bool,
    pub quality: u8,
    /// Extension of the last format that something was converted to.
    pub convert_to: String,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
    pub recent_files: Vec<PathBuf>,
    pub recent_folders: Vec<PathBuf>,
    /// Already asked whether to be the usual program for pictures.
    pub asked: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Background {
    #[default]
    Auto,
    Black,
    White,
    Checks,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            strip: false,
            info: false,
            order: Order::Date,
            backwards: false,
            row: 190.0,
            background: Background::Auto,
            wheel_turns_pages: false,
            slide_seconds: 4.0,
            slide_loop: true,
            slide_shuffle: false,
            quality: 92,
            convert_to: "jpg".into(),
            width: 1100,
            height: 680,
            maximized: false,
            recent_files: Vec::new(),
            recent_folders: Vec::new(),
            asked: false,
        }
    }
}

impl Settings {
    fn file() -> PathBuf {
        dirs::config_dir().unwrap_or_default().join("miau-shell/fotos.json")
    }

    pub fn load() -> Self {
        std::fs::read(Self::file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let file = Self::file();
        let _ = file.parent().map(std::fs::create_dir_all);
        let part = file.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_vec_pretty(self) {
            if std::fs::write(&part, text).is_ok() {
                let _ = std::fs::rename(&part, &file);
            }
        }
    }

    pub fn remember(&mut self, file: &Path) {
        let first = |list: &mut Vec<PathBuf>, p: &Path, most: usize| {
            list.retain(|x| x != p);
            list.insert(0, p.to_path_buf());
            list.truncate(most);
        };
        first(&mut self.recent_files, file, 60);
        if let Some(folder) = file.parent() {
            first(&mut self.recent_folders, folder, 12);
        }
    }
}

pub fn size_text(bytes: u64) -> String {
    let n = bytes as f64;
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.0} KB", n / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.1} MB", n / 1_048_576.0),
        _ => format!("{:.2} GB", n / 1_073_741_824.0),
    }
}

pub const MONTHS: [&str; 12] =
    ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];

pub fn local(seconds: i64) -> chrono::NaiveDateTime {
    chrono::DateTime::from_timestamp(seconds, 0).unwrap_or_default().with_timezone(&chrono::Local).naive_local()
}

/// "24 de diciembre de 2026"
pub fn day_text(d: chrono::NaiveDateTime) -> String {
    use chrono::Datelike;
    format!("{} de {} de {}", d.day(), MONTHS[d.month0() as usize], d.year())
}

/// The first name that is free: "foto (2).png".
pub fn free(folder: &Path, stem: &str, extension: &str) -> PathBuf {
    let dot = if extension.is_empty() { "" } else { "." };
    let named = |n: u32| folder.join(if n == 1 { format!("{stem}{dot}{extension}") } else { format!("{stem} ({n}){dot}{extension}") });
    (1..).map(named).find(|p| !p.exists()).expect("there is always another number")
}

/// The same, already there and empty, so that nobody else can take it meanwhile.
pub fn claim(folder: &Path, stem: &str, extension: &str) -> std::io::Result<PathBuf> {
    loop {
        let file = free(folder, stem, extension);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&file) {
            Ok(_) => return Ok(file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, changed: i64, size: u64) -> Item {
        Item { path: PathBuf::from("/x").join(name), kind: Kind::Picture, changed, size }
    }

    #[test]
    fn orders() {
        let mut v = vec![item("Foto 10.png", 5, 1), item("foto 9.png", 9, 3), item("a.jpg", 7, 2)];
        let names = |v: &[Item]| v.iter().map(|i| i.name()).collect::<Vec<_>>();
        sort(&mut v, Order::Name, false);
        assert_eq!(names(&v), ["a.jpg", "foto 9.png", "Foto 10.png"]);
        sort(&mut v, Order::Date, false);
        assert_eq!(names(&v), ["foto 9.png", "a.jpg", "Foto 10.png"]);
        sort(&mut v, Order::Size, true);
        assert_eq!(names(&v), ["Foto 10.png", "a.jpg", "foto 9.png"]);
        assert_eq!(natural("img002", "img2"), Ordering::Equal);
        assert_eq!(natural("img2", "img2b"), Ordering::Less);
    }

    #[test]
    fn it_remembers_without_repeating() {
        let mut s = Settings::default();
        for f in ["/a/1.png", "/a/2.png", "/a/1.png", "/b/1.png"] {
            s.remember(Path::new(f));
        }
        assert_eq!(s.recent_files, [PathBuf::from("/b/1.png"), "/a/1.png".into(), "/a/2.png".into()]);
        assert_eq!(s.recent_folders, [PathBuf::from("/b"), "/a".into()]);
        let old: Settings = serde_json::from_str(r#"{"strip":true}"#).unwrap();
        assert!(old.strip && old.quality == 92);
    }

    #[test]
    fn texts() {
        assert_eq!([size_text(900), size_text(2048), size_text(3_355_443)], ["900 B", "2 KB", "3.2 MB"]);
        assert_eq!(day_text(chrono::DateTime::from_timestamp(1_798_000_000, 0).unwrap().naive_utc()), "23 de diciembre de 2026");
    }
}
