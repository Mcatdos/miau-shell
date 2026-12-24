//! Global shortcuts that belonged to Plasma's desktop. They are asked to KWin under its same name, so the
//! keys the user chose in System Settings keep working, and that is still the place to change them.

use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::rc::Rc;

const SERVICE: &str = "org.kde.kglobalaccel";
const COMPONENT: &str = "plasmashell";

/// Qt's codes for the keys.
const META: i32 = 0x1000_0000;
const CTRL: i32 = 0x0400_0000;
const F12: i32 = 0x0100_003b;

/// `setShortcutKeys`: use these keys, unless there are others saved.
const SET_PRESENT: u32 = 2;
/// `setShortcutKeys`: these are the ones "Restore" goes back to.
const IS_DEFAULT: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    /// Application of the taskbar, counting from 0.
    Task(usize),
    ShowDesktop,
    DoNotDisturb,
    ClearNotifications,
    Clipboard,
    NextWallpaper,
    Capture,
}

impl Shortcut {
    fn all() -> Vec<Self> {
        let mut all: Vec<_> = (0..10).map(Self::Task).collect();
        all.extend([Self::ShowDesktop, Self::DoNotDisturb, Self::ClearNotifications, Self::Clipboard, Self::NextWallpaper, Self::Capture]);
        all
    }

    /// Name Plasma gave it, the text shown in System Settings, and its keys when there are none saved.
    fn details(self) -> (String, String, i32) {
        let fixed = |id: &str, text: &str, key| (id.to_string(), text.to_string(), key);
        match self {
            Self::Task(i) => {
                let key = if i < 9 { META | (b'1' as i32 + i as i32) } else { 0 };
                let n = i + 1;
                (format!("activate task manager entry {n}"), format!("Activar la entrada {n} del gestor de tareas"), key)
            }
            Self::ShowDesktop => fixed("show dashboard", "Mostrar el escritorio", CTRL | F12),
            Self::DoNotDisturb => fixed("toggle do not disturb", "Conmutar no molestar", 0),
            Self::ClearNotifications => fixed("clear history", "Borrar el historial de notificaciones", 0),
            // Its key is given by `take_capture_key`
            Self::Capture => fixed("miau capture", "Capturar una parte de la pantalla (miau-shell)", 0),
            Self::NextWallpaper => fixed("Slideshow Wallpaper Next Image", "Siguiente imagen de fondo del escritorio", 0),
            Self::Clipboard => {
                fixed("show-on-mouse-pos", "Mostrar elementos del portapapeles en la posición del ratón", META | b'V' as i32)
            }
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::all().into_iter().find(|s| s.details().0 == id)
    }
}

/// `run` is called every time one of them is pressed, and `ready` once KWin knows them.
pub fn listen(run: impl Fn(Shortcut) + 'static, ready: impl Fn() + 'static) {
    let ready = Rc::new(ready);
    let run = Rc::new(run);
    let listening = std::cell::Cell::new(false);
    // KWin loses them when it restarts
    gio::bus_watch_name(
        gio::BusType::Session,
        SERVICE,
        gio::BusNameWatcherFlags::NONE,
        move |bus, _, _| {
            let ready = ready.clone();
            if !listening.replace(true) {
                subscribe(&bus, run.clone());
            }
            glib::spawn_future_local(async move {
                for s in Shortcut::all() {
                    let _ = register(&bus, s).await;
                }
                ready();
            });
        },
        |_, _| {},
    );
}

#[allow(deprecated)] // `subscribe_to_signal` ends with the value it returns, and this never ends
fn subscribe(bus: &gio::DBusConnection, run: Rc<dyn Fn(Shortcut)>) {
    bus.signal_subscribe(
        Some(SERVICE),
        Some("org.kde.kglobalaccel.Component"),
        Some("globalShortcutPressed"),
        Some(&format!("/component/{COMPONENT}")),
        None,
        gio::DBusSignalFlags::NONE,
        move |_, _, _, _, _, args| {
            let id = args.child_value(1).get::<String>().unwrap_or_default();
            if let Some(s) = Shortcut::from_id(&id) {
                run(s);
            }
        },
    );
}

async fn register(bus: &gio::DBusConnection, s: Shortcut) -> Result<(), glib::Error> {
    let (id, text, key) = s.details();
    let action = vec![COMPONENT.to_string(), id, COMPONENT.to_string(), text];
    let keys: Vec<(Vec<i32>,)> = if key == 0 { Vec::new() } else { vec![(vec![key, 0, 0, 0],)] };
    let call = |method: &'static str, args: glib::Variant| {
        bus.call_future(
            Some(SERVICE),
            "/kglobalaccel",
            "org.kde.KGlobalAccel",
            method,
            Some(&args),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            5000,
        )
    };
    call("doRegister", (&action,).to_variant()).await?;
    call("setShortcutKeys", (&action, &keys, IS_DEFAULT).to_variant()).await?;
    call("setShortcutKeys", (&action, &keys, SET_PRESENT).to_variant()).await?;
    Ok(())
}

const SHIFT: i32 = 0x0200_0000;
const PRINT: i32 = 0x0100_0009;

fn as_keys(keys: &[i32]) -> Vec<(Vec<i32>,)> {
    keys.iter().map(|k| (vec![*k, 0, 0, 0],)).collect()
}

/// Meta+Shift+S opens the capture of the shell (`ours`) or Spectacle, which is what KDE gives it to.
/// The rest of the keys of each one stay as they are.
pub async fn give_capture_key(ours: bool) -> bool {
    let key = META | SHIFT | b'S' as i32;
    let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
        return false;
    };
    let (id, text, _) = Shortcut::Capture.details();
    let shell = [COMPONENT.to_string(), id, COMPONENT.to_string(), text];
    let spectacle = ["org.kde.spectacle.desktop", "_launch", "Spectacle", "Iniciar Spectacle"].map(String::from);
    let call = |method: &'static str, args: glib::Variant| {
        bus.call_future(
            Some(SERVICE),
            "/kglobalaccel",
            "org.kde.KGlobalAccel",
            method,
            Some(&args),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            5000,
        )
    };
    // A key only goes to someone else once it is free
    let order = if ours { [(&spectacle, false), (&shell, true)] } else { [(&shell, false), (&spectacle, true)] };
    for (action, gets_it) in order {
        let action = action.to_vec();
        let Ok(now) = call("shortcutKeys", (&action,).to_variant()).await else {
            return false;
        };
        let now = now.child_value(0).get::<Vec<(Vec<i32>,)>>().unwrap_or_default();
        let mut keys: Vec<i32> = now.iter().filter_map(|(k,)| k.first().copied()).filter(|k| *k != 0 && *k != key).collect();
        // The one it has when nothing has been saved yet
        if keys.is_empty() && action[1] == "_launch" {
            keys.push(PRINT);
        }
        if gets_it {
            keys.push(key);
        }
        if call("setForeignShortcutKeys", (&action, as_keys(&keys)).to_variant()).await.is_err() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_go_both_ways() {
        for s in Shortcut::all() {
            assert_eq!(Shortcut::from_id(&s.details().0), Some(s));
        }
        assert_eq!(Shortcut::Task(0).details().2, 0x1000_0031);
        assert_eq!(Shortcut::from_id("activate task manager entry 10"), Some(Shortcut::Task(9)));
        assert_eq!(Shortcut::from_id("cycle-panels"), None);
    }
}
