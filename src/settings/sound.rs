//! "Sonido": the devices, what each program sounds through, and the mixer.

use super::rows::{Group, Sheet};
use super::{Page, Settings};
use crate::audio_home::{self, Program, Side};
use crate::mixer::{self, Bus};
use crate::sys_control::{self, AudioDevice, AudioSnapshot};
use crate::ui;
use gtk4::prelude::*;
use std::rc::Rc;

pub fn fill(sheet: &Sheet) {
    let ui = &sheet.ui;
    if !sheet.searching() {
        ui.read_sound();
    }
    let Some(now) = ui.sound.borrow().clone() else {
        sheet.note("Un momento…");
        return;
    };
    let real = |all: &[AudioDevice]| all.iter().filter(|d| !mixer::is_ours(&d.name)).cloned().collect::<Vec<_>>();
    let (sinks, sources) = (real(&now.sinks), real(&now.sources));

    let g = sheet.group("Salidas");
    for d in &sinks {
        device(ui, &g, d, Side::Out);
    }
    playing(sheet, &now, &sinks);
    channels(sheet, &sinks);
    let g = sheet.group("Micrófonos");
    for d in &sources {
        device(ui, &g, d, Side::In);
    }
    listening(sheet, &sources);
    combined(sheet, &sinks, &sources);
}

impl Settings {
    /// Asks how the sound is, and shows it if it is another way.
    pub(super) fn read_sound(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        ui::background(sys_control::fetch_audio_snapshot, move |new| {
            let Some(me) = me.upgrade() else { return };
            // Volumes are not enough to write everything again: the user may be moving one of them
            let same = me.sound.borrow().as_ref().is_some_and(|old| face(old) == face(&new));
            me.sound.replace(Some(Rc::new(new)));
            if !same && matches!(me.page.get(), Page::Sound | Page::Capture) {
                me.fill();
            }
        });
    }

    /// A device or a program has appeared or gone.
    pub fn sound_changed(self: &Rc<Self>) {
        if self.page.get() == Page::Sound {
            self.refill();
        }
    }
}

/// What the rows depend on.
fn face(s: &AudioSnapshot) -> impl PartialEq {
    let names = |all: &[AudioDevice]| all.iter().map(|d| (d.name.clone(), d.description.clone(), d.is_default)).collect::<Vec<_>>();
    let streams = s.app_streams.iter().map(|a| (a.index, a.key.clone())).collect::<Vec<_>>();
    (names(&s.sinks), names(&s.sources), streams)
}

/// Volume, wide enough to be precise.
fn fader(value: u32, muted: bool, microphone: bool, on_volume: impl Fn(u32) + 'static, on_mute: impl Fn() + 'static) -> gtk4::Box {
    let v = ui::volume(value, muted, microphone, on_volume, on_mute);
    v.set_size_request(270, -1);
    // Always the same, whatever the name beside it
    v.set_hexpand(false);
    v.add_css_class("set-fader");
    v
}

fn device(ui: &Rc<Settings>, g: &Group, d: &AudioDevice, side: Side) {
    let microphone = side == Side::In;
    let control = ui::hbox(10);
    let (a, b) = (d.name.clone(), d.name.clone());
    control.append(&if microphone {
        fader(d.volume_pct, d.muted, true, move |v| sys_control::set_source_volume(&a, v), move || sys_control::toggle_source_mute(&b))
    } else {
        fader(d.volume_pct, d.muted, false, move |v| sys_control::set_sink_volume(&a, v), move || sys_control::toggle_sink_mute(&b))
    });
    let main = ui::text_button(if d.is_default { "En uso" } else { "Usar" });
    main.set_size_request(74, -1);
    if d.is_default {
        main.add_css_class("p-btn-main");
    }
    let name = d.name.clone();
    ui.when_clicked(&main, move |me| {
        audio_home::choose_main(side, &name);
        me.read_sound_soon();
    });
    control.append(&main);
    let port = d.port_desc.as_deref().filter(|p| !d.description.contains(p)).unwrap_or("");
    g.row(&d.description, port, &control);
}

/// Where a program may go: the main one, the devices, the ones of the mixer and, at the end, a new one.
struct Places {
    devices: Vec<Option<String>>,
    names: Vec<String>,
}

impl Places {
    fn new(side: Side, real: &[AudioDevice], want: Option<&str>) -> Self {
        let main = if side == Side::Out { "La que está en uso" } else { "El que está en uso" };
        let mut p = Self { devices: vec![None], names: vec![main.into()] };
        for b in mixer::buses(side) {
            p.devices.push(Some(b.node()));
            p.names.push(b.name);
        }
        for d in real {
            p.devices.push(Some(d.name.clone()));
            p.names.push(d.description.clone());
        }
        if let Some(w) = want.filter(|w| !p.devices.iter().any(|d| d.as_deref() == Some(w))) {
            p.devices.push(Some(w.into()));
            p.names.push(format!("{} (desconectada)", audio_home::view(side).label(w)));
        }
        p.names.push(if side == Side::Out { "Varias salidas…" } else { "Varios micrófonos…" }.into());
        p
    }

