//! Copies, downloads and other long tasks of KDE programs, and the counters that applications show on
//! their icon. They say it themselves when something changes.

use crate::notifications::{Notice, NotificationCenter, Progress};
use crate::state::{notify_marks_change, SharedState};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const XML: &str = r#"
<node>
  <interface name='org.kde.JobViewServer'>
    <method name='requestView'>
      <arg type='s' direction='in'/><arg type='s' direction='in'/><arg type='i' direction='in'/>
      <arg type='o' direction='out'/>
    </method>
  </interface>
  <interface name='org.kde.JobViewServerV2'>
    <method name='requestView'>
      <arg type='s' direction='in'/><arg type='i' direction='in'/><arg type='a{sv}' direction='in'/>
      <arg type='o' direction='out'/>
    </method>
  </interface>
  <interface name='org.kde.kuiserver'>
    <method name='registerService'><arg type='s' direction='in'/><arg type='s' direction='in'/></method>
    <method name='emitJobUrlsChanged'/>
    <method name='requiresJobTracker'><arg type='b' direction='out'/></method>
    <method name='registeredJobContacts'><arg type='as' direction='out'/></method>
  </interface>
  <interface name='org.kde.JobViewV2'>
    <method name='terminate'><arg type='s' direction='in'/></method>
    <method name='setSuspended'><arg type='b' direction='in'/></method>
    <method name='setTotalAmount'><arg type='t' direction='in'/><arg type='s' direction='in'/></method>
    <method name='setProcessedAmount'><arg type='t' direction='in'/><arg type='s' direction='in'/></method>
    <method name='setPercent'><arg type='u' direction='in'/></method>
    <method name='setSpeed'><arg type='t' direction='in'/></method>
    <method name='setInfoMessage'><arg type='s' direction='in'/></method>
    <method name='setDescriptionField'>
      <arg type='u' direction='in'/><arg type='s' direction='in'/><arg type='s' direction='in'/>
      <arg type='b' direction='out'/>
    </method>
    <method name='clearDescriptionField'><arg type='u' direction='in'/></method>
    <method name='setDestUrl'><arg type='v' direction='in'/></method>
    <method name='setError'><arg type='u' direction='in'/></method>
    <signal name='suspendRequested'/><signal name='resumeRequested'/><signal name='cancelRequested'/>
  </interface>
  <interface name='org.kde.JobViewV3'>
    <method name='terminate'>
      <arg type='u' direction='in'/><arg type='s' direction='in'/><arg type='a{sv}' direction='in'/>
    </method>
    <method name='update'><arg type='a{sv}' direction='in'/></method>
    <signal name='suspendRequested'/><signal name='resumeRequested'/><signal name='cancelRequested'/>
    <signal name='updateRequested'/>
  </interface>
</node>
"#;

/// Tasks shorter than this are not worth showing.
const WAIT: Duration = Duration::from_millis(700);
/// From this one on, it is good to know when it ends.
const LONG: Duration = Duration::from_secs(5);

const CAN_CANCEL: i32 = 1;
const CAN_PAUSE: i32 = 2;

/// `KJob::KilledJobError`: the user stopped it.
const KILLED: u32 = 1;

struct Job {
    path: String,
    /// Connection of the program that does it.
    owner: String,
    app: String,
    icon: String,
    abilities: i32,
    since: Instant,
    known: RefCell<HashMap<String, glib::Variant>>,
    progress: Progress,
    notice: Cell<Option<u32>>,
    paused: Cell<bool>,
    drawn: Cell<Option<Instant>>,
    registered: RefCell<Vec<gio::RegistrationId>>,
}

struct Inner {
    bus: gio::DBusConnection,
    node: gio::DBusNodeInfo,
    state: SharedState,
    notifs: NotificationCenter,
    jobs: RefCell<Vec<Rc<Job>>>,
    last: Cell<u32>,
}

#[derive(Clone)]
struct Jobs(Rc<Inner>);

