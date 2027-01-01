//! The screen of a game, and the one there is while it opens.

use super::super::games::{Game, Start};
use super::super::pad::Act;
use super::super::page::{sign, text, Choices, Page};
use super::super::veil::{looping, Clip};
use super::super::window::Tv;
use crate::ui::{hbox, vbox};
use gtk4::prelude::*;
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// The picture of the game with its title, in a widget. Without title, its name is written.
fn banner(tv: &Tv, game: &Rc<Game>, class: &str) -> gtk4::Overlay {
    let area = gtk4::Overlay::new();
    area.add_css_class(class);
    area.set_overflow(gtk4::Overflow::Hidden);
    let picture = gtk4::Picture::new();
    picture.set_content_fit(gtk4::ContentFit::Cover);
    picture.set_can_shrink(true);
    let low = hbox(0);
    low.add_css_class("banner-shade");
    let logo = gtk4::Picture::new();
    logo.set_content_fit(gtk4::ContentFit::Contain);
    logo.set_can_shrink(true);
    logo.add_css_class("logo");
    logo.set_halign(gtk4::Align::Start);
    logo.set_valign(gtk4::Align::End);
    let name = text(&game.name, "banner-name");
    name.set_halign(gtk4::Align::Start);
    name.set_valign(gtk4::Align::End);
    name.set_visible(game.art.logo.is_none());
    logo.set_visible(game.art.logo.is_some());
    // Its size is the one of the style, and not the one of the picture
    area.set_child(Some(&hbox(0)));
    area.add_overlay(&picture);
    area.add_overlay(&low);
    area.add_overlay(&logo);
    area.add_overlay(&name);
    let put = {
        let (tv, game) = (tv.clone(), game.clone());
        move || {
            let get = |file: Option<&std::path::PathBuf>, side| file.and_then(|f| tv.store().get(f, side)).map(|(t, _)| t);
            if picture.paintable().is_none() {
                if let Some(t) = get(game.art.hero.as_ref().or(game.art.wide.as_ref()), 1920) {
                    picture.set_paintable(Some(&t));
                }
            }
            if logo.paintable().is_none() {
                if let Some(t) = get(game.art.logo.as_ref(), 512) {
                    logo.set_paintable(Some(&t));
                }
            }
        }
    };
    put();
    let weak = area.downgrade();
    tv.store().connect_ready(move || {
        if weak.upgrade().is_some() {
            put();
        }
    });
    area
}

pub struct About {
    tv: Tv,
    game: RefCell<Rc<Game>>,
    root: gtk4::Box,
    data: gtk4::Box,
    buttons: Choices,
    star: gtk4::Label,
}

impl About {
    pub fn new(tv: &Tv, game: &Rc<Game>) -> Rc<Self> {
        let root = vbox(0);
        root.add_css_class("game");
        root.append(&banner(tv, game, "banner"));
        let buttons = Choices::new(true);
        let data = hbox(0);
        data.add_css_class("data");
        let me = Rc::new(Self { tv: tv.clone(), game: RefCell::new(game.clone()), root, data, buttons, star: text("", "wide-name") });

        let button = |icon: &str, label: &gtk4::Label, class: &str| {
            let b = hbox(0);
            b.add_css_class("wide");
            b.add_css_class(class);
            b.append(&sign(icon, "wide-icon"));
            b.append(label);
            b.set_valign(gtk4::Align::Center);
            b
        };
        let act = |run: fn(&Self)| {
            let weak = Rc::downgrade(&me);
            move || {
                if let Some(me) = weak.upgrade() {
                    run(&me);
                }
            }
        };
        me.buttons.add_face(&button("play", &text("Jugar", "wide-name"), "play"), act(|me| {
            let game = me.game.borrow().clone();
            me.tv.play(&game);
        }));
        me.buttons.add_face(
            &button("star", &me.star, "choice"),
            act(|me| {
                let game = me.game.borrow().clone();
                me.tv.toggle_favorite(&game);
            }),
        );
        if let Start::Steam(id) = game.start {
            if game.source == "Steam" {
                let tv = tv.clone();
                me.buttons.add_face(&button("gear", &text("Opciones en Steam", "wide-name"), "choice"), move || tv.show_steam(&format!("steam://gameproperties/{id}")));
            }
        }
        let bar = hbox(0);
        bar.add_css_class("bar");
        bar.append(&me.buttons.root());
        me.root.append(&bar);
        me.root.append(&me.data);
        me.refresh();
        me
    }
}

impl Page for About {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn act(&self, act: Act) -> bool {
        // Not borrowed while it is done: both end up in `refresh`, which changes it
        let game = self.game.borrow().clone();
        match act {
            Act::Star => self.tv.toggle_favorite(&game),
            Act::Extra => self.tv.play(&game),
            act => return self.buttons.act(act),
        }
        true
    }

