//! One picture at a time, with everything around it like in the Photos of Windows 11.

use super::acts;
use super::decode::{self, Kind, Opened};
use super::files::{self, Background, Item};
use super::icons::Glyph;
use super::info::Info;
use super::look::{self, choice, divider, entry};
use super::meta::{self, Turn};
use super::motion::{self, Player};
use super::strip::Strip;
use super::view::{Canvas, Mode, LEAST, MOST};
use super::window::Window;
use crate::ui::{background, hbox, vbox};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A picture that is already open.
pub struct Ready {
    pub path: PathBuf,
    changed: i64,
    pub texture: gdk::Texture,
    pub natural: (usize, usize),
    pub format: String,
    pub animated: bool,
    pub alpha: bool,
    pub exif: Option<meta::Exif>,
    pub histogram: Box<[[u32; 256]; 4]>,
    /// The file has more detail than `texture`.
    partial: bool,
}

/// Bytes of pictures that wait, besides the one in sight.
const AHEAD: usize = 160 << 20;

struct Inner {
    win: Window,
    head: gtk4::Box,
    body: gtk4::Box,
    title: gtk4::Label,
    stage: gtk4::Stack,
    canvas: Canvas,
    /// Starting everything that plays videos takes longer than opening a photo.
    video: OnceCell<gtk4::Video>,
    compare: gtk4::Grid,
    note: gtk4::Label,
    others: RefCell<Vec<Canvas>>,
    strip: Strip,
    strip_box: gtk4::Revealer,
    info: Info,
    info_box: gtk4::Revealer,
    foot: gtk4::Box,
    facts: [gtk4::Label; 3],
    percent: gtk4::Label,
    star: gtk4::Button,
    full_button: gtk4::Button,
    only_pictures: Vec<gtk4::Widget>,
    turners: [gtk4::Button; 2],
    list: RefCell<Vec<Item>>,
    at: Cell<usize>,
    ready: RefCell<Vec<Rc<Ready>>>,
    now: RefCell<Option<Rc<Ready>>>,
    turn: Cell<u32>,
    player: RefCell<Option<Player>>,
    /// When the frame in sight has to end.
    due: Cell<Option<Instant>>,
    waiting: RefCell<Option<glib::SourceId>>,
    speed: Cell<f64>,
    paused: Cell<bool>,
    pause: gtk4::Button,
    /// The whole picture is being opened.
    sharpening: Cell<bool>,
    folder: RefCell<Option<(PathBuf, gio::FileMonitor)>>,
    looking: Cell<bool>,
    slides: Cell<bool>,
    slide_turn: Cell<u32>,
    slide_bar: gtk4::Box,
    slide_play: gtk4::Button,
    /// Who asked not to turn the screen off, and its ticket.
    awake: RefCell<Option<(gtk4::Application, u32)>>,
    hide_turn: Cell<u32>,
    pointer: Cell<(f64, f64)>,
}

#[derive(Clone)]
pub struct Viewer(Rc<Inner>);

