//! What is seen when an alarm sounds: the time in big and two buttons, over everything.

use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::kwin_glass_bridge as kwin;
use crate::state::SharedState;
use crate::ui;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::rc::Rc;

type Answer = Rc<dyn Fn(bool)>;

pub struct Window {
    win: gtk4::Window,
    glass: GlassPanel,
    state: SharedState,
    time: gtk4::Label,
    label: gtk4::Label,
    later: gtk4::Button,
    answer: Rc<RefCell<Option<Answer>>>,
}

impl Window {
    pub fn new(app: &gtk4::Application, state: &SharedState) -> Self {
        let win = gtk4::Window::builder().application(app).title("MiauShell Alarm").decorated(false).resizable(false).build();
        win.set_hide_on_close(true);
        win.add_css_class("transparent-window");
        if gtk4_layer_shell::is_supported() {
            win.init_layer_shell();
            win.set_namespace(Some("miau-alarm"));
            // In the middle, also over a game
            win.set_layer(Layer::Overlay);
            win.set_keyboard_mode(KeyboardMode::OnDemand);
        }
        let column = ui::vbox(0);
        column.add_css_class("alarm");
        let time = gtk4::Label::new(None);
        time.add_css_class("alarm-time");
        let label = gtk4::Label::new(None);
        label.add_css_class("alarm-label");
        label.set_wrap(true);
        label.set_max_width_chars(28);
        label.set_justify(gtk4::Justification::Center);
        let later = gtk4::Button::new();
        later.add_css_class("alarm-later");
        let stop = gtk4::Button::with_label("Detener");
        stop.add_css_class("alarm-stop");
        for w in [time.upcast_ref::<gtk4::Widget>(), label.upcast_ref(), later.upcast_ref(), stop.upcast_ref()] {
            column.append(w);
        }
        let glass = {
            let state = state.clone();
            let opaque = GlassPanelOptions { min_live_alpha: 0.30, veil_alpha_floor: 0.40, ..GlassPanelOptions::popup(18.0) };
            GlassPanel::new(
                state.clone(),
                opaque,
                Some(Rc::new(move |w, h| {
                    let s = state.borrow();
                    ((s.screen_w as f32 - w as f32) / 2.0, (s.screen_h as f32 - h as f32) / 2.0)
                })),
            )
        };
        glass.set_content(&column);
        win.set_child(Some(&glass.overlay));
        win.connect_show(|_| kwin::hold_whole_window(kwin::SLOT_PREVIEW, kwin::WIN_PREVIEW));
        win.connect_hide(|_| kwin::release_whole_window(kwin::SLOT_PREVIEW));

        let answer: Rc<RefCell<Option<Answer>>> = Rc::default();
        let say = |again: bool| {
            let answer = answer.clone();
            move || {
                let run = answer.borrow().clone();
                if let Some(run) = run {
                    run(again);
                }
            }
        };
        {
            let say = say(true);
            later.connect_clicked(move |_| say());
        }
        {
            let say = say(false);
            stop.connect_clicked(move |_| say());
        }
        let keys = gtk4::EventControllerKey::new();
        {
            let say = say(false);
            keys.connect_key_pressed(move |_, key, _, _| {
                if key == gtk4::gdk::Key::Escape {
                    say();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        win.add_controller(keys);
        Self { win, glass, state: state.clone(), time, label, later, answer }
    }

    /// `true` if it has to sound again later.
    pub fn connect_answer(&self, run: impl Fn(bool) + 'static) {
        *self.answer.borrow_mut() = Some(Rc::new(run));
    }

    pub fn open(&self, time: &str, label: &str, snooze: u32) {
        self.time.set_text(time);
        self.label.set_text(label);
        self.later.set_label(&format!("Posponer {snooze} min"));
        self.later.set_visible(snooze > 0);
        if self.state.borrow().config.dark {
            self.win.remove_css_class("light-glass-text");
        } else {
            self.win.add_css_class("light-glass-text");
        }
        self.glass.sync_style();
        self.win.present();
    }

    pub fn close(&self) {
        self.win.set_visible(false);
        self.glass.clear_cache();
    }
}
