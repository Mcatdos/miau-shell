//! "Sonido": the devices, what each program sounds through, and the mixer.

use super::rows::{Group, Sheet};
use super::{Page, Settings};
use crate::audio_home::{self, Side};
use crate::mixer;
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

    mixer_row(sheet);
    let g = sheet.group("Salidas");
    for d in &sinks {
        device(ui, &g, d, Side::Out);
    }
    playing(sheet, &now, &sinks);
    let g = sheet.group("Micrófonos");
    for d in &sources {
        device(ui, &g, d, Side::In);
    }
    listening(sheet, &sources);
    when_unplugged(sheet);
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
        if let Some(w) = want.filter(|w| mixer::is_own(w)) {
            p.devices.push(Some(w.into()));
            p.names.push(if side == Side::Out { "Varias, en el mezclador" } else { "Varios, en el mezclador" }.into());
        }
        if let Some(w) = want.filter(|w| !p.devices.iter().any(|d| d.as_deref() == Some(w))) {
            p.devices.push(Some(w.into()));
            p.names.push(format!("{} (desconectada)", audio_home::view(side).label(w)));
        }
        p.names.push(if side == Side::Out { "Varias salidas…" } else { "Varios micrófonos…" }.into());
        p
    }

    /// The list for one program. The last option opens the board.
    fn picker(self, ui: &Rc<Settings>, side: Side, key: String, want: Option<&str>) -> gtk4::DropDown {
        let names: Vec<&str> = self.names.iter().map(String::as_str).collect();
        let list = super::rows::short_list(&names);
        list.set_selected(self.devices.iter().position(|d| d.as_deref() == want).unwrap_or(0) as u32);
        let me = Rc::downgrade(ui);
        list.connect_selected_notify(move |list| {
            let Some(me) = me.upgrade() else { return };
            match self.devices.get(list.selected() as usize) {
                Some(d) => audio_home::choose_program(side, &key, d.clone()),
                None => crate::quick_panel::open_mixer(),
            }
            me.refill();
        });
        list
    }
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
            control.append(&places.picker(&sheet.ui, Side::Out, app.key.clone(), want.as_deref()));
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
        g.row(p.name(), "", &places.picker(&sheet.ui, Side::In, p.key.clone(), p.want.as_deref()));
    }
}

/// The way to the board with the cables.
fn mixer_row(sheet: &Sheet) {
    let g = sheet.group("Mezclador");
    let detail = "Conecta con cables cada app con varias salidas, y varios micrófonos con cada app, cada uno con su volumen";
    g.button("Tablero de cables", detail, "Abrir", |_| crate::quick_panel::open_mixer());
}

fn when_unplugged(sheet: &Sheet) {
    let g = sheet.group("Al desconectar una salida");
    g.toggle("Pausar los videos y la música", "Apagado, siguen sonando en la salida que quede", audio_home::pauses(), |_, on| audio_home::set_pauses(on));
}