impl Viewer {
    pub fn new(win: &Window) -> Self {
        let head = hbox(2);
        head.add_css_class("head");
        let title = look::cut("", "title");
        title.set_xalign(0.5);
        let canvas = Canvas::new(10.0);
        let compare = gtk4::Grid::new();
        compare.set_row_homogeneous(true);
        compare.set_column_homogeneous(true);
        compare.set_row_spacing(4);
        compare.set_column_spacing(4);
        let note = look::text("", "nothing");
        note.set_xalign(0.5);
        note.set_wrap(true);
        let stage = gtk4::Stack::new();
        stage.set_hexpand(true);
        stage.set_vexpand(true);
        stage.add_named(&canvas, Some("picture"));
        stage.add_named(&compare, Some("compare"));
        stage.add_named(&note, Some("note"));

        let slot: Rc<RefCell<Option<Viewer>>> = Rc::default();
        let with = |run: fn(&Viewer)| {
            let slot = slot.clone();
            move || {
                let me = slot.borrow().clone();
                if let Some(me) = me {
                    run(&me);
                }
            }
        };

        // Title bar
        let button = |icon: &str, tip: &str, run: fn(&Viewer)| {
            let (b, run) = (look::tool(icon, tip), with(run));
            b.connect_clicked(move |_| run());
            b
        };
        head.append(&button("gallery", "Galería (Esc)", |v| v.0.win.show_gallery(None)));
        let edit = look::wide("edit", "Editar", "soft");
        edit.set_margin_start(4);
        edit.set_margin_end(6);
        edit.set_tooltip_text(Some("Editar la imagen (Ctrl+E)"));
        {
            let run = with(|v| v.edit());
            edit.connect_clicked(move |_| run());
        }
        head.append(&edit);
        let rotate = button("rotate", "Girar (Ctrl+R)", |v| v.rotate(Turn::Right));
        head.append(&rotate);
        head.append(&button("trash", "Mover a la papelera (Supr)", |v| v.trash(false)));
        let print = button("print", "Imprimir (Ctrl+P)", |v| acts::print(&v.0.win, v.current_paths()));
        head.append(&print);
        let share = look::tool("share", "Compartir");
        {
            let slot = slot.clone();
            share.connect_clicked(move |b| {
                if let Some(v) = &*slot.borrow() {
                    acts::share(&v.0.win, b, v.current_paths());
                }
            });
        }
        head.append(&share);
        let more = look::tool("more", "Ver más");
        {
            let slot = slot.clone();
            more.connect_clicked(move |b| {
                let me = slot.borrow().clone();
                if let Some(v) = me {
                    v.menu(b, None);
                }
            });
        }
        head.append(&more);
        // The name in the middle of what is left
        title.set_hexpand(true);
        title.set_margin_start(12);
        title.set_margin_end(12);
        head.append(&title);
        let with_other = gtk4::Button::new();
        with_other.add_css_class("soft");
        with_other.set_valign(gtk4::Align::Center);
        with_other.set_focus_on_click(false);
        with_other.set_margin_end(6);
        {
            let row = hbox(8);
            row.append(&gtk4::Label::new(Some("Abrir con")));
            row.append(&Glyph::new("down", 14));
            with_other.set_child(Some(&row));
            let slot = slot.clone();
            with_other.connect_clicked(move |b| {
                if let Some(v) = &*slot.borrow() {
                    acts::open_with(&v.0.win, b, v.current_paths());
                }
            });
        }
        head.append(&with_other);
        head.append(&win.buttons());

        // The arrows over the picture
        let over = gtk4::Overlay::new();
        over.set_child(Some(&stage));
        let turners = [("left", "Anterior", gtk4::Align::Start, -1), ("right", "Siguiente", gtk4::Align::End, 1)].map(|(icon, tip, side, by)| {
            let b = look::tool(icon, tip);
            b.remove_css_class("tool");
            b.add_css_class("turn");
            b.set_halign(side);
            b.set_valign(gtk4::Align::Center);
            let slot = slot.clone();
            b.connect_clicked(move |_| {
                let me = slot.borrow().clone();
                if let Some(v) = me {
                    v.step(by);
                }
            });
            over.add_overlay(&b);
            b
        });
        let slide_bar = hbox(2);
        slide_bar.add_css_class("over");
        slide_bar.set_halign(gtk4::Align::Center);
        slide_bar.set_valign(gtk4::Align::End);
        slide_bar.set_margin_bottom(26);
        slide_bar.set_visible(false);
        slide_bar.append(&button("left", "Anterior", |v| v.step(-1)));
        let slide_play = button("pause", "Pausa (Espacio)", |v| v.pause_slides());
        slide_bar.append(&slide_play);
        slide_bar.append(&button("right", "Siguiente", |v| v.step(1)));
        slide_bar.append(&look::bar());
        let options = look::tool("options", "Opciones de la presentación");
        {
            let slot = slot.clone();
            options.connect_clicked(move |b| {
                let me = slot.borrow().clone();
                if let Some(v) = me {
                    v.slide_options(b);
                }
            });
        }
        slide_bar.append(&options);
        slide_bar.append(&button("close", "Terminar (Esc)", |v| v.stop_slides()));
        over.add_overlay(&slide_bar);

        // Around the picture
        let info = Info::new(win);
        let info_box = gtk4::Revealer::new();
        info_box.set_transition_type(gtk4::RevealerTransitionType::SlideLeft);
        info_box.set_transition_duration(160);
        info_box.set_child(Some(info.widget()));
        info_box.set_hexpand(false);
        let middle = hbox(0);
        middle.append(&over);
        middle.append(&info_box);
        middle.set_vexpand(true);
        let strip = Strip::new(win.thumbs(), {
            let slot = slot.clone();
            move |n| {
                let me = slot.borrow().clone();
                if let Some(v) = me {
                    v.go(n);
                }
            }
        });
        let strip_box = gtk4::Revealer::new();
        strip_box.set_transition_type(gtk4::RevealerTransitionType::SlideUp);
        strip_box.set_transition_duration(160);
        strip_box.set_child(Some(&strip));

        // Status bar
        let foot = hbox(0);
        foot.add_css_class("foot");
        foot.append(&button("strip", "Tira de imágenes (F)", |v| v.toggle_strip()));
        foot.append(&button("slides", "Presentación (F5)", |v| v.start_slides()));
        let facts = [("", ""), ("size", "Tamaño de la imagen"), ("disk", "Lo que ocupa el archivo")].map(|(icon, tip)| {
            let row = hbox(5);
            row.add_css_class("fact");
            if !icon.is_empty() {
                row.append(&Glyph::new(icon, 15));
                foot.append(&look::bar());
            }
            let l = look::text("", "");
            l.set_tooltip_text(Some(tip).filter(|t| !t.is_empty()));
            row.append(&l);
            foot.append(&row);
            l
        });
        let center = hbox(2);
        center.set_hexpand(true);
        center.set_halign(gtk4::Align::Center);
        let star = button("star", "Favorita (L)", |v| v.toggle_star());
        center.append(&star);
        let info_button = button("info", "Información (Alt+Entrar)", |v| v.toggle_info());
        center.append(&info_button);
        let scan = button("scan", "Copiar el texto de la imagen", |v| {
            if let Some(p) = v.current() {
                acts::read_text(&v.0.win, &p);
            }
        });
        center.append(&scan);
        let pause = button("pause", "Pausar la animación (K)", |v| v.pause());
        pause.set_visible(false);
        center.append(&pause);
        foot.append(&center);
        let zooms = hbox(0);
        zooms.append(&button("fit", "Ajustar a la ventana (Ctrl+0)", |v| {
            let fits = v.0.canvas.mode() == Mode::Fit;
            v.0.canvas.set_mode(if fits { Mode::Fill } else { Mode::Fit });
        }));
        let percent = gtk4::Label::new(Some("100%"));
        let percent_button = gtk4::Button::new();
        percent_button.add_css_class("percent");
        percent_button.set_valign(gtk4::Align::Center);
        percent_button.set_focus_on_click(false);
        percent_button.set_hexpand(false);
        {
            let row = hbox(6);
            percent.set_hexpand(true);
            row.append(&percent);
            row.append(&Glyph::new("down", 13));
            percent_button.set_child(Some(&row));
            let slot = slot.clone();
            percent_button.connect_clicked(move |b| {
                let me = slot.borrow().clone();
                if let Some(v) = me {
                    zoom_menu(&v.0.canvas, b);
                }
            });
        }
        zooms.append(&percent_button);
        zooms.append(&button("minus", "Alejar (Ctrl+-)", |v| v.0.canvas.step(-1.0, None)));
        zooms.append(&zoom_slider(&canvas));
        zooms.append(&button("plus", "Acercar (Ctrl++)", |v| v.0.canvas.step(1.0, None)));
        foot.append(&zooms);
        foot.append(&look::bar());
        let full_button = button("full", "Pantalla completa (F11)", |v| v.toggle_full());
        foot.append(&full_button);

        let body = vbox(0);
        body.append(&middle);
        body.append(&strip_box);
        body.append(&foot);
        let settings = win.settings();
        strip_box.set_reveal_child(settings.strip);
        info_box.set_reveal_child(settings.info);
        canvas.set_wheel_turns_pages(settings.wheel_turns_pages);

        let me = Self(Rc::new(Inner {
            win: win.clone(),
            head,
            body,
            title,
            stage,
            canvas,
            video: OnceCell::new(),
            compare,
            note,
            others: RefCell::default(),
            strip,
            strip_box,
            info,
            info_box,
            foot,
            facts,
            percent,
            star,
            full_button,
            only_pictures: vec![edit.upcast(), rotate.upcast(), print.upcast(), scan.upcast(), zooms.upcast()],
            turners,
            list: RefCell::default(),
            at: Cell::new(0),
            ready: RefCell::default(),
            now: RefCell::default(),
            turn: Cell::new(0),
            player: RefCell::default(),
            due: Cell::new(None),
            waiting: RefCell::default(),
            speed: Cell::new(1.0),
            paused: Cell::new(false),
            pause,
            sharpening: Cell::new(false),
            folder: RefCell::default(),
            looking: Cell::new(false),
            slides: Cell::new(false),
            slide_turn: Cell::new(0),
            slide_bar,
            slide_play,
            awake: RefCell::default(),
            hide_turn: Cell::new(0),
            pointer: Cell::new((0.0, 0.0)),
        }));
        *slot.borrow_mut() = Some(me.clone());
        me.set_background(settings.background);
        me.listen(&over);
        me
    }

