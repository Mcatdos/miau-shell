//! Small pieces shared by the pages.

use gtk4::prelude::*;
use std::rc::Rc;

pub fn hbox(spacing: i32) -> gtk4::Box {
    gtk4::Box::new(gtk4::Orientation::Horizontal, spacing)
}

pub fn vbox(spacing: i32) -> gtk4::Box {
    gtk4::Box::new(gtk4::Orientation::Vertical, spacing)
}

pub fn label(text: &str, class: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.set_xalign(0.0);
    for class in class.split_whitespace() {
        l.add_css_class(class);
    }
    l
}

pub fn button(text: &str, class: &str) -> gtk4::Button {
    let b = gtk4::Button::with_label(text);
    b.add_css_class("btn");
    if !class.is_empty() {
        b.add_css_class(class);
    }
    b
}

pub fn icon_button(icon: &str, tooltip: &str) -> gtk4::Button {
    let b = gtk4::Button::from_icon_name(icon);
    b.add_css_class("icon-btn");
    b.set_tooltip_text(Some(tooltip));
    b
}

/// Changes a text only if it is another one: GTK redraws it either way.
pub fn set_text(l: &gtk4::Label, text: &str) {
    if l.text() != text {
        l.set_text(text);
    }
}

/// The bar is always there: the one of GTK that comes and goes redraws the window sixty times per second
/// while it fades, and it does so whenever the content changes.
pub fn scrolled(child: &impl IsA<gtk4::Widget>) -> gtk4::ScrolledWindow {
    gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .overlay_scrolling(false)
        .vexpand(true)
        .child(child)
        .build()
}

pub fn clear(b: &gtk4::Box) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}

/// Page with a title on the left and its own controls on the right.
pub fn page(title: &str) -> (gtk4::Box, gtk4::Box) {
    let page = vbox(10);
    page.add_css_class("page");
    let head = hbox(8);
    head.add_css_class("page-head");
    head.append(&label(title, "page-title"));
    page.append(&head);
    (page, head)
}

pub fn search(hint: &str) -> gtk4::SearchEntry {
    let s = gtk4::SearchEntry::new();
    s.set_placeholder_text(Some(hint));
    s.set_search_delay(80);
    s.add_css_class("search");
    s.set_hexpand(true);
    s
}

/// Several numbers with their name on top, like the ones under the charts of Windows.
pub struct Facts {
    pub root: gtk4::FlowBox,
    values: Vec<gtk4::Label>,
}

impl Facts {
    pub fn new(names: &[&str], per_line: u32) -> Self {
        let root = gtk4::FlowBox::new();
        root.set_selection_mode(gtk4::SelectionMode::None);
        root.set_homogeneous(true);
        root.set_min_children_per_line(2.min(per_line));
        root.set_max_children_per_line(per_line);
        root.set_column_spacing(12);
        root.set_row_spacing(10);
        let values = names
            .iter()
            .map(|name| {
                let fact = vbox(1);
                fact.append(&label(name, "fact-name"));
                let value = label("—", "fact-value");
                value.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                fact.append(&value);
                root.insert(&fact, -1);
                value
            })
            .collect();
        Self { root, values }
    }

    pub fn set(&self, values: &[String]) {
        for (l, value) in self.values.iter().zip(values) {
            set_text(l, value);
            l.set_tooltip_text(Some(value).filter(|v| v.len() > 18).map(|v| v.as_str()));
        }
    }
}

/// Name, value and how full it is.
pub struct Gauge {
    pub root: gtk4::Box,
    name: gtk4::Label,
    value: gtk4::Label,
    bar: gtk4::ProgressBar,
}

impl Gauge {
    pub fn new(class: &str) -> Self {
        let root = vbox(5);
        let line = hbox(8);
        let name = label("", "gauge-name");
        name.set_hexpand(true);
        name.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        let value = label("", "gauge-value");
        line.append(&name);
        line.append(&value);
        let bar = gtk4::ProgressBar::new();
        bar.add_css_class("bar");
        bar.add_css_class(class);
        root.append(&line);
        root.append(&bar);
        Self { root, name, value, bar }
    }

