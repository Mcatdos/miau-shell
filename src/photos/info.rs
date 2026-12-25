//! The panel on the right: what is known about a picture, its stars, labels and comment, and its colors.

use super::acts;
use super::files::{self, Item};
use super::icons::Glyph;
use super::look;
use super::meta;
use super::viewer::Ready;
use super::window::Window;
use crate::ui::{clear, hbox, vbox};
use gtk4::prelude::*;
use gtk4::{cairo, glib};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

struct Inner {
    win: Window,
    all: gtk4::Box,
    list: gtk4::Box,
    notes: gtk4::Box,
    graph: gtk4::DrawingArea,
    colors: RefCell<Option<Box<[[u32; 256]; 4]>>>,
    file: RefCell<Option<PathBuf>>,
    new_tag: RefCell<Option<gtk4::Entry>>,
}

#[derive(Clone)]
pub struct Info(Rc<Inner>);

impl Info {
    pub fn new(win: &Window) -> Self {
        let all = vbox(0);
        all.add_css_class("panel");
        all.set_size_request(290, -1);
        // What is inside asks for all the width there is
        all.set_hexpand(false);
        let head = hbox(0);
        head.add_css_class("panel-head");
        let t = look::text("Información", "");
        t.set_hexpand(true);
        head.append(&t);
        let close = look::tool("close", "Cerrar");
        {
            let win = win.clone();
            close.connect_clicked(move |_| {
                win.viewer().key(gtk4::gdk::Key::Return, gtk4::gdk::ModifierType::ALT_MASK);
            });
        }
        head.append(&close);
        all.append(&head);
        let inside = vbox(12);
        inside.add_css_class("inside");
        let quick = hbox(2);
        quick.set_homogeneous(true);
        let me = Self(Rc::new(Inner {
            win: win.clone(),
            all,
            list: vbox(12),
            notes: vbox(8),
            graph: gtk4::DrawingArea::new(),
            colors: RefCell::default(),
            file: RefCell::default(),
            new_tag: RefCell::default(),
        }));
        type Act = fn(&Window, PathBuf);
        let acts: [(&str, &str, Act); 4] = [
            ("resize", "Cambiar tamaño", |w, p| acts::resize(w, vec![p])),
            ("path", "Copiar la ruta", |w, p| acts::copy_path(w, &[p])),
            ("scan", "Copiar texto", |w, p| acts::read_text(w, &p)),
            ("folder-go", "Abrir ubicación", |_, p| acts::show_in_folder(&p)),
        ];
        for (icon, name, run) in acts {
            let b = look::tall(icon, name);
            let i = me.clone();
            b.connect_clicked(move |_| {
                let file = i.0.file.borrow().clone();
                if let Some(f) = file {
                    run(&i.0.win, f);
                }
            });
            quick.append(&b);
        }
        inside.append(&quick);
        inside.append(&look::line());
        inside.append(&me.0.list);
        inside.append(&me.0.notes);
        let g = &me.0.graph;
        g.set_content_height(96);
        g.add_css_class("histogram");
        g.set_overflow(gtk4::Overflow::Hidden);
        {
            let i = me.clone();
            g.set_draw_func(move |_, cr, w, h| {
                if let Some(c) = &*i.0.colors.borrow() {
                    draw_colors(cr, w as f64, h as f64, c);
                }
            });
        }
        inside.append(&look::text("Histograma de color", "info-name"));
        inside.append(g);
        let port = gtk4::ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).vexpand(true).child(&inside).build();
        me.0.all.append(&port);
        me
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.0.all
    }

    pub fn clear(&self) {
        clear(&self.0.list);
        clear(&self.0.notes);
        self.0.colors.take();
        self.0.file.take();
        self.0.graph.queue_draw();
    }

    fn row(&self, icon: &str, name: &str, lines: &[String], pencil: Option<Box<dyn Fn()>>) {
        let row = hbox(10);
        let g = Glyph::new(icon, 18);
        g.set_valign(gtk4::Align::Start);
        row.append(&g);
        let text = vbox(2);
        text.set_hexpand(true);
        text.append(&look::text(name, "info-name"));
        for l in lines.iter().filter(|l| !l.is_empty()) {
            let l = look::text(l, "info-value");
            l.set_wrap(true);
            l.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            l.set_max_width_chars(30);
            l.set_selectable(true);
            l.set_focusable(false);
            text.append(&l);
        }
        row.append(&text);
        if let Some(run) = pencil {
            let b = look::tool("pencil", "Cambiar");
            b.connect_clicked(move |_| run());
            row.append(&b);
        }
        self.0.list.append(&row);
    }

    pub fn show(&self, item: &Item, r: Option<&Ready>) {
        let i = &self.0;
        clear(&i.list);
        *i.file.borrow_mut() = Some(item.path.clone());
        *i.colors.borrow_mut() = r.map(|r| r.histogram.clone());
        i.graph.queue_draw();
        let (win, path) = (i.win.clone(), item.path.clone());
        self.row("picture", "Nombre de archivo", &[item.name()], Some(Box::new(move || acts::rename(&win, &path))));
        let exif = r.and_then(|r| r.exif.as_ref());
        let when = exif.and_then(|e| e.taken()).unwrap_or_else(|| files::local(item.changed));
        self.row("clock", "Fecha y hora", &[files::day_text(when), when.format("%H:%M").to_string()], None);
        let mut size = vec![files::size_text(item.size)];
        if let Some(r) = r {
            let mega = (r.natural.0 * r.natural.1) as f64 / 1e6;
            size.insert(0, format!("{} x {}{}", r.natural.0, r.natural.1, if mega >= 0.95 { format!(" · {mega:.1} megapíxeles") } else { String::new() }));
            size[1] += &format!(" · {}{}", r.format, if r.animated { ", animada" } else if r.alpha { ", con transparencia" } else { "" });
        }
        self.row("size", "Información de tamaño", &size, None);
        let folder = item.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let home = dirs::home_dir().unwrap_or_default().to_string_lossy().into_owned();
        self.row("folder", "Carpeta", &[folder.replacen(&home, "~", 1)], None);
        if let Some(e) = exif {
            let told: Vec<String> = e.told().into_iter().map(|(n, v)| format!("{n}: {v}")).collect();
            if !told.is_empty() {
                self.row("camera", "Cámara", &told, None);
            }
            if let Some((lat, lon)) = e.place() {
                self.row("place", "Lugar", &[format!("{lat:.5}, {lon:.5}")], None);
                // Only opens the map if it is asked for
                let b = look::wide("", "Ver en el mapa", "soft");
                b.set_halign(gtk4::Align::Start);
                b.set_margin_start(28);
                b.connect_clicked(move |_| crate::apps::open_uri(&format!("https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}#map=15/{lat:.6}/{lon:.6}")));
                i.list.append(&b);
            }
        }
        self.show_notes(&item.path);
    }

    pub fn show_notes(&self, path: &Path) {
        let i = &self.0;
        if i.file.borrow().as_deref() != Some(path) {
            return;
        }
        clear(&i.notes);
        i.notes.append(&look::line());
        i.notes.append(&stars(&i.win, vec![path.to_path_buf()]));

        let tags = meta::tags(path);
        i.notes.append(&look::text("Etiquetas", "info-name"));
        let chips = gtk4::FlowBox::new();
        chips.set_selection_mode(gtk4::SelectionMode::None);
        chips.set_max_children_per_line(6);
        chips.set_column_spacing(4);
        chips.set_row_spacing(4);
        for t in &tags {
            let chip = hbox(4);
            chip.add_css_class("chip");
            chip.append(&look::text(t, ""));
            let x = gtk4::Button::new();
            x.set_child(Some(&Glyph::new("close", 12)));
            x.set_tooltip_text(Some("Quitar"));
            let (me, path, left) = (self.clone(), path.to_path_buf(), tags.iter().filter(|o| *o != t).cloned().collect::<Vec<_>>());
            x.connect_clicked(move |_| {
                meta::set_tags(&path, &left);
                let (me, path) = (me.clone(), path.clone());
                glib::idle_add_local_once(move || me.show_notes(&path));
            });
            chip.append(&x);
            chips.insert(&chip, -1);
        }
        chips.set_visible(!tags.is_empty());
        i.notes.append(&chips);
        let add = gtk4::Entry::new();
        add.set_placeholder_text(Some("Agregar etiqueta…"));
        {
            let (me, path) = (self.clone(), path.to_path_buf());
            add.connect_activate(move |e| {
                let new = e.text().replace(',', " ").trim().to_string();
                let mut tags = meta::tags(&path);
                if new.is_empty() || tags.contains(&new) {
                    return;
                }
                tags.push(new);
                if !meta::set_tags(&path, &tags) {
                    return me.0.win.toast("Este disco no puede guardar etiquetas");
                }
                let (me, path) = (me.clone(), path.clone());
                glib::idle_add_local_once(move || {
                    me.show_notes(&path);
                    // To write the next one. Without the keyboard, the letters would be shortcuts
                    let field = me.0.new_tag.borrow().clone();
                    if let Some(f) = field {
                        f.grab_focus();
                    }
                });
            });
        }
        i.notes.append(&add);
        *i.new_tag.borrow_mut() = Some(add);
        i.notes.append(&look::text("Comentario", "info-name"));
        let note = gtk4::Entry::new();
        note.set_placeholder_text(Some("Escribe algo sobre ella…"));
        note.set_text(&meta::comment(path));
        {
            let path = path.to_path_buf();
            let last = RefCell::new(note.text().to_string());
            let save = move |e: &gtk4::Entry| {
                let text = e.text().to_string();
                if last.replace(text.clone()) != text {
                    meta::set_comment(&path, &text);
                }
            };
            let save = Rc::new(save);
            let s = save.clone();
            note.connect_activate(move |e| s(e));
            let focus = gtk4::EventControllerFocus::new();
            let e = note.downgrade();
            focus.connect_leave(move |_| {
                if let Some(e) = e.upgrade() {
                    save(&e);
                }
            });
            note.add_controller(focus);
        }
        i.notes.append(&note);
    }
}