    pub fn head(&self) -> &gtk4::Box {
        &self.0.head
    }

    pub fn body(&self) -> &gtk4::Box {
        &self.0.body
    }

    pub fn focus(&self) {
        self.0.canvas.set_focusable(true);
        self.0.canvas.grab_focus();
    }

    fn listen(&self, over: &gtk4::Overlay) {
        let i = &self.0;
        {
            let me = self.clone();
            i.canvas.connect_changed(move || {
                me.show_zoom();
                me.sharpen();
            });
        }
        {
            let me = self.clone();
            i.canvas.connect_page(move |by| me.step(by));
        }
        // The arrows appear when the pointer is over the picture
        let motion = gtk4::EventControllerMotion::new();
        {
            let me = self.clone();
            motion.connect_motion(move |_, x, y| {
                if me.0.pointer.replace((x, y)) != (x, y) {
                    me.awaken();
                }
            });
        }
        {
            let me = self.clone();
            motion.connect_leave(move |_| {
                for b in &me.0.turners {
                    b.remove_css_class("seen");
                }
            });
        }
        over.add_controller(motion);
        let other = gtk4::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        {
            let me = self.clone();
            other.connect_pressed(move |g, _, x, y| {
                if let Some(w) = g.widget() {
                    me.menu(&w, Some((x, y)));
                }
            });
        }
        over.add_controller(other);
        // The side buttons of the mouse
        let sides = gtk4::GestureClick::builder().button(0).build();
        {
            let me = self.clone();
            sides.connect_pressed(move |g, _, _, _| match g.current_button() {
                8 => me.step(-1),
                9 => me.step(1),
                _ => {}
            });
        }
        over.add_controller(sides);
        // Dragging the picture out of the window gives the file
        let drag = gtk4::DragSource::builder().actions(gdk::DragAction::COPY).build();
        {
            let me = self.clone();
            drag.connect_prepare(move |d, _, _| {
                if me.0.canvas.overflows() || !me.0.others.borrow().is_empty() {
                    return None;
                }
                let path = me.current()?;
                if let Some(t) = me.0.canvas.texture() {
                    d.set_icon(Some(&super::grid::shrunk(&t, 110.0)), -12, -12);
                }
                Some(super::grid::files_to_give(&[path]))
            });
        }
        i.canvas.add_controller(drag);
        {
            let me = self.clone();
            i.win.win().connect_fullscreened_notify(move |w| {
                let full = w.is_fullscreen();
                look::set_icon(&me.0.full_button, if full { "unfull" } else { "full" });
                if !full && me.0.slides.get() {
                    me.stop_slides();
                }
                me.arrange_full();
            });
        }
        {
            // Nobody sees it: it waits
            let me = self.clone();
            i.win.win().connect_suspended_notify(move |w| {
                if !w.is_suspended() {
                    me.0.due.set(None);
                    me.next_frame(me.0.turn.get());
                }
            });
        }
        i.win.thumbs().connect_ready({
            // A first look while the whole picture is read
            let me = self.clone();
            move || {
                if me.0.now.borrow().is_none() && me.0.canvas.texture().is_none() {
                    me.preview();
                }
            }
        });
    }

    // ---------------------------------------------------------------- list

    pub fn current(&self) -> Option<PathBuf> {
        self.0.list.borrow().get(self.0.at.get()).map(|i| i.path.clone())
    }

    pub fn current_paths(&self) -> Vec<PathBuf> {
        self.current().into_iter().collect()
    }

    fn item(&self) -> Option<Item> {
        self.0.list.borrow().get(self.0.at.get()).cloned()
    }

    /// Its folder comes along, in the usual order.
    pub fn open_file(&self, file: &Path) {
        let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
        let Some(item) = Item::read(&file) else {
            // Something without a known extension may be a picture too
            let known = std::fs::metadata(&file).ok().map(|m| Item { path: file.clone(), kind: Kind::Picture, changed: 0, size: m.len() });
            return match known {
                Some(i) => self.open_these(vec![i], 0),
                None => self.nothing("Ese archivo ya no existe"),
            };
        };
        self.end_compare();
        *self.0.list.borrow_mut() = vec![item.clone()];
        self.0.at.set(0);
        self.0.strip.set(vec![item.clone()], 0);
        self.show();
        let Some(folder) = file.parent().map(Path::to_path_buf) else { return };
        self.watch(&folder);
        let (order, backwards) = (self.0.win.settings().order, self.0.win.settings().backwards);
        let me = self.clone();
        background(
            move || {
                let mut all = files::list(&folder, false);
                files::sort(&mut all, order, backwards);
                all
            },
            move |all| {
                // Something else may have been opened meanwhile
                if me.current().as_ref() == Some(&item.path) && all.iter().any(|i| i.path == item.path) {
                    me.replace_list(all);
                }
            },
        );
    }

    /// Exactly these, in this order: what the gallery was showing.
    pub fn open_these(&self, items: Vec<Item>, at: usize) {
        self.end_compare();
        *self.0.folder.borrow_mut() = None;
        if items.is_empty() {
            return self.nothing("Aquí no hay imágenes");
        }
        self.0.at.set(at.min(items.len() - 1));
        *self.0.list.borrow_mut() = items.clone();
        self.0.strip.set(items, self.0.at.get());
        self.show();
    }

    fn replace_list(&self, all: Vec<Item>) {
        let now = self.current();
        let at = all.iter().position(|i| Some(&i.path) == now.as_ref());
        let lost = at.is_none();
        let at = at.unwrap_or(self.0.at.get().min(all.len().saturating_sub(1)));
        let before = self.item();
        *self.0.list.borrow_mut() = all.clone();
        self.0.at.set(at);
        self.0.strip.set(all, at);
        if self.0.list.borrow().is_empty() {
            self.nothing("Ya no quedan imágenes en esta carpeta");
        } else if lost || self.item() != before {
            self.show();
        } else {
            self.ahead();
            self.show_turners();
        }
    }

    /// The folder may have changed.
    pub fn look_again(&self) {
        let list: Vec<Item> = match &*self.0.folder.borrow() {
            Some((f, _)) => {
                let mut all = files::list(f, false);
                files::sort(&mut all, self.0.win.settings().order, self.0.win.settings().backwards);
                all
            }
            None => self.0.list.borrow().iter().filter_map(|i| Item::read(&i.path)).collect(),
        };
        self.replace_list(list);
    }

