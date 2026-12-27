//! What can be done with the files: throw away, move, share, print... The same from the viewer and from
//! the gallery.

use super::decode::{self, Kind};
use super::files::{self, Item};
use super::look::{self, divider, entry, Entry};
use super::meta::{self, Turn};
use super::pixels::Pixels;
use super::save;
use super::window::Window;
use crate::ui::{background, hbox, vbox, Busy};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

fn many(n: usize) -> String {
    if n == 1 { "1 archivo".into() } else { format!("{n} archivos") }
}

/// Both pages look again at what there is.
fn changed(win: &Window, gone: &[PathBuf]) {
    for f in gone {
        win.thumbs().forget(f);
    }
    if win.page() == super::window::Page::Gallery {
        win.gallery().refresh();
    } else {
        win.viewer().look_again();
    }
}

// ------------------------------------------------------------------- files

pub fn trash(win: &Window, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let win = win.clone();
    glib::spawn_future_local(async move {
        let (mut gone, mut failed) = (Vec::new(), 0);
        for p in paths {
            match gio::File::for_path(&p).trash_future(glib::Priority::DEFAULT).await {
                Ok(()) => gone.push(p),
                Err(_) => failed += 1,
            }
        }
        if failed > 0 {
            win.toast(&format!("No se pudo mover a la papelera: {}", many(failed)));
        }
        if !gone.is_empty() {
            changed(&win, &gone);
            let (back, files) = (win.clone(), gone.clone());
            let undo = Box::new(move || {
                let done = files.iter().filter(|f| restore_original(f)).count();
                if done < files.len() {
                    back.toast("Algo no se pudo recuperar: búscalo en la Papelera");
                }
                changed(&back, &[]);
                if let (1, super::window::Page::Viewer) = (done, back.page()) {
                    back.viewer().open_file(&files[0]);
                }
            });
            win.toast_with(&format!("A la papelera: {}", many(gone.len())), Some(("Deshacer", undo)));
        }
    });
}

/// For good, after asking.
pub fn delete(win: &Window, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let what = if paths.len() == 1 { format!("«{}»", files::name_of(&paths[0])) } else { many(paths.len()) };
    let note = look::text(&format!("Se borra {what} y ya no se puede recuperar."), "dim");
    note.set_wrap(true);
    note.set_max_width_chars(42);
    let w = win.clone();
    look::ask(win.win().upcast_ref(), "¿Borrar para siempre?", &note, "Borrar", move || {
        let failed = paths.iter().filter(|p| std::fs::remove_file(p).is_err()).count();
        for p in &paths {
            // If it was in the trash, its note too
            if let Some(info) = trash_info(p) {
                let _ = std::fs::remove_file(info);
            }
        }
        changed(&w, &paths);
        w.toast(&if failed > 0 { format!("No se pudo borrar: {}", many(failed)) } else { "Borrado".into() });
    });
}

pub fn trash_folder() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("Trash/files"))
}

fn trash_info(file: &Path) -> Option<PathBuf> {
    (file.parent()? == trash_folder()?).then_some(())?;
    Some(trash_folder()?.parent()?.join("info").join(format!("{}.trashinfo", files::name_of(file))))
}

/// Where something of the trash was.
pub fn original_place(file: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(trash_info(file)?).ok()?;
    let path = text.lines().find_map(|l| l.strip_prefix("Path="))?;
    glib::uri_unescape_string(path, None::<&str>).map(|p| PathBuf::from(p.as_str()))
}

/// Takes something out of the trash, without putting it over another file.
pub fn restore(file: &Path) -> bool {
    let (Some(to), Some(info)) = (original_place(file), trash_info(file)) else { return false };
    let _ = to.parent().map(std::fs::create_dir_all);
    if to.exists() || std::fs::rename(file, &to).is_err() {
        return false;
    }
    let _ = std::fs::remove_file(info);
    true
}

/// The newest of the trash that came from that place.
fn restore_original(original: &Path) -> bool {
    let Some(folder) = trash_folder() else { return false };
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| original_place(p).as_deref() == Some(original))
        .filter_map(|p| Some((std::fs::metadata(trash_info(&p)?).ok()?.modified().ok()?, p)))
        .collect();
    found.sort();
    found.pop().is_some_and(|(_, p)| restore(&p))
}

