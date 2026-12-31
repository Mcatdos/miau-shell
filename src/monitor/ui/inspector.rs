//! Panel on the right with everything about what is selected.

use super::actions::{priority, Target};
use super::widgets::{button, hbox, icon_button, label, scrolled, set_text, show_menu, vbox, Facts};
use super::{icons, push, Core};
use crate::monitor::apps::explanation;
use crate::monitor::charts::{draw_chart, Color, CPU, MEMORY};
use crate::monitor::sysinfo::{format_bytes, format_rate, inspect_process, state_label, Load, ProcessDetail};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

/// What is selected, as the page sees it now.
pub struct Subject {
    /// Changes when it is another one.
    pub key: String,
    pub icon: Rc<str>,
    pub kind: String,
    pub target: Target,
    pub load: Load,
    pub own_bytes: u64,
}

struct Curve {
    root: gtk4::Box,
    value: gtk4::Label,
    area: gtk4::DrawingArea,
    data: Rc<RefCell<VecDeque<f64>>>,
    max: Rc<Cell<f64>>,
}

impl Curve {
    fn new(name: &str, color: Color) -> Self {
        let root = vbox(4);
        let line = hbox(8);
        let title = label(name, "gauge-name");
        title.set_hexpand(true);
        let value = label("", "gauge-value");
        line.append(&title);
        line.append(&value);
        let area = gtk4::DrawingArea::new();
        area.set_content_height(52);
        let data: Rc<RefCell<VecDeque<f64>>> = Rc::default();
        let max = Rc::new(Cell::new(1.0));
        area.set_draw_func({
            let (data, max) = (data.clone(), max.clone());
            move |_, cr, w, h| draw_chart(cr, w as f64, h as f64, &[(&data.borrow(), color)], max.get())
        });
        root.append(&line);
        root.append(&area);
        Self { root, value, area, data, max }
    }

    fn add(&self, value: f64, text: &str, least: f64) {
        push(&mut self.data.borrow_mut(), value);
        let top = self.data.borrow().iter().copied().fold(0.0, f64::max);
        self.max.set((top * 1.25).max(least));
        set_text(&self.value, text);
        self.area.queue_draw();
    }
}

pub struct Inspector {
    pub root: gtk4::Box,
    core: Rc<Core>,
    empty: gtk4::Label,
    body: gtk4::Box,
    icon: gtk4::Image,
    name: gtk4::Label,
    kind: gtk4::Label,
    about: gtk4::Label,
    cpu: Curve,
    memory: Curve,
    facts: Facts,
    command: gtk4::Label,
    path: gtk4::Label,
    subject: Rc<RefCell<Option<Subject>>>,
    detail: Rc<RefCell<Option<ProcessDetail>>>,
    turn: Cell<u32>,
}

impl Inspector {
    pub fn new(core: &Rc<Core>) -> Self {
        let root = vbox(0);
        root.add_css_class("inspector");
        let empty = label("Elige un proceso para ver aquí qué es, qué consume y qué puedes hacer con él.", "hint");
        empty.set_wrap(true);
        empty.set_justify(gtk4::Justification::Center);
        empty.set_xalign(0.5);
        empty.set_vexpand(true);

        let body = vbox(14);
        body.set_visible(false);
        let head = hbox(12);
        let icon = gtk4::Image::new();
        let names = vbox(1);
        names.set_valign(gtk4::Align::Center);
        let name = label("", "inspector-name");
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let kind = label("", "inspector-kind");
        kind.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        names.append(&name);
        names.append(&kind);
        head.append(&icon);
        head.append(&names);
        body.append(&head);

        let subject: Rc<RefCell<Option<Subject>>> = Rc::default();
        let buttons = hbox(8);
        let end = button("Finalizar", "btn-danger");
        end.set_hexpand(true);
        end.connect_clicked({
            let (core, subject) = (core.clone(), subject.clone());
            move |_| {
                let target = subject.borrow().as_ref().map(|s| s.target.clone());
                if let Some(target) = target {
                    core.end(&target);
                }
            }
        });
        let more = icon_button("view-more-symbolic", "Más acciones");
        more.connect_clicked({
            let (core, subject) = (core.clone(), subject.clone());
            move |b| {
                let target = subject.borrow().as_ref().map(|s| s.target.clone());
                if let Some(target) = target {
                    show_menu(b.upcast_ref(), 0.0, b.height() as f64 + 4.0, core.menu(&target));
                }
            }
        });
        buttons.append(&end);
        buttons.append(&more);
        body.append(&buttons);

        let about = label("", "about");
        about.set_wrap(true);
        body.append(&about);
        let cpu = Curve::new("Procesador", CPU);
        let memory = Curve::new("Memoria", MEMORY);
        body.append(&cpu.root);
        body.append(&memory.root);
        let facts = Facts::new(
            &["Gráficos", "Disco", "Red", "Hilos", "Estado", "Prioridad", "PID", "Usuario", "En swap", "Archivos abiertos", "Con lo compartido", "Leído y escrito"],
            2,
        );
        body.append(&facts.root);
        let path = label("", "command");
        path.set_wrap(true);
        path.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        path.set_selectable(true);
        body.append(&label("Programa", "fact-name"));
        body.append(&path);
        body.append(&label("Comando", "fact-name"));
        let command = label("", "command");
        command.set_wrap(true);
        command.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        command.set_lines(6);
        command.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        command.set_selectable(true);
        body.append(&command);

        let all = vbox(0);
        all.append(&empty);
        all.append(&body);
        root.append(&scrolled(&all));
        // The width is of the table: this keeps the one it asks for
        root.set_hexpand(false);
        for text in [&empty, &about, &path, &command] {
            text.set_max_width_chars(30);
        }
        root.set_size_request(270, -1);
        Self {
            root,
            core: core.clone(),
            empty,
            body,
            icon,
            name,
            kind,
            about,
            cpu,
            memory,
            facts,
            command,
            path,
            subject,
            detail: Rc::default(),
            turn: Cell::new(0),
        }
    }

