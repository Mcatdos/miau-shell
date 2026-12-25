//! The editor. Nothing touches the file until it is saved: what is kept is what was asked for (sliders,
//! cut, drawings), and the picture is made from the original each time.

use super::acts;
use super::decode;
use super::files;
use super::heal;
use super::icons::Glyph;
use super::look::{self, divider, entry, fold, Dial};
use super::marks::{self, Covers, Kind, Mark, Style, Tool};
use super::meta::{Exif, Turn};
use super::pixels::{self, Adjust, Pixels, FILTERS};
use super::save;
use super::shape::{Area, Geometry};
use super::view::{filter_for, Canvas, Mode, Phase, Placing, Touch};
use super::viewer::{percent_text, zoom_menu, zoom_slider};
use super::window::Window;
use crate::ui::{background, clear, hbox, vbox};
use gtk4::cairo::Matrix;
use gtk4::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Longest side of the copy that is used while a slider moves.
const QUICK: usize = 1500;
/// Steps that can be undone.
const STEPS: usize = 80;

/// A repaired part.
struct Patch {
    x: usize,
    y: usize,
    pixels: Pixels,
}

/// Everything that has been asked for.
#[derive(Clone)]
struct State {
    adjust: Adjust,
    filter: (usize, f32),
    geometry: Geometry,
    marks: Rc<Vec<Mark>>,
    patches: Rc<Vec<Arc<Patch>>>,
    /// How many times bigger or smaller it is saved.
    size: f64,
}

impl Default for State {
    fn default() -> Self {
        Self { adjust: Adjust::default(), filter: (0, 100.0), geometry: Geometry::default(), marks: Rc::default(), patches: Rc::default(), size: 1.0 }
    }
}