pub fn rename(win: &Window, file: &Path) {
    let name = files::name_of(file);
    let field = gtk4::Entry::new();
    field.set_text(&name);
    field.set_activates_default(true);
    let (w, f, path) = (win.clone(), field.clone(), file.to_path_buf());
    look::ask(win.win().upcast_ref(), "Cambiar nombre", &field, "Cambiar", move || {
        let new = f.text().trim().to_string();
        if new.is_empty() || new.contains('/') || new == files::name_of(&path) {
            return;
        }
        let to = path.with_file_name(&new);
        if to.exists() {
            return w.toast("Ya hay algo con ese nombre");
        }
        match std::fs::rename(&path, &to) {
            Ok(()) => {
                w.thumbs().forget(&path);
                if w.page() == super::window::Page::Viewer {
                    w.viewer().open_file(&to);
                } else {
                    changed(&w, &[]);
                }
            }
            Err(e) => w.toast(&format!("No se pudo cambiar el nombre: {e}")),
        }
    });
    // Without the extension
    let end = name.rfind('.').filter(|n| *n > 0).map_or(-1, |n| name[..n].chars().count() as i32);
    field.grab_focus();
    field.select_region(0, end);
}

/// Asks for a folder and copies or moves the files there.
pub fn send_to_folder(win: &Window, paths: Vec<PathBuf>, moving: bool) {
    let dialog = gtk4::FileDialog::builder().title(if moving { "Mover a…" } else { "Copiar a…" }).modal(true).build();
    if let Some(f) = win.settings().recent_folders.first().filter(|f| f.is_dir()) {
        dialog.set_initial_folder(Some(&gio::File::for_path(f)));
    }
    let w = win.clone();
    glib::spawn_future_local(async move {
        let Some(folder) = dialog.select_folder_future(Some(w.win())).await.ok().and_then(|f| f.path()) else { return };
        put_in(&w, paths, folder, moving).await;
    });
}

async fn put_in(win: &Window, paths: Vec<PathBuf>, folder: PathBuf, moving: bool) {
    let _busy = Busy::new();
    let (mut done, mut last) = (0, String::new());
    for p in &paths {
        if p.parent() == Some(&folder) && moving {
            continue;
        }
        let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        // Never on top of another one
        let ext = p.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let (from, to) = (p.clone(), files::free(&folder, &stem, &ext));
        let result = gio::spawn_blocking(move || {
            let (from, to) = (gio::File::for_path(from), gio::File::for_path(to));
            let flags = gio::FileCopyFlags::ALL_METADATA;
            if moving {
                from.move_(&to, flags, gio::Cancellable::NONE, None)
            } else {
                from.copy(&to, flags, gio::Cancellable::NONE, None)
            }
        })
        .await;
        match result {
            Ok(Ok(())) => done += 1,
            Ok(Err(e)) => last = e.message().to_string(),
            Err(_) => last = "se interrumpió".into(),
        }
    }
    if moving {
        changed(win, &paths);
    }
    if !last.is_empty() {
        return win.toast(&format!("No se pudo terminar: {last}"));
    }
    let name = files::name_of(&folder);
    let show = Box::new(move || crate::apps::show_folder(&folder.to_string_lossy()));
    win.toast_with(&format!("{} en «{name}»: {}", if moving { "Movido" } else { "Copiado" }, many(done)), Some(("Abrir", show)));
}

pub fn turn(win: &Window, paths: Vec<PathBuf>, how: Turn) {
    let (w, quality) = (win.clone(), win.settings().quality);
    let all = paths.clone();
    background(
        move || paths.iter().filter_map(|p| save::turn(p, how, quality).err()).next_back(),
        move |failed| {
            for p in &all {
                w.thumbs().forget(p);
            }
            if let Some(why) = failed {
                w.toast(&why);
            }
            changed(&w, &all);
        },
    );
}

pub fn set_stars(win: &Window, paths: &[PathBuf], rating: u8) {
    if paths.iter().filter(|p| !meta::set_rating(p, rating)).count() > 0 {
        win.toast("Este disco no puede guardar estrellas");
    }
    if win.page() == super::window::Page::Gallery {
        win.gallery().refresh();
    } else {
        win.viewer().show_notes();
    }
}

