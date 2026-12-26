//! The panel of the clock: alarms, the time in other places, timers and a stopwatch.

use super::{sound, times, Alarm, Clock, Timer};
use crate::ui;
use chrono::Local;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const LIST: i32 = 360;
const DAYS: [&str; 7] = ["L", "M", "X", "J", "V", "S", "D"];
const PRESETS: [(i64, &str); 6] = [(60, "1 min"), (180, "3 min"), (300, "5 min"), (600, "10 min"), (900, "15 min"), (1800, "30 min")];

/// How the names of the places are said here. The others are said as the system calls them.
const NAMES: [(&str, &str); 34] = [
    ("Mexico_City", "Ciudad de México"), ("New_York", "Nueva York"), ("Los_Angeles", "Los Ángeles"), ("Bogota", "Bogotá"), ("Sao_Paulo", "São Paulo"),
    ("Havana", "La Habana"), ("Panama", "Panamá"), ("Asuncion", "Asunción"), ("London", "Londres"), ("Paris", "París"), ("Berlin", "Berlín"),
    ("Rome", "Roma"), ("Lisbon", "Lisboa"), ("Moscow", "Moscú"), ("Athens", "Atenas"), ("Brussels", "Bruselas"), ("Vienna", "Viena"), ("Zurich", "Zúrich"),
    ("Stockholm", "Estocolmo"), ("Copenhagen", "Copenhague"), ("Warsaw", "Varsovia"), ("Prague", "Praga"), ("Istanbul", "Estambul"), ("Cairo", "El Cairo"),
    ("Tokyo", "Tokio"), ("Seoul", "Seúl"), ("Shanghai", "Shanghái"), ("Singapore", "Singapur"), ("Sydney", "Sídney"), ("Cancun", "Cancún"),
    ("Merida", "Mérida"), ("Mazatlan", "Mazatlán"), ("Ciudad_Juarez", "Ciudad Juárez"), ("Canary", "Islas Canarias"),
];

fn city(zone: &str) -> String {
    let last = zone.rsplit('/').next().unwrap_or(zone);
    NAMES.iter().find(|(n, _)| *n == last).map_or_else(|| last.replace('_', " "), |(_, name)| name.to_string())
}

/// All the places the system knows.
fn zones() -> Vec<String> {
    let text = ["/usr/share/zoneinfo/tzdata.zi", "/usr/share/zoneinfo/zone.tab"].map(|f| std::fs::read_to_string(f).unwrap_or_default());
    let mut all: Vec<String> = text[1].lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split('\t').nth(2)).map(String::from).collect();
    if all.is_empty() {
        all = text[0].lines().filter_map(|l| l.strip_prefix("Z ")?.split(' ').next()).filter(|z| z.contains('/')).map(String::from).collect();
    }
    all.sort_by_key(|z| city(z));
    all
}

fn plain(text: &str) -> String {
    text.to_lowercase().chars().map(|c| match c { 'á' | 'ã' => 'a', 'é' => 'e', 'í' => 'i', 'ó' => 'o', 'ú' | 'ü' => 'u', c => c }).collect()
}

/// What the panel needs from whoever shows it.
#[derive(Clone)]
pub struct Host {
    /// The content has another size.
    pub refit: Rc<dyn Fn()>,
    /// Something of its own is going to open over it.
    pub hold: Rc<dyn Fn()>,
}

struct Panel {
    clock: Clock,
    host: Host,
    content: gtk4::Box,
    /// The alarm that is being written.
    writing: RefCell<Option<Alarm>>,
}

pub fn build(body: &gtk4::Box, clock: &Clock, host: Host) {
    let (head, detail) = ui::header("Reloj", "");
    body.append(&head);
    let content = ui::vbox(0);
    let me = Rc::new(Panel { clock: clock.clone(), host, content: content.clone(), writing: RefCell::default() });
    let tabs = {
        let me = me.clone();
        ui::choices(&[("", "Alarmas"), ("", "Mundial"), ("", "Temporizador"), ("", "Cronómetro")], clock.0.tab.get(), move |n| {
            me.clock.0.tab.set(n);
            me.clock.try_sound(None);
            *me.writing.borrow_mut() = None;
            me.show();
        })
    };
    tabs.add_css_class("p-tabs");
    body.append(&tabs);
    body.append(&content);
    me.fill();
    // What is written above changes with the time
    let say = {
        let (clock, detail) = (clock.clone(), detail.downgrade());
        move || {
            let Some(detail) = detail.upgrade() else { return false };
            let next = clock.next_alarm().map(|(at, a)| format!("Próxima alarma: {} · {}", a.time(), times::until(at, Local::now())));
            detail.set_text(next.as_deref().unwrap_or("Sin alarmas puestas"));
            detail.set_visible(true);
            true
        }
    };
    say();
    glib::timeout_add_local(Duration::from_secs(1), move || if say() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break });
}