impl PartialEq for State {
    fn eq(&self, o: &Self) -> bool {
        let filter = |f: (usize, f32)| if f.0 == 0 { (0, 0.0) } else { f };
        self.adjust == o.adjust
            && filter(self.filter) == filter(o.filter)
            && self.geometry == o.geometry
            && self.marks == o.marks
            && self.size == o.size
            && self.patches.len() == o.patches.len()
            && self.patches.iter().zip(o.patches.iter()).all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Cut,
    Enhance,
    Repair,
    Looks,
    Draw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Repair {
    Object,
    RedEye,
}

/// What the pointer is doing.
enum Doing {
    Nothing,
    /// Which sides of the cut move, and where it was.
    Cutting { side: (i32, i32), from: Area, start: (f64, f64) },
    Drawing(Mark),
    Moving { id: u64, last: (f64, f64), told: bool },
    /// One of the two ends of a shape, or a corner.
    Pulling { id: u64, fixed: (f64, f64) },
    Painting(Vec<(f64, f64)>),
    Erasing,
    Splitting,
}

struct Inner {
    win: Window,
    file: PathBuf,
    head: gtk4::Box,
    body: gtk4::Box,
    canvas: Canvas,
    panel: gtk4::Stack,
    tabs: RefCell<Vec<(Tab, gtk4::Button)>>,
    markup: gtk4::Button,
    compare: gtk4::Button,
    undo_button: gtk4::Button,
    redo_button: gtk4::Button,
    revert: gtk4::Button,
    save_button: gtk4::Button,
    facts: [gtk4::Label; 2],
    dials: RefCell<Vec<(Dial, fn(&State) -> f64)>>,
    tab: Cell<Tab>,
    /// As it is in the file, and with what has been repaired.
    base: RefCell<Option<Arc<Pixels>>>,
    work: RefCell<Option<Arc<Pixels>>>,
    quick: RefCell<Option<Arc<Pixels>>>,
    exif: RefCell<Option<Exif>>,
    natural: Cell<(f64, f64)>,
    alpha: Cell<bool>,
    state: RefCell<State>,
    saved: RefCell<State>,
    undo: RefCell<Vec<State>>,
    redo: RefCell<Vec<State>>,
    last: RefCell<(String, Option<Instant>)>,
    /// What is on screen: its pixels and its turn, which changes with them.
    shown: RefCell<Option<(Arc<Pixels>, gdk::Texture)>>,
    shown_turn: Cell<u64>,
    original: RefCell<Option<gdk::Texture>>,
    working: Cell<bool>,
    again: Cell<bool>,
    calm: Cell<u32>,
    split: Cell<Option<f64>>,
    proportion: Cell<Option<f64>>,
    proportions: RefCell<Vec<(Option<f64>, gtk4::Button)>>,
    looks: RefCell<Vec<gtk4::Button>>,
    looks_box: gtk4::Grid,
    tools: RefCell<Vec<(Tool, gtk4::Button)>>,
    tool: Cell<Tool>,
    style: Cell<Style>,
    style_box: gtk4::Box,
    unit: Cell<f64>,
    selected: Cell<Option<u64>>,
    next_id: Cell<u64>,
    covers: Covers,
    typing: Cell<Option<(u64, usize)>>,
    doing: RefCell<Doing>,
    repair: Cell<Repair>,
    repairs: RefCell<Vec<(Repair, gtk4::Button)>>,
    brush: Cell<f64>,
    busy: gtk4::Spinner,
    healing: Cell<bool>,
    pointer: Cell<Option<(f64, f64)>>,
    ended: Cell<bool>,
}

#[derive(Clone)]
pub struct Editor(Rc<Inner>);

impl Editor {
    pub fn new(win: &Window, file: &Path, drawing: bool) -> Self {
        let slot: Rc<RefCell<Option<Editor>>> = Rc::default();
        let on = |b: &gtk4::Button, run: fn(&Editor)| {
            let slot = slot.clone();
            b.connect_clicked(move |_| {
                let me = slot.borrow().clone();
                if let Some(me) = me {
                    run(&me);
                }
            });
        };
        let button = |icon: &str, tip: &str, run: fn(&Editor)| {
            let b = look::tool(icon, tip);
            on(&b, run);
            b
        };
        let head = hbox(2);
        head.add_css_class("head");
        head.append(&button("back", "Volver sin guardar (Esc)", |e| e.leave()));
        let compare = button("compare", "Comparar con el original", |e| e.toggle_split());
        head.append(&compare);
        let revert = look::wide("", "Revertir", "wide");
        revert.set_tooltip_text(Some("Quitar todos los cambios"));
        on(&revert, |e| e.revert());
        head.append(&revert);
        let undo_button = button("undo", "Deshacer (Ctrl+Z)", |e| e.step(false));
        let redo_button = button("redo", "Rehacer (Ctrl+Mayús+Z)", |e| e.step(true));
        head.append(&undo_button);
        head.append(&redo_button);
        head.append(&look::bar());
        let markup = button("markup", "Dibujar y escribir encima", |e| e.go(if e.0.tab.get() == Tab::Draw { Tab::Cut } else { Tab::Draw }));
        head.append(&markup);
        let title = look::cut(&files::name_of(file), "title");
        title.set_xalign(0.5);
        title.set_hexpand(true);
        head.append(&title);
        let busy = gtk4::Spinner::new();
        busy.set_margin_end(8);
        head.append(&busy);
        head.append(&button("copy", "Copiar el resultado (Ctrl+C)", |e| e.copy()));
        let save_button = gtk4::Button::new();
        save_button.add_css_class("main");
        save_button.set_valign(gtk4::Align::Center);
        save_button.set_focus_on_click(false);
        save_button.set_margin_start(6);
        save_button.set_margin_end(8);
        {
            let row = hbox(8);
            row.append(&gtk4::Label::new(Some("Guardar")));
            row.append(&Glyph::new("down", 13));
            save_button.set_child(Some(&row));
        }
        on(&save_button, |e| e.save_menu());
        head.append(&save_button);
        head.append(&win.buttons());

        let canvas = Canvas::new(16.0);
        canvas.set_focusable(true);
        let side = vbox(0);
        side.add_css_class("panel");
        side.set_size_request(292, -1);
        side.set_hexpand(false);
        let tabs_box = hbox(2);
        tabs_box.set_homogeneous(true);
        tabs_box.set_margin_top(6);
        tabs_box.set_margin_start(8);
        tabs_box.set_margin_end(8);
        tabs_box.set_margin_bottom(4);
        side.append(&tabs_box);
        side.append(&look::line());
        let panel = gtk4::Stack::new();
        panel.set_vexpand(true);
        side.append(&panel);
        let middle = hbox(0);
        middle.append(&canvas);
        middle.append(&side);
        middle.set_vexpand(true);

        let foot = hbox(0);
        foot.add_css_class("foot");
        let facts = ["", "size"].map(|icon| {
            let row = hbox(5);
            row.add_css_class("fact");
            if !icon.is_empty() {
                foot.append(&look::bar());
                row.append(&Glyph::new(icon, 15));
            }
            let l = look::text("", "");
            row.append(&l);
            foot.append(&row);
            l
        });
        let gap = hbox(0);
        gap.set_hexpand(true);
        foot.append(&gap);
        foot.append(&button("fit", "Ajustar a la ventana (Ctrl+0)", |e| e.0.canvas.set_mode(Mode::Fit)));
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
            let c = canvas.clone();
            percent_button.connect_clicked(move |b| zoom_menu(&c, b));
            let c = canvas.downgrade();
            canvas.connect_changed(move || {
                if let Some(c) = c.upgrade() {
                    percent.set_text(&percent_text(c.zoom()));
                }
            });
        }
        foot.append(&percent_button);
        foot.append(&button("minus", "Alejar (Ctrl+-)", |e| e.0.canvas.step(-1.0, None)));
        foot.append(&zoom_slider(&canvas));
        foot.append(&button("plus", "Acercar (Ctrl++)", |e| e.0.canvas.step(1.0, None)));
        let body = vbox(0);
        body.append(&middle);
        body.append(&foot);

        let red = [0.91, 0.18, 0.18];
        let me = Self(Rc::new(Inner {
            win: win.clone(),
            file: file.to_path_buf(),
            head,
            body,
            canvas,
            panel,
            tabs: RefCell::default(),
            markup,
            compare,
            undo_button,
            redo_button,
            revert,
            save_button,
            facts,
            dials: RefCell::default(),
            tab: Cell::new(if drawing { Tab::Draw } else { Tab::Cut }),
            base: RefCell::default(),
            work: RefCell::default(),
            quick: RefCell::default(),
            exif: RefCell::default(),
            natural: Cell::new((1.0, 1.0)),
            alpha: Cell::new(false),
            state: RefCell::default(),
            saved: RefCell::default(),
            undo: RefCell::default(),
            redo: RefCell::default(),
            last: RefCell::default(),
            shown: RefCell::default(),
            shown_turn: Cell::new(0),
            original: RefCell::default(),
            working: Cell::new(false),
            again: Cell::new(false),
            calm: Cell::new(0),
            split: Cell::new(None),
            proportion: Cell::new(None),
            proportions: RefCell::default(),
            looks: RefCell::default(),
            looks_box: gtk4::Grid::new(),
            tools: RefCell::default(),
            tool: Cell::new(Tool::Arrow),
            style: Cell::new(Style { color: red, width: 4.0, fill: None, shadow: true, letters: 26.0, bold: false, cover: 14.0 }),
            style_box: vbox(4),
            unit: Cell::new(1.0),
            selected: Cell::new(None),
            next_id: Cell::new(1),
            covers: Covers::default(),
            typing: Cell::new(None),
            doing: RefCell::new(Doing::Nothing),
            repair: Cell::new(Repair::Object),
            repairs: RefCell::default(),
            brush: Cell::new(30.0),
            busy,
            healing: Cell::new(false),
            pointer: Cell::new(None),
            ended: Cell::new(false),
        }));
        *slot.borrow_mut() = Some(me.clone());
        for (tab, icon, name) in [(Tab::Cut, "crop", "Recortar"), (Tab::Enhance, "sun", "Mejorar"), (Tab::Repair, "wrench", "Reparar"), (Tab::Looks, "brush", "Estilizar")] {
            let b = gtk4::Button::new();
            b.add_css_class("tab");
            b.set_focus_on_click(false);
            let column = vbox(4);
            let g = Glyph::new(icon, 20);
            g.set_halign(gtk4::Align::Center);
            column.append(&g);
            column.append(&gtk4::Label::new(Some(name)));
            let mark = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            mark.add_css_class("mark");
            mark.set_halign(gtk4::Align::Center);
            column.append(&mark);
            b.set_child(Some(&column));
            let i = me.clone();
            b.connect_clicked(move |_| i.go(tab));
            tabs_box.append(&b);
            me.0.tabs.borrow_mut().push((tab, b));
        }
        me.add_page(Tab::Cut, me.cut_page());
        me.add_page(Tab::Enhance, me.enhance_page());
        me.add_page(Tab::Repair, me.repair_page());
        me.add_page(Tab::Looks, me.looks_page());
        me.add_page(Tab::Draw, me.draw_page());
        me.listen();
        me.go(me.0.tab.get());
        me.told();
        me.open();
        me
    }

    pub fn head(&self) -> &gtk4::Box {
        &self.0.head
    }

    pub fn body(&self) -> &gtk4::Box {
        &self.0.body
    }

    pub fn focus(&self) {
        self.0.canvas.grab_focus();
    }

    pub fn is_changed(&self) -> bool {
        *self.0.state.borrow() != *self.0.saved.borrow()
    }

    /// Frees the big things now: the buttons know this object, and it knows them.
    pub fn stop(&self) {
        let i = &self.0;
        i.ended.set(true);
        i.base.take();
        i.work.take();
        i.quick.take();
        i.shown.take();
        i.original.take();
        i.undo.take();
        i.redo.take();
        i.covers.forget(&[]);
        clear(&i.head);
        clear(&i.body);
    }

    fn open(&self) {
        let (me, file) = (self.clone(), self.0.file.clone());
        self.0.busy.start();
        background(
            move || {
                let o = decode::open(&file)?;
                let quick = o.pixels.shrunk(QUICK);
                Ok::<_, String>((Arc::new(o.pixels), Arc::new(quick), o.format, o.exif, o.alpha))
            },
            move |result| {
                let i = &me.0;
                i.busy.stop();
                if i.ended.get() {
                    return;
                }
                let (base, quick, format, exif, alpha) = match result {
                    Ok(r) => r,
                    Err(why) => {
                        i.win.toast(&why);
                        return me.back(&i.file);
                    }
                };
                i.natural.set((base.w as f64, base.h as f64));
                // Lines look the same in a small capture and in a big photo
                i.unit.set((base.w.max(base.h) as f64 / 1200.0).max(0.6));
                i.facts[0].set_text(&format);
                i.alpha.set(alpha);
                *i.exif.borrow_mut() = exif;
                *i.original.borrow_mut() = Some(shared(&base));
                *i.quick.borrow_mut() = Some(if quick.w == base.w { base.clone() } else { quick });
                *i.work.borrow_mut() = Some(base.clone());
                *i.base.borrow_mut() = Some(base);
                me.frame(false);
                me.make();
                me.fill_looks();
                me.told();
                me.focus();
            },
        );
    }

    // --------------------------------------------------------------- steps

    /// Changes what is asked for. `what` joins the steps of the same movement in one.
    fn change(&self, what: &str, change: impl FnOnce(&mut State)) {
        let i = &self.0;
        let before = i.state.borrow().clone();
        change(&mut i.state.borrow_mut());
        if *i.state.borrow() == before {
            return;
        }
        let same = {
            let mut last = i.last.borrow_mut();
            let same = !what.is_empty() && last.0 == what && last.1.is_some_and(|t| t.elapsed() < Duration::from_millis(1200));
            *last = (what.to_string(), Some(Instant::now()));
            same
        };
        if !same {
            let mut undo = i.undo.borrow_mut();
            undo.push(before.clone());
            let extra = undo.len().saturating_sub(STEPS);
            undo.drain(..extra);
        }
        i.redo.borrow_mut().clear();
        self.after(&before);
    }

    fn after(&self, before: &State) {
        let i = &self.0;
        let now = i.state.borrow().clone();
        if now.patches.len() != before.patches.len() || !now.patches.iter().zip(before.patches.iter()).all(|(a, b)| Arc::ptr_eq(a, b)) {
            self.repair_work();
        } else if now.adjust != before.adjust || now.filter != before.filter {
            self.make();
        }
        if now.geometry != before.geometry {
            self.frame(true);
        }
        if now.marks != before.marks {
            i.covers.forget(&now.marks);
        }
        self.told();
        i.canvas.queue_draw();
    }

    fn step(&self, forward: bool) {
        let i = &self.0;
        self.end_typing();
        let (from, to) = if forward { (&i.redo, &i.undo) } else { (&i.undo, &i.redo) };
        let Some(next) = from.borrow_mut().pop() else { return };
        let before = i.state.replace(next);
        to.borrow_mut().push(before.clone());
        *i.last.borrow_mut() = Default::default();
        i.selected.set(None);
        self.after(&before);
        self.show_dials();
        self.show_style();
    }

    fn revert(&self) {
        self.end_typing();
        self.0.selected.set(None);
        self.change("", |s| *s = State::default());
        self.0.proportion.set(None);
        self.show_dials();
        self.show_style();
    }

    /// The buttons say what can be done.
    fn told(&self) {
        let i = &self.0;
        i.undo_button.set_sensitive(!i.undo.borrow().is_empty());
        i.redo_button.set_sensitive(!i.redo.borrow().is_empty());
        let ready = i.base.borrow().is_some();
        i.revert.set_sensitive(ready && *i.state.borrow() != State::default());
        i.save_button.set_sensitive(ready);
        i.compare.set_sensitive(ready);
        let (w, h) = self.result_size();
        i.facts[1].set_text(&if ready { format!("{w} x {h}") } else { String::new() });
        let s = i.state.borrow();
        for (n, b) in i.looks.borrow().iter().enumerate() {
            mark(b, n == s.filter.0);
        }
        for (p, b) in i.proportions.borrow().iter() {
            mark(b, *p == i.proportion.get());
        }
    }

    fn result_size(&self) -> (usize, usize) {
        let s = self.0.state.borrow();
        let (w, h) = s.geometry.result(self.0.natural.get());
        (((w as f64 * s.size).round() as usize).max(1), ((h as f64 * s.size).round() as usize).max(1))
    }

    fn show_dials(&self) {
        let s = self.0.state.borrow().clone();
        for (d, get) in self.0.dials.borrow().iter() {
            d.set(get(&s));
        }
    }

    // -------------------------------------------------------------- making

    /// Puts the repaired parts over the original.
    fn repair_work(&self) {
        let i = &self.0;
        let Some(base) = i.base.borrow().clone() else { return };
        let patches = i.state.borrow().patches.clone();
        let work = if patches.is_empty() {
            base
        } else {
            let mut p = (*base).clone();
            for patch in patches.iter() {
                p.paste(&patch.pixels, patch.x, patch.y);
            }
            Arc::new(p)
        };
        *i.quick.borrow_mut() = Some(if work.w.max(work.h) <= QUICK { work.clone() } else { Arc::new(work.shrunk(QUICK)) });
        *i.work.borrow_mut() = Some(work);
        self.make();
    }

    /// Colors, on another thread: first quickly, and in full when nothing moves.
    fn make(&self) {
        let i = &self.0;
        let (Some(work), Some(quick)) = (i.work.borrow().clone(), i.quick.borrow().clone()) else { return };
        let s = i.state.borrow().clone();
        let calm = i.calm.get().wrapping_add(1);
        i.calm.set(calm);
        if s.adjust.is_nothing() && s.filter.0 == 0 {
            i.again.set(false);
            return self.put(work);
        }
        if i.working.replace(true) {
            i.again.set(true);
            return;
        }
        let me = self.clone();
        let whole = Arc::ptr_eq(&quick, &work);
        let scale = quick.w as f64 / work.w as f64;
        background(
            move || Arc::new(pixels::apply(&quick, &s.adjust, s.filter, scale)),
            move |p| {
                let i = &me.0;
                i.working.set(false);
                if i.ended.get() {
                    return;
                }
                let plain = {
                    let s = i.state.borrow();
                    s.adjust.is_nothing() && s.filter.0 == 0
                };
                if !plain {
                    me.put(p);
                }
                if i.again.replace(false) {
                    me.make();
                } else if !whole && !plain {
                    me.make_whole(i.calm.get());
                }
            },
        );
    }

    fn make_whole(&self, calm: u32) {
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(260), move || {
            let i = &me.0;
            let Some(work) = i.work.borrow().clone().filter(|_| i.calm.get() == calm && !i.working.get()) else { return };
            let s = i.state.borrow().clone();
            i.working.set(true);
            let again = me.clone();
            background(
                move || Arc::new(pixels::apply(&work, &s.adjust, s.filter, 1.0)),
                move |p| {
                    let i = &again.0;
                    i.working.set(false);
                    if i.ended.get() {
                        return;
                    }
                    if i.calm.get() == calm {
                        again.put(p);
                    }
                    if i.again.replace(false) {
                        again.make();
                    }
                },
            );
        });
    }

    fn put(&self, p: Arc<Pixels>) {
        let i = &self.0;
        let t = shared(&p);
        *i.shown.borrow_mut() = Some((p, t));
        i.shown_turn.set(i.shown_turn.get() + 1);
        i.canvas.queue_draw();
    }

    // ------------------------------------------------------------- drawing

    /// From the picture to the canvas, and how big the canvas is. While cutting, all of it is seen.
    fn view(&self) -> (Matrix, (f64, f64)) {
        let i = &self.0;
        let (g, size) = (i.state.borrow().geometry, i.natural.get());
        if i.tab.get() == Tab::Cut {
            let (w, h) = g.upright(size);
            let (sin, cos) = g.degrees.to_radians().sin_cos();
            let (bw, bh) = (w * cos.abs() + h * sin.abs(), w * sin.abs() + h * cos.abs());
            let mut m = Matrix::identity();
            m.translate(bw / 2.0, bh / 2.0);
            return (Matrix::multiply(&g.matrix(size), &m), (bw, bh));
        }
        let (w, h) = g.result(size);
        (g.to_result(size), (w as f64, h as f64))
    }