    fn watch(&self, folder: &Path) {
        if self.0.folder.borrow().as_ref().is_some_and(|f| f.0 == folder) {
            return;
        }
        *self.0.folder.borrow_mut() = None;
        if let Ok(m) = gio::File::for_path(folder).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
            let me = self.clone();
            m.connect_changed(move |_, _, _, _| {
                if me.0.looking.replace(true) {
                    return;
                }
                let me = me.clone();
                // Whoever is writing may need a moment
                glib::timeout_add_local_once(Duration::from_millis(600), move || {
                    me.0.looking.set(false);
                    if me.0.win.page() == super::window::Page::Viewer && me.0.others.borrow().is_empty() {
                        me.look_again();
                    }
                });
            });
            *self.0.folder.borrow_mut() = Some((folder.to_path_buf(), m));
        }
    }

    pub fn step(&self, by: i32) {
        let n = self.0.list.borrow().len() as i32;
        if n < 2 {
            return;
        }
        if self.0.slides.get() && self.0.win.settings().slide_shuffle && by > 0 {
            let jump = 1 + glib::random_int_range(0, n - 1);
            return self.go(((self.0.at.get() as i32 + jump) % n) as usize);
        }
        self.go((self.0.at.get() as i32 + by).rem_euclid(n) as usize);
    }

    pub fn go(&self, n: usize) {
        if n >= self.0.list.borrow().len() {
            return;
        }
        self.end_compare();
        self.0.at.set(n);
        self.0.strip.set_now(n);
        self.show();
        if self.0.slides.get() {
            self.next_slide();
        }
    }

    // ------------------------------------------------------------- showing

    fn nothing(&self, words: &str) {
        let i = &self.0;
        i.turn.set(i.turn.get() + 1);
        i.now.take();
        self.stop_moving();
        i.canvas.show(None, (1, 1), false, false, Duration::ZERO);
        i.note.set_text(words);
        i.stage.set_visible_child_name("note");
        i.title.set_text(&self.current().map(|p| files::name_of(&p)).unwrap_or_default());
        i.facts.iter().for_each(|f| f.set_text(""));
        i.info.clear();
        self.show_turners();
    }

    fn show(&self) {
        let Some(item) = self.item() else { return };
        let i = &self.0;
        let turn = i.turn.get() + 1;
        i.turn.set(turn);
        i.player.take();
        i.pause.set_visible(false);
        i.title.set_text(&item.name());
        i.win.win().set_title(Some(&format!("{} — Fotos", item.name())));
        self.show_turners();
        self.show_notes();
        i.win.change_settings(|s| s.remember(&item.path));
        let video = item.kind == Kind::Video;
        i.only_pictures.iter().for_each(|w| w.set_sensitive(!video));
        if video {
            i.now.take();
            i.canvas.show(None, (1, 1), false, false, Duration::ZERO);
            self.video().set_file(Some(&gio::File::for_path(&item.path)));
            i.stage.set_visible_child_name("video");
            i.facts[0].set_text(&decode::extension(&item.path).to_uppercase());
            i.facts[1].set_text("Video");
            i.facts[2].set_text(&files::size_text(item.size));
            i.info.show(&item, None);
            return;
        }
        if let Some(v) = i.video.get() {
            v.set_file(None::<&gio::File>);
        }
        let known = i.ready.borrow().iter().find(|r| r.path == item.path && r.changed == item.changed).cloned();
        if let Some(r) = known {
            self.present(r, &item);
            return;
        }
        let same = i.now.borrow().as_ref().is_some_and(|r| r.path == item.path);
        i.now.take();
        if !same {
            i.canvas.show(None, (1, 1), false, false, Duration::ZERO);
            self.preview();
        }
        let me = self.clone();
        let path = item.path.clone();
        let done = move |result: Result<Ready, String>| {
            // Another one was asked for before this one was ready
            if me.0.turn.get() != turn {
                return;
            }
            match result {
                Ok(r) => me.present(Rc::new(Ready { changed: item.changed, ..r }), &item),
                Err(why) => me.nothing(&why),
            }
        };
        let least = self.least();
        match started(&path) {
            // It has been opening since before there was a window, and now it is almost always ready
            Some(thread) => {
                let until = Instant::now() + Duration::from_millis(60);
                while !thread.is_finished() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(1));
                }
                if thread.is_finished() {
                    return done(thread.join().unwrap_or_else(|_| Err("No se pudo abrir".into())));
                }
                background(move || thread.join().unwrap_or_else(|_| Err("No se pudo abrir".into())), done);
            }
            None => background(move || prepare(&path, Some(least)), done),
        }
    }

    /// Longest side that is worth having to see it whole.
    fn least(&self) -> usize {
        let i = &self.0;
        let c = &i.canvas;
        let screen = i.win.win().surface().and_then(|s| gtk4::prelude::WidgetExt::display(i.win.win()).monitor_at_surface(&s)).map(|m| m.geometry());
        let sides = [c.width(), c.height(), screen.map_or(0, |g| g.width().max(g.height()))];
        let most = sides.into_iter().max().filter(|m| *m > 100).unwrap_or(START as i32);
        (most as f64 * i.win.win().surface().map_or(1.0, |s| s.scale())) as usize
    }

    /// From this close the picture has more to show than what was opened.
    fn sharpen(&self) {
        let i = &self.0;
        let now = i.now.borrow().clone();
        let Some(r) = now.filter(|r| r.partial && !i.sharpening.get()) else { return };
        if i.canvas.zoom() <= r.texture.width() as f64 / r.natural.0.max(1) as f64 * 1.05 {
            return;
        }
        i.sharpening.set(true);
        let (me, path) = (self.clone(), r.path.clone());
        background(move || prepare(&path, None), move |whole| {
            me.0.sharpening.set(false);
            let Ok(whole) = whole else { return };
            let same = me.0.now.borrow().as_ref().is_some_and(|n| Rc::ptr_eq(n, &r));
            if !same {
                // It may be another one that needs it
                return me.sharpen();
            }
            let whole = Rc::new(Ready { changed: r.changed, partial: false, ..whole });
            me.0.canvas.sharpen(whole.texture.clone());
            let mut ready = me.0.ready.borrow_mut();
            ready.retain(|x| x.path != whole.path);
            ready.push(whole.clone());
            *me.0.now.borrow_mut() = Some(whole);
        });
    }

    fn video(&self) -> &gtk4::Video {
        self.0.video.get_or_init(|| {
            let v = gtk4::Video::new();
            v.set_autoplay(true);
            self.0.stage.add_named(&v, Some("video"));
            v
        })
    }

    fn stop_moving(&self) {
        self.0.player.take();
        self.0.pause.set_visible(false);
        if let Some(v) = self.0.video.get() {
            v.set_file(None::<&gio::File>);
        }
    }

    /// The small copy, stretched, until the real one arrives.
    fn preview(&self) {
        let Some(item) = self.item().filter(|i| i.kind == Kind::Picture) else { return };
        if let Some(t) = self.0.win.thumbs().get(&item.path) {
            let size = decode::size_of(&item.path).unwrap_or((t.width() as u32 * 4, t.height() as u32 * 4));
            self.0.canvas.show(Some(t), (size.0 as usize, size.1 as usize), false, false, Duration::ZERO);
            self.0.stage.set_visible_child_name("picture");
        }
    }

    fn present(&self, r: Rc<Ready>, item: &Item) {
        let i = &self.0;
        // Same picture with another content: from the editor, or another program
        let keep = i.now.borrow().as_ref().is_some_and(|n| n.path == r.path && n.natural == r.natural);
        let fade = if i.slides.get() { Duration::from_millis(600) } else { Duration::ZERO };
        i.canvas.show(Some(r.texture.clone()), r.natural, r.alpha, keep, fade);
        i.stage.set_visible_child_name("picture");
        i.facts[0].set_text(&r.format);
        i.facts[1].set_text(&format!("{} x {}", r.natural.0, r.natural.1));
        i.facts[2].set_text(&files::size_text(item.size));
        i.info.show(item, Some(&r));
        {
            let mut ready = i.ready.borrow_mut();
            ready.retain(|x| x.path != r.path);
            ready.push(r.clone());
        }
        let animated = r.animated;
        *i.now.borrow_mut() = Some(r);
        i.pause.set_visible(animated);
        i.canvas.set_moving(animated);
        if animated {
            *i.player.borrow_mut() = Some(Player::new(&item.path));
            i.due.set(None);
            self.set_paused(false);
        }
        self.sharpen();
        self.ahead();
    }

    /// Each frame ends when it has to, no matter how long drawing it took. The ones that are late are skipped.
    fn next_frame(&self, turn: u32) {
        let i = &self.0;
        // Only one waits at a time
        if let Some(w) = i.waiting.take() {
            w.remove();
        }
        if i.turn.get() != turn || i.paused.get() || i.win.win().is_suspended() {
            return;
        }
        let now = Instant::now();
        let mut due = i.due.get().unwrap_or(now);
        // It was stopped, or this computer cannot go that fast: from here on
        if now.saturating_duration_since(due) > Duration::from_millis(400) {
            due = now;
        }
        let mut show = None;
        let wait = loop {
            let next = i.player.borrow_mut().as_mut().map(Player::next);
            match next {
                Some(motion::Turn::Ready(f)) => {
                    due += f.lasts.div_f64(i.speed.get());
                    show = Some(f.texture);
                    if due > now {
                        break Some(due - now);
                    }
                }
                Some(motion::Turn::NotYet) => break Some(Duration::from_millis(3)),
                _ => break None,
            }
        };
        i.due.set(Some(due));
        if let Some(t) = show {
            i.canvas.sharpen(t);
        }
        if let Some(wait) = wait {
            let me = self.clone();
            let id = glib::timeout_add_local_full(wait, glib::Priority::DEFAULT, move || {
                me.0.waiting.take();
                me.next_frame(turn);
                glib::ControlFlow::Break
            });
            i.waiting.replace(Some(id));
        }
    }

    fn pause(&self) {
        if self.0.player.borrow().is_some() {
            self.set_paused(!self.0.paused.get());
        }
    }

    fn set_paused(&self, on: bool) {
        let i = &self.0;
        i.paused.set(on);
        look::set_icon(&i.pause, if on { "play" } else { "pause" });
        i.pause.set_tooltip_text(Some(if on { "Seguir (K)" } else { "Pausar la animación (K)" }));
        if !on {
            i.due.set(None);
            self.next_frame(i.turn.get());
        }
    }

    /// Opens the ones beside, so that passing to them is immediate.
    fn ahead(&self) {
        let i = &self.0;
        let list = i.list.borrow();
        let n = list.len();
        let at = i.at.get();
        let near: Vec<Item> = if n > 1 { vec![list[(at + 1) % n].clone(), list[(at + n - 1) % n].clone()] } else { Vec::new() };
        drop(list);
        let now = self.current();
        let weight = |r: &Ready| r.texture.width() as usize * r.texture.height() as usize * 4;
        {
            let mut ready = i.ready.borrow_mut();
            ready.retain(|r| Some(&r.path) == now.as_ref() || near.iter().any(|x| x.path == r.path));
            let mut total = 0;
            ready.retain(|r| {
                total += if Some(&r.path) == now.as_ref() { 0 } else { weight(r) };
                Some(&r.path) == now.as_ref() || total <= AHEAD
            });
        }
        let turn = i.turn.get();
        for item in near.into_iter().filter(|x| x.kind == Kind::Picture && x.size < 40 << 20) {
            if i.ready.borrow().iter().any(|r| r.path == item.path && r.changed == item.changed) {
                continue;
            }
            // Only if it stays here for a moment
            let me = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(120), move || {
                if me.0.turn.get() != turn {
                    return;
                }
                let again = me.clone();
                let path = item.path.clone();
                let least = me.least();
                background(
                    move || {
                        // A photo comes smaller than it is
                        let fits = |(w, h): (u32, u32)| (w as usize * h as usize * 4) < AHEAD / 2;
                        let fits = decode::is_photo(&path) || decode::size_of(&path).is_none_or(fits);
                        fits.then(|| prepare(&path, Some(least)).ok()).flatten()
                    },
                    move |r| {
                        if let Some(r) = r.filter(|r| again.is_near(&r.path)) {
                            let mut ready = again.0.ready.borrow_mut();
                            ready.retain(|x| x.path != r.path);
                            ready.push(Rc::new(Ready { changed: item.changed, ..r }));
                        }
                    },
                );
            });
        }
    }

    fn is_near(&self, path: &Path) -> bool {
        let list = self.0.list.borrow();
        let (n, at) = (list.len(), self.0.at.get());
        n > 0 && [at, (at + 1) % n, (at + n - 1) % n].iter().any(|k| list[*k].path == path)
    }

    /// If it is all there.
    pub fn texture_of(&self, path: &Path) -> Option<gdk::Texture> {
        self.0.now.borrow().as_ref().filter(|r| r.path == path && !r.partial).map(|r| r.texture.clone())
    }

    pub fn size_of(&self, path: &Path) -> Option<(usize, usize)> {
        self.0.now.borrow().as_ref().filter(|r| r.path == path).map(|r| r.natural)
    }

    /// Nobody is looking: nothing moves, sounds or takes memory.
    pub fn rest(&self) {
        let i = &self.0;
        i.turn.set(i.turn.get() + 1);
        self.stop_moving();
        i.ready.borrow_mut().clear();
        i.now.take();
        i.canvas.show(None, (1, 1), false, false, Duration::ZERO);
        self.end_compare();
        self.stop_slides();
        if i.win.is_full() {
            i.win.set_full(false);
        }
    }

    fn show_turners(&self) {
        let some = self.0.list.borrow().len() > 1;
        self.0.turners.iter().for_each(|b| b.set_visible(some));
    }

    // ---------------------------------------------------------------- zoom

    fn show_zoom(&self) {
        let i = &self.0;
        i.percent.set_text(&percent_text(i.canvas.zoom()));
    }

    // --------------------------------------------------------------- notes

    /// Stars and labels, that may have changed.
    pub fn show_notes(&self) {
        let Some(p) = self.current() else { return };
        let on = meta::rating(&p) >= meta::FAVOURITE;
        look::set_icon(&self.0.star, if on { "star-on" } else { "star" });
        if on {
            self.0.star.add_css_class("on");
        } else {
            self.0.star.remove_css_class("on");
        }
        self.0.info.show_notes(&p);
    }

    fn toggle_star(&self) {
        if let Some(p) = self.current() {
            let on = meta::rating(&p) >= meta::FAVOURITE;
            acts::set_stars(&self.0.win, &[p], if on { 0 } else { meta::FAVOURITE });
        }
    }

    // ------------------------------------------------------------- actions

    fn edit(&self) {
        if let Some(i) = self.item().filter(|i| i.kind == Kind::Picture) {
            self.0.win.edit(&i.path, false);
        }
    }

    fn rotate(&self, how: Turn) {
        if self.item().is_some_and(|i| i.kind == Kind::Picture) {
            acts::turn(&self.0.win, self.current_paths(), how);
        }
    }

    fn trash(&self, for_good: bool) {
        if for_good {
            acts::delete(&self.0.win, self.current_paths());
        } else {
            acts::trash(&self.0.win, self.current_paths());
        }
    }

    fn toggle_strip(&self) {
        let on = !self.0.strip_box.reveals_child();
        self.0.strip_box.set_reveal_child(on);
        self.0.win.change_settings(|s| s.strip = on);
    }

    fn toggle_info(&self) {
        let on = !self.0.info_box.reveals_child();
        self.0.info_box.set_reveal_child(on);
        self.0.win.change_settings(|s| s.info = on);
    }

    fn set_background(&self, b: Background) {
        let i = &self.0;
        for (class, on) in [("dark-stage", b == Background::Black), ("light-stage", b == Background::White)] {
            if on {
                i.stage.add_css_class(class);
            } else {
                i.stage.remove_css_class(class);
            }
        }
        i.canvas.set_checks(b != Background::White && b != Background::Black);
        i.win.change_settings(|s| s.background = b);
    }

    fn menu(&self, over: &impl IsA<gtk4::Widget>, at: Option<(f64, f64)>) {
        let paths = self.current_paths();
        if paths.is_empty() {
            return;
        }
        let win = &self.0.win;
        let act = |run: fn(&Viewer)| {
            let me = self.clone();
            move || run(&me)
        };
        let picture = self.item().is_some_and(|i| i.kind == Kind::Picture);
        let mut e = Vec::new();
        if picture {
            e.push(entry("edit", "Editar", "Ctrl+E", act(|v| v.edit())));
            e.push(entry("rotate-left", "Girar a la izquierda", "Ctrl+Mayús+R", act(|v| v.rotate(Turn::Left))));
            e.push(entry("mirror", "Voltear", "", act(|v| v.rotate(Turn::Mirror))));
            e.push(entry("compare", "Comparar con la siguiente", "", act(|v| v.compare_next())));
            if self.0.player.borrow().is_some() {
                let me = self.clone();
                let over = over.clone().upcast::<gtk4::Widget>();
                e.push(entry("play", "Velocidad de la animación…", "", move || me.speed_menu(&over, at)));
            }
            e.push(divider(""));
        }
        e.extend(acts::common(win, paths));
        e.push(divider(""));
        let me = self.clone();
        let over_w = over.clone().upcast::<gtk4::Widget>();
        e.push(entry("sun", "Fondo y rueda del mouse…", "", move || me.look_menu(&over_w, at)));
        e.push(entry("trash", "Mover a la papelera", "Supr", act(|v| v.trash(false))));
        look::menu(over, at, e);
    }

    fn speed_menu(&self, over: &gtk4::Widget, at: Option<(f64, f64)>) {
        let now = self.0.speed.get();
        let speeds = [(0.25, "Un cuarto"), (0.5, "La mitad"), (1.0, "Normal"), (1.5, "Una vez y media"), (2.0, "El doble")];
        let e = speeds.map(|(k, name)| {
            let me = self.clone();
            choice(name, now == k, move || {
                me.0.speed.set(k);
                me.set_paused(false);
            })
        });
        look::menu(over, at, e.into());
    }

    fn look_menu(&self, over: &gtk4::Widget, at: Option<(f64, f64)>) {
        let now = self.0.win.settings();
        let mut e = vec![divider("Fondo")];
        for (b, name) in [(Background::Auto, "Automático"), (Background::Black, "Negro"), (Background::White, "Blanco"), (Background::Checks, "Cuadros en lo transparente")] {
            let me = self.clone();
            e.push(choice(name, now.background == b, move || me.set_background(b)));
        }
        e.push(divider("La rueda del mouse"));
        for (on, name) in [(false, "Acerca y aleja"), (true, "Pasa a otra imagen (con Ctrl acerca)")] {
            let me = self.clone();
            e.push(choice(name, now.wheel_turns_pages == on, move || {
                me.0.canvas.set_wheel_turns_pages(on);
                me.0.win.change_settings(|s| s.wheel_turns_pages = on);
            }));
        }
        look::menu(over, at, e);
    }

    // ------------------------------------------------------------- compare

    fn compare_next(&self) {
        let (list, at) = (self.0.list.borrow().clone(), self.0.at.get());
        let next = (1..list.len()).map(|k| &list[(at + k) % list.len()]).find(|i| i.kind == Kind::Picture);
        match next {
            Some(n) => self.compare(vec![list[at].path.clone(), n.path.clone()]),
            None => self.0.win.toast("No hay otra imagen para comparar"),
        }
    }

    /// Several beside each other. What is done to one is done to all.
    pub fn compare(&self, paths: Vec<PathBuf>) {
        let paths: Vec<PathBuf> = paths.into_iter().take(6).collect();
        self.end_compare();
        let columns = match paths.len() {
            0 | 1 => return,
            2..=3 => paths.len(),
            4 => 2,
            _ => 3,
        };
        let moving = Rc::new(Cell::new(false));
        let mut all = Vec::new();
        for (n, path) in paths.iter().enumerate() {
            let c = Canvas::new(4.0);
            c.set_map(false);
            let over = gtk4::Overlay::new();
            over.set_child(Some(&c));
            let name = look::cut(&files::name_of(path), "over");
            name.set_halign(gtk4::Align::Center);
            name.set_valign(gtk4::Align::End);
            name.set_margin_bottom(8);
            over.add_overlay(&name);
            self.0.compare.attach(&over, (n % columns) as i32, (n / columns) as i32, 1, 1);
            all.push(c.clone());
            let path = path.clone();
            background(move || prepare(&path, None), move |r| {
                if let Ok(r) = r {
                    c.show(Some(r.texture), r.natural, r.alpha, false, Duration::ZERO);
                }
            });
        }
        for c in &all {
            let (me, from, moving) = (self.clone(), c.downgrade(), moving.clone());
            c.connect_changed(move || {
                let Some(from) = from.upgrade().filter(|_| !moving.replace(true)) else { return };
                for other in me.0.others.borrow().iter().filter(|o| **o != from) {
                    other.follow(&from);
                }
                moving.set(false);
            });
        }
        *self.0.others.borrow_mut() = all;
        self.0.title.set_text(&format!("Comparando {} imágenes", paths.len()));
        self.0.stage.set_visible_child_name("compare");
    }

    fn end_compare(&self) -> bool {
        if self.0.others.take().is_empty() {
            return false;
        }
        while let Some(c) = self.0.compare.first_child() {
            self.0.compare.remove(&c);
        }
        if let Some(i) = self.item() {
            self.0.title.set_text(&i.name());
            self.0.stage.set_visible_child_name(if i.kind == Kind::Video { "video" } else { "picture" });
        }
        true
    }

    // ---------------------------------------------------------- full screen

    fn toggle_full(&self) {
        self.0.win.set_full(!self.0.win.is_full());
    }

    fn arrange_full(&self) {
        let i = &self.0;
        let full = i.win.is_full();
        i.canvas.set_margin(if full { 0.0 } else { 10.0 });
        if full {
            i.stage.add_css_class("dark-stage");
        } else {
            let b = i.win.settings().background;
            self.set_background(b);
        }
        let slides = i.slides.get();
        let s = i.win.settings();
        i.info_box.set_reveal_child(s.info && !full);
        i.strip_box.set_reveal_child(s.strip && !full);
        i.foot.set_visible(!full || !slides);
        i.slide_bar.set_visible(slides);
        self.awaken();
    }

    /// The pointer moved: what was hidden comes back, and goes away after a while.
    fn awaken(&self) {
        let i = &self.0;
        i.turners.iter().for_each(|b| b.add_css_class("seen"));
        let full = i.win.is_full();
        i.stage.set_cursor_from_name(None);
        if full && i.slides.get() {
            i.slide_bar.set_visible(true);
        } else if full {
            i.foot.set_visible(true);
        }
        let turn = i.hide_turn.get() + 1;
        i.hide_turn.set(turn);
        if !full {
            return;
        }
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(2200), move || {
            let i = &me.0;
            if i.hide_turn.get() != turn || !i.win.is_full() {
                return;
            }
            i.turners.iter().for_each(|b| b.remove_css_class("seen"));
            i.foot.set_visible(false);
            i.slide_bar.set_visible(false);
            i.stage.set_cursor_from_name(Some("none"));
        });
    }

    // --------------------------------------------------------- presentation

    pub fn start_slides(&self) {
        let i = &self.0;
        if i.slides.get() || i.list.borrow().len() < 2 {
            if i.list.borrow().len() < 2 {
                i.win.toast("Hace falta más de una imagen");
            }
            return;
        }
        i.slides.set(true);
        look::set_icon(&i.slide_play, "pause");
        i.win.set_full(true);
        let app = gtk4::Application::builder().application_id(super::APP_ID).flags(gio::ApplicationFlags::NON_UNIQUE).build();
        if app.register(gio::Cancellable::NONE).is_ok() {
            app.add_window(i.win.win());
            let ticket = app.inhibit(Some(i.win.win()), gtk4::ApplicationInhibitFlags::IDLE, Some("Presentación"));
            *i.awake.borrow_mut() = Some((app, ticket));
        }
        self.next_slide();
    }

    fn next_slide(&self) {
        let i = &self.0;
        let turn = i.slide_turn.get() + 1;
        i.slide_turn.set(turn);
        let me = self.clone();
        let wait = Duration::from_millis((i.win.settings().slide_seconds * 1000.0) as u64);
        glib::timeout_add_local_once(wait, move || {
            let i = &me.0;
            if !i.slides.get() || i.slide_turn.get() != turn {
                return;
            }
            // A video is seen until its end
            let video = i.video.get().and_then(|v| v.media_stream()).filter(|_| me.item().is_some_and(|x| x.kind == Kind::Video));
            if video.is_some_and(|v| v.is_playing() && !v.is_ended()) {
                return me.next_slide();
            }
            let s = i.win.settings();
            if !s.slide_loop && !s.slide_shuffle && i.at.get() + 1 == i.list.borrow().len() {
                return me.stop_slides();
            }
            me.step(1);
        });
    }

    fn pause_slides(&self) {
        let i = &self.0;
        // Nobody waits for a turn that is not the last one
        let paused = i.slide_turn.get() == u32::MAX;
        look::set_icon(&i.slide_play, if paused { "pause" } else { "play" });
        if paused {
            i.slide_turn.set(0);
            self.next_slide();
        } else {
            i.slide_turn.set(u32::MAX);
        }
    }

    fn stop_slides(&self) {
        let i = &self.0;
        if !i.slides.replace(false) {
            return;
        }
        i.slide_turn.set(0);
        if let Some((app, ticket)) = i.awake.take() {
            app.uninhibit(ticket);
            app.remove_window(i.win.win());
        }
        i.slide_bar.set_visible(false);
        i.win.set_full(false);
    }

    fn slide_options(&self, over: &impl IsA<gtk4::Widget>) {
        let s = self.0.win.settings();
        let all = vbox(4);
        all.set_margin_top(8);
        all.set_margin_bottom(8);
        all.set_margin_start(12);
        all.set_margin_end(12);
        all.set_size_request(230, -1);
        let win = self.0.win.clone();
        all.append(&look::Dial::new("Cada", (1.0, 30.0), s.slide_seconds, " s", move |v| win.change_settings(|s| s.slide_seconds = v)).row);
        let win = self.0.win.clone();
        all.append(&look::switch("Volver a empezar", s.slide_loop, move |on| win.change_settings(|s| s.slide_loop = on)));
        let win = self.0.win.clone();
        all.append(&look::switch("Al azar", s.slide_shuffle, move |on| win.change_settings(|s| s.slide_shuffle = on)));
        look::popover(over, &all).popup();
    }

    // ------------------------------------------------------------ keyboard

    pub fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        use gdk::Key as K;
        let control = state.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        let alt = state.contains(gdk::ModifierType::ALT_MASK);
        let i = &self.0;
        let c = &i.canvas;
        let paths = self.current_paths();
        // Only with something on screen
        let one = |run: &dyn Fn(&Path)| {
            if let Some(p) = paths.first() {
                run(p);
            }
        };
        match key {
            K::Escape if i.slides.get() => self.stop_slides(),
            K::Escape if i.win.is_full() => i.win.set_full(false),
            K::Escape if self.end_compare() => {}
            K::Escape => i.win.show_gallery(None),
            K::Return | K::KP_Enter if alt => self.toggle_info(),
            K::Return | K::KP_Enter => self.toggle_full(),
            K::F11 => self.toggle_full(),
            K::f | K::F if control => self.toggle_full(),
            K::f | K::F => self.toggle_strip(),
            K::F5 => self.start_slides(),
            K::space if i.slides.get() => self.pause_slides(),
            K::space if self.item().is_some_and(|x| x.kind == Kind::Video) => {
                if let Some(v) = i.video.get().and_then(|v| v.media_stream()) {
                    v.set_playing(!v.is_playing());
                }
            }
            K::Right | K::Page_Down | K::space => self.step(1),
            K::Left | K::Page_Up | K::BackSpace => self.step(-1),
            K::Up if c.overflows() => c.move_by(0.0, 80.0),
            K::Down if c.overflows() => c.move_by(0.0, -80.0),
            K::Home => self.go(0),
            K::End => self.go(i.list.borrow().len().saturating_sub(1)),
            K::plus | K::equal | K::KP_Add => c.step(1.0, None),
            K::minus | K::KP_Subtract => c.step(-1.0, None),
            K::_0 | K::KP_0 if control => c.set_mode(Mode::Fit),
            K::_1 | K::KP_1 if control => c.zoom_to(1.0, None),
            // One to five stars, and zero
            K::_0 | K::_1 | K::_2 | K::_3 | K::_4 | K::_5 if !alt => {
                let n = key.to_unicode().and_then(|c| c.to_digit(10)).unwrap_or(0) as u8;
                acts::set_stars(&i.win, &paths, n * 2);
            }
            K::Delete | K::KP_Delete => self.trash(shift),
            K::F2 => one(&|p| acts::rename(&i.win, p)),
            K::F7 => acts::send_to_folder(&i.win, paths.clone(), false),
            K::F8 => acts::send_to_folder(&i.win, paths.clone(), true),
            K::e | K::E if control => self.edit(),
            K::r | K::R if control => self.rotate(if shift { Turn::Left } else { Turn::Right }),
            K::p | K::P if control => acts::print(&i.win, paths.clone()),
            K::c | K::C if control && shift => acts::copy_path(&i.win, &paths),
            K::c | K::C if control => acts::copy(&i.win, &paths),
            K::s | K::S if control && shift => acts::convert(&i.win, paths.clone()),
            K::s | K::S if control => acts::resize(&i.win, paths.clone()),
            K::o | K::O if control => acts::choose_folder(&i.win),
            K::l | K::L => self.toggle_star(),
            K::k | K::K => self.pause(),
            _ => return false,
        }
        true
    }
}

