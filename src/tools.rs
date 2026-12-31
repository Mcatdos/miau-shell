//! Screenshots, recordings and other small helpers, and the plugins the user writes.

use crate::apps::run_command;
use crate::capture::{Capture, Purpose, Whole};
use crate::notifications::{Notice, NotificationCenter};
use crate::osd::Osd;
use crate::recorder::{self, Recorder, What};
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
    Window,
    Everything,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Film {
    Region,
    Screen,
    Window,
    /// Only what is heard.
    Sound,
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
    capture: Capture,
    recorder: Recorder,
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
    pub fn new(notifs: NotificationCenter, osd: Osd, capture: Capture, recorder: Recorder) -> Self {
        let me = Self(Rc::new(Inner {
            notifs,
            osd,
            capture,
            recorder: recorder.clone(),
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
        {
            let me = me.clone();
            recorder.connect_changed(move || me.changed());
        }
        me
    }

    pub fn recorder(&self) -> &Recorder {
        &self.0.recorder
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

    pub fn shoot(&self, what: Shot, wait: Duration) {
        let (osd, capture) = (self.0.osd.clone(), self.0.capture.clone());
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
        glib::timeout_add_local_once(wait + PANEL_GOES, move || match what {
            Shot::Region => capture.choose(Purpose::Picture),
            Shot::Window => capture.take(Whole::Window),
            Shot::Everything => capture.take(Whole::Workspace),
        });
    }

    /// Begins to record, or ends if it was recording. Without GPU Screen Recorder, Spectacle does it.
    pub fn film(&self, what: Film) {
        if self.0.recorder.status().is_some() {
            return self.0.recorder.stop();
        }
        let me = self.clone();
        glib::timeout_add_local_once(PANEL_GOES, move || {
            let ours = recorder::available();
            match what {
                Film::Region if ours => me.0.capture.choose(Purpose::Film),
                Film::Screen if ours => me.0.recorder.start_screen(),
                Film::Window if ours => me.0.recorder.start(What::Window),
                Film::Sound if ours => me.0.recorder.start(What::Sound),
                Film::Sound => {}
                Film::Region => run_command("spectacle", &["--record", "r"]),
                Film::Screen => run_command("spectacle", &["--record", "s"]),
                Film::Window => run_command("spectacle", &["--record", "w"]),
            }
        });
    }

    pub fn read_text(&self) {
        let capture = self.0.capture.clone();
        glib::timeout_add_local_once(PANEL_GOES, move || capture.choose(Purpose::Text));
    }

    pub fn read_code(&self) {
        let capture = self.0.capture.clone();
        glib::timeout_add_local_once(PANEL_GOES, move || capture.choose(Purpose::Code));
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

/// What there is written in a picture.
pub fn read_file(file: &Path, purpose: Purpose) -> Option<String> {
    let mut command = if purpose == Purpose::Text {
        let mut c = Command::new("tesseract");
        c.arg(file).args(["-", "-l", &languages()?]);
        c
    } else {
        let mut c = Command::new("zbarimg");
        c.args(["--quiet", "--raw"]).arg(file);
        c
    };
    let out = command.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|t| !t.is_empty())
}

/// Copies what was read and says it.
pub fn tell_text(notifs: &NotificationCenter, purpose: Purpose, text: Option<String>) {
    let (title, nothing) = match purpose {
        Purpose::Code => ("Código QR", "No encontré ningún código ahí"),
        _ => ("Texto de la pantalla", "No encontré texto ahí"),
    };
    let Some(text) = text else {
        notifs.tell(notice(title, "edit-find", nothing, ""), |_| {});
        return;
    };
    copy(&text);
    let mut n = notice(title, "edit-copy", "Copiado al portapapeles", &shorten(&text, 180));
    if text.starts_with("https://") || text.starts_with("http://") {
        n.actions = vec![("open".into(), "Abrir enlace".into())];
    }
    notifs.tell(n, move |_| crate::apps::open_uri(&text));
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

/// The first name that is not taken.
pub fn free_name(folder: &Path, name: &str, extension: &str) -> PathBuf {
    let numbered = |n: u32| folder.join(if n == 1 { format!("{name}.{extension}") } else { format!("{name}_{n}.{extension}") });
    (1..).map(numbered).find(|p| !p.exists()).expect("there is always another number")
}

pub fn to_texture(picture: image::RgbaImage) -> gdk::MemoryTexture {
    let (w, h) = picture.dimensions();
    let bytes = glib::Bytes::from_owned(picture.into_raw());
    gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, w as usize * 4)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Picture,
    Video,
}

/// Tells about a file that has just been saved, with buttons for what one does with it. It stays in the
/// panel, to copy it again later.
pub fn tell_file(notifs: &NotificationCenter, osd: &Osd, mut notice: Notice, file: PathBuf, kind: FileKind) {
    let mut add = |id: &str, text: &str| notice.actions.push((id.into(), text.into()));
    add("default", "");
    add("copy", "Copiar");
    if kind == FileKind::Picture {
        add("edit", "Editar");
    }
    add("folder", "Carpeta");
    add("delete", "Borrar");
    notice.resident = true;
    let (center, osd, me) = (notifs.clone(), osd.clone(), Rc::new(Cell::new(0)));
    let id = me.clone();
    me.set(notifs.tell(notice, move |action| {
        if !file.exists() {
            osd.message("dialog-warning-symbolic", "Ese archivo ya no está");
            return center.remove(id.get());
        }
        let uri = gio::File::for_path(&file).uri().to_string();
        match action {
            "copy" => {
                let (osd, file) = (osd.clone(), file.clone());
                crate::ui::background(move || copy_file(&file, kind), move |done| {
                    if done {
                        osd.message("edit-copy-symbolic", if kind == FileKind::Picture { "Captura copiada" } else { "Video copiado" });
                    }
                });
            }
            "edit" => crate::photos::open(&[&file], true),
            "folder" => crate::apps::show_in_folder(uri),
            "delete" => {
                let (center, osd, id, file) = (center.clone(), osd.clone(), id.get(), gio::File::for_path(&file));
                glib::spawn_future_local(async move {
                    match file.trash_future(glib::Priority::DEFAULT).await {
                        Ok(()) => center.remove(id),
                        Err(_) => osd.message("dialog-warning-symbolic", "No se pudo mover a la papelera"),
                    }
                });
            }
            _ => crate::apps::open_uri(&uri),
        }
    }));
}

/// Pictures are copied as such, to paste them in a chat or a drawing. Videos as files, like the file
/// manager does. The file itself is what `wl-copy` reads: it never passes through here.
fn copy_file(file: &Path, kind: FileKind) -> bool {
    let mut command = Command::new("wl-copy");
    command.stdout(Stdio::null()).stderr(Stdio::null());
    if kind == FileKind::Picture {
        let Ok(input) = std::fs::File::open(file) else {
            return false;
        };
        return command.args(["--type", "image/png"]).stdin(input).status().is_ok_and(|s| s.success());
    }
    let uri = format!("{}\r\n", gio::File::for_path(file).uri());
    let Ok(mut child) = command.args(["--type", "text/uri-list"]).stdin(Stdio::piped()).spawn() else {
        return false;
    };
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(uri.as_bytes());
    }
    child.wait().is_ok_and(|s| s.success())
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
    fn names_that_are_taken() {
        let folder = std::env::temp_dir().join(format!("miau-nombres-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(free_name(&folder, "a", "mp4"), folder.join("a.mp4"));
        std::fs::write(folder.join("a.mp4"), "").unwrap();
        assert_eq!(free_name(&folder, "a", "mp4"), folder.join("a_2.mp4"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn long_texts() {
        assert_eq!(shorten("ñandú", 5), "ñandú");
        assert_eq!(shorten("ñandúes", 5), "ñand…");
    }
}
