//! The settings, and the themes: choosing, installing, copying one to change it and removing it.

use super::super::pad::Act;
use super::super::page::{text, Choices, Page};
use super::super::theme::{self, Theme};
use super::super::veil::Clip;
use super::super::window::Tv;
use crate::ui::{hbox, vbox};
use gtk4::gdk;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub struct Settings {
    tv: Tv,
    root: gtk4::Box,
    list: Choices,
}

fn screen(title: &str) -> (gtk4::Box, Choices) {
    let root = vbox(0);
    root.add_css_class("page");
    root.set_halign(gtk4::Align::Center);
    root.append(&text(title, "title"));
    let list = Choices::new(false);
    root.append(&list.root());
    (root, list)
}

fn yes(on: bool) -> &'static str {
    if on { "Sí" } else { "No" }
}

impl Settings {
    pub fn new(tv: &Tv) -> Rc<Self> {
        let (root, list) = screen("Configuración");
        let me = Rc::new(Self { tv: tv.clone(), root, list });
        me.refresh();
        me
    }

    /// Outputs there are, after the one that is chosen by itself.
    fn screens(&self) -> Vec<String> {
        let monitors = WidgetExt::display(self.tv.win()).monitors();
        let names = (0..monitors.n_items()).filter_map(|n| monitors.item(n).and_downcast::<gdk::Monitor>()).filter_map(|m| m.connector().map(|c| c.to_string()));
        std::iter::once(String::new()).chain(names).collect()
    }
}

impl Page for Settings {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn act(&self, act: Act) -> bool {
        self.list.act(act)
    }

    fn hints(&self) -> Vec<(Act, &'static str)> {
        vec![(Act::Ok, "Cambiar"), (Act::Back, "Atrás")]
    }

    fn title(&self) -> String {
        "Configuración".into()
    }

    fn refresh(&self) {
        let at = self.list.at();
        self.list.clear();
        let config = self.tv.config();
        self.list.heading("Aspecto");
        {
            let tv = self.tv.clone();
            self.list.add("palette", "Temas", &self.tv.theme().name, move || tv.push(Themes::new(&tv)));
        }
        {
            let tv = self.tv.clone();
            self.list.add("film", "Animación de entrada y de salida", yes(config.hello), move || {
                tv.set_config(|c| c.hello = !c.hello);
                tv.refresh();
            });
        }
        {
            let tv = self.tv.clone();
            self.list.add("film", "Animación al abrir y cerrar un juego", yes(config.clips), move || {
                tv.set_config(|c| c.clips = !c.clips);
                tv.refresh();
            });
        }
        {
            let tv = self.tv.clone();
            self.list.add("folder", "Usar mis animaciones", "Para todos los temas", move || {
                let folder = theme::folder();
                let _ = std::fs::create_dir_all(&folder);
                crate::apps::show_folder(&folder.to_string_lossy());
                tv.say("Pon ahí inicio, juego, regreso, salida, cargando o elegido, en .webp");
            });
        }
        {
            let tv = self.tv.clone();
            self.list.add("play", "Ver las animaciones", "", move || tv.rehearse(Clip::ALL.to_vec()));
        }
        self.list.heading("Pantalla");
        {
            let (tv, screens) = (self.tv.clone(), self.screens());
            let shown = if config.screen.is_empty() { "La que esté en uso".to_string() } else { config.screen.clone() };
            self.list.add_turn("screen", "Abrir en", &shown, move |by| {
                let now = tv.config().screen;
                let at = screens.iter().position(|s| *s == now).unwrap_or(0) as i32;
                let next = (at + if by == 0 { 1 } else { by }).rem_euclid(screens.len() as i32) as usize;
                tv.set_config(|c| c.screen = screens[next].clone());
                tv.go_to_screen();
                tv.refresh();
            });
        }
        self.list.go(at);
    }
}

pub struct Themes {
    tv: Tv,
    root: gtk4::Box,
    list: Choices,
    all: RefCell<Vec<Theme>>,
}