/// Takes the place of Plasma for the programs that report what they are doing.
pub fn serve(state: SharedState, notifs: NotificationCenter) {
    let (Ok(node), Ok(bus)) = (
        gio::DBusNodeInfo::for_xml(XML),
        gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE),
    ) else {
        return;
    };
    let me = Jobs(Rc::new(Inner {
        bus: bus.clone(),
        node,
        state,
        notifs,
        jobs: RefCell::default(),
        last: Cell::new(0),
    }));
    for name in ["org.kde.JobViewServer", "org.kde.JobViewServerV2", "org.kde.kuiserver"] {
        let me = me.clone();
        // It stays registered as long as the shell lives
        let _ = bus
            .register_object("/JobViewServer", &me.0.node.lookup_interface(name).expect("in XML"))
            .method_call(move |_, sender, _, interface, method, args, call| {
                let sender = sender.unwrap_or_default().to_string();
                let text = |i: usize| args.child_value(i).str().unwrap_or_default().to_string();
                let reply = match (interface.unwrap_or_default(), method) {
                    ("org.kde.JobViewServer", _) => {
                        let abilities = args.child_value(2).get().unwrap_or(0);
                        Some((object(me.start(sender, text(0), text(1), abilities, HashMap::new())),).to_variant())
                    }
                    ("org.kde.JobViewServerV2", _) => {
                        let (app, icon) = me.program(&text(0));
                        let hints = args.child_value(2).get().unwrap_or_default();
                        let abilities = args.child_value(1).get().unwrap_or(0);
                        Some((object(me.start(sender, app, icon, abilities, hints)),).to_variant())
                    }
                    // Otherwise each program would open its own window
                    (_, "requiresJobTracker") => Some((false,).to_variant()),
                    (_, "registeredJobContacts") => Some((Vec::<String>::new(),).to_variant()),
                    _ => None,
                };
                call.return_value(reply.as_ref());
            })
            .build();
    }
    for name in ["org.kde.kuiserver", "org.kde.JobViewServer"] {
        // Dropping the identifier does not release the name
        let _ = gio::bus_own_name_on_connection(&bus, name, gio::BusNameOwnerFlags::ALLOW_REPLACEMENT, |_, _| {}, |_, _| {});
    }
    me.follow_programs();
    me.follow_icons();
}

fn object(path: String) -> glib::variant::ObjectPath {
    path.try_into().expect("made here")
}

impl Jobs {
    /// Name and icon of a program, from its `.desktop`.
    fn program(&self, entry: &str) -> (String, String) {
        let st = self.0.state.borrow();
        match st.app_by_id(&format!("{entry}.desktop")).or_else(|| st.find_app_for_window(entry)) {
            Some(app) => (app.name.clone(), app.icon.clone()),
            None => (entry.rsplit('.').next().unwrap_or(entry).to_string(), entry.to_string()),
        }
    }

    fn start(&self, owner: String, app: String, icon: String, abilities: i32, hints: HashMap<String, glib::Variant>) -> String {
        let id = self.0.last.get() + 1;
        self.0.last.set(id);
        let path = format!("/org/kde/notificationmanager/jobs/JobView_{id}");
        let job = Rc::new(Job {
            path: path.clone(),
            owner,
            app,
            icon,
            abilities,
            since: Instant::now(),
            known: RefCell::new(hints),
            progress: Progress::default(),
            notice: Cell::new(None),
            paused: Cell::new(false),
            drawn: Cell::new(None),
            registered: RefCell::default(),
        });
        for name in ["org.kde.JobViewV2", "org.kde.JobViewV3"] {
            let (me, j) = (self.clone(), Rc::downgrade(&job));
            let built = self
                .0
                .bus
                .register_object(&path, &self.0.node.lookup_interface(name).expect("in XML"))
                .method_call(move |_, _, _, _, method, args, call| {
                    if let Some(job) = j.upgrade() {
                        me.told(&job, method, &args);
                    }
                    call.return_value((method == "setDescriptionField").then(|| (true,).to_variant()).as_ref());
                })
                .build();
            job.registered.borrow_mut().extend(built.ok());
        }
        self.0.jobs.borrow_mut().push(job.clone());
        let (me, j) = (self.clone(), Rc::downgrade(&job));
        glib::timeout_add_local_once(WAIT, move || {
            if let Some(job) = j.upgrade() {
                me.show(&job);
            }
        });
        path
    }

