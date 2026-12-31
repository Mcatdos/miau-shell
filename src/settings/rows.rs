//! What a section is made of: groups of rows, each one with its name on the left and its control on the
//! right. While something is being searched, only the rows that match exist.

use super::{Settings, Then};
use crate::liquid_glass::ShellConfig;
use crate::ui;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub struct Sheet {
    pub ui: Rc<Settings>,
    col: gtk4::Box,
    name: &'static str,
    /// Words that have to be in a row, without accents.
    words: Vec<String>,
    rows: Cell<usize>,
}

impl Sheet {
    pub fn new(ui: &Rc<Settings>, col: &gtk4::Box, name: &'static str, query: &str) -> Self {
        let words = plain(query).split_whitespace().map(str::to_string).collect();
        Self { ui: ui.clone(), col: col.clone(), name, words, rows: Cell::new(0) }
    }

    pub fn rows(&self) -> usize {
        self.rows.get()
    }

    /// Something that is not a row: it is not there in a search.
    pub fn piece(&self, piece: &impl IsA<gtk4::Widget>) {
        if self.words.is_empty() {
            self.col.append(piece);
        }
    }

    /// Something that stays in sight while the rest scrolls.
    pub fn pin(&self, piece: &impl IsA<gtk4::Widget>) {
        if self.words.is_empty() {
            self.ui.pinned.append(piece);
        }
    }

    pub fn note(&self, text: &str) {
        let note = ui::paragraph(text, "set-note");
        note.set_max_width_chars(90);
        self.piece(&note);
    }

    pub fn group(&self, title: &str) -> Group<'_> {
        Group { sheet: self, title: title.into(), list: RefCell::new(None) }
    }

    pub fn searching(&self) -> bool {
        !self.words.is_empty()
    }

    pub fn wants(&self, texts: &[&str]) -> bool {
        matches(&self.words, texts)
    }
}

fn plain(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            c => c,
        })
        .collect()
}

fn matches(words: &[String], texts: &[&str]) -> bool {
    let text = plain(&texts.join(" "));
    words.iter().all(|w| text.contains(w))
}

/// How a number is written.
#[derive(Clone, Copy)]
pub enum Unit {
    /// 0 to 1.
    Percent,
    Whole(&'static str),
    Decimal(&'static str),
    /// Pixels, where 0 lets the shell choose.
    Auto,
}

impl Unit {
    fn write(self, v: f64) -> String {
        match self {
            Unit::Percent => format!("{} %", (v * 100.0).round()),
            Unit::Auto if v < 0.5 => "Auto".into(),
            Unit::Auto => format!("{} px", v.round()),
            Unit::Whole(unit) => format!("{}{unit}", v.round()),
            Unit::Decimal(unit) => format!("{v:.2}{unit}"),
        }
    }
}

pub struct Group<'a> {
    sheet: &'a Sheet,
    title: String,
    /// It only exists with something inside.
    list: RefCell<Option<gtk4::Box>>,
}

impl Group<'_> {
    fn add(&self, name: &str, detail: &str, row: &impl IsA<gtk4::Widget>) {
        if self.sheet.wants(&[self.sheet.name, &self.title, name, detail]) {
            self.append(row);
        }
    }

    fn append(&self, row: &impl IsA<gtk4::Widget>) {
        let sheet = self.sheet;
        let mut list = self.list.borrow_mut();
        let list = list.get_or_insert_with(|| {
            let title = match (sheet.words.is_empty(), self.title.is_empty()) {
                (true, _) => self.title.clone(),
                _ if sheet.name.is_empty() => self.title.clone(),
                (false, true) => sheet.name.into(),
                (false, false) => format!("{} · {}", sheet.name, self.title),
            };
            if !title.is_empty() {
                sheet.col.append(&ui::label(&title, "set-section"));
            }
            let list = ui::vbox(0);
            list.add_css_class("set-group");
            sheet.col.append(&list);
            list
        });
        row.add_css_class("set-row");
        list.append(row);
        sheet.rows.set(sheet.rows.get() + 1);
    }

    pub fn row(&self, name: &str, detail: &str, control: &impl IsA<gtk4::Widget>) {
        self.add(name, detail, &Self::face(name, detail, control));
    }

    /// The answer to a search that somebody else did.
    pub fn found(&self, name: &str, detail: &str, label: &str, run: impl Fn(&Rc<Settings>) + 'static) {
        let b = ui::text_button(label);
        self.sheet.ui.when_clicked(&b, run);
        self.append(&Self::face(name, detail, &b));
    }

    fn face(name: &str, detail: &str, control: &impl IsA<gtk4::Widget>) -> gtk4::Box {
        let row = ui::hbox(16);
        let text = ui::vbox(1);
        text.set_hexpand(true);
        text.set_valign(gtk4::Align::Center);
        let title = ui::paragraph(name, "p-name");
        text.append(&title);
        if !detail.is_empty() {
            let detail = ui::paragraph(detail, "p-detail");
            detail.set_max_width_chars(60);
            text.append(&detail);
        }
        row.append(&text);
        control.set_valign(gtk4::Align::Center);
        row.append(control);
        row
    }

    pub fn switch(&self, name: &str, detail: &str, on: bool, then: Then, set: impl Fn(&mut ShellConfig, bool) + 'static) {
        self.toggle(name, detail, on, move |me, on| me.change(then, |c| set(c, on)));
    }

