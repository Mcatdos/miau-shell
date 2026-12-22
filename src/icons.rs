use gtk4::gdk;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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
    match resolve(icon_name) {
        Resolved::File(path) => set_file(img, &path, pixel_size),
        Resolved::Themed(name) => match themed_texture(&name, pixel_size) {
            Some(texture) => img.set_paintable(Some(&texture)),
            None => img.set_icon_name(Some(&name)),
        },
    }
}

enum Resolved {
    File(PathBuf),
    Themed(String),
}

fn resolve(icon_name: &str) -> Resolved {
    if icon_name.is_empty() {
        return Resolved::Themed("application-x-executable".into());
    }
    if icon_name.starts_with('/') && Path::new(icon_name).is_file() {
        return Resolved::File(icon_name.into());
    }
    let Some(display) = gdk::Display::default() else {
        return Resolved::Themed(icon_name.into());
    };
    let theme = gtk4::IconTheme::for_display(&display);
    let lower = icon_name.to_lowercase();
    for name in [icon_name, &lower] {
        if theme.has_icon(name) {
            return Resolved::Themed(name.into());
        }
    }
    if let Some(pixmap) = find_in_pixmaps(icon_name) {
        return Resolved::File(pixmap);
    }
    // Try without the reverse-DNS prefix (org.kde.dolphin -> dolphin)
    let short = icon_name.rsplit('.').next().unwrap_or(icon_name);
    Resolved::Themed(if theme.has_icon(short) { short } else { icon_name }.into())
}

/// Icon of the theme as a picture. Not the symbolic ones: those take the color of the text.
fn themed_texture(name: &str, pixel_size: i32) -> Option<gdk::Texture> {
    if name.ends_with("-symbolic") {
        return None;
    }
    let theme = gtk4::IconTheme::for_display(&gdk::Display::default()?);
    let found = theme.lookup_icon(
        name,
        &[],
        pixel_size,
        max_scale() as i32,
        gtk4::TextDirection::None,
        gtk4::IconLookupFlags::empty(),
    );
    let path = found.file()?.path()?;
    small_texture(&path, pixel_size)
}

fn set_file(img: &gtk4::Image, path: &Path, pixel_size: i32) {
    match small_texture(path, pixel_size) {
        Some(texture) => img.set_paintable(Some(&texture)),
        None => img.set_from_file(Some(path)),
    }
}

thread_local! {
    static SMALL: RefCell<HashMap<(PathBuf, i32), gdk::Texture>> = RefCell::new(HashMap::new());
}

/// Icon file as a picture of the size it is shown at. GTK would keep a 1024 px bitmap whole in memory
/// (4 MB per application), and would trace every line of an SVG again in each redraw.
fn small_texture(path: &Path, pixel_size: i32) -> Option<gdk::Texture> {
    let key = (path.to_path_buf(), pixel_size);
    if let Some(t) = SMALL.with_borrow(|c| c.get(&key).cloned()) {
        return Some(t);
    }
    let side = pixel_size.max(1) as u32 * max_scale();
    let is = |ext: &str| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
    let texture = if is("svg") || is("svgz") {
        if path.to_string_lossy().contains("-symbolic.") {
            return None;
        }
        render_vector(path, side)?
    } else {
        shrink_bitmap(path, side)?
    };
    SMALL.with_borrow_mut(|c| {
        // About 10 KB each: enough for a whole launcher, and it never grows without limit
        if c.len() >= 200 {
            c.clear();
        }
        c.insert(key, texture.clone());
    });
    Some(texture)
}

fn shrink_bitmap(path: &Path, side: u32) -> Option<gdk::Texture> {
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
    Some(texture(w, h, w as usize * 4, gdk::MemoryFormat::R8g8b8a8, small.into_raw()))
}

fn render_vector(path: &Path, side: u32) -> Option<gdk::Texture> {
    let icon = gtk4::IconPaintable::for_file(&gtk4::gio::File::for_path(path), side as i32, 1);
    let snapshot = gtk4::Snapshot::new();
    icon.snapshot(&snapshot, side as f64, side as f64);
    let node = snapshot.to_node()?;
    let mut surface =
        gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, side as i32, side as i32).ok()?;
    {
        let cr = gtk4::cairo::Context::new(&surface).ok()?;
        node.draw(&cr);
    }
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

fn texture(w: u32, h: u32, stride: usize, format: gdk::MemoryFormat, pixels: Vec<u8>) -> gdk::Texture {
    let bytes = gtk4::glib::Bytes::from_owned(pixels);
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
    let base = Path::new("/usr/share/pixmaps");
    for ext in ["svg", "png", "xpm", "ico"] {
        let p = base.join(format!("{name}.{ext}"));
        if p.is_file() {
            return Some(p);
        }
    }
    None
}
