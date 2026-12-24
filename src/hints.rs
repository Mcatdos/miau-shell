//! What the taskbar says about each of its buttons. The tooltips of GTK open below the pointer, which for a
//! bar at the bottom of the screen is outside of it. These are always above the bar.

use crate::state::SharedState;
use crate::ui;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long the pointer rests on a button before it is explained.
const WAIT: Duration = Duration::from_millis(420);
/// Going from one to the next, there is no wait.
const STILL_READING: Duration = Duration::from_millis(400);
const GAP: i32 = 8;

struct Inner {
    bar: gtk4::glib::WeakRef<gtk4::Window>,
    state: SharedState,
    win: gtk4::Window,
    label: gtk4::Label,
    over: RefCell<Option<gtk4::Widget>>,
    turn: Cell<u32>,
    last_seen: Cell<Option<Instant>>,
    /// Something else is being shown there.
    busy: Box<dyn Fn() -> bool>,
}

/// Explains the buttons of `bar`, with the text each one already has as its tooltip.
pub fn watch(app: &gtk4::Application, state: &SharedState, bar: &impl IsA<gtk4::Window>, busy: impl Fn() -> bool + 'static) {
    let bar: &gtk4::Window = bar.upcast_ref();
    let win = gtk4::Window::builder().application(app).title("MiauShell Hint").decorated(false).resizable(false).build();
    win.add_css_class("transparent-window");
    if gtk4_layer_shell::is_supported() {
        win.init_layer_shell();
        win.set_namespace(Some("miau-hint"));
        win.set_layer(Layer::Top);
        win.set_anchor(Edge::Bottom, true);
        win.set_anchor(Edge::Left, true);
        win.set_exclusive_zone(-1);
        win.set_keyboard_mode(KeyboardMode::None);
    }
    let label = ui::paragraph("", "hint");
    label.set_max_width_chars(46);
    label.set_xalign(0.5);
    label.set_justify(gtk4::Justification::Center);
    win.set_child(Some(&label));
    win.connect_show(|w| {
        // The pointer goes through it
        if let Some(surface) = w.surface() {
            surface.set_input_region(Some(&gtk4::cairo::Region::create()));
        }
    });
    let me = Rc::new(Inner {
        bar: bar.downgrade(),
        state: state.clone(),
        win,
        label,
        over: RefCell::default(),
        turn: Cell::new(0),
        last_seen: Cell::new(None),
        busy: Box::new(busy),
    });

    let pointer = gtk4::EventControllerMotion::new();
    pointer.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let me = me.clone();
        pointer.connect_motion(move |_, x, y| me.at(x, y));
    }
    {
        let me = me.clone();
        pointer.connect_enter(move |_, x, y| me.at(x, y));
    }
    {
        let me = me.clone();
        pointer.connect_leave(move |_| me.now_over(None));
    }
    bar.add_controller(pointer);
    let click = gtk4::GestureClick::new();
    click.set_button(0);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let me = me.clone();
        // What the click opens says it better
        click.connect_pressed(move |_, _, _, _| me.quiet());
    }
    bar.add_controller(click);
    bar.connect_destroy(move |_| me.win.destroy());
}

impl Inner {
    fn at(self: &Rc<Self>, x: f64, y: f64) {
        let Some(bar) = self.bar.upgrade() else {
            return;
        };
        let mut found = None;
        let mut next = bar.pick(x, y, gtk4::PickFlags::DEFAULT);
        while let Some(w) = next {
            // The one of GTK stays quiet
            if w.has_tooltip() {
                w.set_has_tooltip(false);
            }
            if found.is_none() && w.tooltip_text().is_some_and(|t| !t.is_empty()) {
                found = Some(w.clone());
            }
            next = w.parent();
        }
        self.now_over(found);
    }

    fn now_over(self: &Rc<Self>, widget: Option<gtk4::Widget>) {
        if *self.over.borrow() == widget {
            return;
        }
        let reading = self.win.is_visible() || self.last_seen.get().is_some_and(|t| t.elapsed() < STILL_READING);
        self.quiet();
        let there = widget.is_some();
        *self.over.borrow_mut() = widget;
        if !there {
            return;
        }
        let turn = self.turn.get();
        let me = self.clone();
        glib::timeout_add_local_once(if reading { Duration::from_millis(60) } else { WAIT }, move || {
            if me.turn.get() == turn {
                me.show();
            }
        });
    }

    /// Hides it, until the pointer goes to another button.
    fn quiet(&self) {
        self.turn.set(self.turn.get().wrapping_add(1));
        if self.win.is_visible() {
            self.last_seen.set(Some(Instant::now()));
            self.win.set_visible(false);
        }
    }

    fn show(&self) {
        let over = self.over.borrow().clone();
        let (Some(widget), Some(bar)) = (over, self.bar.upgrade()) else {
            return;
        };
        let Some(text) = widget.tooltip_text().filter(|t| !t.is_empty()) else {
            return;
        };
        let (Some(bounds), false) = (widget.compute_bounds(&bar), (self.busy)()) else {
            return;
        };
        // It may have been given a new text meanwhile
        widget.set_has_tooltip(false);
        let monitor = if gtk4_layer_shell::is_supported() { bar.monitor() } else { None };
        let screen_w = monitor.as_ref().map_or(self.state.borrow().screen_w as i32, |m: &gdk::Monitor| m.geometry().width());
        if let Some(m) = &monitor {
            self.win.set_monitor(Some(m));
        }
        if self.state.borrow().config.dark {
            self.win.remove_css_class("light-glass-text");
        } else {
            self.win.add_css_class("light-glass-text");
        }
        self.label.set_text(&text);
        let (_, w, _, _) = self.label.measure(gtk4::Orientation::Horizontal, -1);
        let middle = (screen_w - bar.width()) / 2 + (bounds.x() + bounds.width() / 2.0) as i32;
        self.win.set_margin(Edge::Left, place(middle, w, screen_w));
        self.win.set_margin(Edge::Bottom, self.state.borrow().config.dock_margin_bottom + bar.height() + GAP);
        self.win.set_default_size(-1, -1);
        self.win.present();
    }
}

/// Left side of something `w` wide centered on `middle`, all of it on the screen.
fn place(middle: i32, w: i32, screen: i32) -> i32 {
    (middle - w / 2).min(screen - w - GAP).max(GAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn always_on_the_screen() {
        assert_eq!(place(500, 100, 1366), 450);
        assert_eq!(place(20, 100, 1366), GAP);
        assert_eq!(place(1360, 200, 1366), 1366 - 200 - GAP);
        assert_eq!(place(50, 400, 300), GAP);
    }
}