/// Runs every time that something is drawn, for as long as `w` exists.
fn every_moment(w: &impl IsA<gtk4::Widget>, ms: u64, run: impl Fn() + 'static) {
    run();
    let w = w.downgrade();
    glib::timeout_add_local(Duration::from_millis(ms), move || match w.upgrade() {
        // It is thrown away with the panel
        Some(w) if w.root().is_some() => {
            run();
            glib::ControlFlow::Continue
        }
        _ => glib::ControlFlow::Break,
    });
}

/// A number that goes round, with its arrows above and below.
fn wheel(now: u32, count: u32) -> (gtk4::Box, Rc<Cell<u32>>) {
    let column = ui::vbox(0);
    column.add_css_class("clock-wheel");
    let value = Rc::new(Cell::new(now));
    let shown = gtk4::Label::new(Some(&format!("{now:02}")));
    shown.add_css_class("clock-number");
    let turn = {
        let (value, shown) = (value.clone(), shown.clone());
        Rc::new(move |by: i32| {
            value.set((value.get() as i32 + by).rem_euclid(count as i32) as u32);
            shown.set_text(&format!("{:02}", value.get()));
        })
    };
    let arrow = |icon: &str, tip: &str, by: i32| {
        let b = ui::icon_button(icon, tip);
        let hold = gtk4::EventControllerLegacy::new();
        let (turn, pressed) = (turn.clone(), Rc::new(Cell::new(0u32)));
        // Holding it goes fast
        {
            let turn = turn.clone();
            hold.connect_event(move |_, e| {
                match e.event_type() {
                    gtk4::gdk::EventType::ButtonPress => {
                        let turn_id = pressed.get().wrapping_add(1);
                        pressed.set(turn_id);
                        let (pressed, turn) = (pressed.clone(), turn.clone());
                        glib::timeout_add_local_once(Duration::from_millis(350), move || {
                            glib::timeout_add_local(Duration::from_millis(70), move || {
                                if pressed.get() != turn_id {
                                    return glib::ControlFlow::Break;
                                }
                                turn(by);
                                glib::ControlFlow::Continue
                            });
                        });
                    }
                    gtk4::gdk::EventType::ButtonRelease | gtk4::gdk::EventType::LeaveNotify => pressed.set(pressed.get().wrapping_add(1)),
                    _ => {}
                }
                glib::Propagation::Proceed
            });
        }
        b.add_controller(hold);
        b.connect_clicked(move |_| turn(by));
        b
    };
    column.append(&arrow("pan-up-symbolic", "Más", 1));
    column.append(&shown);
    column.append(&arrow("pan-down-symbolic", "Menos", -1));
    let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL | gtk4::EventControllerScrollFlags::DISCRETE);
    scroll.connect_scroll(move |_, _, dy| {
        turn(if dy > 0.0 { -1 } else { 1 });
        glib::Propagation::Stop
    });
    column.add_controller(scroll);
    (column, value)
}

fn colon() -> gtk4::Label {
    ui::label(":", "clock-number")
}

impl Panel {
    fn show(self: &Rc<Self>) {
        self.fill();
        (self.host.refit)();
    }

    fn fill(self: &Rc<Self>) {
        ui::clear(&self.content);
        match self.clock.0.tab.get() {
            0 if self.writing.borrow().is_some() => self.write_alarm(),
            0 => self.alarms(),
            1 => self.world(),
            2 => self.timers(),
            _ => self.stopwatch(),
        }
    }

    // ------------------------------------------------------------------ alarms