    fn told(&self, job: &Rc<Job>, method: &str, args: &glib::Variant) {
        let set = |key: &str, v: glib::Variant| {
            job.known.borrow_mut().insert(key.into(), v);
        };
        match method {
            "update" => {
                let news = args.child_value(0).get::<HashMap<String, glib::Variant>>().unwrap_or_default();
                job.known.borrow_mut().extend(news);
            }
            "terminate" => {
                let new_way = args.n_children() == 3;
                let known = number(&job.known.borrow(), "errorCode") as u32;
                let code = if new_way { args.child_value(0).get().unwrap_or(0) } else { known };
                let text = args.child_value(usize::from(new_way)).get::<String>().unwrap_or_default();
                return self.end(job, code, text);
            }
            "setSuspended" => set("suspended", args.child_value(0)),
            "setPercent" => set("percent", args.child_value(0)),
            "setSpeed" => set("speed", args.child_value(0)),
            "setInfoMessage" => set("title", args.child_value(0)),
            "setDestUrl" => set("destUrl", args.child_value(0).as_variant().unwrap_or(args.child_value(0))),
            "setError" => set("errorCode", args.child_value(0)),
            "setTotalAmount" | "setProcessedAmount" => {
                let unit = args.child_value(1).get::<String>().unwrap_or_default();
                let kind = if method == "setTotalAmount" { "total" } else { "processed" };
                let unit = match unit.as_str() {
                    "bytes" => "Bytes",
                    "files" => "Files",
                    _ => return,
                };
                set(&format!("{kind}{unit}"), args.child_value(0));
            }
            "setDescriptionField" => {
                let n = args.child_value(0).get::<u32>().unwrap_or(0) + 1;
                set(&format!("descriptionLabel{n}"), args.child_value(1));
                set(&format!("descriptionValue{n}"), args.child_value(2));
            }
            _ => return,
        }
        // The program counts much faster than anyone can read
        if job.drawn.get().is_some_and(|t| t.elapsed() < Duration::from_millis(300)) {
            return;
        }
        job.drawn.set(Some(Instant::now()));
        let known = job.known.borrow();
        if let Some(p) = known.get("suspended").and_then(|v| v.get::<bool>()) {
            job.paused.set(p);
        }
        job.progress.set(number(&known, "percent").min(100) as u32, &describe(&known));
        self.0.notifs.progress_changed();
    }

    /// It is taking its time: puts it among the notifications.
    fn show(&self, job: &Rc<Job>) {
        let known = job.known.borrow();
        let title = text(&known, "title");
        job.progress.set(number(&known, "percent").min(100) as u32, &describe(&known));
        let mut actions = Vec::new();
        if job.abilities & CAN_PAUSE != 0 {
            let label = if job.paused.get() { "Continuar" } else { "Pausar" };
            actions.push(("pause".to_string(), label.to_string()));
        }
        if job.abilities & CAN_CANCEL != 0 {
            actions.push(("cancel".into(), "Cancelar".into()));
        }
        let notice = Notice {
            app_name: job.app.clone(),
            icon: job.icon.clone(),
            summary: if title.is_empty() { "Trabajando…".into() } else { title },
            actions,
            live: Some(job.progress.clone()),
            resident: true,
            ..Default::default()
        };
        drop(known);
        let (me, j) = (self.clone(), Rc::downgrade(job));
        let id = self.0.notifs.tell_as(job.notice.get().unwrap_or(0), notice, move |action| {
            let Some(job) = j.upgrade() else {
                return;
            };
            if action == "cancel" {
                me.ask(&job, "cancelRequested");
                return;
            }
            let paused = !job.paused.get();
            job.paused.set(paused);
            me.ask(&job, if paused { "suspendRequested" } else { "resumeRequested" });
            // With the other name on the button
            me.show(&job);
        });
        job.notice.set(Some(id));
    }

    /// The program does it, and tells afterwards.
    fn ask(&self, job: &Job, what: &str) {
        for interface in ["org.kde.JobViewV2", "org.kde.JobViewV3"] {
            let _ = self.0.bus.emit_signal(None, &job.path, interface, what, None);
        }
    }

