use crate::app_search::{SearchText, Searchable};
use chrono::{DateTime, Local};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppCategory {
    All,
    Internet,
    Graphics,
    Multimedia,
    Games,
    Development,
    Office,
    System,
    Other,
}

impl AppCategory {
    pub const FILTER_ALL: [AppCategory; 9] = [
        AppCategory::All,
        AppCategory::Internet,
        AppCategory::Graphics,
        AppCategory::Multimedia,
        AppCategory::Games,
        AppCategory::Development,
        AppCategory::Office,
        AppCategory::System,
        AppCategory::Other,
    ];

    pub const GROUPS: [AppCategory; 8] = [
        AppCategory::Internet,
        AppCategory::Graphics,
        AppCategory::Multimedia,
        AppCategory::Games,
        AppCategory::Development,
        AppCategory::Office,
        AppCategory::System,
        AppCategory::Other,
    ];

    pub fn short_label(&self) -> &'static str {
        match self {
            AppCategory::All => "Todas",
            AppCategory::Internet => "Internet",
            AppCategory::Graphics => "Gráficos",
            AppCategory::Multimedia => "Multimedia",
            AppCategory::Games => "Juegos",
            AppCategory::Development => "Desarrollo",
            AppCategory::Office => "Oficina",
            AppCategory::System => "Sistema",
            AppCategory::Other => "Otras",
        }
    }

    pub fn section_label(&self) -> &'static str {
        match self {
            AppCategory::All => "Todas las aplicaciones",
            AppCategory::Internet => "Internet y Red",
            AppCategory::Graphics => "Gráficos y Diseño",
            AppCategory::Multimedia => "Multimedia y Audio",
            AppCategory::Games => "Juegos",
            AppCategory::Development => "Desarrollo",
            AppCategory::Office => "Oficina y Productividad",
            AppCategory::System => "Sistema y Utilidades",
            AppCategory::Other => "Otras aplicaciones",
        }
    }

    pub fn from_freedesktop(cats: &str) -> Self {
        let lower = cats.to_lowercase();
        let tokens: Vec<&str> = lower.split(';').map(|s| s.trim()).collect();
        let has = |k: &str| tokens.contains(&k);

        if has("game") {
            AppCategory::Games
        } else if has("graphics") || has("2dgraphics") || has("3dgraphics") || has("photography") {
            AppCategory::Graphics
        } else if has("audiovideo") || has("audio") || has("video") || has("music") || has("player")
        {
            AppCategory::Multimedia
        } else if has("development") || has("ide") || has("debugger") || has("programming") {
            AppCategory::Development
        } else if has("network")
            || has("webbrowser")
            || has("email")
            || has("chat")
            || has("instantmessaging")
        {
            AppCategory::Internet
        } else if has("office") || has("wordprocessor") || has("spreadsheet") || has("education") {
            AppCategory::Office
        } else if has("system")
            || has("settings")
            || has("utility")
            || has("filemanager")
            || has("terminalemulator")
        {
            AppCategory::System
        } else {
            AppCategory::Other
        }
    }
}

#[derive(Clone, Debug)]
pub struct DesktopApp {
    pub id: String,
    pub name: String,
    pub name_lower: String,
    pub generic_name: String,
    pub comment: String,
    pub exec: String,
    pub icon: String,
    pub wm_class: String,
    pub terminal: bool,
    pub categories: String,
    pub category: AppCategory,
    pub search: Rc<SearchText>,
    /// Unix timestamp (seconds) of the newest modification between the `.desktop` file
    /// and its target executable (tracks install / update date).
    pub modified_secs: u64,
}

/// Opens a folder in the file manager.
pub fn show_folder(path: &str) {
    use gtk4::gio;
    use gtk4::prelude::*;
    let uri = gio::File::for_path(path).uri().to_string();
    let token = crate::state::activation_token().unwrap_or_default();
    gtk4::glib::spawn_future_local(async move {
        let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
            return;
        };
        // The file manager runs on its own, not as something started by the shell
        let asked = bus
            .call_future(
                Some("org.freedesktop.FileManager1"),
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1",
                "ShowFolders",
                Some(&(vec![uri.clone()], token).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                20_000,
            )
            .await;
        if asked.is_err() {
            std::thread::spawn(move || {
                let _ = crate::state::user_command("systemd-run")
                    .args(["--user", "--scope", "--quiet", "--collect", "--", "xdg-open", &uri])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            });
        }
    });
}

