//! What a picture says about itself: the camera data written inside, and the stars, labels and comment
//! that KDE keeps beside the file (Dolphin shows and searches the same ones).

use std::ffi::{c_char, c_int, c_void, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

extern "C" {
    fn getxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize) -> isize;
    fn setxattr(path: *const c_char, name: *const c_char, value: *const c_void, size: usize, flags: c_int) -> c_int;
    fn removexattr(path: *const c_char, name: *const c_char) -> c_int;
}

const RATING: &str = "user.baloo.rating";
const TAGS: &str = "user.xdg.tags";
const COMMENT: &str = "user.xdg.comment";
/// More than this is a favourite: five stars.
pub const FAVOURITE: u8 = 10;

fn read_note(file: &Path, name: &str) -> Option<String> {
    let (path, name) = (CString::new(file.as_os_str().as_bytes()).ok()?, CString::new(name).ok()?);
    let mut value = vec![0u8; 4096];
    // Safety: both names end in zero and the size is the one of the buffer
    let size = unsafe { getxattr(path.as_ptr(), name.as_ptr(), value.as_mut_ptr().cast(), value.len()) };
    value.truncate(usize::try_from(size).ok()?);
    String::from_utf8(value).ok()
}

fn write_note(file: &Path, name: &str, value: &str) -> bool {
    let (Ok(path), Ok(name)) = (CString::new(file.as_os_str().as_bytes()), CString::new(name)) else {
        return false;
    };
    // Safety: as above
    unsafe {
        if value.is_empty() {
            removexattr(path.as_ptr(), name.as_ptr());
            true
        } else {
            setxattr(path.as_ptr(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0) == 0
        }
    }
}

/// From 0 to 10: half stars, like KDE.
pub fn rating(file: &Path) -> u8 {
    read_note(file, RATING).and_then(|v| v.trim().parse().ok()).unwrap_or(0).min(10)
}

pub fn set_rating(file: &Path, rating: u8) -> bool {
    write_note(file, RATING, &if rating == 0 { String::new() } else { rating.min(10).to_string() })
}

pub fn tags(file: &Path) -> Vec<String> {
    let text = read_note(file, TAGS).unwrap_or_default();
    text.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect()
}

pub fn set_tags(file: &Path, tags: &[String]) -> bool {
    write_note(file, TAGS, &tags.join(","))
}

pub fn comment(file: &Path) -> String {
    read_note(file, COMMENT).unwrap_or_default()
}

pub fn set_comment(file: &Path, text: &str) -> bool {
    write_note(file, COMMENT, text.trim())
}

/// The stars, labels and comment of one file, for another.
pub fn copy_notes(from: &Path, to: &Path) {
    for name in [RATING, TAGS, COMMENT] {
        if let Some(value) = read_note(from, name) {
            write_note(to, name, &value);
        }
    }
}

/// The block of camera data, as it is inside of the file.
#[derive(Clone, Debug, Default)]
pub struct Exif {
    raw: Vec<u8>,
    little: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Text(String),
    Number(f64),
    Numbers(Vec<f64>),
}

impl Exif {
    /// `raw` begins with the byte order: "II*" or "MM*".
    pub fn new(raw: &[u8]) -> Option<Self> {
        let raw = raw.strip_prefix(b"Exif\0\0").unwrap_or(raw);
        let little = match raw.get(..4)? {
            b"II*\0" => true,
            b"MM\0*" => false,
            _ => return None,
        };
        Some(Self { raw: raw.to_vec(), little })
    }

    fn short(&self, at: usize) -> Option<u32> {
        let b: [u8; 2] = self.raw.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) } as u32)
    }

    fn long(&self, at: usize) -> Option<u32> {
        let b: [u8; 4] = self.raw.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    }

    /// Tag, type, how many and where, of everything in a list.
    fn entries(&self, at: usize) -> Vec<(u32, u32, usize, usize)> {
        let count = self.short(at).unwrap_or(0).min(400) as usize;
        (0..count)
            .filter_map(|i| {
                let e = at + 2 + i * 12;
                let (tag, kind, many) = (self.short(e)?, self.short(e + 2)?, self.long(e + 4)? as usize);
                let size = match kind {
                    1 | 2 | 6 | 7 => 1,
                    3 | 8 => 2,
                    4 | 9 | 11 | 13 => 4,
                    5 | 10 | 12 => 8,
                    _ => return None,
                } * many.min(1 << 20);
                let place = if size <= 4 { e + 8 } else { self.long(e + 8)? as usize };
                (place.checked_add(size)? <= self.raw.len()).then_some((tag, kind, many, place))
            })
            .collect()
    }

    fn first_list(&self) -> usize {
        self.long(4).unwrap_or(8) as usize
    }

    fn list(&self, inside: Option<u32>) -> Vec<(u32, u32, usize, usize)> {
        let main = self.entries(self.first_list());
        let Some(tag) = inside else {
            return main;
        };
        let at = main.iter().find(|e| e.0 == tag).and_then(|e| self.long(e.3));
        at.map(|at| self.entries(at as usize)).unwrap_or_default()
    }

    fn value(&self, (_, kind, many, at): (u32, u32, usize, usize)) -> Option<Value> {
        let number = |i: usize| -> Option<f64> {
            Some(match kind {
                1 | 7 => *self.raw.get(at + i)? as f64,
                3 => self.short(at + i * 2)? as f64,
                4 => self.long(at + i * 4)? as f64,
                9 => self.long(at + i * 4)? as i32 as f64,
                5 => self.long(at + i * 8)? as f64 / self.long(at + i * 8 + 4)? as f64,
                10 => self.long(at + i * 8)? as i32 as f64 / self.long(at + i * 8 + 4)? as i32 as f64,
                _ => return None,
            })
        };
        if kind == 2 {
            let bytes = self.raw.get(at..at + many)?;
            let text = String::from_utf8_lossy(bytes.split(|b| *b == 0).next()?).trim().to_string();
            return (!text.is_empty()).then_some(Value::Text(text));
        }
        if many == 1 {
            return number(0).filter(|n| n.is_finite()).map(Value::Number);
        }
        (0..many.min(8)).map(number).collect::<Option<Vec<_>>>().map(Value::Numbers)
    }

    fn get(&self, inside: Option<u32>, tag: u32) -> Option<Value> {
        self.list(inside).into_iter().find(|e| e.0 == tag).and_then(|e| self.value(e))
    }

    fn text(&self, inside: Option<u32>, tag: u32) -> Option<String> {
        match self.get(inside, tag)? {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    fn number(&self, inside: Option<u32>, tag: u32) -> Option<f64> {
        match self.get(inside, tag)? {
            Value::Number(n) => Some(n),
            Value::Numbers(n) => n.first().copied(),
            _ => None,
        }
    }

    /// From 1 to 8: how the picture has to be turned.
    pub fn orientation(&self) -> u8 {
        self.number(None, 0x0112).filter(|n| (1.0..=8.0).contains(n)).unwrap_or(1.0) as u8
    }

    /// "2026:12:24 18:30:05"
    pub fn taken(&self) -> Option<chrono::NaiveDateTime> {
        let text = self.text(Some(EXIF), 0x9003).or_else(|| self.text(Some(EXIF), 0x9004)).or_else(|| self.text(None, 0x0132))?;
        chrono::NaiveDateTime::parse_from_str(&text, "%Y:%m:%d %H:%M:%S").ok()
    }

    /// Latitude and longitude.
    pub fn place(&self) -> Option<(f64, f64)> {
        let side = |tag: u32, against: &str| {
            let Value::Numbers(n) = self.get(Some(GPS), tag + 1)? else {
                return None;
            };
            let v = n.first()? + n.get(1)? / 60.0 + n.get(2).copied().filter(|s| s.is_finite()).unwrap_or(0.0) / 3600.0;
            let v = if self.text(Some(GPS), tag)?.starts_with(against) { -v } else { v };
            v.is_finite().then_some(v)
        };
        Some((side(1, "S")?, side(3, "W")?)).filter(|p| *p != (0.0, 0.0))
    }

    /// Name and value of what is worth reading, in Spanish.
    pub fn told(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let mut add = |name: &'static str, value: Option<String>| out.extend(value.map(|v| (name, v)));
        let (make, model) = (self.text(None, 0x010F), self.text(None, 0x0110));
        add("Cámara", match (make, model) {
            (Some(a), Some(b)) if !b.to_lowercase().starts_with(&a.to_lowercase()) => Some(format!("{a} {b}")),
            (a, b) => b.or(a),
        });
        add("Lente", self.text(Some(EXIF), 0xA434));
        add("Exposición", self.number(Some(EXIF), 0x829A).filter(|s| *s > 0.0).map(|s| {
            if s < 0.3 { format!("1/{} s", (1.0 / s).round()) } else { format!("{} s", tidy(s)) }
        }));
        add("Apertura", self.number(Some(EXIF), 0x829D).filter(|n| *n > 0.0).map(|n| format!("f/{}", tidy(n))));
        add("ISO", self.number(Some(EXIF), 0x8827).map(|n| tidy(n)));
        add("Distancia focal", self.number(Some(EXIF), 0x920A).filter(|n| *n > 0.0).map(|n| {
            match self.number(Some(EXIF), 0xA405).filter(|e| *e > 0.0 && (e - n).abs() > 0.5) {
                Some(e) => format!("{} mm (equivale a {} mm)", tidy(n), tidy(e)),
                None => format!("{} mm", tidy(n)),
            }
        }));
        add("Compensación", self.number(Some(EXIF), 0x9204).filter(|n| n.abs() > 0.01).map(|n| format!("{n:+.1} EV")));
        add("Flash", self.number(Some(EXIF), 0x9209).map(|n| if n as u32 & 1 == 1 { "Sí" } else { "No" }.into()));
        add("Autor", self.text(None, 0x013B));
        add("Derechos", self.text(None, 0x8298));
        add("Descripción", self.text(None, 0x010E));
        add("Programa", self.text(None, 0x0131));
        out
    }

    /// The same data for a picture that is already straight.
    pub fn straight(&self) -> Vec<u8> {
        self.with_orientation(1).unwrap_or_else(|| self.raw.clone())
    }

    fn with_orientation(&self, value: u8) -> Option<Vec<u8>> {
        let two = |v: u16| if self.little { v.to_le_bytes() } else { v.to_be_bytes() };
        let four = |v: u32| if self.little { v.to_le_bytes() } else { v.to_be_bytes() };
        let mut raw = self.raw.clone();
        if let Some(e) = self.entries(self.first_list()).into_iter().find(|e| e.0 == 0x0112 && e.1 == 3) {
            raw[e.3..e.3 + 2].copy_from_slice(&two(value as u16));
            return Some(raw);
        }
        // Without it, the list is written again at the end with one more line. The rest does not move
        let list = self.first_list();
        let count = self.short(list)? as usize;
        let lines = self.raw.get(list + 2..list + 2 + count * 12)?;
        let next = self.long(list + 2 + count * 12).unwrap_or(0);
        let mut new = [&two(0x0112)[..], &two(3), &four(1), &two(value as u16), &[0, 0]].concat();
        let before = (0..count).take_while(|n| self.short(list + 2 + n * 12).is_some_and(|t| t < 0x0112)).count() * 12;
        new = [&two(count as u16 + 1)[..], &lines[..before], &new, &lines[before..], &four(next)].concat();
        if raw.len() % 2 == 1 {
            raw.push(0);
        }
        let place = four(raw.len() as u32);
        raw[4..8].copy_from_slice(&place);
        raw.extend(new);
        Some(raw)
    }
}

const EXIF: u32 = 0x8769;
const GPS: u32 = 0x8825;

fn tidy(n: f64) -> String {
    let text = format!("{n:.1}");
    text.trim_end_matches(".0").to_string()
}

/// Where each block of a JPEG is: marker, start (at the FF) and end.
pub fn blocks(jpeg: &[u8]) -> Vec<(u8, usize, usize)> {
    let mut out = Vec::new();
    let mut at = 2;
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return out;
    }
    while at + 4 <= jpeg.len() && jpeg[at] == 0xFF {
        let marker = jpeg[at + 1];
        if marker == 0xDA {
            break;
        }
        if marker == 0xFF {
            at += 1;
            continue;
        }
        let end = at + 2 + u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]) as usize;
        if end > jpeg.len() {
            break;
        }
        out.push((marker, at, end));
        at = end;
    }
    out
}

