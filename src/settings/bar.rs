//! "Barra de tareas": its parts, to drag from one place to another, and its measures.

use super::rows::{Sheet, Unit};
use super::{Settings, Then};
use crate::liquid_glass::{DockSectionsConfig, DockVisibility, SectionMode};
use crate::ui;
use gtk4::gdk;
use gtk4::prelude::*;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Launcher,
    Tasks,
    Tray,
    System,
    Clipboard,
    Tools,
    Widgets,
    Clock,
    Settings,
    Desktop,
}

impl Part {
    /// In the order of the taskbar.
    const ALL: [Part; 10] = [
        Part::Launcher,
        Part::Tasks,
        Part::Tray,
        Part::System,
        Part::Clipboard,
        Part::Tools,
        Part::Widgets,
        Part::Clock,
        Part::Settings,
        Part::Desktop,
    ];

    /// Its name, its icon and what it is.
    fn face(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Part::Launcher => ("Inicio", "view-app-grid-symbolic", "Abre el cajón de apps"),
            Part::Tasks => ("Apps", "window-symbolic", "Las fijadas y las que están abiertas"),
            Part::Tray => ("Segundo plano", "application-menu-symbolic", "Apps que siguen abiertas sin ventana"),
            Part::System => ("Sistema", "network-wireless-signal-good-symbolic", "Red, sonido, Bluetooth, batería y avisos"),
            Part::Clipboard => ("Portapapeles", "edit-paste-symbolic", "Lo último que copiaste"),
            Part::Tools => ("Herramientas", "camera-photo-symbolic", "Capturas, grabar y plugins"),
            Part::Widgets => ("Widgets", "widget-alternatives-symbolic", "Para poner en el escritorio"),
            Part::Clock => ("Reloj", "clock-symbolic", "La hora, el calendario y las alarmas"),
            Part::Settings => ("Ajustes", "configure-symbolic", "Abre esta ventana"),
            Part::Desktop => ("Ver escritorio", "user-desktop-symbolic", "El botón de la orilla derecha"),
        }
    }

    fn mode(self, d: &mut DockSectionsConfig) -> Option<&mut SectionMode> {
        Some(match self {
            Part::Launcher => &mut d.launcher_mode,
            Part::Tasks => return None,
            Part::Tray => &mut d.tray_mode,
            Part::System => &mut d.sys_mode,
            Part::Clipboard => &mut d.clipboard_mode,
            Part::Tools => &mut d.tools_mode,
            Part::Widgets => &mut d.widgets_mode,
            Part::Clock => &mut d.clock_mode,
            Part::Settings => &mut d.settings_mode,
            Part::Desktop => &mut d.show_desktop_mode,
        })
    }

    /// Where it is, and in how many of its places it can be.
    fn place(self, d: &DockSectionsConfig) -> SectionMode {
        self.mode(&mut d.clone()).map_or(SectionMode::Visible, |m| *m)
    }

    fn can_be(self, mode: SectionMode) -> bool {
        match self {
            Part::Tasks => mode == SectionMode::Visible,
            Part::Desktop => mode != SectionMode::Collapsed,
            _ => true,
        }
    }

    /// Its size, and the biggest and smallest that make sense.
    fn scale(self, d: &mut DockSectionsConfig) -> Option<(&mut f32, f64, f64)> {
        Some(match self {
            Part::Launcher => (&mut d.launcher_scale, 0.65, 1.35),
            Part::Tasks => (&mut d.tasks_scale, 0.70, 1.40),
            Part::Tray => (&mut d.tray_scale, 0.60, 1.35),
            Part::System => (&mut d.sys_scale, 0.65, 1.35),
            Part::Clipboard | Part::Tools => (&mut d.clipboard_scale, 0.65, 1.35),
            Part::Widgets => (&mut d.widgets_scale, 0.65, 1.35),
            Part::Clock => (&mut d.clock_scale, 0.70, 1.35),
            Part::Settings => (&mut d.settings_scale, 0.65, 1.35),
            Part::Desktop => return None,
        })
    }
}

const PLACES: [(SectionMode, &str, &str); 3] = [
    (SectionMode::Visible, "En la barra", "En la barra"),
    (SectionMode::Collapsed, "En la pestañita", "En la pestañita ▴"),
    (SectionMode::Hidden, "Oculto", "Ocultos"),
];

