//! Building blocks of the panels: a header, plain rows separated by thin lines, section names and
//! sliders. Every panel uses these, so they all look alike; `style.css` has the matching `p-` classes.

use gtk4::glib;
use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

pub fn vbox(spacing: i32) -> gtk4::Box {
    gtk4::Box::new(gtk4::Orientation::Vertical, spacing)
}

pub fn hbox(spacing: i32) -> gtk4::Box {
    gtk4::Box::new(gtk4::Orientation::Horizontal, spacing)
}

/// Removes everything inside. The focus leaves first: GTK crashes when a text field is destroyed
/// while it is still being typed in.
pub fn clear(container: &gtk4::Box) {
    if let Some(win) = container.root().and_downcast::<gtk4::Window>() {
        let inside = GtkWindowExt::focus(&win).is_some_and(|f| f.is_ancestor(container));
        if inside {
            GtkWindowExt::set_focus(&win, None::<&gtk4::Widget>);
        }
    }
    while let Some(c) = container.first_child() {
        container.remove(&c);
    }
}

/// One line of text aligned to the left, cut with "…" when it does not fit.
pub fn label(text: &str, class: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.add_css_class(class);
    l.set_xalign(0.0);
    l.set_ellipsize(EllipsizeMode::End);
    l
}

/// Text that takes the lines it needs.
pub fn paragraph(text: &str, class: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.add_css_class(class);
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    l.set_max_width_chars(40);
    l
}

/// Title and a line below it. Returns the row, to append buttons on the right, and the second line.
pub fn header(title: &str, detail: &str) -> (gtk4::Box, gtk4::Label) {
    let row = hbox(8);
    row.add_css_class("p-header");
    let text = vbox(1);
    text.set_hexpand(true);
    text.append(&label(title, "p-title"));
    let sub = label(detail, "p-detail");
    sub.set_visible(!detail.is_empty());
    text.append(&sub);
    row.append(&text);
    (row, sub)
}

pub fn section(name: &str) -> gtk4::Label {
    label(name, "p-section")
}

pub fn icon(name: &str, size: i32) -> gtk4::Image {
    let img = gtk4::Image::from_icon_name(name);
    img.set_pixel_size(size);
    img
}

pub fn icon_button(name: &str, tip: &str) -> gtk4::Button {
    let b = gtk4::Button::from_icon_name(name);
    b.add_css_class("p-icon-btn");
    b.set_tooltip_text(Some(tip));
    b.set_valign(gtk4::Align::Center);
    b
}

pub fn text_button(text: &str) -> gtk4::Button {
    let b = gtk4::Button::with_label(text);
    b.add_css_class("p-btn");
    b.set_valign(gtk4::Align::Center);
    b
}

/// Content of a list row: icon, name with a smaller line below, and free space on the right.
pub fn row(icon: Option<&gtk4::Image>, name: &str, detail: &str) -> gtk4::Box {
    let row = hbox(12);
    if let Some(i) = icon {
        i.set_valign(gtk4::Align::Center);
        row.append(i);
    }
    let text = vbox(0);
    text.set_hexpand(true);
    text.set_valign(gtk4::Align::Center);
    text.append(&label(name, "p-name"));
    if !detail.is_empty() {
        text.append(&label(detail, "p-detail"));
    }
    row.append(&text);
    row
}

/// A row that does something when clicked.
pub fn row_button(content: &gtk4::Box) -> gtk4::Button {
    let b = gtk4::Button::new();
    b.add_css_class("p-row");
    b.set_child(Some(content));
    b
}

pub fn check() -> gtk4::Image {
    let i = icon("object-select-symbolic", 16);
    i.add_css_class("p-check");
    i
}

pub fn empty(text: &str) -> gtk4::Label {
    let l = paragraph(text, "p-empty");
    l.set_xalign(0.5);
    l.set_justify(gtk4::Justification::Center);
    l
}

/// List that grows with its content up to `max_height`, and scrolls from there.
pub fn scroll(child: &gtk4::Box, max_height: i32) -> gtk4::ScrolledWindow {
    let s = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .propagate_natural_height(true)
        .max_content_height(max_height)
        .child(child)
        .build();
    s.add_css_class("p-scroll");
    s
}

/// Slider with its percentage. `on_change` gets the last value, at most every 35 ms: each change may
/// start a process.
pub fn slider(value: u32, range: (f64, f64), on_change: impl Fn(u32) + 'static) -> (gtk4::Box, gtk4::Scale) {
    let row = hbox(10);
    row.add_css_class("p-slider-row");
    let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, range.0, range.1, 1.0);
    scale.add_css_class("p-slider");
    scale.set_hexpand(true);
    scale.set_draw_value(false);
    scale.set_value(value as f64);
    let shown = gtk4::Label::new(Some(&format!("{value}%")));
    shown.add_css_class("p-value");
    shown.set_width_chars(4);
    shown.set_xalign(1.0);
    row.append(&scale);
    row.append(&shown);

    let on_change = Rc::new(on_change);
    let waiting = Rc::new(Cell::new(false));
    scale.connect_value_changed(move |s| {
        shown.set_text(&format!("{}%", s.value().round() as u32));
        if waiting.replace(true) {
            return;
        }
        let (scale, waiting, on_change) = (s.clone(), waiting.clone(), on_change.clone());
        glib::timeout_add_local_once(Duration::from_millis(35), move || {
            waiting.set(false);
            on_change(scale.value().round() as u32);
        });
    });
    (row, scale)
}

