//! Applications and services, each one with its processes inside.

use super::actions::Target;
use super::inspector::{percent, Inspector, Subject};
use super::table::{Column, RowView, Table, TableActions};
use super::widgets::{button, hbox, icon_button, page, search, show_menu};
use super::{Core, Page};
use crate::monitor::apps::{friendly_name, role, Group, Kind};
use crate::monitor::sysinfo::{format_bytes, format_rate, Load, SystemSnapshot};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

const COLUMNS: [Column; 6] = [
    Column { title: "Nombre", width: 0, class: "", words: true, rank: 0 },
    Column { title: "CPU", width: 78, class: "cpu", words: false, rank: 0 },
    Column { title: "Memoria", width: 92, class: "mem", words: false, rank: 0 },
    Column { title: "GPU", width: 78, class: "gpu", words: false, rank: 1 },
    Column { title: "Disco", width: 92, class: "disk", words: false, rank: 2 },
    Column { title: "Red", width: 104, class: "net", words: false, rank: 3 },
];

#[derive(Clone, PartialEq)]
enum Selection {
    Group(Arc<str>),
    Process((i32, u64)),
}

#[derive(Clone, Copy)]
enum Row {
    Section(Kind, usize),
    Group(usize),
    /// Group and position among its members.
    Process(usize, usize),
}

struct State {
    core: Rc<Core>,
    table: Table,
    inspector: Inspector,
    end: gtk4::Button,
    query: RefCell<String>,
    opened: RefCell<HashSet<Arc<str>>>,
    closed: RefCell<HashSet<Kind>>,
    selection: RefCell<Option<Selection>>,
    rows: RefCell<Vec<Row>>,
    /// The groups in order, and the members of each one too.
    groups: RefCell<Vec<Group>>,
    /// The data `rows` talks about.
    data: RefCell<Rc<SystemSnapshot>>,
    follow: Cell<bool>,
}

pub struct ProcessesPage {
    root: gtk4::Box,
    search: gtk4::SearchEntry,
    state: Rc<State>,
}

impl ProcessesPage {
    pub fn new(core: &Rc<Core>) -> Self {
        let (root, head) = page("Procesos");
        let search = search("Buscar por nombre, comando o PID");
        let end = button("Finalizar", "btn-danger");
        end.set_sensitive(false);
        let panel = icon_button("sidebar-collapse-right-symbolic", "Mostrar u ocultar el panel de la derecha");
        head.append(&search);
        head.append(&end);
        head.append(&panel);

        let state = Rc::new(State {
            core: core.clone(),
            table: Table::new(&COLUMNS),
            inspector: Inspector::new(core),
            end: end.clone(),
            query: RefCell::default(),
            opened: RefCell::default(),
            closed: RefCell::default(),
            selection: RefCell::default(),
            rows: RefCell::default(),
            groups: RefCell::default(),
            data: RefCell::new(core.snapshot()),
            follow: Cell::new(false),
        });
        let body = hbox(12);
        state.table.root.set_hexpand(true);
        body.append(&state.table.root);
        body.append(&state.inspector.root);
        root.append(&body);

        search.connect_search_changed({
            let state = state.clone();
            move |s| {
                *state.query.borrow_mut() = s.text().trim().to_lowercase();
                state.table.to_top();
                state.update();
            }
        });
        search.connect_activate({
            let state = state.clone();
            move |_| state.table.focus()
        });
        end.connect_clicked({
            let state = state.clone();
            move |_| state.end_selected()
        });
        panel.connect_clicked({
            let state = state.clone();
            move |_| {
                state.core.change(|s| s.panel = !s.panel);
                state.inspect();
            }
        });
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed({
            let state = state.clone();
            move |_, key, _, _| {
                if key != gtk4::gdk::Key::Delete {
                    return gtk4::glib::Propagation::Proceed;
                }
                state.end_selected();
                gtk4::glib::Propagation::Stop
            }
        });
        state.table.root.add_controller(keys);

        let on = |f: fn(&Rc<State>, usize)| {
            let state = state.clone();
            Box::new(move |i| f(&state, i))
        };
        state.table.set_actions(TableActions {
            row: Box::new({
                let state = Rc::downgrade(&state);
                move |i| state.upgrade().and_then(|s| s.view(i)).unwrap_or_default()
            }),
            select: on(|state, i| state.select(i)),
            toggle: Box::new({
                let state = state.clone();
                move |i, open| state.toggle(i, open)
            }),
            menu: Box::new({
                let state = state.clone();
                move |_, over, x, y| {
                    if let Some(target) = state.target() {
                        show_menu(over, x, y, state.core.menu(&target));
                    }
                }
            }),
            sort: on(|state, column| {
                state.core.change(|s| {
                    s.sort = if s.sort.0 == column { (column, !s.sort.1) } else { (column, column != 0) };
                });
                state.table.to_top();
                state.update();
            }),
        });
        Self { root, search, state }
    }
}

