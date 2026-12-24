//! Screenshots, recordings and other small helpers, and the plugins the user writes.

use crate::apps::run_command;
use crate::notifications::{Notice, NotificationCenter};
use crate::osd::Osd;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use serde::Deserialize;
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

/// Time for the panel to go away before the picture is taken.
const PANEL_GOES: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shot {
    Region,
    Screen,
    Window,
    Everything,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Film {
    Region,
    Screen,
    Window,
}

/// A button of the user, from a file in the plugins folder.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Plugin {
    pub name: String,
    pub icon: String,
    /// What a click does.
    pub run: String,
    pub menu: Vec<PluginOption>,
    /// Its first line is shown beside the icon.
    pub text: String,
    /// Seconds between one reading of `text` and the next.
    pub every: u32,
    /// Also on the taskbar.
    pub bar: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PluginOption {
    pub name: String,
    pub icon: String,
    pub run: String,
}

struct Inner {
    notifs: NotificationCenter,
    osd: Osd,
    folder: PathBuf,
    plugins: RefCell<Vec<Plugin>>,
    /// Files that could not be understood, and why.
    broken: RefCell<Vec<(String, String)>>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    reading: Cell<bool>,
    /// What keeps the computer awake.
    awake: RefCell<Vec<(&'static str, u32)>>,
    on_change: RefCell<Vec<Rc<dyn Fn()>>>,
}

#[derive(Clone)]
pub struct Tools(Rc<Inner>);

pub fn has(program: &str) -> bool {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|d| d.join(program).is_file())
}

impl Tools {
    pub fn new(notifs: NotificationCenter, osd: Osd) -> Self {
        let me = Self(Rc::new(Inner {
            notifs,
            osd,
            folder: dirs::config_dir().unwrap_or_default().join("miau-shell/plugins"),
            plugins: RefCell::default(),
            broken: RefCell::default(),
            monitor: RefCell::default(),
            reading: Cell::new(false),
            awake: RefCell::default(),
            on_change: RefCell::default(),
        }));
        me.read_plugins();
        me.watch_folder();
        me
    }

    pub fn connect_changed(&self, cb: impl Fn() + 'static) {
        self.0.on_change.borrow_mut().push(Rc::new(cb));
    }

    fn changed(&self) {
        for cb in self.0.on_change.borrow().clone() {
            cb();
        }
    }

    // ---------------------------------------------------- pictures and films

    /// Spectacle does it, and tells when it is ready.
    pub fn shoot(&self, what: Shot, wait: Duration) {
        let how = match what {
            Shot::Region => "--region",
            Shot::Screen => "--current",
            Shot::Window => "--activewindow",
            Shot::Everything => "--fullscreen",
        };
        let osd = self.0.osd.clone();
        let left = wait.as_secs();
        for passed in 0..left {
            let osd = osd.clone();
            glib::timeout_add_local_once(Duration::from_secs(passed), move || {
                osd.message("camera-photo-symbolic", &format!("Captura en {}", left - passed));
            });
        }
        // Without its own message in the picture
        if left > 0 {
            glib::timeout_add_local_once(wait, move || osd.hide());
        }
        glib::timeout_add_local_once(wait + PANEL_GOES, move || run_command("spectacle", &[how]));
    }

    pub fn film(&self, what: Film) {
        let how = match what {
            Film::Region => "r",
            Film::Screen => "s",
            Film::Window => "w",
        };
        glib::timeout_add_local_once(PANEL_GOES, move || run_command("spectacle", &["--record", how]));
    }

    /// Takes a part of the screen and copies what `read` finds in it.
    fn read_from_screen(&self, title: &'static str, nothing: &'static str, read: impl FnOnce(&Path) -> Option<String> + Send + 'static) {
        let notifs = self.0.notifs.clone();
        glib::spawn_future_local(async move {
            glib::timeout_future(PANEL_GOES).await;
            let found = gio::spawn_blocking(move || {
                let file = glib::user_runtime_dir().join(format!("miau-shell-leer-{}.png", std::process::id()));
                let _ = std::fs::remove_file(&file);
                // The user may take as long as needed to choose the part
                let _ = crate::state::user_command("spectacle")
                    .args(["--region", "--background", "--nonotify", "--output"])
                    .arg(&file)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                // Nothing was chosen
                if !file.is_file() {
                    return None;
                }
                let text = read(&file).map(|t| t.trim().to_string()).unwrap_or_default();
                let _ = std::fs::remove_file(&file);
                Some(text)
            })
            .await;
            let Ok(Some(text)) = found else {
                return;
            };
            if text.is_empty() {
                notifs.tell(notice(title, "edit-find", nothing, ""), |_| {});
                return;
            }
            copy(&text);
            let link = text.starts_with("https://") || text.starts_with("http://");
            let mut n = notice(title, "edit-copy", "Copiado al portapapeles", &shorten(&text, 180));
            if link {
                n.actions = vec![("open".into(), "Abrir enlace".into())];
            }
            notifs.tell(n, move |_| crate::apps::open_uri(&text));
        });
    }

    pub fn read_text(&self) {
        self.read_from_screen("Texto de la pantalla", "No encontré texto ahí", |file| {
            let out = Command::new("tesseract").arg(file).args(["-", "-l", &languages()?]).stdin(Stdio::null()).stderr(Stdio::null()).output();
            Some(String::from_utf8_lossy(&out.ok()?.stdout).into_owned())
        });
    }

    pub fn read_code(&self) {
        self.read_from_screen("Código QR", "No encontré ningún código ahí", |file| {
            let out = Command::new("zbarimg").args(["--quiet", "--raw"]).arg(file).stdin(Stdio::null()).stderr(Stdio::null()).output();
            Some(String::from_utf8_lossy(&out.ok()?.stdout).into_owned())
        });
    }

    /// The next click takes the color of that point.
    pub fn pick_color(&self) {
        let notifs = self.0.notifs.clone();
        glib::spawn_future_local(async move {
            glib::timeout_future(PANEL_GOES).await;
            let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
                return;
            };
            let reply = bus
                .call_future(
                    Some("org.kde.KWin"),
                    "/ColorPicker",
                    "org.kde.kwin.ColorPicker",
                    "pick",
                    None,
                    None,
                    gio::DBusCallFlags::NONE,
                    i32::MAX,
                )
                .await;
            // Esc
            let Some(argb) = reply.ok().and_then(|r| r.child_value(0).child_value(0).get::<u32>()) else {
                return;
            };
            let [_, r, g, b] = argb.to_be_bytes();
            let hex = format!("#{r:02X}{g:02X}{b:02X}");
            copy(&hex);
            let square = [r, g, b].repeat(16 * 16);
            let picture = gdk::MemoryTexture::new(16, 16, gdk::MemoryFormat::R8g8b8, &glib::Bytes::from_owned(square), 48);
            let mut n = notice("Color", "color-picker", &hex, &format!("Copiado · rgb({r}, {g}, {b})"));
            n.picture = Some(picture.upcast());
            notifs.tell(n, |_| {});
        });
    }

    // ----------------------------------------------------------------- awake

    pub fn is_awake(&self) -> bool {
        !self.0.awake.borrow().is_empty()
    }

    /// Neither the screen nor the computer go to sleep while this is on.
    pub fn stay_awake(&self, on: bool) {
        const WHO: [(&str, &str, &str); 2] = [
            ("org.freedesktop.ScreenSaver", "/ScreenSaver", "org.freedesktop.ScreenSaver"),
            ("org.freedesktop.PowerManagement.Inhibit", "/org/freedesktop/PowerManagement/Inhibit", "org.freedesktop.PowerManagement.Inhibit"),
        ];
        let me = self.clone();
        glib::spawn_future_local(async move {
            let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
                return;
            };
            for (service, path, interface) in WHO {
                let held = me.0.awake.borrow().iter().position(|(s, _)| *s == service);
                let flags = gio::DBusCallFlags::NONE;
                if on && held.is_none() {
                    let args = ("miau-shell", "Lo pidió el usuario").to_variant();
                    let reply = bus.call_future(Some(service), path, interface, "Inhibit", Some(&args), None, flags, 3000).await;
                    if let Some(cookie) = reply.ok().and_then(|r| r.child_value(0).get::<u32>()) {
                        me.0.awake.borrow_mut().push((service, cookie));
                    }
                } else if let Some(i) = held.filter(|_| !on) {
                    let (_, cookie) = me.0.awake.borrow_mut().remove(i);
                    let args = (cookie,).to_variant();
                    let _ = bus.call_future(Some(service), path, interface, "UnInhibit", Some(&args), None, flags, 3000).await;
                }
            }
            if on == me.is_awake() {
                let text = if on { "El equipo se queda despierto" } else { "El equipo puede dormirse" };
                me.0.osd.message(if on { "view-visible-symbolic" } else { "system-suspend-symbolic" }, text);
            }
            me.changed();
        });
    }

    // --------------------------------------------------------------- plugins

    pub fn plugins(&self) -> Vec<Plugin> {
        self.0.plugins.borrow().clone()
    }

    pub fn broken(&self) -> Vec<(String, String)> {
        self.0.broken.borrow().clone()
    }

    fn read_plugins(&self) {
        let (plugins, broken) = read_folder(&self.0.folder);
        *self.0.broken.borrow_mut() = broken;
        *self.0.plugins.borrow_mut() = plugins;
        self.changed();
    }

    fn watch_folder(&self) {
        if self.0.monitor.borrow().is_some() || !self.0.folder.is_dir() {
            return;
        }
        let folder = gio::File::for_path(&self.0.folder);
        if let Ok(m) = folder.monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
            let me = self.clone();
            m.connect_changed(move |_, _, _, _| {
                // An editor writes a file in several steps
                if me.0.reading.replace(true) {
                    return;
                }
                let me = me.clone();
                glib::timeout_add_local_once(Duration::from_millis(400), move || {
                    me.0.reading.set(false);
                    me.read_plugins();
                });
            });
            *self.0.monitor.borrow_mut() = Some(m);
        }
    }

    /// Opens the folder, with instructions the first time.
    pub fn open_folder(&self) {
        let folder = &self.0.folder;
        if !folder.is_dir() && std::fs::create_dir_all(folder).is_ok() {
            let _ = std::fs::write(folder.join("LEEME.txt"), HELP);
            let _ = std::fs::write(folder.join("ejemplo.json.apagado"), EXAMPLE);
            self.watch_folder();
        }
        crate::apps::show_folder(&folder.to_string_lossy());
    }
}

