//! Alt + Tab with the look of the shell. KWin is who changes the window: this only writes how it is drawn,
//! as one more of its styles, in the colors of the theme.

use crate::liquid_glass::ShellConfig;
use crate::state::SharedState;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const NAME: &str = "miau-shell";
const QML: &str = include_str!("switcher.qml");
const ABOUT: &str = r#"{
    "KPackageStructure": "KWin/WindowSwitcher",
    "KPlugin": { "Id": "miau-shell", "Name": "miau-shell", "Description": "Con los colores de miau-shell", "License": "MIT" },
    "X-Plasma-API": "declarativeappletscript"
}
"#;

fn folder() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("kwin/tabbox").join(NAME))
}

fn painted(theme: &crate::theme::Theme, dark: bool) -> String {
    let glass = theme.glass(dark);
    let ink = if dark { theme.text.hex() } else { "#0F172A".into() };
    QML.replace("@GLASS@", &glass.hex())
        .replace("@INK@", &ink)
        .replace("@ACCENT@", &theme.accent.hex())
        .replace("@ROUND@", &format!("{:.2}", theme.roundness))
}

/// Writes it again if the theme has changed. Says whether it did.
fn write(c: &ShellConfig) -> bool {
    let text = painted(&c.theme, c.dark);
    let Some(folder) = folder() else { return false };
    let file = folder.join("contents/ui/main.qml");
    if std::fs::read_to_string(&file).is_ok_and(|t| t == text) {
        return false;
    }
    let _ = std::fs::create_dir_all(folder.join("contents/ui"));
    let _ = std::fs::write(folder.join("metadata.json"), ABOUT);
    std::fs::write(file, text).is_ok()
}

fn set_layout(name: &str) -> std::thread::JoinHandle<()> {
    let name = name.to_string();
    std::thread::spawn(move || {
        let quiet = |program: &str, args: &[&str]| {
            let _ = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        };
        quiet("kwriteconfig6", &["--file", "kwinrc", "--group", "TabBox", "--key", "LayoutName", &name]);
        quiet("busctl", &["--user", "call", "org.kde.KWin", "/KWin", "org.kde.KWin", "reconfigure"]);
    })
}

/// The style that KWin uses now, if it is another one, to give it back.
fn layout_now() -> String {
    let out = Command::new("kreadconfig6").args(["--file", "kwinrc", "--group", "TabBox", "--key", "LayoutName"]).stderr(Stdio::null()).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

pub fn turn(state: &SharedState, on: bool) {
    turn_in(&mut state.borrow_mut().config, on);
}

/// It goes on in another thread.
pub fn turn_in(c: &mut ShellConfig, on: bool) -> std::thread::JoinHandle<()> {
    let telling = if on {
        write(c);
        let before = layout_now();
        if before != NAME {
            c.switcher_before = before;
        }
        set_layout(NAME)
    } else {
        set_layout(if c.switcher_before.is_empty() { "org.kde.breeze.desktop" } else { &c.switcher_before })
    };
    c.switcher_ours = on;
    c.save();
    telling
}

/// Nothing of it stays among the styles of KWin.
pub fn uninstall() {
    if let Some(folder) = folder() {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// Follows the theme.
pub fn follow(state: &SharedState) {
    let update = {
        let state = state.clone();
        move || {
            if state.borrow().config.switcher_ours {
                write(&state.borrow().config);
            }
        }
    };
    update();
    state.borrow_mut().on_change.push(std::rc::Rc::new(update));
}

#[cfg(test)]
mod tests {
    #[test]
    fn nothing_is_left_to_fill() {
        let q = super::painted(&crate::theme::Theme::default(), true);
        assert!(!q.contains('@') && q.contains("#38BDF8") && q.contains("TabBoxSwitcher"));
    }
}