    fn alarms(self: &Rc<Self>) {
        let list = ui::vbox(0);
        let all = self.clock.alarms();
        if all.is_empty() {
            list.append(&ui::empty("Pon una para despertarte o para acordarte de algo."));
        }
        for a in all {
            let line = ui::hbox(10);
            line.add_css_class("p-block");
            let words = ui::vbox(0);
            words.set_hexpand(true);
            let time = ui::label(&a.time(), "clock-alarm");
            let about = if a.label.is_empty() { a.repeats() } else { format!("{} · {}", a.repeats(), a.label) };
            words.append(&time);
            words.append(&ui::label(&about, "p-detail"));
            let face = ui::row_button(&words);
            face.set_hexpand(true);
            face.set_tooltip_text(Some("Cambiar esta alarma"));
            {
                let (me, a) = (self.clone(), a.clone());
                face.connect_clicked(move |_| {
                    *me.writing.borrow_mut() = Some(a.clone());
                    me.later();
                });
            }
            line.append(&face);
            let on = gtk4::Switch::new();
            on.set_active(a.on);
            on.set_valign(gtk4::Align::Center);
            if !a.on {
                words.set_opacity(0.55);
            }
            let me = self.clone();
            on.connect_state_set(move |_, on| {
                me.clock.switch_alarm(a.id, on);
                words.set_opacity(if on { 1.0 } else { 0.55 });
                glib::Propagation::Proceed
            });
            line.append(&on);
            list.append(&line);
        }
        self.content.append(&ui::scroll(&list, LIST - 90));

        let new = ui::text_button("Nueva alarma");
        new.add_css_class("p-btn-main");
        {
            let me = self.clone();
            new.connect_clicked(move |_| {
                // The next whole hour is a good place to start from
                let hour = (chrono::Timelike::hour(&Local::now()) + 1) % 24;
                *me.writing.borrow_mut() = Some(Alarm { hour, ..Default::default() });
                me.later();
            });
        }
        new.add_css_class("clock-buttons");
        self.content.append(&new);

        self.content.append(&ui::section("Cómo suenan"));
        let (volume, everywhere, gently) = self.clock.sound();
        let now = Rc::new(Cell::new((volume, everywhere, gently)));
        {
            let (clock, now) = (self.clock.clone(), now.clone());
            let (row, _) = ui::slider(volume, (30.0, 100.0), move |v| {
                now.set((v, now.get().1, now.get().2));
                clock.set_sound(now.get());
            });
            row.prepend(&ui::icon("audio-volume-high-symbolic", 18));
            self.content.append(&row);
        }
        for (n, name, detail, on) in [(0, "Por todas las salidas", "Audífonos, bocinas y tele a la vez", everywhere), (1, "Subir poco a poco", "Empieza bajito", gently)] {
            let row = ui::row(None, name, detail);
            row.add_css_class("p-block");
            let sw = gtk4::Switch::new();
            sw.set_active(on);
            sw.set_valign(gtk4::Align::Center);
            let (clock, now) = (self.clock.clone(), now.clone());
            sw.connect_state_set(move |_, on| {
                let (v, e, g) = now.get();
                now.set(if n == 0 { (v, on, g) } else { (v, e, on) });
                clock.set_sound(now.get());
                glib::Propagation::Proceed
            });
            row.append(&sw);
            self.content.append(&row);
        }
    }

    /// Once the click is over: what is drawn again has the button that was clicked.
    fn later(self: &Rc<Self>) {
        let me = self.clone();
        glib::idle_add_local_once(move || me.show());
    }

