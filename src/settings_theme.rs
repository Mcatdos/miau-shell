//! "Colores y temas" section of the settings window.

use crate::state::{notify_layout_change, notify_visual_change, schedule_config_save, SharedState};
use crate::theme::{Rgb, Theme};
use gtk4::prelude::*;
use std::rc::Rc;

/// `rebuild` redraws the whole settings page (another theme changes every control here).
pub fn build(state: &SharedState, preview: &gtk4::DrawingArea, rebuild: Rc<dyn Fn()>) -> gtk4::Box {
    let col = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let (theme, from_wall, saved, opacity) = {
        let st = state.borrow();
        (
            st.config.theme.clone(),
            st.config.theme_from_wallpaper,
            st.config.saved_themes.clone(),
            st.config.live_passthrough_alpha,
        )
    };

    // Applies an edit at once, everywhere
    let edit = {
        let (state, preview) = (state.clone(), preview.clone());
        move |change: &dyn Fn(&mut crate::liquid_glass::ShellConfig)| {
            change(&mut state.borrow_mut().config);
            schedule_config_save(&state);
            notify_visual_change(&state);
            preview.queue_draw();
        }
    };

    // Themes
    let grid = gtk4::FlowBox::new();
    grid.set_selection_mode(gtk4::SelectionMode::None);
    grid.set_max_children_per_line(4);
    grid.set_column_spacing(6);
    grid.set_row_spacing(6);
    grid.set_homogeneous(true);
    let builtin = Theme::presets().into_iter().map(|t| (t, None));
    let own = saved.into_iter().enumerate().map(|(i, t)| (t, Some(i)));
    for (t, saved_index) in builtin.chain(own) {
        let card = gtk4::Overlay::new();
        let btn = gtk4::Button::new();
        btn.add_css_class("theme-chip");
        if t.looks_like(&theme) {
            btn.add_css_class("theme-chip-on");
        }
        let inner = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let swatch = swatch(&t);
        swatch.set_halign(gtk4::Align::Center);
        inner.append(&swatch);
        let name = gtk4::Label::new(Some(&t.name));
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        name.set_max_width_chars(12);
        inner.append(&name);
        btn.set_child(Some(&inner));
        card.set_child(Some(&btn));

        let (st, reb) = (state.clone(), rebuild.clone());
        btn.connect_clicked(move |_| {
            {
                let mut s = st.borrow_mut();
                s.config.theme = t.clone();
                s.config.theme_from_wallpaper = false;
            }
            schedule_config_save(&st);
            // The taskbar shape depends on the corner radius
            notify_layout_change(&st);
            notify_visual_change(&st);
            reb();
        });
        if let Some(index) = saved_index {
            let del = gtk4::Button::from_icon_name("window-close-symbolic");
            del.add_css_class("theme-chip-del");
            del.set_tooltip_text(Some("Borrar este tema"));
            del.set_halign(gtk4::Align::End);
            del.set_valign(gtk4::Align::Start);
            let (st, reb) = (state.clone(), rebuild.clone());
            del.connect_clicked(move |_| {
                {
                    let mut s = st.borrow_mut();
                    if index < s.config.saved_themes.len() {
                        s.config.saved_themes.remove(index);
                    }
                }
                schedule_config_save(&st);
                reb();
            });
            card.add_overlay(&del);
        }
        grid.insert(&card, -1);
    }
    col.append(&grid);

    // From the wallpaper
    let row = row("Usar los colores del fondo de pantalla");
    let sw = gtk4::Switch::new();
    sw.set_active(from_wall);
    sw.set_valign(gtk4::Align::Center);
    {
        let (st, reb) = (state.clone(), rebuild.clone());
        sw.connect_state_set(move |_, on| {
            {
                let mut s = st.borrow_mut();
                s.config.theme_from_wallpaper = on;
                s.follow_wallpaper_colors();
            }
            schedule_config_save(&st);
            notify_visual_change(&st);
            let reb = reb.clone();
            gtk4::glib::idle_add_local_once(move || reb());
            gtk4::glib::Propagation::Proceed
        });
    }
    row.append(&sw);
    col.append(&row);

    // Single colors
    type Field = fn(&mut Theme) -> &mut Rgb;
    let fields: [(&str, &str, Rgb, bool, Field); 4] = [
        ("Acento", "Botones activos, deslizadores e indicadores", theme.accent, true, |t| &mut t.accent),
        ("Tinte del cristal", "Color de la barra, los paneles y los widgets", theme.tint, true, |t| &mut t.tint),
        ("Texto e iconos", "En modo claro se oscurece solo si hace falta", theme.text, false, |t| &mut t.text),
        ("Bordes y reflejos", "Contorno de los paneles y brillo del canto", theme.edge, false, |t| &mut t.edge),
    ];
    for (label, hint, color, from_picture, field) in fields {
        let row = self::row(label);
        row.set_tooltip_text(Some(hint));
        let dialog = gtk4::ColorDialog::builder().title(label).with_alpha(false).build();
        let picker = gtk4::ColorDialogButton::new(Some(dialog));
        picker.set_rgba(&color.to_rgba());
        picker.set_valign(gtk4::Align::Center);
        let edit = edit.clone();
        picker.connect_rgba_notify(move |b| {
            let picked = Rgb::from_rgba(&b.rgba());
            edit(&|c| {
                *field(&mut c.theme) = picked;
                // Choosing it by hand wins over the wallpaper
                c.theme_from_wallpaper &= !from_picture;
            });
        });
        row.append(&picker);
        col.append(&row);
    }

    let e = edit.clone();
    slider(&col, "Opacidad del cristal", opacity, (0.02, 0.92), move |v| {
        e(&|c| c.live_passthrough_alpha = v);
    });
    let e = edit.clone();
    slider(&col, "Línea del borde", theme.edge_strength, (0.0, 1.0), move |v| {
        e(&|c| c.theme.edge_strength = v);
    });
    let (e, st) = (edit, state.clone());
    slider(&col, "Redondeo de las esquinas", theme.roundness, (0.0, 1.5), move |v| {
        e(&|c| c.theme.roundness = v);
        notify_layout_change(&st);
    });

    // Save the current look
    let save_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    save_row.set_margin_top(8);
    let name = gtk4::Entry::new();
    name.set_placeholder_text(Some("Nombre del tema"));
    name.set_max_length(24);
    name.set_hexpand(true);
    let save = gtk4::Button::with_label("Guardar tema");
    save.set_sensitive(false);
    {
        let save = save.clone();
        name.connect_changed(move |n| save.set_sensitive(!n.text().trim().is_empty()));
    }
    let store = {
        let (st, name) = (state.clone(), name.clone());
        Rc::new(move || {
            let title = name.text().trim().to_string();
            if title.is_empty() {
                return;
            }
            {
                let mut s = st.borrow_mut();
                s.config.theme.name = title.clone();
                let theme = s.config.theme.clone();
                // Saving with a name that exists updates that theme
                match s.config.saved_themes.iter_mut().find(|t| t.name == title) {
                    Some(t) => *t = theme,
                    None => s.config.saved_themes.push(theme),
                }
            }
            schedule_config_save(&st);
            rebuild();
        })
    };
    {
        let store = store.clone();
        name.connect_activate(move |_| store());
    }
    save.connect_clicked(move |_| store());
    save_row.append(&name);
    save_row.append(&save);
    col.append(&save_row);
    col
}

