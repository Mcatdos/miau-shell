//! Pictures: a viewer, a gallery and an editor. They run in their own process, `miau-shell fotos`, so that
//! the shell does not carry their memory: everything goes away when the window closes.

mod acts;
mod convert;
mod converter;
pub mod decode;
mod editor;
mod files;
mod gallery;
mod grid;
mod heal;
pub mod icons;
mod info;
mod look;
mod marks;
mod meta;
pub mod motion;
mod native;
pub mod pixels;
mod save;
mod shape;
mod strip;
mod thumbs;
mod view;
mod viewer;
mod window;

use crate::ui::run_until_closed;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// For what was being saved or copied when the window was closed.
const PATIENCE: Duration = Duration::from_secs(600);


pub const APP_ID: &str = "dev.obed.MiauFotos";
/// First argument of the program.
pub const WORD: &str = "fotos";
const EDIT: &str = "--editar";
const CONVERT: &str = "--convertir";

const ICON: &str = include_str!("fotos.svg");

/// What it can open, as the system names it.
const TYPES: &str = "image/png;image/jpeg;image/gif;image/webp;image/avif;image/heif;image/jxl;image/bmp;image/tiff;image/svg+xml;\
image/svg+xml-compressed;image/x-icon;image/vnd.microsoft.icon;image/x-tga;image/x-portable-bitmap;image/x-portable-graymap;image/x-portable-pixmap;\
image/x-portable-anymap;image/qoi;image/vnd.radiance;image/vnd.adobe.photoshop;image/x-psd;image/openraster;application/x-krita;image/x-xcf;\
image/x-canon-cr2;image/x-canon-cr3;image/x-nikon-nef;image/x-sony-arw;image/x-adobe-dng;image/x-fuji-raf;image/x-panasonic-rw2;image/x-olympus-orf;";

/// `miau-shell fotos [--editar | --convertir] [files or folder]`
pub fn run(args: Vec<std::ffi::OsString>) {
    crate::state::call_process(c"miau-fotos");
    let [edit, convert] = [EDIT, CONVERT].map(|word| args.iter().any(|a| a == word));
    let paths: Vec<PathBuf> = args.iter().filter(|a| *a != EDIT && *a != CONVERT).filter_map(|a| gio::File::for_commandline_arg(a).path()).collect();
    // While GTK wakes up
    if let ([first, ..], false) = (&paths[..], edit || convert) {
        viewer::start(first);
    }
    crate::state::draw_everything_with_gpu();
    crate::state::use_dialogs_of_the_desktop();
    glib::set_prgname(Some(APP_ID));
    glib::set_application_name("Fotos");
    if gtk4::init().is_err() {
        eprintln!("Fotos necesita una sesión gráfica");
        std::process::exit(1);
    }
    look::load_style();
    // Each window is a process: closing it gives everything back. There is no `gtk4::Application`, because
    // presenting itself to the rest of the session takes it longer than everything else together
    if convert {
        let win = converter::Converter::open(None, paths, || {}).win().clone();
        return run_until_closed(&win, PATIENCE);
    }
    let win = window::Window::new();
    match &paths[..] {
        [one] if edit && one.is_file() => {
            win.show_viewer();
            win.edit(one, true);
        }
        _ => win.open(&paths),
    }
    win.win().present();
    offer(&win, !paths.is_empty());
    run_until_closed(win.win(), PATIENCE);
}

/// Opens it from the shell.
pub fn open(files: &[&Path], edit: bool) {
    let program = own_path();
    let mut args = vec![WORD.to_string()];
    if edit {
        args.push(EDIT.into());
    }
    args.extend(files.iter().map(|f| f.to_string_lossy().into_owned()));
    crate::apps::run_command(&program.to_string_lossy(), &args.iter().map(String::as_str).collect::<Vec<_>>());
}

/// Where this program is, also after an update has replaced it.
pub fn own_path() -> PathBuf {
    let path = std::env::current_exe().unwrap_or_else(|_| "miau-shell".into());
    PathBuf::from(path.to_string_lossy().trim_end_matches(" (deleted)").to_string())
}

fn entry_file() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("applications").join(format!("{APP_ID}.desktop")))
}

