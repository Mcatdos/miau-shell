//! "Apariencia": themes and colors.

use super::rows::{Sheet, Unit};
use super::{Settings, Then};
use crate::state;
use crate::theme::{Rgb, Theme};
use crate::ui;
use gtk4::gdk;
use gtk4::prelude::*;
use std::rc::Rc;

const CARD: (i32, i32) = (148, 84);

pub fn fill(sheet: &Sheet) {
    let ui = &sheet.ui;
    let (theme, from_wall, saved, opacity, dark) = {
        let st = ui.state.borrow();
        let c = &st.config;
        (c.theme.clone(), c.theme_from_wallpaper, c.saved_themes.clone(), c.live_passthrough_alpha, c.dark)
    };

    let grid = gtk4::FlowBox::new();
    grid.add_css_class("set-cards");
    grid.set_selection_mode(gtk4::SelectionMode::None);
    grid.set_max_children_per_line(8);
    grid.set_column_spacing(10);
    grid.set_row_spacing(10);
    grid.set_halign(gtk4::Align::Start);
    let picture = {
        let st = ui.state.borrow();
        let small = crate::wallpaper::scale_shared_buf(&st.backdrop.sharp, CARD.0 as u32, CARD.1 as u32);
        state::rgb_buf_to_texture(small)
    };
    let builtin = Theme::presets().into_iter().map(|t| (t, None));
    let own = saved.into_iter().enumerate().map(|(i, t)| (t, Some(i)));
    for (t, own) in builtin.chain(own) {
        grid.insert(&card(ui, t, own, &theme, dark, picture.upcast_ref()), -1);
    }
    sheet.piece(&grid);

    let g = sheet.group("");
    g.pick("Modo", "", &["Oscuro", "Claro"], Some(!dark as usize), |me, i| {
        me.change(Then::Look, |c| c.dark = i == 0);
        me.refill();
    });
    g.toggle("Tomar los colores del fondo de pantalla", "El acento y el tinte cambian junto con él", from_wall, |me, on| {
        {
            let mut s = me.state.borrow_mut();
            s.config.theme_from_wallpaper = on;
            s.follow_wallpaper_colors();
        }
        me.tell(Then::Look);
        me.refill();
    });

    let g = sheet.group("Colores");
    type Field = fn(&mut Theme) -> &mut Rgb;
    let fields: [(&str, &str, Rgb, bool, Field); 4] = [
        ("Acento", "Botones activos, deslizadores e indicadores", theme.accent, true, |t| &mut t.accent),
        ("Tinte del cristal", "La barra, los paneles y los widgets", theme.tint, true, |t| &mut t.tint),
        ("Texto e iconos", "En modo claro se oscurece solo si hace falta", theme.text, false, |t| &mut t.text),
        ("Bordes y reflejos", "El contorno de los paneles y el brillo del canto", theme.edge, false, |t| &mut t.edge),
    ];
    for (name, detail, color, from_picture, field) in fields {
        let dialog = gtk4::ColorDialog::builder().title(name).with_alpha(false).build();
        let picker = gtk4::ColorDialogButton::new(Some(dialog));
        picker.set_rgba(&color.to_rgba());
        let me = Rc::downgrade(ui);
        picker.connect_rgba_notify(move |b| {
            let picked = Rgb::from_rgba(&b.rgba());
            if let Some(me) = me.upgrade() {
                me.change(Then::Look, |c| {
                    *field(&mut c.theme) = picked;
                    // Choosing it by hand wins over the wallpaper
                    c.theme_from_wallpaper &= !from_picture;
                });
            }
        });
        g.row(name, detail, &picker);
    }

    let g = sheet.group("Paneles");
    g.slider("Opacidad", "Cuánto tapa lo que hay detrás", opacity, (0.02, 0.92, 0.01), Unit::Percent, Then::Look, |c, v| {
        c.live_passthrough_alpha = v as f32;
    });
    g.slider("Línea del borde", "", theme.edge_strength, (0.0, 1.0, 0.01), Unit::Percent, Then::Look, |c, v| {
        c.theme.edge_strength = v as f32;
    });
    g.slider("Redondeo de las esquinas", "", theme.roundness, (0.0, 1.5, 0.01), Unit::Percent, Then::Layout, |c, v| {
        c.theme.roundness = v as f32;
    });

    let g = sheet.group("Guardar");
    let save = ui::hbox(8);
    let name = gtk4::Entry::new();
    name.add_css_class("p-entry");
    name.set_placeholder_text(Some("Nombre del tema"));
    name.set_max_length(24);
    let store = ui::text_button("Guardar");
    store.set_sensitive(false);
    {
        let store = store.clone();
        name.connect_changed(move |n| store.set_sensitive(!n.text().trim().is_empty()));
    }
    {
        let store = store.clone();
        name.connect_activate(move |_| store.emit_clicked());
    }
    {
        let name = name.clone();
        ui.when_clicked(&store, move |me| save_as(me, name.text().trim()));
    }
    save.append(&name);
    save.append(&store);
    g.row("Guardar como tema propio", "Con un nombre que ya existe, lo reemplaza", &save);
}