impl Page for ProcessesPage {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn refresh(&self) {
        let snapshot = self.state.core.snapshot();
        // A reading made for another page has no processes
        if !snapshot.processes.is_empty() {
            *self.state.data.borrow_mut() = snapshot;
            self.state.update();
            self.state.inspect();
        }
    }

    fn find(&self) {
        self.search.grab_focus();
    }
}

impl State {
    /// Sorts, filters and decides which rows there are.
    fn update(self: &Rc<Self>) {
        let data = self.data.borrow().clone();
        let (column, descending) = self.core.settings.borrow().sort;
        let query = self.query.borrow().clone();
        let processes = &data.processes;
        let hit = |i: usize| {
            let p = &processes[i];
            p.name.to_lowercase().contains(&query)
                || p.cmdline.to_lowercase().contains(&query)
                || p.pid.to_string() == query
                || friendly_name(&p.name).is_some_and(|n| n.to_lowercase().contains(&query))
        };
        let mut groups: Vec<Group> = data.groups.clone();
        if !query.is_empty() {
            groups.retain_mut(|g| {
                if !g.name.to_lowercase().contains(&query) {
                    g.members.retain(|&i| hit(i));
                    g.add_up(processes);
                }
                !g.members.is_empty()
            });
        }
        let order = |a: (&str, u64, &Load), b: (&str, u64, &Load)| {
            let by = |x: f64, y: f64| y.total_cmp(&x);
            let ordering = match column {
                0 => b.0.to_lowercase().cmp(&a.0.to_lowercase()),
                1 => by(a.2.cpu, b.2.cpu),
                2 => b.1.cmp(&a.1),
                3 => by(a.2.gpu, b.2.gpu),
                4 => by(a.2.disk, b.2.disk),
                _ => by(a.2.net, b.2.net),
            };
            let ordering = if descending { ordering } else { ordering.reverse() };
            // Those that do nothing stay in a place of their own instead of dancing
            ordering.then(b.1.cmp(&a.1)).then_with(|| a.0.cmp(b.0))
        };
        groups.sort_by(|a, b| {
            let kind = section(a.kind).cmp(&section(b.kind));
            kind.then_with(|| order((&a.name, a.own_bytes, &a.load), (&b.name, b.own_bytes, &b.load)))
        });

        let opened = self.opened.borrow();
        let closed = self.closed.borrow();
        let mut rows = Vec::new();
        let mut last = None;
        for (g, group) in groups.iter_mut().enumerate() {
            let kind = section(group.kind);
            if last.replace(kind) != Some(kind) {
                rows.push(Row::Section(kind, 0));
            }
            if let Some(Row::Section(_, n)) = rows.iter_mut().rfind(|r| matches!(r, Row::Section(..))) {
                *n += 1;
            }
            if closed.contains(&kind) && query.is_empty() {
                continue;
            }
            rows.push(Row::Group(g));
            if opened.contains(&group.key) && group.members.len() > 1 {
                group.members.sort_by(|&a, &b| {
                    let (a, b) = (&processes[a], &processes[b]);
                    order((&a.name, a.own_bytes, &a.load), (&b.name, b.own_bytes, &b.load)).then_with(|| {
                        if a.pid == b.pid { Ordering::Equal } else { a.pid.cmp(&b.pid) }
                    })
                });
                rows.extend((0..group.members.len()).map(|m| Row::Process(g, m)));
            }
        }
        drop((opened, closed));

        let count = rows.len();
        *self.groups.borrow_mut() = groups;
        *self.rows.borrow_mut() = rows;
        let selected = self.selected_row();
        self.table.refresh(count, selected);
        if let (true, Some(row)) = (self.follow.take(), selected) {
            self.table.show_row(row);
        }
        self.table.show_sorting(column, descending);
        let s = &data;
        let level = |v: f64| [50.0, 70.0, 85.0, 95.0].iter().filter(|limit| v >= **limit).count() as u8;
        self.table.set_total(1, &format!("{:.0} %", s.cpu.total_pct), level(s.cpu.total_pct));
        self.table.set_total(2, &format!("{:.0} %", s.mem.used_pct), level(s.mem.used_pct));
        self.table.set_total(3, &format!("{:.0} %", s.gpu.busy_pct), level(s.gpu.busy_pct));
        let busiest = s.disks.iter().map(|d| d.active_pct).fold(0.0, f64::max);
        self.table.set_total(4, &format!("{busiest:.0} %"), level(busiest));
        self.table.set_total(5, &format_rate(s.total_rx_sec + s.total_tx_sec), 0);
        self.end.set_sensitive(self.selection.borrow().is_some());
    }