    fn end(&self, job: &Rc<Job>, code: u32, text_: String) {
        let was = self.0.jobs.borrow().iter().position(|j| Rc::ptr_eq(j, job));
        let Some(was) = was else {
            return;
        };
        self.0.jobs.borrow_mut().remove(was);
        for id in job.registered.borrow_mut().drain(..) {
            let _ = self.0.bus.unregister_object(id);
        }
        if let Some(id) = job.notice.get() {
            self.0.notifs.remove(id);
        }
        self.0.notifs.progress_changed();
        let failed = code != 0 && code != KILLED;
        if !failed && (code == KILLED || job.since.elapsed() < LONG) {
            return;
        }
        let known = job.known.borrow();
        let folder = where_to(&known);
        let title = text(&known, "title");
        let title = if title.is_empty() { "Tarea".into() } else { title };
        let notice = Notice {
            app_name: job.app.clone(),
            icon: job.icon.clone(),
            summary: if failed { format!("{title}: no se pudo") } else { format!("{title}: listo") },
            body: if failed { text_ } else { amount(&known) },
            actions: if folder.is_some() && !failed { vec![("open".into(), "Abrir carpeta".into())] } else { Vec::new() },
            ..Default::default()
        };
        self.0.notifs.tell(notice, move |_| {
            if let Some(f) = &folder {
                crate::apps::show_folder(f);
            }
        });
    }

    /// A program that closes in the middle of a task does not say that it ended.
    #[allow(deprecated)] // `subscribe_to_signal` ends with the value it returns, and this never ends
    fn follow_programs(&self) {
        let me = self.clone();
        self.0.bus.signal_subscribe(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, args| {
                let Some((name, _, now)) = args.get::<(String, String, String)>() else {
                    return;
                };
                if !now.is_empty() || !name.starts_with(':') {
                    return;
                }
                let gone: Vec<_> = me.0.jobs.borrow().iter().filter(|j| j.owner == name).cloned().collect();
                for job in gone {
                    me.end(&job, KILLED, String::new());
                }
            },
        );
    }

    /// Unread messages, downloads... on the icons of the taskbar (the way Unity did it, which is the
    /// one every program uses).
    #[allow(deprecated)]
    fn follow_icons(&self) {
        let state = self.0.state.clone();
        self.0.bus.signal_subscribe(
            None,
            Some("com.canonical.Unity.LauncherEntry"),
            Some("Update"),
            None,
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, args| {
                let Some((uri, news)) = args.get::<(String, HashMap<String, glib::Variant>)>() else {
                    return;
                };
                let id = uri.trim_start_matches("application://").to_string();
                let changed = {
                    let mut st = state.borrow_mut();
                    let mark = st.task_marks.entry(id).or_default();
                    let before = mark.clone();
                    mark.update(&news);
                    *mark != before
                };
                if changed {
                    notify_marks_change(&state);
                }
            },
        );
    }
}

/// Files and bytes inside of some paths.
fn weigh(paths: &[PathBuf]) -> (u64, u64) {
    let mut total = (0, 0);
    let mut pending = paths.to_vec();
    while let Some(p) = pending.pop() {
        let Ok(info) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if info.is_dir() {
            pending.extend(std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()));
        } else {
            total = (total.0 + 1, total.1 + info.len());
        }
    }
    total
}

