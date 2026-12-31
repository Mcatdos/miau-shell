//! What systemd keeps running, for the user and for the whole system.

use super::table::{Column, RowView, Table, TableActions};
use super::widgets::{button, choices, hbox, icon_button, label, page, scrolled, search, show_menu, vbox, MenuItem};
use super::{Core, Page};
use crate::monitor::sysinfo::{control_user_service, list_systemd_services, read_service_logs, ServiceInfo};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const COLUMNS: [Column; 3] = [
    Column { title: "Servicio", width: 0, class: "", words: true, rank: 0 },
    Column { title: "Estado", width: 130, class: "svc", words: true, rank: 0 },
    Column { title: "Para qué es", width: 380, class: "", words: true, rank: 1 },
];

struct State {
    core: Rc<Core>,
    table: Table,
    logs: gtk4::TextView,
    logs_title: gtk4::Label,
    buttons: Vec<gtk4::Button>,
    of_user: Cell<bool>,
    query: RefCell<String>,
    services: RefCell<Vec<ServiceInfo>>,
    /// Positions in `services` of the ones on screen.
    rows: RefCell<Vec<usize>>,
    selected: RefCell<Option<String>>,
    /// Answers to older questions are ignored.
    turn: Cell<u32>,
    logs_turn: Cell<u32>,
}

pub struct ServicesPage {
    root: gtk4::Box,
    search: gtk4::SearchEntry,
    state: Rc<State>,
}

impl ServicesPage {
    pub fn new(core: &Rc<Core>) -> Self {
        let (root, head) = page("Servicios");
        let search = search("Buscar un servicio");
        head.append(&search);
        let actions = [("Iniciar", "start"), ("Reiniciar", "restart"), ("Detener", "stop")];
        let buttons = actions.map(|(name, _)| {
            let b = button(name, if name == "Detener" { "btn-danger" } else { "" });
            b.set_sensitive(false);
            head.append(&b);
            b
        });
        let reload = icon_button("view-refresh-symbolic", "Volver a leer la lista");
        head.append(&reload);

        let logs = gtk4::TextView::new();
        logs.set_editable(false);
        logs.set_cursor_visible(false);
        logs.set_monospace(true);
        logs.set_wrap_mode(gtk4::WrapMode::WordChar);
        logs.add_css_class("logs");
        let state = Rc::new(State {
            core: core.clone(),
            table: Table::new(&COLUMNS),
            logs: logs.clone(),
            logs_title: label("Elige un servicio para ver sus últimos mensajes", "chart-note"),
            buttons: buttons.to_vec(),
            of_user: Cell::new(true),
            query: RefCell::default(),
            services: RefCell::default(),
            rows: RefCell::default(),
            selected: RefCell::default(),
            turn: Cell::default(),
            logs_turn: Cell::default(),
        });
        let bar = hbox(10);
        bar.append(&choices(&["Tuyos", "Del sistema"], 0, {
            let state = state.clone();
            move |i| {
                state.of_user.set(i == 0);
                state.services.borrow_mut().clear();
                state.choose(None);
                state.table.to_top();
                state.update();
                state.load();
            }
        }));
        root.append(&bar);

        let bottom = vbox(6);
        bottom.append(&state.logs_title);
        bottom.append(&scrolled(&logs));
        let split = gtk4::Paned::new(gtk4::Orientation::Vertical);
        split.set_vexpand(true);
        split.set_start_child(Some(&state.table.root));
        split.set_end_child(Some(&bottom));
        split.set_position(360);
        split.set_shrink_end_child(false);
        bottom.set_size_request(-1, 110);
        root.append(&split);

        for (b, (_, action)) in buttons.iter().zip(actions) {
            let state = state.clone();
            b.connect_clicked(move |_| state.act(action));
        }
        reload.connect_clicked({
            let state = state.clone();
            move |_| state.load()
        });
        search.connect_search_changed({
            let state = state.clone();
            move |s| {
                *state.query.borrow_mut() = s.text().trim().to_lowercase();
                state.table.to_top();
                state.update();
            }
        });
        state.table.show_sorting(1, true);
        state.table.set_actions(TableActions {
            row: Box::new({
                let state = Rc::downgrade(&state);
                move |i| state.upgrade().and_then(|s| s.view(i)).unwrap_or_default()
            }),
            select: Box::new({
                let state = state.clone();
                move |i| {
                    let unit = state.rows.borrow().get(i).map(|&s| state.services.borrow()[s].unit.clone());
                    if *state.selected.borrow() != unit {
                        state.choose(unit);
                    }
                    state.table.refresh(state.rows.borrow().len(), Some(i));
                }
            }),
            toggle: Box::new(|_, _| {}),
            menu: Box::new({
                let state = state.clone();
                move |_, over, x, y| {
                    if state.of_user.get() {
                        let item = |name: &str, action: &'static str| {
                            let state = state.clone();
                            MenuItem::new(name, move || state.act(action))
                        };
                        let stop = MenuItem { danger: true, ..item("Detener", "stop") };
                        show_menu(over, x, y, vec![item("Iniciar", "start"), item("Reiniciar", "restart"), stop]);
                    }
                }
            }),
            sort: Box::new(|_| {}),
        });
        Self { root, search, state }
    }
}

