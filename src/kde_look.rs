//! The font and the icons chosen in System Settings, also when they change.

use crate::state::{notify_layout_change, notify_widgets_change, SharedState};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
struct Font {
    family: String,
    points: f64,
    /// From 100 to 900.
    weight: u32,
    italic: bool,
}

thread_local! {
    static PROVIDER: RefCell<Option<gtk4::CssProvider>> = const { RefCell::new(None) };
}

/// Uses them, and follows them from now on.
pub fn follow(state: &SharedState) {
    let Some(file) = dirs::config_dir().map(|d| d.join("kdeglobals")) else {
        return;
    };
    let read = {
        let file = file.clone();
        move || font_in(&std::fs::read_to_string(&file).unwrap_or_default())
    };
    apply(read().as_ref());
    let Ok(monitor) = gio::File::for_path(&file).monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) else {
        return;
    };
    let (state, waiting) = (state.clone(), Rc::new(Cell::new(false)));
    // System Settings writes it several times in a row
    monitor.connect_changed(move |_, _, _, _| {
        if waiting.replace(true) {
            return;
        }
        let (state, waiting, read) = (state.clone(), waiting.clone(), read.clone());
        glib::timeout_add_local_once(Duration::from_millis(500), move || {
            waiting.set(false);
            apply(read().as_ref());
            if crate::icons::detect_kde_icon_theme() != state.borrow().kde_icon_theme {
                state.borrow_mut().reload_kde_icons();
                notify_layout_change(&state);
                notify_widgets_change(&state);
            }
        });
    });
    // For as long as the shell lives
    std::mem::forget(monitor);
}

/// Family and size, as GTK writes it.
pub fn system_font() -> Option<String> {
    let text = std::fs::read_to_string(dirs::config_dir()?.join("kdeglobals")).ok()?;
    font_in(&text).map(|f| format!("{} {}", f.family, f.points))
}

fn apply(font: Option<&Font>) {
    PROVIDER.with_borrow_mut(|slot| {
        let provider = slot.get_or_insert_with(|| {
            let provider = gtk4::CssProvider::new();
            if let Some(display) = gdk::Display::default() {
                gtk4::style_context_add_provider_for_display(&display, &provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
            }
            provider
        });
        provider.load_from_string(&font.map(css).unwrap_or_default());
    });
}

fn css(f: &Font) -> String {
    let family = f.family.replace(['"', '\\'], "");
    let style = if f.italic { "italic" } else { "normal" };
    format!(
        ".desk-name, .desk-rename {{ font-family: \"{family}\"; font-size: {}pt; font-weight: {}; font-style: {style}; }}",
        f.points, f.weight
    )
}

/// The general font, as Qt writes it: family, points, pixels, hint, weight, style...
fn font_in(kdeglobals: &str) -> Option<Font> {
    let mut general = false;
    let line = kdeglobals.lines().map(str::trim).find_map(|line| {
        if line.starts_with('[') {
            general = line == "[General]";
        }
        line.strip_prefix("font=").filter(|_| general)
    })?;
    let parts: Vec<&str> = line.split(',').map(str::trim).collect();
    let number = |i: usize| parts.get(i).and_then(|p| p.parse::<f64>().ok());
    let family = parts.first().filter(|f| !f.is_empty())?.to_string();
    let points = number(1).filter(|p| (4.0..=40.0).contains(p)).unwrap_or(10.0);
    // Until Qt 5 it went from 0 to 99, with 50 for the normal one
    let weight = match number(4).unwrap_or(400.0) as u32 {
        w @ 100..=900 => w,
        w if w >= 63 => 700,
        w if w < 50 => 300,
        _ => 400,
    };
    Some(Font { family, points, weight, italic: parts.get(5).is_some_and(|i| *i != "0") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_as_qt_writes_them() {
        let f = font_in("[Colors]\nfont=No,1\n[General]\nfont=Aller,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1\n").unwrap();
        assert_eq!(f, Font { family: "Aller".into(), points: 10.0, weight: 400, italic: false });
        assert!(css(&f).contains("font-family: \"Aller\"; font-size: 10pt; font-weight: 400; font-style: normal"));
        let old = font_in("[General]\nfont=Noto Sans,11,-1,5,75,1,0,0,0,0").unwrap();
        assert_eq!((old.weight, old.italic), (700, true));
        assert_eq!(font_in("[General]\nmenuFont=x\n"), None);
    }
}