const HELP: &str = "Plugins de miau-shell\n\
=====================\n\n\
Cada archivo .json de esta carpeta es un botón tuyo. Aparece en el panel\n\
Herramientas en cuanto lo guardas; no hay que reiniciar nada.\n\n\
Mira ejemplo.json.apagado: para encenderlo, quítale \".apagado\" al nombre.\n\n\
  name   Nombre del botón.\n\
  icon   Nombre de un icono de tu tema, o la ruta de una imagen.\n\
  run    Lo que se ejecuta al hacer clic (como en la terminal).\n\
  menu   Más opciones: una lista de { name, icon, run }.\n\
  text   Un comando; su primera línea se muestra junto al icono.\n\
  every  Cada cuántos segundos se repite \"text\" (60 si no lo pones, 5 como mínimo).\n\
  bar    true para ponerlo también en la barra de tareas.\n\n\
Los comandos se ejecutan con tu usuario: pon solo los que entiendas.\n";

const EXAMPLE: &str = "{\n  \"name\": \"Espacio libre\",\n  \"icon\": \"drive-harddisk\",\n  \"text\": \"df -h --output=avail /home | tail -1\",\n  \
\"every\": 300,\n  \"run\": \"filelight\",\n  \"bar\": true,\n  \"menu\": [\n    { \"name\": \"Abrir mi carpeta\", \"icon\": \"folder\", \"run\": \"dolphin ~\" }\n  ]\n}\n";

