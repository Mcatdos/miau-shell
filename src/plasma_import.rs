use crate::apps::DesktopApp;
use std::fs;
use std::process::Command;

/// Imports pinned app desktop IDs from KDE Plasma's `plasma-org.kde.plasma.desktop-appletsrc`
/// (`org.kde.plasma.icontasks` / `org.kde.plasma.taskmanager` `launchers=` setting).
pub fn read_plasma_pinned_apps(installed_apps: &[DesktopApp]) -> Vec<String> {
    let Some(cfg_dir) = dirs::config_dir() else {
        return Vec::new();
    };
    let path = cfg_dir.join("plasma-org.kde.plasma.desktop-appletsrc");
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };

    let mut raw_entries: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("launchers=") {
            for item in rest.split(',') {
                let s = item.trim();
                if !s.is_empty() {
                    raw_entries.push(s.to_string());
                }
            }
        }
    }

    let mut resolved = Vec::new();
    for raw in raw_entries {
        if let Some(id) = resolve_plasma_launcher_token(&raw, installed_apps) {
            if !resolved.contains(&id) {
                resolved.push(id);
            }
        }
    }
    resolved
}

fn resolve_plasma_launcher_token(token: &str, apps: &[DesktopApp]) -> Option<String> {
    if let Some(pref) = token.strip_prefix("preferred://") {
        let desktop_id = match pref {
            "filemanager" => query_xdg_default_mime("inode/directory")
                .or_else(|| Some("org.kde.dolphin.desktop".to_string())),
            "browser" => query_xdg_default_browser()
                .or_else(|| query_xdg_default_mime("x-scheme-handler/https")),
            "mailer" => query_xdg_default_mime("x-scheme-handler/mailto"),
            "terminal" => Some("org.kde.konsole.desktop".to_string()),
            _ => None,
        }?;
        return match_installed_id(&desktop_id, apps);
    }

    if let Some(app_part) = token.strip_prefix("applications:") {
        return match_installed_id(app_part.trim(), apps);
    }

    if let Some(file_part) = token.strip_prefix("file://") {
        let fname = file_part.rsplit('/').next().unwrap_or(file_part).trim();
        return match_installed_id(fname, apps);
    }

    match_installed_id(token, apps)
}

fn match_installed_id(candidate: &str, apps: &[DesktopApp]) -> Option<String> {
    if candidate.is_empty() {
        return None;
    }
    let clean = candidate.rsplit('/').next().unwrap_or(candidate);
    let clean_l = clean.to_lowercase();
    let with_ext = if clean_l.ends_with(".desktop") {
        clean_l.clone()
    } else {
        format!("{clean_l}.desktop")
    };

    // 1. Exact ID match
    if let Some(a) = apps.iter().find(|a| a.id == clean) {
        return Some(a.id.clone());
    }
    // 2. Case-insensitive match
    if let Some(a) = apps
        .iter()
        .find(|a| a.id.to_lowercase() == clean_l || a.id.to_lowercase() == with_ext)
    {
        return Some(a.id.clone());
    }
    // 3. Suffix match (e.g. `dolphin.desktop` -> `org.kde.dolphin.desktop`)
    let stem = with_ext.strip_suffix(".desktop").unwrap_or(&with_ext);
    apps.iter()
        .find(|a| {
            let id_l = a.id.to_lowercase();
            id_l.ends_with(&format!(".{with_ext}")) || a.wm_class.to_lowercase() == stem
        })
        .map(|a| a.id.clone())
}

fn query_xdg_default_mime(mime: &str) -> Option<String> {
    let out = Command::new("xdg-mime")
        .args(["query", "default", mime])
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn query_xdg_default_browser() -> Option<String> {
    let out = Command::new("xdg-settings")
        .args(["get", "default-web-browser"])
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Checks if `natsuki-pet` is currently running on the user's system.
pub fn is_natsuki_pet_running() -> bool {
    Command::new("pgrep")
        .args(["-x", "natsuki-pet"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Calls Natsuki Pet's D-Bus `pirouette` method natively via GIO (0 subprocesses, 0 zombies!).
pub fn trigger_natsuki_pirouette() {
    use gtk4::gio;
    if let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        conn.call(
            Some("org.natsuki.Pet"),
            "/Pet",
            "org.natsuki.Pet",
            "pirouette",
            None,
            None,
            gio::DBusCallFlags::NONE,
            500,
            gio::Cancellable::NONE,
            |_| {},
        );
    }
}
