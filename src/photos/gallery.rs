//! All the pictures: by date, the last ones seen, the favourites, by label, by folder, and the trash.

use super::acts;
use super::decode::{self, Kind};
use super::files::{self, Item, Order, MONTHS};
use super::grid::{Grid, Tile};
use super::icons::Glyph;
use super::info;
use super::look::{self, choice, divider, entry};
use super::meta::{self, Turn};
use super::window::Window;
use crate::ui::{background, clear, hbox, vbox};
use chrono::Datelike;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
enum Place {
    All,
    Recent,
    Favourites,
    Labels(Option<String>),
    Folder(Option<PathBuf>),
    Trash,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Filter {
    words: String,
    kind: Option<Kind>,
    stars: u8,
}

pub fn pictures() -> PathBuf {
    dirs::picture_dir().or_else(dirs::home_dir).unwrap_or_default()
}

struct Inner {
    win: Window,
    head: gtk4::Box,
    body: gtk4::Box,
    find: gtk4::Entry,
    rail: Vec<(Place, gtk4::Button)>,
    title: gtk4::Label,
    date: gtk4::Button,
    crumbs: gtk4::Box,
    cards: gtk4::FlowBox,
    port: gtk4::ScrolledWindow,
    grid: Grid,
    empty: gtk4::Label,
    years: gtk4::Box,
    bar: gtk4::Box,
    filter_button: gtk4::Button,
    place: RefCell<Place>,
    filter: RefCell<Filter>,
    /// Everything of this place, before the filter.
    tiles: RefCell<Vec<Tile>>,
    turn: Cell<u32>,
    started: Cell<bool>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    looking: Cell<bool>,
}

#[derive(Clone)]
pub struct Gallery(Rc<Inner>);

impl Gallery {
    pub fn new(win: &Window) -> Self {
        let slot: Rc<RefCell<Option<Gallery>>> = Rc::default();
        let on = |b: &gtk4::Button, run: fn(&Gallery, &gtk4::Button)| {
            let slot = slot.clone();
            b.connect_clicked(move |b| {
                let me = slot.borrow().clone();
                if let Some(me) = me {
                    run(&me, b);
                }
            });
        };
        // Title bar
        let head = hbox(0);
        head.add_css_class("head");
        let logo = gtk4::Image::from_icon_name(super::APP_ID);
        logo.set_pixel_size(22);
        logo.set_margin_start(8);
        logo.set_margin_end(12);
        head.append(&logo);
        head.append(&look::text("Fotos", "title"));
        let find = gtk4::Entry::new();
        find.set_placeholder_text(Some("Buscar por nombre, etiqueta o fecha"));
        find.add_css_class("find");
        find.set_valign(gtk4::Align::Center);
        find.set_halign(gtk4::Align::Center);
        find.set_hexpand(true);
        find.set_width_chars(38);
        head.append(&find);
        head.append(&win.buttons());

        // The places on the left
        let rail_box = vbox(0);
        rail_box.add_css_class("rail");
        let mut rail = Vec::new();
        for (place, icon, name) in [
            (Place::All, "gallery", "Galería"),
            (Place::Recent, "clock", "Recientes"),
            (Place::Favourites, "star", "Favoritas"),
            (Place::Labels(None), "tag", "Etiquetas"),
            (Place::Folder(None), "folder", "Carpetas"),
            (Place::Trash, "trash", "Papelera"),
        ] {
            let b = look::tool(icon, name);
            b.remove_css_class("tool");
            let (slot, to) = (slot.clone(), place.clone());
            b.connect_clicked(move |_| {
                let me = slot.borrow().clone();
                if let Some(me) = me {
                    me.go(to.clone());
                }
            });
            rail_box.append(&b);
            rail.push((place, b));
        }
        let space = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        space.set_vexpand(true);
        rail_box.append(&space);
        let gear = look::tool("gear", "Configuración");
        gear.remove_css_class("tool");
        on(&gear, |g, b| g.settings(b));
        rail_box.append(&gear);

        // Title, date and what can be done
        let top = hbox(10);
        top.set_margin_top(8);
        top.set_margin_bottom(10);
        top.set_margin_end(14);
        let title = look::text("Galería", "gallery-title");
        title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        top.append(&title);
        let date = look::wide("", "", "pill");
        date.set_tooltip_text(Some("Ir a una fecha"));
        on(&date, |g, b| g.date_menu(b));
        top.append(&date);
        let gap = hbox(0);
        gap.set_hexpand(true);
        top.append(&gap);
        let filter_button = look::wide("filter", "Filtrar", "pill");
        on(&filter_button, |g, b| g.filter_menu(b));
        top.append(&filter_button);
        let options = look::tool("options", "Orden y tamaño");
        options.remove_css_class("tool");
        options.add_css_class("pill");
        options.add_css_class("round");
        on(&options, |g, b| g.options(b));
        top.append(&options);
        let import = look::wide("add", "Importar", "pill");
        import.add_css_class("main");
        on(&import, |g, b| acts::import_menu(&g.0.win, b));
        top.append(&import);

        let crumbs = hbox(0);
        crumbs.add_css_class("crumbs");
        crumbs.set_margin_bottom(8);
        let cards = gtk4::FlowBox::new();
        cards.set_selection_mode(gtk4::SelectionMode::None);
        cards.set_max_children_per_line(12);
        cards.set_column_spacing(8);
        cards.set_row_spacing(8);
        cards.set_margin_bottom(12);
        let grid = Grid::new(win.thumbs(), win.settings().row);
        let empty = look::text("", "nothing");
        empty.set_xalign(0.5);
        empty.set_margin_top(90);
        let inside = vbox(0);
        inside.set_margin_end(14);
        inside.set_margin_bottom(14);
        inside.append(&cards);
        inside.append(&grid);
        inside.append(&empty);
        let port = gtk4::ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).vexpand(true).hexpand(true).child(&inside).build();
        let bar = hbox(4);
        bar.add_css_class("chosen");
        bar.set_halign(gtk4::Align::Center);
        bar.set_valign(gtk4::Align::End);
        bar.set_margin_bottom(16);
        bar.set_visible(false);
        let over = gtk4::Overlay::new();
        over.set_child(Some(&port));
        over.add_overlay(&bar);
        let years = vbox(0);
        years.add_css_class("years");
        years.set_valign(gtk4::Align::Center);
        let row = hbox(0);
        row.append(&over);
        row.append(&years);
        row.set_vexpand(true);
        let page = vbox(0);
        page.set_margin_start(10);
        page.append(&top);
        page.append(&crumbs);
        page.append(&row);
        let body = hbox(0);
        body.append(&rail_box);
        body.append(&page);

