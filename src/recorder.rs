//! Screen recordings. GPU Screen Recorder films: the frames go from the screen to the encoder inside of the
//! graphics card, without passing through the memory. Here is all the user sees and touches of it.

use crate::notifications::{Notice, NotificationCenter};
use crate::osd::Osd;
use crate::state::SharedState;
use chrono::Local;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;
use std::time::{Duration, Instant};

const ENGINE: &str = "gpu-screen-recorder";

/// What the engine understands.
const STOP: i32 = 2; // SIGINT
const SAVE_REPLAY: i32 = 10; // SIGUSR1
const PAUSE: i32 = 12; // SIGUSR2
/// It ends with this when the user closes the window that asks what to record.
const CANCELED: i32 = 60;

/// With less free space than this it does not begin, and with less than half it ends.
const SPACE: u64 = 400 * 1024 * 1024;
/// Longer ones are kept on the disk: a minute takes about 80 MB.
const LONGEST_IN_MEMORY: u32 = 60;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    Medium,
    High,
    #[default]
    VeryHigh,
    Ultra,
}

impl Quality {
    pub const ALL: [(Self, &'static str); 4] =
        [(Self::Medium, "Media"), (Self::High, "Alta"), (Self::VeryHigh, "Muy alta"), (Self::Ultra, "Máxima")];

    fn name(self) -> &'static str {
        match self {
            Self::Medium => "medium",
            Self::High => "high",
            Self::VeryHigh => "very_high",
            Self::Ultra => "ultra",
        }
    }
}

/// What the user prefers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordConfig {
    pub sound: bool,
    pub microphone: bool,
    /// The microphone apart from the rest, to edit them. Most players only play the first one.
    pub two_tracks: bool,
    pub pointer: bool,
    pub fps: u32,
    pub quality: Quality,
    /// The last seconds are always at hand.
    pub replay: bool,
    pub replay_seconds: u32,
    /// Who has the keys for recording. Empty until they have been given once.
    pub keys_ours: Option<bool>,
}

impl Default for RecordConfig {
    fn default() -> Self {
        Self {
            sound: true,
            microphone: false,
            two_tracks: false,
            pointer: true,
            fps: 60,
            quality: Quality::default(),
            replay: false,
            replay_seconds: 30,
            keys_ours: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// The one with this name.
    Screen(String),
    /// In the coordinates of the whole workspace: x, y, width and height.
    Region(i32, i32, i32, i32),
    /// The system asks which one.
    Window,
}

/// Where a recording is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The engine is starting, or the user is choosing the window.
    Preparing,
    Running,
    Paused,
    /// Finishing the file.
    Saving,
}

struct Film {
    engine: gio::Subprocess,
    file: PathBuf,
    stage: Cell<Stage>,
    /// Since it last began to count, and what it had before.
    since: Cell<Instant>,
    before: Cell<Duration>,
    /// It ended because there was no space.
    full: Cell<bool>,
}

impl Film {
    fn length(&self) -> Duration {
        let now = if self.stage.get() == Stage::Running { self.since.get().elapsed() } else { Duration::ZERO };
        self.before.get() + now
    }

    /// Changes the stage without losing what it has counted.
    fn enter(&self, stage: Stage) {
        self.before.set(self.length());
        self.since.set(Instant::now());
        self.stage.set(stage);
    }
}

struct Inner {
    state: SharedState,
    notifs: NotificationCenter,
    osd: Osd,
    film: RefCell<Option<Rc<Film>>>,
    replay: RefCell<Option<gio::Subprocess>>,
    on_change: RefCell<Vec<Rc<dyn Fn()>>>,
    on_tick: RefCell<Vec<Rc<dyn Fn()>>>,
}

#[derive(Clone)]
pub struct Recorder(Rc<Inner>);

pub fn available() -> bool {
    crate::tools::has(ENGINE)
}

impl Recorder {
    pub fn new(state: SharedState, notifs: NotificationCenter, osd: Osd) -> Self {
        Self(Rc::new(Inner {
            state,
            notifs,
            osd,
            film: RefCell::default(),
            replay: RefCell::default(),
            on_change: RefCell::default(),
            on_tick: RefCell::default(),
        }))
    }