    /// The canvas gets the size of what it shows.
    fn frame(&self, keep: bool) {
        let (_, (w, h)) = self.view();
        self.0.canvas.set_size((w.round() as usize, h.round() as usize), keep);
    }

    /// Where the cut is on the canvas.
    fn cut_on_canvas(&self) -> Area {
        let i = &self.0;
        let a = i.state.borrow().geometry.area(i.natural.get());
        let (_, (bw, bh)) = self.view();
        Area { x: a.x + bw / 2.0, y: a.y + bh / 2.0, ..a }
    }

    fn paint(&self, snapshot: &gtk4::Snapshot, p: Placing) {
        let i = &self.0;
        let (m, (w, h)) = self.view();
        let shown = i.shown.borrow().clone();
        let Some((under, texture)) = shown else { return };
        let on = |a: Area| graphene::Rect::new((p.x + a.x * p.scale) as f32, (p.y + a.y * p.scale) as f32, (a.w * p.scale) as f32, (a.h * p.scale) as f32);
        let all = Area { x: 0.0, y: 0.0, w, h };
        let size = i.natural.get();
        let picture = |t: &gdk::Texture| {
            snapshot.save();
            let k = Matrix::multiply(&m, &Matrix::new(p.scale, 0.0, 0.0, p.scale, p.x, p.y));
            let t2 = graphene::Matrix::from_2d(k.xx(), k.yx(), k.xy(), k.yy(), k.x0(), k.y0());
            snapshot.transform(Some(&gsk::Transform::new().matrix(&t2)));
            let area = graphene::Rect::new(0.0, 0.0, size.0 as f32, size.1 as f32);
            snapshot.append_scaled_texture(t, filter_for(i.canvas.zoom(), t.width() as f64 / size.0), &area);
            snapshot.restore();
        };
        let port = graphene::Rect::new(0.0, 0.0, i.canvas.width() as f32, i.canvas.height() as f32);
        snapshot.push_clip(&on(all));
        if i.alpha.get() {
            super::view::checks(snapshot, &on(all));
        }
        picture(&texture);
        let s = i.state.borrow().clone();
        let drawing = match &*i.doing.borrow() {
            Doing::Drawing(m) => Some(m.clone()),
            _ => None,
        };
        if !s.marks.is_empty() || drawing.is_some() {
            let cr = snapshot.append_cairo(&port);
            cr.translate(p.x, p.y);
            cr.scale(p.scale, p.scale);
            cr.transform(m);
            let detail = under.w as f64 / size.0;
            let mut all = (*s.marks).clone();
            all.extend(drawing);
            marks::draw(&cr, &all, &i.covers, (&under, i.shown_turn.get(), detail));
        }
        if let (Some(k), Some(t)) = (i.split.get(), &*i.original.borrow()) {
            let x = w * k;
            snapshot.push_clip(&on(Area { x: 0.0, y: 0.0, w: x, h }));
            picture(t);
            snapshot.pop();
        }
        snapshot.pop();
        self.paint_over(snapshot, p, port, &on);
    }