/// Puts it among the applications, with its icon. Only writes when something is different.
pub fn install() {
    let Some((entry, data)) = entry_file().zip(dirs::data_dir()) else { return };
    let program = own_path().to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Fotos\nGenericName=Visor de imágenes\nComment=Ver, ordenar y editar imágenes\nExec=\"{program}\" {WORD} %F\nIcon={APP_ID}\n\
         Terminal=false\nCategories=Graphics;Viewer;Photography;GTK;\nKeywords=imagen;foto;galería;visor;editar;recortar;gwenview;photos;picture;\nStartupWMClass={APP_ID}\nMimeType={TYPES}\n\
         Actions=edit;convert;\n\n[Desktop Action edit]\nName=Editar imagen\nIcon=document-edit\nExec=\"{program}\" {WORD} {EDIT} %f\n\n\
         [Desktop Action convert]\nName=Convertir imágenes\nIcon=document-export\nExec=\"{program}\" {WORD} {CONVERT} %F\n"
    );
    // For the menu of the files in Dolphin
    let service = format!(
        "[Desktop Entry]\nType=Service\nMimeType={TYPES}video/mp4;video/x-matroska;video/webm;video/quicktime;video/x-msvideo;\nActions=convert;\nX-KDE-Priority=TopLevel\n\n\
         [Desktop Action convert]\nName=Convertir…\nIcon={APP_ID}\nExec=\"{program}\" {WORD} {CONVERT} %F\n"
    );
    put(data.join("icons/hicolor/scalable/apps").join(format!("{APP_ID}.svg")), ICON);
    put(entry, &text);
    let menu = data.join("kio/servicemenus").join(format!("{APP_ID}.desktop"));
    put(menu.clone(), &service);
    // Dolphin only trusts the ones that can be run
    let _ = std::fs::set_permissions(menu, std::os::unix::fs::PermissionsExt::from_mode(0o755));
}

/// Takes away what `install` and the ones of the TV mode and the clock put among the applications.
pub fn uninstall() {
    let Some(data) = dirs::data_dir() else { return };
    for id in [APP_ID, crate::tv::APP_ID, "dev.obed.MiauReloj"] {
        let _ = std::fs::remove_file(data.join("applications").join(format!("{id}.desktop")));
        let _ = std::fs::remove_file(data.join("icons/hicolor/scalable/apps").join(format!("{id}.svg")));
    }
    let _ = std::fs::remove_file(data.join("kio/servicemenus").join(format!("{APP_ID}.desktop")));
}

/// Writes a file, if it does not say that already.
pub fn put(file: PathBuf, text: &str) {
    if std::fs::read_to_string(&file).is_ok_and(|t| t == text) {
        return;
    }
    let _ = file.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(file, text);
}

const MAIN_TYPES: [&str; 12] = [
    "image/png", "image/jpeg", "image/gif", "image/webp", "image/avif", "image/heif", "image/jxl", "image/bmp", "image/tiff", "image/svg+xml",
    "image/vnd.adobe.photoshop", "application/x-krita",
];

/// Whether the system opens pictures with this.
pub fn is_usual() -> bool {
    gio::AppInfo::default_for_type("image/png", false).and_then(|a| a.id()).is_some_and(|id| id == format!("{APP_ID}.desktop"))
}

pub fn set_usual(on: bool) {
    let ours = gio::AppInfo::all().into_iter().find(|a| a.id().is_some_and(|id| id == format!("{APP_ID}.desktop")));
    let Some(ours) = ours else { return };
    for kind in MAIN_TYPES {
        if on {
            let _ = ours.set_as_default_for_type(kind);
            continue;
        }
        // Back to the one there was
        let own = format!("{APP_ID}.desktop");
        if gio::AppInfo::default_for_type(kind, false).and_then(|a| a.id()).is_some_and(|id| id == own) {
            let other = gio::AppInfo::recommended_for_type(kind).into_iter().find(|a| a.id().is_some_and(|id| id != own));
            match other {
                Some(o) => drop(o.set_as_default_for_type(kind)),
                // Nobody else: whatever the system says when there is one
                None => gio::AppInfo::reset_type_associations(kind),
            }
        }
    }
}

/// Once, whether to always open pictures with this.
fn offer(win: &window::Window, with_files: bool) {
    if !with_files || win.settings().asked || is_usual() {
        return;
    }
    let win = win.clone();
    glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
        win.change_settings(|s| s.asked = true);
        let again = win.clone();
        win.toast_with(
            "¿Abrir siempre las imágenes con Fotos?",
            Some(("Sí, siempre", Box::new(move || {
                set_usual(true);
                again.toast("Listo. Se cambia en la galería → Configuración");
            }))),
        );
    });
}