    /// It began, was paused, ended...
    pub fn connect_changed(&self, cb: impl Fn() + 'static) {
        self.0.on_change.borrow_mut().push(Rc::new(cb));
    }

    /// Another second has been recorded.
    pub fn connect_tick(&self, cb: impl Fn() + 'static) {
        self.0.on_tick.borrow_mut().push(Rc::new(cb));
    }

    fn call(list: &RefCell<Vec<Rc<dyn Fn()>>>) {
        let all = list.borrow().clone();
        for cb in all {
            cb();
        }
    }

    fn changed(&self) {
        Self::call(&self.0.on_change);
    }

    pub fn config(&self) -> RecordConfig {
        self.0.state.borrow().config.recording.clone()
    }

    pub fn set_config(&self, change: impl FnOnce(&mut RecordConfig)) {
        let mut st = self.0.state.borrow_mut();
        change(&mut st.config.recording);
        st.config.save();
    }

    fn film(&self) -> Option<Rc<Film>> {
        self.0.film.borrow().clone()
    }

    /// The recording in progress and how long it is.
    pub fn status(&self) -> Option<(Stage, Duration)> {
        self.film().map(|f| (f.stage.get(), f.length()))
    }

    fn say(&self, icon: &str, summary: &str, body: &str) {
        let notice = Notice {
            app_name: "Grabación".into(),
            icon: icon.into(),
            summary: summary.into(),
            body: body.into(),
            transient: true,
            ..Default::default()
        };
        self.0.notifs.tell(notice, |_| {});
    }

    // ------------------------------------------------------------- recordings

    /// The screen where the user is.
    pub fn start_screen(&self) {
        let me = self.clone();
        glib::spawn_future_local(async move {
            let name = match active_screen().await {
                Some(name) => Some(name),
                None => me.0.state.borrow().primary_connector.clone(),
            };
            if let Some(name) = name {
                me.start(What::Screen(name));
            }
        });
    }

    pub fn start(&self, what: What) {
        if self.film().is_some() {
            return;
        }
        let folder = folder();
        if let Err(why) = ready(&folder) {
            return self.say("dialog-warning", "No se puede grabar", why);
        }
        let name = format!("Grabación_{}", Local::now().format("%Y%m%d_%H%M%S"));
        let file = crate::tools::free_name(&folder, &name, "mp4");
        let args = arguments(&self.config(), &what, &file, false);
        let Some(engine) = launch(&args) else {
            return self.say("dialog-warning", "No se pudo empezar a grabar", "GPU Screen Recorder no quiso abrir");
        };
        let film = Rc::new(Film {
            engine,
            file,
            stage: Cell::new(Stage::Preparing),
            since: Cell::new(Instant::now()),
            before: Cell::new(Duration::ZERO),
            full: Cell::new(false),
        });
        *self.0.film.borrow_mut() = Some(film.clone());
        self.changed();
        self.count(film.clone());
        let me = self.clone();
        glib::spawn_future_local(async move {
            let _ = film.engine.wait_future().await;
            me.ended(film).await;
        });
    }

    /// Follows the recording while it lasts.
    fn count(&self, film: Rc<Film>) {
        let me = self.clone();
        glib::spawn_future_local(async move {
            let mut turn = 0u32;
            while me.film().is_some_and(|f| Rc::ptr_eq(&f, &film)) {
                if film.stage.get() == Stage::Preparing {
                    glib::timeout_future(Duration::from_millis(100)).await;
                    // It creates the file when everything is ready
                    if film.stage.get() == Stage::Preparing && film.file.exists() {
                        film.enter(Stage::Running);
                        me.changed();
                    }
                    continue;
                }
                glib::timeout_future(Duration::from_secs(1)).await;
                turn += 1;
                if film.stage.get() == Stage::Running {
                    Self::call(&me.0.on_tick);
                    if turn.is_multiple_of(5) && space(&film.file).is_some_and(|free| free < SPACE / 2) {
                        film.full.set(true);
                        me.stop();
                    }
                }
            }
        });
    }