    fn paint_over(&self, snapshot: &gtk4::Snapshot, p: Placing, port: graphene::Rect, on: &dyn Fn(Area) -> graphene::Rect) {
        let i = &self.0;
        let white = |a: f32| gdk::RGBA::new(1.0, 1.0, 1.0, a);
        let (_, (w, h)) = self.view();
        if i.tab.get() == Tab::Cut {
            let cut = on(self.cut_on_canvas());
            let dark = gdk::RGBA::new(0.0, 0.0, 0.0, 0.55);
            let (right, bottom) = (cut.x() + cut.width(), cut.y() + cut.height());
            for r in [
                graphene::Rect::new(0.0, 0.0, port.width(), cut.y()),
                graphene::Rect::new(0.0, bottom, port.width(), port.height() - bottom),
                graphene::Rect::new(0.0, cut.y(), cut.x(), cut.height()),
                graphene::Rect::new(right, cut.y(), port.width() - right, cut.height()),
            ] {
                if r.width() > 0.0 && r.height() > 0.0 {
                    snapshot.append_color(&dark, &r);
                }
            }
            snapshot.append_border(&gsk::RoundedRect::from_rect(cut, 0.0), &[1.0; 4], &[white(0.9); 4]);
            if matches!(*i.doing.borrow(), Doing::Cutting { .. }) || i.state.borrow().geometry.degrees != 0.0 {
                for n in 1..3 {
                    let k = n as f32 / 3.0;
                    snapshot.append_color(&white(0.45), &graphene::Rect::new(cut.x() + cut.width() * k, cut.y(), 1.0, cut.height()));
                    snapshot.append_color(&white(0.45), &graphene::Rect::new(cut.x(), cut.y() + cut.height() * k, cut.width(), 1.0));
                }
            }
            // Thick corners and the middle of the sides, like in Windows
            let (t, long) = (5.0, 26.0f32.min(cut.width() / 3.0).min(cut.height() / 3.0));
            let bar = |x: f32, y: f32, w: f32, h: f32| {
                let r = graphene::Rect::new(x, y, w, h);
                snapshot.append_outset_shadow(&gsk::RoundedRect::from_rect(r, 1.5), &gdk::RGBA::new(0.0, 0.0, 0.0, 0.35), 0.0, 1.0, 0.0, 3.0);
                snapshot.append_color(&white(1.0), &r);
            };
            for (x, y, sx, sy) in [(cut.x(), cut.y(), 1.0, 1.0), (right, cut.y(), -1.0, 1.0), (cut.x(), bottom, 1.0, -1.0), (right, bottom, -1.0, -1.0)] {
                bar(if sx > 0.0 { x - t } else { x - long }, if sy > 0.0 { y - t } else { y }, long + t, t);
                bar(if sx > 0.0 { x - t } else { x }, if sy > 0.0 { y - t } else { y - long }, t, long + t);
            }
            let (cx, cy) = (cut.x() + cut.width() / 2.0, cut.y() + cut.height() / 2.0);
            bar(cx - long / 2.0, cut.y() - t, long, t);
            bar(cx - long / 2.0, bottom, long, t);
            bar(cut.x() - t, cy - long / 2.0, t, long);
            bar(right, cy - long / 2.0, t, long);
        }
        if let Some(k) = i.split.get() {
            let line = on(Area { x: w * k, y: 0.0, w: 0.0, h });
            snapshot.append_color(&white(1.0), &graphene::Rect::new(line.x() - 1.0, line.y(), 2.0, line.height()));
            let c = graphene::Rect::new(line.x() - 14.0, line.y() + line.height() / 2.0 - 14.0, 28.0, 28.0);
            snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(c, 14.0));
            snapshot.append_color(&white(1.0), &c);
            snapshot.pop();
            if let Ok(path) = gsk::Path::parse("M-3 -4 L-7 0 L-3 4 M3 -4 L7 0 L3 4") {
                snapshot.save();
                snapshot.translate(&graphene::Point::new(c.x() + 14.0, c.y() + 14.0));
                snapshot.append_stroke(&path, &gsk::Stroke::new(1.6), &gdk::RGBA::BLACK);
                snapshot.restore();
            }
        }
        // The chosen drawing
        let (m, _) = self.view();
        let to_widget = |mark: &Mark, q: (f64, f64)| {
            let q = mark.matrix().transform_point(q.0, q.1);
            let q = m.transform_point(q.0, q.1);
            p.to_widget(q)
        };
        if let Some(mark) = self.chosen() {
            let accent = look::accent();
            let a = mark.area().grown(3.0 / p.scale);
            let dot = |q: (f64, f64)| {
                let r = graphene::Rect::new(q.0 as f32 - 5.5, q.1 as f32 - 5.5, 11.0, 11.0);
                let shape = gsk::RoundedRect::from_rect(r, 5.5);
                snapshot.push_rounded_clip(&shape);
                snapshot.append_color(&white(1.0), &r);
                snapshot.pop();
                snapshot.append_border(&shape, &[2.0; 4], &[accent; 4]);
            };
            if !matches!(mark.kind, Kind::Line(..) | Kind::Arrow(..)) {
                let path = gsk::PathBuilder::new();
                for (n, c) in a.corners().into_iter().enumerate() {
                    let q = to_widget(&mark, c);
                    if n == 0 {
                        path.move_to(q.0 as f32, q.1 as f32);
                    } else {
                        path.line_to(q.0 as f32, q.1 as f32);
                    }
                }
                path.close();
                let s = gsk::Stroke::new(1.4);
                s.set_dash(&[5.0, 3.0]);
                snapshot.append_stroke(&path.to_path(), &s, &accent);
            }
            if i.typing.get().is_none() {
                for q in handles(&mark) {
                    dot(to_widget(&mark, q));
                }
            }
            if let (Some((_, at)), Kind::Text(from, text)) = (i.typing.get(), &mark.kind) {
                let (x, y, tall) = marks::caret(text, at, &mark.style);
                let (a, b) = (to_widget(&mark, (from.0 + x, from.1 + y)), to_widget(&mark, (from.0 + x, from.1 + y + tall)));
                let path = gsk::PathBuilder::new();
                path.move_to(a.0 as f32, a.1 as f32);
                path.line_to(b.0 as f32, b.1 as f32);
                snapshot.append_stroke(&path.to_path(), &gsk::Stroke::new(2.0), &accent);
            }
        }
        // The brush
        let circle = |q: (f64, f64), r: f32, fill: Option<gdk::RGBA>| {
            let c = gsk::PathBuilder::new();
            c.add_circle(&graphene::Point::new(q.0 as f32, q.1 as f32), r);
            let c = c.to_path();
            if let Some(f) = fill {
                snapshot.append_fill(&c, gsk::FillRule::Winding, &f);
            }
            snapshot.append_stroke(&c, &gsk::Stroke::new(2.4), &gdk::RGBA::new(0.0, 0.0, 0.0, 0.45));
            snapshot.append_stroke(&c, &gsk::Stroke::new(1.2), &white(0.95));
        };
        if i.tab.get() == Tab::Repair {
            let r = (self.brush_radius() * p.scale) as f32;
            if let Doing::Painting(points) = &*i.doing.borrow() {
                let path = gsk::PathBuilder::new();
                for (n, q) in points.iter().enumerate() {
                    let q = p.to_widget(*q);
                    if n == 0 {
                        path.move_to(q.0 as f32, q.1 as f32);
                    }
                    path.line_to(q.0 as f32 + 0.01, q.1 as f32);
                }
                let s = gsk::Stroke::new(r * 2.0);
                s.set_line_cap(gsk::LineCap::Round);
                s.set_line_join(gsk::LineJoin::Round);
                let c = look::accent();
                snapshot.append_stroke(&path.to_path(), &s, &gdk::RGBA::new(c.red(), c.green(), c.blue(), 0.5));
            }
            if let Some(q) = i.pointer.get() {
                circle(p.to_widget(q), r.max(2.0), None);
            }
        }
    }

    // ------------------------------------------------------------- pointer

    fn listen(&self) {
        let i = &self.0;
        {
            let me = self.clone();
            i.canvas.set_painter(move |s, p| me.paint(s, p));
        }
        {
            let me = self.clone();
            i.canvas.set_tool(move |t| me.touch(t));
        }
        let keys = gtk4::EventControllerKey::new();
        // Accents and compositions, as in any text field
        let im = gtk4::IMMulticontext::new();
        im.set_client_widget(Some(&i.canvas));
        {
            let me = self.clone();
            im.connect_commit(move |_, text| {
                if me.0.typing.get().is_some() {
                    me.write(text);
                }
            });
        }
        keys.set_im_context(Some(&im));
        i.canvas.add_controller(keys);
    }

    fn touch(&self, t: Touch) -> bool {
        let i = &self.0;
        if i.base.borrow().is_none() {
            return false;
        }
        if t.phase == Phase::Leave {
            i.pointer.set(None);
            i.canvas.queue_draw();
            return false;
        }
        i.pointer.set(Some(t.at));
        // The line that compares goes first
        if let Some(k) = i.split.get() {
            let (_, (w, _)) = self.view();
            let near = (t.on.0 - i.canvas.placing().to_widget((w * k, 0.0)).0).abs() < 16.0;
            if t.phase == Phase::Press && near {
                *i.doing.borrow_mut() = Doing::Splitting;
                return true;
            }
            if matches!(*i.doing.borrow(), Doing::Splitting) {
                if t.phase == Phase::Release {
                    *i.doing.borrow_mut() = Doing::Nothing;
                } else {
                    i.split.set(Some((t.at.0 / w).clamp(0.0, 1.0)));
                }
                i.canvas.queue_draw();
                return true;
            }
            if t.phase == Phase::Hover && near {
                i.canvas.set_cursor_from_name(Some("ew-resize"));
                return false;
            }
        }
        match i.tab.get() {
            Tab::Cut => self.touch_cut(t),
            Tab::Repair => self.touch_repair(t),
            Tab::Draw => self.touch_draw(t),
            _ => {
                i.canvas.set_cursor_from_name(None);
                false
            }
        }
    }

    fn touch_cut(&self, t: Touch) -> bool {
        let i = &self.0;
        let cut = self.cut_on_canvas();
        let size = i.natural.get();
        let reach = 14.0 / i.canvas.placing().scale;
        let side = |v: f64, from: f64, long: f64| {
            if (v - from).abs() < reach { -1 } else if (v - from - long).abs() < reach { 1 } else { 0 }
        };
        let inside = cut.grown(reach).has(t.at);
        let sides = (side(t.at.0, cut.x, cut.w), side(t.at.1, cut.y, cut.h));
        match t.phase {
            Phase::Hover => {
                i.canvas.set_cursor_from_name(match sides {
                    _ if !inside => None,
                    (0, 0) => Some("move"),
                    (0, _) => Some("ns-resize"),
                    (_, 0) => Some("ew-resize"),
                    (a, b) if a == b => Some("nwse-resize"),
                    _ => Some("nesw-resize"),
                });
                false
            }
            Phase::Press => {
                if !inside {
                    return false;
                }
                let from = i.state.borrow().geometry.area(size);
                // Each movement is a step
                *i.last.borrow_mut() = Default::default();
                *i.doing.borrow_mut() = Doing::Cutting { side: sides, from, start: t.at };
                i.canvas.queue_draw();
                true
            }
            Phase::Drag => {
                let Doing::Cutting { side, from, start } = *i.doing.borrow() else { return true };
                let by = (t.at.0 - start.0, t.at.1 - start.1);
                let to = pulled(from, side, by, i.proportion.get());
                let g = i.state.borrow().geometry;
                let to = if side == (0, 0) {
                    // Against a wall it slides along it
                    let along = g.towards(size, from, Area { y: from.y, ..to });
                    g.towards(size, along, Area { x: along.x, ..to })
                } else {
                    g.towards(size, from, to)
                };
                self.change("cortar", |s| s.geometry.cut = Some(to));
                true
            }
            _ => {
                *i.doing.borrow_mut() = Doing::Nothing;
                i.canvas.queue_draw();
                true
            }
        }
    }

    fn brush_radius(&self) -> f64 {
        self.0.brush.get() * self.0.unit.get() * 0.5
    }

    fn touch_repair(&self, t: Touch) -> bool {
        let i = &self.0;
        i.canvas.set_cursor_from_name(Some("none"));
        i.canvas.queue_draw();
        match t.phase {
            Phase::Press => {
                if i.healing.get() {
                    return true;
                }
                if i.repair.get() == Repair::RedEye {
                    self.fix_eye(t.at);
                } else {
                    *i.doing.borrow_mut() = Doing::Painting(vec![t.at]);
                }
                true
            }
            Phase::Drag => {
                if let Doing::Painting(v) = &mut *i.doing.borrow_mut() {
                    v.push(t.at);
                }
                true
            }
            Phase::Release => {
                let done = i.doing.replace(Doing::Nothing);
                if let Doing::Painting(v) = done {
                    self.remove_object(v);
                }
                true
            }
            _ => false,
        }
    }

    fn remove_object(&self, points: Vec<(f64, f64)>) {
        let i = &self.0;
        let Some(work) = i.work.borrow().clone() else { return };
        let Ok(back) = self.view().0.try_invert() else { return };
        let points: Vec<(f64, f64)> = points.into_iter().map(|p| back.transform_point(p.0, p.1)).collect();
        let radius = self.brush_radius();
        i.healing.set(true);
        i.busy.start();
        let me = self.clone();
        background(
            move || {
                let mask = painted_mask(&points, radius, work.w, work.h);
                heal::remove(&work, &mask).map(|(x, y, pixels)| Arc::new(Patch { x, y, pixels }))
            },
            move |patch| {
                let i = &me.0;
                i.healing.set(false);
                i.busy.stop();
                match patch {
                    _ if i.ended.get() => {}
                    Some(p) => me.change("", |s| Rc::make_mut(&mut s.patches).push(p)),
                    None => i.win.toast("Eso es demasiado grande para quitarlo"),
                }
            },
        );
    }

    fn fix_eye(&self, at: (f64, f64)) {
        let i = &self.0;
        let Some(work) = i.work.borrow().clone() else { return };
        let Ok(back) = self.view().0.try_invert() else { return };
        let c = back.transform_point(at.0, at.1);
        let r = self.brush_radius().max(2.0);
        let range = |c: f64, most: usize| {
            let a = (c - r - 1.0).max(0.0) as usize;
            (a.min(most), ((c + r + 2.0).max(0.0) as usize).min(most))
        };
        let ((x0, x1), (y0, y1)) = (range(c.0, work.w), range(c.1, work.h));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let mut pixels = work.part(x0, y0, x1 - x0, y1 - y0);
        pixels::without_red_eye(&mut pixels, (c.0 - x0 as f64, c.1 - y0 as f64), r);
        self.change("", |s| Rc::make_mut(&mut s.patches).push(Arc::new(Patch { x: x0, y: y0, pixels })));
    }

    // -------------------------------------------------------------- marks

    fn chosen(&self) -> Option<Mark> {
        if self.0.tab.get() != Tab::Draw {
            return None;
        }
        let id = self.0.selected.get()?;
        self.0.state.borrow().marks.iter().find(|m| m.id == id).cloned()
    }

    /// From the canvas to how a mark was drawn.
    fn into(&self, mark: &Mark, at: (f64, f64)) -> (f64, f64) {
        let whole = Matrix::multiply(&mark.matrix(), &self.view().0);
        whole.try_invert().map_or(at, |b| b.transform_point(at.0, at.1))
    }

    fn under(&self, at: (f64, f64)) -> Option<u64> {
        let reach = 5.0 / self.0.canvas.placing().scale;
        let all = self.0.state.borrow().marks.clone();
        all.iter().rev().find(|m| m.touched(self.into(m, at), reach)).map(|m| m.id)
    }

    fn change_mark(&self, what: &str, id: u64, change: impl FnOnce(&mut Mark)) {
        self.change(what, |s| {
            if let Some(m) = Rc::make_mut(&mut s.marks).iter_mut().find(|m| m.id == id) {
                change(m);
            }
        });
    }

    fn new_mark(&self, kind: Kind) -> Mark {
        let i = &self.0;
        let id = i.next_id.get();
        i.next_id.set(id + 1);
        let (u, s) = (i.unit.get(), i.style.get());
        let style = Style { width: s.width * u, letters: s.letters * u, cover: s.cover * u, ..s };
        let mut m = Mark { id, kind, style, place: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] };
        if let Ok(back) = self.view().0.try_invert() {
            m.set_matrix(back);
        }
        m
    }

    fn select(&self, id: Option<u64>) {
        if self.0.selected.replace(id) != id {
            self.show_style();
        }
        self.0.canvas.queue_draw();
    }

    fn touch_draw(&self, t: Touch) -> bool {
        let i = &self.0;
        let at = t.at;
        let tool = i.tool.get();
        let grip = |m: &Mark| {
            let reach = 9.0 / i.canvas.placing().scale;
            let p = self.into(m, at);
            let h = handles(m);
            h.iter().position(|q| (q.0 - p.0).hypot(q.1 - p.1) < reach).map(|n| h[opposite(n, h.len())])
        };
        match t.phase {
            Phase::Hover => {
                let on = self.under(at);
                let cursor = match tool {
                    _ if self.chosen().is_some_and(|m| grip(&m).is_some()) => "crosshair",
                    _ if on.is_some() && on == i.selected.get() => "move",
                    Tool::Select => if on.is_some() { "pointer" } else { "default" },
                    Tool::Eraser => "pointer",
                    Tool::Text => "text",
                    _ => "crosshair",
                };
                i.canvas.set_cursor_from_name(Some(cursor));
                false
            }
            Phase::Press => {
                self.end_typing();
                *i.last.borrow_mut() = Default::default();
                if let Some(m) = self.chosen() {
                    if let Some(fixed) = grip(&m) {
                        *i.doing.borrow_mut() = Doing::Pulling { id: m.id, fixed };
                        return true;
                    }
                }
                let on = self.under(at);
                // What is chosen can be moved with any tool
                let mine = on.is_some() && on == i.selected.get() && tool != Tool::Eraser;
                let write_again = tool == Tool::Text && on.is_some_and(|id| i.state.borrow().marks.iter().any(|m| m.id == id && matches!(m.kind, Kind::Text(..))));
                if tool == Tool::Select || mine || write_again {
                    self.select(on);
                    let Some(id) = on else { return false };
                    let last = self.into(&self.chosen().expect("just chosen"), at);
                    *i.doing.borrow_mut() = Doing::Moving { id, last, told: false };
                    return true;
                }
                self.select(None);
                let kind = match tool {
                    Tool::Eraser => {
                        *i.doing.borrow_mut() = Doing::Erasing;
                        self.erase(at);
                        return true;
                    }
                    Tool::Pen => Kind::Pen(vec![at]),
                    Tool::Marker => Kind::Marker(vec![at]),
                    Tool::Line => Kind::Line(at, at),
                    Tool::Arrow => Kind::Arrow(at, at),
                    Tool::Rect => Kind::Rect(at, at),
                    Tool::Ellipse => Kind::Ellipse(at, at),
                    Tool::Mosaic => Kind::Mosaic(at, at),
                    Tool::Blur => Kind::Blur(at, at),
                    Tool::Number => {
                        let last = i.state.borrow().marks.iter().filter_map(|m| if let Kind::Number(_, n) = m.kind { Some(n) } else { None }).max();
                        let m = self.new_mark(Kind::Number(at, last.unwrap_or(0) + 1));
                        return self.add(m, true);
                    }
                    Tool::Text => {
                        let m = self.new_mark(Kind::Text((at.0, at.1 - i.style.get().letters * i.unit.get() * 0.7), String::new()));
                        let id = m.id;
                        self.add(m, true);
                        i.typing.set(Some((id, 0)));
                        self.focus();
                        i.canvas.queue_draw();
                        return true;
                    }
                    Tool::Select => return false,
                };
                *i.doing.borrow_mut() = Doing::Drawing(self.new_mark(kind));
                i.canvas.queue_draw();
                true
            }
            Phase::Drag => {
                let shift = t.keys.contains(gdk::ModifierType::SHIFT_MASK);
                let mut doing = i.doing.replace(Doing::Nothing);
                match &mut doing {
                    Doing::Drawing(m) => match &mut m.kind {
                        Kind::Pen(v) | Kind::Marker(v) => {
                            if shift {
                                // Straight, from where it began
                                v.truncate(1);
                                let to = straight(v[0], at, false);
                                v.push(to);
                            } else if v.last().is_none_or(|l| (l.0 - at.0).hypot(l.1 - at.1) > 0.8) {
                                v.push(at);
                            }
                        }
                        kind => {
                            let line = matches!(kind, Kind::Line(..) | Kind::Arrow(..));
                            if let Some((a, _)) = m.ends() {
                                m.set_ends(a, if shift { straight(a, at, !line) } else { at });
                            }
                        }
                    },
                    Doing::Moving { id, last, told } => {
                        if let Some(m) = self.chosen() {
                            let p = self.into(&m, at);
                            let by = (p.0 - last.0, p.1 - last.1);
                            // A click that trembles is not a movement
                            if *told || by.0.hypot(by.1) * i.canvas.placing().scale > 3.0 {
                                *told = true;
                                *last = p;
                                self.change_mark("mover", *id, |m| m.move_by(by.0, by.1));
                            }
                        }
                    }
                    Doing::Pulling { id, fixed } => {
                        if let Some(m) = self.chosen() {
                            let p = self.into(&m, at);
                            let line = matches!(m.kind, Kind::Line(..) | Kind::Arrow(..));
                            let to = if shift { straight(*fixed, p, !line) } else { p };
                            let first = m.ends().is_some_and(|(a, _)| a != *fixed) && line;
                            let fixed = *fixed;
                            self.change_mark("tirar", *id, |m| resize_mark(m, fixed, to, first));
                        }
                    }
                    Doing::Erasing => self.erase(at),
                    _ => {}
                }
                *i.doing.borrow_mut() = doing;
                i.canvas.queue_draw();
                true
            }
            Phase::Release => {
                match i.doing.replace(Doing::Nothing) {
                    Doing::Drawing(m) => {
                        let free = matches!(m.kind, Kind::Pen(_) | Kind::Marker(_));
                        self.add(m, !free);
                    }
                    Doing::Moving { id, told: false, .. } if tool == Tool::Text => {
                        // A click on some words: to go on writing
                        let end = i.state.borrow().marks.iter().find(|m| m.id == id).and_then(|m| if let Kind::Text(_, t) = &m.kind { Some(t.len()) } else { None });
                        if let Some(end) = end {
                            i.typing.set(Some((id, end)));
                            self.focus();
                        }
                    }
                    _ => {}
                }
                i.canvas.queue_draw();
                true
            }
            Phase::Leave => false,
        }
    }

    fn add(&self, m: Mark, choose: bool) -> bool {
        if m.is_nothing() && !matches!(m.kind, Kind::Text(..)) {
            return true;
        }
        let id = m.id;
        self.change("", |s| Rc::make_mut(&mut s.marks).push(m));
        if choose {
            self.select(Some(id));
        }
        true
    }

    fn erase(&self, at: (f64, f64)) {
        if let Some(id) = self.under(at) {
            self.change("borrar", |s| Rc::make_mut(&mut s.marks).retain(|m| m.id != id));
        }
    }

    fn delete_chosen(&self) -> bool {
        let Some(id) = self.chosen().map(|m| m.id) else { return false };
        self.0.typing.set(None);
        self.select(None);
        self.change("", |s| Rc::make_mut(&mut s.marks).retain(|m| m.id != id));
        true
    }

    fn duplicate(&self) {
        if let Some(mut m) = self.chosen() {
            let i = &self.0;
            m.id = i.next_id.get();
            i.next_id.set(m.id + 1);
            let by = 18.0 * i.unit.get();
            m.move_by(by, by);
            self.add(m, true);
        }
    }

    fn write(&self, text: &str) {
        let i = &self.0;
        let Some((id, at)) = i.typing.get() else { return };
        self.change_mark("escribir", id, |m| {
            if let Kind::Text(_, t) = &mut m.kind {
                t.insert_str(at.min(t.len()), text);
            }
        });
        i.typing.set(Some((id, at + text.len())));
        i.canvas.queue_draw();
    }

    fn end_typing(&self) {
        let i = &self.0;
        let Some((id, _)) = i.typing.take() else { return };
        let empty = i.state.borrow().marks.iter().any(|m| m.id == id && m.is_nothing());
        if empty {
            // It never was
            Rc::make_mut(&mut i.state.borrow_mut().marks).retain(|m| m.id != id);
            i.undo.borrow_mut().pop();
            self.select(None);
            self.told();
        }
        *i.last.borrow_mut() = Default::default();
        i.canvas.queue_draw();
    }

    /// Keys while writing on the picture. The letters arrive by another way.
    fn typing_key(&self, key: gdk::Key, control: bool) -> bool {
        use gdk::Key as K;
        let i = &self.0;
        let Some((id, at)) = i.typing.get() else { return false };
        let text = i.state.borrow().marks.iter().find(|m| m.id == id).and_then(|m| if let Kind::Text(_, t) = &m.kind { Some(t.clone()) } else { None }).unwrap_or_default();
        let before = text[..at].chars().next_back().map_or(0, char::len_utf8);
        let after = text[at..].chars().next().map_or(0, char::len_utf8);
        let cut = |from: usize, to: usize| {
            if from < to {
                self.change_mark("escribir", id, |m| {
                    if let Kind::Text(_, t) = &mut m.kind {
                        t.replace_range(from..to, "");
                    }
                });
            }
            i.typing.set(Some((id, from)));
        };
        match key {
            K::Escape => self.end_typing(),
            K::Return | K::KP_Enter if control => self.end_typing(),
            K::Return | K::KP_Enter => self.write("\n"),
            K::BackSpace => cut(at - before, at),
            K::Delete => cut(at, at + after),
            K::Left => i.typing.set(Some((id, at - before))),
            K::Right => i.typing.set(Some((id, at + after))),
            K::Home => i.typing.set(Some((id, text[..at].rfind('\n').map_or(0, |n| n + 1)))),
            K::End => i.typing.set(Some((id, text[at..].find('\n').map_or(text.len(), |n| at + n)))),
            K::v | K::V if control => {
                let me = self.clone();
                glib::spawn_future_local(async move {
                    if let Ok(Some(t)) = me.0.canvas.clipboard().read_text_future().await {
                        me.write(&t);
                    }
                });
            }
            _ => return false,
        }
        i.canvas.queue_draw();
        true
    }

    // --------------------------------------------------------------- pages

    fn add_page(&self, tab: Tab, content: gtk4::Box) {
        content.set_margin_top(12);
        content.set_margin_bottom(14);
        content.set_margin_start(12);
        content.set_margin_end(12);
        let port = gtk4::ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).child(&content).build();
        self.0.panel.add_named(&port, Some(&format!("{tab:?}")));
    }

    fn go(&self, tab: Tab) {
        let i = &self.0;
        self.end_typing();
        i.tab.set(tab);
        i.panel.set_visible_child_name(&format!("{tab:?}"));
        for (t, b) in i.tabs.borrow().iter() {
            mark(b, *t == tab);
        }
        mark(&i.markup, tab == Tab::Draw);
        i.canvas.set_margin(if tab == Tab::Cut { 30.0 } else { 16.0 });
        i.canvas.set_cursor_from_name(None);
        *i.last.borrow_mut() = Default::default();
        if i.base.borrow().is_some() {
            self.frame(false);
        }
        i.canvas.queue_draw();
    }

    fn dial(&self, name: &'static str, range: (f64, f64), get: fn(&State) -> f64, set: fn(&mut State, f64)) -> gtk4::Box {
        let usual = get(&State::default());
        let unit = if name == "Enderezar" { "°" } else { "" };
        let me = self.clone();
        let d = Dial::new(name, range, usual, unit, move |v| me.change(name, |s| set(s, v)));
        let row = d.row.clone();
        self.0.dials.borrow_mut().push((d, get));
        row
    }

    fn cut_page(&self) -> gtk4::Box {
        let all = vbox(12);
        let me = self.clone();
        let d = Dial::new("Enderezar", (-45.0, 45.0), 0.0, "°", move |v| {
            let size = me.0.natural.get();
            me.change("enderezar", |s| s.geometry = s.geometry.with_degrees(size, v));
        });
        all.append(&d.row);
        self.0.dials.borrow_mut().push((d, |s| s.geometry.degrees));
        all.append(&look::text("Girar", "dial-name"));
        let turns = hbox(2);
        turns.set_homogeneous(true);
        for (icon, tip, turn) in [
            ("rotate-left", "A la izquierda", Turn::Left),
            ("rotate-right", "A la derecha", Turn::Right),
            ("mirror", "Voltear de lado", Turn::Mirror),
            ("flip", "Voltear de cabeza", Turn::Flip),
        ] {
            let b = look::tool(icon, tip);
            let me = self.clone();
            b.connect_clicked(move |_| me.turn(turn));
            turns.append(&b);
        }
        all.append(&turns);
        all.append(&look::text("Relación de aspecto", "dial-name"));
        let grid = gtk4::Grid::new();
        grid.set_column_homogeneous(true);
        grid.set_row_spacing(2);
        grid.set_column_spacing(2);
        let mut place = 0;
        let mut add = |name: &str, icon: Option<&str>, p: Option<f64>, original: bool| {
            let b = match icon {
                Some(i) => look::tall(i, name),
                None => ratio_button(name, p.unwrap_or(1.0)),
            };
            let me = self.clone();
            b.connect_clicked(move |_| me.set_proportion(p, original));
            grid.attach(&b, place % 4, place / 4, 1, 1);
            place += 1;
            if !original {
                self.0.proportions.borrow_mut().push((p, b));
            }
        };
        add("Forma libre", Some("scan"), None, false);
        add("Original", Some("picture"), None, true);
        add("Cuadrado", None, Some(1.0), false);
        for (w, h) in [(9, 16), (16, 9), (4, 5), (5, 4), (3, 4), (4, 3), (2, 3), (3, 2), (5, 7), (7, 5), (1, 2), (2, 1), (3, 1)] {
            add(&format!("{w} : {h}"), None, Some(w as f64 / h as f64), false);
        }
        all.append(&grid);
        let sizes = vbox(6);
        sizes.add_css_class("fold-body");
        let tip = look::text("Al guardar, la imagen sale de este tamaño.", "tip");
        tip.set_wrap(true);
        sizes.append(&tip);
        sizes.append(&self.dial("Tamaño (%)", (10.0, 200.0), |s| s.size * 100.0, |s, v| s.size = v / 100.0));
        all.append(&fold("resize", "Cambiar tamaño", false, &sizes));
        all
    }

    fn turn(&self, turn: Turn) {
        self.change("", |s| s.geometry = s.geometry.turned(turn));
        if let Some(p) = self.0.proportion.get().filter(|_| matches!(turn, Turn::Left | Turn::Right)) {
            self.0.proportion.set(Some(1.0 / p));
        }
        self.show_dials();
        self.told();
        self.frame(false);
    }

    fn set_proportion(&self, p: Option<f64>, original: bool) {
        let i = &self.0;
        let size = i.natural.get();
        i.proportion.set(p);
        if original {
            self.change("", |s| s.geometry.cut = None);
        } else if let Some(p) = p {
            self.change("", |s| s.geometry.cut = Some(s.geometry.whole(size, Some(p))));
        }
        self.told();
        i.canvas.queue_draw();
    }

    fn enhance_page(&self) -> gtk4::Box {
        let all = vbox(8);
        let body = || {
            let b = vbox(0);
            b.add_css_class("fold-body");
            b
        };
        let auto = body();
        let tip = look::text("Reparte la luz y le da vida a los colores.", "tip");
        tip.set_wrap(true);
        auto.append(&tip);
        auto.append(&self.dial("Intensidad", (0.0, 100.0), |s| s.adjust.auto as f64, |s, v| s.adjust.auto = v as f32));
        let b = look::wide("wand", "Mejorar", "plain");
        let me = self.clone();
        b.connect_clicked(move |_| {
            me.change("", |s| s.adjust.auto = if s.adjust.auto > 0.0 { 0.0 } else { 80.0 });
            me.show_dials();
        });
        auto.append(&b);
        all.append(&fold("wand", "Mejora automática", true, &auto));

        macro_rules! dials {
            ($($name:literal $field:ident $range:expr),*) => {{
                let b = body();
                $(b.append(&self.dial($name, $range, |s| s.adjust.$field as f64, |s, v| s.adjust.$field = v as f32));)*
                b
            }};
        }
        const BOTH: (f64, f64) = (-100.0, 100.0);
        const UP: (f64, f64) = (0.0, 100.0);
        let light = dials!("Exposición" exposure BOTH, "Brillo" brightness BOTH, "Contraste" contrast BOTH, "Altas luces" highlights BOTH, "Sombras" shadows BOTH, "Gama" gamma BOTH, "Viñeta" vignette BOTH);
        all.append(&fold("sun", "Luz", true, &light));
        let color = dials!("Saturación" saturation BOTH, "Calidez" warmth BOTH, "Matiz" tint BOTH);
        all.append(&fold("palette", "Color", true, &color));
        let detail = dials!("Nitidez" sharpness BOTH, "Claridad" clarity BOTH, "Reducir ruido" noise UP);
        all.append(&fold("detail", "Detalle", false, &detail));
        all
    }

    fn repair_page(&self) -> gtk4::Box {
        let all = vbox(10);
        let row = hbox(4);
        row.set_homogeneous(true);
        let tip = look::text("", "tip");
        tip.set_wrap(true);
        let words = |r: Repair| match r {
            Repair::Object => "Pinta encima de lo que quieras quitar y suelta. Se rellena con lo que hay alrededor. Mejor de a poco.",
            Repair::RedEye => "Ajusta el círculo al tamaño del ojo y haz clic en él.",
        };
        tip.set_text(words(Repair::Object));
        for (r, icon, name) in [(Repair::Object, "eraser", "Quitar objetos"), (Repair::RedEye, "eye", "Ojos rojos")] {
            let b = look::tall(icon, name);
            mark(&b, r == Repair::Object);
            let (me, tip) = (self.clone(), tip.clone());
            b.connect_clicked(move |_| {
                me.0.repair.set(r);
                tip.set_text(words(r));
                for (x, b) in me.0.repairs.borrow().iter() {
                    mark(b, *x == r);
                }
            });
            row.append(&b);
            self.0.repairs.borrow_mut().push((r, b));
        }
        all.append(&row);
        all.append(&tip);
        let me = self.clone();
        all.append(&Dial::new("Tamaño del pincel", (4.0, 160.0), 30.0, "", move |v| {
            me.0.brush.set(v);
            me.0.canvas.queue_draw();
        }).row);
        all.append(&look::line());
        let more = vbox(8);
        more.add_css_class("fold-body");
        let tip = look::text("Al guardar, la imagen sale más grande y con los bordes afilados. No inventa detalle que no estaba.", "tip");
        tip.set_wrap(true);
        more.append(&tip);
        let sizes = hbox(6);
        sizes.set_homogeneous(true);
        for (name, k) in [("Normal", 1.0), ("2x", 2.0), ("4x", 4.0)] {
            let b = look::wide("", name, "plain");
            let me = self.clone();
            b.connect_clicked(move |_| {
                me.change("", |s| s.size = k);
                me.show_dials();
            });
            sizes.append(&b);
        }
        more.append(&sizes);
        all.append(&fold("grow", "Ampliar", true, &more));
        all
    }

    fn looks_page(&self) -> gtk4::Box {
        let all = vbox(10);
        let g = &self.0.looks_box;
        g.set_column_homogeneous(true);
        g.set_column_spacing(4);
        g.set_row_spacing(4);
        all.append(g);
        all.append(&look::line());
        all.append(&self.dial("Intensidad", (0.0, 100.0), |s| s.filter.1 as f64, |s, v| s.filter.1 = v as f32));
        all
    }

    /// The picture with each filter, small.
    fn fill_looks(&self) {
        let Some(p) = self.0.quick.borrow().clone() else { return };
        let me = self.clone();
        background(
            move || {
                let side = p.w.min(p.h);
                let square = p.part((p.w - side) / 2, (p.h - side) / 2, side, side).shrunk(148);
                (0..FILTERS.len()).map(|n| pixels::apply(&square, &Adjust::default(), (n, 100.0), 0.2)).collect::<Vec<_>>()
            },
            move |all| {
                for (n, p) in all.into_iter().enumerate() {
                    let b = gtk4::Button::new();
                    b.add_css_class("look");
                    b.set_focus_on_click(false);
                    let column = vbox(5);
                    let pic = gtk4::Picture::for_paintable(&p.into_texture());
                    pic.set_size_request(74, 74);
                    pic.set_can_shrink(true);
                    pic.set_halign(gtk4::Align::Center);
                    pic.set_overflow(gtk4::Overflow::Hidden);
                    column.append(&pic);
                    let l = gtk4::Label::new(Some(FILTERS[n].name));
                    l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    column.append(&l);
                    b.set_child(Some(&column));
                    let i = me.clone();
                    b.connect_clicked(move |_| {
                        i.change("", |s| s.filter = (n, if s.filter.0 == 0 { 100.0 } else { s.filter.1 }));
                        i.show_dials();
                    });
                    me.0.looks_box.attach(&b, (n % 3) as i32, (n / 3) as i32, 1, 1);
                    me.0.looks.borrow_mut().push(b);
                }
                me.told();
            },
        );
    }

    fn draw_page(&self) -> gtk4::Box {
        let all = vbox(10);
        let grid = gtk4::Grid::new();
        grid.set_column_homogeneous(true);
        grid.set_row_spacing(2);
        grid.set_column_spacing(2);
        for (n, (tool, icon, name)) in Tool::ALL.into_iter().enumerate() {
            let b = look::tall(icon, name);
            let me = self.clone();
            b.connect_clicked(move |_| me.take(tool));
            grid.attach(&b, (n % 4) as i32, (n / 4) as i32, 1, 1);
            self.0.tools.borrow_mut().push((tool, b));
        }
        all.append(&grid);
        all.append(&look::line());
        all.append(&self.0.style_box);
        self.take(self.0.tool.get());
        all
    }

    fn take(&self, tool: Tool) {
        let i = &self.0;
        self.end_typing();
        i.tool.set(tool);
        for (t, b) in i.tools.borrow().iter() {
            mark(b, *t == tool);
        }
        i.selected.set(None);
        self.show_style();
        i.canvas.queue_draw();
    }

    /// Changes how things are drawn from now on, and the chosen one.
    fn restyle(&self, what: &'static str, change: impl Fn(&mut Style, f64)) {
        let i = &self.0;
        let mut s = i.style.get();
        change(&mut s, 1.0);
        i.style.set(s);
        if let Some(m) = self.chosen() {
            let u = i.unit.get();
            self.change_mark(what, m.id, |m| change(&mut m.style, u));
        }
    }

    /// Only the options that mean something for the tool, or for the chosen one.
    fn show_style(&self) {
        let i = &self.0;
        let b = &i.style_box;
        clear(b);
        let chosen = self.chosen();
        let u = i.unit.get();
        let (tool, s) = match &chosen {
            Some(m) => {
                let t = match m.kind {
                    Kind::Pen(_) => Tool::Pen,
                    Kind::Marker(_) => Tool::Marker,
                    Kind::Line(..) => Tool::Line,
                    Kind::Arrow(..) => Tool::Arrow,
                    Kind::Rect(..) => Tool::Rect,
                    Kind::Ellipse(..) => Tool::Ellipse,
                    Kind::Text(..) => Tool::Text,
                    Kind::Number(..) => Tool::Number,
                    Kind::Mosaic(..) => Tool::Mosaic,
                    Kind::Blur(..) => Tool::Blur,
                };
                (t, Style { width: m.style.width / u, letters: m.style.letters / u, cover: m.style.cover / u, ..m.style })
            }
            None => (i.tool.get(), i.style.get()),
        };
        let tip = |words: &str| {
            let l = look::text(words, "tip");
            l.set_wrap(true);
            b.append(&l);
        };
        match tool {
            Tool::Select => return tip("Haz clic en algo que hayas dibujado para moverlo, cambiarlo o quitarlo."),
            Tool::Eraser => return tip("Haz clic en lo que quieras quitar, o pasa por encima."),
            _ => {}
        }
        if matches!(tool, Tool::Mosaic | Tool::Blur) {
            let me = self.clone();
            b.append(&Dial::new("Fuerza", (6.0, 60.0), s.cover, "", move |v| me.restyle("fuerza", |s, u| s.cover = v * u)).row);
            tip("Al guardar, lo de abajo desaparece de verdad: no se puede recuperar.");
        } else {
            b.append(&look::text("Color", "dial-name"));
            let me = self.clone();
            b.append(&self.colors(s.color, move |c| {
                me.restyle("color", |s, _| s.color = c);
                glib::idle_add_local_once({
                    let me = me.clone();
                    move || me.show_style()
                });
            }));
            if matches!(tool, Tool::Text | Tool::Number) {
                let me = self.clone();
                b.append(&Dial::new("Tamaño", (10.0, 140.0), s.letters, "", move |v| me.restyle("letras", |s, u| s.letters = v * u)).row);
            } else {
                let me = self.clone();
                b.append(&Dial::new("Grosor", (1.0, 40.0), s.width, "", move |v| me.restyle("grosor", |s, u| s.width = v * u)).row);
            }
            if tool == Tool::Text {
                let me = self.clone();
                b.append(&look::switch("Negritas", s.bold, move |on| me.restyle("", |s, _| s.bold = on)));
            }
            if matches!(tool, Tool::Rect | Tool::Ellipse | Tool::Text) {
                let me = self.clone();
                b.append(&look::switch(if tool == Tool::Text { "Fondo" } else { "Relleno" }, s.fill.is_some(), move |on| {
                    me.restyle("", |s, _| s.fill = on.then(|| marks::over(s.color)));
                    glib::idle_add_local_once({
                        let me = me.clone();
                        move || me.show_style()
                    });
                }));
                if let Some(f) = s.fill {
                    let me = self.clone();
                    b.append(&self.colors(f, move |c| {
                        me.restyle("relleno", |s, _| s.fill = Some(c));
                        glib::idle_add_local_once({
                            let me = me.clone();
                            move || me.show_style()
                        });
                    }));
                }
            }
            if tool != Tool::Marker {
                let me = self.clone();
                b.append(&look::switch("Sombra", s.shadow, move |on| me.restyle("", |s, _| s.shadow = on)));
            }
        }
        if chosen.is_some() {
            b.append(&look::line());
            let row = hbox(2);
            row.set_homogeneous(true);
            for (icon, name, run) in [
                ("copy", "Duplicar", (|e: &Editor| e.duplicate()) as fn(&Editor)),
                ("up", "Al frente", |e| e.restack(true)),
                ("down", "Atrás", |e| e.restack(false)),
                ("trash", "Quitar", |e| {
                    e.delete_chosen();
                }),
            ] {
                let t = look::tall(icon, name);
                let me = self.clone();
                t.connect_clicked(move |_| {
                    let me = me.clone();
                    glib::idle_add_local_once(move || run(&me));
                });
                row.append(&t);
            }
            b.append(&row);
        } else {
            match tool {
                Tool::Line | Tool::Arrow => tip("Con Mayús sale derecha o en ángulos de 45°."),
                Tool::Rect | Tool::Ellipse => tip("Con Mayús sale cuadrado o circular."),
                Tool::Text => tip("Haz clic donde quieras escribir. Esc para terminar."),
                Tool::Number => tip("Cada clic pone el número que sigue."),
                _ => {}
            }
        }
    }

    fn restack(&self, front: bool) {
        let Some(id) = self.chosen().map(|m| m.id) else { return };
        self.change("", |s| {
            let marks = Rc::make_mut(&mut s.marks);
            if let Some(n) = marks.iter().position(|m| m.id == id) {
                let m = marks.remove(n);
                marks.insert(if front { marks.len() } else { 0 }, m);
            }
        });
    }

    fn colors(&self, now: [f64; 3], pick: impl Fn([f64; 3]) + 'static) -> gtk4::Grid {
        const ALL: [u32; 11] = [0xE82E2E, 0xFF8C1A, 0xFFD21F, 0x3CC24A, 0x1FB6C9, 0x2F7BF0, 0x9B51E0, 0xFF6FB1, 0xFFFFFF, 0x8A8F98, 0x111318];
        let grid = gtk4::Grid::new();
        grid.set_column_spacing(10);
        grid.set_row_spacing(8);
        grid.set_margin_top(4);
        grid.set_margin_bottom(6);
        grid.set_margin_start(4);
        let pick = Rc::new(pick);
        let near = |a: [f64; 3]| (0..3).all(|n| (a[n] - now[n]).abs() < 0.01);
        let mut found = false;
        for (n, hex) in ALL.into_iter().enumerate() {
            let c = [hex >> 16 & 255, hex >> 8 & 255, hex & 255].map(|v| v as f64 / 255.0);
            let b = swatch(c);
            found |= near(c);
            mark(&b, near(c));
            let pick = pick.clone();
            b.connect_clicked(move |_| pick(c));
            grid.attach(&b, (n % 6) as i32, (n / 6) as i32, 1, 1);
        }
        // Any other
        let b = if found { look::tool("palette", "Otro color…") } else { swatch(now) };
        if found {
            b.remove_css_class("tool");
            b.add_css_class("color");
        }
        b.set_tooltip_text(Some("Otro color…"));
        mark(&b, !found);
        let win = self.0.win.clone();
        b.connect_clicked(move |_| {
            let (win, pick) = (win.clone(), pick.clone());
            glib::spawn_future_local(async move {
                let d = gtk4::ColorDialog::builder().with_alpha(false).title("Color").build();
                let first = gdk::RGBA::new(now[0] as f32, now[1] as f32, now[2] as f32, 1.0);
                if let Ok(c) = d.choose_rgba_future(Some(win.win()), Some(&first)).await {
                    pick([c.red(), c.green(), c.blue()].map(f64::from));
                }
            });
        });
        grid.attach(&b, 5, 1, 1, 1);
        grid
    }

    // ------------------------------------------------------------- compare

    fn toggle_split(&self) {
        let i = &self.0;
        let on = i.split.get().is_none();
        i.split.set(on.then_some(0.5));
        mark(&i.compare, on);
        if on && i.tab.get() == Tab::Cut {
            self.go(Tab::Enhance);
        }
        i.canvas.queue_draw();
    }

    // -------------------------------------------------------------- saving

    /// The finished picture. `run` gets it on another thread and says how it went; `done` hears it here.
    fn finish<T: Send + 'static>(&self, run: impl FnOnce(Pixels) -> T + Send + 'static, done: impl FnOnce(&Editor, T) + 'static) {
        let i = &self.0;
        self.end_typing();
        let Some(work) = i.work.borrow().clone() else { return };
        let s = i.state.borrow().clone();
        let marks = (*s.marks).clone();
        let (g, adjust, filter, k) = (s.geometry, s.adjust, s.filter, s.size);
        i.busy.start();
        i.save_button.set_sensitive(false);
        let me = self.clone();
        background(
            move || {
                let size = (work.w as f64, work.h as f64);
                let colored = pixels::apply(&work, &adjust, filter, 1.0);
                let out = if marks.is_empty() {
                    g.apply(colored)
                } else {
                    let cut = g.apply(colored.clone());
                    marks::stamped(cut, &marks, g.to_result(size), &colored)
                };
                let out = if (k - 1.0).abs() < 1e-6 {
                    out
                } else {
                    let big = out.resized((out.w as f64 * k).round() as usize, (out.h as f64 * k).round() as usize);
                    if k > 1.0 { pixels::apply(&big, &Adjust { sharpness: 35.0, ..Default::default() }, (0, 0.0), 1.0) } else { big }
                };
                run(out)
            },
            move |t| {
                let i = &me.0;
                if i.ended.get() {
                    return;
                }
                i.busy.stop();
                i.save_button.set_sensitive(true);
                done(&me, t);
            },
        );
    }

    fn save_menu(&self) {
        let i = &self.0;
        let can = decode::can_be_saved(&i.file);
        let act = |run: fn(&Editor)| {
            let me = self.clone();
            move || run(&me)
        };
        let mut e = vec![entry("add", "Guardar una copia", if can { "" } else { "Ctrl+S" }, act(|e| e.save_copy()))];
        if can {
            e.push(entry("disk", "Guardar (cambia el original)", "Ctrl+S", act(|e| e.save())));
        }
        e.push(entry("folder", "Guardar como…", "Ctrl+Mayús+S", act(|e| e.save_as())));
        e.push(divider(""));
        e.push(entry("copy", "Copiar", "Ctrl+C", act(|e| e.copy())));
        look::menu(&i.save_button, None, e);
    }

    fn write_to(&self, to: PathBuf) {
        let i = &self.0;
        let (exif, quality) = (i.exif.borrow().clone(), i.win.settings().quality);
        let (from, target) = (i.file.clone(), to.clone());
        self.finish(
            move |p| {
                let done = save::write(&target, &p, quality, exif.as_ref());
                if done.is_ok() && from != target {
                    super::meta::copy_notes(&from, &target);
                }
                done
            },
            move |me, result| {
                let i = &me.0;
                match result {
                    Ok(()) => {
                        *i.saved.borrow_mut() = i.state.borrow().clone();
                        i.win.thumbs().forget(&to);
                        let words = if to == i.file { "Guardado".to_string() } else { format!("Guardado como «{}»", files::name_of(&to)) };
                        let (win, shown) = (i.win.clone(), to.clone());
                        me.back(&to);
                        win.toast_with(&words, Some(("Mostrar en su carpeta", Box::new(move || acts::show_in_folder(&shown)))));
                    }
                    Err(why) => i.win.toast(&why),
                }
            },
        );
    }

    fn save(&self) {
        if decode::can_be_saved(&self.0.file) {
            self.write_to(self.0.file.clone());
        } else {
            self.save_copy();
        }
    }

    fn copy_extension(&self) -> String {
        let own = decode::extension(&self.0.file);
        if decode::can_be_saved(&self.0.file) {
            own
        } else if self.0.alpha.get() {
            "png".into()
        } else {
            "jpg".into()
        }
    }

    fn save_copy(&self) {
        let f = &self.0.file;
        let stem = f.file_stem().unwrap_or_default().to_string_lossy();
        self.write_to(files::free(f.parent().unwrap_or(Path::new(".")), &stem, &self.copy_extension()));
    }

    fn save_as(&self) {
        let me = self.clone();
        glib::spawn_future_local(async move {
            let i = &me.0;
            let stem = i.file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let d = gtk4::FileDialog::builder().title("Guardar como").modal(true).initial_name(format!("{stem}.{}", me.copy_extension())).build();
            if let Some(f) = i.file.parent() {
                d.set_initial_folder(Some(&gtk4::gio::File::for_path(f)));
            }
            let Some(mut to) = d.save_future(Some(i.win.win())).await.ok().and_then(|f| f.path()) else { return };
            let known = |p: &Path| decode::can_be_saved(p) || matches!(decode::extension(p).as_str(), "avif" | "jxl");
            if !known(&to) {
                // Without a format that can be written: the usual one
                let mut name = to.into_os_string();
                name.push(format!(".{}", me.copy_extension()));
                to = name.into();
                if to.exists() {
                    return i.win.toast("Ya existe un archivo con ese nombre; elige otro");
                }
            }
            me.write_to(to);
        });
    }

    fn copy(&self) {
        self.finish(|p| p.into_texture(), |me, t| {
            me.0.win.win().clipboard().set_texture(&t);
            me.0.win.toast("Copiado: ya puedes pegarlo");
        });
    }

    fn back(&self, show: &Path) {
        let (win, show) = (self.0.win.clone(), show.to_path_buf());
        // This object goes away with what called it
        glib::idle_add_local_once(move || win.close_editor(&show));
    }

    fn leave(&self) {
        self.end_typing();
        let me = self.clone();
        self.0.win.editor_then(move || me.back(&me.0.file));
    }

    // ------------------------------------------------------------ keyboard

    pub fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        use gdk::Key as K;
        let control = state.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        let i = &self.0;
        if self.typing_key(key, control) {
            return true;
        }
        if i.typing.get().is_some() && !control {
            return false;
        }
        let step = if shift { 10.0 } else { 1.0 } * i.unit.get().max(1.0);
        let push = |dx: f64, dy: f64| match self.chosen() {
            Some(m) => {
                self.change_mark("empujar", m.id, |m| m.move_by(dx * step, dy * step));
                true
            }
            None => false,
        };
        match key {
            K::z | K::Z if control => self.step(shift),
            K::y | K::Y if control => self.step(true),
            K::s | K::S if control && shift => self.save_as(),
            K::s | K::S if control => self.save(),
            K::c | K::C if control => self.copy(),
            K::d | K::D if control => self.duplicate(),
            K::r | K::R if control => self.turn(if shift { Turn::Left } else { Turn::Right }),
            K::_0 | K::KP_0 if control => i.canvas.set_mode(Mode::Fit),
            K::_1 | K::KP_1 if control => i.canvas.zoom_to(1.0, None),
            K::plus | K::equal | K::KP_Add => i.canvas.step(1.0, None),
            K::minus | K::KP_Subtract => i.canvas.step(-1.0, None),
            K::Delete | K::KP_Delete | K::BackSpace => return self.delete_chosen(),
            K::Left => return push(-1.0, 0.0),
            K::Right => return push(1.0, 0.0),
            K::Up => return push(0.0, -1.0),
            K::Down => return push(0.0, 1.0),
            K::Escape if i.selected.get().is_some() => self.select(None),
            K::Escape if i.split.get().is_some() => self.toggle_split(),
            K::Escape => self.leave(),
            _ => return false,
        }
        true
    }
}