    fn view(&self, index: usize) -> Option<RowView> {
        let rows = self.rows.borrow();
        let groups = self.groups.borrow();
        let data = self.data.borrow();
        let total = data.mem.total_bytes.max(1) as f64;
        Some(match *rows.get(index)? {
            Row::Section(kind, count) => RowView {
                section: true,
                open: Some(!self.closed.borrow().contains(&kind)),
                name: match kind {
                    Kind::App => "Aplicaciones",
                    Kind::Background => "En segundo plano",
                    _ => "Sistema",
                }
                .into(),
                note: count.to_string(),
                ..RowView::default()
            },
            Row::Group(g) => {
                let group = &groups[g];
                let main = &data.processes[*group.members.first()?];
                let several = group.members.len() > 1;
                let paused = matches!(main.state, 'T' | 't');
                RowView {
                    open: several.then(|| self.opened.borrow().contains(&group.key)),
                    depth: 0,
                    icon: (*group.icon).into(),
                    name: group.name.to_string(),
                    note: match (paused, several) {
                        (true, _) => "en pausa".into(),
                        (_, true) => format!("{} procesos", group.members.len()),
                        _ => String::new(),
                    },
                    cells: cells(&group.load, group.own_bytes, total),
                    section: false,
                }
            }
            Row::Process(g, m) => {
                let group = &groups[g];
                let p = &data.processes[*group.members.get(m)?];
                let name = role(&p.cmdline).or_else(|| friendly_name(&p.name));
                RowView {
                    depth: 1,
                    icon: (*group.icon).into(),
                    name: name.map_or_else(|| p.name.to_string(), Into::into),
                    note: match p.state {
                        'T' | 't' => "en pausa".into(),
                        'Z' => "terminado, su programa no lo ha recogido".into(),
                        _ => format!("PID {}", p.pid),
                    },
                    cells: cells(&p.load, p.own_bytes, total),
                    ..RowView::default()
                }
            }
        })
    }

    fn selection_at(&self, index: usize) -> Option<Selection> {
        let groups = self.groups.borrow();
        match *self.rows.borrow().get(index)? {
            Row::Section(..) => None,
            Row::Group(g) => Some(Selection::Group(groups[g].key.clone())),
            Row::Process(g, m) => Some(Selection::Process(self.data.borrow().processes[groups[g].members[m]].id())),
        }
    }

    fn selected_row(&self) -> Option<usize> {
        let selection = self.selection.borrow().clone()?;
        (0..self.rows.borrow().len()).find(|&i| self.selection_at(i).as_ref() == Some(&selection))
    }

    fn select(self: &Rc<Self>, index: usize) {
        *self.selection.borrow_mut() = self.selection_at(index);
        self.table.refresh(self.rows.borrow().len(), Some(index));
        self.end.set_sensitive(true);
        self.inspect();
    }