impl Page for ServicesPage {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    /// They do not change every second: they are read on entering, and after doing something.
    fn refresh(&self) {}

    fn enter(&self) {
        self.state.load();
    }

    fn find(&self) {
        self.search.grab_focus();
    }
}

impl State {
    fn load(self: &Rc<Self>) {
        let turn = self.turn.get().wrapping_add(1);
        self.turn.set(turn);
        let (state, of_user) = (self.clone(), self.of_user.get());
        glib::spawn_future_local(async move {
            let services = gio::spawn_blocking(move || list_systemd_services(of_user)).await.unwrap_or_default();
            if state.turn.get() == turn {
                *state.services.borrow_mut() = services;
                state.update();
            }
        });
    }

    fn update(&self) {
        let query = self.query.borrow();
        let services = self.services.borrow();
        let rows: Vec<usize> = (0..services.len())
            .filter(|&i| {
                let s = &services[i];
                // Mentioned by another one, but not installed
                s.load != "not-found"
                    && (query.is_empty()
                        || s.unit.to_lowercase().contains(&*query)
                        || s.description.to_lowercase().contains(&*query))
            })
            .collect();
        let selected = self.selected.borrow();
        let row = selected.as_ref().and_then(|unit| rows.iter().position(|&i| services[i].unit == *unit));
        let count = rows.len();
        drop(selected);
        drop(services);
        *self.rows.borrow_mut() = rows;
        // Never act on one that cannot be seen
        for b in &self.buttons {
            b.set_sensitive(row.is_some() && self.of_user.get());
        }
        self.table.refresh(count, row);
    }

    fn view(&self, index: usize) -> Option<RowView> {
        let services = self.services.borrow();
        let s = &services[*self.rows.borrow().get(index)?];
        let state = match (s.active.as_str(), s.sub.as_str()) {
            ("active", "running") => ("Funcionando", 1),
            ("active", _) => ("Listo", 1),
            ("failed", _) => ("Falló", 2),
            ("activating", _) => ("Iniciando", 3),
            ("deactivating", _) => ("Deteniéndose", 3),
            _ => ("Detenido", 0),
        };
        Some(RowView {
            icon: "application-x-executable".into(),
            name: s.unit.trim_end_matches(".service").replace("\\x2d", "-"),
            cells: vec![(state.0.into(), state.1), (s.description.clone(), 0)],
            ..RowView::default()
        })
    }

    fn choose(self: &Rc<Self>, unit: Option<String>) {
        let turn = self.logs_turn.get().wrapping_add(1);
        self.logs_turn.set(turn);
        *self.selected.borrow_mut() = unit.clone();
        for b in &self.buttons {
            b.set_sensitive(unit.is_some() && self.of_user.get());
        }
        self.logs.buffer().set_text("");
        let Some(unit) = unit else {
            self.logs_title.set_text("Elige un servicio para ver sus últimos mensajes");
            return;
        };
        let note = if self.of_user.get() { "" } else { "  ·  para cambiarlo hacen falta permisos de administrador" };
        self.logs_title.set_text(&format!("Últimos mensajes de {unit}{note}"));
        let (state, of_user) = (self.clone(), self.of_user.get());
        glib::spawn_future_local(async move {
            let text = gio::spawn_blocking(move || read_service_logs(&unit, of_user)).await.unwrap_or_default();
            if state.logs_turn.get() == turn {
                let buffer = state.logs.buffer();
                buffer.set_text(&text);
                // The newest is at the end
                let end = buffer.create_mark(None, &buffer.end_iter(), false);
                let logs = state.logs.clone();
                // Once it knows how tall the text is
                glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || {
                    logs.scroll_to_mark(&end, 0.0, true, 0.0, 1.0);
                    logs.buffer().delete_mark(&end);
                });
            }
        });
    }

    fn act(self: &Rc<Self>, action: &'static str) {
        let Some(unit) = self.selected.borrow().clone() else {
            return;
        };
        let state = self.clone();
        glib::spawn_future_local(async move {
            let name = unit.clone();
            let result = gio::spawn_blocking(move || control_user_service(&name, action)).await;
            let done = match action {
                "start" => "se inició",
                "stop" => "se detuvo",
                _ => "se reinició",
            };
            match result {
                Ok(Ok(())) => state.core.say(&format!("{unit} {done}")),
                Ok(Err(why)) => state.core.say(&format!("No se pudo: {why}")),
                Err(_) => {}
            }
            state.load();
            if state.selected.borrow().as_ref() == Some(&unit) {
                state.choose(Some(unit));
            }
        });
    }
}