/// A texture over the same memory.
fn shared(p: &Arc<Pixels>) -> gdk::Texture {
    struct Lent(Arc<Pixels>);
    impl AsRef<[u8]> for Lent {
        fn as_ref(&self) -> &[u8] {
            &self.0.data
        }
    }
    gdk::MemoryTexture::new(p.w as i32, p.h as i32, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(Lent(p.clone())), p.w * 4).upcast()
}

fn mark(b: &gtk4::Button, on: bool) {
    if on {
        b.add_css_class("on");
    } else {
        b.remove_css_class("on");
    }
}

/// A round button of one color.
fn swatch(c: [f64; 3]) -> gtk4::Button {
    let b = gtk4::Button::new();
    b.add_css_class("color");
    b.set_focus_on_click(false);
    let d = gtk4::DrawingArea::new();
    d.set_content_width(26);
    d.set_content_height(26);
    d.set_draw_func(move |_, cr, w, h| {
        cr.arc(w as f64 / 2.0, h as f64 / 2.0, w as f64 / 2.0 - 0.5, 0.0, std::f64::consts::TAU);
        cr.set_source_rgb(c[0], c[1], c[2]);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(0.5, 0.5, 0.5, 0.6);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    });
    b.set_child(Some(&d));
    b
}

/// A button with the shape of its proportion.
fn ratio_button(name: &str, p: f64) -> gtk4::Button {
    let b = look::tall("rect", name);
    let d = gtk4::DrawingArea::new();
    d.set_content_width(20);
    d.set_content_height(20);
    d.set_halign(gtk4::Align::Center);
    d.set_draw_func(move |d, cr, _, _| {
        let k = 14.0 / p.max(1.0 / p).min(2.4).sqrt();
        let (w, h) = ((k * p.min(2.4).sqrt()).max(5.0), (k / p.max(0.42).sqrt()).max(5.0));
        let c = d.color();
        cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, 1.0);
        cr.set_line_width(1.3);
        cr.rectangle(10.0 - w / 2.0, 10.0 - h / 2.0, w, h);
        let _ = cr.stroke();
    });
    if let Some(column) = b.child().and_downcast::<gtk4::Box>() {
        if let Some(old) = column.first_child() {
            column.remove(&old);
        }
        column.prepend(&d);
    }
    b
}

