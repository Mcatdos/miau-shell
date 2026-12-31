//! The window where the user says what each button does.

use super::codes::{self, ALT, CTRL, ENTER, ESC, META, SHIFT};
use super::devices::{self, Found, Kind};
use super::{Action, Button, Controls, Preset, Profile, Way};
use crate::ui;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// The names are the ones of `gapplication action dev.obed.MiauShell panel`.
const PANELS: [(&str, &str); 15] = [
    ("launcher", "Cajón de apps"),
    ("tv", "Modo TV"),
    ("clipboard", "Portapapeles"),
    ("capture", "Capturar pantalla"),
    ("record", "Grabar región"),
    ("record-screen", "Grabar pantalla"),
    ("replay", "Guardar repetición"),
    ("tools", "Herramientas"),
    ("mixer", "Mezclador"),
    ("audio", "Sonido"),
    ("bluetooth", "Bluetooth"),
    ("network", "Red"),
    ("notifications", "Avisos"),
    ("calendar", "Calendario"),
    ("clock", "Reloj"),
];

const COMBINATIONS: [(&str, &[u16]); 17] = [
    ("Enter", &[ENTER]),
    ("Esc", &[ESC]),
    ("Espacio", &[57]),
    ("Retroceso", &[14]),
    ("Flecha arriba", &[103]),
    ("Flecha abajo", &[108]),
    ("Flecha izquierda", &[105]),
    ("Flecha derecha", &[106]),
    ("Re Pág", &[104]),
    ("Av Pág", &[109]),
    ("Copiar", &[CTRL, 46]),
    ("Pegar", &[CTRL, 47]),
    ("Deshacer", &[CTRL, 44]),
    ("Cambiar de ventana", &[ALT, 15]),
    ("Cerrar ventana", &[ALT, 62]),
    ("Ver el escritorio", &[META, 32]),
    ("Bloquear", &[META, 38]),
];

const MEDIA: [(&str, u16); 8] = [
    ("Reproducir o pausar", 164),
    ("Anterior", 165),
    ("Siguiente", 163),
    ("Subir volumen", 115),
    ("Bajar volumen", 114),
    ("Silenciar", 113),
    ("Subir brillo", 225),
    ("Bajar brillo", 224),
];

const CLICKS: [(&str, u16); 5] = [
    ("Clic izquierdo", codes::LEFT),
    ("Clic derecho", codes::RIGHT),
    ("Clic del medio", codes::MIDDLE),
    ("Atrás", codes::BACK),
    ("Adelante", codes::FORWARD),
];

const WAYS: [Way; 4] = [Way::Up, Way::Down, Way::Left, Way::Right];

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Device,
    /// What to do with a button.
    Choose(Button),
    Apps(Button),
}

pub struct Window {
    controls: Controls,
    win: gtk4::Window,
    list: gtk4::Box,
    side: gtk4::Box,
    scroll: gtk4::ScrolledWindow,
    chosen: RefCell<Option<String>>,
    /// To choose it as soon as it is known.
    near: RefCell<Option<String>>,
    page: Cell<Page>,
    /// The next keys are for this button.
    capturing: Cell<Option<Button>>,
    trouble: RefCell<String>,
    device_rows: RefCell<HashMap<String, gtk4::Widget>>,
    button_rows: RefCell<HashMap<Button, gtk4::Widget>>,
}

/// What a key writes in the layout of the user.
fn written(code: u16) -> Option<String> {
    let (key, ..) = gdk::Display::default()?.translate_key(code as u32 + 8, gdk::ModifierType::empty(), 0)?;
    let dead = match key {
        gdk::Key::dead_acute => "´",
        gdk::Key::dead_grave => "`",
        gdk::Key::dead_circumflex => "^",
        gdk::Key::dead_diaeresis => "¨",
        gdk::Key::dead_tilde => "~",
        _ => return key.to_unicode().filter(|c| !c.is_control() && !c.is_whitespace()).map(|c| c.to_uppercase().collect()),
    };
    Some(dead.into())
}

