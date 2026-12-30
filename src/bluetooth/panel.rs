//! The Bluetooth panel: the devices of the user, and searching and linking new ones.

use super::{Bluetooth, Device, Question, Task};
use crate::ui;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const LIST_HEIGHT: i32 = 330;

/// Its parts stay, and with them the scroll; only what is inside is written again.
pub struct View {
    bt: Bluetooth,
    status: gtk4::Label,
    power: gtk4::Switch,
    /// What has to be answered to link a device.
    ask: gtk4::Box,
    asked: RefCell<Option<Question>>,
    list: gtk4::Box,
    scroll: gtk4::ScrolledWindow,
    search: gtk4::Button,
}

impl View {
    pub fn build(body: &gtk4::Box, bt: &Bluetooth) -> Rc<Self> {
        let (head, status) = ui::header("Bluetooth", " ");
        let power = gtk4::Switch::new();
        power.set_valign(gtk4::Align::Center);
        head.append(&power);
        body.append(&head);
        let ask = ui::vbox(8);
        ask.add_css_class("p-card");
        body.append(&ask);
        let list = ui::vbox(0);
        let scroll = ui::scroll(&list, LIST_HEIGHT);
        body.append(&scroll);
        let search = ui::text_button("Buscar dispositivos");
        search.add_css_class("bt-search");
        body.append(&search);

        let me = Rc::new(Self { bt: bt.clone(), status, power, ask, asked: RefCell::default(), list, scroll, search });
        {
            let bt = bt.clone();
            me.power.connect_state_set(move |_, on| {
                // Also when it is us who move it
                if bt.now().powered != on {
                    bt.set_power(on);
                }
                glib::Propagation::Proceed
            });
        }
        {
            let bt = bt.clone();
            me.search.connect_clicked(move |_| {
                if bt.searching() {
                    bt.stop_search();
                    bt.changed();
                } else {
                    bt.search();
                }
            });
        }
        me.fill();
        me
    }

    pub fn fill(&self) {
        let now = self.bt.now();
        let task = self.bt.task();
        self.status.set_text(&self.summary());
        self.power.set_visible(now.available());
        self.power.set_active(now.powered);
        self.search.set_visible(now.powered);
        self.search.set_sensitive(task.is_none());
        self.search.set_label(match (self.bt.searching(), self.bt.searched()) {
            (true, _) => "Dejar de buscar",
            (_, true) => "Buscar otra vez",
            _ => "Buscar dispositivos",
        });
        self.question();

        ui::clear(&self.list);
        self.scroll.set_min_content_height(-1);
        if !now.available() {
            self.list.append(&ui::empty("Este equipo no tiene Bluetooth, o está desconectado."));
            return;
        }
        if !now.powered {
            self.list.append(&ui::empty("Enciéndelo para usar tus dispositivos."));
            return;
        }
        let found = self.bt.found();
        // With its final size from the start: growing, every new one would move the others under the pointer
        self.scroll.set_min_content_height(if self.bt.searched() { LIST_HEIGHT } else { -1 });
        if self.bt.searching() || !found.is_empty() {
            self.list.append(&ui::section("Cerca de ti"));
            for d in &found {
                self.list.append(&self.row(d, Task::Link));
            }
            if found.is_empty() {
                self.list.append(&ui::empty(
                    "Pon tu dispositivo en modo de vinculación: suele ser mantener presionado su botón de Bluetooth hasta que parpadee. En un teléfono, abre sus ajustes de Bluetooth.",
                ));
            }
        } else if self.bt.searched() {
            self.list.append(&ui::empty("No apareció nada nuevo. Revisa que esté en modo de vinculación y cerca."));
        }
        if !now.known.is_empty() {
            self.list.append(&ui::section("Tus dispositivos"));
            for d in &now.known {
                self.list.append(&self.row(d, if d.connected { Task::Disconnect } else { Task::Connect }));
            }
        } else if !self.bt.searched() {
            self.list.append(&ui::empty("Todavía no tienes dispositivos vinculados."));
        }
    }

    fn summary(&self) -> String {
        let now = self.bt.now();
        if let Some((task, device)) = self.bt.task() {
            return match task {
                Task::Link => format!("Vinculando {}…", device.name),
                Task::Connect => format!("Conectando {}…", device.name),
                Task::Disconnect => format!("Desconectando {}…", device.name),
                Task::Forget => format!("Olvidando {}…", device.name),
            };
        }
        let result = self.bt.result();
        // The errors are long, and this is what matters now
        self.status.set_wrap(!result.is_empty());
        self.status.set_max_width_chars(if result.is_empty() { -1 } else { 34 });
        self.status.set_ellipsize(if result.is_empty() { gtk4::pango::EllipsizeMode::End } else { gtk4::pango::EllipsizeMode::None });
        if !result.is_empty() {
            return result;
        }
        match (now.available(), now.powered, now.connected()) {
            (false, ..) => "No hay adaptador".into(),
            (_, false, _) => "Apagado".into(),
            _ if self.bt.searching() => "Buscando…".into(),
            (_, _, 0) => "Sin dispositivos conectados".into(),
            (_, _, 1) => "1 dispositivo conectado".into(),
            (_, _, n) => format!("{n} dispositivos conectados"),
        }
    }

