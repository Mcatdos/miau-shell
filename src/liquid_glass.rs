use crate::theme::Theme;
use crate::wallpaper::{BackdropPyramid, ImageBuf, RgbBuf};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const CLASSIC_ID: &str = "classic";
const DISP_RANGE: f32 = 8.0;

/// Exact port of MiauLauncher's `LgType` (`LiquidGlass.kt`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LgType {
    pub id: String,
    pub name: String,
    pub bevel: f32,
    pub profile: f32,
    pub thickness: f32,
    pub rim: f32,
    pub refraction: f32,
    pub frost: f32,
    pub rim_clear: f32,
    pub chroma: f32,
    pub specular: f32,
    pub shade: f32,
    pub saturation: f32,
    pub tint: f32,
    #[serde(default = "default_ior")]
    pub ior: f32,
}

fn default_ior() -> f32 {
    1.5
}

impl LgType {
    pub fn is_builtin(&self) -> bool {
        matches!(self.id.as_str(), "liquid" | "frosted" | "bubble")
    }

    /// Factory presets identical to MiauLauncher's `LgType.defaults()`.
    pub fn defaults() -> Vec<LgType> {
        vec![
            LgType {
                id: "liquid".into(),
                name: "Líquido".into(),
                bevel: 16.0,
                profile: 2.2,
                thickness: 1.2,
                rim: 1.1,
                refraction: 18.0,
                frost: 0.12,
                rim_clear: 1.0,
                chroma: 0.12,
                specular: 0.9,
                shade: 0.25,
                saturation: 1.15,
                tint: 0.55,
                ior: 1.5,
            },
            LgType {
                id: "frosted".into(),
                name: "Escarchado".into(),
                bevel: 10.0,
                profile: 3.0,
                thickness: 0.9,
                rim: 1.0,
                refraction: 10.0,
                frost: 0.85,
                rim_clear: 0.8,
                chroma: 0.06,
                specular: 0.8,
                shade: 0.1,
                saturation: 1.1,
                tint: 1.0,
                ior: 1.5,
            },
            LgType {
                id: "bubble".into(),
                name: "Burbuja".into(),
                bevel: 30.0,
                profile: 1.6,
                thickness: 1.6,
                rim: 1.3,
                refraction: 34.0,
                frost: 0.05,
                rim_clear: 1.0,
                chroma: 0.18,
                specular: 1.0,
                shade: 0.35,
                saturation: 1.2,
                tint: 0.4,
                ior: 1.5,
            },
        ]
    }
}

/// Surfaces in MiauShell where Liquid Glass is applied (adapted from MiauLauncher's `Surface`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Surface {
    Taskbar,
    Launcher,
    Menus,
    Widgets,
    Buttons,
}