pub fn fill(sheet: &Sheet) {
    let ui = &sheet.ui;
    let (c, screen_w) = {
        let st = ui.state.borrow();
        (st.config.clone(), st.screen_w as f64)
    };
    let d = &c.dock_sections;
    let chosen = ui.part.get();

    let places = ui::vbox(8);
    places.add_css_class("set-places");
    let away = ui::hbox(8);
    away.set_homogeneous(true);
    for (mode, _, title) in PLACES {
        let place = place(ui, mode, title, d, chosen);
        if mode == SectionMode::Visible { places.append(&place) } else { away.append(&place) }
    }
    places.append(&away);
    sheet.piece(&places);
    sheet.note("Arrastra cada parte adonde la quieras, o tócala para ver sus opciones.");

    // In a search, the options of every part
    let one = [chosen];
    for part in if sheet.searching() { &Part::ALL[..] } else { &one[..] } {
        options(sheet, *part, d);
    }

    let g = sheet.group("Acomodos listos");
    let presets = super::rows::buttons(
        ui,
        vec![
            ("Todo para las apps", Box::new(|me| use_preset(me, compact()))),
            ("Equilibrada", Box::new(|me| use_preset(me, DockSectionsConfig::default()))),
            ("Lo mínimo", Box::new(|me| use_preset(me, minimal()))),
        ],
    );
    g.row("Cambiar todo de una vez", "", &presets);

    let g = sheet.group("La barra");
    const WAYS: [(DockVisibility, &str); 3] =
        [(DockVisibility::Always, "Siempre visible"), (DockVisibility::Behind, "Detrás de las ventanas"), (DockVisibility::Hidden, "Se oculta sola")];
    g.pick("Se ve", "", &WAYS.map(|(_, name)| name), WAYS.iter().position(|(w, _)| *w == c.dock_visibility), |me, i| {
        me.change(Then::Layout, |c| c.dock_visibility = WAYS[i].0);
    });
    g.switch("Títulos de las ventanas", "El nombre junto al icono de las que están abiertas", c.show_window_titles, Then::Layout, |c, on| {
        c.show_window_titles = on;
    });
    g.slider("Tamaño de los iconos", "También cambia la altura", c.dock_icon_size, (18.0, 56.0, 1.0), Unit::Whole(" px"), Then::Layout, |c, v| {
        c.dock_icon_size = v.round() as i32;
    });
    g.slider("Espacio alrededor de los iconos", "", c.dock_padding, (2.0, 18.0, 1.0), Unit::Whole(" px"), Then::Layout, |c, v| {
        c.dock_padding = v.round() as i32;
    });
    let widths = [0.0, (screen_w * 0.7).round(), screen_w];
    let now = widths.iter().position(|w| *w == c.dock_width as f64);
    g.pick("Ancho", "", &["Automático", "70 %", "Toda la pantalla"], now, move |me, i| {
        me.change(Then::Layout, |c| c.dock_width = widths[i] as i32);
        me.refill();
    });
    g.slider("Ancho exacto", "", c.dock_width, (0.0, screen_w, 1.0), Unit::Auto, Then::Layout, |c, v| c.dock_width = v.round() as i32);
    g.slider("Separación de la orilla", "", c.dock_margin_bottom, (0.0, 48.0, 1.0), Unit::Whole(" px"), Then::Layout, |c, v| {
        c.dock_margin_bottom = v.round() as i32;
    });
}

/// One of the places with the parts that are in it.
fn place(ui: &Rc<Settings>, mode: SectionMode, title: &str, d: &DockSectionsConfig, chosen: Part) -> gtk4::Box {
    let row = ui::vbox(2);
    row.add_css_class("set-place");
    if mode == SectionMode::Visible {
        row.add_css_class("set-place-bar");
    }
    row.append(&ui::label(title, "p-detail"));
    let parts = gtk4::FlowBox::new();
    parts.set_selection_mode(gtk4::SelectionMode::None);
    parts.set_max_children_per_line(10);
    parts.set_min_children_per_line(3);
    parts.set_column_spacing(2);
    parts.set_hexpand(true);
    parts.set_halign(gtk4::Align::Start);
    for (i, part) in Part::ALL.into_iter().enumerate().filter(|(_, p)| p.place(d) == mode) {
        let (name, icon, _) = part.face();
        let b = gtk4::Button::new();
        b.add_css_class("set-part");
        if part == chosen {
            b.add_css_class("ctl-chosen");
        }
        let inside = ui::vbox(4);
        inside.append(&ui::icon(icon, 20));
        inside.append(&gtk4::Label::new(Some(name)));
        b.set_child(Some(&inside));
        ui.when_clicked(&b, move |me| {
            me.part.set(part);
            me.refill();
        });
        if part != Part::Tasks {
            let drag = gtk4::DragSource::new();
            drag.set_actions(gdk::DragAction::MOVE);
            // Before the button takes the click
            drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let held = b.downgrade();
            drag.connect_prepare(move |g, x, y| {
                g.set_icon(Some(&gtk4::WidgetPaintable::new(Some(&held.upgrade()?)).current_image()), x as i32, y as i32);
                Some(gdk::ContentProvider::for_value(&(i as u32).to_value()))
            });
            b.add_controller(drag);
        }
        parts.insert(&b, -1);
    }
    row.append(&parts);

    let drop = gtk4::DropTarget::new(u32::static_type(), gdk::DragAction::MOVE);
    let me = Rc::downgrade(ui);
    drop.connect_drop(move |_, what, _, _| {
        let part = what.get::<u32>().ok().and_then(|i| Part::ALL.get(i as usize)).copied();
        let (Some(me), Some(part)) = (me.upgrade(), part.filter(|p| p.can_be(mode))) else {
            return false;
        };
        me.part.set(part);
        put(&me, part, mode);
        true
    });
    row.add_controller(drop);
    row
}

