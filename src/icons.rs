use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

/// Reads the user's configured KDE Plasma icon theme from `~/.config/kdeglobals`,
/// falling back to `kreadconfig6` and finally `breeze-dark`.
pub fn detect_kde_icon_theme() -> String {
    if let Some(cfg) = dirs::config_dir() {
        let kdeglobals = cfg.join("kdeglobals");
        if let Ok(text) = fs::read_to_string(&kdeglobals) {
            let mut in_icons = false;
            for raw in text.lines() {
                let line = raw.trim();
                if line.starts_with('[') && line.ends_with(']') {
                    in_icons = line == "[Icons]";
                    continue;
                }
                if in_icons {
                    if let Some(val) = line.strip_prefix("Theme=") {
                        let t = val.trim();
                        if !t.is_empty() {
                            return t.to_string();
                        }
                    }
                }
            }
        }
    }

    if let Ok(out) = Command::new("kreadconfig6")
        .args(["--group", "Icons", "--key", "Theme"])
        .output()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return s;
        }
    }

    "breeze-dark".to_string()
}

/// Applies the detected KDE icon theme to both GTK4 global Settings and the display's IconTheme,
/// ensuring user icon dirs and pixmaps are in the search path.
pub fn apply_kde_icon_theme() -> String {
    forget_all();
    let theme = detect_kde_icon_theme();

    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_icon_theme_name(Some(&theme));
    }

    if let Some(display) = gdk::Display::default() {
        let icon_theme = gtk4::IconTheme::for_display(&display);

        // Make sure KDE/user icon directories and pixmaps are searched
        let mut extra_paths: Vec<PathBuf> = Vec::new();
        if let Some(home) = dirs::home_dir() {
            extra_paths.push(home.join(".local/share/icons"));
            extra_paths.push(home.join(".icons"));
        }
        extra_paths.push(PathBuf::from("/usr/share/icons"));
        extra_paths.push(PathBuf::from("/usr/share/pixmaps"));
        extra_paths.push(PathBuf::from("/var/lib/flatpak/exports/share/icons"));
        if let Some(data) = dirs::data_local_dir() {
            extra_paths.push(data.join("flatpak/exports/share/icons"));
        }

        let current = icon_theme.search_path();
        for p in extra_paths {
            if p.is_dir() && !current.iter().any(|c| c == &p) {
                icon_theme.add_search_path(&p);
            }
        }
    }

    theme
}

/// Resolves an icon string (absolute path, themed icon name, or pixmap stem) into a `gtk4::Image`
/// honoring the active KDE icon theme.
pub fn make_themed_icon(icon_name: &str, pixel_size: i32) -> gtk4::Image {
    let img = gtk4::Image::new();
    set_icon(&img, icon_name, pixel_size);
    img
}

/// Same, for an existing image (the launcher reuses its tiles while scrolling).
pub fn set_icon(img: &gtk4::Image, icon_name: &str, pixel_size: i32) {
    img.set_pixel_size(pixel_size);
    let key = Key::new(icon_name, pixel_size);
    let icon = cached(&key).unwrap_or_else(|| {
        let icon = match locate(icon_name, pixel_size) {
            Source::Bitmap(path) => match shrink_bitmap(&path, side(pixel_size)) {
                Some(pixels) => Icon::Picture(pixels.into_texture()),
                None => Icon::File(path),
            },
            Source::Vector(path) => match render_vector(&path, side(pixel_size)) {
                Some(texture) => Icon::Picture(texture),
                None => Icon::File(path),
            },
            Source::Themed(name) => Icon::Themed(name),
        };
        remember(key, icon.clone());
        icon
    });
    match icon {
        Icon::Picture(texture) => img.set_paintable(Some(&texture)),
        Icon::Themed(name) => img.set_icon_name(Some(&name)),
        Icon::File(path) => img.set_from_file(Some(path)),
    }
}

/// Prepares icons before they are needed, a little at a time: reading and shrinking the pictures of
/// every application takes about a second, which used to be spent while scrolling the launcher.
pub fn warm_up(names: Vec<String>, pixel_size: i32) {
    let work = async move {
        for name in names {
            let key = Key::new(&name, pixel_size);
            if cached(&key).is_some() {
                continue;
            }
            let icon = match locate(&name, pixel_size) {
                Source::Bitmap(path) => {
                    let (file, side) = (path.clone(), side(pixel_size));
                    match gio::spawn_blocking(move || shrink_bitmap(&file, side)).await {
                        Ok(Some(pixels)) => Icon::Picture(pixels.into_texture()),
                        _ => Icon::File(path),
                    }
                }
                // Only GTK knows how to draw these, and only in this thread
                Source::Vector(path) => match render_vector(&path, side(pixel_size)) {
                    Some(texture) => Icon::Picture(texture),
                    None => Icon::File(path),
                },
                Source::Themed(name) => Icon::Themed(name),
            };
            remember(key, icon);
            glib::timeout_future(Duration::from_millis(6)).await;
        }
        crate::state::trim_heap();
    };
    glib::MainContext::default().spawn_local_with_priority(glib::Priority::LOW, work);
}

