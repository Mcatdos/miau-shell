//! Every process, one per row, with all its numbers.

use super::actions::Target;
use super::inspector::{Inspector, Subject};
use super::processes::{memory, rate, usage};
use super::table::{Column, RowView, Table, TableActions};
use super::widgets::{button, choices, hbox, icon_button, label, page, search, set_text, show_menu};
use super::{Core, Page};
use crate::monitor::sysinfo::{state_label, ProcessInfo, SystemSnapshot};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const COLUMNS: [Column; 11] = [
    Column { title: "Nombre", width: 0, class: "", words: true, rank: 0 },
    Column { title: "PID", width: 72, class: "", words: false, rank: 0 },
    Column { title: "Estado", width: 124, class: "", words: true, rank: 5 },
    Column { title: "Usuario", width: 74, class: "", words: true, rank: 6 },
    Column { title: "CPU", width: 66, class: "cpu", words: false, rank: 0 },
    Column { title: "Memoria", width: 80, class: "mem", words: false, rank: 0 },
    Column { title: "GPU", width: 62, class: "gpu", words: false, rank: 2 },
    Column { title: "Disco", width: 84, class: "disk", words: false, rank: 3 },
    Column { title: "Red", width: 84, class: "net", words: false, rank: 4 },
    Column { title: "Hilos", width: 54, class: "", words: false, rank: 7 },
    Column { title: "Nice", width: 52, class: "", words: false, rank: 8 },
];

struct State {
    core: Rc<Core>,
    table: Table,
    inspector: Inspector,
    end: gtk4::Button,
    count: gtk4::Label,
    query: RefCell<String>,
    filter: Cell<usize>,
    selection: Cell<Option<(i32, u64)>>,
    /// Position of each process and how deep it is in the tree.
    rows: RefCell<Vec<(usize, i32)>>,
    data: RefCell<Rc<SystemSnapshot>>,
    icons: RefCell<HashMap<(i32, u64), Rc<str>>>,
}

pub struct DetailsPage {
    root: gtk4::Box,
    search: gtk4::SearchEntry,
    state: Rc<State>,
}

impl DetailsPage {
    pub fn new(core: &Rc<Core>) -> Self {
        let (root, head) = page("Detalles");
        let search = search("Buscar por nombre, comando, usuario o PID");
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
            count: label("", "hint"),
            query: RefCell::default(),
            filter: Cell::new(0),
            selection: Cell::new(None),
            rows: RefCell::default(),
            data: RefCell::new(core.snapshot()),
            icons: RefCell::default(),
        });
        let bar = hbox(10);
        bar.append(&choices(&["Todos", "Míos", "Activos", "En pausa o zombis"], 0, {
            let state = state.clone();
            move |i| {
                state.filter.set(i);
                state.table.to_top();
                state.update();
            }
        }));
        bar.append(&choices(&["Lista", "Árbol"], usize::from(core.settings.borrow().tree), {
            let state = state.clone();
            move |i| {
                state.core.change(|s| s.tree = i == 1);
                state.table.to_top();
                state.update();
            }
        }));
        state.count.set_hexpand(true);
        state.count.set_xalign(1.0);
        bar.append(&state.count);
        root.append(&bar);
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
        state.table.set_actions(TableActions {
            row: Box::new({
                let state = Rc::downgrade(&state);
                move |i| state.upgrade().and_then(|s| s.view(i)).unwrap_or_default()
            }),
            select: Box::new({
                let state = state.clone();
                move |i| {
                    let id = state.rows.borrow().get(i).map(|(p, _)| state.data.borrow().processes[*p].id());
                    state.selection.set(id);
                    state.table.refresh(state.rows.borrow().len(), Some(i));
                    state.inspect();
                }
            }),
            toggle: Box::new(|_, _| {}),
            menu: Box::new({
                let state = state.clone();
                move |_, over, x, y| {
                    if let Some(target) = state.target() {
                        show_menu(over, x, y, state.core.menu(&target));
                    }
                }
            }),
            sort: Box::new({
                let state = state.clone();
                move |column| {
                    state.core.change(|s| {
                        let same = s.details_sort.0 == column;
                        s.details_sort = (column, if same { !s.details_sort.1 } else { column >= 4 });
                    });
                    state.table.to_top();
                    state.update();
                }
            }),
        });
        Self { root, search, state }
    }
}

