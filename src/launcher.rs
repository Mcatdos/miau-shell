//! The drawer with every installed application.

use crate::app_search::search;
use crate::apps::{AppCategory, DesktopApp};
use crate::context_menu::{ContextMenuEntry, GlassContextMenu};
use crate::glass_panel::GlassPanelOptions;
use crate::kwin_glass_bridge as kwin;
use crate::liquid_glass::{DesktopWidgetKind, LauncherSort};
use crate::popup::{Popup, PopupSpec};
use crate::state::{notify_pins_change, notify_widgets_change, sync_dock_overlay, SharedState};
use crate::ui;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{KeyboardMode, LayerShell};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const WIDTH: i32 = 620;
const HEIGHT: i32 = 500;
const COLUMNS: u32 = 5;
const ICON: i32 = 44;
/// Width of the context menu, to align it with the button that opens it.
const MENU_WIDTH: i32 = 268;

#[derive(Clone)]
pub struct Launcher {
    popup: Popup,
    state: SharedState,
    menu: GlassContextMenu,
    search: gtk4::SearchEntry,
    detail: gtk4::Label,
    scroll: gtk4::ScrolledWindow,
    /// What the grid shows, in order. The model only holds positions of this list.
    shown: Rc<RefCell<Vec<DesktopApp>>>,
    model: gio::ListStore,
    category: Rc<Cell<AppCategory>>,
    tabs: gtk4::Box,
    glide: Rc<Glide>,
}