    fn write_alarm(self: &Rc<Self>) {
        let Some(alarm) = self.writing.borrow().clone() else { return };
        let time = ui::hbox(6);
        time.set_halign(gtk4::Align::Center);
        let ((hours, hour), (minutes, minute)) = (wheel(alarm.hour, 24), wheel(alarm.minute, 60));
        time.append(&hours);
        time.append(&colon());
        time.append(&minutes);
        self.content.append(&time);

        let days = ui::hbox(4);
        days.set_homogeneous(true);
        days.add_css_class("clock-days");
        let toggles: Vec<gtk4::ToggleButton> = DAYS
            .iter()
            .zip(alarm.days)
            .map(|(name, on)| {
                let b = gtk4::ToggleButton::with_label(name);
                b.add_css_class("p-btn");
                b.set_active(on);
                days.append(&b);
                b
            })
            .collect();
        self.content.append(&days);
        let note = ui::label("Sin días elegidos suena una sola vez", "clock-note");
        note.set_halign(gtk4::Align::Center);
        self.content.append(&note);

        let label = gtk4::Entry::new();
        label.add_css_class("p-entry");
        label.set_placeholder_text(Some("Nombre (opcional)"));
        label.set_text(&alarm.label);
        self.content.append(&label);

        let sounds = sound::all();
        let line = ui::hbox(8);
        line.add_css_class("p-block");
        let names: Vec<&str> = sounds.iter().map(|s| s.0.as_str()).collect();
        let pick = gtk4::DropDown::from_strings(&names);
        pick.add_css_class("p-dropdown");
        pick.set_hexpand(true);
        pick.set_selected(sounds.iter().position(|s| s.1.to_string_lossy() == alarm.sound).unwrap_or(0) as u32);
        let chosen = {
            let (sounds, pick) = (sounds.clone(), pick.clone());
            move || sounds.get(pick.selected() as usize).map(|s| s.1.to_string_lossy().into_owned()).unwrap_or_default()
        };
        {
            let me = self.clone();
            pick.connect_selected_notify(move |_| (me.host.hold)());
        }
        line.append(&ui::icon("audio-speakers-symbolic", 18));
        line.append(&pick);
        let hear = ui::icon_button("media-playback-start-symbolic", "Escucharlo 5 segundos");
        {
            let (me, chosen) = (self.clone(), chosen.clone());
            hear.connect_clicked(move |_| me.clock.try_sound(Some(&chosen())));
        }
        line.append(&hear);
        self.content.append(&line);

        self.content.append(&ui::section("Posponer"));
        const SNOOZE: [(u32, &str); 5] = [(0, "No"), (5, "5 min"), (10, "10 min"), (15, "15 min"), (30, "30 min")];
        let snooze = Rc::new(Cell::new(alarm.snooze));
        let options: Vec<(&str, &str)> = SNOOZE.iter().map(|s| ("", s.1)).collect();
        let now = SNOOZE.iter().position(|s| s.0 == alarm.snooze).unwrap_or(1);
        {
            let snooze = snooze.clone();
            self.content.append(&ui::choices(&options, now, move |n| snooze.set(SNOOZE[n].0)));
        }

        let buttons = ui::hbox(8);
        buttons.add_css_class("clock-buttons");
        buttons.set_homogeneous(true);
        let leave = {
            let me = self.clone();
            Rc::new(move || {
                me.clock.try_sound(None);
                *me.writing.borrow_mut() = None;
                me.later();
            })
        };
        let cancel = ui::text_button("Cancelar");
        {
            let leave = leave.clone();
            cancel.connect_clicked(move |_| leave());
        }
        buttons.append(&cancel);
        if alarm.id != 0 {
            let remove = ui::text_button("Borrar");
            remove.add_css_class("p-danger");
            let (me, leave) = (self.clone(), leave.clone());
            remove.connect_clicked(move |_| {
                me.clock.remove_alarm(alarm.id);
                leave();
            });
            buttons.append(&remove);
        }
        let save = ui::text_button("Guardar");
        save.add_css_class("p-btn-main");
        let me = self.clone();
        let run = Rc::new({
            let label = label.clone();
            move || {
                let mut days = [false; 7];
                days.iter_mut().zip(&toggles).for_each(|(d, b)| *d = b.is_active());
                me.clock.put_alarm(Alarm {
                    id: alarm.id,
                    hour: hour.get(),
                    minute: minute.get(),
                    days,
                    label: label.text().trim().to_string(),
                    sound: chosen(),
                    snooze: snooze.get(),
                    ..Default::default()
                });
                leave();
            }
        });
        {
            let run = run.clone();
            label.connect_activate(move |_| run());
        }
        save.connect_clicked(move |_| run());
        buttons.append(&save);
        self.content.append(&buttons);
    }

    // ------------------------------------------------------------ other places