    pub fn stop(&self) {
        if let Some(film) = self.film().filter(|f| f.stage.get() != Stage::Saving) {
            film.enter(Stage::Saving);
            film.engine.send_signal(STOP);
            self.changed();
        }
    }

    pub fn toggle_pause(&self) {
        let Some(film) = self.film() else {
            return;
        };
        let next = match film.stage.get() {
            Stage::Running => Stage::Paused,
            Stage::Paused => Stage::Running,
            _ => return,
        };
        film.engine.send_signal(PAUSE);
        film.enter(next);
        self.changed();
    }

    async fn ended(&self, film: Rc<Film>) {
        let asked = film.stage.get() == Stage::Saving;
        let length = film.length();
        self.0.film.borrow_mut().take();
        self.changed();
        let size = std::fs::metadata(&film.file).map(|m| m.len()).unwrap_or(0);
        if size == 0 {
            let _ = std::fs::remove_file(&film.file);
            let canceled = film.engine.has_exited() && film.engine.exit_status() == CANCELED;
            // Stopped before it had begun
            if !canceled && !asked {
                self.say("dialog-warning", "No se pudo grabar", "GPU Screen Recorder se cerró sin grabar nada");
            }
            return;
        }
        let summary = if film.full.get() {
            "Grabación guardada: casi no queda espacio en el disco"
        } else if asked {
            "Grabación guardada"
        } else {
            "La grabación se cortó, pero quedó guardada"
        };
        let body = format!("{} · {}", clock(length), glib::format_size(size));
        self.tell_file(film.file.clone(), summary, &body).await;
    }

    async fn tell_file(&self, file: PathBuf, summary: &str, body: &str) {
        let video = file.clone();
        let preview = gio::spawn_blocking(move || first_picture(&video)).await.ok().flatten();
        let notice = Notice {
            app_name: "Grabación".into(),
            icon: "video-x-generic".into(),
            preview: preview.map(|small| crate::tools::to_texture(small).upcast()),
            summary: summary.into(),
            body: body.into(),
            ..Default::default()
        };
        crate::tools::tell_file(&self.0.notifs, &self.0.osd, notice, file, crate::tools::FileKind::Video);
    }

    // ---------------------------------------------------------- last seconds

    pub fn is_replaying(&self) -> bool {
        self.0.replay.borrow().is_some()
    }

    /// When the shell starts.
    pub fn resume_replay(&self) {
        if self.config().replay && available() {
            self.begin_replay();
        }
    }

    pub fn set_replay(&self, on: bool) {
        self.set_config(|c| c.replay = on);
        if on {
            self.begin_replay();
        } else {
            self.end_replay();
        }
        self.changed();
    }

    /// With what the user has just changed.
    pub fn restart_replay(&self) {
        if self.is_replaying() {
            self.end_replay();
            self.begin_replay();
        }
    }

    fn end_replay(&self) {
        if let Some(engine) = self.0.replay.borrow_mut().take() {
            engine.send_signal(STOP);
        }
    }