impl Launcher {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
        menu: GlassContextMenu,
        on_open_settings: Rc<dyn Fn()>,
    ) -> Self {
        let root = ui::vbox(0);
        root.add_css_class("p-panel");
        root.set_size_request(WIDTH, HEIGHT);
        root.append(&ui::grip());

        let (head, detail) = ui::header("Aplicaciones", " ");
        let sort = ui::icon_button("view-sort-ascending-symbolic", "Ordenar");
        let center = ui::icon_button("zoom-fit-best-symbolic", "Volver al centro de la pantalla");
        let settings = ui::icon_button("configure-symbolic", "Ajustes de miau-shell");
        let power = ui::icon_button("system-shutdown-symbolic", "Apagar, reiniciar o cerrar sesión");
        for b in [&sort, &center, &settings, &power] {
            head.append(b);
        }
        root.append(&head);

        let search = gtk4::SearchEntry::new();
        search.add_css_class("p-search");
        search.set_placeholder_text(Some("Buscar una aplicación"));
        root.append(&search);

        let model = gio::ListStore::new::<gtk4::StringObject>();
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .build();
        scroll.add_css_class("p-scroll");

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
                // The title, leaving the four buttons on its right free
                drag_zone: |x, y, w, _| y <= 22.0 || (y <= 66.0 && x <= w - 170.0),
                strict_focus: false,
                grab_keyboard: true,
            },
            &root,
        );
        let me = Self {
            popup: popup.clone(),
            state: state.clone(),
            menu: menu.clone(),
            search: search.clone(),
            detail,
            scroll: scroll.clone(),
            shown: Rc::new(RefCell::new(Vec::new())),
            model,
            category: Rc::new(Cell::new(AppCategory::All)),
            tabs: ui::hbox(0),
            glide: Glide::attach(&scroll),
        };
        me.tabs.append(&me.category_bar());
        root.append(&me.tabs);
        scroll.set_child(Some(&me.grid()));
        root.append(&scroll);

        {
            let me = me.clone();
            sort.connect_clicked(move |b| me.sort_menu(b));
        }
        {
            let (popup, st) = (popup.clone(), state.clone());
            center.connect_clicked(move |_| {
                {
                    let mut s = st.borrow_mut();
                    s.config.launcher_x = None;
                    s.config.launcher_y = None;
                    s.config.save();
                }
                popup.center();
            });
        }
        {
            let me = me.clone();
            settings.connect_clicked(move |_| {
                me.hide();
                on_open_settings();
            });
        }
        {
            let me = me.clone();
            power.connect_clicked(move |b| {
                if let Some((x, y)) = me.below(b) {
                    me.session_menu(x, y);
                }
            });
        }
        {
            let me = me.clone();
            search.connect_search_changed(move |_| me.refresh());
        }
        {
            let me = me.clone();
            search.connect_activate(move |_| {
                // `search-changed` comes a bit later: use what is written right now
                me.refresh();
                let first = me.shown.borrow().first().cloned();
                if let Some(app) = first {
                    me.hide();
                    app.launch();
                }
            });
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
                    me.model.remove_all();
                    me.shown.borrow_mut().clear();
                }
            });
        }
        {
            let me = me.clone();
            let refresh: Rc<dyn Fn()> = Rc::new(move || {
                if me.popup.is_visible() {
                    me.refresh();
                }
            });
            let mut s = state.borrow_mut();
            s.on_pins_change.push(refresh.clone());
            s.on_layout_change.push(refresh);
        }
        me
    }

    pub fn toggle(&self) {
        if self.popup.is_visible() {
            self.hide();
            return;
        }
        if self.state.borrow_mut().refresh_apps() {
            notify_pins_change(&self.state);
        }
        self.search.set_text("");
        if self.category.get() != AppCategory::All {
            // Left in "Juegos" last time, it would only search there
            if let Some(all) = self.tabs.first_child().and_then(|bar| bar.first_child()).and_downcast::<gtk4::Button>() {
                all.emit_clicked();
            }
        }
        self.refresh();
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
    fn refresh(&self) {
        let query = self.search.text().to_string();
        let searching = !query.trim().is_empty();
        let category = self.category.get();
        let s = self.state.borrow();
        let (sort, total) = (s.config.launcher_sort, s.apps.len());
        let mut list = search(s.apps.iter(), &query);
        let mut elsewhere = false;
        if category != AppCategory::All {
            // What is being looked for may be in another category: better there than nowhere
            elsewhere = searching && !list.is_empty() && !list.iter().any(|(_, a)| a.category == category);
            if !elsewhere {
                list.retain(|(_, a)| a.category == category);
            }
        }
        match sort {
            LauncherSort::NameAsc => list.sort_by(|(_, a), (_, b)| a.name_lower.cmp(&b.name_lower)),
            LauncherSort::NameDesc => list.sort_by(|(_, a), (_, b)| b.name_lower.cmp(&a.name_lower)),
            LauncherSort::Recent => list.sort_by(|(_, a), (_, b)| {
                b.modified_secs
                    .cmp(&a.modified_secs)
                    .then_with(|| a.name_lower.cmp(&b.name_lower))
            }),
            LauncherSort::Category => list.sort_by(|(_, a), (_, b)| {
                a.category
                    .short_label()
                    .cmp(b.category.short_label())
                    .then_with(|| a.name_lower.cmp(&b.name_lower))
            }),
        }
        if searching {
            // The closest first; the order above only settles ties, after the pinned ones
            list.sort_by_cached_key(|(score, a)| std::cmp::Reverse((*score, s.is_pinned(&a.id))));
        }
        let list: Vec<DesktopApp> = list.into_iter().map(|(_, a)| a.clone()).collect();
        drop(s);
        self.detail.set_text(&match list.len() {
            0 => "Nada coincide".to_string(),
            n if elsewhere => format!("Nada en {} · {n} en otras categorías", category.short_label()),
            n if n == total => format!("{n} instaladas"),
            1 => "1 resultado".into(),
            n => format!("{n} resultados"),
        });
        let positions: Vec<_> = (0..list.len())
            .map(|i| gtk4::StringObject::new(&i.to_string()))
            .collect();
        *self.shown.borrow_mut() = list;
        self.model.splice(0, self.model.n_items(), &positions);
        self.glide.stop();
        self.scroll.vadjustment().set_value(0.0);
    }

    fn category_bar(&self) -> gtk4::Box {
        let names = AppCategory::FILTER_ALL.map(|c| ("", c.short_label()));
        let me = self.clone();
        let bar = ui::choices(&names, 0, move |i| {
            me.category.set(AppCategory::FILTER_ALL[i]);
            me.refresh();
            // The click took the keyboard: give it back, to keep typing
            if me.popup.is_visible() {
                me.search.grab_focus();
                me.search.set_position(-1);
            }
        });
        bar.set_homogeneous(false);
        bar.add_css_class("p-tabs");
        bar
    }

    /// Only the tiles on screen exist; they are reused while scrolling.
    fn grid(&self) -> gtk4::GridView {
        let factory = gtk4::SignalListItemFactory::new();
        {
            let me = self.clone();
            factory.connect_setup(move |_, obj| {
                if let Some(item) = obj.downcast_ref::<gtk4::ListItem>() {
                    item.set_child(Some(&me.new_tile(item)));
                }
            });
        }
        {
            let me = self.clone();
            factory.connect_bind(move |_, obj| {
                let Some(item) = obj.downcast_ref::<gtk4::ListItem>() else {
                    return;
                };
                let (Some(app), Some(tile)) = (me.app_at(item.position()), item.child()) else {
                    return;
                };
                let img = tile.first_child().and_downcast::<gtk4::Image>();
                let name = img.as_ref().and_then(|i| i.next_sibling()).and_downcast::<gtk4::Label>();
                if let (Some(img), Some(name)) = (img, name) {
                    crate::icons::set_icon(&img, &app.icon, ICON);
                    name.set_text(&app.name);
                }
                let pinned = me.state.borrow().is_pinned(&app.id);
                if pinned {
                    tile.add_css_class("p-tile-pinned");
                } else {
                    tile.remove_css_class("p-tile-pinned");
                }
                tile.set_tooltip_text(Some(&format!(
                    "{}\n{} · {}{}",
                    app.name,
                    app.category.short_label(),
                    app.formatted_date(),
                    if pinned { " · fijada en la barra" } else { "" }
                )));
            });
        }
        let grid = gtk4::GridView::new(Some(gtk4::NoSelection::new(Some(self.model.clone()))), Some(factory));
        grid.add_css_class("p-grid");
        grid.set_min_columns(COLUMNS);
        grid.set_max_columns(COLUMNS);
        let me = self.clone();
        // Enter on a tile reached with the arrow keys
        grid.connect_activate(move |_, position| me.launch(position));
        grid
    }

    fn new_tile(&self, item: &gtk4::ListItem) -> gtk4::Box {
        let tile = ui::vbox(8);
        tile.add_css_class("p-tile");
        let img = gtk4::Image::new();
        img.set_pixel_size(ICON);
        tile.append(&img);
        let name = ui::label("", "p-tile-name");
        name.set_xalign(0.5);
        name.set_max_width_chars(13);
        tile.append(&name);

        let open = gtk4::GestureClick::new();
        open.set_button(1);
        let (me, slot) = (self.clone(), item.downgrade());
        open.connect_released(move |_, _, _, _| {
            if let Some(item) = slot.upgrade() {
                me.launch(item.position());
            }
        });
        tile.add_controller(open);

        let options = gtk4::GestureClick::new();
        options.set_button(3);
        let (me, slot) = (self.clone(), item.downgrade());
        options.connect_pressed(move |g, _, x, y| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            let at = g.widget().and_then(|w| {
                w.compute_point(&me.popup.win, &gtk4::graphene::Point::new(x as f32, y as f32))
            });
            let app = slot.upgrade().and_then(|i| me.app_at(i.position()));
            if let (Some(p), Some(app)) = (at, app) {
                me.app_menu(app, p.x() as i32, p.y() as i32);
            }
        });
        tile.add_controller(options);
        tile
    }

    fn app_at(&self, position: u32) -> Option<DesktopApp> {
        self.shown.borrow().get(position as usize).cloned()
    }

    fn launch(&self, position: u32) {
        if let Some(app) = self.app_at(position) {
            self.menu.hide();
            self.hide();
            app.launch();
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
        let current = self.state.borrow().config.launcher_sort;
        let mut entries = vec![header("view-sort-ascending-symbolic", "Ordenar por", None), ContextMenuEntry::Separator];
        for mode in LauncherSort::ALL {
            let me = self.clone();
            entries.push(ContextMenuEntry::Action {
                icon: if mode == current { "object-select-symbolic" } else { "" }.into(),
                label: match mode {
                    LauncherSort::NameAsc => "Nombre, de la A a la Z",
                    LauncherSort::NameDesc => "Nombre, de la Z a la A",
                    LauncherSort::Recent => "Más recientes primero",
                    LauncherSort::Category => "Categoría",
                }
                .into(),
                destructive: false,
                on_click: Box::new(move || {
                    {
                        let mut s = me.state.borrow_mut();
                        s.config.launcher_sort = mode;
                        s.config.save();
                    }
                    me.refresh();
                }),
            });
        }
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
        let entries = vec![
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
        self.menu.show_at(x, y, false, entries);
    }

    /// Every option asks for confirmation in the same place.
    fn session_menu(&self, x: i32, y: i32) {
        const OPTIONS: [(&str, &str, &str, &str); 3] = [
            ("poweroff", "system-shutdown-symbolic", "Apagar", "¿Apagar el equipo?"),
            ("reboot", "system-reboot-symbolic", "Reiniciar", "¿Reiniciar el equipo?"),
            ("logout", "system-log-out-symbolic", "Cerrar sesión", "¿Cerrar la sesión?"),
        ];
        let mut entries = vec![header("system-shutdown-symbolic", "Sesión", None), ContextMenuEntry::Separator];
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
                    me.menu.show_at(x, y + row as i32 * 41, false, confirm);
                }),
            });
        }
        self.menu.show_at(x, y, false, entries);
    }
}

