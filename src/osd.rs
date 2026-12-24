//! What appears for a moment when the volume, the brightness and the like change. The rest of KDE asks
//! the desktop to show it (`org.kde.osdService`), so nothing has to be watched from here.

use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::kwin_glass_bridge as kwin;
use crate::state::SharedState;
use crate::{sys_control, ui};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const OSD_XML: &str = r#"
<node>
  <interface name='org.kde.osdService'>
    <method name='brightnessChanged'><arg type='i' direction='in'/></method>
    <method name='screenBrightnessChanged'>
      <arg type='i' direction='in'/><arg type='s' direction='in'/><arg type='s' direction='in'/>
      <arg type='i' direction='in'/><arg type='(iiii)' direction='in'/>
    </method>
    <method name='keyboardBrightnessChanged'><arg type='i' direction='in'/></method>
    <method name='volumeChanged'><arg type='i' direction='in'/><arg type='i' direction='in'/></method>
    <method name='microphoneVolumeChanged'><arg type='i' direction='in'/></method>
    <method name='mediaPlayerVolumeChanged'>
      <arg type='i' direction='in'/><arg type='s' direction='in'/><arg type='s' direction='in'/>
    </method>
    <method name='kbdLayoutChanged'><arg type='s' direction='in'/></method>
    <method name='virtualDesktopChanged'><arg type='s' direction='in'/></method>
    <method name='touchpadEnabledChanged'><arg type='b' direction='in'/></method>
    <method name='wifiEnabledChanged'><arg type='b' direction='in'/></method>
    <method name='bluetoothEnabledChanged'><arg type='b' direction='in'/></method>
    <method name='wwanEnabledChanged'><arg type='b' direction='in'/></method>
    <method name='virtualKeyboardEnabledChanged'><arg type='b' direction='in'/></method>
    <method name='powerManagementInhibitedChanged'><arg type='b' direction='in'/></method>
    <method name='powerProfileChanged'><arg type='s' direction='in'/></method>
    <method name='showText'><arg type='s' direction='in'/><arg type='s' direction='in'/></method>
    <method name='hide'/>
  </interface>
</node>
"#;

#[derive(Clone, Debug, PartialEq)]
enum Shown {
    /// Icon, value and the value of a full bar.
    Level(String, i32, i32),
    Text(String, String),
}

#[derive(Clone)]
pub struct Osd {
    win: gtk4::Window,
    glass: GlassPanel,
    icon: gtk4::Image,
    bar: gtk4::ProgressBar,
    value: gtk4::Label,
    text: gtk4::Label,
    turn: Rc<Cell<u64>>,
}

impl Osd {
    pub fn new(app: &gtk4::Application, state: SharedState, monitor: Option<&gdk::Monitor>) -> Self {
        let win = gtk4::Window::builder()
            .application(app)
            .title("MiauShell OSD")
            .decorated(false)
            .resizable(false)
            .build();
        win.set_hide_on_close(true);
        win.add_css_class("transparent-window");
        if gtk4_layer_shell::is_supported() {
            win.init_layer_shell();
            win.set_monitor(monitor);
            win.set_namespace(Some("miau-osd"));
            win.set_layer(Layer::Overlay);
            win.set_anchor(Edge::Bottom, true);
            win.set_margin(Edge::Bottom, 28);
            win.set_keyboard_mode(KeyboardMode::None);
        }

        let row = ui::hbox(12);
        row.add_css_class("level");
        let icon = ui::icon("audio-volume-medium-symbolic", 22);
        let bar = gtk4::ProgressBar::new();
        bar.add_css_class("level-bar");
        bar.set_size_request(190, -1);
        bar.set_valign(gtk4::Align::Center);
        let value = gtk4::Label::new(None);
        value.add_css_class("level-value");
        value.set_width_chars(5);
        value.set_xalign(1.0);
        let text = ui::label("", "level-text");
        row.append(&icon);
        row.append(&bar);
        row.append(&value);
        row.append(&text);

        let glass = {
            let st = state.clone();
            GlassPanel::new(
                state.clone(),
                GlassPanelOptions::popup(18.0),
                Some(Rc::new(move |w, h| {
                    let st = st.borrow();
                    let bottom = st.screen_h as f32 - st.dock_reserved_bottom as f32 - 28.0;
                    ((st.screen_w as f32 - w as f32) * 0.5, bottom - h as f32)
                })),
            )
        };
        glass.set_content(&row);
        win.set_child(Some(&glass.overlay));

        win.connect_show(|w| {
            kwin::hold_whole_window(kwin::SLOT_PREVIEW, kwin::WIN_PREVIEW);
            // Clicks go through it, to whatever is behind
            if let Some(surface) = w.surface() {
                surface.set_input_region(Some(&gtk4::cairo::Region::create()));
            }
        });
        win.connect_hide(|_| kwin::release_whole_window(kwin::SLOT_PREVIEW));
        {
            let win = win.clone();
            state.borrow_mut().on_monitor_change.push(Rc::new(move |mon| {
                if gtk4_layer_shell::is_supported() {
                    win.set_visible(false);
                    win.set_monitor(Some(mon));
                }
            }));
        }

        let osd = Self { win, glass, icon, bar, value, text, turn: Rc::default() };
        osd.serve(state);
        osd
    }