fn exif_block(jpeg: &[u8]) -> Option<(usize, usize)> {
    blocks(jpeg).into_iter().find(|(m, a, _)| *m == 0xE1 && jpeg[a + 4..].starts_with(b"Exif\0\0")).map(|(_, a, b)| (a, b))
}

pub fn exif_of_jpeg(jpeg: &[u8]) -> Option<Exif> {
    let (a, b) = exif_block(jpeg)?;
    Exif::new(&jpeg[a + 4..b])
}

/// For formats that keep it somewhere inside: it is looked for by its beginning.
pub fn exif_anywhere(data: &[u8]) -> Option<Exif> {
    let near = &data[..data.len().min(4 << 20)];
    let at = near.windows(8).position(|w| w == b"Exif\0\0II" || w == b"Exif\0\0MM")?;
    Exif::new(&data[at..data.len().min(at + (256 << 10))])
}

/// The JPEG with this camera data instead of the one it had.
pub fn with_exif(jpeg: &[u8], exif: &[u8]) -> Vec<u8> {
    let size = exif.len() + 8;
    if size > 0xFFFF || !jpeg.starts_with(&[0xFF, 0xD8]) {
        return jpeg.to_vec();
    }
    let rest = |out: &mut Vec<u8>| match exif_block(jpeg) {
        Some((a, b)) => {
            out.extend_from_slice(&jpeg[2..a]);
            out.extend_from_slice(&jpeg[b..]);
        }
        None => out.extend_from_slice(&jpeg[2..]),
    };
    let mut out = Vec::with_capacity(jpeg.len() + size + 2);
    out.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE1]);
    out.extend_from_slice(&(size as u16).to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(exif);
    rest(&mut out);
    out
}

