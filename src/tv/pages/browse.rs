//! The start and the library: the games in groups, laid out as the theme says.

use super::super::games::Game;
use super::super::pad::Act;
use super::super::page::{sign, text, Page};
use super::super::stage::{Group, Stage};
use super::super::window::Tv;
use super::game::About;
use crate::ui::vbox;
use gtk4::prelude::*;
use std::rc::Rc;

/// How many in the groups of the start.
const FEW: usize = 14;

pub struct Browse {
    tv: Tv,
    library: bool,
    root: gtk4::Overlay,
    stage: Stage,
    nothing: gtk4::Box,
}

impl Browse {
    pub fn home(tv: &Tv) -> Rc<Self> {
        Self::new(tv, false)
    }

    pub fn library(tv: &Tv) -> Rc<Self> {
        Self::new(tv, true)
    }

    fn new(tv: &Tv, library: bool) -> Rc<Self> {
        let stage = Stage::new(tv.store());
        let root = gtk4::Overlay::new();
        root.set_child(Some(&stage));
        let nothing = vbox(0);
        nothing.set_halign(gtk4::Align::Center);
        nothing.set_valign(gtk4::Align::Center);
        nothing.append(&sign("pad", "nothing-icon"));
        nothing.append(&text("Todavía no hay juegos", "title"));
        nothing.append(&text("Aquí salen los de Steam y las apps de juegos que tengas instaladas", "about"));
        root.add_overlay(&nothing);
        let me = Rc::new(Self { tv: tv.clone(), library, root, stage, nothing });
        {
            let weak = Rc::downgrade(&me);
            // Their pictures arrive when they want
            tv.store().connect_ready(move || {
                if let Some(me) = weak.upgrade().filter(|me| me.stage.is_mapped()) {
                    me.stage.wake();
                }
            });
        }
        {
            let tv = tv.clone();
            me.stage.connect_changed(move || tv.look_again());
        }
        {
            let weak = Rc::downgrade(&me);
            me.stage.connect_open(move || {
                if let Some(me) = weak.upgrade() {
                    me.open();
                }
            });
        }
        me.refresh();
        me
    }

    fn open(&self) {
        if let Some(game) = self.stage.game() {
            self.tv.push(About::new(&self.tv, &game));
        }
    }
}

/// The groups of the start or of the library. The ones that are empty are not there.
fn groups(games: &[Rc<Game>], favorites: &[String], library: bool) -> Vec<Group> {
    let some = |keep: &dyn Fn(&Game) -> bool| games.iter().filter(|g| keep(g)).cloned().collect::<Vec<_>>();
    let sorted = |mut all: Vec<Rc<Game>>, by: &dyn Fn(&Game) -> u64| {
        all.sort_by_key(|g| std::cmp::Reverse(by(g)));
        all.truncate(FEW);
        all
    };
    let group = |name: &str, icon, games| Group { name: name.into(), icon, games };
    let loved = some(&|g| favorites.contains(&g.id));
    let outside = some(&|g| g.source != "Steam");
    let mut all = if library {
        vec![group("Todos", "library", games.to_vec()), group("Favoritos", "star", loved), group("Steam", "pad", some(&|g| g.source == "Steam")), group("Fuera de Steam", "download", outside)]
    } else {
        vec![
            group("Juegos recientes", "clock", sorted(some(&|g| g.last > 0), &|g| g.last)),
            group("Favoritos", "star", loved),
            group("Los que más juegas", "trophy", sorted(some(&|g| g.minutes > 0), &|g| g.minutes as u64)),
            group("Fuera de Steam", "pad", outside),
        ]
    };
    all.retain(|g| !g.games.is_empty());
    all
}

impl Page for Browse {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn act(&self, act: Act) -> bool {
        if self.stage.act(act) {
            return true;
        }
        match act {
            Act::Ok => self.open(),
            Act::Star => {
                if let Some(game) = self.stage.game() {
                    self.tv.toggle_favorite(&game);
                }
            }
            Act::Extra => {
                if let Some(game) = self.stage.game() {
                    self.tv.play(&game);
                }
            }
            _ => return false,
        }
        true
    }

    fn hints(&self) -> Vec<(Act, &'static str)> {
        if self.stage.is_empty() {
            return Vec::new();
        }
        let loved = self.stage.game().is_some_and(|g| self.tv.config().favorites.contains(&g.id));
        vec![(Act::Extra, "Jugar"), (Act::Star, if loved { "Quitar de favoritos" } else { "Favorito" }), (Act::Ok, "Ver")]
    }

    fn title(&self) -> String {
        if self.library { "Biblioteca".into() } else { "Inicio".into() }
    }

    fn game(&self) -> Option<Rc<Game>> {
        self.stage.game()
    }

    fn enter(&self) {
        self.stage.enter();
    }

    fn refresh(&self) {
        let theme = self.tv.theme();
        self.stage.set_groups(groups(&self.tv.games(), &self.tv.config().favorites, self.library));
        self.stage.dress(&theme, if self.library { &theme.library } else { &theme.home });
        self.nothing.set_visible(self.stage.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tv::games::{Art, Start};

    #[test]
    fn what_is_in_each_group() {
        let game = |id: &str, source, last, minutes| {
            Rc::new(Game { id: id.into(), name: id.into(), source, art: Art::default(), icon: String::new(), last, minutes, bytes: 0, start: Start::Steam(0) })
        };
        let games = [game("a", "Steam", 5, 0), game("b", "Steam", 9, 30), game("c", "Fuera de Steam", 0, 0)];
        let names = |g: &Group| g.games.iter().map(|g| g.id.clone()).collect::<String>();
        let home = groups(&games, &["c".into()], false);
        assert_eq!(home.iter().map(names).collect::<Vec<_>>(), ["ba", "c", "b", "c"]);
        let library = groups(&games, &[], true);
        assert_eq!(library.iter().map(|g| (g.name.as_str(), g.games.len())).collect::<Vec<_>>(), [("Todos", 3), ("Steam", 2), ("Fuera de Steam", 1)]);
        assert!(groups(&[], &[], true).is_empty());
    }
}