fn put(me: &Rc<Settings>, part: Part, mode: SectionMode) {
    me.change(Then::Layout, |c| {
        if let Some(m) = part.mode(&mut c.dock_sections) {
            *m = mode;
        }
    });
    me.refill();
}

fn options(sheet: &Sheet, part: Part, d: &DockSectionsConfig) {
    let (name, _, what) = part.face();
    let g = sheet.group(name);
    let place = part.place(d);
    let places: Vec<_> = PLACES.into_iter().filter(|(m, ..)| part.can_be(*m)).collect();
    if places.len() > 1 {
        let names: Vec<_> = places.iter().map(|(_, one, _)| *one).collect();
        let now = places.iter().position(|(m, ..)| *m == place);
        g.pick("Dónde va", what, &names, now, move |me, i| put(me, part, places[i].0));
    }
    if part == Part::Tasks {
        g.slider("Espacio en la barra", "Lo demás se queda con el resto", d.tasks_share_pct, (35.0, 92.0, 1.0), Unit::Whole(" %"), Then::Layout, |c, v| {
            c.dock_sections.tasks_share_pct = v.round() as i32;
        });
    }
    if place != SectionMode::Visible {
        return;
    }
    if let Some((scale, min, max)) = part.scale(&mut d.clone()) {
        // They are drawn with the same one
        let detail = match part {
            Part::Clipboard => "El mismo de Herramientas",
            Part::Tools => "El mismo del Portapapeles",
            _ => "",
        };
        g.slider("Tamaño", detail, *scale, (min, max, 0.01), Unit::Percent, Then::Layout, move |c, v| {
            if let Some((scale, ..)) = part.scale(&mut c.dock_sections) {
                *scale = v as f32;
            }
        });
    }
    match part {
        Part::Tray => {
            const MOST: [&str; 9] = ["Todos", "1", "2", "3", "4", "5", "6", "7", "8"];
            g.list("Cuántos iconos", "Los demás van a la pestañita", &MOST, d.tray_max_inline.clamp(0, 8) as usize, |me, i| {
                me.change(Then::Layout, |c| c.dock_sections.tray_max_inline = i as i32);
            });
        }
        Part::System => g.switch("Porcentaje de la batería", "", d.sys_show_bat_text, Then::Layout, |c, on| c.dock_sections.sys_show_bat_text = on),
        Part::Clock => g.switch("Fecha debajo de la hora", "", d.clock_show_date, Then::Layout, |c, on| c.dock_sections.clock_show_date = on),
        _ => {}
    }
}

fn use_preset(me: &Rc<Settings>, d: DockSectionsConfig) {
    me.change(Then::Layout, |c| c.dock_sections = d);
    me.refill();
}

fn compact() -> DockSectionsConfig {
    DockSectionsConfig {
        launcher_scale: 0.85,
        tasks_share_pct: 82,
        tasks_scale: 1.05,
        tray_scale: 0.80,
        sys_mode: SectionMode::Visible,
        sys_scale: 0.82,
        sys_show_bat_text: false,
        widgets_mode: SectionMode::Collapsed,
        widgets_scale: 0.85,
        clock_scale: 0.85,
        clock_show_date: false,
        settings_scale: 0.85,
        clipboard_scale: 0.85,
        ..DockSectionsConfig::default()
    }
}

fn minimal() -> DockSectionsConfig {
    DockSectionsConfig {
        launcher_mode: SectionMode::Collapsed,
        launcher_scale: 0.90,
        tasks_share_pct: 88,
        tasks_scale: 1.05,
        tray_scale: 0.85,
        sys_scale: 0.85,
        sys_show_bat_text: false,
        widgets_mode: SectionMode::Collapsed,
        widgets_scale: 0.85,
        clock_scale: 0.85,
        clock_show_date: false,
        settings_mode: SectionMode::Collapsed,
        settings_scale: 0.85,
        clipboard_mode: SectionMode::Collapsed,
        tools_mode: SectionMode::Collapsed,
        clipboard_scale: 0.85,
        ..DockSectionsConfig::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_knows_its_place() {
        let mut d = DockSectionsConfig::default();
        for part in Part::ALL {
            for (mode, ..) in PLACES.into_iter().filter(|(m, ..)| part.can_be(*m)) {
                if let Some(m) = part.mode(&mut d) {
                    *m = mode;
                }
                assert_eq!(part.place(&d), mode, "{part:?}");
            }
        }
        assert_eq!(compact().tray_mode, SectionMode::Collapsed);
        assert_eq!(minimal().clock_mode, SectionMode::Visible);
    }
}