fn header(icon: &str, title: &str, detail: Option<&str>) -> ContextMenuEntry {
    ContextMenuEntry::Header {
        icon: icon.into(),
        title: title.into(),
        subtitle: detail.map(Into::into),
    }
}

/// Wheel scrolling that glides to its target instead of jumping.
struct Glide {
    target: Cell<f64>,
    running: Cell<bool>,
    last_us: Cell<i64>,
}

impl Glide {
    fn attach(scroll: &gtk4::ScrolledWindow) -> Rc<Self> {
        let me = Rc::new(Self {
            target: Cell::new(0.0),
            running: Cell::new(false),
            last_us: Cell::new(0),
        });
        let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let (glide, view) = (me.clone(), scroll.downgrade());
        wheel.connect_scroll(move |_, _, dy| {
            let Some(view) = view.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let adj = view.vadjustment();
            let end = (adj.upper() - adj.page_size()).max(adj.lower());
            if end <= adj.lower() + 0.5 {
                return glib::Propagation::Proceed;
            }
            let from = if glide.running.get() { glide.target.get() } else { adj.value() };
            // A notch of the wheel is ±1; touchpads send smaller steps
            let step = if dy.abs() >= 0.85 { dy * 118.0 } else { dy * 64.0 };
            glide.target.set((from + step).clamp(adj.lower(), end));
            if !glide.running.replace(true) {
                glide.last_us.set(0);
                let glide = glide.clone();
                view.add_tick_callback(move |view, clock| glide.step(view, clock.frame_time()));
            }
            glib::Propagation::Stop
        });
        scroll.add_controller(wheel);
        me
    }

    fn stop(&self) {
        self.running.set(false);
    }

    fn step(&self, view: &gtk4::ScrolledWindow, now: i64) -> glib::ControlFlow {
        if !self.running.get() {
            return glib::ControlFlow::Break;
        }
        let last = self.last_us.replace(now);
        let frames = if last > 0 { ((now - last) as f64 / 16_666.7).clamp(0.4, 2.2) } else { 1.0 };
        let adj = view.vadjustment();
        let end = (adj.upper() - adj.page_size()).max(adj.lower());
        let goal = self.target.get().clamp(adj.lower(), end);
        let left = goal - adj.value();
        if left.abs() < 0.6 {
            adj.set_value(goal);
            self.running.set(false);
            return glib::ControlFlow::Break;
        }
        adj.set_value(adj.value() + left * (1.0 - 0.77f64.powf(frames)));
        glib::ControlFlow::Continue
    }
}
