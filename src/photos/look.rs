//! Buttons, menus and sliders of this program, and its colors.

use super::icons::Glyph;
use super::marks;
use crate::theme::{Rgb, Theme};
use crate::ui::{hbox, vbox};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const CSS: &str = include_str!("style.css");
/// What changes when there is glass behind the windows.
const GLASS: &str = include_str!("glass.css");

/// The style, with the colors chosen for the shell. When the panels of the shell are glass so are the
/// windows of this, with the same settings; without it, light or dark as the colors of KDE.
pub fn load_style() {
    if let Some((s, font)) = gtk4::Settings::default().zip(crate::kde_look::system_font()) {
        s.set_gtk_font_name(Some(&font));
    }
    refresh_style();
    marks::FAMILY.get_or_init(|| {
        gtk4::Settings::default()
            .and_then(|s| s.gtk_font_name())
            .and_then(|f| gtk4::pango::FontDescription::from_string(&f).family().map(|f| f.to_string()))
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| "Sans".into())
    });
    // Whatever is changed in the shell is seen here at once
    let waiting = Rc::new(Cell::new(false));
    let folder = dirs::config_dir().unwrap_or_default();
    for file in ["miau-shell/config.json", "kdeglobals"] {
        let monitor = gio::File::for_path(folder.join(file)).monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
        let Ok(monitor) = monitor else { continue };
        let waiting = waiting.clone();
        monitor.connect_changed(move |_, _, _, _| {
            if waiting.replace(true) {
                return;
            }
            let waiting = waiting.clone();
            glib::timeout_add_local_once(Duration::from_millis(150), move || {
                waiting.set(false);
                refresh_style();
            });
        });
        MONITORS.with_borrow_mut(|m| m.push(monitor));
    }
}

#[derive(serde::Deserialize)]
struct Shell {
    #[serde(default)]
    theme: Theme,
    #[serde(default = "yes")]
    dark: bool,
}

fn yes() -> bool {
    true
}

/// Reads again what it depends on. Also when somebody comes back to the window, in case the glass is gone.
pub fn refresh_style() {
    let Some(display) = gdk::Display::default() else { return };
    let config = dirs::config_dir().unwrap_or_default();
    let shell: Shell = std::fs::read(config.join("miau-shell/config.json"))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or(Shell { theme: Theme::default(), dark: true });
    let glass = crate::kwin_glass_bridge::apps_have_glass();
    let light = if glass { !shell.dark } else { std::fs::read_to_string(config.join("kdeglobals")).is_ok_and(|t| is_light(&t)) };
    let (css, accent) = style(&shell.theme, light, glass);
    ACCENT.set(accent);
    STYLE.with_borrow_mut(|slot| {
        let (provider, now) = slot.get_or_insert_with(|| {
            let provider = gtk4::CssProvider::new();
            gtk4::style_context_add_provider_for_display(&display, &provider, gtk4::STYLE_PROVIDER_PRIORITY_USER + 1);
            (provider, String::new())
        });
        if *now != css {
            provider.load_from_string(&css);
            *now = css;
        }
    });
}

fn style(theme: &Theme, light: bool, glass: bool) -> (String, Rgb) {
    let accent = if light { theme.accent.mix(Rgb::BLACK, 0.3) } else { theme.accent };
    let ground = if light { Rgb(243, 243, 243).mix(theme.accent, 0.05) } else { Rgb(32, 34, 40).mix(theme.tint, 0.55) };
    let ground = if glass { theme.glass(!light) } else { ground };
    let ink = match (light, glass) {
        (true, _) => Rgb(24, 26, 32),
        (false, true) => theme.text,
        _ => Rgb::WHITE,
    };
    let on = if light { Rgb::WHITE } else { Rgb(10, 14, 20) };
    let round = |base: f32| (base * theme.roundness).round();
    let vars = format!(
        "window.photos {{ --accent: {}; --on: {}; --ground: {}; --panel: {}; --raised: {}; --ink: {}; --menu: {}; --edge: {}; \
         --edge-seen: {:.0}%; --round: {}px; --round-menu: {}px; --round-part: {}px; }}\n",
        accent.hex(),
        on.hex(),
        ground.hex(),
        ground.mix(Rgb::WHITE, if light { 0.7 } else { 0.065 }).hex(),
        ground.mix(if light { Rgb::BLACK } else { Rgb::WHITE }, if light { 0.05 } else { 0.11 }).hex(),
        ink.hex(),
        ground.mix(Rgb::WHITE, if light { 0.8 } else { 0.045 }).hex(),
        theme.edge.hex(),
        theme.edge_strength.clamp(0.0, 1.0) * 100.0,
        round(crate::kwin_glass_bridge::APP_RADIUS),
        round(crate::kwin_glass_bridge::APP_MENU_RADIUS),
        round(8.0),
    );
    (vars + CSS + if glass { GLASS } else { "" }, accent)
}