fn read_folder(folder: &Path) -> (Vec<Plugin>, Vec<(String, String)>) {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    let (mut plugins, mut broken) = (Vec::new(), Vec::new());
    for file in files {
        let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        match parse(&text, &name) {
            Ok(p) => plugins.push(p),
            Err(why) => broken.push((name, why)),
        }
    }
    (plugins, broken)
}

fn parse(text: &str, file: &str) -> Result<Plugin, String> {
    let mut p: Plugin = serde_json::from_str(text).map_err(|e| format!("línea {}: no se entiende", e.line()))?;
    if p.run.is_empty() && p.text.is_empty() && p.menu.is_empty() {
        return Err("falta \"run\", \"text\" o \"menu\"".into());
    }
    if p.name.is_empty() {
        p.name = file.into();
    }
    if p.icon.is_empty() {
        p.icon = "application-x-addon".into();
    }
    p.every = if p.every == 0 { 60 } else { p.every.max(5) };
    Ok(p)
}

impl Plugin {
    pub fn click(&self) {
        run_line(&self.run);
    }

    /// First line of what its command says.
    pub async fn read(&self) -> Option<String> {
        if self.text.is_empty() {
            return None;
        }
        let command = self.text.clone();
        gio::spawn_blocking(move || {
            // One that never ends must not pile up
            let out = crate::state::user_command("timeout").args(["5", "sh", "-c", &command]).stdin(Stdio::null()).stderr(Stdio::null()).output();
            let text = String::from_utf8_lossy(&out.ok()?.stdout).into_owned();
            text.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| shorten(l, 40))
        })
        .await
        .ok()?
    }
}