/// Copies or moves `files` to where each one says. KDE does the work and asks what to do when something
/// is already there, but the command it has for this does not tell how far it has got: that is measured
/// here, by what has already arrived.
pub fn transfer(notifs: &NotificationCenter, how: &'static str, files: Vec<PathBuf>, targets: Vec<PathBuf>, folder: PathBuf) {
    let uri = |p: &PathBuf| gio::File::for_path(p).uri().to_string();
    let mut args: Vec<String> = ["kioclient", "--interactive", how].map(String::from).to_vec();
    args.extend(files.iter().map(uri));
    let renamed = targets.len() == 1 && targets[0].file_name() != files[0].file_name();
    args.push(uri(if renamed { &targets[0] } else { &folder }));
    // Out of the unit of the shell, so that it goes on if the shell restarts
    if glib::user_runtime_dir().join("systemd/private").exists() {
        let scope = ["systemd-run", "--user", "--scope", "--quiet", "--collect", "--"];
        args.splice(0..0, scope.map(String::from));
    }
    let notifs = notifs.clone();
    glib::spawn_future_local(async move {
        let since = Instant::now();
        let running = Arc::new(AtomicBool::new(true));
        // With `--scope`, `systemd-run` becomes the command it starts
        let pid = Arc::new(AtomicU32::new(0));
        let (flag, its_pid) = (running.clone(), pid.clone());
        let sources = files.clone();
        let total = gio::spawn_blocking(move || weigh(&sources)).await.unwrap_or_default();
        gio::spawn_blocking(move || {
            let started = crate::state::user_command(&args[0]).args(&args[1..]).stdin(std::process::Stdio::null()).spawn();
            if let Ok(mut child) = started {
                its_pid.store(child.id(), Ordering::Relaxed);
                let _ = child.wait();
                its_pid.store(0, Ordering::Relaxed);
            }
            flag.store(false, Ordering::Relaxed);
        });
        let progress = Progress::default();
        let mut notice = None;
        let cancelled = Rc::new(Cell::new(false));
        let title = if how == "move" { "Moviendo" } else { "Copiando" };
        let mut last = (Instant::now(), 0u64);
        let mut speed = 0u64;
        while running.load(Ordering::Relaxed) {
            glib::timeout_future(Duration::from_millis(500)).await;
            if since.elapsed() < WAIT || !running.load(Ordering::Relaxed) {
                continue;
            }
            let arrived = targets.clone();
            let done = gio::spawn_blocking(move || weigh(&arrived)).await.unwrap_or_default();
            let seconds = last.0.elapsed().as_secs_f64().max(0.1);
            speed = (speed + (done.1.saturating_sub(last.1) as f64 / seconds) as u64) / 2;
            last = (Instant::now(), done.1);
            let known: Known = [
                ("processedFiles", done.0),
                ("totalFiles", total.0),
                ("processedBytes", done.1),
                ("totalBytes", total.1),
                ("speed", speed),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_variant()))
            .collect();
            let by_files = (done.0 * 100).checked_div(total.0).unwrap_or(0);
            let percent = (done.1 * 100).checked_div(total.1).unwrap_or(by_files).min(99);
            progress.set(percent as u32, &describe(&known));
            if notice.is_none() {
                let n = Notice {
                    app_name: "Escritorio".into(),
                    icon: "user-desktop".into(),
                    summary: title.into(),
                    actions: vec![("cancel".into(), "Cancelar".into())],
                    live: Some(progress.clone()),
                    ..Default::default()
                };
                let (pid, cancelled) = (pid.clone(), cancelled.clone());
                notice = Some(notifs.tell(n, move |_| {
                    let pid = pid.load(Ordering::Relaxed);
                    if pid != 0 {
                        cancelled.set(true);
                        crate::apps::run_command("kill", &[&pid.to_string()]);
                    }
                }));
            }
            notifs.progress_changed();
        }
        if let Some(id) = notice {
            notifs.remove(id);
            notifs.progress_changed();
        }
        if since.elapsed() < LONG || cancelled.get() {
            return;
        }
        let known: Known = [("totalFiles", total.0), ("totalBytes", total.1)].into_iter().map(|(k, v)| (k.to_string(), v.to_variant())).collect();
        let done = Notice {
            app_name: "Escritorio".into(),
            icon: "user-desktop".into(),
            summary: format!("{title}: listo"),
            body: amount(&known),
            ..Default::default()
        };
        notifs.tell(done, |_| {});
    });
}

/// What an application shows on its icon.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskMark {
    count: i64,
    count_visible: bool,
    /// In hundredths, so that tiny changes do not redraw the taskbar.
    progress: u32,
    progress_visible: bool,
}

impl TaskMark {
    fn update(&mut self, news: &HashMap<String, glib::Variant>) {
        for (key, v) in news {
            match key.as_str() {
                "count" => self.count = whole(v).unwrap_or(0),
                "count-visible" => self.count_visible = v.get().unwrap_or(false),
                "progress" => self.progress = (v.get::<f64>().unwrap_or(0.0).clamp(0.0, 1.0) * 100.0).round() as u32,
                "progress-visible" => self.progress_visible = v.get().unwrap_or(false),
                _ => {}
            }
        }
    }

    pub fn count(&self) -> Option<i64> {
        Some(self.count).filter(|c| self.count_visible && *c > 0)
    }

    /// From 0 to 100.
    pub fn progress(&self) -> Option<u32> {
        Some(self.progress).filter(|_| self.progress_visible)
    }
}

type Known = HashMap<String, glib::Variant>;

fn whole(v: &glib::Variant) -> Option<i64> {
    v.get::<i64>()
        .or_else(|| v.get::<u64>().map(|n| n as i64))
        .or_else(|| v.get::<i32>().map(i64::from))
        .or_else(|| v.get::<u32>().map(i64::from))
}

fn number(known: &Known, key: &str) -> u64 {
    known.get(key).and_then(whole).unwrap_or(0).max(0) as u64
}