/// The points that can be pulled: two ends, or four corners.
fn handles(m: &Mark) -> Vec<(f64, f64)> {
    match (&m.kind, m.ends()) {
        (Kind::Line(..) | Kind::Arrow(..), Some((a, b))) => vec![a, b],
        (_, Some((a, b))) => Area::between(a, b).corners().to_vec(),
        (Kind::Text(..) | Kind::Number(..), _) => vec![m.area().corners()[2]],
        _ => Vec::new(),
    }
}

fn opposite(n: usize, of: usize) -> usize {
    match of {
        2 => 1 - n,
        4 => (n + 2) % 4,
        _ => n,
    }
}

fn resize_mark(m: &mut Mark, fixed: (f64, f64), to: (f64, f64), first: bool) {
    match &m.kind {
        Kind::Text(p, _) => {
            // The height of the letters follows the pointer
            let a = m.area();
            let k = ((to.1 - p.1) / a.h.max(1.0)).clamp(0.2, 5.0);
            m.style.letters = (m.style.letters * k).clamp(6.0, 2000.0);
        }
        Kind::Number(p, _) => m.style.letters = ((to.0 - p.0).hypot(to.1 - p.1) / 1.2).clamp(6.0, 2000.0),
        _ if first => m.set_ends(to, fixed),
        _ => m.set_ends(fixed, to),
    }
}

