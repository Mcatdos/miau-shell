//! The drawer with every installed application.

use crate::app_search::search;
use crate::apps::{AppCategory, DesktopApp};
use crate::context_menu::{app_actions, recent_files, ContextMenuEntry, GlassContextMenu, NO_ICON};
use crate::glass_panel::GlassPanelOptions;
use crate::kwin_glass_bridge as kwin;
use crate::liquid_glass::{DesktopWidgetKind, LauncherSort, LauncherView, ShellConfig};
use crate::popup::{Popup, PopupSpec, Resizing};
use crate::state::{notify_pins_change, notify_widgets_change, sync_dock_overlay, SharedState};
use crate::tile_grid::{Shape, TileActions, TileGrid, TileLook, FACTS};
use crate::tile_rows::{group, Section};
use crate::ui;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{KeyboardMode, LayerShell};
use std::cell::{Cell, RefCell};
use std::cmp::{Ordering, Reverse};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

const WIDTH: i32 = 800;
const HEIGHT: i32 = 550;
/// Room for two rows and three columns of applications.
const SMALLEST_WIDTH: i32 = 420;
/// Room for all the categories.
const SMALLEST_HEIGHT: i32 = 470;
/// Three columns of data and room for the name.
const SMALLEST_WITH_DETAILS: i32 = 640;
/// Width of the categories: with their names, and with only the icons when the drawer is narrow.
const SIDE: i32 = 168;
const SIDE_NARROW: i32 = 44;
const NARROW: i32 = 640;
/// What is between the edges of the panel and the applications.
const AROUND: i32 = 36;
/// With fewer applications than these, letters above them are not needed.
const LETTERS_FROM: usize = 20;
/// Letters are together until they have these applications.
const LETTERS_WITH: usize = 8;
/// Width of the context menu, to align it with the button that opens it.
const MENU_WIDTH: i32 = 268;

/// How each view draws an application, and the least that a column takes: with more width there are more.
fn look(view: LauncherView) -> (TileLook, i32) {
    let (icon, shape, width) = match view {
        LauncherView::Huge => (96, Shape::Icons, 156),
        LauncherView::Large => (64, Shape::Icons, 134),
        LauncherView::Medium => (44, Shape::Icons, 116),
        LauncherView::Small => (32, Shape::Icons, 92),
        LauncherView::List => (24, Shape::Names, 200),
        LauncherView::Details => (24, Shape::Details, i32::MAX),
    };
    (TileLook { icon, shape }, width)
}

#[derive(Clone, Debug, PartialEq)]
enum Shown {
    /// Its position in the list of applications.
    App(usize),
    File(PathBuf),
}

#[derive(Clone)]
pub struct Launcher {
    popup: Popup,
    grid: TileGrid,
    state: SharedState,
    menu: GlassContextMenu,
    search: gtk4::SearchEntry,
    detail: gtk4::Label,
    /// What the grid shows, in order.
    shown: Rc<RefCell<Vec<Shown>>>,
    /// Files that the last search found.
    files: Rc<RefCell<Vec<PathBuf>>>,
    /// The search in progress: with another one, it stops.
    turn: Arc<AtomicU32>,
    category: Rc<Cell<AppCategory>>,
    side: Rc<Side>,
    title: gtk4::Label,
    /// What it is ordered by, written on its button.
    order: gtk4::Label,
    order_button: gtk4::Button,
    /// Names of the columns of `Shape::Details`, to order by them.
    columns: gtk4::Box,
    /// What the grid is showing the results of.
    searched: Rc<RefCell<String>>,
    /// The arrow keys are choosing an application.
    walking: Rc<Cell<bool>>,
    /// Result of the operation written in the search box.
    sum: gtk4::Button,
}

/// The categories, on the left.
struct Side {
    root: gtk4::Box,
    rows: Vec<SideRow>,
    /// Everything that is only seen when there is room.
    words: Vec<gtk4::Widget>,
}

struct SideRow {
    category: AppCategory,
    button: gtk4::Button,
    count: gtk4::Label,
}

impl Side {
    fn new() -> Self {
        let root = ui::vbox(1);
        root.add_css_class("launcher-side");
        // Its names would ask for all the width
        root.set_hexpand(false);
        let title = ui::label("Aplicaciones", "p-title");
        root.append(&title);
        let mut words: Vec<gtk4::Widget> = vec![title.upcast()];
        let mut rows = Vec::new();
        for category in AppCategory::FILTER_ALL {
            let (button, line, name) = side_button(category.icon(), category.short_label());
            let count = ui::label("", "p-detail");
            line.append(&count);
            words.extend([name.upcast(), count.clone().upcast()]);
            root.append(&button);
            rows.push(SideRow { category, button, count });
        }
        let room = ui::vbox(0);
        room.set_vexpand(true);
        root.append(&room);
        Self { root, rows, words }
    }

    /// Something to do, below the categories.
    fn action(&mut self, icon: &str, name: &str, tip: &str) -> gtk4::Button {
        let (button, _, label) = side_button(icon, name);
        button.set_tooltip_text(Some(tip));
        self.words.push(label.upcast());
        self.root.append(&button);
        button
    }

    fn set_narrow(&self, narrow: bool) {
        self.root.set_size_request(if narrow { SIDE_NARROW } else { SIDE }, -1);
        self.words.iter().for_each(|w| w.set_visible(!narrow));
        self.rows.iter().for_each(|r| r.button.set_has_tooltip(narrow));
    }