    /// A switch that does more than changing the configuration.
    pub fn toggle(&self, name: &str, detail: &str, on: bool, run: impl Fn(&Rc<Settings>, bool) + 'static) {
        let sw = gtk4::Switch::new();
        sw.set_active(on);
        let me = Rc::downgrade(&self.sheet.ui);
        sw.connect_active_notify(move |sw| {
            if let Some(me) = me.upgrade() {
                run(&me, sw.is_active());
            }
        });
        self.row(name, detail, &sw);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn slider(
        &self,
        name: &str,
        detail: &str,
        value: impl Into<f64>,
        (min, max, step): (f64, f64, f64),
        unit: Unit,
        then: Then,
        set: impl Fn(&mut ShellConfig, f64) + 'static,
    ) {
        let value = value.into();
        let control = ui::hbox(12);
        let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, min, max, step);
        scale.add_css_class("p-slider");
        scale.set_size_request(250, -1);
        scale.set_draw_value(false);
        scale.set_value(value);
        let shown = ui::label(&unit.write(value), "p-value");
        shown.set_width_chars(7);
        shown.set_xalign(1.0);
        control.append(&scale);
        control.append(&shown);
        // Many values may come in one frame, and each one draws the shell again
        let (me, set, waiting) = (Rc::downgrade(&self.sheet.ui), Rc::new(set), Rc::new(Cell::new(false)));
        scale.connect_value_changed(move |scale| {
            shown.set_text(&unit.write(scale.value()));
            if waiting.replace(true) {
                return;
            }
            let (me, set, waiting, scale) = (me.clone(), set.clone(), waiting.clone(), scale.clone());
            glib::timeout_add_local_once(std::time::Duration::from_millis(16), move || {
                waiting.set(false);
                if let Some(me) = me.upgrade() {
                    me.change(then, |c| set(c, scale.value()));
                }
            });
        });
        self.row(name, detail, &control);
    }

    /// One of a few options, side by side.
    pub fn pick(&self, name: &str, detail: &str, options: &[&str], active: Option<usize>, run: impl Fn(&Rc<Settings>, usize) + 'static) {
        let names: Vec<_> = options.iter().map(|o| ("", *o)).collect();
        let me = Rc::downgrade(&self.sheet.ui);
        let bar = ui::choices(&names, active.unwrap_or(usize::MAX), move |i| {
            if let Some(me) = me.upgrade() {
                run(&me, i);
            }
        });
        bar.add_css_class("set-pick");
        bar.set_homogeneous(false);
        self.row(name, detail, &bar);
    }

    /// One of many, in a list that drops down.
    pub fn list(&self, name: &str, detail: &str, options: &[&str], active: usize, run: impl Fn(&Rc<Settings>, usize) + 'static) {
        let list = short_list(options);
        list.set_selected(active as u32);
        let me = Rc::downgrade(&self.sheet.ui);
        list.connect_selected_notify(move |list| {
            if let Some(me) = me.upgrade() {
                run(&me, list.selected() as usize);
            }
        });
        self.row(name, detail, &list);
    }

    pub fn button(&self, name: &str, detail: &str, label: &str, run: impl Fn(&Rc<Settings>) + 'static) {
        let b = ui::text_button(label);
        self.sheet.ui.when_clicked(&b, run);
        self.row(name, detail, &b);
    }
}

/// Long names, whole in the list and cut in the button.
pub fn short_list(options: &[&str]) -> gtk4::DropDown {
    let list = gtk4::DropDown::from_strings(options);
    list.add_css_class("p-dropdown");
    list.set_valign(gtk4::Align::Center);
    list.set_list_factory(list.factory().as_ref());
    let short = gtk4::SignalListItemFactory::new();
    short.connect_setup(|_, item| {
        let l = gtk4::Label::builder().ellipsize(gtk4::pango::EllipsizeMode::Middle).max_width_chars(22).xalign(0.0).build();
        if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
            item.set_child(Some(&l));
        }
    });
    short.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
        if let Some((l, s)) = item.child().and_downcast::<gtk4::Label>().zip(item.item().and_downcast::<gtk4::StringObject>()) {
            l.set_text(&s.string());
        }
    });
    list.set_factory(Some(&short));
    list
}

/// Buttons one next to the other.
pub fn buttons(ui: &Rc<Settings>, list: Vec<(&str, Box<dyn Fn(&Rc<Settings>)>)>) -> gtk4::Box {
    let row = ui::hbox(8);
    for (label, run) in list {
        let b = ui::text_button(label);
        ui.when_clicked(&b, run);
        row.append(&b);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_needs_every_word() {
        let words = |q: &str| plain(q).split_whitespace().map(str::to_string).collect::<Vec<_>>();
        let row = ["Barra de tareas", "", "Tamaño de los iconos", "También cambia la altura"];
        assert!(matches(&words("tamano icono"), &["tamano iconos"]) && matches(&words("iconos TAMAÑO"), &row));
        assert!(matches(&words("tambien barra"), &row) && !matches(&words("iconos fondo"), &row));
        assert!(matches(&[], &row));
    }

    #[test]
    fn numbers() {
        assert_eq!(Unit::Percent.write(0.345), "35 %");
        assert_eq!((Unit::Auto.write(0.0), Unit::Auto.write(900.0)), ("Auto".into(), "900 px".into()));
        assert_eq!((Unit::Whole(" px").write(12.4), Unit::Decimal("").write(1.5)), ("12 px".into(), "1.50".into()));
    }
}
