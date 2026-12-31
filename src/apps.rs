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
    /// Pages of the system settings, not applications.
    Settings,
}

/// What we write as the category of the pages of the system settings.
const SETTINGS_CATEGORY: &str = "x-miau-settings";

impl AppCategory {
    pub const FILTER_ALL: [AppCategory; 10] = [
        AppCategory::All,
        AppCategory::Internet,
        AppCategory::Graphics,
        AppCategory::Multimedia,
        AppCategory::Games,
        AppCategory::Development,
        AppCategory::Office,
        AppCategory::System,
        AppCategory::Other,
        AppCategory::Settings,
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
            AppCategory::Settings => "Ajustes",
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            AppCategory::All => "view-app-grid-symbolic",
            AppCategory::Internet => "applications-internet-symbolic",
            AppCategory::Graphics => "applications-graphics-symbolic",
            AppCategory::Multimedia => "applications-multimedia-symbolic",
            AppCategory::Games => "applications-games-symbolic",
            AppCategory::Development => "applications-development-symbolic",
            AppCategory::Office => "applications-office-symbolic",
            AppCategory::System => "applications-system-symbolic",
            AppCategory::Other => "applications-other-symbolic",
            AppCategory::Settings => "view-list-details-symbolic",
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
            AppCategory::Settings => "Ajustes y configuración",
        }
    }

    pub fn from_freedesktop(cats: &str) -> Self {
        let lower = cats.to_lowercase();
        let tokens: Vec<&str> = lower.split(';').map(|s| s.trim()).collect();
        let has = |k: &str| tokens.contains(&k);

        if has(SETTINGS_CATEGORY) {
            AppCategory::Settings
        } else if has("game") {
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
    /// Its `.desktop`.
    pub file: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppAction {
    pub name: String,
    pub icon: String,
    exec: String,
}

/// The `[Desktop Action ...]` groups, in the order `Actions=` gives.
fn parse_actions(text: &str) -> Vec<AppAction> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut group = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            group = name.to_string();
        } else if let Some((k, v)) = line.split_once('=').filter(|_| !line.starts_with('#')) {
            if group == "Desktop Entry" && k.trim() == "Actions" {
                order = v.split(';').map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
            } else if let Some(action) = group.strip_prefix("Desktop Action ") {
                groups.entry(action.to_string()).or_default().insert(k.trim().into(), v.trim().into());
            }
        }
    }
    order
        .iter()
        .filter_map(|id| {
            let g = groups.get(id)?;
            let name = ["Name[es_MX]", "Name[es]", "Name[es_ES]", "Name"].iter().find_map(|k| g.get(*k))?.clone();
            Some(AppAction { name, icon: g.get("Icon").cloned().unwrap_or_default(), exec: g.get("Exec")?.clone() })
        })
        .collect()
}

/// Text that the shell takes as one word, whatever it has inside.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Puts the files where `Exec=` says (`%f`, `%U`...), or at the end if it does not say.
fn fill_in(exec: &str, files: &[PathBuf]) -> String {
    let all = || files.iter().map(|f| quoted(&f.to_string_lossy())).collect::<Vec<_>>().join(" ");
    let one = || files.first().map(|f| quoted(&f.to_string_lossy())).unwrap_or_default();
    let mut placed = files.is_empty();
    let mut out = String::with_capacity(exec.len());
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some('f' | 'u') => {
                out.push_str(&one());
                placed = true;
            }
            Some('F' | 'U') => {
                out.push_str(&all());
                placed = true;
            }
            _ => {}
        }
    }
    let mut out = out.trim().to_string();
    if !placed {
        out = format!("{out} {}", all());
    }
    out
}