/// Five stars to click on. The same one again takes them all away.
pub fn stars(win: &Window, paths: Vec<PathBuf>) -> gtk4::Box {
    let row = hbox(0);
    let now = paths.first().map_or(0, |p| meta::rating(p));
    for n in 1..=5u8 {
        let on = now >= n * 2;
        let b = gtk4::Button::new();
        b.set_child(Some(&Glyph::new(if on { "star-on" } else { "star" }, 20)));
        b.add_css_class("star");
        if on {
            b.add_css_class("on");
        }
        b.set_tooltip_text(Some(&if n == 1 { "1 estrella".to_string() } else { format!("{n} estrellas") }));
        let (win, paths) = (win.clone(), paths.clone());
        b.connect_clicked(move |_| {
            let (win, paths) = (win.clone(), paths.clone());
            // Later: this button is replaced by the change
            glib::idle_add_local_once(move || acts::set_stars(&win, &paths, if now == n * 2 { 0 } else { n * 2 }));
        });
        row.append(&b);
    }
    row
}

fn draw_colors(cr: &cairo::Context, w: f64, h: f64, all: &[[u32; 256]; 4]) {
    // One level that is everywhere would flatten the rest
    let mut tops: Vec<u32> = all.iter().flat_map(|c| c[1..255].iter().copied()).collect();
    tops.sort_unstable();
    let top = (tops[tops.len() * 995 / 1000].max(1) as f64) * 1.1;
    let colors = [(0.95, 0.30, 0.28), (0.30, 0.80, 0.38), (0.25, 0.58, 0.98), (0.62, 0.62, 0.64)];
    for c in [3, 0, 1, 2] {
        let (r, g, b) = colors[c];
        cr.move_to(0.0, h);
        for (n, v) in all[c].iter().enumerate() {
            cr.line_to(n as f64 / 255.0 * w, h - (*v as f64 / top).min(1.0) * (h - 6.0));
        }
        cr.line_to(w, h);
        cr.close_path();
        cr.set_source_rgba(r, g, b, if c == 3 { 0.45 } else { 0.28 });
        let _ = cr.fill_preserve();
        cr.set_source_rgba(r, g, b, if c == 3 { 0.0 } else { 0.9 });
        cr.set_line_width(1.2);
        let _ = cr.stroke();
    }
}