impl Page for DetailsPage {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn refresh(&self) {
        let snapshot = self.state.core.snapshot();
        if !snapshot.processes.is_empty() {
            let mut icons = self.state.icons.borrow_mut();
            icons.clear();
            for group in &snapshot.groups {
                let icon: Rc<str> = (*group.icon).into();
                icons.extend(group.members.iter().map(|&i| (snapshot.processes[i].id(), icon.clone())));
            }
            drop(icons);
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
    fn update(&self) {
        let data = self.data.borrow().clone();
        let (column, descending) = self.core.settings.borrow().details_sort;
        let query = self.query.borrow().clone();
        let filter = self.filter.get();
        let mut found: Vec<usize> = (0..data.processes.len())
            .filter(|&i| {
                let p = &data.processes[i];
                let wanted = match filter {
                    1 => p.uid == data.my_uid,
                    2 => p.load.cpu >= 0.1 || p.load.gpu >= 0.1 || p.load.disk > 1.0 || p.load.net > 1.0,
                    3 => matches!(p.state, 'T' | 't' | 'Z'),
                    _ => true,
                };
                wanted
                    && (query.is_empty()
                        || p.name.to_lowercase().contains(&query)
                        || p.cmdline.to_lowercase().contains(&query)
                        || *p.user == *query
                        || p.pid.to_string().contains(&query))
            })
            .collect();
        found.sort_by(|&a, &b| {
            let (a, b) = (&data.processes[a], &data.processes[b]);
            let ordering = match column {
                0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                1 => a.pid.cmp(&b.pid),
                2 => state_label(a.state).cmp(state_label(b.state)),
                3 => a.user.cmp(&b.user),
                4 => a.load.cpu.total_cmp(&b.load.cpu),
                5 => a.own_bytes.cmp(&b.own_bytes),
                6 => a.load.gpu.total_cmp(&b.load.gpu),
                7 => a.load.disk.total_cmp(&b.load.disk),
                8 => a.load.net.total_cmp(&b.load.net),
                9 => a.threads.cmp(&b.threads),
                _ => a.nice.cmp(&b.nice),
            };
            let ordering = if descending { ordering.reverse() } else { ordering };
            ordering.then(b.own_bytes.cmp(&a.own_bytes)).then(a.pid.cmp(&b.pid))
        });
        let rows = if self.core.settings.borrow().tree {
            as_tree(&data.processes, &found)
        } else {
            found.into_iter().map(|i| (i, 0)).collect()
        };
        set_text(&self.count, &format!("{} de {} procesos", rows.len(), data.processes.len()));
        let selected = self.selection.get().and_then(|id| rows.iter().position(|(i, _)| data.processes[*i].id() == id));
        let count = rows.len();
        *self.rows.borrow_mut() = rows;
        self.table.refresh(count, selected);
        self.table.show_sorting(column, descending);
    }

    fn view(&self, index: usize) -> Option<RowView> {
        let data = self.data.borrow();
        let (i, depth) = *self.rows.borrow().get(index)?;
        let p = &data.processes[i];
        let plain = |text: String| (text, 0);
        Some(RowView {
            depth,
            icon: self.icons.borrow().get(&p.id()).cloned().unwrap_or_default(),
            name: p.name.to_string(),
            cells: vec![
                plain(p.pid.to_string()),
                plain(state_label(p.state).into()),
                plain(p.user.to_string()),
                usage(p.load.cpu, [2.0, 6.0, 15.0, 35.0]),
                memory(p.own_bytes, data.mem.total_bytes.max(1) as f64),
                usage(p.load.gpu, [2.0, 10.0, 30.0, 60.0]),
                rate(p.load.disk, 1e5),
                rate(p.load.net, 1e4),
                plain(p.threads.to_string()),
                plain(p.nice.to_string()),
            ],
            ..RowView::default()
        })
    }

    fn subject(&self) -> Option<Subject> {
        let id = self.selection.get()?;
        let data = self.data.borrow();
        let p = data.processes.iter().find(|p| p.id() == id)?;
        let parent = data.processes.iter().find(|other| other.pid == p.ppid);
        Some(Subject {
            key: format!("{id:?}"),
            icon: self.icons.borrow().get(&id).cloned().unwrap_or_default(),
            kind: parent.map_or_else(|| "Proceso".into(), |other| format!("Iniciado por {}", other.name)),
            target: Target { name: p.name.to_string(), processes: vec![p.clone()] },
            load: p.load,
            own_bytes: p.own_bytes,
        })
    }

    fn target(&self) -> Option<Target> {
        self.subject().map(|s| s.target)
    }

    fn inspect(&self) {
        let subject = self.subject();
        self.end.set_sensitive(subject.is_some());
        self.inspector.show(subject);
    }

    fn end_selected(&self) {
        if let Some(target) = self.target() {
            self.core.end(&target);
        }
    }
}

/// Each process under the one that started it, keeping the order among siblings.
fn as_tree(processes: &[ProcessInfo], order: &[usize]) -> Vec<(usize, i32)> {
    let present: HashSet<i32> = order.iter().map(|&i| processes[i].pid).collect();
    let mut children: HashMap<i32, Vec<usize>> = HashMap::new();
    let mut pending = Vec::new();
    for &i in order {
        let p = &processes[i];
        if p.ppid != p.pid && present.contains(&p.ppid) {
            children.entry(p.ppid).or_default().push(i);
        } else {
            pending.push((i, 0));
        }
    }
    pending.reverse();
    let mut rows = Vec::with_capacity(order.len());
    while let Some((i, depth)) = pending.pop() {
        rows.push((i, depth));
        // Taking them out also prevents going around in circles
        let below = children.remove(&processes[i].pid).unwrap_or_default();
        pending.extend(below.into_iter().rev().map(|c| (c, (depth + 1).min(12))));
    }
    rows
}
