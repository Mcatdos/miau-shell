use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug)]
pub struct DesktopApp {
    pub id: String,
    pub name: String,
    pub generic_name: String,
    pub comment: String,
    pub exec: String,
    pub icon: String,
    pub wm_class: String,
    pub terminal: bool,
    pub categories: String,
}

impl DesktopApp {
    /// Launches the application detached from `miau-shell` so it stays open independently.
    pub fn launch(&self) {
        let cmd = strip_field_codes(&self.exec);
        if cmd.is_empty() {
            return;
        }
        let final_cmd = if self.terminal {
            let term = find_terminal();
            format!("{} -e {}", term, cmd)
        } else {
            cmd
        };

        let _ = Command::new("sh")
            .arg("-c")
            .arg(format!("setsid -f {} >/dev/null 2>&1", final_cmd))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }

    pub fn matches_query(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        self.name.to_lowercase().contains(&q)
            || self.generic_name.to_lowercase().contains(&q)
            || self.comment.to_lowercase().contains(&q)
            || self.exec.to_lowercase().contains(&q)
            || self.categories.to_lowercase().contains(&q)
    }
}

/// Scans standard XDG + Flatpak `.desktop` directories and returns sorted launchable apps.
pub fn scan_applications() -> Vec<DesktopApp> {
    let mut dirs_to_scan: Vec<PathBuf> = Vec::new();
    if let Some(data_local) = dirs::data_local_dir() {
        dirs_to_scan.push(data_local.join("applications"));
        dirs_to_scan.push(data_local.join("flatpak/exports/share/applications"));
    }
    dirs_to_scan.push(PathBuf::from("/usr/local/share/applications"));
    dirs_to_scan.push(PathBuf::from("/usr/share/applications"));
    dirs_to_scan.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));

    let mut seen_ids = HashSet::new();
    let mut apps = Vec::new();

    for dir in dirs_to_scan {
        collect_desktop_files(&dir, &dir, &mut seen_ids, &mut apps);
    }

    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps
}

fn collect_desktop_files(
    root: &Path,
    dir: &Path,
    seen: &mut HashSet<String>,
    out: &mut Vec<DesktopApp>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_desktop_files(root, &path, seen, out);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('/', "-");
        if seen.contains(&rel) {
            continue;
        }
        seen.insert(rel.clone());
        if let Some(app) = parse_desktop_file(&path, rel) {
            out.push(app);
        }
    }
}

fn parse_desktop_file(path: &Path, id: String) -> Option<DesktopApp> {
    let text = fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut fields: HashMap<String, String> = HashMap::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            fields.entry(k.trim().to_string()).or_insert_with(|| v.trim().to_string());
        }
    }

    if fields.get("Type").map(|s| s.as_str()) != Some("Application") {
        return None;
    }
    if fields.get("NoDisplay").map(|s| s == "true").unwrap_or(false)
        || fields.get("Hidden").map(|s| s == "true").unwrap_or(false)
    {
        return None;
    }

    let exec = fields.get("Exec")?.clone();
    if exec.is_empty() {
        return None;
    }

    let name = fields
        .get("Name[es]")
        .or_else(|| fields.get("Name[es_MX]"))
        .or_else(|| fields.get("Name[es_ES]"))
        .or_else(|| fields.get("Name"))?
        .clone();

    let generic_name = fields
        .get("GenericName[es]")
        .or_else(|| fields.get("GenericName"))
        .cloned()
        .unwrap_or_default();

    let comment = fields
        .get("Comment[es]")
        .or_else(|| fields.get("Comment"))
        .cloned()
        .unwrap_or_default();

    let icon = fields
        .get("Icon")
        .cloned()
        .unwrap_or_else(|| "application-x-executable".to_string());

    let wm_class = fields
        .get("StartupWMClass")
        .cloned()
        .unwrap_or_default();

    let terminal = fields.get("Terminal").map(|s| s == "true").unwrap_or(false);
    let categories = fields.get("Categories").cloned().unwrap_or_default();

    Some(DesktopApp {
        id,
        name,
        generic_name,
        comment,
        exec,
        icon,
        wm_class,
        terminal,
        categories,
    })
}

/// Picks smart default pinned apps from whatever is actually installed on the user's PC.
pub fn pick_default_pinned(apps: &[DesktopApp]) -> Vec<String> {
    let preferred = [
        "firefox",
        "brave",
        "chromium",
        "google-chrome",
        "zen",
        "org.kde.dolphin",
        "thunar",
        "nautilus",
        "org.kde.konsole",
        "alacritty",
        "kitty",
        "ghostty",
        "code",
        "org.kde.kate",
        "systemsettings",
        "spotify",
        "discord",
        "vesktop",
    ];

    let mut chosen = Vec::new();
    for needle in preferred {
        if chosen.len() >= 6 {
            break;
        }
        if let Some(app) = apps.iter().find(|a| {
            let id_l = a.id.to_lowercase();
            id_l == format!("{needle}.desktop") || id_l.contains(needle)
        }) {
            if !chosen.contains(&app.id) {
                chosen.push(app.id.clone());
            }
        }
    }

    if chosen.is_empty() {
        for app in apps.iter().take(5) {
            chosen.push(app.id.clone());
        }
    }
    chosen
}

fn strip_field_codes(exec: &str) -> String {
    let mut out = String::with_capacity(exec.len());
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            if let Some(&next) = chars.peek() {
                if next == '%' {
                    out.push('%');
                }
                chars.next();
                continue;
            }
        }
        out.push(c);
    }
    out.trim().to_string()
}

fn find_terminal() -> &'static str {
    for term in ["konsole", "kitty", "alacritty", "foot", "wezterm", "xterm"] {
        if Command::new("which")
            .arg(term)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            return term;
        }
    }
    "xterm"
}
