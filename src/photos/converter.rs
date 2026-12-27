//! The window to convert: what, to which format and how. It also opens alone, from the menu of Dolphin.

use super::convert::{self, Options, Size, FORMATS};
use super::decode::{self, Kind};
use super::files::{self, Item, Settings};
use super::look;
use super::thumbs::Thumbs;
use crate::ui::{background, hbox, vbox, Busy};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Files at the same time. Each one uses several processors by itself.
const HANDS: usize = 2;

struct Row {
    item: Item,
    moves: bool,
    widget: gtk4::Box,
    picture: gtk4::Picture,
    state: gtk4::Label,
    remove: gtk4::Button,
}

/// What the workers have said about each file: how far it is, and how it ended.
#[derive(Clone, Default)]
struct Progress {
    part: f64,
    ended: Option<Result<(PathBuf, u64), String>>,
}

struct Work {
    stop: Arc<AtomicBool>,
    said: Arc<Mutex<Vec<Progress>>>,
}

struct Inner {
    win: gtk4::Window,
    title: gtk4::Label,
    list: gtk4::Box,
    rows: RefCell<Vec<Row>>,
    thumbs: Thumbs,
    chips: Vec<gtk4::Button>,
    chosen: Cell<usize>,
    about: gtk4::Label,
    quality: look::Dial,
    size: gtk4::DropDown,
    side: gtk4::SpinButton,
    keep: gtk4::Box,
    keep_on: Rc<Cell<bool>>,
    rate_row: gtk4::Box,
    rate: gtk4::DropDown,
    ground_row: gtk4::Box,
    ground: gtk4::DropDown,
    notes: Rc<Cell<bool>>,
    folder: RefCell<Option<PathBuf>>,
    place: gtk4::Label,
    form: gtk4::Box,
    adds: gtk4::Box,
    go: gtk4::Button,
    go_words: gtk4::Label,
    bar: gtk4::ProgressBar,
    summary: gtk4::Label,
    show: gtk4::Button,
    work: RefCell<Option<Work>>,
    last: RefCell<Option<PathBuf>>,
    on_done: Box<dyn Fn()>,
}

#[derive(Clone)]
pub struct Converter(Rc<Inner>);

const SIZES: [(&str, Size); 8] = [
    ("Tamaño original", Size::Same),
    ("75 %", Size::Part(0.75)),
    ("50 %", Size::Part(0.5)),
    ("25 %", Size::Part(0.25)),
    ("Hasta 4K (3840 px)", Size::Longest(3840)),
    ("Hasta Full HD (1920 px)", Size::Longest(1920)),
    ("Hasta 1280 px", Size::Longest(1280)),
    ("Lado más largo…", Size::Longest(0)),
];
const RATES: [(&str, Option<u32>); 6] = [("Los originales", None), ("10 por segundo", Some(10)), ("15 por segundo", Some(15)), ("24 por segundo", Some(24)), ("30 por segundo", Some(30)), ("60 por segundo", Some(60))];
const GROUNDS: [(&str, [u8; 3]); 3] = [("Blanco", [255; 3]), ("Negro", [0; 3]), ("Gris", [128; 3])];

/// Pictures and videos of what was given, that may have folders.
fn items_of(paths: &[PathBuf]) -> Vec<Item> {
    let mut all = Vec::new();
    for p in paths {
        if p.is_dir() {
            let mut inside = files::list(p, true);
            files::sort(&mut inside, files::Order::Name, false);
            all.extend(inside);
        } else if let Some(i) = Item::read(p) {
            all.push(i);
        }
    }
    all
}