pub fn copy_path(win: &Window, paths: &[PathBuf]) {
    let text: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    win.win().clipboard().set_text(&text.join("\n"));
    win.toast(if text.len() == 1 { "Ruta copiada" } else { "Rutas copiadas" });
}

/// As a picture for a chat, and as a file for the file manager.
pub fn copy(win: &Window, paths: &[PathBuf]) {
    let given = super::grid::files_to_give(paths);
    let all = match paths {
        [one] if decode::kind(one) == Some(Kind::Picture) => match win.viewer().texture_of(one) {
            Some(t) => gdk::ContentProvider::new_union(&[gdk::ContentProvider::for_value(&t.to_value()), given]),
            None => match gdk::Texture::from_filename(one) {
                Ok(t) => gdk::ContentProvider::new_union(&[gdk::ContentProvider::for_value(&t.to_value()), given]),
                Err(_) => given,
            },
        },
        _ => given,
    };
    match win.win().clipboard().set_content(Some(&all)) {
        Ok(()) => win.toast(&if paths.len() == 1 { "Copiado".to_string() } else { format!("Copiado: {}", many(paths.len())) }),
        Err(e) => win.toast(&format!("No se pudo copiar: {e}")),
    }
}

pub fn show_in_folder(file: &Path) {
    crate::apps::show_in_folder(gio::File::for_path(file).uri().to_string());
}

pub fn properties(paths: &[PathBuf]) {
    crate::apps::show_properties(paths.iter().map(|p| gio::File::for_path(p).uri().to_string()).collect());
}

/// The shell changes it: it knows the screens.
pub fn wallpaper(win: &Window, file: &Path) {
    let (w, path) = (win.clone(), file.to_string_lossy().into_owned());
    glib::spawn_future_local(async move {
        let args = ("wallpaper", vec![path.to_variant()], std::collections::HashMap::<String, glib::Variant>::new()).to_variant();
        let done = match gio::bus_get_future(gio::BusType::Session).await {
            Ok(bus) => bus
                .call_future(Some(crate::APP_ID), "/dev/obed/MiauShell", "org.gtk.Actions", "Activate", Some(&args), None, gio::DBusCallFlags::NO_AUTO_START, 5000)
                .await
                .is_ok(),
            Err(_) => false,
        };
        w.toast(if done { "Fondo de pantalla cambiado" } else { "miau-shell no está abierto" });
    });
}

/// The words in the picture, to the clipboard.
pub fn read_text(win: &Window, file: &Path) {
    if let Some(missing) = crate::tools::missing_for_text() {
        return win.toast(&format!("Para leer texto falta instalar: {missing}"));
    }
    win.toast("Leyendo el texto…");
    let (w, file) = (win.clone(), file.to_path_buf());
    background(
        move || {
            // What it cannot read directly goes as PNG
            if matches!(decode::extension(&file).as_str(), "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp") {
                return crate::tools::read_file(&file, crate::capture::Purpose::Text);
            }
            let p = decode::open(&file).ok()?.pixels;
            let part = std::env::temp_dir().join(format!("miau-texto-{}.png", std::process::id()));
            save::write(&part, &p, 90, None).ok()?;
            let text = crate::tools::read_file(&part, crate::capture::Purpose::Text);
            let _ = std::fs::remove_file(part);
            text
        },
        move |text| match text {
            Some(t) => {
                w.win().clipboard().set_text(&t);
                let short: String = t.split_whitespace().take(9).collect::<Vec<_>>().join(" ");
                w.toast(&format!("Texto copiado: {short}…"));
            }
            None => w.toast("No encontré texto en la imagen"),
        },
    );
}

// ------------------------------------------------------------------- menus

