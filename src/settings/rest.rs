//! The sections that are only a few rows.

use super::desk::{pick_picture, use_wallpaper_on};
use super::rows::{buttons, Sheet};
use super::{Settings, Then};
use crate::liquid_glass::{LauncherSort, LauncherView, SecondaryDockConfig};
use crate::plasma_import::{is_natsuki_pet_running, read_plasma_pinned_apps, trigger_natsuki_pirouette};
use crate::recorder::{Quality, RecordConfig};
use crate::shortcuts::{give_keys, Keys};
use crate::state::{notify_monitor_change, notify_pins_change};
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::rc::Rc;

// ---------------------------------------------------------------- drawer

pub fn drawer(sheet: &Sheet) {
    let c = sheet.ui.state.borrow().config.clone();
    let g = sheet.group("Cómo se ven las apps");
    let views = LauncherView::ALL.map(|(_, name)| name);
    let now = LauncherView::ALL.iter().position(|(v, _)| *v == c.launcher_view).unwrap_or(0);
    g.list("Vista", "En el cajón, también con Ctrl y la rueda del mouse", &views, now, |me, i| {
        me.change(Then::Layout, |c| c.launcher_view = LauncherView::ALL[i].0);
    });
    let sorts = LauncherSort::ALL.map(|(_, name)| name);
    let now = LauncherSort::ALL.iter().position(|(s, _)| *s == c.launcher_sort).unwrap_or(0);
    g.list("Orden", "", &sorts, now, |me, i| me.change(Then::Layout, |c| c.launcher_sort = LauncherSort::ALL[i].0));
    g.switch("Al revés", "De la última a la primera", c.launcher_reversed, Then::Layout, |c, on| c.launcher_reversed = on);
    let g = sheet.group("Qué incluye");
    g.switch("Ajustes del sistema", "Las páginas de KDE, en su categoría y al buscar", c.launcher_settings, Then::Layout, |c, on| {
        c.launcher_settings = on;
    });
    let g = sheet.group("Ventana");
    g.button("Tamaño y lugar", "Se cambian arrastrando el cajón y sus orillas", "Como de fábrica", |me| {
        me.change(Then::Layout, |c| (c.launcher_size, c.launcher_x, c.launcher_y) = (None, None, None));
    });
}

// ---------------------------------------------------------------- screens

fn monitors() -> Vec<(gdk::Monitor, String)> {
    let Some(all) = gdk::Display::default().map(|d| d.monitors()) else {
        return Vec::new();
    };
    let one = |i| all.item(i).and_downcast::<gdk::Monitor>();
    (0..all.n_items())
        .filter_map(one)
        .enumerate()
        .map(|(i, m)| {
            let name = m.connector().map_or_else(|| format!("Pantalla {}", i + 1), Into::into);
            (m, name)
        })
        .collect()
}

pub fn screens(sheet: &Sheet) {
    let ui = &sheet.ui;
    let (c, primary) = {
        let st = ui.state.borrow();
        (st.config.clone(), st.primary_connector.clone())
    };
    let all = monitors();
    let g = sheet.group("La barra");
    let names: Vec<String> = all.iter().map(|(m, name)| format!("{name} · {}×{}", m.geometry().width(), m.geometry().height())).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let main = c.monitor_connector.clone().or(primary);
    let now = all.iter().position(|(_, name)| Some(name) == main.as_ref()).or(Some(0));
    let choices = all.clone();
    g.pick("Pantalla principal", "Donde van la barra y los paneles", &names, now, move |me, i| {
        let Some((m, name)) = choices.get(i) else { return };
        let g = m.geometry();
        let (w, h) = (g.width().max(640) as u32, g.height().max(480) as u32);
        me.state.borrow_mut().set_monitor_geometry(g.x(), g.y(), w, h, Some(name.clone()));
        notify_monitor_change(&me.state, m);
        me.refill();
    });
    if all.len() < 2 {
        sheet.note("Al conectar otra pantalla, aquí eliges su fondo y si lleva su propia barra.");
        return;
    }

    let g = sheet.group("Fondo de cada una");
    for (_, name) in &all {
        let own = c.monitor_wallpapers.get(name);
        let detail = own.map_or("El general".into(), |p| p.rsplit('/').next().unwrap_or(p).to_string());
        let screen = name.clone();
        let mut choices: Vec<(&str, Box<dyn Fn(&Rc<Settings>)>)> = vec![(
            "Elegir imagen…",
            Box::new(move |me| {
                let screen = screen.clone();
                pick_picture(me, &format!("Fondo de {screen}"), move |me, path| use_wallpaper_on(me, &screen, Some(path)));
            }),
        )];
        if own.is_some() {
            let screen = name.clone();
            choices.push(("El general", Box::new(move |me| use_wallpaper_on(me, &screen, None))));
        }
        g.row(name, &detail, &buttons(ui, choices));
    }

    let d = c.secondary_dock.clone();
    let g = sheet.group("Barra de la segunda pantalla");
    g.toggle("Mostrarla", "Apagada, ahí solo se ve el fondo", d.enabled, |me, on| {
        me.change(Then::Second, |c| c.secondary_dock.enabled = on);
        me.refill();
    });
    if !d.enabled {
        return;
    }
    let some = |launcher, pinned, open, tray, widgets, settings| {
        Box::new(move |me: &Rc<Settings>| {
            me.change(Then::Second, |c| {
                c.secondary_dock = SecondaryDockConfig {
                    enabled: true,
                    show_launcher: launcher,
                    show_pinned: pinned,
                    show_open_windows: open,
                    show_tray: tray,
                    show_widgets: widgets,
                    show_clock: true,
                    show_settings: settings,
                };
            });
            me.refill();
        })
    };
    let presets = buttons(
        ui,
        vec![
            ("Solo la hora", some(false, false, false, false, false, false)),
            ("Hora y ventanas", some(false, false, true, false, false, false)),
            ("Completa", some(true, true, true, true, true, true)),
        ],
    );
    g.row("Acomodos listos", "", &presets);
    type Field = fn(&mut SecondaryDockConfig) -> &mut bool;
    let parts: [(&str, Field); 7] = [
        ("Inicio", |d| &mut d.show_launcher),
        ("Apps fijadas", |d| &mut d.show_pinned),
        ("Ventanas abiertas", |d| &mut d.show_open_windows),
        ("Apps en segundo plano", |d| &mut d.show_tray),
        ("Widgets", |d| &mut d.show_widgets),
        ("Reloj", |d| &mut d.show_clock),
        ("Ajustes", |d| &mut d.show_settings),
    ];
    for (name, field) in parts {
        let on = *field(&mut d.clone());
        g.switch(name, "", on, Then::Second, move |c, on| *field(&mut c.secondary_dock) = on);
    }
}

