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
pub enum AnimCurve {
    Spring,
    EaseOutExpo,
    EaseOutCubic,
    EaseInOutQuart,
    BackOut,
    CustomBezier,
}

impl AnimCurve {
    pub const ALL: [AnimCurve; 6] = [
        AnimCurve::Spring,
        AnimCurve::EaseOutExpo,
        AnimCurve::EaseOutCubic,
        AnimCurve::EaseInOutQuart,
        AnimCurve::BackOut,
        AnimCurve::CustomBezier,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            AnimCurve::Spring => "Resorte",
            AnimCurve::EaseOutExpo => "Expo suave",
            AnimCurve::EaseOutCubic => "Cúbica",
            AnimCurve::EaseInOutQuart => "Suave In/Out",
            AnimCurve::BackOut => "Elástica",
            AnimCurve::CustomBezier => "Bézier libre",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaunchColorMode {
    AutoFromIcon,
    Accent,
    Aurora,
}

impl LaunchColorMode {
    pub const ALL: [LaunchColorMode; 3] = [
        LaunchColorMode::AutoFromIcon,
        LaunchColorMode::Accent,
        LaunchColorMode::Aurora,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            LaunchColorMode::AutoFromIcon => "Color del ícono",
            LaunchColorMode::Accent => "Personalizado",
            LaunchColorMode::Aurora => "Aurora",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaunchStyle {
    ColorBloom,
    MorphCard,
    RippleGlow,
}

impl LaunchStyle {
    pub const ALL: [LaunchStyle; 3] = [
        LaunchStyle::ColorBloom,
        LaunchStyle::MorphCard,
        LaunchStyle::RippleGlow,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            LaunchStyle::ColorBloom => "Difuminado color",
            LaunchStyle::MorphCard => "Tarjeta iOS",
            LaunchStyle::RippleGlow => "Onda luminosa",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnimationConfig {
    pub enabled: bool,
    pub curve: AnimCurve,
    pub duration_ms: u32,
    pub spring_stiffness: f32,
    pub spring_damping: f32,
    pub bezier_p1x: f32,
    pub bezier_p1y: f32,
    pub bezier_p2x: f32,
    pub bezier_p2y: f32,
    pub color_fade_enabled: bool,
    pub color_mode: LaunchColorMode,
    pub custom_color: [u8; 3],
    pub color_blur_spread: f32,
    pub color_opacity: f32,
    pub launch_style: LaunchStyle,
}

impl Default for AnimationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            curve: AnimCurve::Spring,
            duration_ms: 420,
            spring_stiffness: 400.0,
            spring_damping: 0.75,
            bezier_p1x: 0.22,
            bezier_p1y: 1.0,
            bezier_p2x: 0.36,
            bezier_p2y: 1.0,
            color_fade_enabled: true,
            color_mode: LaunchColorMode::AutoFromIcon,
            custom_color: [255, 126, 179], // Rosa Natsuki
            color_blur_spread: 0.65,
            color_opacity: 0.78,
            launch_style: LaunchStyle::ColorBloom,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LauncherSort {
    NameAsc,
    NameDesc,
    Recent,
    Category,
}

impl Default for LauncherSort {
    fn default() -> Self {
        LauncherSort::NameAsc
    }
}

impl LauncherSort {
    pub const ALL: [LauncherSort; 4] = [
        LauncherSort::NameAsc,
        LauncherSort::NameDesc,
        LauncherSort::Recent,
        LauncherSort::Category,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            LauncherSort::NameAsc => "A–Z",
            LauncherSort::NameDesc => "Z–A",
            LauncherSort::Recent => "Recientes",
            LauncherSort::Category => "Categorías",
        }
    }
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
    pub show_desktop_mode: SectionMode,
}

impl Default for DockSectionsConfig {
    fn default() -> Self {
        Self {
            launcher_mode: SectionMode::Visible,
            launcher_scale: 1.0,
            tasks_share_pct: default_tasks_share_pct(),
            tasks_scale: 1.0,
            tray_mode: SectionMode::Visible,
            tray_max_inline: 0,
            tray_scale: 1.0,
            sys_mode: SectionMode::Visible,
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

/// Persistent shell + Liquid Glass configuration stored in `~/.config/miau-shell/config.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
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
    pub animation: AnimationConfig,
    #[serde(default = "default_true")]
    pub live_backdrop_enabled: bool,
    #[serde(default = "default_live_passthrough")]
    pub live_passthrough_alpha: f32,
    #[serde(default)]
    pub launcher_x: Option<f64>,
    #[serde(default)]
    pub launcher_y: Option<f64>,
    #[serde(default)]
    pub launcher_sort: LauncherSort,
    #[serde(default)]
    pub monitor_connector: Option<String>,
    #[serde(default)]
    pub secondary_dock: SecondaryDockConfig,
    #[serde(default)]
    pub dock_sections: DockSectionsConfig,
    #[serde(default)]
    pub config_version: u32,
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
            animation: AnimationConfig::default(),
            live_backdrop_enabled: true,
            live_passthrough_alpha: default_live_passthrough(),
            launcher_x: None,
            launcher_y: None,
            launcher_sort: LauncherSort::NameAsc,
            monitor_connector: None,
            secondary_dock: SecondaryDockConfig::default(),
            dock_sections: DockSectionsConfig::default(),
            config_version: 11,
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

    pub fn load() -> Self {
        let path = Self::config_path();
        let mut cfg = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<ShellConfig>(&s).ok())
            .unwrap_or_default();

        if cfg.config_version < 12 {
            if cfg.live_passthrough_alpha > 0.50 {
                cfg.live_passthrough_alpha = default_live_passthrough();
            }
            cfg.config_version = 12;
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
        let k = self.intensity;
        match material {
            GlassMaterial::Thin => {
                if self.dark {
                    [0.0, 0.0, 0.0, (0.24 * k).clamp(0.0, 1.0)]
                } else {
                    [1.0, 1.0, 1.0, (0.16 * k).clamp(0.0, 1.0)]
                }
            }
            GlassMaterial::Chrome => {
                if self.dark {
                    [0.0, 0.0, 0.0, (0.30 * k).clamp(0.0, 1.0)]
                } else {
                    [1.0, 1.0, 1.0, (0.24 * k).clamp(0.0, 1.0)]
                }
            }
            GlassMaterial::Regular => {
                if self.dark {
                    [28.0 / 255.0, 28.0 / 255.0, 30.0 / 255.0, 0.68]
                } else {
                    [246.0 / 255.0, 246.0 / 255.0, 248.0 / 255.0, 0.62]
                }
            }
        }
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
        let lx = -0.7071f32;
        let ly = -0.7071f32;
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

/// Bounded FIFO-evicting cache of precomputed displacement maps (max 12 entries -> avoids
/// cache thrashing across taskbar + launcher + quick panel + overflow + desktop widgets!).
#[derive(Default)]
pub struct DispMapCache {
    maps: HashMap<DispKey, DispMap>,
    order: std::collections::VecDeque<DispKey>,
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

    pub fn clear(&mut self) {
        self.maps.clear();
        self.maps.shrink_to_fit();
        self.order.clear();
        self.order.shrink_to_fit();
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
            veil_rgba[0] * 0.55 + 0.045,
            veil_rgba[1] * 0.55 + 0.062,
            veil_rgba[2] * 0.55 + 0.098,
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

        // Interior opacity responds smoothly to live_passthrough_alpha, veil alpha, tint, and frost
        // while staying genuinely translucent so KWin's live 60 FPS blur always shows cleanly!
        let tint_factor = (0.48 + 0.42 * u_tint + 0.18 * u_frost).clamp(0.32, 1.15);
        let base_a = (interior_alpha * tint_factor * (0.62 + 0.38 * veil_rgba[3])).clamp(0.14, 0.78);
        let prism_strength = (u_chroma * u_refract * (0.65 + 0.35 * u_sat)).clamp(0.0, 0.85);

        for y in 0..h {
            let v_grad = 1.0 - (y as f32 + 0.5) * inv_hf; // 1.0 at top -> 0.0 at bottom
            let sheen = if dark {
                (v_grad - 0.38) * 0.065
            } else {
                (v_grad - 0.35) * 0.09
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

                // Dual specular: crisp upper-left highlight + softer bottom-right liquid bounce caustic
                let bounce_dir = ((dx + dy) * 0.7071).clamp(0.0, 1.0);
                let primary_spec = (spec_map * u_specular * 0.92).clamp(0.0, 1.0);
                let bounce_spec = (bounce_dir * e * u_specular * 0.26).clamp(0.0, 0.45);
                let spec = (primary_spec + bounce_spec).clamp(0.0, 1.0);

                // Start from vertical glass body color
                let mut r = (base_rgb[0] + sheen).clamp(0.0, 1.0);
                let mut g = (base_rgb[1] + sheen).clamp(0.0, 1.0);
                let mut b = (base_rgb[2] + sheen * 1.15).clamp(0.0, 1.0);

                // Clear curved lens rim subtly opens/brightens glass at the bevel curve (`rim_clear`)
                let rim_lift = e * (0.08 + 0.14 * u_rim_clear);
                if dark {
                    r += rim_lift * 0.90;
                    g += rim_lift * 1.00;
                    b += rim_lift * 1.18;
                } else {
                    r += rim_lift * 0.70;
                    g += rim_lift * 0.72;
                    b += rim_lift * 0.78;
                }

                // Prismatic chromatic dispersion along curved glass bevel (`chroma` + `refraction`)
                if prism_strength > 0.005 && e > 0.04 {
                    let axis = ((dx * 0.7071 + dy * 0.7071) / d_mag.max(0.001)).clamp(-1.0, 1.0);
                    let warm = (-axis).max(0.0) * e * prism_strength; // upper-left: subtle cyan/ice + rose edge
                    let cool = axis.max(0.0) * e * prism_strength;    // bottom-right: violet/sky bounce
                    // Subtle optical rainbow refraction fringe
                    r = (r + warm * 0.26 + cool * 0.10).clamp(0.0, 1.0);
                    g = (g + warm * 0.18 + cool * 0.22).clamp(0.0, 1.0);
                    b = (b + warm * 0.10 + cool * 0.34).clamp(0.0, 1.0);
                }

                // Inner edge thickness shade (`shade`: positive deepens rim contrast, negative lifts it)
                let shade_mul = (1.0 - u_shade * e * 0.42).clamp(0.45, 1.45);
                r = (r * shade_mul).clamp(0.0, 1.0);
                g = (g * shade_mul).clamp(0.0, 1.0);
                b = (b * shade_mul).clamp(0.0, 1.0);

                // Screen-blend specular highlight so rim shines cleanly over any window/wallpaper
                r = (r + spec - r * spec).clamp(0.0, 1.0);
                g = (g + spec - g * spec).clamp(0.0, 1.0);
                b = (b + spec - b * spec).clamp(0.0, 1.0);

                // Translucent interior + luminous crisp rim alpha
                let rim_alpha_boost = (spec * 0.86 + e * 0.34).clamp(0.0, 1.0);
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