impl DesktopApp {
    /// Launches the application in its own systemd user scope (just like PlasmaShell/kstart)
    /// so launched apps (Brave, Discord, games) NEVER pollute `miau-shell.service`'s cgroup RAM,
    /// NEVER leave `[sh] <defunct>` zombies, and stay open independently!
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
        let unit_desc = format!("MiauShell App: {}", self.name);
        let slug: String = self
            .id
            .trim_end_matches(".desktop")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
            .take(40)
            .collect();
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() % 1_000_000)
            .unwrap_or(0);
        let unit_name = format!(
            "app-{}-{}",
            if slug.is_empty() { "miau" } else { &slug },
            ts
        );

        // Run in a short-lived thread that reaps the helper process cleanly (0 zombies!)
        std::thread::spawn(move || {
            let ok = crate::state::user_command("systemd-run")
                .args([
                    "--user",
                    "--scope",
                    "--quiet",
                    "--collect",
                    &format!("--unit={unit_name}"),
                    &format!("--description={unit_desc}"),
                    "--",
                    "sh",
                    "-c",
                    &format!("setsid -f {} >/dev/null 2>&1", final_cmd),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);

            if !ok {
                let _ = crate::state::user_command("sh")
                    .arg("-c")
                    .arg(format!("setsid -f {} >/dev/null 2>&1", final_cmd))
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        });
    }

    pub fn formatted_date(&self) -> String {
        if self.modified_secs == 0 {
            return String::new();
        }
        let dt: DateTime<Local> = (UNIX_EPOCH + std::time::Duration::from_secs(self.modified_secs)).into();
        dt.format("%d/%m/%Y").to_string()
    }
}

/// The folders applications were read from and when each one last changed, to notice what gets
/// installed or removed later.
#[derive(Default)]
pub struct AppFolders(Vec<(PathBuf, Option<SystemTime>)>);

impl AppFolders {
    fn add(&mut self, dir: &Path) {
        self.0.push((dir.to_path_buf(), changed_at(dir)));
    }

    pub fn changed(&self) -> bool {
        self.0.iter().any(|(dir, before)| changed_at(dir) != *before)
    }
}

fn changed_at(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Scans standard XDG + Flatpak `.desktop` directories and returns sorted launchable apps.
pub fn scan_applications() -> (Vec<DesktopApp>, AppFolders) {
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
    let mut folders = AppFolders::default();

    for dir in dirs_to_scan {
        collect_desktop_files(&dir, &dir, &mut seen_ids, &mut apps, &mut folders);
    }

    apps.sort_by(|a, b| a.name_lower.cmp(&b.name_lower));
    (apps, folders)
}

fn collect_desktop_files(
    root: &Path,
    dir: &Path,
    seen: &mut HashSet<String>,
    out: &mut Vec<DesktopApp>,
    folders: &mut AppFolders,
) {
    // Noted before reading it, and also when it does not exist: it may appear later
    folders.add(dir);
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_desktop_files(root, &path, seen, out, folders);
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
    parse_desktop_entry(&text, id, file_mtime_secs(path))
}

/// `modified` is when the file changed, in seconds since 1970.
pub fn parse_desktop_entry(text: &str, id: String, modified: u64) -> Option<DesktopApp> {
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
            fields
                .entry(k.trim().to_string())
                .or_insert_with(|| v.trim().to_string());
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
    let category = AppCategory::from_freedesktop(&categories);

    // Compute install/update timestamp from `.desktop` mtime and executable mtime
    let bin_mtime = exec_binary_mtime(&exec);
    let modified_secs = modified.max(bin_mtime);

    let name_lower = name.to_lowercase();
    // Both languages: one may remember "System Monitor" and see "Monitor del sistema"
    let field = |key: &str| fields.get(key).map(String::as_str).unwrap_or_default();
    let search = Rc::new(SearchText::new(Searchable {
        name: &name,
        other_name: field("Name"),
        id: &id,
        exec: &exec,
        kind: &format!("{generic_name} {}", field("GenericName")),
        keywords: &format!("{} {}", field("Keywords[es]"), field("Keywords")),
        category: &format!("{} {}", category.section_label(), category.short_label()),
        description: &comment,
    }));

    Some(DesktopApp {
        id,
        name,
        name_lower,
        generic_name,
        comment,
        exec,
        icon,
        wm_class,
        terminal,
        categories,
        category,
        search,
        modified_secs,
    })
}

fn file_mtime_secs(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn exec_binary_mtime(exec: &str) -> u64 {
    let first = exec
        .split_whitespace()
        .find(|tok| !tok.contains('=') && *tok != "env")
        .unwrap_or("")
        .trim_matches('"');
    if first.is_empty() {
        return 0;
    }
    let p = Path::new(first);
    if p.is_absolute() {
        return file_mtime_secs(p);
    }
    for dir in ["/usr/bin", "/usr/local/bin"] {
        let cand = Path::new(dir).join(first);
        if cand.is_file() {
            return file_mtime_secs(&cand);
        }
    }
    0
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
    let path_env = std::env::var_os("PATH").unwrap_or_default();
    for term in ["konsole", "kitty", "alacritty", "foot", "wezterm", "xterm"] {
        for dir in std::env::split_paths(&path_env) {
            if dir.join(term).is_file() {
                return term;
            }
        }
    }
    "xterm"
}