// ---------------------------------------------------------------- capture

/// Gives some keys to miau-shell or back to Spectacle, and notes it if KWin agrees.
fn hand_keys(me: &Rc<Settings>, keys: Keys, ours: bool, note: fn(&mut crate::liquid_glass::ShellConfig, bool)) {
    let state = me.state.clone();
    glib::spawn_future_local(async move {
        if give_keys(keys, ours).await {
            note(&mut state.borrow_mut().config, ours);
            state.borrow().config.save();
        }
    });
}

pub fn capture(sheet: &Sheet) {
    let c = sheet.ui.state.borrow().config.clone();
    let g = sheet.group("Capturas");
    let on = c.capture_key_ours.unwrap_or(true);
    g.toggle("Win + Mayús + S", "Con miau-shell; apagado, con Spectacle", on, |me, on| {
        hand_keys(me, Keys::Capture, on, |c, on| c.capture_key_ours = Some(on));
    });
    if !crate::recorder::available() {
        sheet.note("Para grabar la pantalla hace falta el programa gpu-screen-recorder.");
        return;
    }
    let r = &c.recording;
    let g = sheet.group("Grabación");
    g.toggle("Win + R y sus variantes", "Con miau-shell; apagado, con Spectacle", r.keys_ours.unwrap_or(true), |me, on| {
        hand_keys(me, Keys::Record, on, |c, on| c.recording.keys_ours = Some(on));
    });
    let set = |change: fn(&mut RecordConfig, usize)| move |me: &Rc<Settings>, i: usize| me.change(Then::Nothing, |c| change(&mut c.recording, i));
    const FPS: [u32; 3] = [30, 60, 120];
    const SECONDS: [u32; 4] = [15, 30, 60, 300];
    let now = Quality::ALL.iter().position(|(q, _)| *q == r.quality);
    g.pick("Calidad", "", &Quality::ALL.map(|(_, name)| name), now, set(|c, i| c.quality = Quality::ALL[i].0));
    g.pick("Cuadros por segundo", "", &["30", "60", "120"], FPS.iter().position(|f| *f == r.fps), set(|c, i| c.fps = FPS[i]));
    let now = SECONDS.iter().position(|s| *s == r.replay_seconds);
    g.pick("Repetición", "Cuánto guarda Win + Alt + G", &["15 s", "30 s", "1 min", "5 min"], now, set(|c, i| c.replay_seconds = SECONDS[i]));
    g.switch("Micrófono en una pista aparte", "Para editar el video después", r.two_tracks, Then::Nothing, |c, on| c.recording.two_tracks = on);
}

// ---------------------------------------------------------------- others

pub fn more(sheet: &Sheet) {
    let count = {
        let st = sheet.ui.state.borrow();
        read_plasma_pinned_apps(&st.apps).len()
    };
    let import = |replace: bool| {
        Box::new(move |me: &Rc<Settings>| {
            me.state.borrow_mut().import_plasma_pinned(replace);
            notify_pins_change(&me.state);
        })
    };
    let g = sheet.group("Plasma");
    let detail = format!("La barra de Plasma tenía {count}");
    let choices = buttons(&sheet.ui, vec![("Agregarlas", import(false)), ("Reemplazar las mías", import(true))]);
    g.row("Traer las apps fijadas", &detail, &choices);
    let g = sheet.group("Natsuki Pet");
    if is_natsuki_pet_running() {
        g.button("Está abierta", "Camina sobre la barra", "Pirueta", |_| trigger_natsuki_pirouette());
    } else {
        g.row("Está cerrada", "Al abrirla, camina sobre la barra", &gtk4::Box::new(gtk4::Orientation::Horizontal, 0));
    }
}