/// Volume slider with its mute button.
pub fn volume(
    value: u32,
    muted: bool,
    microphone: bool,
    on_volume: impl Fn(u32) + 'static,
    on_mute: impl Fn() + 'static,
) -> gtk4::Box {
    let icon_for = move |value: u32, muted: bool| match (microphone, muted || value == 0) {
        (true, true) => "microphone-sensitivity-muted-symbolic",
        (true, false) => "audio-input-microphone-symbolic",
        (false, _) => crate::sys_control::volume_icon_name(value, muted),
    };
    let muted = Rc::new(Cell::new(muted));
    let mute = icon_button(icon_for(value, muted.get()), "Silenciar o activar");
    let (row, scale) = slider(value, (0.0, 150.0), on_volume);
    scale.add_mark(100.0, gtk4::PositionType::Bottom, None);
    row.prepend(&mute);
    {
        let (mute, muted) = (mute.clone(), muted.clone());
        scale.connect_value_changed(move |s| {
            mute.set_icon_name(icon_for(s.value().round() as u32, muted.get()));
        });
    }
    // Weak: the slider already holds the button, and a cycle would never be freed
    let scale = scale.downgrade();
    mute.connect_clicked(move |b| {
        muted.set(!muted.get());
        if let Some(s) = scale.upgrade() {
            b.set_icon_name(icon_for(s.value().round() as u32, muted.get()));
        }
        on_mute();
    });
    row
}

/// Options side by side, one of them active.
pub fn choices(options: &[(&str, &str)], active: usize, on_pick: impl Fn(usize) + 'static) -> gtk4::Box {
    let bar = hbox(4);
    bar.add_css_class("p-choices");
    bar.set_homogeneous(true);
    let on_pick = Rc::new(on_pick);
    for (i, (icon_name, text)) in options.iter().enumerate() {
        let b = gtk4::Button::new();
        b.add_css_class("p-choice");
        if i == active {
            b.add_css_class("p-choice-on");
        }
        let inner = if icon_name.is_empty() {
            gtk4::Label::new(Some(text)).upcast::<gtk4::Widget>()
        } else {
            let v = vbox(5);
            v.append(&icon(icon_name, 18));
            v.append(&gtk4::Label::new(Some(text)));
            v.upcast()
        };
        b.set_child(Some(&inner));
        let on_pick = on_pick.clone();
        b.connect_clicked(move |b| {
            let mut child = b.parent().and_then(|bar| bar.first_child());
            while let Some(c) = child {
                c.remove_css_class("p-choice-on");
                child = c.next_sibling();
            }
            b.add_css_class("p-choice-on");
            on_pick(i);
        });
        bar.append(&b);
    }
    bar
}

/// The pill at the top that says "drag me".
pub fn grip() -> gtk4::Box {
    let g = hbox(0);
    g.add_css_class("p-grip");
    g.set_halign(gtk4::Align::Center);
    g
}

static BUSY: AtomicUsize = AtomicUsize::new(0);

/// While there is one, a program whose window was closed does not end: something is half done.
pub struct Busy(());

impl Busy {
    pub fn new() -> Self {
        BUSY.fetch_add(1, SeqCst);
        Self(())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.fetch_sub(1, SeqCst);
    }
}

/// The life of a program with only one window: until it is closed and what was half done ends, waiting
/// `most` for that. `destroy` is no use to know it: it only comes when nobody holds the window, and who
/// draws it does.
pub fn run_until_closed(win: &gtk4::Window, most: Duration) {
    let until = glib::MainLoop::new(None, false);
    let quit = until.clone();
    win.connect_unrealize(move |_| {
        let (quit, since) = (quit.clone(), Instant::now());
        glib::timeout_add_local(Duration::from_millis(20), move || {
            if BUSY.load(SeqCst) > 0 && since.elapsed() < most {
                return glib::ControlFlow::Continue;
            }
            quit.quit();
            glib::ControlFlow::Break
        });
    });
    until.run();
}

/// Runs `work` on another thread and `done` here with its result.
pub fn background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    let busy = Busy::new();
    glib::spawn_future_local(async move {
        let _busy = busy;
        if let Ok(v) = gtk4::gio::spawn_blocking(work).await {
            done(v);
        }
    });
}