impl Themes {
    fn new(tv: &Tv) -> Rc<Self> {
        let (root, list) = screen("Temas");
        let me = Rc::new(Self { tv: tv.clone(), root, list, all: RefCell::default() });
        me.refresh();
        let now = tv.theme().id.clone();
        let at = me.all.borrow().iter().position(|t| t.id == now).unwrap_or(0);
        me.list.go(at);
        me
    }

    fn chosen(&self) -> Option<Theme> {
        self.all.borrow().get(self.list.at()).cloned()
    }
}

/// How a theme looks, in five spots.
fn swatches(t: &Theme) -> gtk4::DrawingArea {
    let area = gtk4::DrawingArea::new();
    area.add_css_class("swatches");
    area.set_valign(gtk4::Align::Center);
    let c = &t.colors;
    let colors = [c.ground, c.ground2, c.panel, c.accent, c.focus].map(|c| c.to_rgba());
    area.set_draw_func(move |_, cr, w, h| {
        let (r, step) = (h as f64 / 2.0, (w as f64 - h as f64) / (colors.len() - 1) as f64);
        for (n, c) in colors.iter().enumerate() {
            let x = r + n as f64 * step;
            cr.arc(x, r, r - 1.0, 0.0, std::f64::consts::TAU);
            cr.set_source_rgb(c.red() as f64, c.green() as f64, c.blue() as f64);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.5);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        }
    });
    area
}

impl Page for Themes {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn act(&self, act: Act) -> bool {
        let theme = self.chosen();
        match (act, theme) {
            (Act::Extra, Some(t)) => match theme::duplicate(&t) {
                Ok(folder) => {
                    self.tv.use_theme(&folder.file_name().unwrap_or_default().to_string_lossy());
                    crate::apps::show_folder(&folder.to_string_lossy());
                    self.tv.say("Es tuyo: lo que cambies en esa carpeta se ve al guardar");
                }
                Err(why) => self.tv.say(&why),
            },
            (Act::Star, Some(t)) => match theme::remove(&t) {
                Ok(()) => {
                    self.tv.say(&format!("Tema {} quitado", t.name));
                    if self.tv.theme().id == t.id {
                        self.tv.use_theme(theme::USUAL);
                    } else {
                        self.refresh();
                    }
                }
                Err(why) => self.tv.say(&why),
            },
            (act, _) => return self.list.act(act),
        }
        true
    }

    fn hints(&self) -> Vec<(Act, &'static str)> {
        let mut all = vec![(Act::Extra, "Hacer uno a partir de este"), (Act::Ok, "Usar"), (Act::Back, "Atrás")];
        if self.chosen().is_some_and(|t| t.folder.is_some()) {
            all.insert(0, (Act::Star, "Quitar"));
        }
        if self.chosen().is_none() {
            all.remove(0);
        }
        all
    }

    fn title(&self) -> String {
        "Temas".into()
    }

    fn refresh(&self) {
        let at = self.list.at();
        self.list.clear();
        let (all, now) = (theme::all(), self.tv.theme().id.clone());
        for t in &all {
            let row = hbox(0);
            row.add_css_class("choice");
            row.append(&swatches(t));
            let names = vbox(0);
            names.set_hexpand(true);
            names.append(&text(&t.name, "choice-name"));
            let about = if t.folder.is_some() && !t.author.is_empty() { format!("{}  ·  de {}", t.about, t.author) } else { t.about.clone() };
            let about = text(&about, "choice-about");
            about.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            names.append(&about);
            row.append(&names);
            row.append(&text(if t.id == now { "En uso" } else { "" }, "choice-detail"));
            let (tv, id) = (self.tv.clone(), t.id.clone());
            self.list.add_face(&row, move || tv.use_theme(&id));
        }
        *self.all.borrow_mut() = all;
        let found = theme::downloaded();
        self.list.heading("Instalar");
        for file in &found {
            let (tv, file) = (self.tv.clone(), file.clone());
            let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            self.list.add("download", &name, "En Descargas", move || tv.install_theme(&file));
        }
        if found.is_empty() {
            let tv = self.tv.clone();
            self.list.add("download", "Instalar un tema", ".miautema", move || {
                tv.say("Descarga un .miautema y aparecerá aquí, o suéltalo en esta ventana");
            });
        }
        self.list.go(at);
    }
}