        let me = Self(Rc::new(Inner {
            win: win.clone(),
            head,
            body,
            find,
            rail,
            title,
            date,
            crumbs,
            cards,
            port,
            grid,
            empty,
            years,
            bar,
            filter_button,
            place: RefCell::new(Place::All),
            filter: RefCell::default(),
            tiles: RefCell::default(),
            turn: Cell::new(0),
            started: Cell::new(false),
            monitor: RefCell::default(),
            looking: Cell::new(false),
        }));
        *slot.borrow_mut() = Some(me.clone());
        me.listen();
        me
    }

    pub fn head(&self) -> &gtk4::Box {
        &self.0.head
    }

    pub fn body(&self) -> &gtk4::Box {
        &self.0.body
    }

    pub fn focus(&self) {
        self.0.grid.grab_focus();
    }

    fn listen(&self) {
        let i = &self.0;
        {
            let me = self.clone();
            i.grid.connect_open(move |n| me.open(n));
        }
        {
            let me = self.clone();
            i.grid.connect_choose(move || me.show_chosen());
        }
        {
            let me = self.clone();
            i.grid.connect_menu(move |at| me.menu(at));
        }
        {
            let me = self.clone();
            i.port.vadjustment().connect_value_changed(move |_| {
                me.0.grid.scrolled();
                me.show_date();
            });
        }
        {
            let (me, turn) = (self.clone(), Rc::new(Cell::new(0u32)));
            i.find.connect_changed(move |_| {
                let n = turn.get() + 1;
                turn.set(n);
                let (me, turn) = (me.clone(), turn.clone());
                glib::timeout_add_local_once(Duration::from_millis(140), move || {
                    if turn.get() == n {
                        me.0.filter.borrow_mut().words = me.0.find.text().trim().to_lowercase();
                        me.show();
                    }
                });
            });
        }
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        scroll.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let me = self.clone();
            scroll.connect_scroll(move |c, _, dy| {
                if !c.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
                    return glib::Propagation::Proceed;
                }
                me.set_row(me.0.win.settings().row - dy.signum() * 20.0);
                glib::Propagation::Stop
            });
        }
        i.port.add_controller(scroll);
    }

    fn set_row(&self, row: f64) {
        let row = row.clamp(90.0, 420.0);
        self.0.win.change_settings(|s| s.row = row);
        self.0.grid.set_row(row);
    }

    // -------------------------------------------------------------- places

    pub fn start(&self) {
        self.go(Place::All);
    }

    pub fn go_to_folder(&self, folder: &Path) {
        self.go(Place::Folder(Some(folder.to_path_buf())));
    }

    fn go(&self, place: Place) {
        self.0.grid.choose_none();
        *self.0.place.borrow_mut() = place;
        self.0.port.vadjustment().set_value(0.0);
        self.load(true);
    }

    pub fn refresh(&self) {
        if self.0.started.get() {
            self.load(false);
        } else {
            self.start();
        }
    }

    fn load(&self, fresh: bool) {
        let i = &self.0;
        i.started.set(true);
        let place = i.place.borrow().clone();
        for (p, b) in &i.rail {
            if std::mem::discriminant(p) == std::mem::discriminant(&place) {
                b.add_css_class("on");
            } else {
                b.remove_css_class("on");
            }
        }
        i.title.set_text(&match &place {
            Place::All => "Galería".to_string(),
            Place::Recent => "Recientes".into(),
            Place::Favourites => "Favoritas".into(),
            Place::Labels(None) => "Etiquetas".into(),
            Place::Labels(Some(t)) => t.clone(),
            Place::Folder(None) => "Carpetas".into(),
            Place::Folder(Some(f)) => files::name_of(f),
            Place::Trash => "Papelera".into(),
        });
        self.show_crumbs(&place);
        self.watch(&place);
        if fresh {
            clear_flow(&i.cards);
            i.cards.set_visible(false);
            i.empty.set_visible(false);
            i.tiles.borrow_mut().clear();
            i.grid.set_tiles(Vec::new());
            clear(&i.years);
            i.date.set_visible(false);
        }
        let turn = i.turn.get() + 1;
        i.turn.set(turn);
        let settings = i.win.settings();
        let me = self.clone();
        background(
            move || {
                let mut items = match &place {
                    Place::All | Place::Favourites | Place::Labels(Some(_)) => files::list(&pictures(), true),
                    Place::Recent => settings.recent_files.iter().filter_map(|f| Item::read(f)).collect(),
                    Place::Folder(Some(f)) => files::list(f, false),
                    Place::Trash => acts::trash_folder().map(|f| files::list(&f, false)).unwrap_or_default(),
                    Place::Folder(None) | Place::Labels(None) => Vec::new(),
                };
                match &place {
                    Place::Favourites => items.retain(|x| meta::rating(&x.path) >= meta::FAVOURITE),
                    Place::Labels(Some(t)) => items.retain(|x| meta::tags(&x.path).contains(t)),
                    _ => {}
                }
                if place != Place::Recent {
                    files::sort(&mut items, settings.order, settings.backwards);
                }
                let tiles = measured(items);
                let cards = match &place {
                    Place::Folder(Some(f)) => files::folders(f).into_iter().map(|p| (files::name_of(&p), Place::Folder(Some(p)))).collect(),
                    Place::Folder(None) => starts(&settings.recent_folders),
                    Place::Labels(None) => labels(),
                    _ => Vec::new(),
                };
                (tiles, cards)
            },
            move |(tiles, cards)| {
                if me.0.turn.get() != turn {
                    return;
                }
                me.show_cards(cards);
                *me.0.tiles.borrow_mut() = tiles;
                me.show();
            },
        );
    }

    /// Something is added or removed: it is shown without asking.
    fn watch(&self, place: &Place) {
        let folder = match place {
            Place::Folder(Some(f)) => Some(f.clone()),
            Place::All => Some(pictures()),
            Place::Trash => acts::trash_folder(),
            _ => None,
        };
        let monitor = folder.and_then(|f| gio::File::for_path(f).monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE).ok());
        if let Some(m) = &monitor {
            let me = self.clone();
            m.connect_changed(move |_, _, _, _| {
                if me.0.looking.replace(true) {
                    return;
                }
                let me = me.clone();
                glib::timeout_add_local_once(Duration::from_millis(900), move || {
                    me.0.looking.set(false);
                    if me.0.win.page() == super::window::Page::Gallery {
                        me.refresh();
                    }
                });
            });
        }
        *self.0.monitor.borrow_mut() = monitor;
    }

    // ------------------------------------------------------------- showing

    fn show(&self) {
        let i = &self.0;
        let filter = i.filter.borrow().clone();
        let shown: Vec<Tile> = i.tiles.borrow().iter().filter(|t| passes(t, &filter)).cloned().collect();
        let active = filter.kind.is_some() || filter.stars > 0;
        if active {
            i.filter_button.add_css_class("on");
        } else {
            i.filter_button.remove_css_class("on");
        }
        let none = shown.is_empty();
        let place = i.place.borrow().clone();
        let words = match place {
            _ if filter != Filter::default() && !i.tiles.borrow().is_empty() => "Nada coincide con la búsqueda",
            Place::Favourites => "Marca una imagen con la estrella y aparecerá aquí",
            Place::Recent => "Aquí aparecen las últimas imágenes que abriste",
            Place::Labels(None) => "Agrega etiquetas desde el panel de información de cada imagen",
            Place::Trash => "La papelera no tiene imágenes",
            _ => "Aquí no hay imágenes ni videos",
        };
        i.empty.set_text(words);
        i.empty.set_visible(none && !i.cards.is_visible());
        i.grid.set_tiles(shown);
        self.show_years();
        self.show_date();
    }

    fn show_cards(&self, cards: Vec<(String, Place)>) {
        let i = &self.0;
        clear_flow(&i.cards);
        i.cards.set_visible(!cards.is_empty());
        for (name, to) in cards {
            let icon = if matches!(to, Place::Labels(_)) { "tag" } else { "folder" };
            let row = hbox(10);
            row.append(&Glyph::new(icon, 20));
            let l = look::cut(&name, "");
            l.set_max_width_chars(24);
            row.append(&l);
            let b = gtk4::Button::new();
            b.set_child(Some(&row));
            b.add_css_class("place");
            if let Place::Folder(Some(p)) = &to {
                b.set_tooltip_text(Some(&p.to_string_lossy()));
            }
            let me = self.clone();
            b.connect_clicked(move |_| {
                let (me, to) = (me.clone(), to.clone());
                glib::idle_add_local_once(move || me.go(to));
            });
            i.cards.insert(&b, -1);
        }
    }

    fn show_crumbs(&self, place: &Place) {
        let c = &self.0.crumbs;
        clear(c);
        let mut steps: Vec<(String, Place)> = Vec::new();
        match place {
            Place::Folder(Some(f)) => {
                let home = dirs::home_dir().unwrap_or_default();
                let mut p = Some(f.as_path());
                while let Some(x) = p {
                    let name = if x == home { "Inicio".into() } else { files::name_of(x) };
                    steps.push((if name.is_empty() { "/".into() } else { name }, Place::Folder(Some(x.to_path_buf()))));
                    p = if x == home { None } else { x.parent() };
                }
                steps.push(("Carpetas".into(), Place::Folder(None)));
                steps.reverse();
            }
            Place::Labels(Some(t)) => steps = vec![("Etiquetas".into(), Place::Labels(None)), (t.clone(), place.clone())],
            _ => {}
        }
        c.set_visible(!steps.is_empty());
        let last = steps.len().saturating_sub(1);
        for (n, (name, to)) in steps.into_iter().enumerate() {
            let b = gtk4::Button::with_label(&name);
            b.set_sensitive(n < last);
            let me = self.clone();
            b.connect_clicked(move |_| {
                let (me, to) = (me.clone(), to.clone());
                glib::idle_add_local_once(move || me.go(to));
            });
            c.append(&b);
            if n < last {
                c.append(&Glyph::new("right", 12));
            }
        }
    }

    fn by_date(&self) -> bool {
        self.0.win.settings().order == Order::Date && !matches!(*self.0.place.borrow(), Place::Recent)
    }

    /// The month of what is at the top now.
    fn show_date(&self) {
        let i = &self.0;
        let tiles = i.grid.items();
        i.date.set_visible(self.by_date() && !tiles.is_empty());
        if tiles.is_empty() || !self.by_date() {
            return;
        }
        let top = i.port.compute_bounds(&i.grid).map_or(0.0, |b| b.y().max(0.0));
        let Some(t) = tiles.get(i.grid.first_at(top + 30.0).min(tiles.len() - 1)) else { return };
        let d = files::local(t.changed);
        if let Some(l) = i.date.child().and_then(|c| c.last_child()).and_downcast::<gtk4::Label>() {
            let month = MONTHS[d.month0() as usize];
            l.set_text(&format!("{}{} de {}", month[..1].to_uppercase(), &month[1..], d.year()));
        }
        let year = d.year().to_string();
        let mut child = i.years.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            let Some(b) = c.downcast_ref::<gtk4::Button>() else { continue };
            if b.label().as_deref() == Some(&year) {
                b.add_css_class("on");
            } else {
                b.remove_css_class("on");
            }
        }
    }

    fn months(&self) -> Vec<(i32, u32, usize)> {
        let mut out: Vec<(i32, u32, usize)> = Vec::new();
        for (n, t) in self.0.grid.items().iter().enumerate() {
            let d = files::local(t.changed);
            if out.last().is_none_or(|l| (l.0, l.1) != (d.year(), d.month0())) {
                out.push((d.year(), d.month0(), n));
            }
        }
        out
    }

    fn show_years(&self) {
        let i = &self.0;
        clear(&i.years);
        if !self.by_date() {
            return;
        }
        let mut last = None;
        let mut count = 0;
        for (year, _, n) in self.months() {
            if last == Some(year) || count >= 16 {
                continue;
            }
            last = Some(year);
            count += 1;
            let b = gtk4::Button::with_label(&year.to_string());
            b.set_focus_on_click(false);
            let me = self.clone();
            b.connect_clicked(move |_| me.jump(n));
            i.years.append(&b);
        }
        i.years.set_visible(count > 1);
    }

    /// Puts that one at the top.
    fn jump(&self, n: usize) {
        let i = &self.0;
        let (Some(p), Some(b)) = (i.grid.place(n), i.port.compute_bounds(&i.grid)) else { return };
        let a = i.port.vadjustment();
        a.set_value(a.value() + (p.y - b.y()) as f64);
    }

    fn date_menu(&self, over: &gtk4::Button) {
        let e = self
            .months()
            .into_iter()
            .take(24)
            .map(|(year, month, n)| {
                let me = self.clone();
                entry("clock", &format!("{} de {year}", MONTHS[month as usize]), "", move || me.jump(n))
            })
            .collect();
        look::menu(over, None, e);
    }

    fn filter_menu(&self, over: &gtk4::Button) {
        let now = self.0.filter.borrow().clone();
        let mut e = Vec::new();
        let set = |change: Box<dyn Fn(&mut Filter)>| {
            let me = self.clone();
            move || {
                change(&mut me.0.filter.borrow_mut());
                me.show();
            }
        };
        for (kind, name) in [(None, "Todo"), (Some(Kind::Picture), "Solo imágenes"), (Some(Kind::Video), "Solo videos")] {
            e.push(choice(name, now.kind == kind, set(Box::new(move |f| f.kind = kind))));
        }
        e.push(divider("Estrellas"));
        for (stars, name) in [(0, "Con o sin estrellas"), (2, "Con alguna estrella"), (6, "Tres o más"), (10, "Cinco")] {
            e.push(choice(name, now.stars == stars, set(Box::new(move |f| f.stars = stars))));
        }
        look::menu(over, None, e);
    }

    fn options(&self, over: &gtk4::Button) {
        let s = self.0.win.settings();
        let all = vbox(1);
        all.set_size_request(230, -1);
        all.append(&look::text("Ordenar por", "menu-title"));
        let p = look::popover(over, &all);
        for (order, name) in Order::ALL {
            let row = hbox(12);
            let g = Glyph::new("check", 16);
            g.set_opacity(if s.order == order { 1.0 } else { 0.0 });
            row.append(&g);
            row.append(&look::text(name, ""));
            let b = gtk4::Button::new();
            b.set_child(Some(&row));
            b.add_css_class("menu-row");
            let (me, p) = (self.clone(), p.downgrade());
            b.connect_clicked(move |_| {
                me.0.win.change_settings(|s| s.order = order);
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
                me.refresh();
            });
            all.append(&b);
        }
        all.append(&look::line());
        let rest = vbox(2);
        rest.set_margin_start(12);
        rest.set_margin_end(12);
        rest.set_margin_top(6);
        rest.set_margin_bottom(6);
        let me = self.clone();
        rest.append(&look::switch("Al revés", s.backwards, move |on| {
            me.0.win.change_settings(|s| s.backwards = on);
            me.refresh();
        }));
        let me = self.clone();
        rest.append(&look::Dial::new("Tamaño", (90.0, 420.0), s.row, "", move |v| me.set_row(v)).row);
        all.append(&rest);
        p.popup();
    }

    fn settings(&self, over: &gtk4::Button) {
        let s = self.0.win.settings();
        let all = vbox(4);
        all.set_size_request(300, -1);
        for m in ["start", "end", "top", "bottom"] {
            all.set_property(&format!("margin-{m}"), 12);
        }
        let win = self.0.win.clone();
        let usual = super::is_usual();
        all.append(&look::switch("Abrir siempre las imágenes con Fotos", usual, move |on| {
            super::set_usual(on);
            win.change_settings(|s| s.asked = true);
        }));
        let win = self.0.win.clone();
        all.append(&look::Dial::new("Calidad al guardar JPEG y WebP", (60.0, 100.0), s.quality as f64, " %", move |v| win.change_settings(|s| s.quality = v as u8)).row);
        all.append(&look::line());
        let tips = [
            ("← →", "Anterior y siguiente"),
            ("Rueda, Ctrl + −", "Acercar y alejar"),
            ("Ctrl+E", "Editar"),
            ("Ctrl+R", "Girar"),
            ("Ctrl+S", "Cambiar tamaño"),
            ("Ctrl+Mayús+S", "Convertir a otro formato"),
            ("K", "Pausar una animación"),
            ("F · F5 · F11", "Tira, presentación, pantalla completa"),
            ("0 a 5 · L", "Estrellas y favorita"),
            ("F2 · F7 · F8", "Nombre, copiar a, mover a"),
        ];
        for (keys, what) in tips {
            let row = hbox(10);
            let k = look::text(keys, "dial-name");
            k.set_width_chars(15);
            row.append(&k);
            row.append(&look::text(what, "tip"));
            all.append(&row);
        }
        look::popover(over, &all).popup();
    }

    // -------------------------------------------------------------- choose

    fn open(&self, n: usize) {
        let i = &self.0;
        let items = i.grid.items();
        if *i.place.borrow() == Place::Trash {
            return i.win.toast("Para abrirla, recupérala primero (clic derecho)");
        }
        i.win.show_viewer();
        i.win.viewer().open_these(items, n);
    }

    fn show_chosen(&self) {
        let i = &self.0;
        let chosen = i.grid.chosen();
        clear(&i.bar);
        i.bar.set_visible(!chosen.is_empty());
        if chosen.is_empty() {
            return;
        }
        let l = look::text(&if chosen.len() == 1 { "1 elegida".to_string() } else { format!("{} elegidas", chosen.len()) }, "");
        l.set_margin_end(8);
        i.bar.append(&l);
        let add = |icon: &str, tip: &str, run: Box<dyn Fn(&Gallery, &gtk4::Button, Vec<PathBuf>)>| {
            let b = look::tool(icon, tip);
            let me = self.clone();
            b.connect_clicked(move |b| run(&me, b, me.0.grid.chosen()));
            i.bar.append(&b);
        };
        if *i.place.borrow() == Place::Trash {
            add("restore-file", "Recuperar", Box::new(|g, _, p| g.recover(p)));
            add("trash", "Borrar para siempre", Box::new(|g, _, p| acts::delete(&g.0.win, p)));
        } else {
            let pictures = chosen.iter().filter(|p| decode::kind(p) == Some(Kind::Picture)).count();
            if (2..=6).contains(&pictures) && pictures == chosen.len() {
                add("compare", "Comparar", Box::new(|g, _, p| {
                    g.0.win.show_viewer();
                    let items: Vec<Item> = p.iter().filter_map(|p| Item::read(p)).collect();
                    g.0.win.viewer().open_these(items, 0);
                    g.0.win.viewer().compare(p);
                }));
            }
            add("slides", "Presentación", Box::new(|g, _, p| {
                g.0.win.show_viewer();
                g.0.win.viewer().open_these(p.iter().filter_map(|p| Item::read(p)).collect(), 0);
                g.0.win.viewer().start_slides();
            }));
            add("star", "Estrellas", Box::new(|g, b, p| {
                let row = info::stars(&g.0.win, p);
                look::popover(b, &row).popup();
            }));
            add("rotate", "Girar", Box::new(|g, _, p| acts::turn(&g.0.win, p, Turn::Right)));
            add("resize", "Cambiar tamaño", Box::new(|g, _, p| acts::resize(&g.0.win, p)));
            add("convert", "Convertir a otro formato", Box::new(|g, _, p| acts::convert(&g.0.win, p)));
            add("share", "Compartir", Box::new(|g, b, p| acts::share(&g.0.win, b, p)));
            add("print", "Imprimir", Box::new(|g, _, p| acts::print(&g.0.win, p)));
            add("copy", "Copiar", Box::new(|g, _, p| acts::copy(&g.0.win, &p)));
            add("folder-go", "Mover a…", Box::new(|g, _, p| acts::send_to_folder(&g.0.win, p, true)));
            add("trash", "Mover a la papelera", Box::new(|g, _, p| acts::trash(&g.0.win, p)));
        }
        i.bar.append(&look::bar());
        add("close", "Soltar (Esc)", Box::new(|g, _, _| g.0.grid.choose_none()));
    }

    fn recover(&self, paths: Vec<PathBuf>) {
        let done = paths.iter().filter(|p| acts::restore(p)).count();
        self.0.win.toast(&if done == paths.len() { "Recuperado en su lugar de antes".to_string() } else { "Algo no se pudo recuperar: su lugar está ocupado".into() });
        self.refresh();
    }

    fn menu(&self, at: (f64, f64)) {
        let i = &self.0;
        let paths = i.grid.meant();
        let mut e = Vec::new();
        if *i.place.borrow() == Place::Trash {
            if paths.is_empty() {
                return;
            }
            let (me, p) = (self.clone(), paths.clone());
            e.push(entry("restore-file", "Recuperar", "", move || me.recover(p.clone())));
            let (win, p) = (i.win.clone(), paths);
            e.push(entry("trash", "Borrar para siempre", "", move || acts::delete(&win, p.clone())));
        } else if paths.is_empty() {
            let me = self.clone();
            e.push(entry("check", "Elegir todas", "Ctrl+A", move || me.0.grid.choose_all()));
            let folder = match &*i.place.borrow() {
                Place::Folder(Some(f)) => f.clone(),
                _ => pictures(),
            };
            e.push(entry("folder", "Abrir en Dolphin", "", {
                let folder = folder.clone();
                move || crate::apps::show_folder(&folder.to_string_lossy())
            }));
            let me = self.clone();
            e.push(entry("folder-new", "Carpeta nueva…", "", move || me.new_folder(&folder)));
        } else {
            if let [one] = &paths[..] {
                if decode::kind(one) == Some(Kind::Picture) {
                    let (win, p) = (i.win.clone(), one.clone());
                    e.push(entry("edit", "Editar", "", move || {
                        win.viewer().open_file(&p);
                        win.edit(&p, false);
                    }));
                }
            }
            let (me, p) = (self.clone(), paths.clone());
            e.push(entry("open", "Abrir con…", "", move || acts::open_with(&me.0.win, &me.0.title, p.clone())));
            let (me, p) = (self.clone(), paths.clone());
            e.push(entry("share", "Compartir…", "", move || acts::share(&me.0.win, &me.0.title, p.clone())));
            e.push(divider(""));
            e.extend(acts::common(&i.win, paths.clone()));
            e.push(divider(""));
            let win = i.win.clone();
            e.push(entry("trash", "Mover a la papelera", "Supr", move || acts::trash(&win, paths.clone())));
        }
        look::menu(&i.grid, Some(at), e);
    }

    fn new_folder(&self, inside: &Path) {
        let field = gtk4::Entry::new();
        field.set_text("Carpeta nueva");
        field.set_activates_default(true);
        let (me, f, inside) = (self.clone(), field.clone(), inside.to_path_buf());
        look::ask(self.0.win.win().upcast_ref(), "Carpeta nueva", &field, "Crear", move || {
            let name = f.text().trim().to_string();
            if name.is_empty() || name.contains('/') {
                return;
            }
            match std::fs::create_dir(inside.join(&name)) {
                Ok(()) => me.go(Place::Folder(Some(inside.join(name)))),
                Err(e) => me.0.win.toast(&format!("No se pudo crear: {e}")),
            }
        });
        field.grab_focus();
    }

    pub fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        use gdk::Key as K;
        let control = state.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        let i = &self.0;
        let trash = *i.place.borrow() == Place::Trash;
        let meant = i.grid.meant();
        match key {
            K::Escape if i.find.has_focus() || !i.find.text().is_empty() => {
                i.find.set_text("");
                self.focus();
            }
            K::f | K::F if control => {
                i.find.grab_focus();
            }
            K::Escape | K::BackSpace if i.grid.chosen().is_empty() => match i.place.borrow().clone() {
                Place::Folder(Some(f)) => {
                    let up = f.parent().filter(|_| f != dirs::home_dir().unwrap_or_default()).map(Path::to_path_buf);
                    let me = self.clone();
                    glib::idle_add_local_once(move || me.go(Place::Folder(up)));
                }
                Place::Labels(Some(_)) => {
                    let me = self.clone();
                    glib::idle_add_local_once(move || me.go(Place::Labels(None)));
                }
                _ => return false,
            },
            K::F5 => self.refresh(),
            K::o | K::O if control => acts::choose_folder(&i.win),
            K::plus | K::equal | K::KP_Add if control => self.set_row(i.win.settings().row + 20.0),
            K::minus | K::KP_Subtract if control => self.set_row(i.win.settings().row - 20.0),
            _ if meant.is_empty() => return false,
            K::Delete | K::KP_Delete if shift || trash => acts::delete(&i.win, meant),
            K::Delete | K::KP_Delete => acts::trash(&i.win, meant),
            _ if trash => return false,
            K::F2 => acts::rename(&i.win, &meant[0]),
            K::F7 => acts::send_to_folder(&i.win, meant, false),
            K::F8 => acts::send_to_folder(&i.win, meant, true),
            K::c | K::C if control && shift => acts::copy_path(&i.win, &meant),
            K::c | K::C if control => acts::copy(&i.win, &meant),
            K::s | K::S if control && shift => acts::convert(&i.win, meant),
            K::s | K::S if control => acts::resize(&i.win, meant),
            K::p | K::P if control => acts::print(&i.win, meant),
            K::r | K::R if control => acts::turn(&i.win, meant, if shift { Turn::Left } else { Turn::Right }),
            K::_0 | K::_1 | K::_2 | K::_3 | K::_4 | K::_5 => {
                let n = key.to_unicode().and_then(|c| c.to_digit(10)).unwrap_or(0) as u8;
                acts::set_stars(&i.win, &meant, n * 2);
            }
            _ => return false,
        }
        true
    }
}

