//! Who is in front while the TV mode is open. KWin runs `front.js`, that keeps Steam behind, puts the game in
//! front and takes the taskbar of the shell away. It knows what is being done here by the title of the window.

use gtk4::prelude::*;
use gtk4::{gio, glib};

const NAME: &str = "miau-tv";
const SCRIPT: &str = include_str!("front.js");

/// What the script reads in the title. The same ones are written in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Nothing,
    /// A game has been asked for: it takes the front, and Steam does not.
    Opening,
    /// The user wants to see the windows of Steam.
    Steam,
}

impl Doing {
    pub fn title(self) -> &'static str {
        match self {
            Doing::Nothing => "Modo TV",
            Doing::Opening => "Modo TV: abriendo",
            Doing::Steam => "Modo TV: Steam",
        }
    }
}

async fn ask(bus: &gio::DBusConnection, path: &str, interface: &str, method: &str, args: Option<glib::Variant>) -> Option<glib::Variant> {
    bus.call_future(Some("org.kde.KWin"), path, interface, method, args.as_ref(), None, gio::DBusCallFlags::NO_AUTO_START, 4000).await.ok()
}

/// Without KWin, or if it does not want it, everything stays as the windows say.
pub async fn start() -> Option<()> {
    let file = glib::user_runtime_dir().join("miau-tv-front.js");
    std::fs::write(&file, SCRIPT).ok()?;
    let bus = gio::bus_get_future(gio::BusType::Session).await.ok()?;
    let scripting = "org.kde.kwin.Scripting";
    // One that did not end well may have left its own
    ask(&bus, "/Scripting", scripting, "unloadScript", Some((NAME,).to_variant())).await;
    let id = ask(&bus, "/Scripting", scripting, "loadScript", Some((file.to_str()?, NAME).to_variant())).await?;
    let id = id.child_value(0).get::<i32>().filter(|id| *id >= 0)?;
    ask(&bus, &format!("/Scripting/Script{id}"), "org.kde.kwin.Script", "run", None).await;
    Some(())
}

/// Once the window is gone.
pub fn stop() {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let args = (NAME,).to_variant();
    let _ = bus.call_sync(Some("org.kde.KWin"), "/Scripting", "org.kde.kwin.Scripting", "unloadScript", Some(&args), None, gio::DBusCallFlags::NO_AUTO_START, 800, gio::Cancellable::NONE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_reads_the_same_titles() {
        for doing in [Doing::Opening, Doing::Steam] {
            assert!(SCRIPT.contains(&format!("\"{}\"", doing.title())));
            assert!(doing.title().starts_with(Doing::Nothing.title()));
        }
        assert!(SCRIPT.contains(&format!("\"{}\"", super::super::APP_ID.to_lowercase())));
    }
}
