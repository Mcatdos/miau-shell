//! The colors of the shell in this window. What each thing measures keeps its own: the processor is blue, the
//! memory purple… in every theme.

use super::charts;
use crate::theme::{Rgb, Theme};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

const CSS: &str = include_str!("ui/style.css");

#[derive(serde::Deserialize)]
#[serde(default)]
struct Shell {
    theme: Theme,
    dark: bool,
}

impl Default for Shell {
    fn default() -> Self {
        Self { theme: Theme::default(), dark: true }
    }
}

thread_local! {
    static STYLE: RefCell<Option<(gtk4::CssProvider, String)>> = const { RefCell::new(None) };
    static WATCH: RefCell<Option<gio::FileMonitor>> = const { RefCell::new(None) };
}

fn file() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("miau-shell/config.json")
}

pub fn load() {
    if let Some(s) = gtk4::Settings::default() {
        // GTK fades the text cursor in and out, redrawing the window sixty times per second
        s.set_gtk_cursor_blink(false);
        if let Some(font) = crate::kde_look::system_font() {
            s.set_gtk_font_name(Some(&font));
        }
    }
    refresh();
    // Whatever is changed in the shell is seen here at once
    let watch = gio::File::for_path(file()).monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
    let Ok(watch) = watch else { return };
    let waiting = Rc::new(Cell::new(false));
    watch.connect_changed(move |_, _, _, _| {
        if !waiting.replace(true) {
            let waiting = waiting.clone();
            glib::timeout_add_local_once(Duration::from_millis(150), move || {
                waiting.set(false);
                refresh();
            });
        }
    });
    WATCH.replace(Some(watch));
}

fn refresh() {
    let Some(display) = gdk::Display::default() else { return };
    let shell: Shell = std::fs::read(file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    let css = variables(&shell.theme, shell.dark) + CSS;
    charts::set_light(!shell.dark);
    if let Some(s) = gtk4::Settings::default() {
        s.set_gtk_application_prefer_dark_theme(shell.dark);
    }
    STYLE.with_borrow_mut(|slot| {
        let (provider, now) = slot.get_or_insert_with(|| {
            let provider = gtk4::CssProvider::new();
            gtk4::style_context_add_provider_for_display(&display, &provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
            (provider, String::new())
        });
        if *now != css {
            provider.load_from_string(&css);
            *now = css;
        }
    });
}

fn variables(theme: &Theme, dark: bool) -> String {
    let (ground, ink) = if dark {
        (theme.tint.mix(Rgb::BLACK, 0.38), theme.text.mix(theme.tint, 0.06))
    } else {
        (Rgb(244, 246, 250).mix(theme.accent, 0.04), Rgb(15, 23, 42))
    };
    let (raised, menu) = if dark {
        (ground.mix(Rgb::WHITE, 0.035), ground.mix(Rgb::WHITE, 0.085))
    } else {
        (Rgb::WHITE, Rgb::WHITE)
    };
    let (accent, soft) = if dark {
        (theme.accent, theme.accent.mix(Rgb::WHITE, 0.45))
    } else {
        (theme.accent.mix(Rgb::BLACK, 0.25), theme.accent.mix(Rgb::BLACK, 0.5))
    };
    format!(
        ":root {{ --ground: {}; --raised: {}; --menu: {}; --ink: {}; --accent: {}; --soft: {}; --round: {:.3}; }}\n",
        ground.hex(),
        raised.hex(),
        menu.hex(),
        ink.hex(),
        accent.hex(),
        soft.hex(),
        theme.roundness,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_that_is_used_is_given() {
        let given = variables(&Theme::default(), true) + &variables(&Theme::default(), false);
        for name in CSS.split("var(").skip(1).filter_map(|t| t.split(')').next()) {
            assert!(given.contains(&format!("{name}:")), "{name}");
        }
    }
}