pub fn open_with(win: &Window, over: &impl IsA<gtk4::Widget>, paths: Vec<PathBuf>) {
    let Some(first) = paths.first() else { return };
    let kind = gio::content_type_guess(Some(first), None::<&[u8]>).0;
    let mut entries = Vec::new();
    let mut seen = Vec::new();
    for app in gio::AppInfo::recommended_for_type(&kind).into_iter().chain(gio::AppInfo::all_for_type(&kind)) {
        let id = app.id().map(|i| i.to_string()).unwrap_or_default();
        if seen.contains(&id) || id.starts_with(super::APP_ID) || seen.len() >= 12 {
            continue;
        }
        seen.push(id);
        let (w, paths, name) = (win.clone(), paths.clone(), app.name());
        entries.push(entry("open", &name, "", move || {
            let files: Vec<gio::File> = paths.iter().map(gio::File::for_path).collect();
            let context = WidgetExt::display(w.win()).app_launch_context();
            for name in crate::state::own_variables() {
                context.unsetenv(name);
            }
            if app.launch(&files, Some(&context)).is_err() {
                w.toast("No se pudo abrir ese programa");
            }
        }));
    }
    let (w, one) = (win.clone(), first.clone());
    entries.push(divider(""));
    entries.push(entry("more", "Elegir otra aplicación…", "", move || {
        let launcher = gtk4::FileLauncher::new(Some(&gio::File::for_path(&one)));
        launcher.set_always_ask(true);
        launcher.launch(Some(w.win()), gio::Cancellable::NONE, |_| {});
    }));
    look::menu(over, None, entries);
}

pub fn share(win: &Window, over: &impl IsA<gtk4::Widget>, paths: Vec<PathBuf>) {
    let phones = win.phones().list();
    let (w, over) = (win.clone(), over.clone().upcast::<gtk4::Widget>());
    let open = move || {
        let mut entries = Vec::new();
        for phone in w.phones().list().into_iter().filter(|p| p.can("kdeconnect_share")) {
            let (w, paths) = (w.clone(), paths.clone());
            entries.push(entry("phone", &format!("Enviar a {}", phone.name), "", move || {
                w.phones().send_files(&phone, paths.iter().map(|p| gio::File::for_path(p).uri().to_string()).collect());
                w.toast(&format!("Enviando a {}…", phone.name));
            }));
        }
        let all = paths.clone();
        entries.push(entry("mail", "Por correo", "", move || {
            let mut args = Vec::new();
            for p in &all {
                args.extend(["--attach".to_string(), p.to_string_lossy().into_owned()]);
            }
            crate::apps::run_command("xdg-email", &args.iter().map(String::as_str).collect::<Vec<_>>());
        }));
        entries.push(divider(""));
        let (w1, p1) = (w.clone(), paths.clone());
        entries.push(entry("copy", "Copiar", "Ctrl+C", move || copy(&w1, &p1)));
        let (w1, p1) = (w.clone(), paths.clone());
        entries.push(entry("path", "Copiar la ruta", "Ctrl+Mayús+C", move || copy_path(&w1, &p1)));
        look::menu(&over, None, entries);
    };
    // The phones take a moment to answer the first time
    if phones.is_empty() {
        glib::timeout_add_local_once(std::time::Duration::from_millis(250), open);
    } else {
        open();
    }
}

/// What both menus have in common.
pub fn common(win: &Window, paths: Vec<PathBuf>) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut add = |icon: &str, name: &str, keys: &str, run: fn(&Window, Vec<PathBuf>)| {
        let (w, paths) = (win.clone(), paths.clone());
        out.push(entry(icon, name, keys, move || run(&w, paths.clone())));
    };
    add("copy", "Copiar", "Ctrl+C", |w, p| copy(w, &p));
    add("path", "Copiar la ruta", "Ctrl+Mayús+C", |w, p| copy_path(w, &p));
    add("folder-new", "Copiar a…", "F7", |w, p| send_to_folder(w, p, false));
    add("folder-go", "Mover a…", "F8", |w, p| send_to_folder(w, p, true));
    if let [_] = paths[..] {
        add("pencil", "Cambiar nombre", "F2", |w, p| rename(w, &p[0]));
    }
    if paths.iter().all(|p| decode::kind(p) == Some(Kind::Picture)) {
        add("resize", "Cambiar tamaño…", "Ctrl+S", resize);
        if let [_] = paths[..] {
            add("wallpaper", "Poner como fondo", "", |w, p| wallpaper(w, &p[0]));
        }
    }
    add("convert", "Convertir…", "Ctrl+Mayús+S", convert);
    if let [_] = paths[..] {
        add("folder", "Mostrar en su carpeta", "", |_, p| show_in_folder(&p[0]));
    }
    add("info", "Propiedades", "Alt+Entrar", |_, p| properties(&p));
    out
}

