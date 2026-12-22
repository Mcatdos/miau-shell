use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug)]
pub struct KdePlasmoidInfo {
    pub plugin_id: String,
    pub name: String,
    pub description: String,
    pub icon: String,
}

impl KdePlasmoidInfo {
    /// Launches this KDE Plasma 6 widget standalone via `plasmawindowed` in its own
    /// systemd user scope (0 zombies, 0 command injection!).
    pub fn launch(&self) {
        let pid = self.plugin_id.clone();
        std::thread::spawn(move || {
            let ok = crate::state::user_command("systemd-run")
                .args([
                    "--user",
                    "--scope",
                    "--quiet",
                    "--collect",
                    "--",
                    "sh",
                    "-c",
                    "setsid -f plasmawindowed \"$1\" >/dev/null 2>&1",
                    "_",
                    &pid,
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !ok {
                let _ = crate::state::user_command("sh")
                    .args([
                        "-c",
                        "setsid -f plasmawindowed \"$1\" >/dev/null 2>&1",
                        "_",
                        &pid,
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        });
    }
}

/// Scans KDE Plasma 6 plasmoids from both KPackage directories and compiled Qt6 plasma applet plugins.
pub fn scan_kde_plasmoids() -> Vec<KdePlasmoidInfo> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    // 1. KPackage directories (/usr/share/plasma/plasmoids & ~/.local/share/plasma/plasmoids)
    let mut dirs_to_scan = Vec::new();
    if let Some(local) = dirs::data_local_dir() {
        dirs_to_scan.push(local.join("plasma/plasmoids"));
    }
    dirs_to_scan.push(PathBuf::from("/usr/share/plasma/plasmoids"));

    for dir in dirs_to_scan {
        if let Ok(entries) = fs::read_dir(&dir) {
            for e in entries.flatten() {
                let p = e.path();
                let meta = p.join("metadata.json");
                if !meta.is_file() {
                    continue;
                }
                let plugin_id = e.file_name().to_string_lossy().to_string();
                if is_internal_containment(&plugin_id) || !seen.insert(plugin_id.clone()) {
                    continue;
                }
                if let Some(info) = parse_plasmoid_metadata(&meta, &plugin_id) {
                    out.push(info);
                }
            }
        }
    }

    // 2. Compiled Qt6 Plasma 6 built-in applets (/usr/lib/qt6/plugins/plasma/applets/*.so)
    let qt_plugins = Path::new("/usr/lib/qt6/plugins/plasma/applets");
    if let Ok(entries) = fs::read_dir(qt_plugins) {
        for e in entries.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            let Some(plugin_id) = fname.strip_suffix(".so") else {
                continue;
            };
            if is_internal_containment(plugin_id) || !seen.insert(plugin_id.to_string()) {
                continue;
            }
            let (name, desc, icon) = friendly_builtin_applet(plugin_id);
            out.push(KdePlasmoidInfo {
                plugin_id: plugin_id.to_string(),
                name,
                description: desc,
                icon,
            });
        }
    }

    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn is_internal_containment(id: &str) -> bool {
    matches!(
        id,
        "org.kde.desktopcontainment"
            | "org.kde.panel"
            | "org.kde.plasma.folder"
            | "org.kde.plasma.icontasks"
            | "org.kde.plasma.marginsseparator"
            | "org.kde.plasma.panelspacer"
            | "org.kde.plasma.grouping"
            | "org.kde.plasma.appmenu"
            | "org.kde.plasma.kicker"
            | "org.kde.plasma.kickerdash"
            | "org.kde.plasma.kickoff"
            | "org.kde.plasma.systemtray"
            | "org.kde.plasma.manage-inputmethod"
            | "org.kde.milou"
    )
}

fn parse_plasmoid_metadata(meta_path: &Path, plugin_id: &str) -> Option<KdePlasmoidInfo> {
    let text = fs::read_to_string(meta_path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&text).ok()?;
    let kp = val.get("KPlugin")?;

    let name = kp
        .get("Name[es]")
        .or_else(|| kp.get("Name"))
        .and_then(|v| v.as_str())
        .unwrap_or(plugin_id)
        .to_string();

    let description = kp
        .get("Description[es]")
        .or_else(|| kp.get("Description"))
        .and_then(|v| v.as_str())
        .unwrap_or("Widget de KDE Plasma")
        .to_string();

    let icon = kp
        .get("Icon")
        .and_then(|v| v.as_str())
        .unwrap_or("plasma")
        .to_string();

    Some(KdePlasmoidInfo {
        plugin_id: plugin_id.to_string(),
        name,
        description,
        icon,
    })
}

fn friendly_builtin_applet(id: &str) -> (String, String, String) {
    match id {
        "org.kde.plasma.digitalclock" => (
            "Reloj digital (KDE)".into(),
            "Reloj digital y calendario de Plasma".into(),
            "preferences-system-time".into(),
        ),
        "org.kde.plasma.analogclock" => (
            "Reloj analógico (KDE)".into(),
            "Reloj analógico clásico de Plasma".into(),
            "clock".into(),
        ),
        "org.kde.plasma.calendar" => (
            "Calendario (KDE)".into(),
            "Vista de calendario mensual de Plasma".into(),
            "view-calendar".into(),
        ),
        "org.kde.plasma.calculator" => (
            "Calculadora (KDE)".into(),
            "Calculadora rápida de Plasma".into(),
            "accessories-calculator".into(),
        ),
        "org.kde.plasma.notes" => (
            "Notas adhesivas (KDE)".into(),
            "Notas rápidas de Plasma".into(),
            "knotes".into(),
        ),
        "org.kde.plasma.mediacontroller" => (
            "Reproductor multimedia (KDE)".into(),
            "Control de música y video MPRIS".into(),
            "media-playback-start".into(),
        ),
        "org.kde.plasma.battery" => (
            "Batería y energía (KDE)".into(),
            "Estado de batería y perfil de energía".into(),
            "battery-full".into(),
        ),
        "org.kde.plasma.bluetooth" => (
            "Bluetooth (KDE)".into(),
            "Dispositivos Bluetooth".into(),
            "preferences-system-bluetooth".into(),
        ),
        "org.kde.plasma.networkmanagement" => (
            "Redes y Wi-Fi (KDE)".into(),
            "Conexiones de red".into(),
            "network-wireless".into(),
        ),
        "org.kde.plasma.brightness" => (
            "Brillo y color nocturno (KDE)".into(),
            "Control de brillo de pantalla".into(),
            "video-display-brightness".into(),
        ),
        "org.kde.plasma.clipboard" => (
            "Portapapeles (KDE)".into(),
            "Historial del portapapeles".into(),
            "klipper".into(),
        ),
        "org.kde.plasma.colorpicker" => (
            "Selector de color (KDE)".into(),
            "Captura colores de la pantalla".into(),
            "color-picker".into(),
        ),
        "org.kde.plasma.weather" => (
            "Clima (KDE)".into(),
            "Pronóstico meteorológico".into(),
            "weather-clear".into(),
        ),
        "org.kde.plasma.fifteenpuzzle" => (
            "Rompecabezas del 15 (KDE)".into(),
            "Minijuego clásico de Plasma".into(),
            "fifteenpuzzle".into(),
        ),
        "org.kde.plasma.comic" => (
            "Tira cómica (KDE)".into(),
            "Muestra cómics diarios".into(),
            "face-smile".into(),
        ),
        "org.kde.plasma.mediaframe" => (
            "Marco de fotos (KDE)".into(),
            "Muestra tus fotos en el escritorio".into(),
            "image-x-generic".into(),
        ),
        "org.kde.plasma.notifications" => (
            "Notificaciones (KDE)".into(),
            "Centro de notificaciones".into(),
            "preferences-desktop-notification".into(),
        ),
        "org.kde.plasma.devicenotifier" => (
            "Dispositivos USB (KDE)".into(),
            "Discos y memorias extraíbles".into(),
            "drive-removable-media".into(),
        ),
        "org.kde.plasma.volume" => (
            "Volumen de audio (KDE)".into(),
            "Mezclador de audio PipeWire".into(),
            "audio-volume-high".into(),
        ),
        "org.kde.kdeconnect" => (
            "KDE Connect".into(),
            "Controla tu teléfono desde el escritorio".into(),
            "kdeconnect".into(),
        ),
        _ => {
            let short = id.rsplit('.').next().unwrap_or(id);
            let mut chars = short.chars();
            let nice = match chars.next() {
                Some(c) => format!("{}{} (KDE)", c.to_uppercase(), chars.as_str()),
                None => id.to_string(),
            };
            (nice, format!("Plasmoid {id}"), "plasma".into())
        }
    }
}