    fn hints(&self) -> Vec<(Act, &'static str)> {
        vec![(Act::Ok, "Elegir"), (Act::Back, "Atrás")]
    }

    fn game(&self) -> Option<Rc<Game>> {
        Some(self.game.borrow().clone())
    }

    fn refresh(&self) {
        let id = self.game.borrow().id.clone();
        if let Some(now) = self.tv.games().into_iter().find(|g| g.id == id) {
            *self.game.borrow_mut() = now;
        }
        let game = self.game.borrow().clone();
        self.star.set_text(if self.tv.config().favorites.contains(&id) { "Quitar de favoritos" } else { "Agregar a favoritos" });
        crate::ui::clear(&self.data);
        let facts = [("Última sesión", game.last_time()), ("Tiempo de juego", game.played()), ("Ocupa", game.size()), ("Viene de", Some(game.source.to_string()))];
        for (name, what) in facts {
            if let Some(what) = what {
                let column = vbox(0);
                column.add_css_class("fact");
                column.append(&text(name, "fact-name"));
                column.append(&text(&what, "fact-value"));
                self.data.append(&column);
            }
        }
    }
}

/// Between asking for a game and its window.
pub struct Opening {
    tv: Tv,
    game: Rc<Game>,
    root: gtk4::Overlay,
}

impl Opening {
    pub fn new(tv: &Tv, game: &Rc<Game>) -> Rc<Self> {
        let root = gtk4::Overlay::new();
        let column = vbox(0);
        column.add_css_class("opening");
        column.set_halign(gtk4::Align::Center);
        column.set_valign(gtk4::Align::Center);
        column.append(&banner(tv, game, "opening-banner"));
        let waiting: gtk4::Widget = match looping(&tv.theme(), "cargando.webp") {
            Some(own) => {
                own.add_css_class("loading");
                own.upcast()
            }
            None => dots().upcast(),
        };
        waiting.set_halign(gtk4::Align::Center);
        column.append(&waiting);
        let words = text(&format!("Abriendo {}…", game.name), "title");
        words.set_xalign(0.5);
        column.append(&words);
        let of_steam = matches!(game.start, Start::Steam(_));
        let more = text(if of_steam { "Si Steam estaba cerrado puede tardar un poco" } else { "" }, "about");
        more.set_xalign(0.5);
        column.append(&more);
        root.set_child(Some(&column));
        let me = Rc::new(Self { tv: tv.clone(), game: game.clone(), root });
        // It goes away when the game has been in front and is not any more
        let (tv, weak, waited, behind) = (tv.clone(), Rc::downgrade(&me), Cell::new(0u32), Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(500), move || {
            let Some(me) = weak.upgrade().filter(|me| me.root.parent().is_some()) else { return glib::ControlFlow::Break };
            waited.set(waited.get() + 1);
            let here = tv.win().is_active();
            // The windows of Steam ask for the front for a moment, and are sent back
            behind.set(if here && behind.get() < 3 { 0 } else { behind.get() + 1 });
            let away = behind.get() >= 3;
            // It keeps its place, but it does not spend anything while the game is in front
            if waiting.is_child_visible() != here {
                waiting.set_child_visible(here);
                // It lost its place meanwhile, and nobody else would give it back
                waiting.queue_resize();
            }
            if waited.get() == 60 && !away {
                more.set_text(if of_steam { "Está tardando. Puede que Steam te esté preguntando algo: presiona X para verlo" } else { "Está tardando más de lo normal" });
            }
            // A launcher may close before its game opens
            let back = away && here && waited.get() > 30;
            if back && me.root.is_mapped() {
                let after = tv.clone();
                tv.show_clip(Clip::Back, move || {
                    after.back();
                });
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        me
    }
}

impl Page for Opening {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn act(&self, act: Act) -> bool {
        if act == Act::Extra && matches!(self.game.start, Start::Steam(_)) {
            self.tv.show_steam("steam://open/main");
        }
        // Not to open it twice
        !matches!(act, Act::Back)
    }

    fn hints(&self) -> Vec<(Act, &'static str)> {
        let mut all = vec![(Act::Back, "Volver")];
        if matches!(self.game.start, Start::Steam(_)) {
            all.insert(0, (Act::Extra, "Ver Steam"));
        }
        all
    }

    fn opening(&self) -> bool {
        true
    }

    fn game(&self) -> Option<Rc<Game>> {
        Some(self.game.clone())
    }
}

/// Three dots that jump.
fn dots() -> gtk4::Box {
    let row = hbox(0);
    row.add_css_class("dots");
    row.set_halign(gtk4::Align::Center);
    for n in 1..=3 {
        let dot = hbox(0);
        dot.add_css_class("dot");
        dot.add_css_class(&format!("dot{n}"));
        row.append(&dot);
    }
    row
}
