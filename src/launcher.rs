//! The drawer with every installed application.

use crate::app_search::search;
use crate::apps::{AppCategory, DesktopApp};
use crate::context_menu::{app_actions, ContextMenuEntry, GlassContextMenu};
use crate::glass_panel::GlassPanelOptions;
use crate::kwin_glass_bridge as kwin;
use crate::liquid_glass::{DesktopWidgetKind, LauncherSort};
use crate::popup::{Popup, PopupSpec, Resizing};
use crate::state::{notify_pins_change, notify_widgets_change, sync_dock_overlay, SharedState};
use crate::tile_grid::{TileActions, TileGrid};
use crate::ui;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{KeyboardMode, LayerShell};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;
use std::time::Duration;

const WIDTH: i32 = 680;
const HEIGHT: i32 = 500;
/// Room for the header, two rows and three columns of applications.
const SMALLEST_WIDTH: i32 = 384;
const SMALLEST_HEIGHT: i32 = 330;
/// Every column takes at least this; with more width there are more columns.
const TILE_WIDTH: i32 = 116;
const ICON: i32 = 44;
/// Width of the context menu, to align it with the button that opens it.
const MENU_WIDTH: i32 = 268;

#[derive(Clone)]
pub struct Launcher {
    popup: Popup,
    grid: TileGrid,
    state: SharedState,
    menu: GlassContextMenu,
    search: gtk4::SearchEntry,
    detail: gtk4::Label,
    /// What the grid shows, in order, as positions in the list of applications.
    shown: Rc<RefCell<Vec<usize>>>,
    category: Rc<Cell<AppCategory>>,
    tabs: gtk4::Box,
    /// What the grid is showing the results of.
    searched: Rc<RefCell<String>>,
    /// The arrow keys are choosing an application.
    walking: Rc<Cell<bool>>,
    /// Result of the operation written in the search box.
    sum: gtk4::Button,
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
        root.append(&ui::grip());

        let (head, detail) = ui::header("Aplicaciones", " ");
        let sort = ui::icon_button("view-sort-ascending-symbolic", "Ordenar y elegir qué se ve");
        let center = ui::icon_button("zoom-fit-best-symbolic", "Volver al centro (otra vez: tamaño original)");
        let settings = ui::icon_button("configure-symbolic", "Ajustes de miau-shell");
        let power = ui::icon_button("system-shutdown-symbolic", "Apagar, reiniciar o cerrar sesión");
        for b in [&sort, &center, &settings, &power] {
            head.append(b);
        }
        root.append(&head);