impl Converter {
    /// `on_done` is told each time there are new files.
    pub fn open(over: Option<&gtk4::Window>, paths: Vec<PathBuf>, on_done: impl Fn() + 'static) -> Self {
        let win = gtk4::Window::builder().title("Convertir").default_width(800).modal(over.is_some()).resizable(false).build();
        win.set_transient_for(over);
        win.add_css_class("photos");
        win.add_css_class("ask");
        let settings = Settings::load();

        let head = hbox(8);
        head.add_css_class("head");
        let title = look::text("Convertir", "ask-title");
        title.set_hexpand(true);
        title.set_margin_start(14);
        head.append(&title);
        let close = look::tool("close", "Cerrar (Esc)");
        close.remove_css_class("tool");
        close.add_css_class("win");
        close.add_css_class("close");
        head.append(&close);
        let handle = gtk4::WindowHandle::new();
        handle.set_child(Some(&head));
        win.set_titlebar(Some(&handle));

        let all = vbox(12);
        all.add_css_class("convert");
        // The files on one side and what to do with them on the other
        let columns = hbox(18);
        let side_list = vbox(8);
        side_list.set_size_request(300, -1);
        let list = vbox(2);
        let scroll = gtk4::ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).vexpand(true).child(&list).build();
        scroll.add_css_class("files");
        side_list.append(&scroll);
        let adds = hbox(8);
        adds.set_homogeneous(true);
        let add_files = look::wide("add", "Archivos", "soft");
        let add_folder = look::wide("folder", "Carpeta", "soft");
        add_files.set_tooltip_text(Some("Agregar imágenes o videos (también se pueden arrastrar aquí)"));
        add_folder.set_tooltip_text(Some("Agregar todo lo que hay en una carpeta"));
        adds.append(&add_files);
        adds.append(&add_folder);
        side_list.append(&adds);
        columns.append(&side_list);
        let form = vbox(8);
        form.set_hexpand(true);
        // As tall as it can get: choosing another format must not move the window
        form.set_size_request(-1, 424);
        columns.append(&form);
        all.append(&columns);

        let flow = gtk4::FlowBox::new();
        flow.set_selection_mode(gtk4::SelectionMode::None);
        flow.set_max_children_per_line(6);
        flow.set_min_children_per_line(6);
        flow.set_homogeneous(true);
        flow.set_row_spacing(4);
        flow.set_column_spacing(4);
        let chips: Vec<gtk4::Button> = FORMATS
            .iter()
            .map(|f| {
                let b = gtk4::Button::with_label(f.name);
                b.add_css_class("chip-format");
                b.set_tooltip_text(Some(f.about));
                b.set_focus_on_click(false);
                flow.insert(&b, -1);
                if let Some(cell) = b.parent() {
                    cell.set_focusable(false);
                }
                b
            })
            .collect();
        form.append(&look::text("Convertir a", "dial-name"));
        form.append(&flow);
        let about = look::text("", "tip");
        about.set_wrap(true);
        form.append(&about);

        let quality = look::Dial::new("Calidad", (1.0, 100.0), settings.quality as f64, " %", |_| {});
        form.append(&quality.row);
        let pair = |name: &str, w: &gtk4::Widget| {
            let row = hbox(10);
            let l = look::text(name, "dial-name");
            l.set_hexpand(true);
            row.append(&l);
            row.append(w);
            row
        };
        let choose = |names: Vec<&str>| {
            let d = gtk4::DropDown::from_strings(&names);
            d.set_size_request(210, -1);
            d
        };
        let size = choose(SIZES.iter().map(|s| s.0).collect());
        let side = gtk4::SpinButton::with_range(1.0, 30_000.0, 10.0);
        side.set_value(1600.0);
        side.set_visible(false);
        let sizes = hbox(6);
        sizes.append(&side);
        sizes.append(&size);
        form.append(&pair("Tamaño", sizes.upcast_ref()));
        let keep_on = Rc::new(Cell::new(true));
        let rate = choose(RATES.iter().map(|s| s.0).collect());
        let rate_row = pair("Cuadros", rate.upcast_ref());
        let keep = {
            let (on, row) = (keep_on.clone(), rate_row.clone());
            look::switch("Que las animaciones se sigan moviendo", true, move |v| {
                on.set(v);
                row.set_sensitive(v);
            })
        };
        form.append(&keep);
        form.append(&rate_row);
        let ground = choose(GROUNDS.iter().map(|s| s.0).collect());
        let ground_row = pair("Color bajo lo transparente", ground.upcast_ref());
        form.append(&ground_row);
        let notes = Rc::new(Cell::new(true));
        {
            let notes = notes.clone();
            form.append(&look::switch("Conservar datos de la cámara, estrellas y etiquetas", true, move |v| notes.set(v)));
        }
        let place = look::cut("Junto a cada original", "dial-name");
        let where_to = hbox(6);
        let choose_folder = look::wide("folder", "Elegir…", "soft");
        where_to.append(&choose_folder);
        let place_row = hbox(10);
        let l = look::text("Guardar", "dial-name");
        place_row.append(&l);
        place.set_hexpand(true);
        place.set_xalign(1.0);
        place_row.append(&place);
        place_row.append(&where_to);
        form.append(&place_row);

