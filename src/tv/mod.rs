//! TV mode, for playing from the sofa: everything in big and with a controller, as the Big Picture of Steam.
//! It runs in its own process, `miau-shell tv`, and it is made of pieces that know little of each other:
//!
//! - `games/`: where the games come from. One file for each source.
//! - `pad`: what is asked for, with a controller, the keyboard or the mouse.
//! - `pages/`: the screens. `page` says what they have to know how to do.
//! - `stage` and `views/`: the games drawn, and each way of laying them out.
//! - `backdrop`: what is behind. `veil`: the WebP animations that go over everything.
//! - `theme` and `themes/`: what changes all of that, and how it is installed.
//! - `front`: who is over whom: the game, this or Steam.
//! - `window`: puts them together.

mod art;
mod backdrop;
mod front;
mod games;
mod pad;
mod page;
mod pages;
mod stage;
mod theme;
mod veil;
mod views;
mod window;

pub use games::steam_sizes;

use gtk4::prelude::*;
use gtk4::{gio, glib};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

pub const APP_ID: &str = "dev.obed.MiauTV";
/// First argument of the program.
pub const WORD: &str = "tv";
const SHOW: &str = "Show";
const PLACE: &str = "/dev/obed/MiauTV";
const INSTALL: &str = "--instalar";
const ICON: &str = include_str!("tv.svg");

/// What the user has chosen, in `~/.config/miau-shell/tv/config.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub theme: String,
    pub favorites: Vec<String>,
    /// The animations to come in and to leave, and the one to open a game.
    pub hello: bool,
    pub clips: bool,
    /// Name of the output it opens on, or empty for the one that is being used.
    pub screen: String,
}

impl Default for Config {
    fn default() -> Self {
        Self { theme: theme::USUAL.into(), favorites: Vec::new(), hello: true, clips: true, screen: String::new() }
    }
}

impl Config {
    fn load() -> Self {
        std::fs::read(theme::folder().join("config.json")).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }

    /// First beside it: with the disk full the old one stays.
    fn save(&self) {
        let file = theme::folder().join("config.json");
        let new = file.with_extension("json.new");
        let _ = std::fs::create_dir_all(theme::folder());
        let Ok(text) = serde_json::to_string_pretty(self) else { return };
        if std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &file)).is_err() {
            let _ = std::fs::remove_file(new);
        }
    }
}

/// Pixels for each unit of the drawings, which are made for 1280x800.
fn unit(w: f32, h: f32) -> f32 {
    (h / 800.0).min(w / 1200.0).max(0.4)
}

/// `miau-shell tv [--instalar theme]`
pub fn run(args: Vec<std::ffi::OsString>) {
    crate::state::call_process(c"miau-tv");
    if let Some(at) = args.iter().position(|a| a == INSTALL) {
        let said = args.get(at + 1).ok_or("¿Qué tema? miau-shell tv --instalar archivo.miautema".to_string()).and_then(|f| theme::install(Path::new(f)));
        match said {
            Ok(t) => {
                let mut c = Config::load();
                c.theme = t.id;
                c.save();
                println!("Tema {} instalado", t.name);
            }
            Err(why) => {
                eprintln!("{why}");
                std::process::exit(1);
            }
        }
        return;
    }
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok();
    if let Some(bus) = bus.as_ref().filter(|b| !only_one(b)) {
        // The one that is open comes to the front
        let _ = bus.emit_signal(None, PLACE, APP_ID, SHOW, None);
        let _ = bus.flush_sync(gio::Cancellable::NONE);
        println!("El modo TV ya estaba abierto");
        return;
    }
    crate::state::draw_everything_with_gpu();
    glib::set_prgname(Some(APP_ID));
    glib::set_application_name("Modo TV");
    if gtk4::init().is_err() {
        eprintln!("El modo TV necesita una sesión gráfica");
        std::process::exit(1);
    }
    if let Some((s, font)) = gtk4::Settings::default().zip(crate::kde_look::system_font()) {
        s.set_gtk_font_name(Some(&font));
    }
    crate::icons::apply_kde_icon_theme();
    let tv = window::Tv::new();
    let _listening = bus.as_ref().map(|bus| {
        let tv = tv.clone();
        bus.subscribe_to_signal(None, Some(APP_ID), Some(SHOW), Some(PLACE), None, gio::DBusSignalFlags::NONE, move |_| tv.come_back())
    });
    tv.start();
    crate::ui::run_until_closed(tv.win(), Duration::from_secs(3));
    front::stop();
}

/// Two would fight for the controller. The name is kept while `bus` is.
fn only_one(bus: &gio::DBusConnection) -> bool {
    // 4: do not wait in line
    let asked = bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "RequestName",
        Some(&(APP_ID, 4u32).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    );
    asked.ok().and_then(|r| r.child_value(0).get::<u32>()) != Some(3)
}

/// Opens it from the shell.
pub fn open() {
    crate::apps::run_command(&crate::photos::own_path().to_string_lossy(), &[WORD]);
}

/// Puts it among the applications. Only writes when something is different.
pub fn install() {
    let Some(data) = dirs::data_dir() else { return };
    let program = crate::photos::own_path().to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Modo TV\nGenericName=Juegos en pantalla completa\nComment=Tus juegos en grande, para el control y el sillón\n\
         Exec=\"{program}\" {WORD}\nIcon={APP_ID}\nTerminal=false\nCategories=Game;Utility;\nKeywords=juegos;gaming;consola;mando;control;tele;steam;big picture;gamepad;\n\
         StartupWMClass={APP_ID}\n"
    );
    crate::photos::put(data.join("icons/hicolor/scalable/apps").join(format!("{APP_ID}.svg")), ICON);
    crate::photos::put(data.join("applications").join(format!("{APP_ID}.desktop")), &text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config_of_before() {
        let c: Config = serde_json::from_str(r#"{"favorites":["steam:1"],"what":3}"#).unwrap();
        assert_eq!((c.theme.as_str(), c.favorites.len(), c.hello), ("vapor", 1, true));
    }

    #[test]
    fn sizes_of_screens() {
        assert_eq!(unit(1280.0, 800.0), 1.0);
        assert!((unit(1366.0, 768.0) - 0.96).abs() < 0.001 && (unit(3840.0, 2160.0) - 2.7).abs() < 0.001);
        assert!(unit(768.0, 1366.0) < 0.7, "a screen on its side");
    }
}