fn prepare(path: &Path, least: Option<usize>) -> Result<Ready, String> {
    let Opened { pixels, natural, partial, format, animated, alpha, exif } = decode::open_for(path, least)?;
    // Cards cannot draw anything longer than this
    const LONGEST: usize = 16_000;
    let histogram = Box::new(pixels.histogram());
    let pixels = if pixels.w.max(pixels.h) > LONGEST { pixels.shrunk(LONGEST) } else { pixels };
    let texture = pixels.into_texture().upcast();
    Ok(Ready { path: path.to_path_buf(), changed: 0, texture, natural, format, animated, alpha, exif, histogram, partial })
}

/// Longest side of the screen, until there is a window to ask.
const START: usize = 1920;

type Opening = Option<(PathBuf, JoinHandle<Result<Ready, String>>)>;
static FIRST: Mutex<Opening> = Mutex::new(None);

/// Begins to open the first picture while the program still has nothing on screen.
pub fn start(file: &Path) {
    let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    if decode::kind(&file) == Some(Kind::Picture) {
        let path = file.clone();
        let thread = std::thread::spawn(move || prepare(&path, Some(START)));
        *FIRST.lock().unwrap_or_else(|e| e.into_inner()) = Some((file, thread));
    }
}

fn started(file: &Path) -> Option<JoinHandle<Result<Ready, String>>> {
    let (path, thread) = FIRST.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    (path == file).then_some(thread)
}