thread_local! {
    static STYLE: RefCell<Option<(gtk4::CssProvider, String)>> = const { RefCell::new(None) };
    static MONITORS: RefCell<Vec<gio::FileMonitor>> = const { RefCell::new(Vec::new()) };
}

thread_local! {
    static ACCENT: Cell<Rgb> = const { Cell::new(Rgb(96, 205, 255)) };
}

/// For what is drawn by hand.
pub fn accent() -> gdk::RGBA {
    ACCENT.get().to_rgba()
}

fn is_light(kdeglobals: &str) -> bool {
    let mut inside = false;
    kdeglobals
        .lines()
        .find_map(|l| {
            if l.starts_with('[') {
                inside = l.trim() == "[Colors:Window]";
            }
            l.strip_prefix("BackgroundNormal=").filter(|_| inside)
        })
        .is_some_and(|v| v.split(',').filter_map(|n| n.trim().parse::<u32>().ok()).take(3).sum::<u32>() > 420)
}

pub fn text(text: &str, class: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    if !class.is_empty() {
        l.add_css_class(class);
    }
    l.set_xalign(0.0);
    l
}

/// Text that is cut when it does not fit.
pub fn cut(content: &str, class: &str) -> gtk4::Label {
    let l = text(content, class);
    l.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    l
}

pub fn tool(icon: &str, tip: &str) -> gtk4::Button {
    let b = gtk4::Button::new();
    b.set_child(Some(&Glyph::new(icon, 20)));
    b.add_css_class("tool");
    b.set_tooltip_text(Some(tip));
    b.set_valign(gtk4::Align::Center);
    b.set_focus_on_click(false);
    b
}

/// Changes the drawing of one of these buttons.
pub fn set_icon(b: &impl IsA<gtk4::Button>, icon: &str) {
    if let Some(g) = b.child().and_downcast::<Glyph>() {
        g.set(icon);
    }
}

/// Icon and words side by side.
pub fn wide(icon: &str, words: &str, class: &str) -> gtk4::Button {
    let b = gtk4::Button::new();
    let row = hbox(8);
    if !icon.is_empty() {
        row.append(&Glyph::new(icon, 20));
    }
    row.append(&gtk4::Label::new(Some(words)));
    row.set_halign(gtk4::Align::Center);
    b.set_child(Some(&row));
    b.add_css_class(class);
    b.set_valign(gtk4::Align::Center);
    b.set_focus_on_click(false);
    b
}

/// Icon above and words below.
pub fn tall(icon: &str, words: &str) -> gtk4::Button {
    let b = gtk4::Button::new();
    let column = vbox(5);
    let g = Glyph::new(icon, 20);
    g.set_halign(gtk4::Align::Center);
    column.append(&g);
    let l = gtk4::Label::new(Some(words));
    l.set_wrap(true);
    l.set_justify(gtk4::Justification::Center);
    l.set_max_width_chars(9);
    column.append(&l);
    b.set_child(Some(&column));
    b.add_css_class("tall");
    b.set_focus_on_click(false);
    b
}

pub fn line() -> gtk4::Separator {
    let s = gtk4::Separator::new(gtk4::Orientation::Horizontal);
    s.add_css_class("thin");
    s
}

pub fn bar() -> gtk4::Separator {
    let s = gtk4::Separator::new(gtk4::Orientation::Vertical);
    s.add_css_class("thin");
    s.set_valign(gtk4::Align::Center);
    s
}

/// A slider with its name and its number. A double click on the name leaves it as it was.
pub struct Dial {
    pub row: gtk4::Box,
    pub scale: gtk4::Scale,
    quiet: Rc<Cell<bool>>,
}