/// A picture made small, read without making anyone wait. Big photos take their time.
pub async fn small_picture(path: PathBuf, pixel_size: i32) -> Option<gdk::Texture> {
    let key = Key::new(&path.to_string_lossy(), pixel_size);
    // It does not exist
    key.modified?;
    if let Some(Icon::Picture(ready)) = cached(&key) {
        return Some(ready);
    }
    let side = side(pixel_size);
    let picture = gio::spawn_blocking(move || shrink_bitmap(&path, side)).await.ok()??.into_texture();
    remember(key, Icon::Picture(picture.clone()));
    Some(picture)
}

/// Forgets every icon: the theme or the applications changed.
pub fn forget_all() {
    READY.with_borrow_mut(|r| {
        r.icons.clear();
        r.colors = None;
    });
}

#[derive(Clone)]
enum Icon {
    /// Already at the size it is shown.
    Picture(gdk::Texture),
    /// Symbolic: GTK paints it with the color of the text.
    Themed(String),
    /// Could not be read here; GTK may know better.
    File(PathBuf),
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    name: String,
    size: i32,
    /// Of icons given as a file: a notification may write another picture over the previous one.
    modified: Option<SystemTime>,
}

impl Key {
    fn new(name: &str, size: i32) -> Self {
        let modified = name
            .starts_with('/')
            .then(|| fs::metadata(name).and_then(|m| m.modified()).ok())
            .flatten();
        Self { name: name.into(), size, modified }
    }
}