/// Runs a command in its own systemd scope, like Plasma does: what it opens does not count as memory
/// of the shell, leaves no zombies and stays open if the shell restarts.
fn run(id: &str, name: &str, cmd: &str, terminal: bool) {
    if cmd.is_empty() {
        return;
    }
    let cmd = if terminal { format!("{} -e {cmd}", find_terminal()) } else { cmd.to_string() };
    let slug: String = id
        .trim_end_matches(".desktop")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .take(40)
        .collect();
    let slug = if slug.is_empty() { "miau".to_string() } else { slug };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() % 1_000_000);
    let unit = format!("--unit=app-{slug}-{now}");
    let description = format!("--description=MiauShell App: {name}");
    let script = format!("setsid -f {cmd} >/dev/null 2>&1");
    // The thread waits for the command that starts it, which would be left as a zombie otherwise
    std::thread::spawn(move || {
        let quiet = |program: &str, args: &[&str]| {
            crate::state::user_command(program)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        let scope = ["--user", "--scope", "--quiet", "--collect", &unit, &description, "--", "sh", "-c", &script];
        if !quiet("systemd-run", &scope) {
            quiet("sh", &["-c", &script]);
        }
    });
}

/// Opens a file, a folder or an address with whatever program the user has for it.
pub fn open_uri(uri: &str) {
    run("abrir", uri, &format!("xdg-open {}", quoted(uri)), false);
}

/// Runs a program with these arguments, outside of the shell.
pub fn run_command(program: &str, args: &[&str]) {
    let line = std::iter::once(program.to_string()).chain(args.iter().map(|a| quoted(a))).collect::<Vec<_>>().join(" ");
    run(program, program, &line, false);
}

/// Name and icon of a `.desktop` file that may not be an application.
pub fn launcher_face(path: &Path) -> (Option<String>, Option<String>) {
    let text = fs::read_to_string(path).unwrap_or_default();
    let mut lines = text.lines().map(str::trim).skip_while(|l| *l != "[Desktop Entry]").skip(1);
    let mut fields: HashMap<&str, &str> = HashMap::new();
    for line in lines.by_ref().take_while(|l| !l.starts_with('[')) {
        if let Some((k, v)) = line.split_once('=') {
            fields.entry(k.trim()).or_insert(v.trim());
        }
    }
    let get = |keys: &[&str]| keys.iter().find_map(|k| fields.get(k)).filter(|v| !v.is_empty()).map(|v| v.to_string());
    (get(&["Name[es_MX]", "Name[es]", "Name[es_ES]", "Name"]), get(&["Icon"]))
}

/// Changes the name that a `.desktop` file shows, in every language.
pub fn rename_launcher(path: &Path, name: &str) -> std::io::Result<()> {
    let text = fs::read_to_string(path)?;
    // Same file, so that it can still be run
    fs::write(path, with_name(&text, name))
}