fn save_as(me: &Rc<Settings>, name: &str) {
    if name.is_empty() {
        return;
    }
    me.change(Then::Nothing, |c| {
        c.theme.name = name.into();
        let theme = c.theme.clone();
        match c.saved_themes.iter_mut().find(|t| t.name == name) {
            Some(t) => *t = theme,
            None => c.saved_themes.push(theme),
        }
    });
    me.refill();
}

/// A small desktop with the colors of the theme.
fn card(ui: &Rc<Settings>, t: Theme, own: Option<usize>, now: &Theme, dark: bool, picture: &gdk::Paintable) -> gtk4::Overlay {
    let desk = gtk4::Overlay::new();
    desk.add_css_class("set-picture");
    desk.set_overflow(gtk4::Overflow::Hidden);
    desk.set_size_request(CARD.0, CARD.1);
    let wall = gtk4::Picture::for_paintable(picture);
    wall.set_can_shrink(true);
    desk.set_child(Some(&wall));
    desk.add_overlay(&shell(&t, dark));

    let b = gtk4::Button::new();
    b.add_css_class("set-card");
    if t.looks_like(now) {
        b.add_css_class("set-card-on");
    }
    let inside = ui::vbox(6);
    inside.append(&desk);
    let name = ui::label(&t.name, "p-text");
    name.set_xalign(0.5);
    name.set_max_width_chars(12);
    inside.append(&name);
    b.set_child(Some(&inside));
    ui.when_clicked(&b, move |me| {
        me.change(Then::Layout, |c| {
            c.theme = t.clone();
            c.theme_from_wallpaper = false;
        });
        me.refill();
    });

    let card = gtk4::Overlay::new();
    card.set_child(Some(&b));
    if let Some(i) = own {
        let delete = ui::icon_button("window-close-symbolic", "Borrar este tema");
        delete.add_css_class("set-delete");
        delete.set_halign(gtk4::Align::End);
        delete.set_valign(gtk4::Align::Start);
        ui.when_clicked(&delete, move |me| {
            me.change(Then::Nothing, |c| {
                if i < c.saved_themes.len() {
                    c.saved_themes.remove(i);
                }
            });
            me.refill();
        });
        card.add_overlay(&delete);
    }
    card
}

/// A panel and the taskbar, drawn on the picture.
fn shell(t: &Theme, dark: bool) -> gtk4::DrawingArea {
    let area = gtk4::DrawingArea::new();
    let (glass, accent) = (t.glass(dark).to_f32(), t.accent.to_f32());
    let ink = if dark { t.text } else { Rgb(15, 23, 42) }.to_f32();
    let round = t.roundness as f64;
    area.set_draw_func(move |_, cr, w, h| {
        use std::f64::consts::{FRAC_PI_2, PI};
        let (w, h) = (w as f64, h as f64);
        let shape = |x: f64, y: f64, w: f64, h: f64, r: f64, c: [f32; 3], alpha: f64| {
            let r = r.min(h / 2.0).min(w / 2.0);
            cr.new_sub_path();
            cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
            cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
            cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
            cr.arc(x + r, y + r, r, PI, 3.0 * FRAC_PI_2);
            cr.close_path();
            cr.set_source_rgba(c[0] as f64, c[1] as f64, c[2] as f64, alpha);
            let _ = cr.fill();
        };
        // The panel
        shape(10.0, 9.0, 72.0, 42.0, 9.0 * round, glass, 0.88);
        shape(17.0, 16.0, 30.0, 4.0, 2.0, ink, 0.95);
        shape(17.0, 25.0, 46.0, 3.0, 1.5, ink, 0.45);
        shape(17.0, 38.0, 58.0, 4.0, 2.0, ink, 0.22);
        shape(17.0, 38.0, 34.0, 4.0, 2.0, accent, 1.0);
        // The taskbar
        let (bw, bh) = (w * 0.66, 16.0);
        let (x, y) = ((w - bw) / 2.0, h - bh - 6.0);
        shape(x, y, bw, bh, bh / 2.0 * round, glass, 0.88);
        for i in 0..5 {
            let c = if i == 1 { accent } else { ink };
            shape(x + 11.0 + i as f64 * 16.0, y + 5.0, 6.0, 6.0, 3.0, c, if i == 1 { 1.0 } else { 0.6 });
        }
    });
    area
}