    pub fn show(&self, new: Option<Subject>) {
        self.root.set_visible(self.core.settings.borrow().panel);
        self.empty.set_visible(new.is_none());
        self.body.set_visible(new.is_some());
        let Some(new) = new else {
            *self.subject.borrow_mut() = None;
            return;
        };
        let another = self.subject.borrow().as_ref().is_none_or(|old| old.key != new.key);
        if another {
            self.cpu.data.borrow_mut().clear();
            self.memory.data.borrow_mut().clear();
            *self.detail.borrow_mut() = None;
            self.turn.set(0);
            icons::show_sized(&self.icon, &new.icon, 40);
        }
        let Some(main) = new.target.processes.first() else {
            return;
        };
        set_text(&self.name, &new.target.name);
        set_text(&self.kind, &new.kind);
        let about = explanation(&main.name).unwrap_or_default();
        set_text(&self.about, about);
        self.about.set_visible(!about.is_empty());

        self.cpu.add(new.load.cpu, &percent(new.load.cpu), 4.0);
        self.memory.add(new.own_bytes as f64, &format_bytes(new.own_bytes), 1e6);
        let detail = self.detail.borrow();
        let wait = || String::from("…");
        let (swap, files, traffic) = detail.as_ref().map_or_else(|| (wait(), wait(), wait()), |d| {
            let traffic = format!("{} / {}", format_bytes(d.io_read_total), format_bytes(d.io_write_total));
            (format_bytes(d.swap_kb * 1024), d.open_fds.to_string(), traffic)
        });
        // Its fair part of what it shares; for the ones of others, only the whole is known
        let shared = detail.as_ref().map_or(0, |d| d.pss_kb * 1024);
        let shared = if shared > 0 { shared } else { main.rss_bytes };
        let threads: u32 = new.target.processes.iter().map(|p| p.threads).sum();
        self.facts.set(&[
            percent(new.load.gpu),
            format_rate(new.load.disk),
            format_rate(new.load.net),
            threads.to_string(),
            state_label(main.state).into(),
            priority(main.nice),
            main.pid.to_string(),
            main.user.to_string(),
            swap,
            files,
            format_bytes(shared),
            traffic,
        ]);
        let program = detail.as_ref().map(|d| d.exe_path.as_str()).unwrap_or("…");
        set_text(&self.path, if program.is_empty() { "Solo lo ve el administrador" } else { program });
        let command = if main.cmdline.is_empty() { &main.name } else { &main.cmdline };
        // Whole, some take a hundred lines
        let short: String = command.chars().take(400).collect();
        set_text(&self.command, &short);

        // These numbers are expensive for the kernel: now and then, and without stopping the window
        let turn = self.turn.get();
        self.turn.set(turn + 1);
        if turn % 4 == 0 {
            let (pid, key) = (main.pid, new.key.clone());
            let (detail, subject) = (self.detail.clone(), self.subject.clone());
            glib::spawn_future_local(async move {
                let read = gio::spawn_blocking(move || inspect_process(pid)).await.ok().flatten();
                if subject.borrow().as_ref().is_some_and(|s| s.key == key) {
                    *detail.borrow_mut() = read;
                }
            });
        }
        *self.subject.borrow_mut() = Some(new);
    }
}

pub fn percent(value: f64) -> String {
    if value >= 9.95 { format!("{value:.0} %") } else { format!("{value:.1} %") }
}