/// Icons ready to be shown, with the last time each one was used.
#[derive(Default)]
struct Ready {
    icons: HashMap<Key, (Icon, u64)>,
    clock: u64,
    /// Colors of the user for the icons of KDE, once read.
    colors: Option<Vec<(&'static str, String)>>,
}

/// About 8 KB each. Dropping them all when there were 200 made a launcher with more applications
/// than that read its icons again and again while scrolling.
const MAX_READY: usize = 1024;

thread_local! {
    static READY: RefCell<Ready> = RefCell::new(Ready::default());
}

fn cached(key: &Key) -> Option<Icon> {
    READY.with_borrow_mut(|r| {
        r.clock += 1;
        let now = r.clock;
        r.icons.get_mut(key).map(|(icon, used)| {
            *used = now;
            icon.clone()
        })
    })
}

fn remember(key: Key, icon: Icon) {
    READY.with_borrow_mut(|r| {
        if r.icons.len() >= MAX_READY {
            let mut times: Vec<u64> = r.icons.values().map(|(_, used)| *used).collect();
            let (_, oldest, _) = times.select_nth_unstable(MAX_READY / 4);
            let oldest = *oldest;
            r.icons.retain(|_, (_, used)| *used > oldest);
        }
        r.clock += 1;
        let now = r.clock;
        r.icons.insert(key, (icon, now));
    });
}

enum Source {
    Bitmap(PathBuf),
    Vector(PathBuf),
    Themed(String),
}

/// Finds the file of an icon, or the name GTK has to draw it by.
fn locate(icon_name: &str, pixel_size: i32) -> Source {
    let name = if icon_name.is_empty() { "application-x-executable" } else { icon_name };
    if name.starts_with('/') && Path::new(name).is_file() {
        return file_source(name.into());
    }
    let Some(display) = gdk::Display::default() else {
        return Source::Themed(name.into());
    };
    let theme = gtk4::IconTheme::for_display(&display);
    let lower = name.to_lowercase();
    // Try also without the reverse-DNS prefix (org.kde.dolphin -> dolphin)
    let short = name.rsplit('.').next().unwrap_or(name);
    let known = if theme.has_icon(name) {
        name
    } else if theme.has_icon(&lower) {
        &lower
    } else if let Some(pixmap) = find_in_pixmaps(name) {
        return file_source(pixmap);
    } else if theme.has_icon(short) {
        short
    } else {
        name
    };
    if known.ends_with("-symbolic") {
        return Source::Themed(known.into());
    }
    // For 48 px, GTK takes the tiny drawing meant for screens with a lot of scaling instead of the big one
    let wanted = if pixel_size >= 32 { pixel_size.max(64) } else { pixel_size };
    let found = theme.lookup_icon(
        known,
        &[],
        wanted,
        max_scale() as i32,
        gtk4::TextDirection::None,
        gtk4::IconLookupFlags::empty(),
    );
    match found.file().and_then(|f| f.path()) {
        Some(path) if !path.to_string_lossy().contains("-symbolic.") => file_source(path),
        _ => Source::Themed(known.into()),
    }
}

fn file_source(path: PathBuf) -> Source {
    let is = |ext: &str| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
    if is("svg") || is("svgz") {
        Source::Vector(path)
    } else {
        Source::Bitmap(path)
    }
}

/// Pixels per side of an icon shown at `pixel_size`.
fn side(pixel_size: i32) -> u32 {
    pixel_size.max(1) as u32 * max_scale()
}

struct Pixels {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

impl Pixels {
    fn into_texture(self) -> gdk::Texture {
        texture(self.w, self.h, self.w as usize * 4, gdk::MemoryFormat::R8g8b8a8, self.rgba)
    }
}

/// GTK would keep a 1024 px bitmap whole in memory (4 MB per application).
fn shrink_bitmap(path: &Path, side: u32) -> Option<Pixels> {
    let mut reader = image::ImageReader::open(path).ok()?;
    if reader.format().is_none() {
        reader = reader.with_guessed_format().ok()?;
    }
    let full = reader.decode().ok()?;
    let small = if full.width().max(full.height()) > side {
        full.resize(side, side, image::imageops::FilterType::Triangle)
    } else {
        full
    }
    .into_rgba8();
    let (w, h) = small.dimensions();
    Some(Pixels { w, h, rgba: small.into_raw() })
}

/// GTK would trace every line of an SVG again in each redraw.
fn render_vector(path: &Path, side: u32) -> Option<gdk::Texture> {
    if path.to_string_lossy().contains("-symbolic.") {
        return None;
    }
    // GTK only reads files, and only when it draws
    let painted = with_user_colors(path);
    let icon = gtk4::IconPaintable::for_file(&gio::File::for_path(painted.as_deref().unwrap_or(path)), side as i32, 1);
    let snapshot = gtk4::Snapshot::new();
    icon.snapshot(&snapshot, side as f64, side as f64);
    let node = snapshot.to_node();
    let mut surface =
        gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, side as i32, side as i32).ok()?;
    {
        let cr = gtk4::cairo::Context::new(&surface).ok()?;
        node.iter().for_each(|n| n.draw(&cr));
    }
    if let Some(copy) = painted {
        let _ = fs::remove_file(copy);
    }
    node?;
    surface.flush();
    let stride = surface.stride() as usize;
    let pixels = surface.data().ok()?.to_vec();
    // Cairo stores each pixel as a native 32-bit number
    let format = if cfg!(target_endian = "little") {
        gdk::MemoryFormat::B8g8r8a8Premultiplied
    } else {
        gdk::MemoryFormat::A8r8g8b8Premultiplied
    };
    Some(texture(side, side, stride, format, pixels))
}

/// Copy of a KDE icon with the colors of the user, if it is one of those that change with them.
fn with_user_colors(path: &Path) -> Option<PathBuf> {
    let svg = fs::read_to_string(path).ok()?;
    if !svg.contains("ColorScheme-") {
        return None;
    }
    let colors = READY.with_borrow_mut(|r| {
        r.colors
            .get_or_insert_with(|| {
                let settings = dirs::config_dir().map(|d| d.join("kdeglobals"));
                scheme_colors(&settings.and_then(|p| fs::read_to_string(p).ok()).unwrap_or_default())
            })
            .clone()
    });
    let copy = glib::user_runtime_dir().join(format!("miau-shell-icon-{}.svg", std::process::id()));
    fs::write(&copy, recolored(&svg, &colors)?).ok()?;
    Some(copy)
}

/// Names of the classes of KDE icons, and their color.
fn scheme_colors(settings: &str) -> Vec<(&'static str, String)> {
    let value = |group: &str, key: &str| {
        let header = format!("[{group}]");
        let line = settings
            .lines()
            .map(str::trim)
            .skip_while(|l| *l != header)
            .skip(1)
            .take_while(|l| !l.starts_with('['))
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))?;
        let rgb: Vec<u8> = line.split(',').filter_map(|n| n.trim().parse().ok()).collect();
        (rgb.len() >= 3).then(|| format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]))
    };
    [
        ("Highlight", value("Colors:Selection", "BackgroundNormal")),
        ("Accent", value("General", "AccentColor").or_else(|| value("Colors:Selection", "BackgroundNormal"))),
        ("Text", value("Colors:Window", "ForegroundNormal")),
        ("Background", value("Colors:Window", "BackgroundNormal")),
        ("PositiveText", value("Colors:Window", "ForegroundPositive")),
        ("NeutralText", value("Colors:Window", "ForegroundNeutral")),
        ("NegativeText", value("Colors:Window", "ForegroundNegative")),
    ]
    .into_iter()
    .filter_map(|(name, color)| Some((name, color?)))
    .collect()
}