/// To any other format.
pub fn convert(win: &Window, paths: Vec<PathBuf>) {
    let me = win.clone();
    super::converter::Converter::open(Some(win.win()), paths, move || changed(&me, &[]));
}

// ---------------------------------------------------------- size and format

/// Makes copies with another size, another format or both.
pub fn resize(win: &Window, paths: Vec<PathBuf>) {
    let Some(first) = paths.first().cloned() else { return };
    let size = win.viewer().size_of(&first).or_else(|| decode::size_of(&first).map(|(w, h)| (w as usize, h as usize))).unwrap_or((1920, 1080));
    let formats = save::formats();
    let own = decode::extension(&first);
    let now = formats.iter().position(|(e, _)| *e == own || *e == "jpg" && own == "jpeg").unwrap_or(0);
    let all = vbox(10);
    let one = paths.len() == 1;
    let sizes = hbox(8);
    let number = |v: usize| {
        let s = gtk4::SpinButton::with_range(1.0, 30_000.0, 1.0);
        s.set_value(v as f64);
        s.set_hexpand(true);
        s
    };
    let (w, h) = (number(size.0), number(size.1));
    sizes.append(&w);
    sizes.append(&look::text("×", ""));
    sizes.append(&h);
    // The other side follows
    let busy = Rc::new(std::cell::Cell::new(false));
    for (a, b, k) in [(&w, &h, size.1 as f64 / size.0 as f64), (&h, &w, size.0 as f64 / size.1 as f64)] {
        let (b, busy) = (b.clone(), busy.clone());
        a.connect_value_changed(move |a| {
            if !busy.replace(true) {
                b.set_value((a.value() * k).round().max(1.0));
                busy.set(false);
            }
        });
    }
    all.append(&look::text(&if one { format!("Ahora mide {} × {}", size.0, size.1) } else { format!("{}. Ninguna pasará de este tamaño:", many(paths.len())) }, "dim"));
    all.append(&sizes);
    let quick = hbox(6);
    quick.set_homogeneous(true);
    for (name, k) in [("25 %", 0.25), ("50 %", 0.5), ("75 %", 0.75), ("100 %", 1.0)] {
        let b = look::wide("", name, "soft");
        let w = w.clone();
        b.connect_clicked(move |_| w.set_value((size.0 as f64 * k).round()));
        quick.append(&b);
    }
    all.append(&quick);
    let names: Vec<&str> = formats.iter().map(|f| f.1).collect();
    let format = gtk4::DropDown::from_strings(&names);
    format.set_selected(now as u32);
    all.append(&look::text("Formato", "dial-name"));
    all.append(&format);
    let quality = look::Dial::new("Calidad", (30.0, 100.0), win.settings().quality as f64, " %", |_| {});
    let lossy = |n: u32| matches!(save::FORMATS.get(n as usize).map(|f| f.0), Some("jpg" | "avif" | "jxl"));
    quality.row.set_visible(lossy(now as u32));
    all.append(&quality.row);
    {
        let row = quality.row.clone();
        format.connect_selected_notify(move |d| row.set_visible(lossy(d.selected())));
    }
    let me = win.clone();
    let scale = quality.scale.clone();
    look::ask(win.win().upcast_ref(), "Tamaño y formato", &all, if one { "Guardar copia" } else { "Guardar copias" }, move || {
        let most = Some((w.value() as usize, h.value() as usize)).filter(|s| *s != size);
        let (ext, quality) = (formats[format.selected() as usize].0, scale.value() as u8);
        let (paths, done) = (paths.clone(), me.clone());
        me.toast("Guardando…");
        background(
            move || paths.iter().map(|p| save::copy_as(p, ext, most, paths.len() == 1, quality)).collect::<Vec<_>>(),
            move |results| {
                let (good, bad): (Vec<_>, Vec<_>) = results.into_iter().partition(Result::is_ok);
                if let Some(Err(why)) = bad.first() {
                    return done.toast(why);
                }
                let files: Vec<PathBuf> = good.into_iter().flatten().collect();
                changed(&done, &[]);
                let Some(first) = files.first().cloned() else { return };
                let words = if files.len() == 1 { format!("Guardada como «{}»", files::name_of(&first)) } else { format!("Guardadas {} copias", files.len()) };
                done.toast_with(&words, Some(("Mostrar", Box::new(move || show_in_folder(&first)))));
            },
        );
    });
}