    /// `click` is what a click on it does.
    fn row(&self, device: &Device, click: Task) -> gtk4::Box {
        let mut detail = match (click, device.battery) {
            (Task::Disconnect, Some(b)) => format!("Conectado · batería {b} %"),
            (Task::Disconnect, None) => "Conectado".into(),
            _ => device.kind.to_string(),
        };
        let busy = self.bt.task();
        let here = busy.as_ref().filter(|(_, d)| d.path == device.path).map(|(task, _)| *task);
        if let Some(task) = here {
            detail = match task {
                Task::Link => "Vinculando…",
                Task::Connect => "Conectando…",
                Task::Disconnect => "Desconectando…",
                Task::Forget => "Olvidando…",
            }
            .into();
        }
        let content = ui::row(Some(&ui::icon(device.icon, 18)), &device.name, &detail);
        if device.connected {
            content.append(&ui::check());
        }
        if click == Task::Link && here.is_none() {
            content.append(&ui::label("Vincular", "bt-link"));
        }
        let b = ui::row_button(&content);
        b.set_hexpand(true);
        b.set_sensitive(busy.is_none());
        b.set_tooltip_text(match click {
            Task::Disconnect => Some("Clic para desconectar"),
            Task::Connect => Some("Clic para conectar"),
            _ => None,
        });
        {
            let (bt, device) = (self.bt.clone(), device.clone());
            b.connect_clicked(move |_| bt.start(click, device.clone()));
        }
        let line = ui::hbox(2);
        line.add_css_class("p-line");
        line.append(&b);
        if let Some(address) = device.buttons().filter(|_| busy.is_none()) {
            let b = ui::icon_button("configure-symbolic", "Configurar sus botones");
            b.add_css_class("p-on-hover");
            b.connect_clicked(move |_| {
                if let Some(app) = gtk4::gio::Application::default() {
                    app.activate_action("controls", Some(&address.to_variant()));
                }
            });
            line.append(&b);
        }
        if device.paired && busy.is_none() {
            line.append(&self.forget(device));
        }
        line
    }

    /// It has to be linked again afterwards, so it needs a second click.
    fn forget(&self, device: &Device) -> gtk4::Button {
        let b = ui::icon_button("user-trash-symbolic", "Olvidar este dispositivo");
        b.add_css_class("p-on-hover");
        let armed = Rc::new(Cell::new(false));
        let (bt, device) = (self.bt.clone(), device.clone());
        b.connect_clicked(move |b| {
            if armed.get() {
                return bt.start(Task::Forget, device.clone());
            }
            armed.set(true);
            b.set_label("¿Olvidar?");
            b.add_css_class("p-danger");
            b.add_css_class("bt-sure");
            let (armed, b) = (armed.clone(), b.clone());
            glib::timeout_add_local_once(Duration::from_secs(3), move || {
                armed.set(false);
                b.set_icon_name("user-trash-symbolic");
                b.remove_css_class("p-danger");
                b.remove_css_class("bt-sure");
            });
        });
        b
    }

    fn question(&self) {
        let question = self.bt.question();
        if *self.asked.borrow() == question && self.ask.first_child().is_some() == question.is_some() {
            self.ask.set_visible(question.is_some());
            return;
        }
        self.asked.replace(question.clone());
        ui::clear(&self.ask);
        self.ask.set_visible(question.is_some());
        let (Some(question), Some((_, device))) = (question, self.bt.task()) else {
            return;
        };
        let name = &device.name;
        let (text, code) = match &question {
            Question::Same(code) => (format!("¿{name} muestra este mismo código?"), Some(code)),
            Question::Type(code) => (format!("Escribe este código en {name} y presiona Enter ahí:"), Some(code)),
            Question::Tell { .. } => (format!("Escribe el código de {name}. Viene en su manual o en su pantalla; suele ser 0000 o 1234."), None),
        };
        let text = ui::paragraph(&text, "p-text");
        text.set_max_width_chars(34);
        self.ask.append(&text);
        if let Some(code) = code {
            let l = ui::label(code, "p-big");
            l.set_xalign(0.5);
            self.ask.append(&l);
        }
        let buttons = ui::hbox(8);
        buttons.set_halign(gtk4::Align::End);
        let no = ui::text_button("Cancelar");
        let bt = self.bt.clone();
        no.connect_clicked(move |_| bt.cancel());
        buttons.append(&no);
        let entry = matches!(question, Question::Tell { .. }).then(|| {
            let e = gtk4::Entry::new();
            e.add_css_class("p-entry");
            e.set_max_length(16);
            let bt = self.bt.clone();
            e.connect_activate(move |e| bt.reply(&e.text()));
            self.ask.append(&e);
            e
        });
        if !matches!(question, Question::Type(_)) {
            let yes = ui::text_button(if entry.is_some() { "Vincular" } else { "Sí, es el mismo" });
            yes.add_css_class("p-btn-main");
            let (bt, entry) = (self.bt.clone(), entry.clone());
            yes.connect_clicked(move |_| bt.reply(&entry.as_ref().map(|e| e.text()).unwrap_or_default()));
            buttons.append(&yes);
        }
        self.ask.append(&buttons);
        if let Some(e) = entry {
            e.grab_focus();
        }
        // What is asked is above; the list may be far down
        self.scroll.vadjustment().set_value(0.0);
    }
}
