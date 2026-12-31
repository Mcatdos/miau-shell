//! "miau-shell": which version it is, the new ones, and whether it takes the place of Plasma.

use super::rows::{buttons, Sheet};
use super::{Settings, Then};
use crate::ui;
use crate::{setup, update};
use gtk4::prelude::*;
use std::rc::Rc;

pub fn fill(sheet: &Sheet) {
    let ui = &sheet.ui;
    let news = update::known();
    let g = sheet.group("Actualizaciones");
    let new = news.as_ref().and_then(|n| n.shell.clone());
    let detail = match (&news, &new) {
        (_, Some(r)) => format!("Tienes la {} y ya está la {}", update::VERSION, r.version),
        (Some(n), None) if n.trouble.is_some() => format!("Tienes la {}. {}", update::VERSION, n.trouble.clone().unwrap_or_default()),
        (Some(_), None) => format!("Tienes la {}, la más nueva", update::VERSION),
        (None, None) => format!("Tienes la {}", update::VERSION),
    };
    let control = ui::hbox(8);
    let look = ui::text_button("Buscar");
    let me = Rc::downgrade(ui);
    look.connect_clicked(move |b| {
        b.set_sensitive(false);
        b.set_label("Buscando…");
        let me = me.clone();
        update::check(move |_| {
            if let Some(me) = me.upgrade() {
                me.refill();
            }
        });
    });
    control.append(&look);
    if let Some(r) = &new {
        let b = ui::text_button("Actualizar");
        b.add_css_class("p-btn-main");
        let (me, r) = (Rc::downgrade(ui), r.clone());
        b.connect_clicked(move |b| {
            b.set_sensitive(false);
            b.set_label("Descargando…");
            let (me, b) = (me.clone(), b.clone());
            update::install(r.clone(), move |done| match done {
                Ok(()) => {
                    b.set_label("Reiniciando…");
                    update::restart();
                }
                Err(why) => {
                    b.set_label("Actualizar");
                    b.set_sensitive(true);
                    if let Some(me) = me.upgrade() {
                        me.say(&why);
                    }
                }
            });
        });
        control.append(&b);
    }
    g.row("miau-shell", &detail, &control);
    if let Some(r) = new.filter(|r| !r.notes.is_empty()) {
        sheet.note(&r.notes);
    }
    let count = news.as_ref().map_or(0, |n| n.system.len());
    let detail = match (&news, count) {
        (None, _) => "Los de pacman y del AUR".to_string(),
        (_, 0) => "Todo está al día".to_string(),
        (_, 1) => "1 programa por actualizar".to_string(),
        (_, n) => format!("{n} programas por actualizar"),
    };
    let b = ui::text_button("Actualizar en la terminal");
    if let Some(n) = &news {
        let some = n.system.iter().take(30).cloned().collect::<Vec<_>>().join("\n");
        b.set_tooltip_text(Some(some.as_str()).filter(|_| count > 0));
    }
    b.connect_clicked(|_| update::update_system());
    g.row("Programas del sistema", &detail, &b);
    let on = ui.state.borrow().config.look_for_updates;
    g.switch("Avisarme", "Pregunta cada 6 horas a GitHub y a los repositorios de tu sistema", on, Then::Nothing, |c, on| c.look_for_updates = on);

    let place = setup::now();
    let g = sheet.group("El escritorio");
    let (detail, label): (&str, &str) = match (place.ours, place.plasma_out) {
        (true, true) => ("miau-shell abre con tu sesión y el escritorio de Plasma está apagado", "Devolver Plasma"),
        _ => ("Que miau-shell abra con tu sesión y el escritorio de Plasma quede apagado. No se desinstala nada", "Sustituir Plasma"),
    };
    g.button("En lugar de Plasma", detail, label, move |me| {
        let done = if place.ours && place.plasma_out { setup::give_back() } else { setup::replace() };
        match done {
            Ok(()) if place.ours && place.plasma_out => me.say("En tu próxima sesión vuelve el escritorio de Plasma"),
            Ok(()) => me.say("Listo: desde tu próxima sesión, miau-shell es el escritorio"),
            Err(why) => me.say(&why),
        }
        me.refill();
    });
    let g = sheet.group("Acerca de");
    let links = buttons(ui, vec![("Ver en GitHub", Box::new(|_: &Rc<Settings>| crate::apps::open_uri(update::PAGE)))]);
    g.row("Código y novedades", "Hecha en Rust, con GTK 4 y KWin", &links);
}