        let summary = look::text("", "tip");
        summary.set_wrap(true);
        summary.set_visible(false);
        let bar = gtk4::ProgressBar::new();
        bar.set_visible(false);
        all.append(&bar);
        all.append(&summary);
        let buttons = hbox(8);
        buttons.set_homogeneous(true);
        let go = look::wide("", "Convertir", "main");
        let go_words = go.child().and_then(|c| c.last_child()).and_downcast::<gtk4::Label>().unwrap_or_default();
        let show = look::wide("folder", "Mostrar", "plain");
        show.set_visible(false);
        buttons.append(&go);
        buttons.append(&show);
        all.append(&buttons);
        win.set_child(Some(&all));

        let me = Self(Rc::new(Inner {
            win: win.clone(),
            title,
            list,
            rows: RefCell::default(),
            thumbs: Thumbs::new(),
            chips,
            chosen: Cell::new(0),
            about,
            quality,
            size,
            side,
            keep,
            keep_on,
            rate_row,
            rate,
            ground_row,
            ground,
            notes,
            folder: RefCell::default(),
            place,
            form,
            adds,
            go,
            go_words,
            bar,
            summary,
            show,
            work: RefCell::default(),
            last: RefCell::default(),
            on_done: Box::new(on_done),
        }));
        me.listen(&close, &add_files, &add_folder, &choose_folder);
        let last = FORMATS.iter().position(|f| f.ext == settings.convert_to).unwrap_or(0);
        me.choose(last);
        me.add(paths);
        win.present();
        me
    }

    pub fn win(&self) -> &gtk4::Window {
        &self.0.win
    }

    fn listen(&self, close: &gtk4::Button, add_files: &gtk4::Button, add_folder: &gtk4::Button, choose_folder: &gtk4::Button) {
        let i = &self.0;
        // The window holds this, and lets go when it closes
        let me = Rc::downgrade(&self.0);
        let with = move |run: fn(&Converter)| {
            let me = me.clone();
            move || {
                if let Some(i) = me.upgrade() {
                    run(&Converter(i));
                }
            }
        };
        let run = with(|c| c.0.win.close());
        close.connect_clicked(move |_| run());
        let run = with(|c| c.start_or_stop());
        i.go.connect_clicked(move |_| run());
        let run = with(|c| {
            if let Some(f) = &*c.0.last.borrow() {
                super::acts::show_in_folder(f);
            }
        });
        i.show.connect_clicked(move |_| run());
        let run = with(|c| c.ask_files());
        add_files.connect_clicked(move |_| run());
        let run = with(|c| c.ask_folder(true));
        add_folder.connect_clicked(move |_| run());
        let run = with(|c| c.ask_folder(false));
        choose_folder.connect_clicked(move |_| run());
        for (n, chip) in i.chips.iter().enumerate() {
            let me = Rc::downgrade(&self.0);
            chip.connect_clicked(move |_| {
                if let Some(i) = me.upgrade() {
                    Converter(i).choose(n);
                }
            });
        }
        let side = i.side.clone();
        i.size.connect_selected_notify(move |d| side.set_visible(SIZES[d.selected() as usize].1 == Size::Longest(0)));
        let run = with(|c| c.show_thumbs());
        i.thumbs.connect_ready(run);
        let keys = gtk4::EventControllerKey::new();
        let run = with(|c| c.0.win.close());
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                run();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        i.win.add_controller(keys);
        let drop = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let me = Rc::downgrade(&self.0);
        drop.connect_drop(move |_, value, _, _| {
            let (Some(i), Ok(list)) = (me.upgrade(), value.get::<gdk::FileList>()) else { return false };
            Converter(i).add(list.files().iter().filter_map(gio::File::path).collect());
            true
        });
        i.win.add_controller(drop);
        // Closing it stops what it was doing. Until then it is alive because of this
        let me = RefCell::new(Some(self.clone()));
        i.win.connect_unrealize(move |_| {
            if let Some(w) = me.take().and_then(|c| c.0.work.take()) {
                w.stop.store(true, Relaxed);
            }
        });
    }

    // --------------------------------------------------------------- files

    fn add(&self, paths: Vec<PathBuf>) {
        if self.0.work.borrow().is_some() || paths.is_empty() {
            return self.count();
        }
        let me = Rc::downgrade(&self.0);
        background(
            move || items_of(&paths).into_iter().map(|i| (convert::is_moving(&i.path), i)).collect::<Vec<_>>(),
            move |items| {
                if let Some(i) = me.upgrade() {
                    let me = Converter(i);
                    for (moves, item) in items {
                        me.add_row(item, moves);
                    }
                    me.show_thumbs();
                    me.choose(me.0.chosen.get());
                    me.count();
                }
            },
        );
    }

    fn add_row(&self, item: Item, moves: bool) {
        if self.0.rows.borrow().iter().any(|r| r.item.path == item.path) {
            return;
        }
        let widget = hbox(10);
        widget.add_css_class("file");
        let picture = gtk4::Picture::new();
        picture.set_size_request(42, 32);
        picture.set_overflow(gtk4::Overflow::Hidden);
        picture.set_valign(gtk4::Align::Center);
        picture.add_css_class("little");
        widget.append(&picture);
        let words = vbox(1);
        words.set_hexpand(true);
        words.set_valign(gtk4::Align::Center);
        words.append(&look::cut(&item.name(), "info-name"));
        let kind = decode::extension(&item.path).to_uppercase();
        let more = if item.kind == Kind::Video { " · video" } else if moves { " · animada" } else { "" };
        words.append(&look::text(&format!("{kind} · {}{more}", files::size_text(item.size)), "info-value"));
        widget.append(&words);
        let state = look::text("", "info-value");
        state.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        state.set_max_width_chars(34);
        // Under the name, instead of what it was
        words.append(&state);
        state.set_visible(false);
        let remove = look::tool("close", "Quitar de la lista");
        {
            let (me, path) = (Rc::downgrade(&self.0), item.path.clone());
            remove.connect_clicked(move |_| {
                if let Some(i) = me.upgrade() {
                    Converter(i).remove(&path);
                }
            });
        }
        widget.append(&remove);
        self.0.list.append(&widget);
        self.0.rows.borrow_mut().push(Row { item, moves, widget, picture, state, remove });
    }

    fn remove(&self, path: &Path) {
        let mut rows = self.0.rows.borrow_mut();
        if let Some(at) = rows.iter().position(|r| r.item.path == path) {
            self.0.list.remove(&rows.remove(at).widget);
        }
        drop(rows);
        self.choose(self.0.chosen.get());
        self.count();
    }

    fn count(&self) {
        let n = self.0.rows.borrow().len();
        self.0.title.set_text(&match n {
            0 => "Convertir".into(),
            1 => "Convertir 1 archivo".into(),
            n => format!("Convertir {n} archivos"),
        });
        self.0.go.set_sensitive(n > 0);
    }

    fn show_thumbs(&self) {
        // Nobody goes through more than this one by one
        for r in self.0.rows.borrow().iter().take(80).filter(|r| r.picture.paintable().is_none()) {
            if let Some(t) = self.0.thumbs.get(&r.item.path) {
                r.picture.set_paintable(covering(&t, 42.0, 32.0).as_ref());
            }
        }
    }

    fn ask_files(&self) {
        let dialog = gtk4::FileDialog::builder().title("Agregar imágenes o videos").modal(true).build();
        let me = self.clone();
        glib::spawn_future_local(async move {
            let Ok(list) = dialog.open_multiple_future(Some(&me.0.win)).await else { return };
            me.add(list.iter::<gio::File>().flatten().filter_map(|f| f.path()).collect());
        });
    }

    fn ask_folder(&self, to_add: bool) {
        let dialog = gtk4::FileDialog::builder().title(if to_add { "Agregar carpeta" } else { "Guardar en" }).modal(true).build();
        let me = self.clone();
        glib::spawn_future_local(async move {
            let Some(folder) = dialog.select_folder_future(Some(&me.0.win)).await.ok().and_then(|f| f.path()) else { return };
            if to_add {
                return me.add(vec![folder]);
            }
            me.0.place.set_text(&format!("en «{}»", files::name_of(&folder)));
            *me.0.folder.borrow_mut() = Some(folder);
        });
    }

    // ------------------------------------------------------------- options

    fn choose(&self, n: usize) {
        let i = &self.0;
        let f = &FORMATS[n];
        i.chosen.set(n);
        for (k, chip) in i.chips.iter().enumerate() {
            if k == n {
                chip.add_css_class("on");
            } else {
                chip.remove_css_class("on");
            }
        }
        let some_move = i.rows.borrow().iter().any(|r| r.moves);
        i.about.set_text(f.about);
        i.quality.row.set_visible(f.lossy);
        i.keep.set_visible(some_move && f.moves && !f.only_moves);
        i.rate_row.set_visible(some_move && f.moves);
        i.ground_row.set_visible(!f.alpha && !f.only_moves);
    }

    fn options(&self) -> Options {
        let i = &self.0;
        let size = match SIZES[i.size.selected() as usize].1 {
            Size::Longest(0) => Size::Longest(i.side.value() as usize),
            other => other,
        };
        let format = &FORMATS[i.chosen.get()];
        Options {
            ext: format.ext,
            quality: if format.lossy { i.quality.scale.value() as u8 } else { 100 },
            size,
            animation: i.keep_on.get(),
            rate: RATES[i.rate.selected() as usize].1,
            ground: GROUNDS[i.ground.selected() as usize].1,
            notes: i.notes.get(),
            folder: i.folder.borrow().clone(),
        }
    }

    // ---------------------------------------------------------------- work

    fn start_or_stop(&self) {
        let i = &self.0;
        if let Some(w) = &*i.work.borrow() {
            w.stop.store(true, Relaxed);
            i.go_words.set_text("Cancelando…");
            i.go.set_sensitive(false);
            return;
        }
        let paths: Vec<PathBuf> = i.rows.borrow().iter().map(|r| r.item.path.clone()).collect();
        if paths.is_empty() {
            return;
        }
        let options = Arc::new(self.options());
        // What is chosen here is what is offered the next time
        let mut settings = Settings::load();
        if settings.convert_to != options.ext {
            settings.convert_to = options.ext.into();
            settings.save();
        }
        let stop = Arc::new(AtomicBool::new(false));
        let said = Arc::new(Mutex::new(vec![Progress::default(); paths.len()]));
        let (paths, next) = (Arc::new(paths), Arc::new(AtomicUsize::new(0)));
        for _ in 0..HANDS.min(paths.len()) {
            let (paths, next, stop, said, options) = (paths.clone(), next.clone(), stop.clone(), said.clone(), options.clone());
            let busy = Busy::new();
            std::thread::spawn(move || {
                let _busy = busy;
                super::thumbs::be_quiet();
                loop {
                    let n = next.fetch_add(1, Relaxed);
                    let Some(path) = paths.get(n) else { return };
                    let put = |change: &dyn Fn(&mut Progress)| change(&mut said.lock().unwrap_or_else(|e| e.into_inner())[n]);
                    let result = if stop.load(Relaxed) {
                        Err(convert::STOPPED.to_string())
                    } else {
                        // One that breaks something does not leave the others waiting
                        let run = || convert::convert(path, &options, &stop, &|part| put(&|p| p.part = part));
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|_| Err("No se pudo con este archivo".into()))
                    };
                    let result = result.map(|to| {
                        let size = std::fs::metadata(&to).map_or(0, |m| m.len());
                        (to, size)
                    });
                    put(&|p| p.ended = Some(result.clone()));
                }
            });
        }
        *i.work.borrow_mut() = Some(Work { stop, said });
        i.form.set_sensitive(false);
        i.adds.set_sensitive(false);
        i.rows.borrow().iter().for_each(|r| {
            r.remove.set_visible(false);
            r.state.set_text("");
            r.state.set_visible(false);
            r.state.remove_css_class("bad");
        });
        i.go_words.set_text("Cancelar");
        i.show.set_visible(false);
        i.summary.set_visible(false);
        i.bar.set_visible(true);
        i.bar.set_fraction(0.0);
        let me = Rc::downgrade(&self.0);
        glib::timeout_add_local(Duration::from_millis(120), move || {
            let Some(i) = me.upgrade() else { return glib::ControlFlow::Break };
            if Converter(i).follow() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }

    /// Shows how it goes. Says whether there is something left.
    fn follow(&self) -> bool {
        let i = &self.0;
        let Some(said) = i.work.borrow().as_ref().map(|w| w.said.lock().unwrap_or_else(|e| e.into_inner()).clone()) else {
            return false;
        };
        let rows = i.rows.borrow();
        for (row, p) in rows.iter().zip(&said) {
            let words = match &p.ended {
                Some(Ok((_, size))) => compared(row.item.size, *size),
                Some(Err(why)) => why.clone(),
                None if p.part > 0.0 => format!("{:.0} %", p.part * 100.0),
                None => String::new(),
            };
            if row.state.text() != words {
                row.state.set_visible(true);
                row.state.set_text(&words);
                row.state.set_tooltip_text(Some(&words).filter(|w| w.chars().count() > 34).map(|w| w.as_str()));
                if matches!(p.ended, Some(Err(_))) {
                    row.state.add_css_class("bad");
                }
            }
        }
        i.bar.set_fraction(said.iter().map(|p| if p.ended.is_some() { 1.0 } else { p.part }).sum::<f64>() / said.len().max(1) as f64);
        if said.iter().any(|p| p.ended.is_none()) {
            return true;
        }
        i.work.take();
        let good: Vec<(u64, &(PathBuf, u64))> =
            rows.iter().zip(&said).filter_map(|(r, p)| Some((r.item.size, p.ended.as_ref()?.as_ref().ok()?))).collect();
        let bad = said.len() - good.len();
        let (before, after) = good.iter().fold((0, 0), |a, g| (a.0 + g.0, a.1 + g.1 .1));
        let mut words = match good.len() {
            0 => "No se convirtió nada".to_string(),
            1 => format!("Listo: «{}». {}", files::name_of(&good[0].1 .0), compared(before, after)),
            n => format!("Listos {n} archivos. {}", compared(before, after)),
        };
        if bad > 0 && !good.is_empty() {
            words += &format!(". {bad} no se {}", if bad == 1 { "pudo" } else { "pudieron" });
        }
        *i.last.borrow_mut() = good.first().map(|g| g.1 .0.clone());
        let some = !good.is_empty();
        rows.iter().for_each(|r| r.remove.set_visible(true));
        drop(rows);
        i.summary.set_text(&words);
        i.summary.set_visible(true);
        i.show.set_visible(some);
        i.bar.set_visible(false);
        i.form.set_sensitive(true);
        i.adds.set_sensitive(true);
        i.go.set_sensitive(true);
        i.go_words.set_text("Convertir");
        if some {
            (i.on_done)();
        }
        false
    }
}

