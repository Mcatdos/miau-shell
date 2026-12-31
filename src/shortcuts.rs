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
const F1: i32 = 0x0100_0030;
const F12: i32 = 0x0100_003b;
const PAGE_UP: i32 = 0x0100_0016;
const PAGE_DOWN: i32 = 0x0100_0017;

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
    RecordRegion,
    RecordScreen,
    RecordWindow,
    SaveReplay,
    Launcher,
    /// Along the taskbar: `true` to the right.
    NextTask(bool),
    MoveTask(bool),
    Activities,
    NextActivity(bool),
    /// The task manager.
    Tasks,
}

impl Shortcut {
    fn all() -> Vec<Self> {
        let mut all: Vec<_> = (0..10).map(Self::Task).collect();
        all.extend([Self::ShowDesktop, Self::DoNotDisturb, Self::ClearNotifications, Self::Clipboard, Self::NextWallpaper, Self::Capture]);
        all.extend([Self::Launcher, Self::Activities, Self::Tasks]);
        all.extend([true, false].into_iter().flat_map(|on| [Self::NextTask(on), Self::MoveTask(on), Self::NextActivity(on)]));
        all.extend([Self::RecordRegion, Self::RecordScreen, Self::RecordWindow, Self::SaveReplay]);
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
            // The keys of these are given by `give_keys`
            Self::Capture => fixed("miau capture", "Capturar una parte de la pantalla (miau-shell)", 0),
            Self::Tasks => fixed("miau tasks", "Administrador de tareas (miau-shell)", CTRL | SHIFT | ESCAPE),
            Self::RecordRegion => fixed("miau record region", "Grabar una parte de la pantalla, o terminar (miau-shell)", 0),
            Self::RecordScreen => fixed("miau record screen", "Grabar la pantalla, o terminar (miau-shell)", 0),
            Self::RecordWindow => fixed("miau record window", "Grabar una ventana, o terminar (miau-shell)", 0),
            Self::SaveReplay => fixed("miau save replay", "Guardar los últimos segundos (miau-shell)", META | ALT | b'G' as i32),
            Self::Launcher => fixed("activate application launcher", "Activar el lanzador de aplicaciones", ALT | F1),
            Self::NextTask(true) => fixed("activate next task manager entry", "Activar la entrada siguiente del gestor de tareas", META | CTRL | PAGE_DOWN),
            Self::NextTask(false) => fixed("activate previous task manager entry", "Activar la entrada anterior del gestor de tareas", META | CTRL | PAGE_UP),
            Self::MoveTask(true) => fixed("move active task to right", "Mover adelante la entrada activa del gestor de tareas", META | CTRL | SHIFT | PAGE_DOWN),
            Self::MoveTask(false) => fixed("move active task to left", "Mover atrás la entrada activa del gestor de tareas", META | CTRL | SHIFT | PAGE_UP),
            Self::Activities => fixed("manage activities", "Mostrar el selector de actividad", META | b'Q' as i32),
            Self::NextActivity(true) => fixed("next activity", "Recorrer las actividades", 0),
            Self::NextActivity(false) => fixed("previous activity", "Recorrer las actividades (en orden inverso)", 0),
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
const ALT: i32 = 0x0800_0000;
const PRINT: i32 = 0x0100_0009;
const ESCAPE: i32 = 0x0100_0000;

fn as_keys(keys: &[i32]) -> Vec<(Vec<i32>,)> {
    keys.iter().map(|k| (vec![*k, 0, 0, 0],)).collect()
}

/// Keys that KDE gives to other programs for something the shell also does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keys {
    Capture,
    Record,
    /// The ones of the System Monitor.
    Tasks,
}

/// What each one of ours takes the place of, and with which keys.
type Swap = (Shortcut, &'static str, &'static str, &'static [i32]);

impl Keys {
    /// Whose they were.
    fn owner(self) -> (&'static str, &'static str) {
        match self {
            Self::Tasks => ("org.kde.plasma-systemmonitor.desktop", "Monitor del sistema"),
            _ => ("org.kde.spectacle.desktop", "Spectacle"),
        }
    }

    fn swaps(self) -> &'static [Swap] {
        const S: i32 = b'S' as i32;
        const R: i32 = b'R' as i32;
        match self {
            Self::Capture => &[(Shortcut::Capture, "_launch", "Iniciar Spectacle", &[META | SHIFT | S])],
            Self::Tasks => &[(Shortcut::Tasks, "_launch", "Iniciar Monitor del sistema", &[META | ESCAPE])],
            Self::Record => &[
                (Shortcut::RecordRegion, "RecordRegion", "Iniciar/detener grabación de región", &[META | SHIFT | R, META | R]),
                (Shortcut::RecordScreen, "RecordScreen", "Iniciar/detener grabación de pantalla", &[META | ALT | R]),
                (Shortcut::RecordWindow, "RecordWindow", "Iniciar/detener grabación de ventana", &[META | CTRL | R]),
            ],
        }
    }
}

/// Gives these keys to the shell (`ours`) or back to the one that KDE gives them to.
/// The rest of the keys of each one stay as they are.
pub async fn give_keys(which: Keys, ours: bool) -> bool {
    let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
        return false;
    };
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
    for (mine, theirs, name, swapped) in which.swaps() {
        let (id, text, _) = mine.details();
        let shell = [COMPONENT.to_string(), id, COMPONENT.to_string(), text];
        let (component, called) = which.owner();
        let other = [component, theirs, called, name].map(String::from);
        // A key only goes to someone else once it is free
        let order = if ours { [(&other, false), (&shell, true)] } else { [(&shell, false), (&other, true)] };
        for (action, gets_them) in order {
            let action = action.to_vec();
            let Ok(now) = call("shortcutKeys", (&action,).to_variant()).await else {
                return false;
            };
            let now = now.child_value(0).get::<Vec<(Vec<i32>,)>>().unwrap_or_default();
            let mut keys: Vec<i32> = now.iter().filter_map(|(k,)| k.first().copied()).filter(|k| *k != 0 && !swapped.contains(k)).collect();
            // The one it has when nothing has been saved yet
            if keys.is_empty() && action[1] == "_launch" && which == Keys::Capture {
                keys.push(PRINT);
            }
            if gets_them {
                keys.extend(*swapped);
            }
            if call("setForeignShortcutKeys", (&action, as_keys(&keys)).to_variant()).await.is_err() {
                return false;
            }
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
        assert_eq!(Shortcut::SaveReplay.details().2, 0x1800_0047);
        assert_eq!(Keys::Tasks.swaps()[0].3, [0x1100_0000]);
    }
}
