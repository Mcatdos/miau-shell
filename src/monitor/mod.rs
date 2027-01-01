//! Miaunitor, the task manager: what is running, what each thing takes and the state of the computer. It takes
//! the place of the System Monitor of KDE.
//!
//! It runs in its own process, `miau-shell tareas`, so that the shell does not carry its memory: with the window
//! closed there is nothing. `sysinfo` and `net_diag` read the system in a thread, `apps` says what each process
//! is, and `ui` shows it. `look` gives it the colors of the shell.

pub mod apps;
mod charts;
mod look;
mod net_diag;
pub mod sysinfo;
mod ui;

use crate::photos::{own_path, put};
use crate::state::SharedState;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::path::{Path, PathBuf};

const APP_ID: &str = "dev.obed.MiauTareas";
/// First argument of the program.
pub const WORD: &str = "tareas";
/// How the system calls the process, instead of the name of the shell.
const PROCESS: &std::ffi::CStr = c"miaunitor";
/// The entry that Miaunitor had when it was a program apart: whoever pinned it still has it.
const ENTRY: &str = "miaunitor.desktop";
const KDE: &str = "org.kde.plasma-systemmonitor.desktop";
const ICON: &str = include_str!("miaunitor.svg");
/// The pages, as they are asked for in the terminal.
const PAGES: [(&str, &str, &str); 4] = [
    ("procesos", "Procesos", "view-process-system"),
    ("rendimiento", "Rendimiento", "utilities-system-monitor"),
    ("detalles", "Detalles", "view-list-details"),
    ("servicios", "Servicios", "preferences-system"),
];

/// `miau-shell tareas [procesos | rendimiento | detalles | servicios]`
pub fn run(args: Vec<std::ffi::OsString>) {
    // It is text that changes once per second: without the graphics card it takes a third of the memory
    crate::state::choose_renderer();
    crate::state::call_process(PROCESS);
    glib::set_prgname(Some(APP_ID));
    glib::set_application_name("Administrador de tareas");
    let app = gtk4::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    let open: std::cell::RefCell<Option<ui::Go>> = Default::default();
    app.connect_command_line(move |app, line| {
        let page = line.arguments().iter().find_map(|a| PAGES.iter().position(|(word, ..)| a.to_str() == Some(word)));
        match (app.active_window(), &*open.borrow()) {
            // Only one: it comes to the front, on the page that was asked for
            (Some(window), Some(go)) => {
                page.inspect(|p| go(*p));
                window.present();
                return glib::ExitCode::SUCCESS;
            }
            _ => {}
        }
        look::load();
        open.replace(Some(ui::build(app, page)));
        glib::timeout_add_seconds_local_once(2, crate::state::trim_heap);
        glib::ExitCode::SUCCESS
    });
    let all = [vec![own_path().into_os_string()], args].concat();
    app.run_with_args(&all.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>());
}

/// From the shell: the window that there is, or a new one.
pub fn open(state: &SharedState) {
    let there = {
        let s = state.borrow();
        let id = s.open_windows.iter().find(|w| w.app_id == APP_ID).map(|w| w.id.clone());
        id.inspect(|id| s.window_tracker.activate(id)).is_some()
    };
    if !there {
        crate::apps::run_command(&own_path().to_string_lossy(), &[WORD]);
    }
}

fn entries() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("applications"))
}

/// Who opens this program, for the file of an application.
fn order() -> String {
    format!("\"{}\" {WORD}", own_path().to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""))
}

/// Puts it among the applications. With `ours`, also behind the name of the one of KDE: whoever asks for that one
/// opens this, and it is not twice in the drawer. Only writes when something is different.
pub fn install(ours: bool) {
    let Some((data, entries)) = dirs::data_dir().zip(entries()) else { return };
    let order = order();
    let mut text = format!(
        "[Desktop Entry]\nType=Application\nName=Administrador de tareas\nGenericName=Monitor del sistema\nComment=Qué está abierto, cuánto gasta y cómo va el equipo\n\
         Exec={order}\nIcon=miaunitor\nTerminal=false\nCategories=System;Monitor;\n\
         Keywords=miaunitor;tareas;procesos;monitor;sistema;cpu;ram;memoria;gpu;disco;red;servicios;rendimiento;task manager;cerrar;\n\
         StartupWMClass={APP_ID}\nActions={}\n",
        PAGES.map(|(word, ..)| format!("{word};")).concat()
    );
    for (word, name, icon) in PAGES {
        text.push_str(&format!("\n[Desktop Action {word}]\nName={name}\nIcon={icon}\nExec={order} {word}\n"));
    }
    put(data.join("icons/hicolor/scalable/apps/miaunitor.svg"), ICON);
    let entry = entries.join(ENTRY);
    if std::fs::read_to_string(&entry).is_ok_and(|old| !is_ours(&old)) {
        let _ = std::fs::rename(&entry, aside(&entry));
    }
    put(entry, &text);
    let kde = entries.join(KDE);
    if ours {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Administrador de tareas\nExec={order}\nIcon=miaunitor\nNoDisplay=true\nX-KDE-Shortcuts=Meta+Esc\n"
        );
        put(kde, &text);
    } else {
        remove_ours(&kde);
    }
}

/// The program apart opens again from its entry, and KDE has its own.
pub fn uninstall() {
    let Some((data, entries)) = dirs::data_dir().zip(entries()) else { return };
    remove_ours(&entries.join(KDE));
    let entry = entries.join(ENTRY);
    remove_ours(&entry);
    if std::fs::rename(aside(&entry), &entry).is_err() {
        let _ = std::fs::remove_file(data.join("icons/hicolor/scalable/apps/miaunitor.svg"));
    }
}

fn aside(entry: &Path) -> PathBuf {
    entry.with_extension("desktop.antes")
}

/// One that `install` has written, whatever the folder of the shell was then.
fn is_ours(text: &str) -> bool {
    text.lines().any(|l| l.starts_with("Exec=") && l.trim_end().ends_with(&format!("miau-shell\" {WORD}")))
}

fn remove_ours(file: &Path) {
    if std::fs::read_to_string(file).is_ok_and(|t| is_ours(&t)) {
        let _ = std::fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_entries_are_touched() {
        assert!(is_ours("[Desktop Entry]\nExec=\"/a b/miau-shell\" tareas\nIcon=x\n"));
        assert!(!is_ours("[Desktop Entry]\nExec=/x/miaunitor/dist-cloud/miaunitor\n"));
        assert!(!is_ours("[Desktop Entry]\nExec=plasma-systemmonitor\n"));
        assert_eq!(aside(Path::new("/a/miaunitor.desktop")), Path::new("/a/miaunitor.desktop.antes"));
    }
}