/// In steps of 45 degrees, or with both sides equal.
fn straight(from: (f64, f64), to: (f64, f64), square: bool) -> (f64, f64) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if square {
        let side = dx.abs().max(dy.abs());
        return (from.0 + side.copysign(dx), from.1 + side.copysign(dy));
    }
    let step = std::f64::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    let long = dx * angle.cos() + dy * angle.sin();
    (from.0 + long * angle.cos(), from.1 + long * angle.sin())
}

/// The cut after moving some of its sides.
fn pulled(a: Area, side: (i32, i32), by: (f64, f64), proportion: Option<f64>) -> Area {
    const LEAST: f64 = 8.0;
    if side == (0, 0) {
        return Area { x: a.x + by.0, y: a.y + by.1, ..a };
    }
    let long = |side: i32, v: f64, by: f64| (v + by * side as f64).max(LEAST);
    let (mut w, mut h) = (long(side.0, a.w, by.0), long(side.1, a.h, by.1));
    if let Some(p) = proportion {
        match side {
            (_, 0) => h = w / p,
            (0, _) => w = h * p,
            _ if w / p > h => h = w / p,
            _ => w = h * p,
        }
    }
    let place = |side: i32, from: f64, was: f64, now: f64| match side {
        -1 => from + was - now,
        1 => from,
        _ => from + (was - now) / 2.0,
    };
    Area { x: place(side.0, a.x, a.w, w), y: place(side.1, a.y, a.h, h), w, h }
}