    fn begin_replay(&self) {
        if self.is_replaying() {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            let name = active_screen().await.or_else(|| me.0.state.borrow().primary_connector.clone());
            let (Some(name), config) = (name, me.config()) else {
                return;
            };
            // It may have been turned off meanwhile
            if !config.replay || me.is_replaying() {
                return;
            }
            let folder = folder();
            let begun = ready(&folder).and_then(|()| {
                launch(&arguments(&config, &What::Screen(name), &folder, true)).ok_or("GPU Screen Recorder no quiso abrir")
            });
            let engine = match begun {
                Ok(engine) => engine,
                Err(why) => return me.say("dialog-warning", "No se pudo encender la repetición", why),
            };
            *me.0.replay.borrow_mut() = Some(engine.clone());
            me.changed();
            if let Some(out) = engine.stdout_pipe() {
                let lines = gio::DataInputStream::new(&out);
                // It says the name of each file when it is finished
                while let Ok(Some(line)) = lines.read_line_utf8_future(glib::Priority::DEFAULT).await {
                    let file = PathBuf::from(line.trim());
                    if file.is_file() {
                        let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
                        let summary = format!("Guardado: últimos {}", seconds_text(config.replay_seconds));
                        me.tell_file(file, &summary, &glib::format_size(size)).await;
                    }
                }
            }
            let _ = engine.wait_future().await;
            // Not if it was the user who turned it off, or there is a new one
            let ours = me.0.replay.borrow().as_ref() == Some(&engine);
            if ours {
                me.0.replay.borrow_mut().take();
                me.changed();
                me.say("dialog-warning", "La repetición se apagó sola", "Vuelve a encenderla en Herramientas");
            }
        });
    }

    pub fn save_replay(&self) {
        match self.0.replay.borrow().as_ref() {
            Some(engine) => engine.send_signal(SAVE_REPLAY),
            None => self.0.osd.message("media-seek-backward-symbolic", "La repetición está apagada"),
        }
    }
}

/// Whether there is where to save.
fn ready(folder: &Path) -> Result<(), &'static str> {
    std::fs::create_dir_all(folder).map_err(|_| "No pude crear la carpeta de las grabaciones")?;
    match space(folder) {
        Some(free) if free < SPACE => Err("Casi no queda espacio en el disco"),
        _ => Ok(()),
    }
}

fn space(path: &Path) -> Option<u64> {
    crate::disks::Volume::free(path.to_str()?)
}

fn launch(args: &[String]) -> Option<gio::Subprocess> {
    // If the shell goes away, the engine is told to finish the file: nobody could stop it otherwise
    let start: &[&str] = if crate::tools::has("setpriv") { &["setpriv", "--pdeathsig", "INT", ENGINE] } else { &[ENGINE] };
    let line: Vec<&std::ffi::OsStr> = start.iter().copied().chain(args.iter().map(String::as_str)).map(AsRef::as_ref).collect();
    // What it complains about goes to our own log
    gio::Subprocess::newv(&line, gio::SubprocessFlags::STDOUT_PIPE).ok()
}

/// `file` is a folder when it keeps the last seconds.
fn arguments(c: &RecordConfig, what: &What, file: &Path, replay: bool) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let mut add = |name: &str, value: &str| args.extend([name.to_string(), value.to_string()]);
    match what {
        What::Screen(name) => add("-w", name),
        What::Region(x, y, w, h) => {
            add("-w", "region");
            add("-region", &format!("{w}x{h}+{x}+{y}"));
        }
        What::Window => add("-w", "portal"),
    }
    add("-c", "mp4");
    add("-f", &c.fps.clamp(1, 240).to_string());
    add("-q", c.quality.name());
    // Phones and video editors do not always understand what it uses otherwise
    add("-ac", "aac");
    add("-cursor", if c.pointer { "yes" } else { "no" });
    add("-fallback-cpu-encoding", "yes");
    add("-v", "no");
    match (c.sound, c.microphone) {
        (true, true) if c.two_tracks => {
            add("-a", "default_output");
            add("-a", "default_input");
        }
        (true, true) => add("-a", "default_output|default_input"),
        (true, false) => add("-a", "default_output"),
        (false, true) => add("-a", "default_input"),
        (false, false) => {}
    }
    if replay {
        let seconds = c.replay_seconds.clamp(5, 1800);
        add("-r", &seconds.to_string());
        add("-replay-storage", if seconds <= LONGEST_IN_MEMORY { "ram" } else { "disk" });
    }
    add("-o", &file.to_string_lossy());
    args
}