    /// The list for one program. The last option makes a channel for it.
    fn picker(self, ui: &Rc<Settings>, side: Side, program: &str, key: String, want: Option<&str>, start: Vec<String>) -> gtk4::DropDown {
        let names: Vec<&str> = self.names.iter().map(String::as_str).collect();
        let list = super::rows::short_list(&names);
        list.set_selected(self.devices.iter().position(|d| d.as_deref() == want).unwrap_or(0) as u32);
        let (me, program) = (Rc::downgrade(ui), program.to_string());
        list.connect_selected_notify(move |list| {
            let Some(me) = me.upgrade() else { return };
            let device = match self.devices.get(list.selected() as usize) {
                Some(d) => d.clone(),
                None => Some(mixer::add(side, &program, &start)),
            };
            audio_home::choose_program(side, &key, device);
            me.refill();
        });
        list
    }
}

fn main_of(all: &[AudioDevice]) -> Vec<String> {
    all.iter().filter(|d| d.is_default).map(|d| d.name.clone()).collect()
}

fn playing(sheet: &Sheet, now: &AudioSnapshot, sinks: &[AudioDevice]) {
    let g = sheet.group("Apps que suenan");
    let programs = audio_home::programs(Side::Out);
    let mut seen: Vec<&str> = Vec::new();
    for app in &now.app_streams {
        let id = app.index;
        let control = ui::hbox(10);
        control.append(&fader(app.volume_pct, app.muted, false, move |v| sys_control::set_app_volume(id, v), move || sys_control::toggle_app_mute(id)));
        // Several sounds of the same program go together
        if !seen.contains(&app.key.as_str()) {
            let want = programs.iter().find(|p| p.key == app.key).and_then(|p| p.want.clone());
            let places = Places::new(Side::Out, sinks, want.as_deref());
            control.append(&places.picker(&sheet.ui, Side::Out, &app.app_name, app.key.clone(), want.as_deref(), main_of(sinks)));
            seen.push(&app.key);
        }
        g.row(&app.app_name, if app.media_name == app.app_name { "" } else { &app.media_name }, &control);
    }
    if now.app_streams.is_empty() {
        sheet.note("Cuando una app suene, aquí eliges por dónde.");
    }
}

fn listening(sheet: &Sheet, sources: &[AudioDevice]) {
    let g = sheet.group("Apps que escuchan");
    for p in audio_home::programs(Side::In).iter().filter(|p| p.running) {
        let places = Places::new(Side::In, sources, p.want.as_deref());
        g.row(p.name(), "", &places.picker(&sheet.ui, Side::In, p.name(), p.key.clone(), p.want.as_deref(), main_of(sources)));
    }
}

/// The name of one of the mixer, to change it, and how to get rid of it.
fn name_row(ui: &Rc<Settings>, g: &Group, bus: &Bus, detail: &str) {
    let control = ui::hbox(8);
    let name = gtk4::Entry::new();
    name.add_css_class("p-entry");
    name.set_text(&bus.name);
    name.set_max_length(28);
    let (me, node) = (Rc::downgrade(ui), bus.node());
    name.connect_activate(move |n| {
        let text = n.text().trim().to_string();
        if let Some(me) = me.upgrade().filter(|_| !text.is_empty()) {
            mixer::rename(&node, &text);
            me.read_sound_soon();
        }
    });
    control.append(&name);
    let node = bus.node();
    control.append(&super::rows::buttons(ui, vec![("Eliminar", Box::new(move |me| {
        mixer::remove(&node);
        me.read_sound_soon();
    }))]));
    g.row("Nombre", detail, &control);
}

/// The programs of one, to add and to take out.
fn members(ui: &Rc<Settings>, g: &Group, bus: &Bus, title: &str) {
    let node = bus.node();
    let programs = audio_home::programs(bus.side);
    let (inside, outside): (Vec<Program>, Vec<Program>) = programs.into_iter().partition(|p| p.want.as_deref() == Some(node.as_str()));
    let row = ui::hbox(6);
    for p in inside {
        let b = gtk4::Button::new();
        b.add_css_class("p-btn");
        let content = ui::hbox(6);
        content.append(&gtk4::Label::new(Some(p.name())));
        content.append(&ui::icon("window-close-symbolic", 12));
        b.set_child(Some(&content));
        b.set_tooltip_text(Some("Quitarla"));
        let side = bus.side;
        ui.when_clicked(&b, move |me| {
            audio_home::choose_program(side, &p.key, None);
            me.refill();
        });
        row.append(&b);
    }
    if !outside.is_empty() {
        let names: Vec<&str> = std::iter::once("Agregar app…").chain(outside.iter().map(Program::name)).collect();
        let list = super::rows::short_list(&names);
        let (me, side) = (Rc::downgrade(ui), bus.side);
        list.connect_selected_notify(move |list| {
            let chosen = (list.selected() as usize).checked_sub(1).and_then(|i| outside.get(i));
            if let (Some(me), Some(p)) = (me.upgrade(), chosen) {
                audio_home::choose_program(side, &p.key, Some(node.clone()));
                me.refill();
            }
        });
        row.append(&list);
    }
    g.row(title, "", &row);
}