    fn toggle(self: &Rc<Self>, index: usize, open: Option<bool>) {
        let row = self.rows.borrow().get(index).copied();
        let flip = |is_open: bool| open.unwrap_or(!is_open);
        match row {
            Some(Row::Section(kind, _)) => {
                let mut closed = self.closed.borrow_mut();
                if flip(!closed.contains(&kind)) {
                    closed.remove(&kind);
                } else {
                    closed.insert(kind);
                }
            }
            Some(Row::Group(g)) => {
                let key = self.groups.borrow()[g].key.clone();
                let mut opened = self.opened.borrow_mut();
                if flip(opened.contains(&key)) {
                    opened.insert(key);
                } else {
                    opened.remove(&key);
                }
            }
            // Left from inside goes back to its application
            Some(Row::Process(g, _)) if open == Some(false) => {
                let key = self.groups.borrow()[g].key.clone();
                *self.selection.borrow_mut() = Some(Selection::Group(key));
                self.follow.set(true);
            }
            _ => return,
        }
        self.update();
        self.inspect();
    }

    fn target(&self) -> Option<Target> {
        self.subject().map(|s| s.target)
    }

    fn subject(&self) -> Option<Subject> {
        let data = self.data.borrow();
        match self.selection.borrow().as_ref()? {
            Selection::Group(key) => {
                // Whole, also when a search shows only a part
                let group = data.groups.iter().find(|g| g.key == *key)?;
                let count = group.members.len();
                let what = match group.kind {
                    Kind::App => "Aplicación",
                    Kind::Background => "En segundo plano",
                    Kind::System => "Del sistema",
                    Kind::Kernel => "Parte de Linux",
                };
                Some(Subject {
                    key: key.to_string(),
                    icon: (*group.icon).into(),
                    kind: if count > 1 { format!("{what} · {count} procesos") } else { what.into() },
                    target: Target {
                        name: group.name.to_string(),
                        processes: group.members.iter().map(|&i| data.processes[i].clone()).collect(),
                    },
                    load: group.load,
                    own_bytes: group.own_bytes,
                })
            }
            Selection::Process(id) => {
                let i = data.processes.iter().position(|p| p.id() == *id)?;
                let p = &data.processes[i];
                let group = data.groups.iter().find(|g| g.members.contains(&i))?;
                let name = role(&p.cmdline).or_else(|| friendly_name(&p.name)).unwrap_or(&p.name);
                Some(Subject {
                    key: format!("{id:?}"),
                    icon: (*group.icon).into(),
                    kind: format!("Proceso de {}", group.name),
                    target: Target { name: name.to_string(), processes: vec![p.clone()] },
                    load: p.load,
                    own_bytes: p.own_bytes,
                })
            }
        }
    }

    fn inspect(&self) {
        let subject = self.subject();
        if subject.is_none() && self.selection.borrow().is_some() {
            // It has ended
            *self.selection.borrow_mut() = None;
            self.end.set_sensitive(false);
        }
        self.inspector.show(subject);
    }

    fn end_selected(self: &Rc<Self>) {
        if let Some(target) = self.target() {
            self.core.end(&target);
        }
    }
}

/// Section where each kind is shown: Linux goes with the system.
fn section(kind: Kind) -> Kind {
    if kind == Kind::Kernel { Kind::System } else { kind }
}

fn cells(load: &Load, own_bytes: u64, total_memory: f64) -> Vec<(String, u8)> {
    let mut cells = vec![usage(load.cpu, [2.0, 6.0, 15.0, 35.0])];
    cells.push(memory(own_bytes, total_memory));
    cells.push(usage(load.gpu, [2.0, 10.0, 30.0, 60.0]));
    cells.push(rate(load.disk, 1e5));
    cells.push(rate(load.net, 1e4));
    cells
}

pub fn usage(value: f64, limits: [f64; 4]) -> (String, u8) {
    if value < 0.05 {
        return ("—".into(), 0);
    }
    (percent(value), limits.iter().filter(|l| value >= **l).count() as u8)
}

pub fn memory(bytes: u64, total: f64) -> (String, u8) {
    let share = bytes as f64 / total * 100.0;
    let text = if bytes == 0 { "—".into() } else { format_bytes(bytes) };
    (text, [1.0, 4.0, 9.0, 18.0].iter().filter(|l| share >= **l).count() as u8)
}

/// Every level is ten times the previous one.
pub fn rate(value: f64, first: f64) -> (String, u8) {
    if value < 1.0 {
        return ("—".into(), 0);
    }
    (format_rate(value), (0..4).filter(|i| value >= first * 10f64.powi(*i)).count() as u8)
}