fn clear_flow(f: &gtk4::FlowBox) {
    while let Some(c) = f.first_child() {
        f.remove(&c);
    }
}

/// Reads the size and the stars of all, with several hands.
fn measured(items: Vec<Item>) -> Vec<Tile> {
    let mut tiles: Vec<Tile> = items.into_iter().map(|item| Tile { item, aspect: 0.0, rating: 0 }).collect();
    let each = tiles.len().div_ceil(4).max(1);
    std::thread::scope(|s| {
        for part in tiles.chunks_mut(each) {
            s.spawn(move || {
                for t in part {
                    t.rating = meta::rating(&t.item.path);
                    if t.item.kind == Kind::Picture {
                        t.aspect = decode::size_of(&t.item.path).map_or(0.0, |(w, h)| w as f32 / h.max(1) as f32);
                    }
                }
            });
        }
    });
    tiles
}

fn starts(recent: &[PathBuf]) -> Vec<(String, Place)> {
    let mut out: Vec<PathBuf> = [Some(pictures()), dirs::home_dir(), dirs::download_dir(), dirs::desktop_dir(), dirs::document_dir(), dirs::video_dir()]
        .into_iter()
        .flatten()
        .chain(recent.iter().cloned())
        .filter(|p| p.is_dir())
        .collect();
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out.into_iter()
        .map(|p| {
            let name = if Some(&p) == dirs::home_dir().as_ref() { "Inicio".into() } else { files::name_of(&p) };
            (name, Place::Folder(Some(p)))
        })
        .collect()
}