/// The middle of a picture, that fills that size.
fn covering(t: &gdk::Texture, w: f32, h: f32) -> Option<gdk::Paintable> {
    let (tw, th) = (t.width().max(1) as f32, t.height().max(1) as f32);
    let k = (w / tw).max(h / th);
    let s = gtk4::Snapshot::new();
    s.push_clip(&graphene::Rect::new(0.0, 0.0, w, h));
    s.append_scaled_texture(t, gsk::ScalingFilter::Trilinear, &graphene::Rect::new((w - tw * k) / 2.0, (h - th * k) / 2.0, tw * k, th * k));
    s.pop();
    s.to_paintable(Some(&graphene::Size::new(w, h)))
}

/// "3.2 MB → 410 KB (−88 %)"
fn compared(before: u64, after: u64) -> String {
    let change = (after as f64 / before.max(1) as f64 - 1.0) * 100.0;
    let change = match change.round() as i64 {
        0 => String::new(),
        n if n < 0 => format!(" (−{} %)", -n),
        n if n < 1000 => format!(" (+{n} %)"),
        _ => format!(" ({:.0} veces más)", after as f64 / before.max(1) as f64),
    };
    format!("{} → {}{change}", files::size_text(before), files::size_text(after))
}

#[cfg(test)]
mod tests {
    use super::compared;

    #[test]
    fn what_was_won() {
        assert_eq!(compared(3_355_443, 419_430), "3.2 MB → 410 KB (−88 %)");
        assert_eq!(compared(2048, 2048), "2 KB → 2 KB");
        assert_eq!(compared(1024, 3072), "1 KB → 3 KB (+200 %)");
        assert_eq!(compared(1024, 40_960), "1 KB → 40 KB (40 veces más)");
    }
}