        let search = gtk4::SearchEntry::new();
        search.add_css_class("p-search");
        search.set_placeholder_text(Some("Buscar aplicaciones y ajustes"));
        search.set_search_delay(60);
        root.append(&search);
        let sum = gtk4::Button::with_label("");
        sum.add_css_class("launcher-sum");
        sum.set_tooltip_text(Some("Copiar el resultado"));
        sum.set_visible(false);
        root.append(&sum);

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
            grid: TileGrid::new(ICON),
            state: state.clone(),
            menu: menu.clone(),
            search: search.clone(),
            detail,
            shown: Rc::new(RefCell::new(Vec::new())),
            category: Rc::new(Cell::new(AppCategory::All)),
            tabs: ui::hbox(0),
            searched: Rc::default(),
            walking: Rc::new(Cell::new(false)),
            sum: sum.clone(),
        };
        {
            let me = me.clone();
            sum.connect_clicked(move |_| me.copy_sum());
        }
        me.tabs.append(&me.category_bar());
        root.append(&sideways(&me.tabs));
        me.grid.set_actions(me.tile_actions());
        root.append(&me.grid.scroll);

        {
            let me = me.clone();
            sort.connect_clicked(move |b| me.sort_menu(b));
        }
        {
            let me = me.clone();
            center.connect_clicked(move |_| {
                {
                    let mut s = me.state.borrow_mut();
                    let c = &mut s.config;
                    if c.launcher_x.take().is_none() && c.launcher_y.take().is_none() {
                        c.launcher_size = None;
                    }
                    c.launcher_y = None;
                    c.save();
                }
                me.apply_size();
                me.popup.center();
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
            let (apply, st) = (me.clone(), state.clone());
            popup.make_resizable(Resizing {
                smallest: Box::new(|| (SMALLEST_WIDTH, SMALLEST_HEIGHT)),
                apply: Box::new(move |w, _| apply.fit_columns(w)),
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
        crate::icons::warm_up(names, ICON);
    }

    /// The size chosen by the user, as long as it fits on this screen.
    fn apply_size(&self) {
        let (w, h) = self.state.borrow().config.launcher_size.unwrap_or((WIDTH, HEIGHT));
        let (most_w, most_h) = self.popup.largest();
        let (w, h) = (w.min(most_w), h.min(most_h));
        self.fit_columns(w);
        self.popup.set_size(w, h);
    }

    fn fit_columns(&self, w: i32) {
        self.grid.set_columns(((w - 32) / TILE_WIDTH).max(1) as usize);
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
        self.apply_size();
        self.search.set_text("");
        if self.category.get() != AppCategory::All {
            // Left in "Juegos" last time, it would only search there
            if let Some(all) = self.tabs.first_child().and_then(|bar| bar.first_child()).and_downcast::<gtk4::Button>() {
                all.emit_clicked();
            }
        }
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
        let category = self.category.get();
        let s = self.state.borrow();
        let sort = s.config.launcher_sort;
        let apps = &s.apps;
        let mut list = search(apps, &query);
        if !s.config.launcher_settings || (category == AppCategory::All && !searching) {
            // Between the applications there are too many: they have their own category
            list.retain(|(_, i)| !apps[*i].is_setting());
        }
        let mut elsewhere = false;
        if category != AppCategory::All {
            // What is being looked for may be in another category: better there than nowhere
            elsewhere = searching && !list.is_empty() && !list.iter().any(|(_, i)| apps[*i].category == category);
            if !elsewhere {
                list.retain(|(_, i)| apps[*i].category == category);
            }
        }
        list.sort_by(|(score_a, a), (score_b, b)| {
            let (a, b) = (&apps[*a], &apps[*b]);
            let by_name = || a.name_lower.cmp(&b.name_lower);
            // The closest first; the order chosen for the grid only settles ties, after the pinned ones
            let closest = if searching {
                score_b.cmp(score_a).then_with(|| s.is_pinned(&b.id).cmp(&s.is_pinned(&a.id)))
            } else {
                Ordering::Equal
            };
            closest.then_with(|| a.is_setting().cmp(&b.is_setting())).then_with(|| match sort {
                LauncherSort::NameAsc => by_name(),
                LauncherSort::NameDesc => by_name().reverse(),
                LauncherSort::Recent => b.modified_secs.cmp(&a.modified_secs).then_with(by_name),
                LauncherSort::Category => a.category.short_label().cmp(b.category.short_label()).then_with(by_name),
            })
        });
        let list: Vec<usize> = list.into_iter().map(|(_, i)| i).collect();
        drop(s);
        self.detail.set_text(&match list.len() {
            0 if sum.is_some() => "Enter copia el resultado".to_string(),
            0 => "Nada coincide".to_string(),
            n if elsewhere => format!("Nada en {} · {n} en otras categorías", category.short_label()),
            n if !searching && category == AppCategory::All => format!("{n} instaladas"),
            1 => "1 resultado".into(),
            n => format!("{n} resultados"),
        });
        self.walking.set(false);
        if !rebuild && *self.shown.borrow() == list {
            self.grid.to_top();
        } else {
            let count = list.len();
            *self.shown.borrow_mut() = list;
            self.grid.set_count(count);
        }
        // What Enter would open
        self.grid.select(searching.then_some(0));
    }

    fn copy_sum(&self) {
        let text = self.sum.label().unwrap_or_default();
        // Without the commas of the thousands, to paste it anywhere
        let plain = text.trim_start_matches("= ").replace(',', "");
        self.sum.clipboard().set_text(&plain);
        self.detail.set_text("Resultado copiado");
    }

    fn category_bar(&self) -> gtk4::Box {
        let with_settings = self.state.borrow().config.launcher_settings;
        let shown: Vec<_> = AppCategory::FILTER_ALL.into_iter().filter(|c| with_settings || *c != AppCategory::Settings).collect();
        let names: Vec<_> = shown.iter().map(|c| ("", c.short_label())).collect();
        let me = self.clone();
        let bar = ui::choices(&names, 0, move |i| {
            me.category.set(shown[i]);
            me.refresh(false);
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

    fn tile_actions(&self) -> TileActions {
        let (fill, open, options) = (self.clone(), self.clone(), self.clone());
        TileActions {
            fill: Box::new(move |tile, index| {
                let shown = fill.shown.borrow();
                let state = fill.state.borrow();
                let Some(app) = shown.get(index).and_then(|i| state.apps.get(*i)) else {
                    return;
                };
                crate::icons::set_icon(&tile.icon, &app.icon, ICON);
                tile.name.set_text(&app.name);
                let pinned = state.is_pinned(&app.id);
                if pinned {
                    tile.root.add_css_class("p-tile-pinned");
                } else {
                    tile.root.remove_css_class("p-tile-pinned");
                }
                let detail = if app.is_setting() {
                    "Ajustes del sistema".to_string()
                } else {
                    format!("{} · {}", app.category.short_label(), app.formatted_date())
                };
                let pinned = if pinned { " · fijada en la barra" } else { "" };
                tile.root.set_tooltip_text(Some(&format!("{}\n{detail}{pinned}", app.name)));
            }),
            open: Box::new(move |index| open.launch(index)),
            options: Box::new(move |index, tile, x, y| {
                let at = tile.compute_point(&options.popup.win, &gtk4::graphene::Point::new(x as f32, y as f32));
                if let (Some(p), Some(app)) = (at, options.app_at(index)) {
                    options.app_menu(app, p.x() as i32, p.y() as i32);
                }
            }),
        }
    }

    fn app_at(&self, position: usize) -> Option<DesktopApp> {
        let index = *self.shown.borrow().get(position)?;
        self.state.borrow().apps.get(index).cloned()
    }

    fn launch(&self, position: usize) {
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
                    me.refresh(false);
                }),
            });
        }
        let shown = self.state.borrow().config.launcher_settings;
        let me = self.clone();
        entries.push(ContextMenuEntry::Separator);
        entries.push(ContextMenuEntry::Action {
            icon: if shown { "object-select-symbolic" } else { "" }.into(),
            label: "Incluir los ajustes del sistema".into(),
            destructive: false,
            on_click: Box::new(move || {
                {
                    let mut s = me.state.borrow_mut();
                    s.config.launcher_settings = !shown;
                    s.config.save();
                }
                me.category.set(AppCategory::All);
                ui::clear(&me.tabs);
                me.tabs.append(&me.category_bar());
                me.refresh(false);
            }),
        });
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

/// Lets a row be narrower than its content: the wheel moves it sideways.
fn sideways(row: &gtk4::Box) -> gtk4::ScrolledWindow {
    let view = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::External)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .child(row)
        .build();
    view.add_css_class("p-scroll");
    let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
    wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let bar = view.hadjustment();
    wheel.connect_scroll(move |wheel, dx, dy| {
        let step = if wheel.unit() == gdk::ScrollUnit::Surface { 1.0 } else { 60.0 };
        bar.set_value(bar.value() + (dx + dy) * step);
        glib::Propagation::Stop
    });
    view.add_controller(wheel);
    view
}

fn header(icon: &str, title: &str, detail: Option<&str>) -> ContextMenuEntry {
    ContextMenuEntry::Header {
        icon: icon.into(),
        title: title.into(),
        subtitle: detail.map(Into::into),
    }
}