/// The pixels that a round brush touched.
fn painted_mask(points: &[(f64, f64)], radius: f64, w: usize, h: usize) -> Vec<bool> {
    let mut mask = vec![false; w * h];
    let mut dot = |c: (f64, f64)| {
        let range = |c: f64, most: usize| ((c - radius).max(0.0) as usize, ((c + radius + 1.0).max(0.0) as usize).min(most));
        let ((x0, x1), (y0, y1)) = (range(c.0, w), range(c.1, h));
        for y in y0..y1 {
            for x in x0..x1 {
                if (x as f64 + 0.5 - c.0).hypot(y as f64 + 0.5 - c.1) <= radius {
                    mask[y * w + x] = true;
                }
            }
        }
    };
    if let Some(p) = points.first() {
        dot(*p);
    }
    for p in points.windows(2) {
        let long = (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1);
        let steps = (long / (radius / 3.0).max(0.5)).ceil().max(1.0) as usize;
        for n in 1..=steps {
            let k = n as f64 / steps as f64;
            dot((p[0].0 + (p[1].0 - p[0].0) * k, p[0].1 + (p[1].1 - p[0].1) * k));
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulling_the_cut() {
        let a = Area { x: 0.0, y: 0.0, w: 100.0, h: 50.0 };
        assert_eq!(pulled(a, (0, 0), (5.0, 6.0), None), Area { x: 5.0, y: 6.0, w: 100.0, h: 50.0 });
        assert_eq!(pulled(a, (-1, -1), (10.0, 20.0), None), Area { x: 10.0, y: 20.0, w: 90.0, h: 30.0 });
        assert_eq!(pulled(a, (1, 1), (0.0, 50.0), Some(1.0)), Area { x: 0.0, y: 0.0, w: 100.0, h: 100.0 });
        assert_eq!(pulled(a, (1, 0), (-40.0, 0.0), Some(2.0)), Area { x: 0.0, y: 10.0, w: 60.0, h: 30.0 });
        assert_eq!(pulled(a, (1, 0), (-400.0, 0.0), None).w, 8.0);
    }

    #[test]
    fn straight_lines_and_squares() {
        let (x, y) = straight((0.0, 0.0), (10.0, 9.0), false);
        assert!((x - y).abs() < 1e-9 && x > 9.0);
        assert_eq!(straight((5.0, 5.0), (15.0, 8.0), true), (15.0, 15.0));
        assert_eq!(straight((5.0, 5.0), (0.0, 8.0), true), (0.0, 10.0));
    }

    #[test]
    fn the_brush_leaves_no_gaps() {
        let m = painted_mask(&[(5.0, 10.0), (45.0, 10.0)], 3.0, 50, 20);
        assert!((3..47).all(|x| m[10 * 50 + x]) && !m[10 * 50 + 49] && !m[2 * 50 + 20]);
    }
}