/// The same JPEG saying that it has to be turned another way: not one pixel changes.
pub fn turned(jpeg: &[u8], orientation: u8) -> Vec<u8> {
    let exif = exif_of_jpeg(jpeg).and_then(|e| e.with_orientation(orientation));
    // A block with nothing but the orientation
    let alone = || {
        let mut e = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        e.extend_from_slice(&[orientation, 0, 0, 0, 0, 0, 0, 0]);
        e
    };
    match exif {
        Some(e) => with_exif(jpeg, &e),
        // Broken data: better not to touch it
        None if exif_of_jpeg(jpeg).is_some() => Vec::new(),
        None => with_exif(jpeg, &alone()),
    }
}

/// As a matrix: where the axes of the stored picture go.
const ALL: [[i8; 4]; 8] = [
    [1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 0, -1],
    [1, 0, 0, -1],
    [0, 1, 1, 0],
    [0, -1, 1, 0],
    [0, -1, -1, 0],
    [0, 1, -1, 0],
];

pub fn axes(orientation: u8) -> [i8; 4] {
    ALL[(orientation.clamp(1, 8) - 1) as usize]
}

/// The orientation that results from turning (a quarter to the right) or mirroring something that already
/// had one.
pub fn after(orientation: u8, turn: Turn) -> u8 {
    let t = match turn {
        Turn::Right => [0, -1, 1, 0],
        Turn::Left => [0, 1, -1, 0],
        Turn::Mirror => [-1, 0, 0, 1],
        Turn::Flip => [1, 0, 0, -1],
    };
    let m = axes(orientation);
    let product = [t[0] * m[0] + t[1] * m[2], t[0] * m[1] + t[1] * m[3], t[2] * m[0] + t[3] * m[2], t[2] * m[1] + t[3] * m[3]];
    ALL.iter().position(|a| *a == product).map_or(1, |i| i as u8 + 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Right,
    Left,
    Mirror,
    Flip,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_jpeg() -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_fn(6, 4, |x, _| image::Rgb([x as u8 * 40, 0, 0])).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_jpeg_is_turned_without_touching_its_pixels() {
        let jpeg = small_jpeg();
        let t = turned(&jpeg, 6);
        assert_eq!(exif_of_jpeg(&t).unwrap().orientation(), 6);
        let again = turned(&t, 8);
        assert_eq!((exif_of_jpeg(&again).unwrap().orientation(), again.len()), (8, t.len()));
        assert!(t.ends_with(&jpeg[jpeg.len() - 60..]));
        let img = image::load_from_memory(&t).unwrap();
        assert_eq!((img.width(), img.height()), (6, 4));
    }

    #[test]
    fn turns_add_up() {
        use Turn::*;
        assert_eq!([1, 6, 3, 8].map(|o| after(o, Right)), [6, 3, 8, 1]);
        assert_eq!([1, 8, 3, 6].map(|o| after(o, Left)), [8, 3, 6, 1]);
        assert_eq!((after(1, Mirror), after(1, Flip)), (2, 4));
        for o in 1..=8 {
            assert_eq!(after(after(o, Left), Right), o);
            assert_eq!(after(after(o, Mirror), Mirror), o);
            assert_eq!(after(after(o, Mirror), Flip), after(after(o, Right), Right));
        }
    }

    #[test]
    fn camera_data() {
        // Big endian, with a camera, an exposure of 1/200 and a place
        let mut e = b"MM\0*\0\0\0\x08".to_vec();
        let entry = |tag: u16, kind: u16, many: u32, value: u32| [&tag.to_be_bytes()[..], &kind.to_be_bytes(), &many.to_be_bytes(), &value.to_be_bytes()].concat();
        e.extend([0, 3]);
        e.extend(entry(0x0110, 2, 8, 100));
        e.extend(entry(0x8769, 4, 1, 120));
        e.extend(entry(0x8825, 4, 1, 180));
        e.resize(100, 0);
        e.extend(b"Miau X1\0");
        e.resize(120, 0);
        e.extend([0, 2]);
        e.extend(entry(0x829A, 5, 1, 150));
        e.extend(entry(0x9003, 2, 20, 158));
        e.resize(150, 0);
        e.extend([0, 0, 0, 1, 0, 0, 0, 200]);
        e.extend(b"2026:12:24 18:30:05\0");
        e.resize(180, 0);
        e.extend([0, 4]);
        e.extend(entry(1, 2, 2, u32::from_be_bytes(*b"N\0\0\0")));
        e.extend(entry(2, 5, 3, 240));
        e.extend(entry(3, 2, 2, u32::from_be_bytes(*b"W\0\0\0")));
        e.extend(entry(4, 5, 3, 240));
        e.resize(240, 0);
        for n in [17u32, 1, 30, 1, 0, 1] {
            e.extend(n.to_be_bytes());
        }
        let x = Exif::new(&e).unwrap();
        assert_eq!(x.told(), [("Cámara", "Miau X1".to_string()), ("Exposición", "1/200 s".into())]);
        assert_eq!(x.taken().unwrap().to_string(), "2026-12-24 18:30:05");
        assert_eq!(x.place(), Some((17.5, -17.5)));
        assert_eq!(x.orientation(), 1);
        // It had no orientation: it is added, and the rest is still there
        let t = Exif::new(&x.with_orientation(6).unwrap()).unwrap();
        assert_eq!((t.orientation(), t.told(), t.place()), (6, x.told(), x.place()));
        // Cut anywhere, it says less but does not fail
        for end in 0..e.len() {
            if let Some(x) = Exif::new(&e[..end]) {
                let _ = (x.told(), x.taken(), x.place());
            }
        }
    }
}