    /// `worrying` paints it as something to look at.
    pub fn set(&self, name: &str, value: &str, fraction: f64, worrying: bool) {
        set_text(&self.name, name);
        set_text(&self.value, value);
        let fraction = fraction.clamp(0.0, 1.0);
        if (self.bar.fraction() - fraction).abs() > 0.002 {
            self.bar.set_fraction(fraction);
        }
        if worrying {
            self.bar.add_css_class("bar-alert");
        } else {
            self.bar.remove_css_class("bar-alert");
        }
    }
}

/// As many gauges as things there are, reused from one time to the next.
pub struct GaugeList {
    pub root: gtk4::Box,
    class: &'static str,
    gauges: std::cell::RefCell<Vec<Gauge>>,
}

impl GaugeList {
    pub fn new(class: &'static str) -> Self {
        Self { root: vbox(12), class, gauges: Default::default() }
    }

    pub fn set(&self, items: &[(String, String, f64, bool)]) {
        let mut gauges = self.gauges.borrow_mut();
        while gauges.len() < items.len() {
            let gauge = Gauge::new(self.class);
            self.root.append(&gauge.root);
            gauges.push(gauge);
        }
        for gauge in gauges.drain(items.len()..) {
            self.root.remove(&gauge.root);
        }
        for (gauge, (name, value, fraction, worrying)) in gauges.iter().zip(items) {
            gauge.set(name, value, *fraction, *worrying);
        }
    }
}

pub struct MenuItem {
    pub text: String,
    pub danger: bool,
    pub run: Box<dyn Fn()>,
}

impl MenuItem {
    pub fn new(text: &str, run: impl Fn() + 'static) -> Self {
        Self { text: text.into(), danger: false, run: Box::new(run) }
    }

    pub fn danger(text: &str, run: impl Fn() + 'static) -> Self {
        Self { danger: true, ..Self::new(text, run) }
    }
}

/// Menu at a point of a widget. An item without text is a line between two groups.
pub fn show_menu(over: &gtk4::Widget, x: f64, y: f64, items: Vec<MenuItem>) {
    // The row under the pointer may be reused for another process: hang it from the window
    let Some(window) = over.root() else {
        return;
    };
    let point = gtk4::graphene::Point::new(x as f32, y as f32);
    let Some(at) = over.compute_point(&window, &point) else {
        return;
    };
    let menu = gtk4::Popover::new();
    menu.add_css_class("menu");
    menu.set_has_arrow(false);
    menu.set_halign(gtk4::Align::Start);
    menu.set_parent(&window);
    menu.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(at.x() as i32, at.y() as i32, 1, 1)));
    let list = vbox(0);
    for item in items {
        if item.text.is_empty() {
            list.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
            continue;
        }
        let b = gtk4::Button::new();
        b.set_child(Some(&label(&item.text, "")));
        b.add_css_class("menu-item");
        if item.danger {
            b.add_css_class("menu-danger");
        }
        let menu = menu.downgrade();
        b.connect_clicked(move |_| {
            if let Some(menu) = menu.upgrade() {
                menu.popdown();
            }
            (item.run)();
        });
        list.append(&b);
    }
    menu.set_child(Some(&list));
    menu.connect_closed(|menu| {
        // Not now: the button that closed it is still being clicked
        let menu = menu.clone();
        gtk4::glib::idle_add_local_once(move || menu.unparent());
    });
    menu.popup();
}

/// Buttons of which only one is on.
pub fn choices(names: &[&str], active: usize, on_pick: impl Fn(usize) + 'static) -> gtk4::Box {
    let root = hbox(2);
    root.add_css_class("choices");
    let on_pick = Rc::new(on_pick);
    for (i, name) in names.iter().enumerate() {
        let b = gtk4::Button::with_label(name);
        b.add_css_class("choice");
        if i == active {
            b.add_css_class("choice-on");
        }
        let on_pick = on_pick.clone();
        b.connect_clicked(move |b| {
            let mut other = b.parent().and_then(|p| p.first_child());
            while let Some(o) = other {
                o.remove_css_class("choice-on");
                other = o.next_sibling();
            }
            b.add_css_class("choice-on");
            on_pick(i);
        });
        root.append(&b);
    }
    root
}