    fn serve(&self, state: SharedState) {
        let info = gio::DBusNodeInfo::for_xml(OSD_XML)
            .ok()
            .and_then(|node| node.lookup_interface("org.kde.osdService"));
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE);
        let (Some(info), Ok(bus)) = (info, bus) else {
            return;
        };
        let me = self.clone();
        // It stays registered as long as the shell lives
        let _ = bus
            .register_object("/org/kde/osdService", &info)
            .method_call(move |_, _, _, _, method, args, call| {
                match wanted(method, &args) {
                    Some(shown) => {
                        me.style(state.borrow().config.dark);
                        me.show(shown);
                    }
                    None => me.win.set_visible(false),
                }
                call.return_value(None);
                crate::state::notify_status_change(&state);
            })
            .build();
    }

    /// The same as the volume keys show, for the changes made from the taskbar.
    pub fn volume(&self, pct: u32, muted: bool) {
        self.show(volume(if muted { 0 } else { pct as i32 }, 100));
    }

    pub fn message(&self, icon: &str, text: &str) {
        self.show(Shown::Text(icon.into(), text.into()));
    }

    pub fn hide(&self) {
        self.win.set_visible(false);
    }

    fn style(&self, dark: bool) {
        if dark {
            self.win.remove_css_class("light-glass-text");
        } else {
            self.win.add_css_class("light-glass-text");
        }
        self.glass.sync_style();
    }

    fn show(&self, what: Shown) {
        let level = matches!(what, Shown::Level(..));
        self.bar.set_visible(level);
        self.value.set_visible(level);
        self.text.set_visible(!level);
        let ms = match what {
            Shown::Level(icon, value, full) => {
                self.icon.set_icon_name(Some(&icon));
                self.bar.set_fraction((value as f64 / full.max(1) as f64).clamp(0.0, 1.0));
                self.value.set_text(&format!("{value}%"));
                1500
            }
            Shown::Text(icon, text) => {
                self.icon.set_icon_name(Some(&icon));
                self.text.set_text(&text);
                2200
            }
        };
        self.win.present();
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(ms), move || {
            if me.turn.get() == turn {
                me.win.set_visible(false);
                me.glass.clear_cache();
            }
        });
    }
}

fn volume(pct: i32, full: i32) -> Shown {
    Shown::Level(sys_control::volume_icon_name(pct.max(0) as u32, pct <= 0).into(), pct, full)
}