/// Changes the color in each `.ColorScheme-Name { color: #rrggbb; }`.
fn recolored(svg: &str, colors: &[(&str, String)]) -> Option<String> {
    let mut out = svg.to_string();
    let mut changed = false;
    for (name, color) in colors {
        let class = format!(".ColorScheme-{name}");
        let mut from = 0;
        while let Some(at) = out[from..].find(&class).map(|i| from + i + class.len()) {
            from = at;
            // Not `.ColorScheme-TextSomething`
            if out[at..].starts_with(|c: char| c.is_ascii_alphanumeric()) {
                continue;
            }
            let Some(end) = out[at..].find('}').map(|i| at + i) else {
                break;
            };
            let Some(hash) = out[at..end].find('#').map(|i| at + i) else {
                continue;
            };
            let digits = out[hash + 1..].bytes().take_while(u8::is_ascii_hexdigit).count();
            out.replace_range(hash..hash + 1 + digits, color);
            changed = true;
        }
    }
    changed.then_some(out)
}

fn texture(w: u32, h: u32, stride: usize, format: gdk::MemoryFormat, pixels: Vec<u8>) -> gdk::Texture {
    let bytes = glib::Bytes::from_owned(pixels);
    gdk::MemoryTexture::new(w as i32, h as i32, format, &bytes, stride).upcast()
}

/// Biggest scale factor among the connected monitors.
fn max_scale() -> u32 {
    let Some(display) = gdk::Display::default() else {
        return 1;
    };
    let monitors = display.monitors();
    (0..monitors.n_items())
        .filter_map(|i| monitors.item(i).and_downcast::<gdk::Monitor>())
        .map(|m| m.scale_factor().max(1) as u32)
        .max()
        .unwrap_or(1)
}

/// Picks the first available icon name in the active KDE theme from a priority list.
pub fn make_first_available_icon(candidates: &[&str], pixel_size: i32) -> gtk4::Image {
    if let Some(display) = gdk::Display::default() {
        let theme = gtk4::IconTheme::for_display(&display);
        for &name in candidates {
            if theme.has_icon(name) {
                let img = gtk4::Image::from_icon_name(name);
                img.set_pixel_size(pixel_size);
                return img;
            }
        }
    }
    make_themed_icon(candidates.first().copied().unwrap_or("application-x-executable"), pixel_size)
}

fn find_in_pixmaps(name: &str) -> Option<PathBuf> {
    // The ones of the shell too: GTK does not see a folder that was made after it looked
    let own = dirs::data_dir().map(|d| d.join("icons/hicolor/scalable/apps"));
    let folders = [Some(PathBuf::from("/usr/share/pixmaps")), own];
    folders.into_iter().flatten().find_map(|base| {
        let files = ["svg", "png", "xpm", "ico"].map(|ext| base.join(format!("{name}.{ext}")));
        files.into_iter().find(|p| p.is_file())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kde_icons_take_the_colors_of_the_user() {
        let settings = "[General]\nAccentColor=255,105,180\n[Colors:Selection]\nBackgroundNormal=200,60,120\n";
        let colors = scheme_colors(settings);
        assert_eq!(colors, [("Highlight", "#c83c78".to_string()), ("Accent", "#ff69b4".to_string())]);
        let svg = ".ColorScheme-Text { color:#eff0f1; } .ColorScheme-Highlight {\n color:#3daee9;\n} .ColorScheme-HighlightedText{color:#fff}";
        let out = recolored(svg, &colors).unwrap();
        assert_eq!(out, ".ColorScheme-Text { color:#eff0f1; } .ColorScheme-Highlight {\n color:#c83c78;\n} .ColorScheme-HighlightedText{color:#fff}");
        assert_eq!(recolored("<svg/>", &colors), None);
    }
}
