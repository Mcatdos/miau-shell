//! "Escritorio y fondo": the wallpaper and what is over it.

use crate::magnet::Pattern;
use super::rows::{buttons, Sheet};
use super::{Settings, Then};
use crate::slides::Slides;
use crate::state::{notify_visual_change, rgb_buf_to_texture};
use crate::ui;
use crate::wallpaper::scale_shared_buf;
use gtk4::gio;
use gtk4::prelude::*;
use std::path::PathBuf;
use std::rc::Rc;

pub fn fill(sheet: &Sheet) {
    let ui = &sheet.ui;
    let c = ui.state.borrow().config.clone();

    let top = ui::hbox(18);
    top.add_css_class("set-wall");
    let (picture, name) = {
        let st = ui.state.borrow();
        let wall = &st.backdrop.sharp;
        let h = 150;
        let w = (wall.w * h / wall.h.max(1)).clamp(100, 360);
        let picture = gtk4::Picture::for_paintable(&rgb_buf_to_texture(scale_shared_buf(wall, w, h)));
        picture.set_size_request(w as i32, h as i32);
        (picture, st.backdrop.source_label.clone())
    };
    picture.add_css_class("set-picture");
    picture.set_overflow(gtk4::Overflow::Hidden);
    picture.set_halign(gtk4::Align::Start);
    top.append(&picture);
    let side = ui::vbox(4);
    side.set_valign(gtk4::Align::Center);
    side.set_hexpand(true);
    let own = c.custom_wallpaper.is_some();
    side.append(&ui::label(name.rsplit('/').next().unwrap_or(&name), "p-name"));
    side.append(&ui::label(if own { "Elegido aquí" } else { "El mismo de KDE" }, "p-detail"));
    let mut choices: Vec<(&str, Box<dyn Fn(&Rc<Settings>)>)> = vec![("Elegir imagen…", Box::new(pick_wallpaper))];
    if own {
        choices.push(("Usar el de KDE", Box::new(|me| use_wallpaper(me, None))));
    }
    let choices = buttons(ui, choices);
    choices.set_margin_top(10);
    side.append(&choices);
    top.append(&side);
    sheet.piece(&top);

    let g = sheet.group("Fondo");
    const EVERY: [(u32, &str); 5] = [(0, "Nunca"), (10, "10 min"), (30, "30 min"), (60, "1 hora"), (1440, "1 día")];
    let minutes = c.wallpaper_slides.as_ref().map_or(0, |s| s.minutes);
    let now = EVERY.iter().position(|(m, _)| *m == minutes);
    g.pick("Cambiarlo solo", "Con las imágenes de una carpeta", &EVERY.map(|(_, name)| name), now, |me, i| {
        let minutes = EVERY[i].0;
        let folder = me.state.borrow().config.wallpaper_slides.as_ref().map(|s| s.folder.clone());
        match folder {
            Some(folder) if minutes > 0 => me.change(Then::Nothing, |c| c.wallpaper_slides = Some(Slides { folder, minutes })),
            None if minutes > 0 => return pick_folder(me, minutes),
            _ => me.change(Then::Nothing, |c| c.wallpaper_slides = None),
        }
        me.refill();
    });
    if let Some(s) = &c.wallpaper_slides {
        let minutes = s.minutes;
        g.button("Carpeta", &s.folder, "Otra…", move |me| pick_folder(me, minutes));
    }

    let g = sheet.group("Escritorio");
    g.switch("Fondo y widgets de miau-shell", "Apagado, no dibuja nada en el escritorio", c.desktop_enabled, Then::Look, |c, on| {
        c.desktop_enabled = on;
    });
    let g = sheet.group("Iconos");
    g.switch("Archivos de la carpeta Escritorio", "", c.desktop_icons, Then::Layout, |c, on| c.desktop_icons = on);
    g.list(
        "Puntitos para acomodarlos",
        "Arrastra con Ctrl presionado. La rueda o Alt cambian de patrón",
        &Pattern::ALL.map(|(_, name)| name),
        c.desktop_pattern.index(),
        |me, i| me.change(Then::Nothing, |c| c.desktop_pattern = Pattern::ALL[i].0),
    );
    g.switch("Usarlos siempre", "Sin presionar Ctrl. Entonces Ctrl los deja libres", c.desktop_snap, Then::Nothing, |c, on| c.desktop_snap = on);
    g.toggle("Papelera", "Para tirar archivos arrastrándolos. Clic derecho: vaciarla", crate::desktop_icons::has_bin(), |_, on| {
        crate::desktop_icons::put_bin(on);
    });
    const SIZES: [(i32, &str); 4] = [(32, "Chicos"), (48, "Medianos"), (64, "Grandes"), (80, "Enormes")];
    let now = SIZES.iter().position(|(px, _)| *px == c.desktop_icon_size);
    g.pick("Tamaño", "", &SIZES.map(|(_, name)| name), now, |me, i| me.change(Then::Layout, |c| c.desktop_icon_size = SIZES[i].0));
    let theme = ui.state.borrow().kde_icon_theme.clone();
    g.button("Tema de iconos", &format!("{theme}, el de KDE"), "Volver a leerlo", |me| {
        me.state.borrow_mut().reload_kde_icons();
        me.tell(Then::Layout);
        crate::state::notify_widgets_change(&me.state);
        me.refill();
    });
}

fn use_wallpaper(me: &Rc<Settings>, path: Option<PathBuf>) {
    {
        let mut s = me.state.borrow_mut();
        s.config.custom_wallpaper = path.map(|p| p.to_string_lossy().into_owned());
        s.config.save();
        s.reload_wallpaper();
    }
    me.tell(Then::Look);
    me.refill();
}

fn pick_wallpaper(me: &Rc<Settings>) {
    pick_picture(me, "Elegir el fondo de pantalla", |me, path| use_wallpaper(me, Some(path)));
}

/// Asks for a picture and gives it to `run`, if the window is still there.
pub fn pick_picture(me: &Rc<Settings>, title: &str, run: impl Fn(&Rc<Settings>, PathBuf) + 'static) {
    let filter = gtk4::FileFilter::new();
    filter.set_name(Some("Imágenes"));
    filter.add_mime_type("image/*");
    let dialog = gtk4::FileDialog::builder().title(title).default_filter(&filter).build();
    let weak = Rc::downgrade(me);
    dialog.open(Some(&me.win), gio::Cancellable::NONE, move |chosen| {
        if let (Some(me), Some(path)) = (weak.upgrade(), chosen.ok().and_then(|f| f.path())) {
            run(&me, path);
        }
    });
}

/// For one screen, or the general one again.
pub fn use_wallpaper_on(me: &Rc<Settings>, screen: &str, path: Option<PathBuf>) {
    me.state.borrow_mut().set_monitor_wallpaper(screen, path.map(|p| p.to_string_lossy().into_owned()));
    notify_visual_change(&me.state);
    me.refill();
}

fn pick_folder(me: &Rc<Settings>, minutes: u32) {
    let dialog = gtk4::FileDialog::builder().title("Carpeta con los fondos").build();
    let weak = Rc::downgrade(me);
    dialog.select_folder(Some(&me.win), gio::Cancellable::NONE, move |chosen| {
        let Some(me) = weak.upgrade() else { return };
        if let Some(folder) = chosen.ok().and_then(|f| f.path()) {
            let folder = folder.to_string_lossy().into_owned();
            me.change(Then::Nothing, |c| c.wallpaper_slides = Some(Slides { folder, minutes }));
            crate::slides::next(&me.state);
        }
        // Without one, it goes back to what it was
        me.refill();
    });
}