    fn mark(&self, category: AppCategory) {
        for row in &self.rows {
            if row.category == category {
                row.button.add_css_class("launcher-side-on");
            } else {
                row.button.remove_css_class("launcher-side-on");
            }
        }
    }

    /// The empty ones are not shown.
    fn count(&self, apps: &[DesktopApp], with_settings: bool) {
        for row in &self.rows {
            let all = row.category == AppCategory::All;
            let n = apps.iter().filter(|a| if all { !a.is_setting() } else { a.category == row.category }).count();
            row.button.set_visible(all || n > 0 && (with_settings || row.category != AppCategory::Settings));
            row.count.set_text(&n.to_string());
        }
    }
}

fn side_button(icon: &str, name: &str) -> (gtk4::Button, gtk4::Box, gtk4::Label) {
    let line = ui::hbox(10);
    line.append(&ui::icon(icon, 16));
    let label = ui::label(name, "p-text");
    label.set_hexpand(true);
    line.append(&label);
    let button = gtk4::Button::new();
    button.set_child(Some(&line));
    button.set_tooltip_text(Some(name));
    button.set_can_focus(false);
    (button, line, label)
}

/// A button with text that opens a menu.
fn menu_button(text: &str, tip: &str) -> (gtk4::Button, gtk4::Label) {
    let line = ui::hbox(6);
    let label = ui::label(text, "p-text");
    label.set_ellipsize(gtk4::pango::EllipsizeMode::None);
    line.append(&label);
    line.append(&ui::icon("pan-down-symbolic", 12));
    let button = gtk4::Button::new();
    button.add_css_class("launcher-menu");
    button.set_child(Some(&line));
    button.set_tooltip_text(Some(tip));
    button.set_valign(gtk4::Align::Center);
    (button, label)
}