fn with_name(text: &str, name: &str) -> String {
    let mut inside = false;
    let mut out = String::with_capacity(text.len() + name.len());
    for line in text.lines() {
        if line.trim_start().starts_with('[') {
            inside = line.trim() == "[Desktop Entry]";
        }
        if inside && (line.starts_with("Name=") || line.starts_with("Name[")) {
            if line.starts_with("Name=") {
                out.push_str(&format!("Name={name}\n"));
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The application of a `.desktop` file, also if it asks not to be shown in menus.
pub fn read_launcher(path: &Path) -> Option<DesktopApp> {
    let id = path.file_name()?.to_string_lossy().into_owned();
    let app = parse_entry(&fs::read_to_string(path).ok()?, id, 0, true)?;
    Some(DesktopApp { file: path.to_path_buf(), ..app })
}

/// Opens the folder of a file, with it selected.
pub fn show_in_folder(uri: String) {
    ask_file_manager("ShowItems", vec![uri]);
}

/// Shows the properties of some files, in the window of the file manager.
pub fn show_properties(uris: Vec<String>) {
    ask_file_manager("ShowItemProperties", uris);
}

fn ask_file_manager(method: &'static str, uris: Vec<String>) {
    use gtk4::gio;
    use gtk4::prelude::*;
    let token = crate::state::activation_token().unwrap_or_default();
    gtk4::glib::spawn_future_local(async move {
        if let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await {
            let _ = bus
                .call_future(
                    Some("org.freedesktop.FileManager1"),
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1",
                    method,
                    Some(&(uris, token).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    20_000,
                )
                .await;
        }
    });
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
            open_uri(&uri);
        }
    });
}

impl DesktopApp {
    pub fn is_setting(&self) -> bool {
        self.category == AppCategory::Settings
    }

    pub fn launch(&self) {
        self.launch_with(&[]);
    }

    /// Opens the application, with `files` if there are any.
    pub fn launch_with(&self, files: &[PathBuf]) {
        self.note_use();
        run(&self.id, &self.name, &fill_in(&self.exec, files), self.terminal);
    }

    /// Whether it says that it can open files. A game does not: dropping something on it would start it.
    pub fn takes_files(&self) -> bool {
        ["%f", "%F", "%u", "%U"].iter().any(|code| self.exec.contains(code))
    }

    /// What else it offers to do from its icon ("Nueva ventana privada"...).
    pub fn extra_actions(&self) -> Vec<AppAction> {
        let text = fs::read_to_string(&self.file).unwrap_or_default();
        let mut found = parse_actions(&text);
        for a in &mut found {
            if a.icon.is_empty() {
                a.icon = self.icon.clone();
            }
        }
        found
    }

    fn note_use(&self) {
        let id = self.id.clone();
        std::thread::spawn(move || crate::app_facts::used(&id));
    }

    pub fn launch_action(&self, action: &AppAction) {
        self.note_use();
        run(&self.id, &self.name, &fill_in(&action.exec, &[]), self.terminal);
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

/// Pages of the system settings that do nothing here: for phones, or for what this shell does instead of Plasma.
const USELESS_PAGES: [&str; 5] = ["cellular_network", "desktoptheme", "landingpage", "mobile_", "wallpaper"];

/// What people call some pages, besides their name.
const PAGE_WORDS: [(&str, &str); 38] = [
    ("about-distro", "información equipo computadora versión hardware procesador memoria ram kernel"),
    ("access", "lupa lector contraste discapacidad"),
    ("animations", "velocidad movimiento"),
    ("autostart", "arranque iniciar programas encender"),
    ("baloofile", "indexar índice"),
    ("bluetooth", "vincular emparejar inalámbrico audífonos auriculares"),
    ("bolt", "usb dock"),
    ("clock", "reloj zona horaria calendario"),
    ("colors", "tema modo oscuro claro acento"),
    ("componentchooser", "navegador correo terminal abrir programas"),
    ("cursortheme", "cursor ratón mouse flecha tamaño"),
    ("desktoppaths", "carpetas descargas documentos escritorio"),
    ("filetypes", "extensiones abrir con mime programa"),
    ("firewall", "seguridad puertos"),
    ("fontinst", "fuentes tipografías instalar"),
    ("fonts", "fuentes tipografías texto tamaño dpi"),
    ("gamecontroller", "control joystick gamepad xbox playstation"),
    ("kaccounts", "google nube cuenta"),
    ("keyboard", "distribución idioma teclas numlock"),
    ("keys", "combinaciones hotkeys teclas"),
    ("krdpserver", "rdp compartir pantalla"),
    ("kscreen", "monitor resolución escala hdmi brillo hz frecuencia hdr rotar proyector"),
    ("kwin_virtualdesktops", "espacios workspaces"),
    ("lookandfeel", "apariencia modo oscuro claro"),
    ("mouse", "velocidad puntero clic scroll"),
    ("networkmanagement", "red internet inalámbrica ethernet cable vpn wi-fi dns ip contraseña"),
    ("nightlight", "filtro luz azul cálida"),
    ("nighttime", "amanecer atardecer oscuro"),
    ("notifications", "avisos no molestar"),
    ("powerdevilprofilesconfig", "batería suspender hibernar apagar ahorro rendimiento brillo tapa"),
    ("pulseaudio", "audio volumen micrófono altavoces bocinas audífonos salida entrada"),
    ("regionandlang", "lenguaje traducción formato moneda"),
    ("screenlocker", "bloquear contraseña"),
    ("smserver", "restaurar cerrar confirmar"),
    ("style", "apariencia widgets gtk"),
    ("touchpad", "trackpad gestos desplazamiento"),
    ("users", "cuenta contraseña avatar perfil administrador"),
    ("webshortcuts", "buscador google"),
];

/// A page of the system settings. Their files ask not to be shown in menus, and say no category.
fn read_page(text: &str, page: &str, id: String) -> Option<DesktopApp> {
    if USELESS_PAGES.iter().any(|p| page.starts_with(p)) {
        return None;
    }
    let words = PAGE_WORDS.iter().find(|(p, _)| *p == page).map_or("", |(_, words)| words);
    let ours = format!("[Desktop Entry]\nCategories={SETTINGS_CATEGORY};\nKeywords[es]={words}\n");
    parse_entry(&text.replacen("[Desktop Entry]", &ours, 1), id, 0, true)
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

    // The settings at the end: whoever looks for one application finds the real ones first
    apps.sort_by(|a, b| a.is_setting().cmp(&b.is_setting()).then_with(|| a.name_lower.cmp(&b.name_lower)));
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
    let page = id.strip_prefix("kcm_").and_then(|p| p.strip_suffix(".desktop")).map(str::to_string);
    let app = match page {
        Some(page) => read_page(&text, &page, id)?,
        None => parse_desktop_entry(&text, id, file_mtime_secs(path))?,
    };
    Some(DesktopApp { file: path.to_path_buf(), ..app })
}

/// `modified` is when the file changed, in seconds since 1970.
pub fn parse_desktop_entry(text: &str, id: String, modified: u64) -> Option<DesktopApp> {
    parse_entry(text, id, modified, false)
}

fn parse_entry(text: &str, id: String, modified: u64, hidden_too: bool) -> Option<DesktopApp> {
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
    let hidden = ["NoDisplay", "Hidden"].iter().any(|k| fields.get(*k).is_some_and(|s| s == "true"));
    if hidden && !hidden_too {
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
    // All the pages are of the same program: it tells nothing of them
    let page = category == AppCategory::Settings;
    let search = Rc::new(SearchText::new(Searchable {
        name: &name,
        other_name: field("Name"),
        id: if page { id.trim_start_matches("kcm_") } else { &id },
        exec: if page { "" } else { &exec },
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
        file: PathBuf::new(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_go_where_the_program_wants_them() {
        let files = [PathBuf::from("/tmp/a b.png"), PathBuf::from("/tmp/it's.png")];
        assert_eq!(fill_in("gwenview %U", &files), r"gwenview '/tmp/a b.png' '/tmp/it'\''s.png'");
        assert_eq!(fill_in("app --file=%f --x", &files[..1]), "app --file='/tmp/a b.png' --x");
        assert_eq!(fill_in("app", &files[..1]), "app '/tmp/a b.png'");
        assert_eq!(fill_in("app %U --100%% -n %c", &[]), "app  --100% -n");
    }

    #[test]
    fn pages_of_the_settings() {
        let text = |name: &str| format!("[Desktop Entry]\nType=Application\nNoDisplay=true\nExec=systemsettings kcm_x\nName={name}\n");
        let read = |page: &str, name: &str| read_page(&text(name), page, format!("kcm_{page}.desktop"));
        assert!(read("mobile_wifi", "Wi-Fi").is_none());
        let apps = vec![
            parse_desktop_entry("[Desktop Entry]\nType=Application\nName=Preferencias del sistema\nExec=systemsettings", "systemsettings.desktop".into(), 0).unwrap(),
            read("kscreen", "Configuración de la pantalla").unwrap(),
            read("pulseaudio", "Sonido").unwrap(),
        ];
        assert!(!apps[0].is_setting() && apps[1..].iter().all(DesktopApp::is_setting));
        assert_eq!(apps[1].exec, "systemsettings kcm_x");
        let find = |query: &str| crate::app_search::search(&apps, query).into_iter().map(|(_, i)| i).collect::<Vec<_>>();
        assert_eq!(find("resolucion"), [1]);
        assert_eq!(find("microfono"), [2]);
        assert_eq!(find("systemsettings"), [0]);
        assert_eq!(find("ajustes").len(), 3);
    }

    #[test]
    fn actions_of_an_application() {
        let text = "[Desktop Entry]\nName=Brave\nActions=new;private;missing;\n[Desktop Action private]\nName=Private\n\
                    Name[es]=Privada\nExec=brave --incognito\n[Desktop Action new]\nName=New\nExec=brave\nIcon=x\n";
        let a = parse_actions(text);
        assert_eq!(a.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["New", "Privada"]);
        assert_eq!((a[0].icon.as_str(), a[1].exec.as_str()), ("x", "brave --incognito"));
        let renamed = with_name(text, "Mi navegador");
        assert!(renamed.starts_with("[Desktop Entry]\nName=Mi navegador\nActions="));
        assert_eq!(parse_actions(&renamed).len(), 2);
    }
}