/// Where the pointer is.
async fn active_screen() -> Option<String> {
    let bus = gio::bus_get_future(gio::BusType::Session).await.ok()?;
    let reply = bus
        .call_future(Some("org.kde.KWin"), "/KWin", "org.kde.KWin", "activeOutputName", None, None, gio::DBusCallFlags::NONE, 1000)
        .await;
    reply.ok()?.child_value(0).get::<String>().filter(|n| !n.is_empty())
}

/// A program that lives an instant opens the video, so that nothing of that stays in the shell.
fn first_picture(video: &Path) -> Option<image::RgbaImage> {
    let out = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-threads", "1", "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", "scale=300:170:force_original_aspect_ratio=decrease", "-c:v", "png", "-f", "image2pipe", "-"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    image::load_from_memory(&out.stdout).ok().map(image::DynamicImage::into_rgba8)
}

/// Beside the pictures of the screen, among the videos.
fn folder() -> PathBuf {
    let videos = glib::user_special_dir(glib::UserDirectory::Videos).unwrap_or_else(|| dirs::home_dir().unwrap_or_default());
    videos.join("Grabaciones de pantalla")
}

/// "1:05", "1:00:05".
pub fn clock(length: Duration) -> String {
    let s = length.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// "30 segundos", "5 minutos".
pub fn seconds_text(seconds: u32) -> String {
    match seconds {
        60 => "60 segundos".into(),
        s if s >= 120 && s % 60 == 0 => format!("{} minutos", s / 60),
        s => format!("{s} segundos"),
    }
}

/// From where it was drawn on a screen to the coordinates of the whole workspace.
pub fn region_of(monitor: &gdk::Monitor, x: f32, y: f32, w: f32, h: f32) -> What {
    let g = monitor.geometry();
    let (left, top) = (x.round() as i32, y.round() as i32);
    // The encoder works with pairs of pixels
    let even = |v: f32| (v.round() as i32).max(16) / 2 * 2;
    What::Region(g.x() + left, g.y() + top, even(w), even(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(c: &RecordConfig, what: What, replay: bool) -> String {
        arguments(c, &what, Path::new("/v/a b.mp4"), replay).join(" ")
    }

    #[test]
    fn what_the_engine_is_told() {
        let mut c = RecordConfig::default();
        let all = line(&c, What::Screen("eDP-1".into()), false);
        assert!(all.starts_with("-w eDP-1 -c mp4 -f 60 -q very_high"), "{all}");
        assert!(all.ends_with("-a default_output -o /v/a b.mp4"), "{all}");
        assert!(line(&c, What::Region(1366, 10, 640, 480), false).contains("-w region -region 640x480+1366+10"));
        c.microphone = true;
        assert!(line(&c, What::Window, false).contains("-w portal"));
        assert!(line(&c, What::Window, false).contains("-a default_output|default_input"));
        c.two_tracks = true;
        assert!(line(&c, What::Window, false).contains("-a default_output -a default_input"));
        c.sound = false;
        assert_eq!(line(&c, What::Window, false).matches("-a ").count(), 1);
        c.microphone = false;
        assert!(!line(&c, What::Window, false).contains("-a "));
    }

    #[test]
    fn long_replays_do_not_fill_the_memory() {
        let mut c = RecordConfig::default();
        assert!(line(&c, What::Screen("a".into()), true).contains("-r 30 -replay-storage ram"));
        c.replay_seconds = 300;
        assert!(line(&c, What::Screen("a".into()), true).contains("-r 300 -replay-storage disk"));
    }

    #[test]
    fn times() {
        assert_eq!(clock(Duration::from_secs(5)), "0:05");
        assert_eq!(clock(Duration::from_secs(3665)), "1:01:05");
        assert_eq!([30, 60, 300].map(seconds_text), ["30 segundos", "60 segundos", "5 minutos"]);
    }
}