impl Dial {
    pub fn new(name: &str, range: (f64, f64), usual: f64, unit: &'static str, on_change: impl Fn(f64) + 'static) -> Self {
        let row = vbox(2);
        row.add_css_class("dial");
        let top = hbox(8);
        let label = text(name, "dial-name");
        label.set_hexpand(true);
        let number = text("", "dial-number");
        top.append(&label);
        top.append(&number);
        row.append(&top);
        let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, range.0, range.1, 1.0);
        scale.set_draw_value(false);
        scale.set_value(usual);
        // From zero, where it goes both ways
        scale.set_has_origin(range.0 >= 0.0);
        if range.0 < 0.0 {
            scale.add_mark(0.0, gtk4::PositionType::Bottom, None);
        }
        row.append(&scale);
        let shown = move |v: f64| format!("{v:.0}{unit}");
        number.set_text(&shown(usual));
        let quiet = Rc::new(Cell::new(false));
        {
            let quiet = quiet.clone();
            scale.connect_value_changed(move |s| {
                number.set_text(&shown(s.value()));
                if !quiet.get() {
                    on_change(s.value());
                }
            });
        }
        let twice = gtk4::GestureClick::new();
        {
            let scale = scale.downgrade();
            twice.connect_pressed(move |_, n, _, _| {
                if let Some(s) = scale.upgrade().filter(|_| n == 2) {
                    s.set_value(usual);
                }
            });
        }
        top.add_controller(twice);
        Self { row, scale, quiet }
    }

    /// Moves it without telling anybody.
    pub fn set(&self, value: f64) {
        self.quiet.set(true);
        self.scale.set_value(value);
        self.quiet.set(false);
    }
}

/// A box that opens and closes.
pub fn fold(icon: &str, title: &str, open: bool, content: &impl IsA<gtk4::Widget>) -> gtk4::Box {
    let all = vbox(0);
    all.add_css_class("fold");
    let head = hbox(10);
    head.append(&Glyph::new(icon, 18));
    let l = text(title, "fold-name");
    l.set_hexpand(true);
    head.append(&l);
    let sign = Glyph::new(if open { "up" } else { "down" }, 16);
    head.append(&sign);
    let b = gtk4::Button::new();
    b.set_child(Some(&head));
    b.add_css_class("fold-head");
    b.set_focus_on_click(false);
    let r = gtk4::Revealer::new();
    r.set_transition_duration(140);
    r.set_reveal_child(open);
    r.set_child(Some(content));
    all.append(&b);
    all.append(&r);
    b.connect_clicked(move |_| {
        let open = !r.reveals_child();
        r.set_reveal_child(open);
        sign.set(if open { "up" } else { "down" });
    });
    all
}

pub fn switch(name: &str, on: bool, change: impl Fn(bool) + 'static) -> gtk4::Box {
    let row = hbox(8);
    row.add_css_class("switch-row");
    let l = text(name, "dial-name");
    l.set_hexpand(true);
    l.set_wrap(true);
    row.append(&l);
    let s = gtk4::Switch::new();
    s.set_active(on);
    s.set_valign(gtk4::Align::Center);
    s.connect_active_notify(move |s| change(s.is_active()));
    row.append(&s);
    row
}

type Run = Rc<dyn Fn()>;

/// One line of a menu.
pub struct Entry {
    icon: String,
    name: String,
    keys: String,
    marked: bool,
    run: Option<Run>,
}

pub fn entry(icon: &str, name: &str, keys: &str, run: impl Fn() + 'static) -> Entry {
    Entry { icon: icon.into(), name: name.into(), keys: keys.into(), marked: false, run: Some(Rc::new(run)) }
}

pub fn choice(name: &str, marked: bool, run: impl Fn() + 'static) -> Entry {
    Entry { icon: String::new(), name: name.into(), keys: String::new(), marked, run: Some(Rc::new(run)) }
}

/// A thin line; with a name, the title of what comes next.
pub fn divider(name: &str) -> Entry {
    Entry { icon: String::new(), name: name.into(), keys: String::new(), marked: false, run: None }
}