pub fn percent_text(zoom: f64) -> String {
    let p = zoom * 100.0;
    if p < 10.0 { format!("{p:.1}%") } else { format!("{p:.0}%") }
}

/// Each step of the slider multiplies: from 2 % to 3200 %.
fn slider_place(zoom: f64) -> f64 {
    (zoom / LEAST).ln() / (MOST / LEAST).ln() * 100.0
}

pub fn zoom_slider(canvas: &Canvas) -> gtk4::Scale {
    let s = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 0.5);
    s.set_draw_value(false);
    s.set_size_request(130, -1);
    s.set_valign(gtk4::Align::Center);
    s.set_margin_start(4);
    s.set_margin_end(4);
    s.set_focus_on_click(false);
    let c = canvas.downgrade();
    s.connect_change_value(move |_, _, v| {
        if let Some(c) = c.upgrade() {
            c.zoom_to(LEAST * (MOST / LEAST).powf(v.clamp(0.0, 100.0) / 100.0), None);
        }
        glib::Propagation::Stop
    });
    let (slider, c) = (s.downgrade(), canvas.downgrade());
    canvas.connect_changed(move || {
        if let (Some(s), Some(c)) = (slider.upgrade(), c.upgrade()) {
            s.set_value(slider_place(c.zoom()));
        }
    });
    s
}

pub fn zoom_menu(canvas: &Canvas, over: &impl IsA<gtk4::Widget>) {
    let mut e = Vec::new();
    for (mode, name) in [(Mode::Fit, "Ajustar a la ventana"), (Mode::Fill, "Llenar la ventana")] {
        let c = canvas.clone();
        e.push(choice(name, canvas.mode() == mode, move || c.set_mode(mode)));
    }
    e.push(divider(""));
    for z in [0.25, 0.5, 1.0, 2.0, 4.0, 8.0] {
        let c = canvas.clone();
        e.push(choice(&percent_text(z), canvas.mode() == Mode::Free && (canvas.zoom() - z).abs() < 0.001, move || c.zoom_to(z, None)));
    }
    look::menu(over, None, e);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slider_goes_by_steps_that_look_equal() {
        assert_eq!((slider_place(LEAST), slider_place(MOST)), (0.0, 100.0));
        let step = slider_place(2.0) - slider_place(1.0);
        assert!((slider_place(8.0) - slider_place(4.0) - step).abs() < 1e-9);
        assert_eq!((percent_text(0.053), percent_text(1.0)), ("5.3%".into(), "100%".into()));
    }
}
