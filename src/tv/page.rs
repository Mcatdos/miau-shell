//! What a screen of this mode is, and the list of options that most of them have.

use super::games::Game;
use super::pad::Act;
use crate::photos::icons::Glyph;
use crate::ui::{hbox, vbox};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A screen, or a panel over it.
pub trait Page {
    fn root(&self) -> gtk4::Widget;
    /// Says whether it was for it. If nobody wants a `Back`, the window goes to the one before.
    fn act(&self, act: Act) -> bool;
    /// What the buttons do here.
    fn hints(&self) -> Vec<(Act, &'static str)>;
    fn title(&self) -> String {
        String::new()
    }
    /// The one whose picture goes behind.
    fn game(&self) -> Option<Rc<Game>> {
        None
    }
    /// A game is being opened, or it is already in front of this.
    fn opening(&self) -> bool {
        false
    }
    /// It has just come in sight.
    fn enter(&self) {}
    /// The games, the favorites or the theme have changed.
    fn refresh(&self) {}
}

pub fn text(text: &str, class: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.add_css_class(class);
    l.set_xalign(0.0);
    l
}

/// A drawing with the size that its class says.
pub fn sign(name: &str, class: &str) -> Glyph {
    let g = Glyph::new(name, 0);
    g.add_css_class(class);
    g.set_valign(gtk4::Align::Center);
    g.set_halign(gtk4::Align::Center);
    g
}

type Run = Rc<dyn Fn()>;
type Turn = Rc<dyn Fn(i32)>;

struct Choice {
    face: gtk4::Widget,
    run: Option<Run>,
    /// With left and right.
    turn: Option<Turn>,
}

/// Options one after the other, one of them chosen.
#[derive(Clone)]
pub struct Choices(Rc<Inner>);

struct Inner {
    all: RefCell<Vec<Choice>>,
    at: Cell<usize>,
    /// Side by side instead of one under the other.
    flat: bool,
    scroll: Option<gtk4::ScrolledWindow>,
    body: gtk4::Box,
}

impl Choices {
    pub fn new(flat: bool) -> Self {
        let body = if flat { hbox(0) } else { vbox(0) };
        body.add_css_class("choices");
        let scroll = (!flat).then(|| {
            let s = gtk4::ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).vscrollbar_policy(gtk4::PolicyType::External).propagate_natural_height(true).child(&body).build();
            s.set_vexpand(true);
            s
        });
        Self(Rc::new(Inner { all: RefCell::default(), at: Cell::new(0), flat, scroll, body }))
    }

    pub fn root(&self) -> gtk4::Widget {
        self.0.scroll.as_ref().map_or_else(|| self.0.body.clone().upcast(), |s| s.clone().upcast())
    }

    pub fn clear(&self) {
        self.0.all.borrow_mut().clear();
        crate::ui::clear(&self.0.body);
    }

    /// Something between the options that cannot be chosen.
    pub fn heading(&self, words: &str) {
        self.0.body.append(&text(words, "heading"));
    }

    /// An option with its drawing, its name and something at the end. Gives what is at the end.
    pub fn add(&self, icon: &str, name: &str, detail: &str, run: impl Fn() + 'static) -> gtk4::Label {
        self.put(icon, name, detail, Some(Rc::new(run)), None)
    }

    /// One that changes with left and right, or by choosing it.
    pub fn add_turn(&self, icon: &str, name: &str, detail: &str, turn: impl Fn(i32) + 'static) -> gtk4::Label {
        let turn: Turn = Rc::new(turn);
        let run = turn.clone();
        self.put(icon, name, detail, Some(Rc::new(move || run(0))), Some(turn))
    }

    fn put(&self, icon: &str, name: &str, detail: &str, run: Option<Run>, turn: Option<Turn>) -> gtk4::Label {
        let row = hbox(0);
        row.add_css_class("choice");
        if !icon.is_empty() {
            row.append(&sign(icon, "choice-icon"));
        }
        let l = text(name, "choice-name");
        l.set_hexpand(true);
        l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        row.append(&l);
        let end = text(detail, "choice-detail");
        end.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        row.append(&end);
        self.add_widget(&row, run, turn);
        end
    }

    /// Anything that can be chosen.
    pub fn add_face(&self, face: &impl IsA<gtk4::Widget>, run: impl Fn() + 'static) {
        self.add_widget(face, Some(Rc::new(run)), None);
    }

    fn add_widget(&self, face: &impl IsA<gtk4::Widget>, run: Option<Run>, turn: Option<Turn>) {
        let face: gtk4::Widget = face.clone().upcast();
        let n = self.0.all.borrow().len();
        let click = gtk4::GestureClick::new();
        let me = Rc::downgrade(&self.0);
        click.connect_released(move |_, _, _, _| {
            if let Some(me) = me.upgrade().map(Choices) {
                me.go(n);
                me.act(Act::Ok);
            }
        });
        face.add_controller(click);
        self.0.body.append(&face);
        self.0.all.borrow_mut().push(Choice { face, run, turn });
        if n == self.0.at.get() {
            self.go(n);
        }
    }

    pub fn at(&self) -> usize {
        self.0.at.get()
    }

    pub fn go(&self, n: usize) {
        let all = self.0.all.borrow();
        let n = n.min(all.len().saturating_sub(1));
        self.0.at.set(n);
        for (k, c) in all.iter().enumerate() {
            if k == n {
                c.face.add_css_class("at");
            } else {
                c.face.remove_css_class("at");
            }
        }
        let (Some(scroll), Some(c)) = (&self.0.scroll, all.get(n)) else { return };
        let (scroll, face, body) = (scroll.clone(), c.face.clone(), self.0.body.clone());
        // Once it has a place
        gtk4::glib::idle_add_local_once(move || {
            if let Some(b) = face.compute_bounds(&body) {
                let v = scroll.vadjustment();
                let (top, room) = (b.y() as f64, v.page_size());
                let goal = top - (room - b.height() as f64) / 2.0;
                v.set_value(goal.clamp(0.0, (v.upper() - room).max(0.0)));
            }
        });
    }

    pub fn act(&self, act: Act) -> bool {
        let (before, after) = if self.0.flat { (Act::Left, Act::Right) } else { (Act::Up, Act::Down) };
        let (at, count) = (self.0.at.get(), self.0.all.borrow().len());
        if act == before {
            if at > 0 {
                self.go(at - 1);
            }
            return at > 0;
        }
        if act == after {
            if at + 1 < count {
                self.go(at + 1);
            }
            return at + 1 < count;
        }
        let (run, turn) = match self.0.all.borrow().get(at) {
            Some(c) => (c.run.clone(), c.turn.clone()),
            None => return false,
        };
        match (act, run, turn) {
            (Act::Ok, Some(run), _) => run(),
            (Act::Left, _, Some(turn)) => turn(-1),
            (Act::Right, _, Some(turn)) => turn(1),
            _ => return false,
        }
        true
    }
}