fn text(known: &Known, key: &str) -> String {
    known.get(key).and_then(|v| v.get()).unwrap_or_default()
}

fn amount(known: &Known) -> String {
    let (files, bytes) = (number(known, "totalFiles"), number(known, "totalBytes"));
    match (files, bytes) {
        (0 | 1, 0) => String::new(),
        (0 | 1, b) => crate::disks::size_text(b),
        (f, 0) => format!("{f} archivos"),
        (f, b) => format!("{f} archivos · {}", crate::disks::size_text(b)),
    }
}

/// "3.2 GB de 8.0 GB · 45 MB/s · falta 1 min"
fn describe(known: &Known) -> String {
    let (done, total) = (number(known, "processedBytes"), number(known, "totalBytes"));
    let (files, all_files) = (number(known, "processedFiles"), number(known, "totalFiles"));
    let speed = number(known, "speed");
    let mut parts = Vec::new();
    if known.get("suspended").and_then(|v| v.get::<bool>()) == Some(true) {
        parts.push("En pausa".to_string());
    }
    if all_files > 1 {
        parts.push(format!("{files} de {all_files} archivos"));
    } else if total > 0 {
        parts.push(format!("{} de {}", crate::disks::size_text(done), crate::disks::size_text(total)));
    }
    if speed > 0 {
        parts.push(format!("{}/s", crate::disks::size_text(speed)));
        let left = total.saturating_sub(done) / speed;
        match left {
            _ if total == 0 => {}
            0..=59 => parts.push(format!("faltan {left} s")),
            60..=3599 => parts.push(format!("faltan {} min", left.div_ceil(60))),
            _ => parts.push(format!("faltan {} h {} min", left / 3600, left % 3600 / 60)),
        }
    }
    if parts.is_empty() {
        parts.push(text(known, "infoMessage"));
    }
    parts.join(" · ")
}

/// Folder where the result is, if it is in this computer.
fn where_to(known: &Known) -> Option<String> {
    let path = gio::File::for_uri(&text(known, "destUrl")).path()?;
    let folder = if path.is_dir() { path } else { path.parent()?.to_path_buf() };
    folder.is_dir().then(|| folder.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(list: &[(&str, glib::Variant)]) -> Known {
        list.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn progress_in_words() {
        let copy = known(&[
            ("processedBytes", 3_200_000_000u64.to_variant()),
            ("totalBytes", 8_000_000_000u64.to_variant()),
            ("speed", 45_000_000u64.to_variant()),
        ]);
        assert_eq!(describe(&copy), "3.2 GB de 8.0 GB · 45 MB/s · faltan 2 min");
        let many = known(&[
            ("processedFiles", 12u64.to_variant()),
            ("totalFiles", 340u64.to_variant()),
            ("suspended", true.to_variant()),
        ]);
        assert_eq!(describe(&many), "En pausa · 12 de 340 archivos");
        assert_eq!(describe(&known(&[("infoMessage", "Buscando".to_variant())])), "Buscando");
    }

    #[test]
    fn weight_of_a_folder() {
        let dir = std::env::temp_dir().join(format!("miau-peso-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a/x"), [0; 10]).unwrap();
        std::fs::write(dir.join("y"), [0; 5]).unwrap();
        // A link weighs what it is, not what it points to
        std::os::unix::fs::symlink("/usr", dir.join("z")).unwrap();
        assert_eq!(weigh(&[dir.clone()]), (3, 15 + 4));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn marks_on_icons() {
        let mut m = TaskMark::default();
        m.update(&known(&[("count", 5i64.to_variant()), ("count-visible", true.to_variant())]));
        assert_eq!((m.count(), m.progress()), (Some(5), None));
        // Only what changed comes in each message
        m.update(&known(&[("progress", 0.426f64.to_variant()), ("progress-visible", true.to_variant())]));
        assert_eq!((m.count(), m.progress()), (Some(5), Some(43)));
        m.update(&known(&[("count-visible", false.to_variant())]));
        assert_eq!(m.count(), None);
    }

    #[test]
    fn every_interface_is_there() {
        let node = gio::DBusNodeInfo::for_xml(XML).unwrap();
        for name in ["org.kde.JobViewServer", "org.kde.JobViewServerV2", "org.kde.kuiserver", "org.kde.JobViewV2", "org.kde.JobViewV3"] {
            assert!(node.lookup_interface(name).is_some(), "{name}");
        }
    }
}