    fn world(self: &Rc<Self>) {
        let here = ui::label("", "clock-big");
        here.set_halign(gtk4::Align::Center);
        {
            let l = here.downgrade();
            every_moment(&here, 500, move || {
                if let Some(l) = l.upgrade() {
                    l.set_text(&Local::now().format("%-H:%M:%S").to_string());
                }
            });
        }
        self.content.append(&here);
        let list = ui::vbox(0);
        let cities = self.clock.cities();
        for zone in &cities {
            let row = ui::row(None, &city(zone), "");
            row.add_css_class("p-block");
            let (time, apart) = (ui::label("", "clock-alarm"), ui::label("", "p-detail"));
            let words = ui::vbox(0);
            words.append(&time);
            words.append(&apart);
            time.set_halign(gtk4::Align::End);
            apart.set_halign(gtk4::Align::End);
            row.append(&words);
            let (z, t, d) = (zone.clone(), time.downgrade(), apart.downgrade());
            every_moment(&time, 1000, move || {
                if let (Some((now, far)), Some(t), Some(d)) = (times::there(&z), t.upgrade(), d.upgrade()) {
                    t.set_text(&now);
                    d.set_text(&far);
                }
            });
            let gone = ui::icon_button("edit-delete-symbolic", "Quitar");
            let (me, zone) = (self.clone(), zone.clone());
            gone.connect_clicked(move |_| {
                me.clock.change_cities(|c| c.retain(|z| *z != zone));
                me.later();
            });
            row.append(&gone);
            list.append(&row);
        }
        if cities.is_empty() {
            list.append(&ui::empty("Busca una ciudad para ver su hora aquí."));
        }
        self.content.append(&ui::scroll(&list, LIST - 80));

        let search = gtk4::Entry::new();
        search.add_css_class("p-entry");
        search.set_placeholder_text(Some("Agregar ciudad: Tokio, Madrid…"));
        self.content.append(&search);
        let found = ui::vbox(0);
        self.content.append(&found);
        let (me, zones) = (self.clone(), zones());
        search.connect_changed(move |s| {
            ui::clear(&found);
            let words = plain(s.text().trim());
            let there = me.clock.cities();
            let matches = zones.iter().filter(|z| !words.is_empty() && !there.contains(z) && (plain(&city(z)).contains(&words) || plain(z).replace('_', " ").contains(&words)));
            for zone in matches.take(5) {
                let region = zone.split('/').next().unwrap_or_default();
                let b = ui::row_button(&ui::row(None, &city(zone), &times::there(zone).map(|t| format!("{} · {region}", t.0)).unwrap_or_default()));
                let (me, zone) = (me.clone(), zone.clone());
                b.connect_clicked(move |_| {
                    me.clock.change_cities(|c| c.push(zone.clone()));
                    me.later();
                });
                found.append(&b);
            }
            (me.host.refit)();
        });
    }

    // ------------------------------------------------------------------ timers

    fn timers(self: &Rc<Self>) {
        let list = ui::vbox(0);
        for t in self.clock.timers() {
            list.append(&self.timer(&t));
        }
        if list.first_child().is_some() {
            self.content.append(&ui::scroll(&list, LIST - 140));
        }
        let time = ui::hbox(6);
        time.set_halign(gtk4::Align::Center);
        let ((a, hours), (b, minutes), (c, seconds)) = (wheel(0, 24), wheel(5, 60), wheel(0, 60));
        for w in [a.upcast_ref::<gtk4::Widget>(), colon().upcast_ref(), b.upcast_ref(), colon().upcast_ref(), c.upcast_ref()] {
            time.append(w);
        }
        self.content.append(&time);
        let start = ui::text_button("Empezar");
        start.add_css_class("p-btn-main");
        {
            let me = self.clone();
            start.connect_clicked(move |_| {
                let all = hours.get() as i64 * 3600 + minutes.get() as i64 * 60 + seconds.get() as i64;
                if all > 0 {
                    me.clock.add_timer(all, "");
                    me.later();
                }
            });
        }
        start.add_css_class("clock-buttons");
        self.content.append(&start);
        let grid = gtk4::Grid::new();
        grid.set_column_homogeneous(true);
        grid.set_column_spacing(6);
        grid.set_row_spacing(6);
        grid.add_css_class("clock-buttons");
        for (n, (length, name)) in PRESETS.iter().enumerate() {
            let b = ui::text_button(name);
            let me = self.clone();
            b.connect_clicked(move |_| {
                me.clock.add_timer(*length, "");
                me.later();
            });
            grid.attach(&b, n as i32 % 3, n as i32 / 3, 1, 1);
        }
        self.content.append(&grid);
    }