/// Runs something the user wrote, as in a terminal.
pub fn run_line(line: &str) {
    if !line.trim().is_empty() {
        run_command("sh", &["-c", line]);
    }
}

fn shorten(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    text.chars().take(most - 1).chain(['…']).collect()
}

/// The ones installed among those the user may be reading: "spa+eng".
fn languages() -> Option<String> {
    let out = Command::new("tesseract").arg("--list-langs").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let list = String::from_utf8_lossy(&out.stdout).into_owned();
    let have: Vec<&str> = ["spa", "eng"].into_iter().filter(|l| list.lines().any(|x| x.trim() == *l)).collect();
    (!have.is_empty()).then(|| have.join("+"))
}

/// Whether text can be read from the screen, or the package that is missing.
pub fn missing_for_text() -> Option<&'static str> {
    if !has("tesseract") {
        Some("tesseract tesseract-data-spa")
    } else if languages().is_none() {
        Some("tesseract-data-spa")
    } else {
        None
    }
}

fn notice(from: &str, icon: &str, summary: &str, body: &str) -> Notice {
    Notice {
        app_name: from.into(),
        icon: icon.into(),
        summary: summary.into(),
        body: body.into(),
        transient: true,
        ..Default::default()
    }
}

/// GTK only copies from the window that has the keyboard, and there is none here.
pub fn copy(text: &str) {
    let text = text.to_string();
    std::thread::spawn(move || {
        if let Ok(mut child) = Command::new("wl-copy").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            if let Some(mut input) = child.stdin.take() {
                let _ = input.write_all(text.as_bytes());
            }
            let _ = child.wait();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_are_read_with_care() {
        let p = parse(EXAMPLE, "ejemplo").unwrap();
        assert_eq!((p.name.as_str(), p.every, p.bar, p.menu.len()), ("Espacio libre", 300, true, 1));
        let p = parse(r#"{"run": "ls", "every": 1}"#, "mio").unwrap();
        assert_eq!((p.name.as_str(), p.every, p.icon.as_str()), ("mio", 5, "application-x-addon"));
        assert_eq!(parse("{\n\"run\": }", "x"), Err("línea 2: no se entiende".into()));
        assert!(parse(r#"{"name": "nada"}"#, "x").is_err());
    }

    #[test]
    fn long_texts() {
        assert_eq!(shorten("ñandú", 5), "ñandú");
        assert_eq!(shorten("ñandúes", 5), "ñand…");
    }
}
