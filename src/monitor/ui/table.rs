//! Table for hundreds of rows that change every second. Only the rows in sight exist, and in them only
//! what is different from the last time is touched.

use super::icons;
use super::widgets::{hbox, label, scrolled};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const ROW_HEIGHT: i32 = 34;
const INDENT: i32 = 18;
/// Room for the name before any other column goes away.
const NAME_WIDTH: i32 = 210;

#[derive(Clone, Copy)]
pub struct Column {
    pub title: &'static str,
    /// 0: takes the space the others leave.
    pub width: i32,
    /// Color of its cells when they stand out.
    pub class: &'static str,
    /// Numbers read better to the right, words to the left.
    pub words: bool,
    /// The highest ones go away first when there is no room. 0: always there.
    pub rank: u8,
}

/// Everything a row shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowView {
    /// Title of the rows below instead of one more.
    pub section: bool,
    pub depth: i32,
    /// Whether it can be opened, and whether it is.
    pub open: Option<bool>,
    pub icon: Rc<str>,
    pub name: String,
    pub note: String,
    /// Text, and how much it stands out from 0 to 4.
    pub cells: Vec<(String, u8)>,
}

pub struct TableActions {
    pub row: Box<dyn Fn(usize) -> RowView>,
    pub select: Box<dyn Fn(usize)>,
    /// Open or close a row: what the arrow asks for, or the opposite of now.
    pub toggle: Box<dyn Fn(usize, Option<bool>)>,
    pub menu: Box<dyn Fn(usize, &gtk4::Widget, f64, f64)>,
    pub sort: Box<dyn Fn(usize)>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct RowCanvas {
        pub rows: RefCell<Vec<Rc<Row>>>,
        pub count: Cell<usize>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowCanvas {
        const NAME: &'static str = "MiaunitorRowCanvas";
        type Type = super::RowCanvas;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for RowCanvas {
        fn dispose(&self) {
            for row in self.rows.take() {
                row.root.unparent();
            }
        }
    }

    impl WidgetImpl for RowCanvas {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let size = match orientation {
                gtk4::Orientation::Vertical => self.count.get() as i32 * ROW_HEIGHT,
                _ => 0,
            };
            (size, size, -1, -1)
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            for row in self.rows.borrow().iter().filter(|r| r.root.is_child_visible()) {
                let _ = row.root.measure(gtk4::Orientation::Horizontal, -1);
                let y = row.index.get() as i32 * ROW_HEIGHT;
                row.root.size_allocate(&gtk4::Allocation::new(0, y, width, ROW_HEIGHT), -1);
            }
        }
    }
}

glib::wrapper! {
    pub struct RowCanvas(ObjectSubclass<imp::RowCanvas>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

pub struct Row {
    root: gtk4::Box,
    indent: gtk4::Box,
    arrow: gtk4::Image,
    icon: gtk4::Image,
    name: gtk4::Label,
    note: gtk4::Label,
    cells: Vec<gtk4::Label>,
    index: Cell<usize>,
    shown: RefCell<RowView>,
}

struct Header {
    button: gtk4::Button,
    total: gtk4::Label,
    arrow: gtk4::Image,
}

#[derive(Clone)]
pub struct Table {
    pub root: gtk4::Box,
    scroll: gtk4::ScrolledWindow,
    canvas: RowCanvas,
    columns: Rc<Vec<Column>>,
    headers: Rc<Vec<Header>>,
    actions: Rc<RefCell<Option<Rc<TableActions>>>>,
    selected: Rc<Cell<Option<usize>>>,
    hidden: Rc<RefCell<Vec<bool>>>,
}

impl Table {
    /// The first column is the name, with its icon.
    pub fn new(columns: &[Column]) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("table");
        let canvas: RowCanvas = glib::Object::new();
        canvas.set_focusable(true);
        let view = gtk4::Viewport::new(None::<&gtk4::Adjustment>, None::<&gtk4::Adjustment>);
        view.set_child(Some(&canvas));
        view.set_scroll_to_focus(false);
        let scroll = scrolled(&view);
        // Also when everything fits, so that the columns stay under their titles
        scroll.set_vscrollbar_policy(gtk4::PolicyType::Always);

        let actions: Rc<RefCell<Option<Rc<TableActions>>>> = Rc::default();
        let head = hbox(0);
        head.add_css_class("table-head");
        let headers = columns
            .iter()
            .enumerate()
            .map(|(i, column)| {
                let button = gtk4::Button::new();
                button.add_css_class("column");
                let align = if column.words { gtk4::Align::Start } else { gtk4::Align::End };
                let stack = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                stack.set_valign(gtk4::Align::End);
                let total = label("", "column-total");
                total.set_halign(align);
                total.set_visible(false);
                let line = hbox(3);
                line.set_halign(align);
                let arrow = gtk4::Image::from_icon_name("pan-down-symbolic");
                arrow.set_pixel_size(12);
                arrow.set_opacity(0.0);
                let title = label(column.title, "column-title");
                if column.words {
                    line.append(&title);
                    line.append(&arrow);
                } else {
                    line.append(&arrow);
                    line.append(&title);
                }
                stack.append(&total);
                stack.append(&line);
                button.set_child(Some(&stack));
                if column.width == 0 {
                    button.set_hexpand(true);
                } else {
                    button.set_size_request(column.width, -1);
                }
                let actions = actions.clone();
                button.connect_clicked(move |_| {
                    let actions = actions.borrow().clone();
                    if let Some(actions) = actions {
                        (actions.sort)(i);
                    }
                });
                head.append(&button);
                Header { button, total, arrow }
            })
            .collect();
        // It may be wider than the window for a moment, until some column goes away
        let head_view = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::External)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .child(&head)
            .build();
        root.append(&head_view);
        root.append(&scroll);

        let me = Self {
            root,
            scroll,
            canvas,
            columns: Rc::new(columns.to_vec()),
            headers: Rc::new(headers),
            actions,
            selected: Rc::default(),
            hidden: Rc::new(RefCell::new(vec![false; columns.len()])),
        };
        head_view.hadjustment().connect_page_size_notify({
            let me = me.clone();
            move |view| {
                let (me, width) = (me.clone(), view.page_size() as i32);
                glib::idle_add_local_full(glib::Priority::HIGH, move || {
                    me.fit(width);
                    glib::ControlFlow::Break
                });
            }
        });
        let bar = me.scroll.vadjustment();
        {
            let me = me.clone();
            bar.connect_value_changed(move |_| me.fill());
        }
        {
            // A new height arrives while GTK is placing widgets: the rows have to wait until it ends
            let (me, waiting) = (me.clone(), Rc::new(Cell::new(false)));
            bar.connect_page_size_notify(move |_| {
                if !waiting.replace(true) {
                    let (me, waiting) = (me.clone(), waiting.clone());
                    glib::idle_add_local_full(glib::Priority::HIGH, move || {
                        waiting.set(false);
                        me.fill();
                        glib::ControlFlow::Break
                    });
                }
            });
        }
        let keys = gtk4::EventControllerKey::new();
        {
            let me = me.clone();
            keys.connect_key_pressed(move |_, key, _, _| me.key(key));
        }
        me.canvas.add_controller(keys);
        me
    }

    /// Leaves only the columns that fit.
    fn fit(&self, width: i32) {
        let mut hidden = vec![false; self.columns.len()];
        let mut needed: i32 = NAME_WIDTH + self.columns.iter().map(|c| c.width).sum::<i32>();
        while needed > width {
            let next = (0..hidden.len()).filter(|&i| !hidden[i] && self.columns[i].rank > 0);
            let Some(i) = next.max_by_key(|&i| self.columns[i].rank) else {
                break;
            };
            hidden[i] = true;
            needed -= self.columns[i].width;
        }
        if *self.hidden.borrow() == hidden {
            return;
        }
        for (header, hide) in self.headers.iter().zip(&hidden) {
            header.button.set_visible(!hide);
        }
        *self.hidden.borrow_mut() = hidden;
        for row in self.canvas.imp().rows.borrow().iter() {
            let section = row.shown.borrow().section;
            self.show_cells(row, section);
        }
    }

    fn show_cells(&self, row: &Row, section: bool) {
        for (cell, hide) in row.cells.iter().zip(&self.hidden.borrow()[1..]) {
            cell.set_visible(!section && !hide);
        }
    }

    pub fn set_actions(&self, actions: TableActions) {
        *self.actions.borrow_mut() = Some(Rc::new(actions));
    }

    /// There are `count` rows now, `selected` among them. The rest is asked for when it is seen.
    pub fn refresh(&self, count: usize, selected: Option<usize>) {
        self.selected.set(selected);
        if self.canvas.imp().count.replace(count) != count {
            self.canvas.queue_resize();
        }
        let fits = (count as i32 * ROW_HEIGHT) as f64 <= self.scroll.vadjustment().page_size();
        self.scroll.vscrollbar().set_opacity(if fits { 0.0 } else { 1.0 });
        self.fill();
    }

    pub fn set_total(&self, column: usize, text: &str, level: u8) {
        let total = &self.headers[column].total;
        total.set_visible(true);
        if total.text() != text {
            total.set_text(text);
        }
        set_level(self.headers[column].button.upcast_ref(), self.columns[column].class, level);
    }

    pub fn show_sorting(&self, column: usize, descending: bool) {
        for (i, header) in self.headers.iter().enumerate() {
            header.arrow.set_opacity(if i == column { 1.0 } else { 0.0 });
        }
        let icon = if descending { "pan-down-symbolic" } else { "pan-up-symbolic" };
        self.headers[column].arrow.set_icon_name(Some(icon));
    }

    pub fn focus(&self) {
        self.canvas.grab_focus();
    }

    pub fn to_top(&self) {
        self.scroll.vadjustment().set_value(0.0);
    }

    /// Scrolls just enough to see a row.
    pub fn show_row(&self, index: usize) {
        let bar = self.scroll.vadjustment();
        let top = index as f64 * ROW_HEIGHT as f64;
        let page = bar.page_size();
        if page > 1.0 {
            bar.set_value(bar.value().min(top).max(top + ROW_HEIGHT as f64 - page));
        }
    }

    fn key(&self, key: gdk::Key) -> glib::Propagation {
        let Some(actions) = self.actions.borrow().clone() else {
            return glib::Propagation::Proceed;
        };
        let count = self.canvas.imp().count.get();
        let page = (self.scroll.vadjustment().page_size() / ROW_HEIGHT as f64) as usize;
        let now = self.selected.get();
        let next = match key {
            gdk::Key::Down => now.map_or(0, |i| i + 1),
            gdk::Key::Up => now.map_or(0, |i| i.saturating_sub(1)),
            gdk::Key::Page_Down => now.map_or(0, |i| i + page),
            gdk::Key::Page_Up => now.map_or(0, |i| i.saturating_sub(page)),
            gdk::Key::Home => 0,
            gdk::Key::End => count,
            gdk::Key::Right | gdk::Key::Left => {
                if let Some(i) = now {
                    (actions.toggle)(i, Some(key == gdk::Key::Right));
                }
                return glib::Propagation::Stop;
            }
            _ => return glib::Propagation::Proceed,
        };
        if count > 0 {
            let next = next.min(count - 1);
            // Titles cannot be chosen: go on in the same direction
            let up = matches!(key, gdk::Key::Up | gdk::Key::Page_Up);
            let step = |i: usize| if up { i.checked_sub(1) } else { Some(i + 1).filter(|i| *i < count) };
            let mut to = Some(next);
            while let Some(i) = to.filter(|&i| (actions.row)(i).section) {
                to = step(i);
            }
            if let Some(i) = to {
                (actions.select)(i);
                self.show_row(i);
            }
        }
        glib::Propagation::Stop
    }

    fn fill(&self) {
        let Some(actions) = self.actions.borrow().clone() else {
            return;
        };
        let canvas = self.canvas.imp();
        let count = canvas.count.get();
        let bar = self.scroll.vadjustment();
        // Before the first layout there is no height yet
        let page = if bar.page_size() > 1.0 { bar.page_size() } else { 500.0 };
        let height = ROW_HEIGHT as f64;
        let first = ((bar.value() / height) as usize).saturating_sub(1);
        let last = (((bar.value() + page) / height).ceil() as usize + 1).min(count);
        while canvas.rows.borrow().len() < last.saturating_sub(first) {
            self.add_row();
        }

        let rows = canvas.rows.borrow();
        let mut moved = false;
        for row in rows.iter() {
            if row.root.is_child_visible() && !(first..last).contains(&row.index.get()) {
                row.root.set_child_visible(false);
                moved = true;
            }
        }
        for index in first..last {
            let row = &rows[index % rows.len()];
            if row.index.replace(index) != index || !row.root.is_child_visible() {
                row.root.set_child_visible(true);
                moved = true;
            }
            self.show(row, (actions.row)(index));
            set_class(&row.root, "selected", self.selected.get() == Some(index));
        }
        if moved {
            self.canvas.queue_allocate();
        }
    }

    fn show(&self, row: &Row, new: RowView) {
        let mut old = row.shown.borrow_mut();
        if *old == new {
            return;
        }
        if old.section != new.section {
            set_class(&row.root, "section", new.section);
            self.show_cells(row, new.section);
        }
        if old.depth != new.depth {
            row.indent.set_size_request(new.depth * INDENT, -1);
        }
        if old.open != new.open {
            row.arrow.set_opacity(if new.open.is_some() { 0.75 } else { 0.0 });
            let icon = if new.open == Some(true) { "pan-down-symbolic" } else { "pan-end-symbolic" };
            row.arrow.set_icon_name(Some(icon));
        }
        if old.icon != new.icon || old.section != new.section {
            row.icon.set_visible(!new.section);
            icons::show(&row.icon, &new.icon);
        }
        if old.name != new.name {
            row.name.set_text(&new.name);
        }
        if old.note != new.note {
            row.note.set_text(&new.note);
            row.note.set_visible(!new.note.is_empty());
        }
        for (i, (cell, (text, level))) in row.cells.iter().zip(&new.cells).enumerate() {
            let before = old.cells.get(i);
            if before.is_none_or(|(t, _)| t != text) {
                cell.set_text(text);
            }
            if before.is_none_or(|(_, l)| l != level) {
                set_level(cell.upcast_ref(), self.columns[i + 1].class, *level);
            }
        }
        *old = new;
    }

    fn add_row(&self) {
        let root = hbox(0);
        root.add_css_class("row");
        let first = hbox(8);
        first.add_css_class("row-name");
        first.set_hexpand(true);
        let indent = hbox(0);
        let arrow = gtk4::Image::from_icon_name("pan-end-symbolic");
        arrow.add_css_class("row-arrow");
        arrow.set_pixel_size(14);
        arrow.set_opacity(0.0);
        let icon = gtk4::Image::new();
        icon.set_pixel_size(icons::SIZE);
        let name = label("", "row-title");
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let note = label("", "row-note");
        note.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        note.set_visible(false);
        first.append(&indent);
        first.append(&arrow);
        first.append(&icon);
        first.append(&name);
        first.append(&note);
        root.append(&first);
        let cells: Vec<gtk4::Label> = self.columns[1..]
            .iter()
            .map(|column| {
                let cell = label("", "cell");
                cell.set_size_request(column.width, -1);
                cell.set_xalign(if column.words { 0.0 } else { 1.0 });
                cell.set_hexpand(column.width == 0);
                cell.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                if column.words {
                    cell.add_css_class("cell-words");
                }
                root.append(&cell);
                cell
            })
            .collect();
        icons::show(&icon, &Rc::default());
        root.set_child_visible(false);
        root.set_parent(&self.canvas);
        let row = Rc::new(Row {
            root,
            indent,
            arrow: arrow.clone(),
            icon,
            name,
            note,
            cells,
            index: Cell::new(usize::MAX),
            shown: RefCell::default(),
        });

        let click = gtk4::GestureClick::new();
        click.set_button(0);
        let (me, which) = (self.clone(), Rc::downgrade(&row));
        click.connect_pressed(move |g, times, x, y| {
            let actions = me.actions.borrow().clone();
            let (Some(row), Some(actions)) = (which.upgrade(), actions) else {
                return;
            };
            let index = row.index.get();
            let (section, opens) = {
                let shown = row.shown.borrow();
                (shown.section, shown.open.is_some())
            };
            me.canvas.grab_focus();
            let on_arrow = arrow
                .compute_bounds(&row.root)
                .is_some_and(|b| (x as f32) < b.x() + b.width() + 4.0 && (x as f32) > b.x() - 6.0);
            if g.current_button() == 3 {
                if !section {
                    (actions.select)(index);
                    (actions.menu)(index, row.root.upcast_ref(), x, y);
                }
            } else if g.current_button() == 1 {
                if opens && (section || on_arrow || times == 2) {
                    (actions.toggle)(index, None);
                } else if !section {
                    (actions.select)(index);
                }
            }
        });
        row.root.add_controller(click);
        self.show_cells(&row, false);
        self.canvas.imp().rows.borrow_mut().push(row);
    }
}

fn set_class(widget: &gtk4::Box, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

/// `cpu-3`: the color of the column, more intense the more it takes.
fn set_level(widget: &gtk4::Widget, column: &str, level: u8) {
    if column.is_empty() {
        return;
    }
    for i in 1..=4 {
        let class = format!("{column}-{i}");
        if i == level {
            widget.add_css_class(&class);
        } else {
            widget.remove_css_class(&class);
        }
    }
}