impl Surface {
    pub const ALL: [Surface; 5] = [
        Surface::Taskbar,
        Surface::Launcher,
        Surface::Menus,
        Surface::Widgets,
        Surface::Buttons,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Surface::Taskbar => "Barra de tareas / Dock",
            Surface::Launcher => "Menú de aplicaciones",
            Surface::Menus => "Menús contextuales",
            Surface::Widgets => "Widgets del escritorio",
            Surface::Buttons => "Botones y cápsulas",
        }
    }

    pub fn default_type_id(&self) -> &'static str {
        match self {
            Surface::Taskbar => "liquid",
            Surface::Launcher => "frosted",
            Surface::Menus => "liquid",
            Surface::Widgets => "liquid",
            Surface::Buttons => "liquid",
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassMaterial {
    Thin,
    Chrome,
    Regular,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum DesktopWidgetKind {
    Clock,
    SystemMonitor,
    MediaPlayer,
    Note { text: String },
    Weather,
    KdePlasmoid { plugin_id: String, title: String, icon: String },
    AppShortcut { app_id: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DesktopWidgetConfig {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub w: i32,
    pub h: i32,
    pub kind: DesktopWidgetKind,
}

fn default_desktop_icon_size() -> i32 {
    48
}

fn default_dock_icon_size() -> i32 {
    32
}
fn default_dock_padding() -> i32 {
    6
}
fn default_dock_margin_bottom() -> i32 {
    10
}
fn default_true() -> bool {
    true
}
fn default_desktop_widgets() -> Vec<DesktopWidgetConfig> {
    vec![
        DesktopWidgetConfig {
            id: "w-clock".into(),
            x: 32.0,
            y: 32.0,
            w: 240,
            h: 112,
            kind: DesktopWidgetKind::Clock,
        },
        DesktopWidgetConfig {
            id: "w-sysmon".into(),
            x: 32.0,
            y: 162.0,
            w: 240,
            h: 126,
            kind: DesktopWidgetKind::SystemMonitor,
        },
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GlassEngine {
    MiauLiquidGlass,
    Yoshuke123,
}

impl Default for GlassEngine {
    fn default() -> Self {
        Self::MiauLiquidGlass
    }
}

impl GlassEngine {
    pub const ALL: [GlassEngine; 2] = [GlassEngine::MiauLiquidGlass, GlassEngine::Yoshuke123];

    pub fn label(&self) -> &'static str {
        match self {
            GlassEngine::MiauLiquidGlass => "MiauLiquidGlass",
            GlassEngine::Yoshuke123 => "Liquid Glass de yoshuke123",
        }
    }
}

/// Faithful parameters from `ryohsuke1231/liquid-glass` (`shaders/glass.frag` + `gschema.xml`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct YoshukeGlassConfig {
    #[serde(default = "yosh_max_z")]
    pub max_z: f32,
    #[serde(default = "yosh_disp_scale")]
    pub displacement_scale: f32,
    #[serde(default = "yosh_profile_n")]
    pub profile_shape_n: f32,
    #[serde(default = "yosh_ior")]
    pub ior: f32,
    #[serde(default = "yosh_chroma")]
    pub chroma_strength: f32,
    #[serde(default = "yosh_corner_smooth")]
    pub corner_smoothing: f32,
    #[serde(default = "yosh_rim_width")]
    pub rim_width: f32,
    #[serde(default = "yosh_rim_intensity")]
    pub rim_intensity: f32,
    #[serde(default = "yosh_rim_dir_pow")]
    pub rim_directional_power: f32,
    #[serde(default = "yosh_rim_pow")]
    pub rim_power: f32,
    #[serde(default = "yosh_spec")]
    pub specular_intensity: f32,
    #[serde(default = "yosh_shininess")]
    pub shininess: f32,
    #[serde(default = "yosh_sheen")]
    pub sheen_intensity: f32,
    #[serde(default = "yosh_light_angle")]
    pub light_angle_deg: f32,
    #[serde(default = "yosh_ao_intensity")]
    pub ao_intensity: f32,
    #[serde(default = "yosh_ao_radius")]
    pub ao_radius: f32,
    #[serde(default = "yosh_tint_strength")]
    pub tint_strength: f32,
    #[serde(default = "yosh_blur_radius")]
    pub blur_radius: f32,
    #[serde(default = "default_true")]
    pub highlight_backdrop_color: bool,
    #[serde(default)]
    pub lens_flip: bool,
}

fn yosh_max_z() -> f32 { 88.0 }
fn yosh_disp_scale() -> f32 { 10.5 }
fn yosh_profile_n() -> f32 { 3.6 }
fn yosh_ior() -> f32 { 2.40 }
fn yosh_chroma() -> f32 { 0.08 }
fn yosh_corner_smooth() -> f32 { 0.60 }
fn yosh_rim_width() -> f32 { 2.3 }
fn yosh_rim_intensity() -> f32 { 0.50 }
fn yosh_rim_dir_pow() -> f32 { 1.9 }
fn yosh_rim_pow() -> f32 { 3.0 }
fn yosh_spec() -> f32 { 0.14 }
fn yosh_shininess() -> f32 { 42.0 }
fn yosh_sheen() -> f32 { 0.06 }
fn yosh_light_angle() -> f32 { 230.0 }
fn yosh_ao_intensity() -> f32 { 0.65 }
fn yosh_ao_radius() -> f32 { 3.5 }
fn yosh_tint_strength() -> f32 { 0.12 }
fn yosh_blur_radius() -> f32 { 12.0 }

impl Default for YoshukeGlassConfig {
    fn default() -> Self {
        Self {
            max_z: yosh_max_z(),
            displacement_scale: yosh_disp_scale(),
            profile_shape_n: yosh_profile_n(),
            ior: yosh_ior(),
            chroma_strength: yosh_chroma(),
            corner_smoothing: yosh_corner_smooth(),
            rim_width: yosh_rim_width(),
            rim_intensity: yosh_rim_intensity(),
            rim_directional_power: yosh_rim_dir_pow(),
            rim_power: yosh_rim_pow(),
            specular_intensity: yosh_spec(),
            shininess: yosh_shininess(),
            sheen_intensity: yosh_sheen(),
            light_angle_deg: yosh_light_angle(),
            ao_intensity: yosh_ao_intensity(),
            ao_radius: yosh_ao_radius(),
            tint_strength: yosh_tint_strength(),
            blur_radius: yosh_blur_radius(),
            highlight_backdrop_color: true,
            lens_flip: false,
        }
    }
}

/// What the drawer is ordered by. The other names are the ones of 0.40 and before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LauncherSort {
    #[default]
    #[serde(alias = "NameAsc", alias = "NameDesc")]
    Name,
    /// The last one installed or updated first.
    Recent,
    /// The biggest first.
    Size,
    /// The ones opened the most first.
    Used,
    Category,
}

impl LauncherSort {
    pub const ALL: [(LauncherSort, &str); 5] = [
        (LauncherSort::Name, "Nombre"),
        (LauncherSort::Recent, "Fecha de modificación"),
        (LauncherSort::Size, "Tamaño"),
        (LauncherSort::Used, "Las más usadas"),
        (LauncherSort::Category, "Categoría"),
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LauncherView {
    Huge,
    Large,
    #[default]
    Medium,
    Small,
    List,
    Details,
}

impl LauncherView {
    pub const ALL: [(LauncherView, &str); 6] = [
        (LauncherView::Huge, "Iconos muy grandes"),
        (LauncherView::Large, "Iconos grandes"),
        (LauncherView::Medium, "Iconos medianos"),
        (LauncherView::Small, "Iconos pequeños"),
        (LauncherView::List, "Lista"),
        (LauncherView::Details, "Detalles"),
    ];
}

fn default_live_passthrough() -> f32 {
    0.34
}

/// Customizable configuration for the optional taskbar on secondary monitors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SectionMode {
    /// Shown directly inside the taskbar
    Visible,
    /// Collapsed behind the Liquid Glass `▴` overflow drawer tab
    Collapsed,
    /// Hidden completely
    Hidden,
}

impl Default for SectionMode {
    fn default() -> Self {
        Self::Visible
    }
}

fn default_mode_visible() -> SectionMode {
    SectionMode::Visible
}

fn default_scale_100() -> f32 {
    1.0
}

fn default_tasks_share_pct() -> i32 {
    70
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DockSectionsConfig {
    #[serde(default = "default_mode_visible")]
    pub launcher_mode: SectionMode,
    #[serde(default = "default_scale_100")]
    pub launcher_scale: f32,

    /// Percentage of total taskbar width dedicated to pinned/open apps (35..92%)
    #[serde(default = "default_tasks_share_pct")]
    pub tasks_share_pct: i32,
    #[serde(default = "default_scale_100")]
    pub tasks_scale: f32,

    #[serde(default = "default_mode_visible")]
    pub tray_mode: SectionMode,
    /// Max background tray icons shown directly in the bar when Visible (0 = all inline; 1..8 = show N + overflow `▴`)
    #[serde(default)]
    pub tray_max_inline: i32,
    #[serde(default = "default_scale_100")]
    pub tray_scale: f32,

    #[serde(default = "default_mode_visible")]
    pub sys_mode: SectionMode,
    #[serde(default = "default_scale_100")]
    pub sys_scale: f32,
    #[serde(default = "default_true")]
    pub sys_show_bat_text: bool,

    #[serde(default = "default_mode_visible")]
    pub widgets_mode: SectionMode,
    #[serde(default = "default_scale_100")]
    pub widgets_scale: f32,

    #[serde(default = "default_mode_visible")]
    pub clock_mode: SectionMode,
    #[serde(default = "default_scale_100")]
    pub clock_scale: f32,
    #[serde(default = "default_true")]
    pub clock_show_date: bool,

    #[serde(default = "default_mode_visible")]
    pub settings_mode: SectionMode,
    #[serde(default = "default_scale_100")]
    pub settings_scale: f32,

    #[serde(default = "default_mode_visible")]
    pub clipboard_mode: SectionMode,
    #[serde(default = "default_scale_100")]
    pub clipboard_scale: f32,
    #[serde(default = "default_mode_visible")]
    pub tools_mode: SectionMode,

    #[serde(default = "default_mode_visible")]
    pub show_desktop_mode: SectionMode,
}

impl Default for DockSectionsConfig {
    fn default() -> Self {
        Self {
            launcher_mode: SectionMode::Visible,
            launcher_scale: 1.0,
            tasks_share_pct: default_tasks_share_pct(),
            tasks_scale: 1.0,
            tray_mode: SectionMode::Collapsed,
            tray_max_inline: 0,
            tray_scale: 1.0,
            sys_mode: SectionMode::Collapsed,
            sys_scale: 1.0,
            sys_show_bat_text: true,
            widgets_mode: SectionMode::Visible,
            widgets_scale: 1.0,
            clock_mode: SectionMode::Visible,
            clock_scale: 1.0,
            clock_show_date: true,
            settings_mode: SectionMode::Visible,
            settings_scale: 1.0,
            clipboard_mode: SectionMode::Visible,
            clipboard_scale: 1.0,
            tools_mode: SectionMode::Visible,
            show_desktop_mode: SectionMode::Visible,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SecondaryDockConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub show_launcher: bool,
    #[serde(default = "default_true")]
    pub show_pinned: bool,
    #[serde(default = "default_true")]
    pub show_open_windows: bool,
    #[serde(default)]
    pub show_tray: bool,
    #[serde(default)]
    pub show_widgets: bool,
    #[serde(default = "default_true")]
    pub show_clock: bool,
    #[serde(default)]
    pub show_settings: bool,
}

impl Default for SecondaryDockConfig {
    fn default() -> Self {
        Self {
            enabled: false, // Default: secondary monitor shows wallpaper only!
            show_launcher: true,
            show_pinned: true,
            show_open_windows: true,
            show_tray: false,
            show_widgets: false,
            show_clock: true,
            show_settings: false,
        }
    }
}

/// Whether the taskbar keeps its place on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockVisibility {
    #[default]
    Always,
    /// Windows may cover it.
    Behind,
    /// Out of sight until the pointer touches the edge.
    Hidden,
}

/// Persistent shell + Liquid Glass configuration stored in `~/.config/miau-shell/config.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellConfig {
    pub enabled: bool,
    pub dark: bool,
    pub intensity: f32,
    pub custom_wallpaper: Option<String>,
    /// Per-monitor custom wallpaper overrides keyed by Wayland connector name (e.g. "eDP-1", "HDMI-A-1").
    #[serde(default)]
    pub monitor_wallpapers: HashMap<String, String>,
    pub types: Vec<LgType>,
    pub surfaces: HashMap<Surface, String>,
    pub pinned_apps: Vec<String>,
    #[serde(default = "default_dock_icon_size")]
    pub dock_icon_size: i32,
    #[serde(default = "default_dock_padding")]
    pub dock_padding: i32,
    #[serde(default)]
    pub dock_width: i32,
    #[serde(default = "default_dock_margin_bottom")]
    pub dock_margin_bottom: i32,
    #[serde(default)]
    pub show_window_titles: bool,
    #[serde(default = "default_true")]
    pub desktop_enabled: bool,
    #[serde(default = "default_desktop_widgets")]
    pub desktop_widgets: Vec<DesktopWidgetConfig>,
    #[serde(default)]
    pub glass_engine: GlassEngine,
    #[serde(default)]
    pub yoshuke: YoshukeGlassConfig,
    #[serde(default = "default_true")]
    pub live_backdrop_enabled: bool,
    #[serde(default = "default_live_passthrough")]
    pub live_passthrough_alpha: f32,
    #[serde(default)]
    pub launcher_x: Option<f64>,
    #[serde(default)]
    pub launcher_y: Option<f64>,
    pub launcher_size: Option<(i32, i32)>,
    /// Who opens with Meta+Shift+S. Empty until the key has been given once: after that, what the user
    /// changes in System Settings is respected.
    #[serde(default)]
    pub capture_key_ours: Option<bool>,
    /// Who is the task manager, with its key: Miaunitor or the one of KDE. Empty until it has been given once.
    #[serde(default)]
    pub tasks_ours: Option<bool>,
    #[serde(default)]
    pub recording: crate::recorder::RecordConfig,
    #[serde(default)]
    pub games: crate::games::GameConfig,
    /// The menus of the programs in the taskbar.
    #[serde(default)]
    pub global_menu: bool,
    /// Alt + Tab with our look, and the one that there was.
    #[serde(default)]
    pub switcher_ours: bool,
    #[serde(default)]
    pub switcher_before: String,
    /// Files and folders in the search of the drawer.
    #[serde(default = "default_true")]
    pub launcher_files: bool,
    #[serde(default = "default_true")]
    pub look_for_updates: bool,
    #[serde(default)]
    pub quiet: crate::notifications::Quiet,
    #[serde(default)]
    pub weather_city: Option<crate::weather::City>,
    #[serde(default)]
    pub wallpaper_slides: Option<crate::slides::Slides>,
    #[serde(default)]
    pub dock_visibility: DockVisibility,
    #[serde(default = "default_true")]
    pub desktop_icons: bool,
    #[serde(default = "default_desktop_icon_size")]
    pub desktop_icon_size: i32,
    /// Column and row of the icons, until 0.33.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub desktop_icon_places: HashMap<String, (i32, i32)>,
    /// Left and top side of each icon, by file name.
    #[serde(default)]
    pub desktop_icon_spots: HashMap<String, (i32, i32)>,
    /// Icons stop at the dots without having to press Ctrl.
    #[serde(default)]
    pub desktop_snap: bool,
    #[serde(default)]
    pub desktop_pattern: crate::magnet::Pattern,
    /// With another name since 0.44: before, the order that had been chosen was not written anywhere.
    #[serde(default, rename = "launcher_order")]
    pub launcher_sort: LauncherSort,
    /// From the last to the first.
    #[serde(default)]
    pub launcher_reversed: bool,
    #[serde(default)]
    pub launcher_view: LauncherView,
    /// The pages of the system settings are in the drawer too.
    #[serde(default = "default_true")]
    pub launcher_settings: bool,
    #[serde(default)]
    pub monitor_connector: Option<String>,
    #[serde(default)]
    pub secondary_dock: SecondaryDockConfig,
    #[serde(default)]
    pub dock_sections: DockSectionsConfig,
    #[serde(default)]
    pub config_version: u32,
    pub theme: Theme,
    pub theme_from_wallpaper: bool,
    pub saved_themes: Vec<Theme>,
}

impl Default for ShellConfig {
    fn default() -> Self {
        let mut surfaces = HashMap::new();
        for s in Surface::ALL {
            surfaces.insert(s, s.default_type_id().to_string());
        }
        Self {
            enabled: true,
            dark: true,
            intensity: 1.0,
            custom_wallpaper: None,
            monitor_wallpapers: HashMap::new(),
            types: LgType::defaults(),
            surfaces,
            pinned_apps: Vec::new(),
            dock_icon_size: default_dock_icon_size(),
            dock_padding: default_dock_padding(),
            dock_width: 0,
            dock_margin_bottom: default_dock_margin_bottom(),
            show_window_titles: false,
            desktop_enabled: true,
            desktop_widgets: default_desktop_widgets(),
            glass_engine: GlassEngine::MiauLiquidGlass,
            yoshuke: YoshukeGlassConfig::default(),
            live_backdrop_enabled: true,
            live_passthrough_alpha: default_live_passthrough(),
            launcher_x: None,
            launcher_y: None,
            capture_key_ours: None,
            tasks_ours: None,
            recording: Default::default(),
            games: Default::default(),
            global_menu: false,
            switcher_ours: false,
            switcher_before: String::new(),
            launcher_files: true,
            look_for_updates: true,
            quiet: Default::default(),
            weather_city: None,
            wallpaper_slides: None,
            dock_visibility: DockVisibility::Always,
            desktop_icons: true,
            desktop_icon_size: default_desktop_icon_size(),
            desktop_icon_places: HashMap::new(),
            desktop_icon_spots: HashMap::new(),
            desktop_snap: false,
            desktop_pattern: Default::default(),
            launcher_size: None,
            launcher_sort: LauncherSort::default(),
            launcher_reversed: false,
            launcher_view: LauncherView::default(),
            launcher_settings: true,
            monitor_connector: None,
            secondary_dock: SecondaryDockConfig::default(),
            dock_sections: DockSectionsConfig::default(),
            config_version: 13,
            theme: Theme::default(),
            theme_from_wallpaper: false,
            saved_themes: Vec::new(),
        }
    }
}

impl ShellConfig {
    pub fn wallpaper_for_monitor(&self, connector: Option<&str>) -> Option<&str> {
        if let Some(conn) = connector {
            if let Some(p) = self.monitor_wallpapers.get(conn) {
                if !p.is_empty() {
                    return Some(p.as_str());
                }
            }
        }
        self.custom_wallpaper.as_deref()
    }

    pub fn config_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("miau-shell")
            .join("config.json")
    }

    /// Reads the file, or falls back to the defaults. A file that exists but cannot be understood is
    /// copied aside first, because the next `save()` replaces it.
    fn read_or_backup(path: &std::path::Path) -> Self {
        let Ok(raw) = fs::read(path) else {
            return Self::default();
        };
        match serde_json::from_slice(&raw) {
            Ok(cfg) => cfg,
            Err(e) => {
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let backup = path.with_extension(format!("json.corrupt-{ts}"));
                let _ = fs::copy(path, &backup);
                eprintln!(
                    "miau-shell: {} no es válido ({e}); copia guardada en {}",
                    path.display(),
                    backup.display()
                );
                Self::default()
            }
        }
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let mut cfg = Self::read_or_backup(&path);

        if cfg.config_version < 12 {
            if cfg.live_passthrough_alpha > 0.50 {
                cfg.live_passthrough_alpha = default_live_passthrough();
            }
            cfg.config_version = 12;
            cfg.save();
        }

        if cfg.config_version < 13 {
            // The background applications and the state of the system, in the tab
            for mode in [&mut cfg.dock_sections.tray_mode, &mut cfg.dock_sections.sys_mode] {
                if *mode == SectionMode::Visible {
                    *mode = SectionMode::Collapsed;
                }
            }
            cfg.config_version = 13;
            cfg.save();
        }

        // Ensure all built-in types and surfaces exist
        for d in LgType::defaults() {
            if !cfg.types.iter().any(|t| t.id == d.id) {
                cfg.types.push(d);
            }
        }
        for s in Surface::ALL {
            cfg.surfaces
                .entry(s)
                .or_insert_with(|| s.default_type_id().to_string());
        }
        cfg
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let Ok(json) = serde_json::to_string_pretty(self) else {
            return;
        };
        // Atomic write via temp file + sync + rename so ENOSPC / power loss NEVER truncates config.json!
        let tmp_path = path.with_extension(format!("json.tmp.{}", std::process::id()));
        let write_ok = (|| -> std::io::Result<()> {
            use std::io::Write;
            let mut f = fs::File::create(&tmp_path)?;
            f.write_all(json.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp_path, &path)?;
            Ok(())
        })();
        if write_ok.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
    }

    pub fn type_of(&self, id: &str) -> Option<&LgType> {
        self.types.iter().find(|t| t.id == id)
    }

    pub fn type_of_mut(&mut self, id: &str) -> Option<&mut LgType> {
        self.types.iter_mut().find(|t| t.id == id)
    }

    pub fn id_for(&self, s: Surface) -> &str {
        self.surfaces
            .get(&s)
            .map(|s| s.as_str())
            .unwrap_or_else(|| s.default_type_id())
    }

    pub fn type_for(&self, s: Surface) -> Option<&LgType> {
        if !self.enabled {
            return None;
        }
        let id = self.id_for(s);
        if id == CLASSIC_ID {
            None
        } else {
            self.type_of(id)
        }
    }

    pub fn duplicate_type(&mut self, from: &LgType) -> LgType {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let mut copy = from.clone();
        copy.id = format!("t{:x}", ts);
        copy.name = format!("{} (copia)", from.name);
        self.types.push(copy.clone());
        self.save();
        copy
    }

    pub fn remove_type(&mut self, id: &str) {
        if let Some(pos) = self.types.iter().position(|t| t.id == id && !t.is_builtin()) {
            self.types.remove(pos);
            for s in Surface::ALL {
                if self.surfaces.get(&s).map(|v| v == id).unwrap_or(false) {
                    self.surfaces.insert(s, s.default_type_id().to_string());
                }
            }
            self.save();
        }
    }

    pub fn reset_type(&mut self, id: &str) {
        if let Some(def) = LgType::defaults().into_iter().find(|d| d.id == id) {
            if let Some(slot) = self.types.iter_mut().find(|t| t.id == id) {
                *slot = def;
                self.save();
            }
        }
    }

    /// Veil tint RGBA (`0.0..=1.0`) matching `Glass.veil(material)`.
    pub fn veil_rgba(&self, material: GlassMaterial) -> [f32; 4] {
        let [r, g, b] = self.theme.glass(self.dark).to_f32();
        let k = self.intensity;
        let alpha = match (material, self.dark) {
            (GlassMaterial::Thin, true) => 0.24 * k,
            (GlassMaterial::Thin, false) => 0.16 * k,
            (GlassMaterial::Chrome, true) => 0.30 * k,
            (GlassMaterial::Chrome, false) => 0.24 * k,
            (GlassMaterial::Regular, true) => 0.68,
            (GlassMaterial::Regular, false) => 0.62,
        };
        [r, g, b, alpha.clamp(0.0, 1.0)]
    }
}

/// Compact precomputed optical cell: 6 bytes instead of 16 bytes (saves ~63% RAM!).
/// `dx_q`, `dy_q`: fixed-point displacement scaled by `2048` (range ±16, precision 0.0005).
/// `spec_q`, `aa_q`: `0..=255`.
#[derive(Clone, Copy)]
pub struct DispCell {
    pub dx_q: i16,
    pub dy_q: i16,
    pub spec_q: u8,
    pub aa_q: u8,
}

/// Zero-allocation quantized key for `DispMapCache` (avoids heap `format!()` on every draw!).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct DispKey {
    w: u32,
    h: u32,
    radius_q: i32,
    bevel_q: i32,
    profile_q: i32,
    thickness_q: i32,
    rim_q: i32,
    ior_q: i32,
}

/// Precomputed per-pixel optical displacement & specular map for a rounded panel.
/// Exact port of `DispMap.build` in MiauLauncher's `LiquidGlass.kt`.
pub struct DispMap {
    pub cells: Vec<DispCell>,
}

impl DispMap {
    fn key_for(w: u32, h: u32, radius: f32, bevel: f32, rim: f32, t: &LgType) -> DispKey {
        DispKey {
            w,
            h,
            radius_q: radius.round() as i32,
            bevel_q: (bevel * 100.0).round() as i32,
            profile_q: (t.profile * 1000.0).round() as i32,
            thickness_q: (t.thickness * 1000.0).round() as i32,
            rim_q: (rim * 100.0).round() as i32,
            ior_q: (t.ior * 1000.0).round() as i32,
        }
    }

    pub fn build(w: u32, h: u32, radius: f32, bevel_in: f32, rim_in: f32, t: &LgType) -> Self {
        let w = w.max(2);
        let h = h.max(2);
        let min_dim = (w.min(h) as f32) * 0.5;
        let bevel = bevel_in.min(min_dim).max(1.0);
        let rim_w = rim_in.max(0.15);
        let r = if radius < 0.0 {
            (h as f32) * 0.5
        } else {
            radius.clamp(0.0, min_dim)
        };
        let hx = w as f32 * 0.5;
        let hy = h as f32 * 0.5;
        let ix = hx - r;
        let iy = hy - r;

        // 1D bevel height profile LUT -> Snell's law refraction
        let n = t.profile.max(1.05);
        let eta = 1.0 / t.ior.max(1.0);
        let height = |u: f32| -> f32 {
            let c = (1.0 - u).clamp(0.0, 1.0);
            (1.0 - c.powf(n)).max(0.0).powf(1.0 / n)
        };
        let mut lut = [0.0f32; 257];
        let du = 1.0 / 256.0;
        for i in 0..=256 {
            let u = i as f32 * du;
            let slope = ((height((u + du).min(1.0)) - height((u - du).max(0.0))) / (2.0 * du))
                * t.thickness
                * 0.5;
            let nl = (slope * slope + 1.0).sqrt();
            let nx = slope / nl;
            let nz = 1.0 / nl;
            let cos_i = nz;
            let k = 1.0 - eta * eta * (1.0 - cos_i * cos_i);
            if k < 0.0 {
                lut[i] = 0.0;
                continue;
            }
            let coef = eta * cos_i - k.sqrt();
            let rx = coef * nx;
            let rz = -eta + coef * nz;
            lut[i] = (rx.abs() / (-rz).max(0.08)).min(DISP_RANGE);
        }

        // Upper-left light source matching MiauLauncher
        let lx = -std::f32::consts::FRAC_1_SQRT_2;
        let ly = -std::f32::consts::FRAC_1_SQRT_2;
        let reach = bevel + rim_w * 4.0 + 2.0;

        let mut cells = vec![
            DispCell {
                dx_q: 0,
                dy_q: 0,
                spec_q: 0,
                aa_q: 255,
            };
            (w * h) as usize
        ];

        for y in 0..h {
            let py = y as f32 + 0.5 - hy;
            let qy = py.abs() - iy;
            let row_off = (y * w) as usize;
            let in_middle = qy < -reach;
            let x_ranges = if in_middle {
                let edge = (reach as u32 + 2).min(w);
                [(0, edge), (w.saturating_sub(edge), w)]
            } else {
                [(0, w), (w, w)]
            };

            for &(x_start, x_end) in &x_ranges {
                for x in x_start..x_end {
                    let pxl = x as f32 + 0.5 - hx;
                    let qx = pxl.abs() - ix;
                    let ox = qx.max(0.0);
                    let oy = qy.max(0.0);
                    let out_len = (ox * ox + oy * oy).sqrt();
                    let sd = out_len + qx.max(qy).min(0.0) - r;

                    let aa = (0.5 - sd).clamp(0.0, 1.0);
                    if aa <= 0.001 {
                        cells[row_off + x as usize] = DispCell {
                            dx_q: 0,
                            dy_q: 0,
                            spec_q: 0,
                            aa_q: 0,
                        };
                        continue;
                    }
                    if -sd > reach {
                        continue;
                    }

                    let (mut nxo, mut nyo) = if qx > 0.0 && qy > 0.0 {
                        (qx / out_len, qy / out_len)
                    } else if qx > qy {
                        (1.0, 0.0)
                    } else {
                        (0.0, 1.0)
                    };
                    if pxl < 0.0 {
                        nxo = -nxo;
                    }
                    if py < 0.0 {
                        nyo = -nyo;
                    }

                    let depth = (-sd).max(0.0);
                    let u = (depth / bevel).clamp(0.0, 1.0);
                    let m = lut[(u * 256.0) as usize];
                    let dx = -nxo * m;
                    let dy = -nyo * m;

                    let dir = (nxo * lx + nyo * ly).abs();
                    let line = (-depth / rim_w).exp();
                    let glow = (1.0 - u) * (1.0 - u) * 0.22;
                    let spec = (line * (0.3 + 0.7 * dir * dir) + glow * dir).clamp(0.0, 1.0);
                    cells[row_off + x as usize] = DispCell {
                        dx_q: (dx * 2048.0).round().clamp(-32767.0, 32767.0) as i16,
                        dy_q: (dy * 2048.0).round().clamp(-32767.0, 32767.0) as i16,
                        spec_q: (spec * 255.0).round() as u8,
                        aa_q: (aa * 255.0).round() as u8,
                    };
                }
            }
        }

        Self { cells }
    }
}

/// Compact 8-byte optical cell for `ryohsuke1231/liquid-glass` (`shaders/glass.frag` port).
#[derive(Clone, Copy)]
struct YoshukeCell {
    /// Pixel displacement along X, quantized in 1/32 px units (`-1024..1024` px).
    dx_q: i16,
    /// Pixel displacement along Y, quantized in 1/32 px units.
    dy_q: i16,
    /// Combined rim + specular + idleRim + sheen light intensity (`0..255` -> `0.0..1.5`).
    light_q: u8,
    /// Opposite-side inner AO darkening factor (`0..255` -> `0.0..1.0`).
    ao_q: u8,
    /// Edge bevel curvature factor (`0..255` -> `0.0..1.0`).
    edge_q: u8,
    /// Continuous squircle coverage alpha (`0..255`).
    aa_q: u8,
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct YoshukeKey {
    w: u32,
    h: u32,
    radius_q: i32,
    max_z_q: i32,
    disp_q: i32,
    n_q: i32,
    ior_q: i32,
    cs_q: i32,
    rw_q: i32,
    ri_q: i32,
    rdp_q: i32,
    rp_q: i32,
    sp_q: i32,
    sh_q: i32,
    sheen_q: i32,
    ang_q: i32,
    aoi_q: i32,
    aor_q: i32,
    flip: bool,
}

pub struct YoshukeMap {
    cells: Vec<YoshukeCell>,
}

const YOSH_EDGE_LENS_BAND: f32 = 22.0;
const YOSH_EDGE_LENS_FALLOFF: f32 = 2.4;
const YOSH_EDGE_LENS_REACH: f32 = 96.0;

#[inline(always)]
fn smoothstep_f(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1.0e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Continuous squircle rounded-rectangle SDF (Figma/macOS Tahoe superellipse corners,
/// faithful to `ryohsuke1231/liquid-glass` `sdRoundRect` + `cornerShape`).
#[inline(always)]
fn sd_yoshuke_round_rect(px: f32, py: f32, bx: f32, by: f32, r: f32, corner_exp: f32) -> f32 {
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    let corner_dist = if (corner_exp - 2.0).abs() < 0.05 {
        (ox * ox + oy * oy).sqrt()
    } else if ox == 0.0 && oy == 0.0 {
        0.0
    } else {
        (ox.powf(corner_exp) + oy.powf(corner_exp)).powf(1.0 / corner_exp)
    };
    corner_dist + qx.max(qy).min(0.0) - r
}

/// Closed-form unit outward gradient of `sd_yoshuke_round_rect` (`sdRoundRectDir` in `glass.frag`).
#[inline(always)]
fn sd_yoshuke_dir(px: f32, py: f32, bx: f32, by: f32, r: f32, corner_exp: f32) -> (f32, f32) {
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    if qx.max(qy) < 0.0 {
        return if qx > qy {
            (if px >= 0.0 { 1.0 } else { -1.0 }, 0.0)
        } else {
            (0.0, if py >= 0.0 { 1.0 } else { -1.0 })
        };
    }
    let m = qx.max(qy).max(1.0e-6);
    let ux = qx.max(0.0) / m;
    let uy = qy.max(0.0) / m;
    let p_exp = (corner_exp - 1.0).max(1.0);
    let gx = ux.powf(p_exp) + 1.0e-6;
    let gy = uy.powf(p_exp) + 1.0e-6;
    let inv_len = 1.0 / (gx * gx + gy * gy).sqrt();
    let sx = if px >= 0.0 { 1.0 } else { -1.0 };
    let sy = if py >= 0.0 { 1.0 } else { -1.0 };
    (sx * gx * inv_len, sy * gy * inv_len)
}

impl YoshukeMap {
    fn key_for(w: u32, h: u32, radius: f32, scale: f32, y: &YoshukeGlassConfig) -> YoshukeKey {
        YoshukeKey {
            w,
            h,
            radius_q: radius.round() as i32,
            max_z_q: (y.max_z * scale * 10.0).round() as i32,
            disp_q: (y.displacement_scale * scale * 20.0).round() as i32,
            n_q: (y.profile_shape_n * 100.0).round() as i32,
            ior_q: (y.ior * 100.0).round() as i32,
            cs_q: (y.corner_smoothing * 100.0).round() as i32,
            rw_q: (y.rim_width * scale * 50.0).round() as i32,
            ri_q: (y.rim_intensity * 100.0).round() as i32,
            rdp_q: (y.rim_directional_power * 50.0).round() as i32,
            rp_q: (y.rim_power * 50.0).round() as i32,
            sp_q: (y.specular_intensity * 100.0).round() as i32,
            sh_q: y.shininess.round() as i32,
            sheen_q: (y.sheen_intensity * 100.0).round() as i32,
            ang_q: y.light_angle_deg.round() as i32,
            aoi_q: (y.ao_intensity * 100.0).round() as i32,
            aor_q: (y.ao_radius * scale * 20.0).round() as i32,
            flip: y.lens_flip,
        }
    }

    fn build(w: u32, h: u32, radius_in: f32, scale: f32, cfg: &YoshukeGlassConfig) -> Self {
        let w = w.max(2);
        let h = h.max(2);
        let hx = w as f32 * 0.5;
        let hy = h as f32 * 0.5;
        let half_min = hx.min(hy);
        let r = if radius_in < 0.0 {
            hy
        } else {
            radius_in.clamp(0.0, half_min)
        };
        // Continuous squircle corner exponent (0.0 -> 2.0 circle, 0.6 -> 3.4 Apple squircle)
        let cs = cfg.corner_smoothing.clamp(0.0, 1.0);
        let corner_exp = 2.0 + cs * 2.4;

        let lens_band = (YOSH_EDGE_LENS_BAND * scale).min(half_min).max(1.0);
        let lens_scale = lens_band / (YOSH_EDGE_LENS_BAND * scale).max(1.0);
        let z_scale = cfg.max_z.clamp(5.0, 220.0) * 0.14 * scale * lens_scale;
        let n_shape = cfg.profile_shape_n.clamp(1.05, 10.0);
        let eta = 1.0 / cfg.ior.clamp(1.05, 3.5);
        let disp_scale = cfg.displacement_scale.clamp(0.0, 60.0) * scale;
        let max_disp = (0.30 * (w.min(h) as f32)).min(YOSH_EDGE_LENS_REACH * scale);

        let light_rad = cfg.light_angle_deg.to_radians();
        let ldx = light_rad.cos();
        let ldy = light_rad.sin();
        let ldz = 0.38f32;
        let l_inv = 1.0 / (ldx * ldx + ldy * ldy + ldz * ldz).sqrt();
        let light_dir = (ldx * l_inv, ldy * l_inv, ldz * l_inv);

        let safe_rim_w = (cfg.rim_width * scale).max(0.5);
        let rim_on = if cfg.rim_width > 0.0005 { 1.0 } else { 0.0 };
        let rim_pow = cfg.rim_power.clamp(0.5, 8.0);
        let rim_dir_pow = cfg.rim_directional_power.clamp(1.0, 6.0);
        let rim_int = cfg.rim_intensity.clamp(0.0, 2.5);
        let spec_int = cfg.specular_intensity.clamp(0.0, 2.0);
        let shininess = cfg.shininess.clamp(2.0, 128.0);
        let sheen_int = cfg.sheen_intensity.clamp(0.0, 1.5);
        let ao_int = cfg.ao_intensity.clamp(0.0, 1.0);
        let ao_rad = (cfg.ao_radius * scale).max(0.5);
        let smooth_zone = (1.0 * scale).max(0.8);
        let grad_e = (w.min(h) as f32 / 560.0).clamp(0.45, 1.20);

        let profile_h = |d_val: f32| -> f32 {
            if d_val > smooth_zone {
                return 0.0;
            }
            let t = ((-d_val).max(0.0) / lens_band).clamp(0.0, 1.0);
            let inv_t = (1.0 - t).clamp(0.0, 1.0);
            let inner = (1.0 - inv_t.powf(n_shape)).max(0.0);
            let h_val = inner.powf(1.0 / n_shape) * z_scale;
            let fade = 1.0 - smoothstep_f(-smooth_zone, smooth_zone, d_val);
            h_val * fade
        };

        let flat_sheen = (light_dir.2.max(0.0).powf(1.65) * sheen_int).clamp(0.0, 1.5);
        let flat_light_q = ((flat_sheen / 1.5) * 255.0).round().clamp(0.0, 255.0) as u8;
        let reach = lens_band.max(ao_rad).max(safe_rim_w * 2.5) + 4.0;

        let mut cells = vec![
            YoshukeCell {
                dx_q: 0,
                dy_q: 0,
                light_q: flat_light_q,
                ao_q: 0,
                edge_q: 0,
                aa_q: 255,
            };
            (w * h) as usize
        ];

        for y in 0..h {
            let py = y as f32 + 0.5 - hy;
            let qy = py.abs() - (hy - r);
            let row_off = (y * w) as usize;
            let in_middle = qy < -reach;
            let x_ranges = if in_middle {
                let edge = (reach as u32 + 2).min(w);
                [(0, edge), (w.saturating_sub(edge), w)]
            } else {
                [(0, w), (w, w)]
            };

            for &(x_start, x_end) in &x_ranges {
                for x in x_start..x_end {
                    let px = x as f32 + 0.5 - hx;
                    let d = sd_yoshuke_round_rect(px, py, hx, hy, r, corner_exp);
                    let aa = (0.5 - d).clamp(0.0, 1.0);
                    if aa <= 0.001 {
                        cells[row_off + x as usize] = YoshukeCell {
                            dx_q: 0,
                            dy_q: 0,
                            light_q: 0,
                            ao_q: 0,
                            edge_q: 0,
                            aa_q: 0,
                        };
                        continue;
                    }

                    let depth = (-d).max(0.0);
                    let (dir_x, dir_y) = sd_yoshuke_dir(px, py, hx, hy, r, corner_exp);
                    let h_out = profile_h(d + grad_e);
                    let h_in = profile_h(d - grad_e);
                    let slope = (h_out - h_in) / (2.0 * grad_e);
                    let lens_gx = dir_x * slope;
                    let lens_gy = dir_y * slope;
                    let (gx, gy) = if cfg.lens_flip {
                        (-lens_gx, -lens_gy)
                    } else {
                        (lens_gx, lens_gy)
                    };

                    // Surface normals (light uses unflipped lens normal, refraction uses flipped if set)
                    let ln_inv = 1.0 / (lens_gx * lens_gx + lens_gy * lens_gy + 1.0).sqrt();
                    let lnx = -lens_gx * ln_inv;
                    let lny = -lens_gy * ln_inv;
                    let lnz = ln_inv;

                    let n_inv = 1.0 / (gx * gx + gy * gy + 1.0).sqrt();
                    let nx = -gx * n_inv;
                    let ny = -gy * n_inv;
                    let nz = n_inv;

                    // Snell's law refraction for incoming ray I = (0, 0, -1)
                    let cos_i = nz; // -dot(I, N) = nz
                    let k = 1.0 - eta * eta * (1.0 - cos_i * cos_i);
                    let (dx_px, dy_px) = if k > 0.0 && d <= 0.0 {
                        let coef = eta * cos_i - k.sqrt();
                        let rx = coef * nx;
                        let ry = coef * ny;
                        let rz = -eta + coef * nz;
                        let safe_z = (-rz).max(0.15);
                        let edge_t = (1.0 - depth / lens_band).clamp(0.0, 1.0);
                        let lens_shape = edge_t.powf(YOSH_EDGE_LENS_FALLOFF);
                        let mut dpx = (rx / safe_z) * disp_scale * lens_shape * lens_scale;
                        let mut dpy = (ry / safe_z) * disp_scale * lens_shape * lens_scale;
                        let dlen = (dpx * dpx + dpy * dpy).sqrt();
                        if dlen > max_disp && dlen > 1.0e-5 {
                            let s = max_disp / dlen;
                            dpx *= s;
                            dpy *= s;
                        }
                        (dpx, dpy)
                    } else {
                        (0.0, 0.0)
                    };

                    // Exact ryohsuke1231 lighting equations (`glass.frag` lines 1462..1531)
                    let edge_band = (1.0 - smoothstep_f(0.0, safe_rim_w, d.abs())) * rim_on;
                    let rim_dot = (1.0 - lnz.max(0.0)).max(0.0);
                    let rim_fresnel = rim_dot.powf(rim_pow);
                    let n_dot_l = lnx * light_dir.0 + lny * light_dir.1 + lnz * light_dir.2;
                    let light_mask = n_dot_l.abs().powf(rim_dir_pow);

                    // Opposite-side inner AO (macOS Tahoe signature dark underside opposite the rim light!)
                    let ao_mask = 1.0 - smoothstep_f(0.0, ao_rad, depth);
                    let ao_val = (ao_mask * ao_int * (1.0 - light_mask)).clamp(0.0, 1.0);

                    let rim_shape =
                        (edge_band.powf(0.85) * 0.45 + rim_fresnel * 0.55) * edge_band;
                    let final_rim = rim_shape * light_mask * rim_int;

                    // Specular reflection of lightDir across lightNormal toward viewDir=(0,0,1)
                    let refl_z = 2.0 * n_dot_l * lnz - light_dir.2;
                    let spec_dot = refl_z.max(0.0);
                    let spec_mask = (0.25 + 0.75 * aa) * (edge_band + aa * 0.65).clamp(0.0, 1.0);
                    let specular_light = spec_dot.powf(shininess) * spec_int * spec_mask;

                    let idle_rim = edge_band * 0.012;
                    let sheen_facing = n_dot_l.max(0.0);
                    let surface_sheen =
                        sheen_facing.powf(1.65) * (1.0 - 0.45 * edge_band) * sheen_int;

                    let added_light =
                        (specular_light + final_rim + idle_rim + surface_sheen).clamp(0.0, 1.5);
                    let edge_curv = ((1.0 - depth / lens_band).clamp(0.0, 1.0)).powf(2.0);

                    cells[row_off + x as usize] = YoshukeCell {
                        dx_q: (dx_px * 32.0).round().clamp(-32760.0, 32760.0) as i16,
                        dy_q: (dy_px * 32.0).round().clamp(-32760.0, 32760.0) as i16,
                        light_q: ((added_light / 1.5) * 255.0).round().clamp(0.0, 255.0) as u8,
                        ao_q: (ao_val * 255.0).round().clamp(0.0, 255.0) as u8,
                        edge_q: (edge_curv * 255.0).round().clamp(0.0, 255.0) as u8,
                        aa_q: (aa * 255.0).round().clamp(0.0, 255.0) as u8,
                    };
                }
            }
        }

        Self { cells }
    }
}

/// Bounded FIFO-evicting cache of precomputed displacement maps (max 6 entries per engine).
#[derive(Default)]
pub struct DispMapCache {
    maps: HashMap<DispKey, DispMap>,
    order: std::collections::VecDeque<DispKey>,
    yoshuke_maps: HashMap<YoshukeKey, YoshukeMap>,
    yoshuke_order: std::collections::VecDeque<YoshukeKey>,
}

impl DispMapCache {
    pub fn get_or_build(
        &mut self,
        w: u32,
        h: u32,
        radius: f32,
        bevel: f32,
        rim: f32,
        t: &LgType,
    ) -> &DispMap {
        let r = if radius < 0.0 {
            (h as f32) * 0.5
        } else {
            radius.clamp(0.0, (w.min(h) as f32) * 0.5)
        };
        let key = DispMap::key_for(w, h, r, bevel, rim, t);
        if !self.maps.contains_key(&key) {
            while self.maps.len() >= 6 {
                if let Some(old_k) = self.order.pop_front() {
                    self.maps.remove(&old_k);
                } else {
                    self.maps.clear();
                    break;
                }
            }
            let built = DispMap::build(w, h, r, bevel, rim, t);
            self.maps.insert(key, built);
            self.order.push_back(key);
        }
        &self.maps[&key]
    }

    pub fn get_or_build_yoshuke(
        &mut self,
        w: u32,
        h: u32,
        radius: f32,
        scale: f32,
        cfg: &YoshukeGlassConfig,
    ) -> &YoshukeMap {
        let r = if radius < 0.0 {
            (h as f32) * 0.5
        } else {
            radius.clamp(0.0, (w.min(h) as f32) * 0.5)
        };
        let key = YoshukeMap::key_for(w, h, r, scale, cfg);
        if !self.yoshuke_maps.contains_key(&key) {
            while self.yoshuke_maps.len() >= 6 {
                if let Some(old_k) = self.yoshuke_order.pop_front() {
                    self.yoshuke_maps.remove(&old_k);
                } else {
                    self.yoshuke_maps.clear();
                    break;
                }
            }
            let built = YoshukeMap::build(w, h, r, scale, cfg);
            self.yoshuke_maps.insert(key, built);
            self.yoshuke_order.push_back(key);
        }
        &self.yoshuke_maps[&key]
    }

    pub fn clear(&mut self) {
        self.maps.clear();
        self.maps.shrink_to_fit();
        self.order.clear();
        self.order.shrink_to_fit();
        self.yoshuke_maps.clear();
        self.yoshuke_maps.shrink_to_fit();
        self.yoshuke_order.clear();
        self.yoshuke_order.shrink_to_fit();
    }
}

#[inline(always)]
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline(always)]
fn sample_frosted(
    backdrop: &BackdropPyramid,
    sx: f32,
    sy: f32,
    soft_sx: f32,
    soft_sy: f32,
    blur_sx: f32,
    blur_sy: f32,
    f: f32,
) -> [f32; 3] {
    if f <= 0.001 {
        backdrop.sharp.sample_rgb(sx, sy)
    } else if f < 0.5 {
        let a = backdrop.sharp.sample_rgb(sx, sy);
        let b = backdrop.soft.sample_rgb(sx * soft_sx, sy * soft_sy);
        mix3(a, b, f * 2.0)
    } else if f >= 0.999 {
        backdrop.blur.sample_rgb(sx * blur_sx, sy * blur_sy)
    } else {
        let a = backdrop.soft.sample_rgb(sx * soft_sx, sy * soft_sy);
        let b = backdrop.blur.sample_rgb(sx * blur_sx, sy * blur_sy);
        mix3(a, b, f * 2.0 - 1.0)
    }
}

/// Renders a rounded panel of size `(w, h)` positioned at `(panel_x, panel_y)` over `backdrop`.
/// Implements the exact `liquid_glass.agsl` fragment shader!
/// Output buffer is RGBA8 straight-alpha (compatible with `gdk::MemoryFormat::R8g8b8a8`).
pub fn render_liquid_panel(
    backdrop: &BackdropPyramid,
    panel_x: f32,
    panel_y: f32,
    w: u32,
    h: u32,
    radius: f32,
    lg_type: Option<&LgType>,
    veil_rgba: [f32; 4],
    cache: &mut DispMapCache,
) -> ImageBuf {
    render_liquid_panel_alpha(
        backdrop, panel_x, panel_y, w, h, radius, lg_type, veil_rgba, 1.0, cache,
    )
}

/// Same as `render_liquid_panel`, with configurable `interior_alpha` (`0.4..=1.0`) and
/// optional `render_scale` (e.g. `1.0` full-res or `0.5` half-res for ultra-fast 60 FPS large panels!).
#[allow(clippy::too_many_arguments)]
pub fn render_liquid_panel_alpha(
    backdrop: &BackdropPyramid,
    panel_x: f32,
    panel_y: f32,
    w: u32,
    h: u32,
    radius: f32,
    lg_type: Option<&LgType>,
    veil_rgba: [f32; 4],
    interior_alpha: f32,
    cache: &mut DispMapCache,
) -> ImageBuf {
    render_liquid_panel_scaled(
        backdrop,
        panel_x,
        panel_y,
        w,
        h,
        radius,
        lg_type,
        veil_rgba,
        interior_alpha,
        1.0,
        cache,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_liquid_panel_scaled(
    backdrop: &BackdropPyramid,
    panel_x: f32,
    panel_y: f32,
    w: u32,
    h: u32,
    radius: f32,
    lg_type: Option<&LgType>,
    veil_rgba: [f32; 4],
    interior_alpha: f32,
    scale: f32,
    cache: &mut DispMapCache,
) -> ImageBuf {
    let sc = scale.clamp(0.25, 1.0);
    let rw = ((w as f32 * sc).round() as u32).max(2);
    let rh = ((h as f32 * sc).round() as u32).max(2);
    let inv_sc = 1.0 / sc;
    let interior_a = interior_alpha.clamp(0.12, 1.0);
    let mut out = ImageBuf::new(rw, rh);

    let soft_sx = backdrop.soft.w as f32 / backdrop.sharp.w as f32;
    let soft_sy = backdrop.soft.h as f32 / backdrop.sharp.h as f32;
    let blur_sx = backdrop.blur.w as f32 / backdrop.sharp.w as f32;
    let blur_sy = backdrop.blur.h as f32 / backdrop.sharp.h as f32;

    if let Some(t) = lg_type {
        let scaled_bevel = t.bevel * sc;
        let scaled_rim = t.rim * sc;
        let scaled_r = if radius < 0.0 { -1.0 } else { radius * sc };
        let map = cache.get_or_build(rw, rh, scaled_r, scaled_bevel, scaled_rim, t);
        let u_disp = t.refraction / 2.5;
        let u_chroma = t.chroma;
        let u_frost = t.frost;
        let u_rim_clear = t.rim_clear;
        let u_specular = t.specular;
        let u_shade = t.shade;
        let u_saturation = t.saturation;
        let u_tint_rgb = [veil_rgba[0], veil_rgba[1], veil_rgba[2]];
        let u_tint_a = (veil_rgba[3] * t.tint).clamp(0.0, 1.0);
        let interior_a_u8 = (interior_a * 255.0).round() as u8;

        // FULL MiauLauncher Liquid Glass optical refraction shader!
        // Fast-paths flat interior pixels (`dx_q == 0 && dy_q == 0 && spec_q == 0`, >85% of area)
        // to skip `sqrt`, chromatic sampling, edge shade, and specular blending!
        for y in 0..rh {
            let sy = panel_y + (y as f32 + 0.5) * inv_sc;
            let row = (y * rw) as usize;
            let row_cells = &map.cells[row..row + rw as usize];
            let row_out = &mut out.data[row * 4..(row + rw as usize) * 4];
            for x in 0..rw as usize {
                let cell = row_cells[x];
                if cell.aa_q == 0 {
                    continue;
                }
                let sx = panel_x + (x as f32 + 0.5) * inv_sc;
                let idx = x * 4;

                // Ultra-fast flat interior path (no bevel displacement, no specular rim)
                if cell.dx_q == 0 && cell.dy_q == 0 && cell.spec_q == 0 {
                    let mut col = sample_frosted(
                        backdrop, sx, sy, soft_sx, soft_sy, blur_sx, blur_sy, u_frost,
                    );
                    let luma = 0.2126 * col[0] + 0.7152 * col[1] + 0.0722 * col[2];
                    col = [
                        (luma + (col[0] - luma) * u_saturation).max(0.0),
                        (luma + (col[1] - luma) * u_saturation).max(0.0),
                        (luma + (col[2] - luma) * u_saturation).max(0.0),
                    ];
                    col = mix3(col, u_tint_rgb, u_tint_a);
                    row_out[idx] = (col[0].min(1.0) * 255.0) as u8;
                    row_out[idx + 1] = (col[1].min(1.0) * 255.0) as u8;
                    row_out[idx + 2] = (col[2].min(1.0) * 255.0) as u8;
                    row_out[idx + 3] = if cell.aa_q == 255 {
                        interior_a_u8
                    } else {
                        ((cell.aa_q as f32 * (1.0 / 255.0) * interior_a) * 255.0).round() as u8
                    };
                    continue;
                }

                let aa = cell.aa_q as f32 * (1.0 / 255.0);
                let dx = cell.dx_q as f32 * (1.0 / 2048.0);
                let dy = cell.dy_q as f32 * (1.0 / 2048.0);
                let spec_map = cell.spec_q as f32 * (1.0 / 255.0);
                let e = ((dx * dx + dy * dy).sqrt() * 1.2).clamp(0.0, 1.0);
                let spec = (spec_map * u_specular).clamp(0.0, 1.0);

                let mut col = if e < 0.03 {
                    sample_frosted(backdrop, sx, sy, soft_sx, soft_sy, blur_sx, blur_sy, u_frost)
                } else {
                    let off_x = dx * u_disp;
                    let off_y = dy * u_disp;
                    let cr = backdrop
                        .sharp
                        .sample_rgb(sx + off_x * (1.0 + u_chroma), sy + off_y * (1.0 + u_chroma))[0];
                    let cg = backdrop.sharp.sample_rgb(sx + off_x, sy + off_y)[1];
                    let cb = backdrop
                        .sharp
                        .sample_rgb(sx + off_x * (1.0 - u_chroma), sy + off_y * (1.0 - u_chroma))[2];
                    let lens = [cr, cg, cb];
                    let f = u_frost * (1.0 - e * u_rim_clear);
                    if f < 0.01 {
                        lens
                    } else {
                        let fr = sample_frosted(
                            backdrop,
                            sx + off_x,
                            sy + off_y,
                            soft_sx,
                            soft_sy,
                            blur_sx,
                            blur_sy,
                            f,
                        );
                        mix3(lens, fr, (f * 1.5).clamp(0.0, 1.0))
                    }
                };

                // Saturation
                let luma = 0.2126 * col[0] + 0.7152 * col[1] + 0.0722 * col[2];
                col = [
                    (luma + (col[0] - luma) * u_saturation).max(0.0),
                    (luma + (col[1] - luma) * u_saturation).max(0.0),
                    (luma + (col[2] - luma) * u_saturation).max(0.0),
                ];

                // Tint veil
                col = mix3(col, u_tint_rgb, u_tint_a);

                // Inner edge shade (negative shade brightens the edge)
                let shade_mul = 1.0 - u_shade * e * 0.45;
                col = [
                    (col[0] * shade_mul).max(0.0),
                    (col[1] * shade_mul).max(0.0),
                    (col[2] * shade_mul).max(0.0),
                ];

                // Screen-blended specular highlight
                col = [
                    (col[0] + spec - col[0] * spec).clamp(0.0, 1.0),
                    (col[1] + spec - col[1] * spec).clamp(0.0, 1.0),
                    (col[2] + spec - col[2] * spec).clamp(0.0, 1.0),
                ];

                let edge_boost = (e * 0.95 + spec).clamp(0.0, 1.0);
                let final_a = aa * (interior_a + (1.0 - interior_a) * edge_boost);
                row_out[idx] = (col[0] * 255.0).round() as u8;
                row_out[idx + 1] = (col[1] * 255.0).round() as u8;
                row_out[idx + 2] = (col[2] * 255.0).round() as u8;
                row_out[idx + 3] = (final_a * 255.0).round() as u8;
            }
        }
    } else {
        // Classic glass fallback (GlassDrawable: blurred backdrop + veil + diagonal 1px border)
        let r = if radius < 0.0 {
            (rh as f32) * 0.5
        } else {
            (radius * sc).clamp(0.0, (rw.min(rh) as f32) * 0.5)
        };
        let hx = rw as f32 * 0.5;
        let hy = rh as f32 * 0.5;
        let ix = hx - r;
        let iy = hy - r;
        let wf = rw as f32;
        let hf = rh as f32;

        for y in 0..rh {
            let py = y as f32 + 0.5 - hy;
            let qy = py.abs() - iy;
            let sy = panel_y + (y as f32 + 0.5) * inv_sc;
            let row = (y * rw) as usize;
            for x in 0..rw {
                let pxl = x as f32 + 0.5 - hx;
                let qx = pxl.abs() - ix;
                let ox = qx.max(0.0);
                let oy = qy.max(0.0);
                let sd = (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r;
                let aa = (0.5 - sd).clamp(0.0, 1.0);
                if aa <= 0.001 {
                    continue;
                }
                let sx = panel_x + (x as f32 + 0.5) * inv_sc;
                let bg = backdrop.blur.sample_rgb(sx * blur_sx, sy * blur_sy);
                let mut col = mix3(bg, [veil_rgba[0], veil_rgba[1], veil_rgba[2]], veil_rgba[3]);

                if -sd <= 1.2 {
                    let diag = ((x as f32 / wf) + (y as f32 / hf)) * 0.5;
                    let border_a = (0.35 * (1.0 - diag).max(0.0)).clamp(0.0, 1.0);
                    col = mix3(col, [1.0, 1.0, 1.0], border_a);
                }

                let idx = (row + x as usize) * 4;
                let final_a = aa * interior_a;
                out.data[idx] = (col[0] * 255.0).round() as u8;
                out.data[idx + 1] = (col[1] * 255.0).round() as u8;
                out.data[idx + 2] = (col[2] * 255.0).round() as u8;
                out.data[idx + 3] = (final_a * 255.0).round() as u8;
            }
        }
    }

    out
}

/// Pure GPU-composited Liquid Glass optical overlay (ZERO frozen screenshots, ZERO background sampling!).
/// Designed to composite directly over KWin 6's real-time 60 FPS GPU `ext_background_effect_v1` blur:
/// - Translucent tinted glass interior with subtle vertical sheen (lets real live 60 FPS windows shine through!)
/// - Full MiauLauncher Snell-law curved bevel geometry (`bevel`, `profile`, `thickness`, `rim`, `ior`)
/// - Prismatic chromatic rim dispersion (`chroma` + `refraction`) along the curved lens edges
/// - Dual-source liquid specular highlights + inner bevel depth shading (`specular`, `shade`)
/// - Independent of `(x, y)` screen coordinates -> dragging Launcher / overlays recomputes ZERO CPU pixels!
#[allow(clippy::too_many_arguments)]
pub fn render_optical_glass_overlay(
    w: u32,
    h: u32,
    radius: f32,
    lg_type: Option<&LgType>,
    veil_rgba: [f32; 4],
    dark: bool,
    interior_alpha: f32,
    cache: &mut DispMapCache,
) -> ImageBuf {
    let w = w.max(2);
    let h = h.max(2);
    let mut out = ImageBuf::new(w, h);
    let wf = w as f32;
    let hf = h as f32;
    let inv_hf = 1.0 / hf;

    // Base glass tint color (richer dark obsidian-slate in dark mode, clean pearl-white in light mode)
    let base_rgb: [f32; 3] = if dark {
        [
            veil_rgba[0],
            veil_rgba[1],
            veil_rgba[2],
        ]
    } else {
        [
            (veil_rgba[0] * 0.70 + 0.28).min(1.0),
            (veil_rgba[1] * 0.70 + 0.29).min(1.0),
            (veil_rgba[2] * 0.70 + 0.30).min(1.0),
        ]
    };

    if let Some(t) = lg_type {
        let map = cache.get_or_build(w, h, radius, t.bevel, t.rim, t);
        let u_tint = t.tint.clamp(0.0, 1.5);
        let u_frost = t.frost.clamp(0.0, 1.0);
        let u_chroma = t.chroma.clamp(0.0, 1.0);
        let u_refract = (t.refraction / 20.0).clamp(0.15, 2.2);
        let u_specular = t.specular.clamp(0.0, 1.5);
        let u_shade = t.shade.clamp(-1.0, 1.0);
        let u_sat = t.saturation.clamp(0.5, 2.0);
        let u_rim_clear = t.rim_clear.clamp(0.0, 1.0);

        // Crystal-clear translucent interior: responds cleanly to live_passthrough_alpha (2..92%),
        // tint, and frost without ever turning milky/opaque unless the user raises them!
        let tint_factor = (0.14 + 0.70 * u_tint + 0.34 * u_frost).clamp(0.06, 1.25);
        let base_a = (interior_alpha * tint_factor * (0.36 + 0.64 * veil_rgba[3])).clamp(0.02, 0.76);
        let prism_strength = (u_chroma * u_refract * (0.65 + 0.35 * u_sat)).clamp(0.0, 0.85);

        for y in 0..h {
            let v_grad = 1.0 - (y as f32 + 0.5) * inv_hf; // 1.0 at top -> 0.0 at bottom
            let sheen = if dark {
                (v_grad - 0.38) * 0.045
            } else {
                (v_grad - 0.35) * 0.065
            };
            let flat_r = ((base_rgb[0] + sheen).clamp(0.0, 1.0) * 255.0).round() as u8;
            let flat_g = ((base_rgb[1] + sheen).clamp(0.0, 1.0) * 255.0).round() as u8;
            let flat_b = ((base_rgb[2] + sheen * 1.15).clamp(0.0, 1.0) * 255.0).round() as u8;
            let flat_a_u8 = (base_a * 255.0).round() as u8;

            let row = (y * w) as usize;
            let row_cells = &map.cells[row..row + w as usize];
            let row_out = &mut out.data[row * 4..(row + w as usize) * 4];

            for x in 0..w as usize {
                let cell = row_cells[x];
                if cell.aa_q == 0 {
                    continue;
                }
                let idx = x * 4;

                // Ultra-fast flat interior path (>82% of pixels): ZERO sqrt/branches!
                if cell.dx_q == 0 && cell.dy_q == 0 && cell.spec_q == 0 {
                    row_out[idx] = flat_r;
                    row_out[idx + 1] = flat_g;
                    row_out[idx + 2] = flat_b;
                    row_out[idx + 3] = if cell.aa_q == 255 {
                        flat_a_u8
                    } else {
                        ((cell.aa_q as f32 * (1.0 / 255.0) * base_a) * 255.0).round() as u8
                    };
                    continue;
                }

                let aa = cell.aa_q as f32 * (1.0 / 255.0);
                let dx = cell.dx_q as f32 * (1.0 / 2048.0);
                let dy = cell.dy_q as f32 * (1.0 / 2048.0);
                let spec_map = cell.spec_q as f32 * (1.0 / 255.0);

                // Optical bevel curvature strength e in 0..1
                let d_mag = (dx * dx + dy * dy).sqrt();
                let e = (d_mag * 1.15).clamp(0.0, 1.0);
                let e2 = e * e;

                // Dual specular: crisp upper-left highlight + softer bottom-right liquid bounce caustic
                let bounce_dir = ((dx + dy) * std::f32::consts::FRAC_1_SQRT_2).clamp(0.0, 1.0);
                let primary_spec = (spec_map * u_specular * 0.92).clamp(0.0, 1.0);
                let bounce_spec = (bounce_dir * e2 * u_specular * 0.24).clamp(0.0, 0.42);
                let spec = (primary_spec + bounce_spec).clamp(0.0, 1.0);

                // Start from vertical glass body color
                let mut r = (base_rgb[0] + sheen).clamp(0.0, 1.0);
                let mut g = (base_rgb[1] + sheen).clamp(0.0, 1.0);
                let mut b = (base_rgb[2] + sheen * 1.15).clamp(0.0, 1.0);

                // Subtle curved lens clarity highlight concentrated tightly near the rim (never milky!)
                let rim_lift = e2 * (0.04 + 0.07 * u_rim_clear);
                if dark {
                    r += rim_lift * 0.90;
                    g += rim_lift * 1.00;
                    b += rim_lift * 1.18;
                } else {
                    r += rim_lift * 0.65;
                    g += rim_lift * 0.68;
                    b += rim_lift * 0.74;
                }

                // Prismatic chromatic dispersion along curved glass bevel (`chroma` + `refraction`)
                if prism_strength > 0.005 && e > 0.04 {
                    let axis = ((dx * std::f32::consts::FRAC_1_SQRT_2 + dy * std::f32::consts::FRAC_1_SQRT_2) / d_mag.max(0.001)).clamp(-1.0, 1.0);
                    let warm = (-axis).max(0.0) * e2 * prism_strength;
                    let cool = axis.max(0.0) * e2 * prism_strength;
                    r = (r + warm * 0.26 + cool * 0.10).clamp(0.0, 1.0);
                    g = (g + warm * 0.18 + cool * 0.22).clamp(0.0, 1.0);
                    b = (b + warm * 0.10 + cool * 0.34).clamp(0.0, 1.0);
                }

                // Inner edge thickness shade (`shade`: positive deepens rim contrast, negative lifts it)
                let shade_mul = (1.0 - u_shade * e2 * 0.34).clamp(0.55, 1.40);
                r = (r * shade_mul).clamp(0.0, 1.0);
                g = (g * shade_mul).clamp(0.0, 1.0);
                b = (b * shade_mul).clamp(0.0, 1.0);

                // Screen-blend specular highlight so rim gleams cleanly over transparent glass
                r = (r + spec - r * spec).clamp(0.0, 1.0);
                g = (g + spec - g * spec).clamp(0.0, 1.0);
                b = (b + spec - b * spec).clamp(0.0, 1.0);

                // Keep glass body genuinely transparent even with wide bevels; only specular & tight outer edge lift alpha!
                let rim_alpha_boost = (spec * 0.90 + (e2 * e) * 0.12).clamp(0.0, 0.96);
                let final_a = aa * (base_a + (1.0 - base_a) * rim_alpha_boost);

                row_out[idx] = (r * 255.0).round() as u8;
                row_out[idx + 1] = (g * 255.0).round() as u8;
                row_out[idx + 2] = (b * 255.0).round() as u8;
                row_out[idx + 3] = (final_a * 255.0).round() as u8;
            }
        }
    } else {
        // Classic frosted glass mode over live KWin GPU blur (clean rounded fill + crisp 1px diagonal rim)
        let r = if radius < 0.0 {
            hf * 0.5
        } else {
            radius.clamp(0.0, wf.min(hf) * 0.5)
        };
        let hx = wf * 0.5;
        let hy = hf * 0.5;
        let ix = hx - r;
        let iy = hy - r;
        let base_a = (interior_alpha * (0.68 + 0.32 * veil_rgba[3])).clamp(0.18, 0.78);

        for y in 0..h {
            let py = y as f32 + 0.5 - hy;
            let qy = py.abs() - iy;
            let row = (y * w) as usize;
            let row_out = &mut out.data[row * 4..(row + w as usize) * 4];
            for x in 0..w {
                let pxl = x as f32 + 0.5 - hx;
                let qx = pxl.abs() - ix;
                let ox = qx.max(0.0);
                let oy = qy.max(0.0);
                let sd = (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r;
                let aa = (0.5 - sd).clamp(0.0, 1.0);
                if aa <= 0.001 {
                    continue;
                }
                let mut col = base_rgb;
                let mut a = base_a;
                if -sd <= 1.35 {
                    let diag = ((x as f32 / wf) + (y as f32 / hf)) * 0.5;
                    let border_s = (0.55 * (1.0 - diag * 0.65)).clamp(0.12, 0.65);
                    col = mix3(col, [1.0, 1.0, 1.0], border_s);
                    a = (base_a + (1.0 - base_a) * border_s).clamp(0.0, 1.0);
                }
                let idx = (x as usize) * 4;
                row_out[idx] = (col[0] * 255.0).round() as u8;
                row_out[idx + 1] = (col[1] * 255.0).round() as u8;
                row_out[idx + 2] = (col[2] * 255.0).round() as u8;
                row_out[idx + 3] = (aa * a * 255.0).round() as u8;
            }
        }
    }

    out
}

/// Oklab color-space conversion & `backdropHighlight` faithfully ported from
/// `ryohsuke1231/liquid-glass/shaders/glass.frag` (lines 809..864): keeps highlights tinted
/// with the real hue behind the glass (`HIGHLIGHT_CHROMA_GAIN = 1.25`) instead of washing to grey!
#[inline(always)]
fn to_oklab(c: [f32; 3]) -> [f32; 3] {
    let lr = c[0].max(0.0).powf(2.2);
    let lg = c[1].max(0.0).powf(2.2);
    let lb = c[2].max(0.0).powf(2.2);
    let l = (0.41222147 * lr + 0.53633254 * lg + 0.05144599 * lb).max(0.0).cbrt();
    let m = (0.21190350 * lr + 0.68069955 * lg + 0.10739696 * lb).max(0.0).cbrt();
    let s = (0.08830246 * lr + 0.28171884 * lg + 0.62997870 * lb).max(0.0).cbrt();
    [
        0.21045426 * l + 0.79361779 * m - 0.00407205 * s,
        1.97799850 * l - 2.42859221 * m + 0.45059371 * s,
        0.02590404 * l + 0.78277177 * m - 0.80867577 * s,
    ]
}

#[inline(always)]
fn oklab_to_linear(lab: [f32; 3]) -> [f32; 3] {
    let l = lab[0] + 0.39633778 * lab[1] + 0.21580376 * lab[2];
    let m = lab[0] - 0.10556135 * lab[1] - 0.06385417 * lab[2];
    let s = lab[0] - 0.08948418 * lab[1] - 1.29148555 * lab[2];
    let l3 = l * l * l;
    let m3 = m * m * m;
    let s3 = s * s * s;
    [
        4.07674166 * l3 - 3.30771159 * m3 + 0.23096993 * s3,
        -1.26843800 * l3 + 2.60975740 * m3 - 0.34131940 * s3,
        -0.00419609 * l3 - 0.70341861 * m3 + 1.70761470 * s3,
    ]
}

#[inline(always)]
fn gamut_room(from: f32, delta: f32) -> f32 {
    if delta > 1.0e-6 {
        (1.0 - from) / delta
    } else if delta < -1.0e-6 {
        -from / delta
    } else {
        1.0
    }
}

#[inline(always)]
fn yoshuke_backdrop_highlight(base: [f32; 3], lit: [f32; 3], light: f32) -> [f32; 3] {
    let mut lit_lab = to_oklab(lit);
    let base_lab = to_oklab(base);
    let mix_t = (light * 4.0).clamp(0.0, 1.0);
    lit_lab[1] = lit_lab[1] + (base_lab[1] * 1.25 - lit_lab[1]) * mix_t;
    lit_lab[2] = lit_lab[2] + (base_lab[2] * 1.25 - lit_lab[2]) * mix_t;

    let from = [
        lit[0].max(0.0).powf(2.2),
        lit[1].max(0.0).powf(2.2),
        lit[2].max(0.0).powf(2.2),
    ];
    let target = oklab_to_linear(lit_lab);
    let delta = [target[0] - from[0], target[1] - from[1], target[2] - from[2]];
    let t = gamut_room(from[0], delta[0])
        .min(gamut_room(from[1], delta[1]))
        .min(gamut_room(from[2], delta[2]))
        .min(1.0)
        .max(0.0);
    let inv_g = 1.0 / 2.2;
    [
        (from[0] + delta[0] * t).clamp(0.0, 1.0).powf(inv_g),
        (from[1] + delta[1] * t).clamp(0.0, 1.0).powf(inv_g),
        (from[2] + delta[2] * t).clamp(0.0, 1.0).powf(inv_g),
    ]
}

/// Full optical refraction renderer for **`Liquid Glass de yoshuke123`** (`ryohsuke1231/liquid-glass`):
/// continuous squircle corners, fixed-band superellipse dome, Snell's-law refraction with `EDGE_LENS_FALLOFF`,
/// dispersion, opposite-side inner AO, directional Fresnel rim, specular/sheen screen blend, and Oklab
/// backdrop-colored highlights. Used for Settings preview, Desktop widgets, static wallpaper mode, and
/// 0.35x ultra-fast 60 FPS drag glass!
#[allow(clippy::too_many_arguments)]
pub fn render_yoshuke_panel_scaled(
    backdrop: &BackdropPyramid,
    panel_x: f32,
    panel_y: f32,
    w: u32,
    h: u32,
    radius: f32,
    cfg: &YoshukeGlassConfig,
    veil_rgba: [f32; 4],
    dark: bool,
    interior_alpha: f32,
    scale: f32,
    cache: &mut DispMapCache,
) -> ImageBuf {
    let sc = scale.clamp(0.25, 1.0);
    let rw = ((w as f32 * sc).round() as u32).max(2);
    let rh = ((h as f32 * sc).round() as u32).max(2);
    let inv_sc = 1.0 / sc;
    let mut out = ImageBuf::new(rw, rh);
    let interior_a = interior_alpha.clamp(0.05, 1.0);

    let soft_sx = backdrop.soft.w as f32 / backdrop.sharp.w.max(1) as f32;
    let soft_sy = backdrop.soft.h as f32 / backdrop.sharp.h.max(1) as f32;
    let blur_sx = backdrop.blur.w as f32 / backdrop.sharp.w.max(1) as f32;
    let blur_sy = backdrop.blur.h as f32 / backdrop.sharp.h.max(1) as f32;

    let scaled_r = if radius < 0.0 { -1.0 } else { radius * sc };
    let map = cache.get_or_build_yoshuke(rw, rh, scaled_r, sc, cfg);

    let frost_amt = (cfg.blur_radius / 26.0).clamp(0.0, 1.0);
    let chroma = cfg.chroma_strength.clamp(0.0, 1.0);
    let tint_rgb = if dark {
        [
            veil_rgba[0],
            veil_rgba[1],
            veil_rgba[2],
        ]
    } else {
        [
            (veil_rgba[0] * 0.65 + 0.35).min(1.0),
            (veil_rgba[1] * 0.65 + 0.35).min(1.0),
            (veil_rgba[2] * 0.65 + 0.35).min(1.0),
        ]
    };
    let tint_str = cfg.tint_strength.clamp(0.0, 0.85);
    let hl_oklab = cfg.highlight_backdrop_color;
    let interior_a_u8 = (interior_a * 255.0).round() as u8;

    for y in 0..rh {
        let sy = panel_y + (y as f32 + 0.5) * inv_sc;
        let row = (y * rw) as usize;
        let row_cells = &map.cells[row..row + rw as usize];
        let row_out = &mut out.data[row * 4..(row + rw as usize) * 4];
        for x in 0..rw as usize {
            let cell = row_cells[x];
            if cell.aa_q == 0 {
                continue;
            }
            let sx = panel_x + (x as f32 + 0.5) * inv_sc;
            let idx = x * 4;

            // Fast interior path
            if cell.dx_q == 0 && cell.dy_q == 0 && cell.ao_q == 0 && cell.light_q <= 2 {
                let bg = sample_frosted(
                    backdrop, sx, sy, soft_sx, soft_sy, blur_sx, blur_sy, frost_amt,
                );
                let col = mix3(bg, tint_rgb, tint_str);
                row_out[idx] = (col[0].min(1.0) * 255.0) as u8;
                row_out[idx + 1] = (col[1].min(1.0) * 255.0) as u8;
                row_out[idx + 2] = (col[2].min(1.0) * 255.0) as u8;
                row_out[idx + 3] = if cell.aa_q == 255 {
                    interior_a_u8
                } else {
                    ((cell.aa_q as f32 * (1.0 / 255.0) * interior_a) * 255.0).round() as u8
                };
                continue;
            }

            let aa = cell.aa_q as f32 * (1.0 / 255.0);
            let off_x = (cell.dx_q as f32 * (1.0 / 32.0)) * inv_sc;
            let off_y = (cell.dy_q as f32 * (1.0 / 32.0)) * inv_sc;
            let added_light = cell.light_q as f32 * (1.5 / 255.0);
            let ao = cell.ao_q as f32 * (1.0 / 255.0);

            let refracted = if chroma > 0.005 && (off_x * off_x + off_y * off_y) > 0.25 {
                let cx = off_x * chroma;
                let cy = off_y * chroma;
                let cr = sample_frosted(
                    backdrop,
                    sx + off_x - cx,
                    sy + off_y - cy,
                    soft_sx,
                    soft_sy,
                    blur_sx,
                    blur_sy,
                    frost_amt,
                )[0];
                let cg = sample_frosted(
                    backdrop,
                    sx + off_x,
                    sy + off_y,
                    soft_sx,
                    soft_sy,
                    blur_sx,
                    blur_sy,
                    frost_amt,
                )[1];
                let cb = sample_frosted(
                    backdrop,
                    sx + off_x + cx,
                    sy + off_y + cy,
                    soft_sx,
                    soft_sy,
                    blur_sx,
                    blur_sy,
                    frost_amt,
                )[2];
                [cr, cg, cb]
            } else {
                sample_frosted(
                    backdrop,
                    sx + off_x,
                    sy + off_y,
                    soft_sx,
                    soft_sy,
                    blur_sx,
                    blur_sy,
                    frost_amt,
                )
            };

            let mut base = mix3(refracted, tint_rgb, tint_str);
            // Opposite-side inner AO
            let ao_mul = (1.0 - ao).max(0.0);
            base = [base[0] * ao_mul, base[1] * ao_mul, base[2] * ao_mul];

            // Screen blend (never blows out white backgrounds)
            let mut lit = [
                base[0] + added_light - base[0] * added_light,
                base[1] + added_light - base[1] * added_light,
                base[2] + added_light - base[2] * added_light,
            ];
            let max_c = lit[0].max(lit[1]).max(lit[2]);
            if max_c > 1.0 {
                let inv_m = 1.0 / max_c;
                lit = [lit[0] * inv_m, lit[1] * inv_m, lit[2] * inv_m];
            }
            if hl_oklab && added_light > 0.01 {
                lit = yoshuke_backdrop_highlight(base, lit, added_light);
            }

            let edge_boost = (added_light * 0.90 + ao * 0.45).clamp(0.0, 1.0);
            let final_a = aa * (interior_a + (1.0 - interior_a) * edge_boost);
            row_out[idx] = (lit[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            row_out[idx + 1] = (lit[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            row_out[idx + 2] = (lit[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            row_out[idx + 3] = (final_a * 255.0).round() as u8;
        }
    }
    out
}

/// Live KWin 6 GPU-composited optical overlay for **`Liquid Glass de yoshuke123`** (`ryohsuke1231/liquid-glass`):
/// renders continuous squircle geometry, ultra-crisp 2.3px directional Fresnel rim at `light_angle_deg`,
/// opposite-side inner AO shadow, subtle edge refraction prism, and clean Tahoe translucent tint directly
/// over KWin 6's real-time 60 FPS GPU blur!
#[allow(clippy::too_many_arguments)]
pub fn render_yoshuke_glass_overlay(
    w: u32,
    h: u32,
    radius: f32,
    cfg: &YoshukeGlassConfig,
    veil_rgba: [f32; 4],
    dark: bool,
    interior_alpha: f32,
    cache: &mut DispMapCache,
) -> ImageBuf {
    let w = w.max(2);
    let h = h.max(2);
    let mut out = ImageBuf::new(w, h);
    let map = cache.get_or_build_yoshuke(w, h, radius, 1.0, cfg);

    let tint_rgb = if dark {
        [
            veil_rgba[0],
            veil_rgba[1],
            veil_rgba[2],
        ]
    } else {
        [
            (veil_rgba[0] * 0.60 + 0.38).min(1.0),
            (veil_rgba[1] * 0.60 + 0.39).min(1.0),
            (veil_rgba[2] * 0.60 + 0.40).min(1.0),
        ]
    };

    // Clean crystal-clear Tahoe interior governed by `tint_strength` and `interior_alpha`
    let tint_s = cfg.tint_strength.clamp(0.0, 0.85);
    let base_a = (interior_alpha * (0.28 + 1.15 * tint_s)).clamp(0.02, 0.72);
    let chroma = cfg.chroma_strength.clamp(0.0, 1.0);
    let flat_r = (tint_rgb[0] * 255.0).round() as u8;
    let flat_g = (tint_rgb[1] * 255.0).round() as u8;
    let flat_b = (tint_rgb[2] * 255.0).round() as u8;
    let flat_a_u8 = (base_a * 255.0).round() as u8;

    for y in 0..h {
        let row = (y * w) as usize;
        let row_cells = &map.cells[row..row + w as usize];
        let row_out = &mut out.data[row * 4..(row + w as usize) * 4];
        for x in 0..w as usize {
            let cell = row_cells[x];
            if cell.aa_q == 0 {
                continue;
            }
            let idx = x * 4;
            if cell.light_q <= 2 && cell.ao_q == 0 && cell.edge_q == 0 {
                row_out[idx] = flat_r;
                row_out[idx + 1] = flat_g;
                row_out[idx + 2] = flat_b;
                row_out[idx + 3] = if cell.aa_q == 255 {
                    flat_a_u8
                } else {
                    ((cell.aa_q as f32 * (1.0 / 255.0) * base_a) * 255.0).round() as u8
                };
                continue;
            }

            let aa = cell.aa_q as f32 * (1.0 / 255.0);
            let light = cell.light_q as f32 * (1.5 / 255.0);
            let ao = cell.ao_q as f32 * (1.0 / 255.0);
            let edge_c = cell.edge_q as f32 * (1.0 / 255.0);

            let mut r = tint_rgb[0];
            let mut g = tint_rgb[1];
            let mut b = tint_rgb[2];

            // Subtle chromatic edge shimmer when chroma_strength > 0
            if chroma > 0.005 && edge_c > 0.04 {
                let dx = cell.dx_q as f32;
                let dy = cell.dy_q as f32;
                let mag = (dx * dx + dy * dy).sqrt().max(1.0);
                let axis = ((dx * std::f32::consts::FRAC_1_SQRT_2 + dy * std::f32::consts::FRAC_1_SQRT_2) / mag).clamp(-1.0, 1.0);
                let warm = (-axis).max(0.0) * edge_c * chroma * 0.45;
                let cool = axis.max(0.0) * edge_c * chroma * 0.45;
                r = (r + warm * 0.35 + cool * 0.12).clamp(0.0, 1.0);
                g = (g + warm * 0.22 + cool * 0.26).clamp(0.0, 1.0);
                b = (b + warm * 0.12 + cool * 0.40).clamp(0.0, 1.0);
            }

            // Opposite-side inner AO shadow (darkens underside cleanly!)
            let ao_mul = (1.0 - ao * 0.78).max(0.0);
            r *= ao_mul;
            g *= ao_mul;
            b *= ao_mul;

            // Screen-blend directional Fresnel rim + specular + sheen
            r = (r + light - r * light).clamp(0.0, 1.0);
            g = (g + light - g * light).clamp(0.0, 1.0);
            b = (b + light - b * light).clamp(0.0, 1.0);

            // Crisp rim highlight & subtle inner AO lift alpha cleanly without clouding interior
            let rim_alpha = (light * 0.92 + ao * 0.40 + edge_c * 0.04).clamp(0.0, 0.96);
            let final_a = aa * (base_a + (1.0 - base_a) * rim_alpha);

            row_out[idx] = (r * 255.0).round() as u8;
            row_out[idx + 1] = (g * 255.0).round() as u8;
            row_out[idx + 2] = (b * 255.0).round() as u8;
            row_out[idx + 3] = (final_a * 255.0).round() as u8;
        }
    }

    out
}

/// Composite RGBA `fg` onto RGB `dst` at `(dst_x, dst_y)` (used for Settings preview).
pub fn blit_over(dst: &mut RgbBuf, fg: &ImageBuf, dst_x: i32, dst_y: i32) {
    for y in 0..fg.h as i32 {
        let ty = dst_y + y;
        if ty < 0 || ty >= dst.h as i32 {
            continue;
        }
        for x in 0..fg.w as i32 {
            let tx = dst_x + x;
            if tx < 0 || tx >= dst.w as i32 {
                continue;
            }
            let si = ((y as u32 * fg.w + x as u32) * 4) as usize;
            let a = fg.data[si + 3] as f32 / 255.0;
            if a <= 0.001 {
                continue;
            }
            let di = ((ty as u32 * dst.w + tx as u32) * 3) as usize;
            let inv = 1.0 - a;
            dst.data[di] = (fg.data[si] as f32 * a + dst.data[di] as f32 * inv).round() as u8;
            dst.data[di + 1] =
                (fg.data[si + 1] as f32 * a + dst.data[di + 1] as f32 * inv).round() as u8;
            dst.data[di + 2] =
                (fg.data[si + 2] as f32 * a + dst.data[di + 2] as f32 * inv).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_missing_fields_and_corruption() {
        let dir = std::env::temp_dir().join(format!("miau-shell-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let backups = || {
            fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().contains("corrupt"))
                .count()
        };

        fs::write(&path, r#"{"dark": false, "dock_icon_size": 40}"#).unwrap();
        let cfg = ShellConfig::read_or_backup(&path);
        assert!(!cfg.dark && cfg.enabled && cfg.dock_icon_size == 40);
        assert_eq!(backups(), 0);

        fs::write(&path, "{ roto").unwrap();
        assert!(ShellConfig::read_or_backup(&path).dark);
        assert_eq!(backups(), 1);

        fs::remove_dir_all(&dir).unwrap();
    }
}