/// A device that may be part of it, with its own volume.
fn strip(ui: &Rc<Settings>, g: &Group, bus: &Bus, device: &str, name: &str, detail: &str) {
    let control = ui::hbox(12);
    let node = bus.node();
    if let Some(leg) = bus.leg(device) {
        let (n, d) = ((node.clone(), node.clone()), (device.to_string(), device.to_string()));
        let volume = move |v| mixer::change_leg(&n.0, &d.0, |l| l.volume = v);
        let mute = move || mixer::change_leg(&n.1, &d.1, |l| l.muted = !l.muted);
        control.append(&fader(leg.volume, leg.muted, false, volume, mute));
    }
    let sw = gtk4::Switch::new();
    sw.set_valign(gtk4::Align::Center);
    sw.set_active(bus.leg(device).is_some());
    let (me, device) = (Rc::downgrade(ui), device.to_string());
    sw.connect_active_notify(move |sw| {
        mixer::use_device(&node, &device, sw.is_active());
        if let Some(me) = me.upgrade() {
            me.refill();
        }
    });
    control.append(&sw);
    g.row(name, detail, &control);
}

/// The ones that it uses and are not connected.
fn away(ui: &Rc<Settings>, g: &Group, bus: &Bus, there: &[&str]) {
    let names = audio_home::view(bus.side);
    for leg in bus.legs.iter().filter(|l| !there.contains(&l.device.as_str())) {
        strip(ui, g, bus, &leg.device, &names.label(leg.device.trim_end_matches(".monitor")), "Sin conectar");
    }
}

fn channels(sheet: &Sheet, sinks: &[AudioDevice]) {
    let ui = &sheet.ui;
    let g = sheet.group("Mezclador");
    let detail = "Un canal manda lo que suena en él a varias salidas a la vez, cada una con su volumen";
    let start = main_of(sinks);
    let devices = start.clone();
    g.button("Canales", detail, "Nuevo canal", move |me| {
        let n = mixer::buses(Side::Out).len() + 1;
        mixer::add(Side::Out, &format!("Canal {n}"), &devices);
        me.read_sound_soon();
    });
    let main = audio_home::view(Side::Out).main;
    for bus in mixer::buses(Side::Out) {
        let g = sheet.group(&format!("Canal “{}”", bus.name));
        name_row(ui, &g, &bus, "Enter lo guarda");
        members(ui, &g, &bus, "Apps que van por aquí");
        for d in sinks {
            strip(ui, &g, &bus, &d.name, &d.description, "");
        }
        away(ui, &g, &bus, &sinks.iter().map(|d| d.name.as_str()).collect::<Vec<_>>());
        let (node, back) = (bus.node(), start.first().or(sinks.first().map(|d| &d.name)).cloned());
        g.toggle("Todo lo que no tenga canal", "Las apps nuevas y los sonidos del sistema también", main == bus.node(), move |me, on| {
            if let Some(device) = if on { Some(node.clone()) } else { back.clone() } {
                audio_home::choose_main(Side::Out, &device);
                me.read_sound_soon();
            }
        });
    }
}

fn combined(sheet: &Sheet, sinks: &[AudioDevice], sources: &[AudioDevice]) {
    let ui = &sheet.ui;
    let g = sheet.group("Micrófonos combinados");
    let start = main_of(sources);
    let detail = "Varios micrófonos, y si quieres lo que suena, como si fueran uno solo";
    g.button("Combinar", detail, "Nuevo micrófono", move |me| {
        let n = mixer::buses(Side::In).len() + 1;
        mixer::add(Side::In, &format!("Micrófono combinado {n}"), &start);
        me.read_sound_soon();
    });
    for bus in mixer::buses(Side::In) {
        let g = sheet.group(&format!("“{}”", bus.name));
        name_row(ui, &g, &bus, "Así lo verás en Discord y las demás apps");
        members(ui, &g, &bus, "Apps que lo escuchan");
        let mut there: Vec<(String, String, &str)> = sources.iter().map(|d| (d.name.clone(), d.description.clone(), "")).collect();
        let heard = mixer::buses(Side::Out).into_iter().map(|b| (b.node(), b.name)).chain(sinks.iter().map(|d| (d.name.clone(), d.description.clone())));
        there.extend(heard.map(|(device, name)| (format!("{device}.monitor"), format!("Lo que suena en {name}"), "")));
        for (device, name, detail) in &there {
            strip(ui, &g, &bus, device, name, detail);
        }
        away(ui, &g, &bus, &there.iter().map(|(d, ..)| d.as_str()).collect::<Vec<_>>());
    }
}