/// Opens a menu beside `over`, or at a point of it. It is thrown away when it closes.
pub fn menu(over: &impl IsA<gtk4::Widget>, at: Option<(f64, f64)>, entries: Vec<Entry>) -> gtk4::Popover {
    let column = vbox(1);
    let p = popover(over, &column);
    if let Some((x, y)) = at {
        p.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        // Beside the pointer: this way GTK slides it up when it does not fit
        p.set_position(gtk4::PositionType::Right);
        p.set_valign(gtk4::Align::Start);
    }
    for e in entries {
        let Some(run) = e.run else {
            if column.first_child().is_some() {
                column.append(&line());
            }
            if !e.name.is_empty() {
                column.append(&text(&e.name, "menu-title"));
            }
            continue;
        };
        let row = hbox(12);
        if e.icon.is_empty() {
            let g = Glyph::new("check", 16);
            g.set_opacity(if e.marked { 1.0 } else { 0.0 });
            row.append(&g);
        } else {
            row.append(&Glyph::new(&e.icon, 18));
        }
        let l = text(&e.name, "menu-name");
        l.set_hexpand(true);
        row.append(&l);
        if !e.keys.is_empty() {
            row.append(&text(&e.keys, "menu-keys"));
        }
        let b = gtk4::Button::new();
        b.set_child(Some(&row));
        b.add_css_class("menu-row");
        let p = p.downgrade();
        b.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
            // Once it is gone, or what is opened would lose the keyboard to it
            let run = run.clone();
            gtk4::glib::idle_add_local_once(move || run());
        });
        column.append(&b);
    }
    p.popup();
    p
}

/// A little window with anything inside, attached to a widget.
pub fn popover(over: &impl IsA<gtk4::Widget>, content: &impl IsA<gtk4::Widget>) -> gtk4::Popover {
    let p = gtk4::Popover::new();
    p.add_css_class("menu");
    p.set_has_arrow(false);
    p.set_child(Some(content));
    p.set_parent(over);
    let win = over.root().and_downcast::<gtk4::Window>();
    let had = win.as_ref().and_then(|w| gtk4::prelude::GtkWindowExt::focus(w));
    p.connect_closed(move |p| {
        // The keyboard goes back to where it was, and not to the first button
        if let (Some(w), Some(f)) = (&win, had.as_ref().filter(|f| f.is_mapped())) {
            f.grab_focus();
            gtk4::prelude::GtkWindowExt::set_focus_visible(w, false);
        }
        let p = p.clone();
        // It may still be running what was clicked
        gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
            if p.parent().is_some() {
                p.unparent();
            }
        });
    });
    p
}

/// A question in the middle of the window. The first button is the one that says yes.
pub fn ask(win: &gtk4::Window, title: &str, content: &impl IsA<gtk4::Widget>, yes: &str, run: impl Fn() + 'static) -> gtk4::Window {
    let d = gtk4::Window::builder().transient_for(win).modal(true).resizable(false).decorated(true).build();
    d.add_css_class("photos");
    d.add_css_class("ask");
    let none = hbox(0);
    none.set_visible(false);
    d.set_titlebar(Some(&none));
    let all = vbox(14);
    all.add_css_class("ask-body");
    all.append(&text(title, "ask-title"));
    all.append(content);
    let buttons = hbox(8);
    buttons.set_homogeneous(true);
    let (ok, no) = (wide("", yes, "main"), wide("", "Cancelar", "plain"));
    buttons.append(&ok);
    buttons.append(&no);
    all.append(&buttons);
    let handle = gtk4::WindowHandle::new();
    handle.set_child(Some(&all));
    d.set_child(Some(&handle));
    {
        let d = d.downgrade();
        ok.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
            run();
        });
    }
    {
        let d = d.downgrade();
        no.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
    }
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let (d, ok) = (d.downgrade(), ok.downgrade());
        keys.connect_key_pressed(move |_, key, _, _| {
            // Also from what does not pass it on, like the options. A button in focus answers by itself
            let on_button = d.upgrade().and_then(|d| gtk4::prelude::GtkWindowExt::focus(&d)).is_some_and(|f| f.is::<gtk4::Button>());
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) && !on_button {
                if let Some(ok) = ok.upgrade() {
                    ok.emit_clicked();
                }
                return gtk4::glib::Propagation::Stop;
            }
            if key == gdk::Key::Escape {
                if let Some(d) = d.upgrade() {
                    d.close();
                }
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    d.add_controller(keys);
    d.set_default_widget(Some(&ok));
    ok.set_receives_default(true);
    d.present();
    d
}

#[cfg(test)]
mod tests {
    #[test]
    fn light_colors_of_kde() {
        assert!(super::is_light("[Colors:View]\nBackgroundNormal=0,0,0\n[Colors:Window]\nBackgroundNormal=239,240,241\n"));
        assert!(!super::is_light("[Colors:Window]\nBackgroundNormal=42,46,50\n"));
        assert!(!super::is_light(""));
    }
}