// ----------------------------------------------------------------- printing

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    Page,
    Fill,
    Real,
}

/// Asks how, and then the dialog of the system asks where. Each picture goes on its own page.
pub fn print(win: &Window, paths: Vec<PathBuf>) {
    let paths: Vec<PathBuf> = paths.into_iter().filter(|p| decode::kind(p) == Some(Kind::Picture)).collect();
    if paths.is_empty() {
        return;
    }
    let all = vbox(8);
    let fit = Rc::new(std::cell::Cell::new(Fit::Page));
    let mut first: Option<gtk4::CheckButton> = None;
    for (kind, name) in [(Fit::Page, "Que quepa completa en la hoja"), (Fit::Fill, "Llenar la hoja, recortando lo que sobre"), (Fit::Real, "A su tamaño (150 puntos por pulgada)")] {
        let b = gtk4::CheckButton::with_label(name);
        b.set_group(first.as_ref());
        b.set_active(kind == Fit::Page);
        let fit = fit.clone();
        b.connect_toggled(move |b| {
            if b.is_active() {
                fit.set(kind);
            }
        });
        all.append(&b);
        first.get_or_insert(b);
    }
    let lying = std::rc::Rc::new(std::cell::Cell::new(decode::size_of(&paths[0]).is_some_and(|(w, h)| w > h)));
    all.append(&look::switch("Hoja acostada", lying.get(), {
        let lying = lying.clone();
        move |on| lying.set(on)
    }));
    let w = win.clone();
    let title = if paths.len() == 1 { "Imprimir".to_string() } else { format!("Imprimir {} imágenes", paths.len()) };
    look::ask(win.win().upcast_ref(), &title, &all, "Seguir", move || print_now(&w, paths.clone(), fit.get(), lying.get()));
}

fn print_now(win: &Window, paths: Vec<PathBuf>, fit: Fit, lying: bool) {
    let op = gtk4::PrintOperation::new();
    op.set_n_pages(paths.len() as i32);
    op.set_job_name(&files::name_of(&paths[0]));
    op.set_embed_page_setup(true);
    if lying {
        let page = gtk4::PageSetup::new();
        page.set_orientation(gtk4::PageOrientation::Landscape);
        op.set_default_page_setup(Some(&page));
    }
    let last: RefCell<Option<(usize, Pixels)>> = RefCell::default();
    op.connect_draw_page(move |_, page, n| {
        let n = n as usize;
        if last.borrow().as_ref().is_none_or(|l| l.0 != n) {
            *last.borrow_mut() = decode::open(&paths[n]).ok().map(|o| (n, o.pixels));
        }
        let last = last.borrow();
        let Some((_, p)) = &*last else { return };
        let Some(s) = super::shape::surface(p) else { return };
        let cr = page.cairo_context();
        let (w, h, pw, ph) = (page.width(), page.height(), p.w as f64, p.h as f64);
        let k = match fit {
            Fit::Page => (w / pw).min(h / ph),
            Fit::Fill => (w / pw).max(h / ph),
            Fit::Real => page.dpi_x() / 150.0,
        };
        cr.rectangle(0.0, 0.0, w, h);
        cr.clip();
        cr.translate((w - pw * k) / 2.0, (h - ph * k) / 2.0);
        cr.scale(k, k);
        let _ = cr.set_source_surface(&s, 0.0, 0.0);
        let _ = cr.paint();
    });
    if let Err(e) = op.run(gtk4::PrintOperationAction::PrintDialog, Some(win.win())) {
        win.toast(&format!("No se pudo imprimir: {e}"));
    }
}

// ---------------------------------------------------------------- importing

/// Places with a camera folder: phones, cards, cameras.
fn devices() -> Vec<(String, PathBuf)> {
    gio::VolumeMonitor::get()
        .mounts()
        .into_iter()
        .filter(|m| !m.is_shadowed())
        .filter_map(|m| Some((m.name().to_string(), m.root().path()?)))
        .filter(|(_, p)| !p.starts_with("/home") && p != Path::new("/"))
        .collect()
}