impl Launcher {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
        menu: GlassContextMenu,
    ) -> Self {
        let root = ui::vbox(0);
        root.add_css_class("p-panel");
        root.append(&ui::grip());

        let mut side = Side::new();
        let settings = side.action("configure-symbolic", "Preferencias", "Abre las Preferencias del sistema");
        let power = side.action("system-shutdown-symbolic", "Apagar…", "Apagar, reiniciar, suspender o cerrar sesión");
        let both = ui::hbox(8);
        both.set_vexpand(true);
        both.append(&side.root);
        let main = ui::vbox(0);
        main.set_hexpand(true);
        both.append(&main);
        root.append(&both);

        let search = gtk4::SearchEntry::new();
        search.add_css_class("p-search");
        search.set_placeholder_text(Some("Buscar apps, ajustes y archivos"));
        search.set_search_delay(60);
        main.append(&search);
        let sum = gtk4::Button::with_label("");
        sum.add_css_class("launcher-sum");
        sum.set_tooltip_text(Some("Copiar el resultado"));
        sum.set_visible(false);
        main.append(&sum);

        // What is below, and how it is seen
        let head = ui::hbox(6);
        head.add_css_class("launcher-head");
        let title = ui::label("", "launcher-title");
        let detail = ui::label("", "p-detail");
        detail.set_hexpand(true);
        let (sort, order) = menu_button("", "Cambiar el orden");
        let (view, _) = menu_button("Vista", "Cómo se ven las apps (también con Ctrl y la rueda)");
        head.append(&title);
        head.append(&detail);
        head.append(&sort);
        head.append(&view);
        main.append(&head);

        let popup = Popup::new(
            app,
            &state,
            monitor,
            PopupSpec {
                title: "MiauShell Apps",
                namespace: "miau-launcher",
                slot: kwin::SLOT_LAUNCHER,
                win_id: kwin::WIN_LAUNCHER,
                glass: GlassPanelOptions::launcher(),
                // And the title, when there is room for it
                drag_zone: |x, y, w, _| y <= 22.0 || (y <= 58.0 && x <= SIDE as f64 && w >= NARROW as f64),
                strict_focus: false,
                grab_keyboard: true,
                quick: true,
            },
            &root,
        );
        let me = Self {
            popup: popup.clone(),
            grid: TileGrid::new(look(state.borrow().config.launcher_view).0),
            state: state.clone(),
            menu: menu.clone(),
            search: search.clone(),
            detail,
            shown: Rc::new(RefCell::new(Vec::new())),
            files: Rc::default(),
            turn: Arc::default(),
            category: Rc::new(Cell::new(AppCategory::All)),
            side: Rc::new(side),
            title,
            order,
            order_button: sort.clone(),
            columns: ui::hbox(10),
            searched: Rc::default(),
            walking: Rc::new(Cell::new(false)),
            sum: sum.clone(),
        };
        {
            let me = me.clone();
            sum.connect_clicked(move |_| me.copy_sum());
        }
        for row in &me.side.rows {
            let (me, category) = (me.clone(), row.category);
            row.button.connect_clicked(move |_| me.pick(category));
        }
        me.grid.set_actions(me.tile_actions());
        me.columns.add_css_class("launcher-columns");
        main.append(&me.columns);
        main.append(&me.grid.scroll);

        {
            let me = me.clone();
            sort.connect_clicked(move |b| me.sort_menu(b));
        }
        {
            let me = me.clone();
            view.connect_clicked(move |b| me.view_menu(b));
        }
        {
            // Like in a file manager
            let (me, turned) = (me.clone(), Cell::new(0.0));
            let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
            wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
            wheel.connect_scroll(move |wheel, _, dy| {
                if !wheel.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
                    return glib::Propagation::Proceed;
                }
                turned.set(turned.get() + if wheel.unit() == gdk::ScrollUnit::Surface { dy / 60.0 } else { dy });
                if f64::abs(turned.get()) >= 1.0 {
                    let down = turned.replace(0.0) > 0.0;
                    let now = me.state.borrow().config.launcher_view;
                    let at = LauncherView::ALL.iter().position(|(v, _)| *v == now).unwrap_or(0);
                    let next = if down { at + 1 } else { at.wrapping_sub(1) };
                    if let Some((view, _)) = LauncherView::ALL.get(next) {
                        me.change(|c| c.launcher_view = *view);
                    }
                }
                glib::Propagation::Stop
            });
            root.add_controller(wheel);
        }
        {
            let me = me.clone();
            settings.connect_clicked(move |_| {
                me.hide();
                let app = me.state.borrow().app_by_id("systemsettings.desktop").cloned();
                match app {
                    Some(app) => app.launch(),
                    None => crate::apps::run_command("systemsettings", &[]),
                }
            });
        }
        {
            let me = me.clone();
            power.connect_clicked(move |b| {
                // Beside it: the drawer stays in sight
                if let Some(r) = b.compute_bounds(&me.popup.win) {
                    me.session_menu((r.x() + r.width()) as i32 + 6, (r.y() + r.height()) as i32 - 41);
                }
            });
        }
        {
            let me = me.clone();
            search.connect_search_changed(move |_| me.refresh(false));
        }
        {
            let me = me.clone();
            search.connect_activate(move |_| {
                // `search-changed` comes a bit later: use what is written right now
                if *me.searched.borrow() != me.search.text() {
                    me.refresh(false);
                }
                if me.sum.is_visible() && !me.walking.get() {
                    return me.copy_sum();
                }
                me.launch(me.grid.selected().unwrap_or(0));
            });
        }
        {
            // With something written, the box keeps Esc for itself
            let popup = popup.clone();
            search.connect_stop_search(move |_| popup.hide());
        }
        {
            // The arrows walk through the applications without leaving the search box
            let me = me.clone();
            let keys = gtk4::EventControllerKey::new();
            keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
            keys.connect_key_pressed(move |_, key, _, _| {
                let sideways = matches!(key, gdk::Key::Left | gdk::Key::Right);
                if !sideways && !matches!(key, gdk::Key::Up | gdk::Key::Down) {
                    return glib::Propagation::Proceed;
                }
                // Until the first one is chosen, left and right belong to the text
                if (sideways && !me.walking.get()) || !me.grid.move_selection(key) {
                    return glib::Propagation::Proceed;
                }
                me.walking.set(true);
                glib::Propagation::Stop
            });
            search.add_controller(keys);
        }

        {
            let st = state.clone();
            popup.connect_moved(move |x, y| {
                let mut s = st.borrow_mut();
                s.config.launcher_x = Some(x);
                s.config.launcher_y = Some(y);
                s.config.save();
            });
        }
        {
            let (apply, least, st) = (me.clone(), me.clone(), state.clone());
            popup.make_resizable(Resizing {
                smallest: Box::new(move || (least.smallest_width(), SMALLEST_HEIGHT)),
                apply: Box::new(move |w, _| {
                    let before = apply.grid.columns();
                    apply.fit_columns(w);
                    // The most used ones are always one whole row
                    if before != apply.grid.columns() && apply.grid.scroll.vadjustment().value() < 1.0 {
                        apply.refresh(true);
                    }
                }),
                done: Box::new(move |x, y, w, h| {
                    let mut s = st.borrow_mut();
                    (s.config.launcher_x, s.config.launcher_y) = (Some(x), Some(y));
                    s.config.launcher_size = Some((w, h));
                    s.config.save();
                }),
            });
        }
        {
            let (st, menu) = (state.clone(), menu);
            popup.keep_open_while(move || {
                let s = st.borrow();
                let on_the_dock = s.last_dock_click.is_some_and(|t| t.elapsed() < Duration::from_millis(650));
                s.quick_panel_visible || on_the_dock || menu.is_visible()
            });
        }
        {
            let me = me.clone();
            popup.connect_visibility(move |open| {
                me.state.borrow_mut().launcher_visible = open;
                sync_dock_overlay(&me.state);
                if !open {
                    me.menu.hide();
                    me.grid.clear();
                    me.shown.borrow_mut().clear();
                    me.files.borrow_mut().clear();
                    me.turn.fetch_add(1, Relaxed);
                }
            });
        }
        {
            let me = me.clone();
            let refresh: Rc<dyn Fn()> = Rc::new(move || {
                if me.popup.is_visible() {
                    me.refresh(true);
                }
            });
            let mut s = state.borrow_mut();
            s.on_pins_change.push(refresh.clone());
            s.on_layout_change.push(refresh);
        }
        {
            // Once the session has settled: the launcher should find its icons ready
            let me = me.clone();
            glib::timeout_add_local_once(Duration::from_secs(5), move || {
                me.popup.prepare();
                me.warm_up_icons();
            });
        }
        me
    }

    fn warm_up_icons(&self) {
        let names = self.state.borrow().apps.iter().filter(|a| !a.is_setting()).map(|a| a.icon.clone()).collect();
        crate::icons::warm_up(names, self.grid.look().icon);
    }

    /// It may be asked to open in a moment.
    pub fn get_ready(&self) {
        self.popup.prepare();
    }

    fn smallest_width(&self) -> i32 {
        if self.grid.look().shape == Shape::Details { SMALLEST_WITH_DETAILS } else { SMALLEST_WIDTH }
    }

    /// The size chosen by the user, as long as it fits on this screen.
    fn apply_size(&self) {
        let (w, h) = self.state.borrow().config.launcher_size.unwrap_or((WIDTH, HEIGHT));
        let (most_w, most_h) = self.popup.largest();
        let (w, h) = (w.max(self.smallest_width()).min(most_w), h.min(most_h));
        self.fit_columns(w);
        self.popup.set_size(w, h);
    }

    fn fit_columns(&self, w: i32) {
        let (_, width) = look(self.state.borrow().config.launcher_view);
        let narrow = w < NARROW;
        self.side.set_narrow(narrow);
        let room = w - AROUND - if narrow { SIDE_NARROW } else { SIDE };
        self.grid.set_columns((room / width).max(1) as usize);
    }

    pub fn toggle(&self) {
        if self.popup.is_visible() {
            self.hide();
            return;
        }
        if self.state.borrow_mut().refresh_apps() {
            notify_pins_change(&self.state);
            self.warm_up_icons();
        }
        self.use_view();
        self.search.set_text("");
        self.category.set(AppCategory::All);
        self.refresh(false);
        let saved = {
            let c = &self.state.borrow().config;
            c.launcher_x.zip(c.launcher_y)
        };
        self.popup.open_free(saved);
        self.search.grab_focus();
    }

    pub fn hide(&self) {
        self.popup.hide();
    }

    /// Takes the view from the configuration.
    fn use_view(&self) {
        let (look, _) = look(self.state.borrow().config.launcher_view);
        self.grid.set_look(look);
        self.columns.set_visible(look.shape == Shape::Details);
        self.apply_size();
    }

    /// Changes how the applications are shown or ordered.
    fn change(&self, how: impl FnOnce(&mut ShellConfig)) {
        {
            let mut s = self.state.borrow_mut();
            how(&mut s.config);
            s.config.save();
        }
        self.use_view();
        self.popup.refit();
        self.refresh(true);
        if self.popup.is_visible() {
            // The menu took the keyboard: give it back, to keep typing
            self.search.grab_focus();
            self.search.set_position(-1);
        }
    }

    fn pick(&self, category: AppCategory) {
        self.category.set(category);
        // What was being looked for is over
        self.search.set_text("");
        self.refresh(false);
        // The click took the keyboard: give it back, to keep typing
        if self.popup.is_visible() {
            self.search.grab_focus();
        }
    }

    /// In the middle of the screen; if it was already there, also with its first size.
    fn center(&self) {
        {
            let mut s = self.state.borrow_mut();
            let c = &mut s.config;
            if c.launcher_x.take().is_none() && c.launcher_y.take().is_none() {
                c.launcher_size = None;
            }
            c.launcher_y = None;
            c.save();
        }
        self.apply_size();
        self.popup.center();
    }

    /// Another order; the same one again turns it around.
    fn order_by(&self, sort: LauncherSort) {
        self.change(|c| {
            c.launcher_reversed = c.launcher_sort == sort && !c.launcher_reversed;
            c.launcher_sort = sort;
        });
    }

    /// The names above the columns, with the arrow of the one that orders.
    fn fill_columns(&self, sort: LauncherSort, reversed: bool) {
        ui::clear(&self.columns);
        let widths = [-1, FACTS[0], FACTS[1], FACTS[2]];
        let names = [
            (LauncherSort::Name, "Nombre", false),
            (LauncherSort::Category, "Categoría", false),
            (LauncherSort::Recent, "Modificada", true),
            (LauncherSort::Size, "Tamaño", true),
        ];
        for ((by, name, down), width) in names.into_iter().zip(widths) {
            let arrow = match (by == sort, down != reversed) {
                (false, _) => "",
                (_, true) => " ▾",
                (_, false) => " ▴",
            };
            let b = gtk4::Button::new();
            let text = ui::label(&format!("{name}{arrow}"), "p-detail");
            text.set_max_width_chars(1);
            text.set_hexpand(true);
            b.set_child(Some(&text));
            b.set_hexpand(width < 0);
            b.set_size_request(width, -1);
            b.set_can_focus(false);
            let me = self.clone();
            // It is replaced by what it does
            b.connect_clicked(move |_| {
                let me = me.clone();
                glib::idle_add_local_once(move || me.order_by(by));
            });
            self.columns.append(&b);
        }
    }

    /// The sizes are only looked for when they are going to be seen.
    fn find_sizes(&self) {
        let me = self.clone();
        crate::app_facts::find_sizes(&self.state.borrow().apps, move || {
            if me.popup.is_visible() {
                me.refresh(true);
            }
        });
    }

    /// While another panel of the shell is open next to it, let that one receive the keyboard too.
    pub fn share_keyboard(&self, share: bool) {
        if gtk4_layer_shell::is_supported() && self.popup.is_visible() {
            self.popup.win.set_keyboard_mode(if share {
                KeyboardMode::OnDemand
            } else {
                KeyboardMode::Exclusive
            });
        }
    }

    /// Fills the grid for the current search, category and order.
    /// `rebuild` also when it is the same list: something else about the applications changed.
    fn refresh(&self, rebuild: bool) {
        let query = self.search.text().to_string();
        *self.searched.borrow_mut() = query.clone();
        let searching = !query.trim().is_empty();
        let sum = crate::calc::answer(&query);
        self.sum.set_visible(sum.is_some());
        if let Some(r) = &sum {
            self.sum.set_label(&format!("= {r}"));
        }
        // It looks everywhere: what is not here may be in another category
        if searching {
            self.category.set(AppCategory::All);
        }
        let category = self.category.get();
        let s = self.state.borrow();
        let apps = &s.apps;
        let reversed = s.config.launcher_reversed;
        let details = self.grid.look().shape == Shape::Details;
        // The pages of the settings do not have a size, a date or a category
        let settings = category == AppCategory::Settings;
        let sort = if settings { LauncherSort::Name } else { s.config.launcher_sort };
        let uses = if searching { Default::default() } else { crate::app_facts::uses() };
        let mut list = search(apps, &query);
        list.retain(|(_, i)| match category {
            // Between the applications there are too many: they have their own category
            AppCategory::All => !apps[*i].is_setting() || searching && s.config.launcher_settings,
            other => apps[*i].category == other,
        });
        let times = |id: &str| uses.get(id).map_or((0, 0), |u| (u.times, u.last));
        list.sort_by(|(score_a, a), (score_b, b)| {
            let (a, b) = (&apps[*a], &apps[*b]);
            let by_name = || a.name_lower.cmp(&b.name_lower);
            if searching {
                // The closest first, and the pinned ones between two alike
                let pinned = || s.is_pinned(&b.id).cmp(&s.is_pinned(&a.id));
                return score_b.cmp(score_a).then_with(pinned).then_with(|| a.is_setting().cmp(&b.is_setting())).then_with(by_name);
            }
            let turn = |o: Ordering| if reversed { o.reverse() } else { o };
            match sort {
                LauncherSort::Name => turn(by_name()),
                LauncherSort::Recent => turn(b.modified_secs.cmp(&a.modified_secs)).then_with(by_name),
                LauncherSort::Size => match (crate::app_facts::size(&a.id), crate::app_facts::size(&b.id)) {
                    (Some(a), Some(b)) => turn(b.cmp(&a)),
                    // The unknown ones, at the end in both directions
                    (a, b) => a.is_none().cmp(&b.is_none()),
                }
                .then_with(by_name),
                LauncherSort::Used => turn(times(&b.id).cmp(&times(&a.id))).then_with(by_name),
                LauncherSort::Category => turn(a.category.short_label().cmp(b.category.short_label())).then_with(by_name),
            }
        });
        let list: Vec<usize> = list.into_iter().map(|(_, i)| i).collect();
        let found = list.len();
        let mut parts: Vec<Section> = Vec::new();
        let mut all: Vec<Shown> = Vec::new();
        if searching {
            let setting_first = list.first().is_some_and(|i| apps[*i].is_setting());
            // The kind of the closest one goes first: it is what Enter opens
            for settings in [setting_first, !setting_first] {
                let before = all.len();
                all.extend(list.iter().filter(|i| apps[**i].is_setting() == settings).map(|i| Shown::App(*i)));
                let title = if settings { "Ajustes del sistema" } else { "Aplicaciones" };
                parts.push(Section { title: title.into(), count: all.len() - before });
            }
        } else {
            if category == AppCategory::All && sort != LauncherSort::Used {
                let row = if self.grid.look().shape == Shape::Icons { self.grid.columns() } else { 5 };
                let mut most: Vec<usize> = list.iter().copied().filter(|i| times(&apps[*i].id).0 > 0).collect();
                most.sort_by_key(|i| Reverse(times(&apps[*i].id)));
                most.truncate(row);
                if most.len() >= row.min(4) {
                    parts.push(Section { title: "Las que más usas".into(), count: most.len() });
                    all.extend(most.into_iter().map(Shown::App));
                }
            }
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let name = |i: &usize| landmark(&apps[*i], sort, now, times(&apps[*i].id).0);
            let mut groups = if sort == LauncherSort::Name && found <= LETTERS_FROM {
                vec![Section { title: String::new(), count: found }]
            } else {
                group(list.iter().map(name), if sort == LauncherSort::Name { LETTERS_WITH } else { 0 })
            };
            if let [only] = groups.as_mut_slice() {
                only.title = if parts.is_empty() { String::new() } else { "Todas".into() };
            }
            parts.append(&mut groups);
            all.extend(list.into_iter().map(Shown::App));
            self.side.count(apps, s.config.launcher_settings);
        }
        let look_for_files = searching && s.config.launcher_files;
        drop(s);
        if !rebuild {
            // The ones of the last search that still fit stay until the new ones come
            self.files.borrow_mut().retain(|f| look_for_files && crate::recents::fits(&query, f));
            self.look_for_files(look_for_files.then(|| query.clone()));
        }
        let files = self.files.borrow().len();
        all.extend(self.files.borrow().iter().cloned().map(Shown::File));
        parts.push(Section { title: "Archivos y carpetas".into(), count: files });
        parts.retain(|p| p.count > 0);

        self.side.mark(category);
        self.title.set_text(if searching { "Resultados" } else { category.section_label() });
        let by = LauncherSort::ALL.iter().find(|(by, _)| *by == sort).map_or("", |(_, name)| name);
        self.order.set_text(&format!("Orden: {}", by.to_lowercase()));
        // A search has its own order, and these pages too
        self.order_button.set_visible(!searching && !settings);
        self.columns.set_visible(details && !searching && !settings);
        if details {
            self.fill_columns(sort, reversed);
        }
        if details || sort == LauncherSort::Size {
            self.find_sizes();
        }
        self.detail.set_text(&match found + files {
            0 if sum.is_some() => "Enter copia el resultado".to_string(),
            0 => "Nada coincide".to_string(),
            n if searching => format!("{n} · Enter abre el primero"),
            _ => String::new(),
        });
        self.walking.set(false);
        if !rebuild && *self.shown.borrow() == all && self.grid.shows(&parts) {
            self.grid.to_top();
        } else {
            *self.shown.borrow_mut() = all;
            self.grid.set_sections(parts);
        }
        // What Enter would open
        self.grid.select(searching.then_some(0));
    }

    /// Asks the disk, a moment after the last letter.
    fn look_for_files(&self, query: Option<String>) {
        let turn = self.turn.fetch_add(1, Relaxed) + 1;
        let Some(query) = query else { return };
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(140), move || {
            if me.turn.load(Relaxed) != turn {
                return;
            }
            let now = me.turn.clone();
            let home = dirs::home_dir().unwrap_or_default();
            let work = move || crate::recents::search(&query, &home, || now.load(Relaxed) == turn);
            ui::background(work, move |found| {
                if me.turn.load(Relaxed) == turn && me.popup.is_visible() && *me.files.borrow() != found {
                    me.files.replace(found);
                    let chosen = me.grid.selected();
                    me.refresh(true);
                    // What the arrows had chosen is still in its place
                    me.grid.select(chosen.or(Some(0)));
                }
            });
        });
    }

    fn copy_sum(&self) {
        let text = self.sum.label().unwrap_or_default();
        // Without the commas of the thousands, to paste it anywhere
        let plain = text.trim_start_matches("= ").replace(',', "");
        self.sum.clipboard().set_text(&plain);
        self.detail.set_text("Resultado copiado");
    }

    fn tile_actions(&self) -> TileActions {
        let (fill, open, options) = (self.clone(), self.clone(), self.clone());
        TileActions {
            fill: Box::new(move |tile, index| {
                let shown = fill.shown.borrow();
                let state = fill.state.borrow();
                let app = match shown.get(index) {
                    Some(Shown::App(i)) => state.apps.get(*i),
                    Some(Shown::File(path)) => return fill.fill_file(tile, path),
                    None => None,
                };
                let Some(app) = app else { return };
                crate::icons::set_icon(&tile.icon, &app.icon, fill.grid.look().icon);
                tile.name.set_text(&app.name);
                let pinned = state.is_pinned(&app.id);
                let detail = if app.is_setting() {
                    "Ajustes del sistema".to_string()
                } else {
                    format!("{} · {}", app.category.short_label(), app.formatted_date())
                };
                let facts = [app.category.short_label().to_string(), app.formatted_date(), crate::app_facts::size_text(&app.id)];
                for (label, fact) in tile.facts.iter().zip(facts) {
                    label.set_text(&fact);
                }
                let pinned = if pinned { " · fijada en la barra" } else { "" };
                tile.root.set_tooltip_text(Some(&format!("{}\n{detail}{pinned}", app.name)));
            }),
            open: Box::new(move |index| open.launch(index)),
            options: Box::new(move |index, tile, x, y| {
                let at = tile.compute_point(&options.popup.win, &gtk4::graphene::Point::new(x as f32, y as f32));
                let Some(p) = at else { return };
                if let Some(app) = options.app_at(index) {
                    options.app_menu(app, p.x() as i32, p.y() as i32);
                } else if let Some(file) = options.file_at(index) {
                    options.file_menu(file, p.x() as i32, p.y() as i32);
                }
            }),
        }
    }

    fn app_at(&self, position: usize) -> Option<DesktopApp> {
        let Shown::App(index) = *self.shown.borrow().get(position)? else { return None };
        self.state.borrow().apps.get(index).cloned()
    }

    fn file_at(&self, position: usize) -> Option<PathBuf> {
        match self.shown.borrow().get(position)? {
            Shown::File(path) => Some(path.clone()),
            Shown::App(_) => None,
        }
    }

    fn fill_file(&self, tile: &crate::tile_grid::Tile, path: &Path) {
        crate::icons::set_icon(&tile.icon, &crate::recents::icon_of(path), self.grid.look().icon);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        tile.name.set_text(&name);
        let folder = path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        tile.root.set_tooltip_text(Some(&format!("{name}\n{folder}")));
        if tile.facts.is_empty() {
            return;
        }
        let about = std::fs::metadata(path).ok();
        let changed = about.as_ref().and_then(|m| m.modified().ok()).map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%d/%m/%Y").to_string());
        let size = about.filter(|m| m.is_file()).map(|m| glib::format_size(m.len()).to_string());
        let place = path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        for (label, fact) in tile.facts.iter().zip([place, changed, size]) {
            label.set_text(fact.as_deref().unwrap_or("—"));
        }
    }

    fn file_menu(&self, path: PathBuf, x: i32, y: i32) {
        let uri = gtk4::gio::File::for_path(&path).uri().to_string();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let folder = path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let action = |icon: &str, label: &str, run: Box<dyn Fn()>| {
            let me = self.clone();
            ContextMenuEntry::Action {
                icon: icon.into(),
                label: label.into(),
                destructive: false,
                on_click: Box::new(move || {
                    me.hide();
                    run();
                }),
            }
        };
        let (open, show, copy) = (uri.clone(), uri, path.to_string_lossy().into_owned());
        let entries = vec![
            header(&crate::recents::icon_of(&path), &name, Some(&folder)),
            ContextMenuEntry::Separator,
            action("document-open-symbolic", "Abrir", Box::new(move || crate::apps::open_uri(&open))),
            action("folder-open-symbolic", "Mostrar en su carpeta", Box::new(move || crate::apps::show_in_folder(show.clone()))),
            action("edit-copy-path-symbolic", "Copiar la ruta", Box::new(move || crate::tools::copy(&copy))),
        ];
        self.menu.show_at(x, y, false, entries);
    }

    fn launch(&self, position: usize) {
        let (app, file) = (self.app_at(position), self.file_at(position));
        if app.is_some() || file.is_some() {
            self.menu.hide();
            self.hide();
        }
        if let Some(app) = app {
            app.launch();
        } else if let Some(file) = file {
            crate::apps::open_uri(&gtk4::gio::File::for_path(file).uri());
        }
    }

    // ---------------------------------------------------------------- menus

    /// Point under a button of the header where its menu goes.
    fn below(&self, button: &gtk4::Button) -> Option<(i32, i32)> {
        let r = button.compute_bounds(&self.popup.win)?;
        Some(((r.x() + r.width()) as i32 - MENU_WIDTH, (r.y() + r.height()) as i32 + 6))
    }

    fn sort_menu(&self, button: &gtk4::Button) {
        let Some((x, y)) = self.below(button) else {
            return;
        };
        let (current, reversed) = {
            let c = &self.state.borrow().config;
            (c.launcher_sort, c.launcher_reversed)
        };
        let mut entries = vec![header("view-sort-ascending-symbolic", "Ordenar por", None), ContextMenuEntry::Separator];
        for (sort, name) in LauncherSort::ALL {
            let me = self.clone();
            entries.push(choice(sort == current, name, move || {
                me.change(|c| (c.launcher_sort, c.launcher_reversed) = (sort, false));
            }));
        }
        let me = self.clone();
        entries.push(ContextMenuEntry::Separator);
        entries.push(choice(reversed, "Al revés", move || me.change(|c| c.launcher_reversed = !reversed)));
        self.menu.show_at(x, y, false, entries);
    }

    fn view_menu(&self, button: &gtk4::Button) {
        let Some((x, y)) = self.below(button) else {
            return;
        };
        let current = self.state.borrow().config.launcher_view;
        let mut entries = vec![header("view-list-icons-symbolic", "Ver como", None), ContextMenuEntry::Separator];
        for (view, name) in LauncherView::ALL {
            let me = self.clone();
            entries.push(choice(view == current, name, move || me.change(|c| c.launcher_view = view)));
        }
        let me = self.clone();
        entries.push(ContextMenuEntry::Separator);
        entries.push(choice(false, "Volver al centro", move || me.center()));
        self.menu.show_at(x, y, false, entries);
    }

    fn app_menu(&self, app: DesktopApp, x: i32, y: i32) {
        let pinned = self.state.borrow().is_pinned(&app.id);
        let detail = if pinned { "Fijada en la barra" } else { app.category.short_label() };
        let open = {
            let (me, app) = (self.clone(), app.clone());
            Box::new(move || {
                me.hide();
                app.launch();
            })
        };
        let pin = {
            let (st, id) = (self.state.clone(), app.id.clone());
            Box::new(move || {
                st.borrow_mut().toggle_pin(&id);
                notify_pins_change(&st);
            })
        };
        let shortcut = {
            let (st, id) = (self.state.clone(), app.id.clone());
            Box::new(move || {
                st.borrow_mut()
                    .add_desktop_widget(DesktopWidgetKind::AppShortcut { app_id: id.clone() }, 112, 118);
                notify_widgets_change(&st);
            })
        };
        let action = |icon: &str, label: &str, on_click| ContextMenuEntry::Action {
            icon: icon.into(),
            label: label.into(),
            destructive: false,
            on_click,
        };
        let mut entries = vec![
            header(&app.icon, &app.name, Some(detail)),
            ContextMenuEntry::Separator,
            action("media-playback-start-symbolic", "Abrir", open),
            action(
                if pinned { "window-unpin-symbolic" } else { "window-pin-symbolic" },
                if pinned { "Quitar de la barra" } else { "Fijar en la barra" },
                pin,
            ),
            action("user-desktop-symbolic", "Poner en el escritorio", shortcut),
        ];
        let extra = app_actions(&app);
        if !extra.is_empty() {
            entries.push(ContextMenuEntry::Separator);
            entries.extend(extra);
        }
        entries.extend(recent_files(&app));
        if matches!(entries.last(), Some(ContextMenuEntry::Separator)) {
            entries.pop();
        }
        self.menu.show_at(x, y, false, entries);
    }

    /// Every option asks for confirmation in the same place. `y` is where the menu ends, with room
    /// below for the confirmation of the last one.
    fn session_menu(&self, x: i32, y: i32) {
        const OPTIONS: [(&str, &str, &str, &str); 3] = [
            ("poweroff", "system-shutdown-symbolic", "Apagar", "¿Apagar el equipo?"),
            ("reboot", "system-reboot-symbolic", "Reiniciar", "¿Reiniciar el equipo?"),
            ("logout", "system-log-out-symbolic", "Cerrar sesión", "¿Cerrar la sesión?"),
        ];
        let mut entries = vec![header("system-shutdown-symbolic", "Sesión", None), ContextMenuEntry::Separator];
        let at_once = [
            (true, "lock", "system-lock-screen-symbolic", "Bloquear"),
            (true, "suspend", "system-suspend-symbolic", "Suspender"),
            (crate::sys_control::can_hibernate(), "hibernate", "system-suspend-hibernate-symbolic", "Hibernar"),
            (crate::sys_control::has_other_users(), "switch", "system-switch-user-symbolic", "Cambiar de usuario"),
        ];
        // Nothing is lost with these: they do not ask
        for (_, action, icon, label) in at_once.into_iter().filter(|o| o.0) {
            let me = self.clone();
            entries.push(ContextMenuEntry::Action {
                icon: icon.into(),
                label: label.into(),
                destructive: false,
                on_click: Box::new(move || {
                    me.hide();
                    crate::sys_control::run_session_action(action);
                }),
            });
        }
        let first = entries.len() as i32 - 2;
        entries.push(ContextMenuEntry::Separator);
        for (row, (action, icon, label, question)) in OPTIONS.into_iter().enumerate() {
            let me = self.clone();
            entries.push(ContextMenuEntry::Submenu {
                icon: icon.into(),
                label: format!("{label}…"),
                on_click: Box::new(move || {
                    let launcher = me.clone();
                    let confirm = vec![
                        header(icon, question, Some("Guarda antes tu trabajo")),
                        ContextMenuEntry::Separator,
                        ContextMenuEntry::Action {
                            icon: "dialog-cancel-symbolic".into(),
                            label: "Cancelar".into(),
                            destructive: false,
                            on_click: Box::new(|| {}),
                        },
                        ContextMenuEntry::Action {
                            icon: icon.into(),
                            label: label.into(),
                            destructive: true,
                            on_click: Box::new(move || {
                                launcher.hide();
                                crate::sys_control::run_session_action(action);
                            }),
                        },
                    ];
                    // One row lower per option: "Cancelar" ends up under the pointer, so a double
                    // click never confirms
                    me.menu.show_at(x, me.menu.top() + (first + row as i32) * 41, false, confirm);
                }),
            });
        }
        self.menu.show_at(x, y, true, entries);
    }
}