/// What KDE asks to show. `None` is to hide it.
fn wanted(method: &str, args: &glib::Variant) -> Option<Shown> {
    let number = |i: usize| args.child_value(i).get::<i32>().unwrap_or(0);
    let words = |i: usize| args.child_value(i).get::<String>().unwrap_or_default();
    let switch = |on_icon: &str, off_icon: &str, name: &str, o: &str| {
        let on = args.child_value(0).get::<bool>().unwrap_or(false);
        let state = if on { "activad" } else { "desactivad" };
        Shown::Text(if on { on_icon } else { off_icon }.into(), format!("{name} {state}{o}"))
    };
    Some(match method {
        "volumeChanged" => volume(number(0), number(1)),
        "brightnessChanged" | "screenBrightnessChanged" => {
            Shown::Level("brightness-high-symbolic".into(), number(0), 100)
        }
        "keyboardBrightnessChanged" => Shown::Level("input-keyboard-symbolic".into(), number(0), 100),
        "microphoneVolumeChanged" => {
            let icon = if number(0) <= 0 { "microphone-sensitivity-muted-symbolic" } else { "audio-input-microphone-symbolic" };
            Shown::Level(icon.into(), number(0), 100)
        }
        "mediaPlayerVolumeChanged" => Shown::Level("emblem-music-symbolic".into(), number(0), 100),
        "kbdLayoutChanged" => Shown::Text("input-keyboard-symbolic".into(), words(0)),
        "virtualDesktopChanged" => Shown::Text("user-desktop-symbolic".into(), words(0)),
        "touchpadEnabledChanged" => switch("input-touchpad-on", "input-touchpad-off", "Panel táctil", "o"),
        "wifiEnabledChanged" => {
            switch("network-wireless-signal-excellent-symbolic", "network-wireless-offline-symbolic", "Wi-Fi", "o")
        }
        "bluetoothEnabledChanged" => {
            switch("network-bluetooth-activated-symbolic", "network-bluetooth-inactive-symbolic", "Bluetooth", "o")
        }
        "wwanEnabledChanged" => {
            switch("network-mobile-100-symbolic", "network-mobile-off", "Red móvil", "a")
        }
        "virtualKeyboardEnabledChanged" => {
            switch("input-keyboard-virtual-on", "input-keyboard-virtual-off", "Teclado en pantalla", "o")
        }
        "powerManagementInhibitedChanged" => {
            let blocked = args.child_value(0).get::<bool>().unwrap_or(false);
            let text = if blocked { "La pantalla no se apagará sola" } else { "La pantalla se apagará sola" };
            Shown::Text("system-suspend-symbolic".into(), text.into())
        }
        "powerProfileChanged" => {
            let (icon, name) = match words(0).as_str() {
                "performance" => ("battery-profile-performance-symbolic", "Rendimiento"),
                "power-saver" => ("battery-profile-powersave-symbolic", "Ahorro de energía"),
                _ => ("speedometer-symbolic", "Equilibrado"),
            };
            Shown::Text(icon.into(), name.into())
        }
        "showText" => Shown::Text(words(0), words(1)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_request_has_something_to_show() {
        let node = gio::DBusNodeInfo::for_xml(OSD_XML).unwrap();
        let info = node.lookup_interface("org.kde.osdService").unwrap();
        let requests = [
            ("brightnessChanged", (40i32,).to_variant()),
            ("screenBrightnessChanged", (40i32, "x", "y", 0i32, (0i32, 0i32, 9i32, 9i32)).to_variant()),
            ("keyboardBrightnessChanged", (40i32,).to_variant()),
            ("volumeChanged", (40i32, 150i32).to_variant()),
            ("microphoneVolumeChanged", (40i32,).to_variant()),
            ("mediaPlayerVolumeChanged", (40i32, "x", "y").to_variant()),
            ("kbdLayoutChanged", ("x",).to_variant()),
            ("virtualDesktopChanged", ("x",).to_variant()),
            ("touchpadEnabledChanged", (true,).to_variant()),
            ("wifiEnabledChanged", (true,).to_variant()),
            ("bluetoothEnabledChanged", (true,).to_variant()),
            ("wwanEnabledChanged", (true,).to_variant()),
            ("virtualKeyboardEnabledChanged", (true,).to_variant()),
            ("powerManagementInhibitedChanged", (true,).to_variant()),
            ("powerProfileChanged", ("performance",).to_variant()),
            ("showText", ("x", "y").to_variant()),
        ];
        assert_eq!(OSD_XML.matches("<method ").count(), requests.len() + 1);
        for (method, args) in requests {
            assert!(info.lookup_method(method).is_some(), "{method}");
            assert!(wanted(method, &args).is_some(), "{method}");
        }
        assert_eq!(wanted("hide", &().to_variant()), None);
        let muted = wanted("volumeChanged", &(0i32, 100i32).to_variant()).unwrap();
        assert_eq!(muted, Shown::Level("audio-volume-muted-symbolic".into(), 0, 100));
        let off = wanted("touchpadEnabledChanged", &(false,).to_variant()).unwrap();
        assert_eq!(off, Shown::Text("input-touchpad-off".into(), "Panel táctil desactivado".into()));
    }
}