impl Window {
    pub fn build(controls: &Controls) -> Rc<Self> {
        let win = gtk4::Window::builder()
            .application(&controls.0.app)
            .title("Controles y teclados")
            .default_width(840)
            .default_height(660)
            .build();
        win.add_css_class("controls");
        if !controls.0.state.borrow().config.dark {
            win.add_css_class("light-glass-text");
        }
        let root = ui::hbox(0);
        root.add_css_class("p-panel");

        let left = ui::vbox(0);
        left.set_size_request(270, -1);
        // Its rows want all the width there is
        left.set_hexpand(false);
        let (head, _) = ui::header("Dispositivos", "Presiona un botón para ver cuál es");
        left.append(&head);
        let list = ui::vbox(2);
        let devices = ui::scroll(&list, 2000);
        devices.set_vexpand(true);
        left.append(&devices);
        let link = ui::text_button("Vincular por Bluetooth");
        link.add_css_class("bt-search");
        {
            let app = controls.0.app.clone();
            link.connect_clicked(move |_| app.activate_action("panel", Some(&"bluetooth".to_variant())));
        }
        left.append(&link);
        root.append(&left);

        let side = ui::vbox(0);
        side.add_css_class("ctl-side");
        side.set_hexpand(true);
        let scroll = ui::scroll(&side, 4000);
        scroll.set_hexpand(true);
        scroll.set_vexpand(true);
        scroll.add_css_class("ctl-body");
        root.append(&scroll);
        win.set_child(Some(&root));

        let me = Rc::new(Self {
            controls: controls.clone(),
            win: win.clone(),
            list,
            side,
            scroll,
            chosen: RefCell::default(),
            near: RefCell::default(),
            page: Cell::new(Page::Device),
            capturing: Cell::default(),
            trouble: RefCell::default(),
            device_rows: RefCell::default(),
            button_rows: RefCell::default(),
        });
        {
            let me = Rc::downgrade(&me);
            win.connect_unrealize(move |_| {
                if let Some(me) = me.upgrade() {
                    me.controls.closed();
                }
            });
        }
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let me = Rc::downgrade(&me);
            keys.connect_key_pressed(move |_, _, code, held| match me.upgrade() {
                Some(me) => me.key(code, held, true),
                None => glib::Propagation::Proceed,
            });
        }
        {
            let me = Rc::downgrade(&me);
            keys.connect_key_released(move |_, _, code, held| {
                if let Some(me) = me.upgrade() {
                    let _ = me.key(code, held, false);
                }
            });
        }
        win.add_controller(keys);
        me.fill();
        me
    }

    pub fn present(&self) {
        self.win.present();
    }

    pub fn show_device(self: &Rc<Self>, near: String) {
        self.near.replace(Some(near));
        self.page.set(Page::Device);
        self.fill();
    }

    fn found(&self, id: &str) -> Option<Found> {
        self.controls.0.found.borrow().iter().find(|f| f.id == id).cloned()
    }

    pub fn fill(self: &Rc<Self>) {
        let found = self.controls.0.found.borrow().clone();
        let kept = self.controls.0.profiles.borrow().clone();
        let near = self.near.borrow().clone();
        if let Some(near) = near {
            let id = found.iter().map(|f| &f.id).chain(kept.iter().map(|p| &p.id)).find(|id| id.contains(&near)).cloned();
            if id.is_some() {
                self.near.replace(None);
                self.chosen.replace(id);
            }
        }
        ui::clear(&self.list);
        let mut rows = HashMap::new();
        for f in &found {
            let on = kept.iter().any(|p| p.id == f.id && p.on);
            let detail = match (f.taken, on) {
                (true, _) => "Lo tiene otro programa",
                (_, true) => "Con tus botones",
                _ if f.bluetooth => "Bluetooth",
                _ => f.kind.name(),
            };
            let row = self.device_row(&f.id, &f.name, f.kind, detail);
            if on && !f.taken {
                if let Some(content) = row.child().and_downcast::<gtk4::Box>() {
                    content.append(&ui::check());
                }
            }
            self.list.append(&row);
            rows.insert(f.id.clone(), row.upcast());
        }
        let gone: Vec<&Profile> = kept.iter().filter(|p| !found.iter().any(|f| f.id == p.id)).collect();
        if !gone.is_empty() {
            self.list.append(&ui::section("Sin conectar"));
        }
        for p in gone {
            let row = self.device_row(&p.id, &p.name, p.kind, if p.on { "Con tus botones al conectarse" } else { "Apagado" });
            row.add_css_class("p-away");
            self.list.append(&row);
        }
        self.device_rows.replace(rows);
        // A list of applications does not change because of a device, and it may be being searched
        if !matches!(self.page.get(), Page::Apps(_)) {
            self.fill_side();
        }
    }

    fn device_row(self: &Rc<Self>, id: &str, name: &str, kind: Kind, detail: &str) -> gtk4::Button {
        let b = ui::row_button(&ui::row(Some(&ui::icon(kind.icon(), 18)), name, detail));
        if self.chosen.borrow().as_deref() == Some(id) {
            b.add_css_class("ctl-chosen");
        }
        let (me, id) = (Rc::downgrade(self), id.to_string());
        b.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.choose(&id);
            }
        });
        b
    }

    fn choose(self: &Rc<Self>, id: &str) {
        self.chosen.replace(Some(id.into()));
        self.page.set(Page::Device);
        self.capturing.set(None);
        self.trouble.replace(String::new());
        self.controls.listen(None);
        self.fill();
        self.scroll.vadjustment().set_value(0.0);
    }

    /// Something has been pressed in one of the devices.
    pub fn pressed(self: &Rc<Self>, id: &str, button: Button, down: bool) {
        if down && self.chosen.borrow().is_none() {
            return self.choose(id);
        }
        let mark = |w: Option<&gtk4::Widget>| {
            if let Some(w) = w {
                if down { w.add_css_class("ctl-pressed") } else { w.remove_css_class("ctl-pressed") }
            }
        };
        mark(self.device_rows.borrow().get(id));
        if self.chosen.borrow().as_deref() == Some(id) {
            mark(self.button_rows.borrow().get(&button));
        }
    }

    pub fn learned(self: &Rc<Self>, id: &str, button: Button) {
        if self.chosen.borrow().as_deref() == Some(id) {
            self.go(Page::Choose(button));
        }
    }

    fn go(self: &Rc<Self>, page: Page) {
        self.page.set(page);
        self.stop_capture();
        self.fill_side();
        self.scroll.vadjustment().set_value(0.0);
    }

    fn click(self: &Rc<Self>, button: &gtk4::Button, run: impl Fn(&Rc<Self>) + 'static) {
        let me = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                run(&me);
            }
        });
    }

    fn fill_side(self: &Rc<Self>) {
        ui::clear(&self.side);
        self.button_rows.borrow_mut().clear();
        let id = self.chosen.borrow().clone();
        let Some((id, profile)) = id.and_then(|id| Some((id.clone(), self.controls.profile(&id)?))) else {
            let nothing = self.controls.0.found.borrow().is_empty();
            let text = if nothing {
                "No hay controles ni teclados conectados. Conecta uno por cable, o vincúlalo por Bluetooth."
            } else {
                "Presiona cualquier botón de tu control, teclado o control remoto, o elígelo en la lista."
            };
            let l = ui::empty(text);
            l.set_margin_top(180);
            self.side.append(&l);
            return;
        };
        match self.page.get() {
            Page::Device => self.fill_device(&id, &profile),
            Page::Choose(button) => self.fill_choose(&id, &profile, button),
            Page::Apps(button) => self.fill_apps(&id, button),
        }
    }

    // --------------------------------------------------------------- a device

    fn fill_device(self: &Rc<Self>, id: &str, profile: &Profile) {
        let found = self.found(id);
        let detail = match &found {
            None => "Sin conectar",
            Some(f) if f.taken => "Lo tiene otro programa",
            _ if profile.binds.is_empty() => "Todavía hace lo de siempre",
            _ if profile.on => "Con tus botones",
            _ => "Apagado: hace lo de siempre",
        };
        let (head, _) = ui::header(&profile.name, detail);
        if !profile.binds.is_empty() {
            let power = gtk4::Switch::new();
            power.set_valign(gtk4::Align::Center);
            power.set_active(profile.on);
            power.set_tooltip_text(Some("Usar estos botones"));
            let (me, id) = (Rc::downgrade(self), id.to_string());
            power.connect_state_set(move |_, on| {
                if let Some(me) = me.upgrade() {
                    me.controls.change(&id, |p| p.on = on);
                    me.fill_later();
                }
                glib::Propagation::Proceed
            });
            head.append(&power);
        }
        self.side.append(&head);
        if found.as_ref().is_some_and(|f| f.taken) {
            self.side.append(&self.taken_card(id, profile));
        }

        if self.controls.0.listening.borrow().as_deref() == Some(id) {
            let card = ui::hbox(10);
            card.add_css_class("p-card");
            let text = ui::paragraph(&format!("Presiona en {} el botón que quieres configurar…", profile.name), "p-name");
            text.set_hexpand(true);
            card.append(&text);
            let no = ui::text_button("Cancelar");
            self.click(&no, |me| {
                me.controls.listen(None);
                me.fill_side();
            });
            card.append(&no);
            self.side.append(&card);
        } else {
            let add = ui::text_button("Configurar un botón");
            add.add_css_class("p-btn-main");
            add.add_css_class("ctl-add");
            add.set_halign(gtk4::Align::Start);
            add.set_sensitive(found.as_ref().is_some_and(|f| !f.taken));
            add.set_tooltip_text(Some("Después presionas ese botón en el dispositivo"));
            let of = id.to_string();
            self.click(&add, move |me| {
                me.controls.listen(Some(of.clone()));
                me.fill_side();
            });
            self.side.append(&add);
        }

        self.side.append(&ui::section("Botones"));
        if profile.binds.is_empty() {
            self.side.append(&ui::empty("Ninguno todavía. Configura uno por uno, o empieza con uno de los acomodos de abajo."));
        }
        for bind in &profile.binds {
            let content = ui::hbox(12);
            let cap = ui::label(&bind.button.name(profile.vendor, written), "ctl-cap");
            cap.set_xalign(0.5);
            content.append(&cap);
            let does = ui::label(&self.describe(&bind.does), "p-name");
            does.set_hexpand(true);
            content.append(&does);
            let row = ui::row_button(&content);
            row.set_hexpand(true);
            row.set_tooltip_text(Some("Clic para cambiarlo"));
            let button = bind.button;
            self.click(&row, move |me| me.go(Page::Choose(button)));
            let line = ui::hbox(2);
            line.add_css_class("p-line");
            line.append(&row);
            let remove = ui::icon_button("user-trash-symbolic", "Quitar");
            remove.add_css_class("p-on-hover");
            let of = id.to_string();
            self.click(&remove, move |me| {
                me.controls.change(&of, |p| p.binds.retain(|b| b.button != button));
                me.fill();
            });
            line.append(&remove);
            self.side.append(&line);
            self.button_rows.borrow_mut().insert(button, row.upcast());
        }

        self.side.append(&ui::section("Acomodos listos"));
        let grid = tiles();
        for preset in Preset::for_kind(profile.kind) {
            let (name, detail) = preset.name();
            let of = id.to_string();
            grid.insert(&self.tile(name, detail, move |me| me.apply(&of, preset.binds())), -1);
        }
        if let Some(binds) = super::from_keyd(id) {
            let of = id.to_string();
            grid.insert(&self.tile("Lo que tenía en keyd", "Trae las teclas de /etc/keyd", move |me| me.apply(&of, binds.clone())), -1);
        }
        self.side.append(&grid);
        let hint = ui::paragraph("Se agregan a lo que ya tengas; solo cambian los botones que usan.", "p-empty");
        hint.set_max_width_chars(60);
        self.side.append(&hint);

        if !profile.binds.is_empty() {
            self.add_options(id, profile);
        }
    }

    fn add_options(self: &Rc<Self>, id: &str, profile: &Profile) {
        self.side.append(&ui::section("Cómo se siente"));
        let slider = |name: &str, value: u32, (least, most): (f64, f64), set: fn(&mut Profile, u32)| {
            let row = ui::hbox(10);
            row.add_css_class("p-block");
            let l = ui::label(name, "p-name");
            l.set_width_chars(20);
            row.append(&l);
            let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, least, most, 1.0);
            scale.add_css_class("p-slider");
            scale.set_hexpand(true);
            scale.set_draw_value(false);
            scale.set_value(value as f64);
            let (me, id) = (Rc::downgrade(self), id.to_string());
            scale.connect_value_changed(move |s| {
                if let Some(me) = me.upgrade() {
                    let value = s.value().round() as u32;
                    me.controls.change(&id, |p| set(p, value));
                }
            });
            row.append(&scale);
            self.side.append(&row);
        };
        slider("Velocidad del mouse", profile.speed, (200.0, 2500.0), |p, v| p.speed = v);
        slider("Velocidad de la rueda", profile.wheel, (3.0, 40.0), |p, v| p.wheel = v);

        let switch = |name: &str, detail: &str, value: bool, set: fn(&mut Profile, bool)| {
            let row = ui::row(None, name, detail);
            row.add_css_class("p-block");
            let sw = gtk4::Switch::new();
            sw.set_valign(gtk4::Align::Center);
            sw.set_active(value);
            let (me, id) = (Rc::downgrade(self), id.to_string());
            sw.connect_state_set(move |_, on| {
                if let Some(me) = me.upgrade() {
                    me.controls.change(&id, |p| set(p, on));
                }
                glib::Propagation::Proceed
            });
            row.append(&sw);
            self.side.append(&row);
        };
        if profile.kind != Kind::Pad {
            switch("Los demás botones siguen igual", "Apagado, no hacen nada", profile.others, |p, on| p.others = on);
        }
        switch("Normal en juegos y pantalla completa", "Vuelve a tus botones al salir", profile.yields, |p, on| p.yields = on);

        let clear = ui::text_button("Quitar todos los botones");
        clear.add_css_class("ctl-add");
        clear.set_halign(gtk4::Align::Start);
        let of = id.to_string();
        let sure = Cell::new(false);
        let me = Rc::downgrade(self);
        clear.connect_clicked(move |b| {
            if !sure.replace(true) {
                b.set_label("¿Quitar todos?");
                b.add_css_class("p-danger");
                return;
            }
            if let Some(me) = me.upgrade() {
                me.controls.forget(&of);
                if me.found(&of).is_none() {
                    me.chosen.replace(None);
                }
                me.fill();
            }
        });
        self.side.append(&clear);
    }

    fn taken_card(self: &Rc<Self>, id: &str, profile: &Profile) -> gtk4::Box {
        let card = ui::vbox(8);
        card.add_css_class("p-card");
        let keyd = devices::keyd_runs();
        let text = if keyd {
            "keyd, un programa aparte, se queda con las teclas de este dispositivo. miau-shell hace lo mismo sin él: al apagarlo se traen las que ya tenías. Te pedirá tu contraseña."
        } else {
            "Otro programa se queda con las teclas de este dispositivo (como input-remapper). Ciérralo para configurarlo aquí."
        };
        let text = ui::paragraph(text, "p-text");
        text.set_max_width_chars(60);
        card.append(&text);
        let trouble = self.trouble.borrow().clone();
        if !trouble.is_empty() {
            card.append(&ui::paragraph(&trouble, "p-name"));
        }
        if keyd {
            let b = ui::text_button("Apagar keyd y usarlo aquí");
            b.add_css_class("p-btn-main");
            b.set_halign(gtk4::Align::Start);
            let (of, empty) = (id.to_string(), profile.binds.is_empty());
            let me = Rc::downgrade(self);
            b.connect_clicked(move |b| {
                b.set_sensitive(false);
                let (me, of) = (me.clone(), of.clone());
                let stop = || {
                    let out = std::process::Command::new("systemctl").args(["disable", "--now", "keyd.service"]).output();
                    out.is_ok_and(|o| o.status.success())
                };
                ui::background(stop, move |stopped| {
                    let Some(me) = me.upgrade() else { return };
                    if !stopped {
                        me.trouble.replace("No se apagó. Puedes intentarlo otra vez.".into());
                        return me.fill_side();
                    }
                    me.trouble.replace(String::new());
                    match super::from_keyd(&of).filter(|_| empty) {
                        Some(binds) => me.apply(&of, binds),
                        None => me.fill(),
                    }
                });
            });
            card.append(&b);
        }
        card
    }

    fn apply(self: &Rc<Self>, id: &str, binds: Vec<(Button, Action)>) {
        self.controls.change(id, |p| {
            p.on |= p.binds.is_empty();
            for (button, does) in binds {
                p.put(button, does);
            }
        });
        self.fill();
        self.scroll.vadjustment().set_value(0.0);
    }

    /// From inside a signal of what is going to be thrown away.
    fn fill_later(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(me) = me.upgrade() {
                me.fill();
            }
        });
    }

    fn describe(&self, action: &Action) -> String {
        match action {
            Action::Move(way) => format!("Mover el mouse {}", way.name()),
            Action::Wheel(way) => format!("Rueda {}", way.name()),
            Action::Slow => "Mouse más lento al mantenerlo".into(),
            Action::Keys(keys) => {
                if let Some((name, _)) = COMBINATIONS.iter().find(|(_, k)| k == keys && k.len() > 1) {
                    return name.to_string();
                }
                keys.iter().map(|k| codes::key_name(*k, written)).collect::<Vec<_>>().join(" + ")
            }
            Action::Shell(panel) => PANELS.iter().find(|(p, _)| p == panel).map_or("Panel de miau-shell", |(_, name)| name).into(),
            Action::App(id) => match self.controls.0.state.borrow().app_by_id(id) {
                Some(app) => format!("Abrir {}", app.name),
                None => "Abrir una app que ya no está".into(),
            },
            Action::Rest => "Pausar o reanudar estos botones".into(),
            Action::Nothing => "Nada".into(),
        }
    }

    // --------------------------------------------------- what a button does

    fn assign(self: &Rc<Self>, id: &str, button: Button, does: Action) {
        self.controls.change(id, |p| {
            p.on |= p.binds.is_empty();
            p.put(button, does);
        });
        self.stop_capture();
        self.page.set(Page::Device);
        self.fill();
        self.scroll.vadjustment().set_value(0.0);
    }

    /// The name of the button, and the way back.
    fn title(self: &Rc<Self>, text: &str, detail: &str, back: Page) {
        let (head, _) = ui::header(text, detail);
        let b = ui::icon_button("go-previous-symbolic", "Volver");
        self.click(&b, move |me| me.go(back));
        head.prepend(&b);
        self.side.append(&head);
    }

    fn fill_choose(self: &Rc<Self>, id: &str, profile: &Profile, button: Button) {
        let now = profile.does(button);
        let detail = now.map_or("Elige una cosa".into(), |a| format!("Ahora: {}", self.describe(a)));
        self.title(&format!("¿Qué hace {}?", button.name(profile.vendor, written)), &detail, Page::Device);

        let group = |name: &str, list: Vec<(String, Action)>| {
            self.side.append(&ui::section(name));
            let grid = tiles();
            for (name, does) in list {
                let of = id.to_string();
                let active = now == Some(&does);
                let tile = self.tile(&name, "", move |me| me.assign(&of, button, does.clone()));
                if active {
                    tile.add_css_class("ctl-chosen");
                }
                grid.insert(&tile, -1);
            }
            self.side.append(&grid);
        };
        let mut mouse: Vec<(String, Action)> = CLICKS.iter().map(|(n, c)| (n.to_string(), Action::Keys(vec![*c]))).collect();
        mouse.push(("Más lento al mantenerlo".into(), Action::Slow));
        mouse.extend(WAYS.map(|w| (format!("Mover {}", w.name()), Action::Move(w))));
        mouse.extend(WAYS.map(|w| (format!("Rueda {}", w.name()), Action::Wheel(w))));
        group("Mouse", mouse);

        self.side.append(&ui::section("Teclas"));
        let capture = ui::hbox(10);
        capture.add_css_class("p-card");
        if self.capturing.get() == Some(button) {
            let text = ui::paragraph("Presiona la tecla o la combinación en cualquier teclado…", "p-name");
            text.set_hexpand(true);
            capture.append(&text);
            let no = ui::text_button("Cancelar");
            self.click(&no, |me| {
                me.stop_capture();
                me.fill_side();
            });
            capture.append(&no);
        } else {
            let text = ui::paragraph("Cualquier tecla o combinación, como Ctrl + Mayús + T", "p-text");
            text.set_hexpand(true);
            capture.append(&text);
            let yes = ui::text_button("Presionarla");
            self.click(&yes, move |me| {
                me.capturing.set(Some(button));
                if let Some(top) = me.win.surface().and_downcast::<gdk::Toplevel>() {
                    // Also the ones that the desktop would keep
                    top.inhibit_system_shortcuts(None::<&gdk::Event>);
                }
                me.fill_side();
            });
            capture.append(&yes);
        }
        self.side.append(&capture);
        let grid = tiles();
        for (name, keys) in COMBINATIONS {
            let (of, does) = (id.to_string(), Action::Keys(keys.to_vec()));
            let active = now == Some(&does);
            let tile = self.tile(name, "", move |me| me.assign(&of, button, does.clone()));
            if active {
                tile.add_css_class("ctl-chosen");
            }
            grid.insert(&tile, -1);
        }
        self.side.append(&grid);

        group("Música, volumen y brillo", MEDIA.iter().map(|(n, c)| (n.to_string(), Action::Keys(vec![*c]))).collect());

        self.side.append(&ui::section("Abrir"));
        let app = ui::row_button(&ui::row(Some(&ui::icon("view-app-grid-symbolic", 18)), "Una app…", "O una página de los ajustes del sistema"));
        self.click(&app, move |me| me.go(Page::Apps(button)));
        self.side.append(&app);
        group("De miau-shell", PANELS.iter().map(|(p, n)| (n.to_string(), Action::Shell(p.to_string()))).collect());
        group("Otras", vec![("Pausar o reanudar".into(), Action::Rest), ("Nada".into(), Action::Nothing)]);
        let hint = ui::paragraph("«Pausar o reanudar» devuelve el dispositivo a lo normal hasta que lo presiones otra vez: sirve si también escribes o juegas con él.", "p-empty");
        hint.set_max_width_chars(60);
        self.side.append(&hint);
    }

    fn tile(self: &Rc<Self>, name: &str, detail: &str, run: impl Fn(&Rc<Self>) + 'static) -> gtk4::Button {
        let text = ui::vbox(0);
        text.set_valign(gtk4::Align::Center);
        text.append(&ui::label(name, "p-name"));
        if !detail.is_empty() {
            text.append(&ui::label(detail, "p-detail"));
        }
        let b = ui::row_button(&text);
        b.add_css_class("ctl-tile");
        self.click(&b, run);
        b
    }

    fn stop_capture(&self) {
        if self.capturing.take().is_some() {
            if let Some(top) = self.win.surface().and_downcast::<gdk::Toplevel>() {
                top.restore_system_shortcuts();
            }
        }
    }

    fn key(self: &Rc<Self>, code: u32, held: gdk::ModifierType, down: bool) -> glib::Propagation {
        let Some(button) = self.capturing.get() else {
            return glib::Propagation::Proceed;
        };
        let code = code.saturating_sub(8) as u16;
        // A modifier alone is known when it goes up
        if codes::is_modifier(code) == down || !codes::is_key(code) {
            return glib::Propagation::Stop;
        }
        let mut keys = Vec::new();
        if down {
            use gdk::ModifierType as M;
            for (mask, key) in [(M::CONTROL_MASK, CTRL), (M::ALT_MASK, ALT), (M::SHIFT_MASK, SHIFT), (M::SUPER_MASK, META)] {
                if held.contains(mask) {
                    keys.push(key);
                }
            }
        }
        keys.push(code);
        let id = self.chosen.borrow().clone();
        if let Some(id) = id {
            self.assign(&id, button, Action::Keys(keys));
        }
        glib::Propagation::Stop
    }

    fn fill_apps(self: &Rc<Self>, id: &str, button: Button) {
        self.title("¿Qué app abre?", "", Page::Choose(button));
        let search = gtk4::SearchEntry::new();
        search.add_css_class("p-search");
        search.set_placeholder_text(Some("Buscar aplicaciones y ajustes"));
        self.side.append(&search);
        let list = ui::vbox(0);
        self.side.append(&list);
        let show = {
            let (me, list, id) = (Rc::downgrade(self), list.downgrade(), id.to_string());
            move |query: &str| {
                let (Some(me), Some(list)) = (me.upgrade(), list.upgrade()) else { return };
                ui::clear(&list);
                let st = me.controls.0.state.borrow();
                let mut found = crate::app_search::search(&st.apps, query);
                found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
                for app in found.into_iter().map(|(_, i)| &st.apps[i]).take(40) {
                    let icon = crate::state::make_app_icon(&app.icon, 24);
                    let b = ui::row_button(&ui::row(Some(&icon), &app.name, ""));
                    let (id, app) = (id.clone(), app.id.clone());
                    me.click(&b, move |me| me.assign(&id, button, Action::App(app.clone())));
                    list.append(&b);
                }
                if list.first_child().is_none() {
                    list.append(&ui::empty("No hay ninguna que se llame así."));
                }
            }
        };
        show("");
        search.connect_search_changed(move |s| show(&s.text()));
        search.grab_focus();
    }
}

fn tiles() -> gtk4::FlowBox {
    let grid = gtk4::FlowBox::new();
    grid.set_selection_mode(gtk4::SelectionMode::None);
    grid.set_homogeneous(true);
    grid.set_min_children_per_line(2);
    grid.set_max_children_per_line(3);
    grid.set_column_spacing(4);
    grid.set_row_spacing(4);
    grid.add_css_class("ctl-tiles");
    grid
}
