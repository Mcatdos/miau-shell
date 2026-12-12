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
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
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

/// Precomputed per-pixel optical displacement & specular map for a rounded panel.
/// Exact port of `DispMap.build` in MiauLauncher's `LiquidGlass.kt`.
pub struct DispMap {
    pub cells: Vec<DispCell>,
}

impl DispMap {
    pub fn cache_key(w: u32, h: u32, radius: f32, t: &LgType) -> String {
        format!(
            "{w}|{h}|{}|{:.2}|{:.3}|{:.3}|{:.2}|{:.3}",
            radius.round() as i32,
            t.bevel,
            t.profile,
            t.thickness,
            t.rim,
            t.ior
        )
    }

    pub fn build(w: u32, h: u32, radius: f32, t: &LgType) -> Self {
        let w = w.max(2);
        let h = h.max(2);
        let min_dim = (w.min(h) as f32) * 0.5;
        let bevel = t.bevel.min(min_dim).max(1.0);
        let rim_w = t.rim.max(0.15);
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

/// Tightly bounded cache of precomputed displacement maps (max 4 entries -> < 3 MB RAM!).
#[derive(Default)]
pub struct DispMapCache {
    maps: HashMap<String, DispMap>,
}

impl DispMapCache {
    pub fn get_or_build(&mut self, w: u32, h: u32, radius: f32, t: &LgType) -> &DispMap {
        let r = if radius < 0.0 {
            (h as f32) * 0.5
        } else {
            radius.clamp(0.0, (w.min(h) as f32) * 0.5)
        };
        let key = DispMap::cache_key(w, h, r, t);
        if self.maps.len() >= 4 && !self.maps.contains_key(&key) {
            self.maps.clear();
            self.maps.shrink_to_fit();
        }
        self.maps
            .entry(key)
            .or_insert_with(|| DispMap::build(w, h, r, t))
    }

    pub fn clear(&mut self) {
        self.maps.clear();
        self.maps.shrink_to_fit();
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
        let mut scaled_t = t.clone();
        scaled_t.bevel *= sc;
        scaled_t.rim *= sc;
        let scaled_r = if radius < 0.0 { -1.0 } else { radius * sc };
        let map = cache.get_or_build(rw, rh, scaled_r, &scaled_t);
        let u_disp = t.refraction / 2.5;
        let u_chroma = t.chroma;
        let u_frost = t.frost;
        let u_rim_clear = t.rim_clear;
        let u_specular = t.specular;
        let u_shade = t.shade;
        let u_saturation = t.saturation;
        let u_tint_rgb = [veil_rgba[0], veil_rgba[1], veil_rgba[2]];
        let u_tint_a = (veil_rgba[3] * t.tint).clamp(0.0, 1.0);

        let live_window_mode = interior_a < 0.985;

        // Fresnel base reflectivity from Index of Refraction (1.0 = air, 1.5 = glass, 2.4 = diamond)
        let ior_ratio = ((t.ior - 1.0) / (t.ior + 1.0)).clamp(0.0, 0.95);
        let f0 = (ior_ratio * ior_ratio).clamp(0.0, 0.9);
        // Normalized refraction lens power (-1.0 concave .. +1.0 convex)
        let ref_power = (t.refraction / 120.0).clamp(-1.2, 1.8);
        let thick_boost = (t.thickness / 2.2).clamp(0.15, 2.2);

        for y in 0..rh {
            let sy = panel_y + (y as f32 + 0.5) * inv_sc;
            let row = (y * rw) as usize;
            for x in 0..rw {
                let cell = map.cells[row + x as usize];
                if cell.aa_q == 0 {
                    continue;
                }
                let aa = cell.aa_q as f32 * (1.0 / 255.0);
                let dx = cell.dx_q as f32 * (1.0 / 2048.0);
                let dy = cell.dy_q as f32 * (1.0 / 2048.0);
                let spec_map = cell.spec_q as f32 * (1.0 / 255.0);
                let e = ((dx * dx + dy * dy).sqrt() * 1.2).clamp(0.0, 1.0);
                let spec = (spec_map * u_specular).clamp(0.0, 1.0);

                if live_window_mode {
                    // TRUE LIVE-WINDOW LIQUID GLASS over KWin's real-time GPU-blurred windows!
                    // NEVER paints wallpaper pixels over real windows: 100% of what is behind
                    // shines through KWin's GPU blur, while ALL 13 sliders physically transform
                    // the optical lens bevel, caustic curvature, IOR Fresnel sparkle, prismatic
                    // RGB dispersion, frost density, shade, saturation, tint, and light rim!
                    let frost_veil = (0.18 + u_frost * 0.72) * (1.0 - e * u_rim_clear * 0.65);

                    // Directional optical caustic from lens curvature (refraction + thickness + normal)
                    let dir_light = (-(dx * 0.72 + dy * 0.72) * ref_power * thick_boost).clamp(-1.0, 1.0);
                    let caustic_bright = dir_light.max(0.0);
                    let caustic_dark = (-dir_light).max(0.0);

                    // Fresnel crystal reflection scaled by IOR (air -> glass -> diamond)
                    let fresnel = (f0 + (1.0 - f0) * e.powf(2.2)) * (0.45 + 0.85 * thick_boost.min(1.5));

                    // Base glass veil color (dark or light theme)
                    let base_luma = if u_tint_rgb[0] > 0.5 { 0.94 } else { 0.14 };
                    let mut col = mix3([base_luma; 3], u_tint_rgb, (0.35 + u_tint_a * 0.65).clamp(0.0, 1.0));

                    // Prismatic RGB chromatic aberration along the curved refractive bevel!
                    let prism_amp = (u_chroma * e * (0.65 + ref_power.abs() * 0.55) * 1.45).clamp(-0.95, 0.95);
                    let prism_r = (0.55 + prism_amp * (0.75 + dx * 0.8)).clamp(0.0, 1.0);
                    let prism_g = (0.62 + prism_amp.abs() * 0.28 + dy * prism_amp * 0.35).clamp(0.0, 1.0);
                    let prism_b = (0.55 - prism_amp * (0.75 + dx * 0.8)).clamp(0.0, 1.0);
                    let prism_col = [prism_r, prism_g, prism_b];

                    // Blend prismatic lens refraction + Fresnel reflection onto the curved bevel
                    let lens_mix = (e * (0.32 + fresnel * 0.75)).clamp(0.0, 0.92);
                    col = mix3(col, prism_col, lens_mix);

                    // Optical caustic bright band (convex gathers light on top-left rim; concave inverts)
                    let c_lift = caustic_bright * e * (0.35 + fresnel * 0.65);
                    col = [
                        (col[0] + c_lift).clamp(0.0, 1.0),
                        (col[1] + c_lift).clamp(0.0, 1.0),
                        (col[2] + c_lift).clamp(0.0, 1.0),
                    ];

                    // Saturation slider boosts/mutes prismatic rainbow & glass tint
                    let luma = 0.2126 * col[0] + 0.7152 * col[1] + 0.0722 * col[2];
                    col = [
                        (luma + (col[0] - luma) * u_saturation).clamp(0.0, 1.0),
                        (luma + (col[1] - luma) * u_saturation).clamp(0.0, 1.0),
                        (luma + (col[2] - luma) * u_saturation).clamp(0.0, 1.0),
                    ];

                    // Inner edge shade + dark caustic lip
                    let shade_mul = (1.0 - (u_shade * 0.48 + caustic_dark * 0.32) * e).clamp(0.25, 1.45);
                    col = [
                        (col[0] * shade_mul).clamp(0.0, 1.0),
                        (col[1] * shade_mul).clamp(0.0, 1.0),
                        (col[2] * shade_mul).clamp(0.0, 1.0),
                    ];

                    // Crisp Liquid Glass light thread / specular highlight
                    col = [
                        (col[0] + spec - col[0] * spec).clamp(0.0, 1.0),
                        (col[1] + spec - col[1] * spec).clamp(0.0, 1.0),
                        (col[2] + spec - col[2] * spec).clamp(0.0, 1.0),
                    ];

                    // Interior stays crystal-translucent so real windows behind shine through KWin blur,
                    // while the curved refractive bevel & light thread have crisp physical presence!
                    let center_a = (interior_a * (0.38 + frost_veil * 0.72 + u_tint_a * 0.35)).clamp(0.06, 0.82);
                    let edge_a = (e * (0.28 + fresnel * 0.55 + caustic_bright * 0.25) + spec * 0.88).clamp(0.0, 0.96);
                    let final_a = aa * (center_a + (1.0 - center_a) * edge_a);

                    let idx = (row + x as usize) * 4;
                    out.data[idx] = (col[0] * 255.0).round() as u8;
                    out.data[idx + 1] = (col[1] * 255.0).round() as u8;
                    out.data[idx + 2] = (col[2] * 255.0).round() as u8;
                    out.data[idx + 3] = (final_a * 255.0).round() as u8;
                    continue;
                }

                // Wallpaper-sampling mode (used for Settings Preview, Desktop Widgets, or when live blur is OFF)
                let sx = panel_x + (x as f32 + 0.5) * inv_sc;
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

                let idx = (row + x as usize) * 4;
                let edge_boost = (e * 0.95 + spec).clamp(0.0, 1.0);
                let final_a = aa * (interior_a + (1.0 - interior_a) * edge_boost);
                out.data[idx] = (col[0] * 255.0).round() as u8;
                out.data[idx + 1] = (col[1] * 255.0).round() as u8;
                out.data[idx + 2] = (col[2] * 255.0).round() as u8;
                out.data[idx + 3] = (final_a * 255.0).round() as u8;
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