fn labels() -> Vec<(String, Place)> {
    let mut all: Vec<String> = files::list(&pictures(), true).iter().flat_map(|i| meta::tags(&i.path)).collect();
    all.sort_by(|a, b| files::natural(a, b));
    all.dedup();
    all.into_iter().map(|t| (t.clone(), Place::Labels(Some(t)))).collect()
}

fn passes(t: &Tile, f: &Filter) -> bool {
    if f.kind.is_some_and(|k| k != t.item.kind) || t.rating < f.stars {
        return false;
    }
    if f.words.is_empty() {
        return true;
    }
    let d = files::local(t.item.changed);
    let text = format!("{} {} {} {}", t.item.name(), files::day_text(d), files::name_of(t.item.path.parent().unwrap_or(Path::new(""))), if f.words.len() > 1 { meta::tags(&t.item.path).join(" ") } else { String::new() });
    let text = text.to_lowercase();
    f.words.split_whitespace().all(|w| text.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searching() {
        let t = Tile { item: Item { path: "/x/Viaje/IMG_20.jpg".into(), kind: Kind::Picture, changed: 1_798_000_000, size: 1 }, aspect: 1.0, rating: 6 };
        let f = |words: &str, kind, stars| Filter { words: words.into(), kind, stars };
        assert!(passes(&t, &f("img diciembre", None, 0)));
        assert!(passes(&t, &f("viaje", Some(Kind::Picture), 6)));
        assert!(!passes(&t, &f("viaje enero", None, 0)));
        assert!(!passes(&t, &f("", Some(Kind::Video), 0)) && !passes(&t, &f("", None, 8)));
    }
}
