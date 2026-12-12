use gtk4::gdk;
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
        icon_theme.set_theme_name(Some(&theme));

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
    let img = if !icon_name.is_empty() && Path::new(icon_name).is_file() {
        gtk4::Image::from_file(icon_name)
    } else if !icon_name.is_empty() {
        if let Some(display) = gdk::Display::default() {
            let theme = gtk4::IconTheme::for_display(&display);
            if theme.has_icon(icon_name) {
                gtk4::Image::from_icon_name(icon_name)
            } else {
                let lower = icon_name.to_lowercase();
                if theme.has_icon(&lower) {
                    gtk4::Image::from_icon_name(&lower)
                } else if let Some(pixmap) = find_in_pixmaps(icon_name) {
                    gtk4::Image::from_file(pixmap)
                } else {
                    // Fallback: try stripping reverse-DNS prefix (e.g. org.kde.dolphin -> dolphin)
                    let short = icon_name.rsplit('.').next().unwrap_or(icon_name);
                    if theme.has_icon(short) {
                        gtk4::Image::from_icon_name(short)
                    } else {
                        gtk4::Image::from_icon_name(icon_name)
                    }
                }
            }
        } else {
            gtk4::Image::from_icon_name(icon_name)
        }
    } else {
        gtk4::Image::from_icon_name("application-x-executable")
    };

    img.set_pixel_size(pixel_size);
    img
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