    fn timer(self: &Rc<Self>, t: &Timer) -> gtk4::Box {
        let block = ui::vbox(4);
        block.add_css_class("p-block");
        let row = ui::hbox(4);
        let left = ui::label("", "clock-alarm");
        left.set_hexpand(true);
        row.append(&left);
        let bar = gtk4::ProgressBar::new();
        bar.add_css_class("p-battery");
        let id = t.id;
        {
            let (clock, l, b) = (self.clock.clone(), left.downgrade(), bar.downgrade());
            every_moment(&left, 200, move || {
                let (Some(l), Some(b)) = (l.upgrade(), b.upgrade()) else { return };
                if let Some(t) = clock.timers().into_iter().find(|t| t.id == id) {
                    l.set_text(&times::long((t.left() + 999) / 1000));
                    b.set_fraction(t.left() as f64 / t.total.max(1) as f64);
                }
            });
        }
        let button = |icon: &str, tip: &str, run: Box<dyn Fn(&Clock)>| {
            let b = ui::icon_button(icon, tip);
            let me = self.clone();
            b.connect_clicked(move |_| {
                run(&me.clock);
                me.later();
            });
            row.append(&b);
        };
        button("list-add-symbolic", "Un minuto más", Box::new(move |c| {
            c.change_timer(id, |t| {
                t.total += 60_000;
                match &mut t.ends {
                    Some(at) => *at += 60_000,
                    None => t.left += 60_000,
                }
            });
        }));
        if t.ends.is_some() {
            button("media-playback-pause-symbolic", "Pausar", Box::new(move |c| c.change_timer(id, |t| (t.left, t.ends) = (t.left(), None))));
        } else {
            button("media-playback-start-symbolic", "Seguir", Box::new(move |c| c.change_timer(id, |t| t.ends = Some(super::now_ms() + t.left))));
        }
        button("edit-delete-symbolic", "Quitar", Box::new(move |c| c.remove_timer(id)));
        block.append(&row);
        block.append(&bar);
        block
    }

    // --------------------------------------------------------------- stopwatch

    fn stopwatch(self: &Rc<Self>) {
        let now = self.clock.stopwatch();
        let time = ui::label("", "clock-big");
        time.set_halign(gtk4::Align::Center);
        {
            let (clock, l) = (self.clock.clone(), time.downgrade());
            let say = move || {
                if let Some(l) = l.upgrade() {
                    l.set_text(&times::exact(clock.stopwatch().time()));
                }
            };
            say();
            if now.since.is_some() {
                every_moment(&time, 40, say);
            }
        }
        self.content.append(&time);
        let buttons = ui::hbox(8);
        buttons.set_homogeneous(true);
        buttons.add_css_class("clock-buttons");
        let button = |name: &str, main: bool, run: fn(&mut super::Stopwatch)| {
            let b = ui::text_button(name);
            if main {
                b.add_css_class("p-btn-main");
            }
            let me = self.clone();
            b.connect_clicked(move |_| {
                me.clock.change_stopwatch(run);
                me.later();
            });
            buttons.append(&b);
        };
        if now.since.is_some() {
            button("Vuelta", false, |s| s.laps.push(s.time()));
            button("Pausar", true, |s| (s.before, s.since) = (s.time(), None));
        } else {
            if now.before > 0 {
                button("Reiniciar", false, |s| *s = Default::default());
            }
            button(if now.before > 0 { "Seguir" } else { "Empezar" }, true, |s| s.since = Some(super::now_ms()));
        }
        self.content.append(&buttons);
        let list = ui::vbox(0);
        for (n, at) in now.laps.iter().enumerate().rev() {
            let own = at - if n > 0 { now.laps[n - 1] } else { 0 };
            let row = ui::row(None, &format!("Vuelta {}", n + 1), &format!("En total {}", times::exact(*at)));
            row.add_css_class("p-block");
            row.append(&ui::label(&times::exact(own), "clock-alarm"));
            list.append(&row);
        }
        if !now.laps.is_empty() {
            self.content.append(&ui::scroll(&list, LIST - 140));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_found_as_they_are_written() {
        assert_eq!((city("Asia/Tokyo"), city("America/Argentina/Buenos_Aires")), ("Tokio".into(), "Buenos Aires".into()));
        assert_eq!(plain("São Paulo Ciudad de México"), "sao paulo ciudad de mexico");
    }
}