pub fn import_menu(win: &Window, over: &impl IsA<gtk4::Widget>) {
    let mut entries = Vec::new();
    for (name, path) in devices() {
        let w = win.clone();
        entries.push(entry("camera", &format!("Importar de {name}"), "", move || import(&w, path.clone())));
    }
    if entries.is_empty() {
        entries.push(divider("Conecta una cámara, tarjeta o memoria para importar"));
    } else {
        entries.push(divider(""));
    }
    let w = win.clone();
    entries.push(entry("import", "Importar de una carpeta…", "", move || {
        let w = w.clone();
        glib::spawn_future_local(async move {
            let d = gtk4::FileDialog::builder().title("¿De dónde se importan?").modal(true).build();
            if let Some(p) = d.select_folder_future(Some(w.win())).await.ok().and_then(|f| f.path()) {
                import(&w, p);
            }
        });
    }));
    let w = win.clone();
    entries.push(entry("folder", "Abrir una carpeta…", "Ctrl+O", move || choose_folder(&w)));
    look::menu(over, None, entries);
}

pub fn choose_folder(win: &Window) {
    let w = win.clone();
    glib::spawn_future_local(async move {
        let d = gtk4::FileDialog::builder().title("Abrir carpeta").modal(true).build();
        if let Some(p) = d.select_folder_future(Some(w.win())).await.ok().and_then(|f| f.path()) {
            w.show_gallery(Some(&p));
        }
    });
}

/// Copies what is not in Pictures yet, in a folder for each month.
fn import(win: &Window, from: PathBuf) {
    win.toast("Buscando fotos nuevas…");
    let w = win.clone();
    background(
        move || {
            let to = super::gallery::pictures();
            let cards = from.join("DCIM");
            let found = files::list(if cards.is_dir() { &cards } else { &from }, true);
            // The same name and size is the same photo
            let have: std::collections::HashSet<(String, u64)> = files::list(&to, true).into_iter().map(|i| (i.name(), i.size)).collect();
            let total = found.len();
            (to, found.into_iter().filter(|i| !have.contains(&(i.name(), i.size))).collect::<Vec<Item>>(), total)
        },
        move |(to, new, total)| {
            if new.is_empty() {
                return w.toast(if total == 0 { "Ahí no hay fotos ni videos" } else { "Ya tienes todas esas fotos" });
            }
            let bytes: u64 = new.iter().map(|i| i.size).sum();
            let words = format!("{} de {total} no están en Imágenes ({}). Se copian a una carpeta por mes; las de origen se quedan donde están.", new.len(), files::size_text(bytes));
            let note = look::text(&words, "dim");
            note.set_wrap(true);
            note.set_max_width_chars(44);
            let win = w.clone();
            look::ask(w.win().upcast_ref(), "Importar fotos", &note, "Importar", move || {
                let (new, to, win) = (new.clone(), to.clone(), win.clone());
                glib::spawn_future_local(async move {
                    let _busy = Busy::new();
                    let (total, mut done) = (new.len(), 0);
                    for i in new {
                        use chrono::Datelike;
                        let d = files::local(i.changed);
                        let folder = to.join(format!("{}-{:02}", d.year(), d.month()));
                        let from = i.path.clone();
                        let copied = gio::spawn_blocking(move || {
                            std::fs::create_dir_all(&folder)?;
                            let stem = from.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                            let to = files::free(&folder, &stem, &from.extension().unwrap_or_default().to_string_lossy());
                            let when = std::fs::metadata(&from)?.modified()?;
                            std::fs::copy(&from, &to).inspect_err(|_| {
                                let _ = std::fs::remove_file(&to);
                            })?;
                            std::fs::File::options().write(true).open(&to)?.set_modified(when)
                        })
                        .await;
                        if !matches!(copied, Ok(Ok(()))) {
                            return win.toast(&format!("Se detuvo en la {done}: no hay espacio o se desconectó"));
                        }
                        done += 1;
                        if done % 10 == 0 {
                            win.toast(&format!("Importando {done} de {total}…"));
                        }
                    }
                    win.toast(&format!("Importadas: {done}"));
                    changed(&win, &[]);
                });
            });
        },
    );
}