/// What is written above an application and the ones like it, in this order.
fn landmark(app: &DesktopApp, sort: LauncherSort, now: u64, times: u32) -> String {
    const DAY: u64 = 24 * 3600;
    const MB: u64 = 1_000_000;
    let text = match sort {
        LauncherSort::Name => return initial(&app.name_lower),
        LauncherSort::Category => app.category.section_label(),
        LauncherSort::Used if times > 0 => "Las que más usas",
        LauncherSort::Used => "Sin abrir todavía",
        LauncherSort::Recent => match now.saturating_sub(app.modified_secs) / DAY {
            0 => "Último día",
            1..=6 => "Última semana",
            7..=30 => "Último mes",
            31..=364 => "Último año",
            _ => "Hace más de un año",
        },
        LauncherSort::Size => match crate::app_facts::size(&app.id).map(|b| b / MB) {
            None => "Sin tamaño conocido",
            Some(1000..) => "Más de 1 GB",
            Some(100..) => "De 100 MB a 1 GB",
            Some(10..) => "De 10 a 100 MB",
            Some(_) => "Menos de 10 MB",
        },
    };
    text.into()
}

/// The letter under which a name is looked for.
fn initial(name: &str) -> String {
    let c = name.chars().next().unwrap_or('#');
    let plain = match c {
        'á' | 'à' | 'ä' | 'â' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        c if c.is_alphabetic() => c,
        _ => '#',
    };
    plain.to_uppercase().to_string()
}

/// An option of a menu, with a mark if it is the one in use.
fn choice(on: bool, label: &str, run: impl Fn() + 'static) -> ContextMenuEntry {
    ContextMenuEntry::Action {
        icon: if on { "object-select-symbolic" } else { NO_ICON }.into(),
        label: label.into(),
        destructive: false,
        on_click: Box::new(run),
    }
}

fn header(icon: &str, title: &str, detail: Option<&str>) -> ContextMenuEntry {
    ContextMenuEntry::Header {
        icon: icon.into(),
        title: title.into(),
        subtitle: detail.map(Into::into),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_of_the_names() {
        assert_eq!(["ñandú", "élite", "7-zip", "", "krita"].map(initial), ["Ñ", "E", "#", "#", "K"]);
    }
}
