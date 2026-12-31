//! The sections that are only a few rows.

use super::desk::{pick_picture, use_wallpaper_on};
use super::rows::{buttons, Sheet};
use super::{Settings, Then};
use crate::liquid_glass::{LauncherSort, LauncherView, SecondaryDockConfig};
use crate::plasma_import::{is_natsuki_pet_running, read_plasma_pinned_apps, trigger_natsuki_pirouette};
use crate::recorder::{Hear, Quality, RecordConfig};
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
    g.switch("Archivos y carpetas", "Al buscar, los de tu carpeta personal, sin los ocultos", c.launcher_files, Then::Nothing, |c, on| {
        c.launcher_files = on;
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
    super::system::panel(sheet, crate::quick_panel::QuickTab::Screens);
    super::system::in_kde(sheet, "Resolución y escala", "También el orden, la rotación y los cuadros por segundo", "kcm_kscreen");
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
    heard(sheet, r);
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
    g.switch("Cada cosa en su pista", "El sonido y cada micrófono por separado, para editar el video después", r.two_tracks, Then::Nothing, |c, on| c.recording.two_tracks = on);
}

/// Changes what is recorded, also in the last seconds that are kept.
fn hear(me: &Rc<Settings>, how: impl FnOnce(&mut RecordConfig)) {
    me.change(Then::Nothing, |c| how(&mut c.recording));
    me.panels.recorder().restart_replay();
    me.refill();
}

/// What goes in the recordings of all that sounds.
fn heard(sheet: &Sheet, r: &RecordConfig) {
    let ui = &sheet.ui;
    if !sheet.searching() {
        ui.read_sound();
    }
    let g = sheet.group("Qué se escucha en las grabaciones");
    g.toggle("Sonido", "Lo que suena en el equipo", r.sound, |me, on| hear(me, |c| c.sound = on));
    if r.sound {
        let now = Hear::ALL.iter().position(|(h, _)| *h == r.hear);
        g.pick("De qué", "", &Hear::ALL.map(|(_, name)| name), now, |me, i| hear(me, |c| c.hear = Hear::ALL[i].0));
        match r.hear {
            Hear::Only | Hear::Except => apps_heard(sheet, &g, r),
            Hear::Output => {
                if let Some(now) = ui.sound.borrow().clone() {
                    let sinks: Vec<_> = now.sinks.iter().filter(|d| !crate::mixer::is_own(&d.name)).collect();
                    let devices: Vec<String> = sinks.iter().map(|d| d.name.clone()).collect();
                    let chosen = devices.iter().position(|d| *d == r.output);
                    let names: Vec<&str> = std::iter::once("Elige una").chain(sinks.iter().map(|d| d.description.as_str())).collect();
                    g.list("Salida", "Se graba todo lo que sale por ella", &names, chosen.map_or(0, |i| i + 1), move |me, i| {
                        let device = i.checked_sub(1).and_then(|i| devices.get(i)).cloned().unwrap_or_default();
                        hear(me, |c| c.output = device);
                    });
                }
            }
            Hear::Everything => {}
        }
    }
    g.toggle("Micrófono", "", r.microphone, |me, on| hear(me, |c| c.microphone = on));
    let Some(now) = ui.sound.borrow().clone().filter(|_| r.microphone) else { return };
    let first: Vec<String> = now.sources.iter().filter(|d| d.is_default).map(|d| d.name.clone()).collect();
    g.toggle("El que esté en uso", "Aunque cambies de micrófono", r.microphones.is_empty(), move |me, on| {
        let first = first.clone();
        hear(me, |c| c.microphones = if on { Vec::new() } else { first });
    });
    for d in now.sources.iter().filter(|d| !r.microphones.is_empty() && !crate::mixer::is_own(&d.name)) {
        let device = d.name.clone();
        g.toggle(&d.description, "", r.microphones.contains(&d.name), move |me, on| {
            hear(me, |c| {
                c.microphones.retain(|m| *m != device);
                if on {
                    c.microphones.push(device.clone());
                }
            });
        });
    }
}

/// The programs that are sounding, and the ones chosen another time.
fn apps_heard(sheet: &Sheet, g: &super::rows::Group, r: &RecordConfig) {
    let playing = sheet.ui.sound.borrow().clone().map(|s| s.app_streams.iter().map(|a| a.app_name.clone()).collect::<Vec<_>>());
    let mut apps = playing.unwrap_or_default();
    let before = crate::audio_home::programs(crate::audio_home::Side::Out);
    apps.extend(before.iter().filter(|p| p.key.starts_with("application.name:")).map(|p| p.name().to_string()));
    apps.extend(r.apps.iter().cloned());
    apps.sort_by_key(|a| a.to_lowercase());
    apps.dedup();
    if apps.is_empty() {
        sheet.note("Abre la app y haz que suene para que salga aquí.");
    }
    let detail = if r.hear == Hear::Only { "Se escucha" } else { "Se queda fuera" };
    for app in apps {
        let chosen = r.apps.contains(&app);
        let name = app.clone();
        g.toggle(&app, if chosen { detail } else { "" }, chosen, move |me, on| {
            hear(me, |c| {
                c.apps.retain(|a| *a != name);
                if on {
                    c.apps.push(name.clone());
                }
            });
        });
    }
}

/// The sets of windows of KDE.
fn activities(sheet: &Sheet) {
    let ui = &sheet.ui;
    if sheet.searching() {
        return;
    }
    let known = ui.activities.borrow().clone();
    let me = Rc::downgrade(ui);
    glib::spawn_future_local(async move {
        let all = crate::activities::list().await;
        if let Some(me) = me.upgrade().filter(|me| *me.activities.borrow() != all) {
            me.activities.replace(all);
            me.refill();
        }
    });
    if known.is_empty() {
        return;
    }
    let g = sheet.group("Actividades");
    let again = |me: &Rc<Settings>| {
        let me = Rc::downgrade(me);
        move || {
            if let Some(me) = me.upgrade() {
                me.refill();
            }
        }
    };
    let alone = known.len() == 1;
    for a in known {
        let mut options: Vec<(&str, Box<dyn Fn(&Rc<Settings>)>)> = Vec::new();
        if !a.current {
            let id = a.id.clone();
            options.push(("Ir", Box::new(move |me| {
                crate::activities::go(&id);
                me.refill();
            })));
            let id = a.id.clone();
            options.push(("Quitar", Box::new(move |me| crate::activities::remove(&id, again(me)))));
        }
        let detail = if a.current && !alone { "En la que estás" } else { "" };
        g.row(&a.name, detail, &buttons(ui, options));
    }
    let new = gtk4::Entry::new();
    new.add_css_class("p-entry");
    new.set_placeholder_text(Some("Nombre"));
    new.set_max_length(28);
    let me = Rc::downgrade(ui);
    new.connect_activate(move |n| {
        let name = n.text().trim().to_string();
        if let Some(me) = me.upgrade().filter(|_| !name.is_empty()) {
            crate::activities::add(&name, again(&me));
        }
    });
    g.row("Nueva", "Cada una guarda sus propias ventanas. Enter la crea", &new);
}

// ---------------------------------------------------------------- others

pub fn more(sheet: &Sheet) {
    let c = sheet.ui.state.borrow().config.clone();
    let g = sheet.group("Ventanas");
    g.toggle("Alt + Tab de miau-shell", "Con los colores de tu tema. Apagado, el que tenías en KDE", c.switcher_ours, |me, on| {
        crate::switcher::turn(&me.state, on);
    });
    g.toggle("Menús de las apps en la barra", "Archivo, Editar… en un botón de la barra, y ya no en cada ventana. Las apps abiertas lo notan al reabrirlas", c.global_menu, |me, on| {
        me.change(Then::Nothing, |c| c.global_menu = on);
        crate::menubar::turn(on);
        crate::state::notify_windows_change(&me.state);
    });
    let g = sheet.group("Administrador de tareas");
    let detail = "Miaunitor, con Win + Esc, en lugar del Monitor del sistema de KDE. Ctrl + Mayús + Esc lo abre siempre";
    g.toggle("En lugar del de KDE", detail, c.tasks_ours.unwrap_or(true), |me, on| {
        crate::monitor::install(on);
        hand_keys(me, Keys::Tasks, on, |c, on| c.tasks_ours = Some(on));
    });
    g.button("Abrirlo", "Qué está abierto y cuánto gasta", "Abrir", |me| crate::monitor::open(&me.state));
    let g = sheet.group("Atajos de teclado");
    let keys = "Win: cajón · Win + 1 a 9: apps de la barra · Win + V: portapapeles · Win + Ctrl + Re Pág o Av Pág: ventana anterior o siguiente · Win + Q: actividades";
    g.button("Cambiarlos", keys, "Abrir en KDE", |_| crate::apps::run_command("systemsettings", &["kcm_keys"]));
    activities(sheet);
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
