//! The sections of the computer: the panels of the taskbar with more room, and the pages of KDE.

use super::rows::Sheet;
use super::{Page, Then};
use crate::quick_panel::QuickTab;
use crate::ui;
use gtk4::prelude::*;

/// One of the panels of the taskbar.
pub fn panel(sheet: &Sheet, tab: QuickTab) {
    if !sheet.searching() {
        sheet.piece(&sheet.ui.panels.inside(tab));
    }
}

/// A page of KDE about the same, for what is not here.
pub fn in_kde(sheet: &Sheet, name: &str, detail: &str, page: &'static str) {
    let there = sheet.ui.state.borrow().app_by_id(&format!("{page}.desktop")).is_some();
    if there {
        sheet.group("Más").button(name, detail, "Abrir en KDE", move |_| crate::apps::run_command("systemsettings", &[page]));
    }
}

pub fn network(sheet: &Sheet) {
    panel(sheet, QuickTab::Network);
    in_kde(sheet, "Conexiones", "VPN, dirección fija, cable y compartir internet", "kcm_networkmanagement");
}

pub fn bluetooth(sheet: &Sheet) {
    panel(sheet, QuickTab::Bluetooth);
    in_kde(sheet, "Adaptador", "Nombre del equipo y si otros pueden verlo", "kcm_bluetooth");
}

pub fn power(sheet: &Sheet) {
    panel(sheet, QuickTab::Power);
    in_kde(sheet, "Ahorro de energía", "Cuándo apagar la pantalla o suspender, y el botón de encendido", "kcm_powerdevilprofilesconfig");
}

/// Who may interrupt, and when.
pub fn notices(sheet: &Sheet) {
    let ui = &sheet.ui;
    let quiet = ui.state.borrow().config.quiet.clone();
    let notifs = ui.panels.notifications().clone();
    let g = sheet.group("");
    let center = notifs.clone();
    g.toggle("No molestar", "Los avisos se guardan en el panel, sin salir en la pantalla", notifs.is_dnd(), move |_, on| center.set_dnd(on));
    let g = sheet.group("Horario");
    let hours = quiet.hours;
    g.toggle("Silencio a ciertas horas", "Todos los días. Las alarmas y los avisos urgentes sí salen", hours.is_some(), |me, on| {
        me.change(Then::Nothing, |c| c.quiet.hours = on.then_some((22 * 60, 7 * 60)));
        me.refill();
    });
    if let Some((from, to)) = hours {
        let every: Vec<String> = (0..48).map(|h| format!("{}:{:02}", h / 2, h % 2 * 30)).collect();
        let every: Vec<&str> = every.iter().map(String::as_str).collect();
        g.list("Desde", "", &every, (from / 30) as usize, |me, i| {
            me.change(Then::Nothing, |c| c.quiet.hours = c.quiet.hours.map(|(_, to)| (i as u32 * 30, to)));
        });
        g.list("Hasta", "", &every, (to / 30) as usize, |me, i| {
            me.change(Then::Nothing, |c| c.quiet.hours = c.quiet.hours.map(|(from, _)| (from, i as u32 * 30)));
        });
    }
    let g = sheet.group("Apps que pueden interrumpir");
    let mut apps = notifs.senders();
    apps.extend(quiet.apps.iter().cloned());
    apps.sort_by_key(|a| a.to_lowercase());
    apps.dedup();
    if apps.is_empty() {
        sheet.note("Aquí aparece cada app que te avise de algo.");
    }
    for app in apps {
        let on = !quiet.apps.contains(&app);
        let name = app.clone();
        g.switch(&app, "", on, Then::Nothing, move |c, on| {
            c.quiet.apps.retain(|a| *a != name);
            if !on {
                c.quiet.apps.push(name.clone());
            }
        });
    }
}

/// Every page of KDE, by name.
pub fn everything(sheet: &Sheet) {
    let pages: Vec<_> = sheet.ui.state.borrow().apps.iter().filter(|a| a.is_setting()).cloned().collect();
    if sheet.searching() {
        // The ones that the search of the drawer would find
        let query = sheet.ui.query.borrow().clone();
        let g = sheet.group("");
        for (_, i) in crate::app_search::search(&pages, &query).into_iter().take(8) {
            let page = pages[i].clone();
            g.found(&page.name.clone(), &page.comment.clone(), "Abrir", move |_| page.launch());
        }
        return;
    }
    let grid = gtk4::FlowBox::new();
    grid.add_css_class("set-cards");
    grid.set_selection_mode(gtk4::SelectionMode::None);
    grid.set_homogeneous(true);
    grid.set_min_children_per_line(2);
    grid.set_max_children_per_line(4);
    grid.set_row_spacing(6);
    grid.set_column_spacing(6);
    for page in pages {
        let b = ui::row_button(&ui::row(Some(&crate::icons::make_themed_icon(&page.icon, 28)), &page.name, ""));
        b.add_css_class("ctl-tile");
        if !page.comment.is_empty() {
            b.set_tooltip_text(Some(&page.comment));
        }
        sheet.ui.when_clicked(&b, move |_| page.launch());
        grid.insert(&b, -1);
    }
    sheet.piece(&grid);
}

/// The sections themselves, for a search.
pub fn sections(sheet: &Sheet) {
    const ALSO: [(Page, &str); 6] = [
        (Page::Network, "wifi internet vpn conexión cable"),
        (Page::Bluetooth, "audífonos vincular emparejar inalámbrico"),
        (Page::Power, "batería brillo luz nocturna suspender rendimiento ahorro"),
        (Page::Screens, "monitor resolución duplicar extender"),
        (Page::Sound, "audio volumen bocinas micrófono mezclador"),
        (Page::Printers, "imprimir papel cups"),
    ];
    let g = sheet.group("Secciones");
    for (page, name, _) in Page::ALL {
        let words = ALSO.iter().find(|(p, _)| *p == page).map_or("", |(_, w)| w);
        if sheet.wants(&[name, words]) {
            g.found(name, "", "Ir", move |me| me.go(page));
        }
    }
}