fn row(label: &str) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    row.set_margin_top(4);
    let lbl = gtk4::Label::new(Some(label));
    lbl.set_halign(gtk4::Align::Start);
    lbl.set_hexpand(true);
    row.append(&lbl);
    row
}

fn slider(col: &gtk4::Box, label: &str, value: f32, range: (f64, f64), on_change: impl Fn(f32) + 'static) {
    let percent = |v: f64| format!("{} %", (v * 100.0).round() as i32);
    let head = row(label);
    let shown = gtk4::Label::new(Some(&percent(value as f64)));
    shown.add_css_class("settings-value");
    head.append(&shown);
    col.append(&head);
    let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, range.0, range.1, 0.01);
    scale.set_draw_value(false);
    scale.set_value(value as f64);
    scale.connect_value_changed(move |s| {
        shown.set_text(&percent(s.value()));
        on_change(s.value() as f32);
    });
    col.append(&scale);
}

/// Glass tint with the accent and the text color on it.
fn swatch(t: &Theme) -> gtk4::DrawingArea {
    let area = gtk4::DrawingArea::new();
    area.set_content_width(64);
    area.set_content_height(30);
    let (tint, accent, text) = (t.tint.to_f32(), t.accent.to_f32(), t.text.to_f32());
    area.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let paint = |c: [f32; 3]| cr.set_source_rgb(c[0] as f64, c[1] as f64, c[2] as f64);
        let pill = |x: f64, y: f64, w: f64, h: f64| {
            let r = h.min(w) * 0.5;
            use std::f64::consts::FRAC_PI_2;
            cr.new_sub_path();
            cr.arc(x + w - r, y + r, r, -FRAC_PI_2, FRAC_PI_2);
            cr.arc(x + r, y + r, r, FRAC_PI_2, 3.0 * FRAC_PI_2);
            cr.close_path();
            let _ = cr.fill();
        };
        paint(tint);
        pill(0.0, 0.0, w, h);
        paint(accent);
        pill(8.0, h * 0.5 - 7.0, 14.0, 14.0);
        paint(text);
        pill(28.0, h * 0.5 - 5.0, w - 42.0, 3.5);
        pill(28.0, h * 0.5 + 2.0, w - 52.0, 3.5);
    });
    area
}
