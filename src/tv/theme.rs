//! What a theme can change: not only the colors, also where things go, the shape of the cards, what there is
//! behind, the letter and the animations. A theme is a folder with a `tema.json`, and if it wants an
//! `estilo.css`, pictures and WebPs. It has no code, so installing one cannot do anything else.

use crate::theme::Rgb;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const CSS: &str = include_str!("style.css");
/// Extension of the ones that are shared: a zip.
pub const EXTENSION: &str = "miautema";
/// Bytes that one can take in the disk.
const MOST: u64 = 300 << 20;

/// The ones that come with it: name of the folder, `tema.json` and `estilo.css`.
const OWN: &[(&str, &str, &str)] = &[
    ("vapor", include_str!("themes/vapor/tema.json"), include_str!("themes/vapor/estilo.css")),
    ("cruceta", include_str!("themes/cruceta/tema.json"), include_str!("themes/cruceta/estilo.css")),
    ("canales", include_str!("themes/canales/tema.json"), include_str!("themes/canales/estilo.css")),
    ("arcade", include_str!("themes/arcade/tema.json"), include_str!("themes/arcade/estilo.css")),
];
pub const USUAL: &str = "vapor";
const GUIDE: &str = include_str!("themes/LEEME.md");
const MOTION_GUIDE: &str = include_str!("themes/ANIMACIONES.md");

/// How the games are laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewKind {
    /// Rows, one under the other, with the chosen one wide.
    #[default]
    Row,
    /// Groups from side to side, and the games of one up and down.
    Cross,
    Wall,
    /// A wheel of names beside a big picture.
    Wheel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    #[default]
    Portrait,
    Wide,
    Square,
}

impl Shape {
    /// Width for each unit of height.
    pub fn aspect(self) -> f32 {
        match self {
            Shape::Portrait => 2.0 / 3.0,
            Shape::Wide => 460.0 / 215.0,
            Shape::Square => 1.0,
        }
    }
}

/// Measures are for a screen 800 high.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Look {
    pub view: ViewKind,
    pub shape: Shape,
    /// Height of a card.
    pub size: f32,
    pub gap: f32,
    pub radius: f32,
    /// How much the chosen one grows: 0.06 is six per cent.
    pub grow: f32,
    /// Thickness of its edge, and size of the light around it.
    pub ring: f32,
    pub glow: f32,
    /// How dark the others are, from 0 to 1.
    pub dim: f32,
    /// Always say the names, and not only when there is no picture.
    pub names: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self { view: ViewKind::Row, shape: Shape::Portrait, size: 300.0, gap: 16.0, radius: 6.0, grow: 0.04, ring: 3.0, glow: 22.0, dim: 0.0, names: false }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Behind {
    /// The picture of the game.
    #[default]
    Hero,
    /// The same, very blurred.
    Blur,
    /// Only the colors.
    Plain,
    /// `file` of the theme. It can move.
    Image,
    /// Slow silk waves.
    Waves,
    /// A net that goes to the horizon.
    Grid,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Background {
    pub kind: Behind,
    pub file: String,
    /// How much of the color of the background covers it, from 0 to 1.
    pub shade: f32,
    /// Lines of an old television, from 0 to 1.
    pub scanlines: f32,
}

impl Default for Background {
    fn default() -> Self {
        Self { kind: Behind::Hero, file: String::new(), shade: 0.55, scanlines: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bar {
    #[default]
    Top,
    /// At the bottom, with a big clock in the middle.
    Bottom,
    None,
}

/// How one screen gives way to another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pages {
    #[default]
    Fade,
    /// From one side.
    Slide,
    /// From below.
    Rise,
    None,
}

/// How the cards appear when a screen opens, starting with the chosen one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cards {
    #[default]
    None,
    Fade,
    Rise,
    Zoom,
}

/// The movement that is not in a file. Times in milliseconds.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Motion {
    pub pages: Pages,
    pub pages_ms: u32,
    /// The panels at the sides.
    pub panel_ms: u32,
    pub cards: Cards,
    pub cards_ms: u32,
    /// How fast everything goes to the chosen one: 2 is double.
    pub speed: f32,
    /// How much `elegido.webp` sticks out of the card on each side, from 0 to 1 of its height.
    pub frame_out: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Self { pages: Pages::Fade, pages_ms: 190, panel_ms: 170, cards: Cards::None, cards_ms: 320, speed: 1.0, frame_out: 0.12 }
    }
}

impl Motion {
    /// A mistake in a number cannot leave it stuck.
    fn sane(mut self) -> Self {
        for ms in [&mut self.pages_ms, &mut self.panel_ms, &mut self.cards_ms] {
            *ms = (*ms).min(1500);
        }
        self.speed = self.speed.clamp(0.25, 4.0);
        self.frame_out = self.frame_out.clamp(0.0, 1.0);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Colors {
    pub ground: Rgb,
    /// The other end of the gradient of the background.
    pub ground2: Rgb,
    /// Menus and buttons.
    pub panel: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub accent: Rgb,
    /// Text over the accent.
    pub on_accent: Rgb,
    /// Edge of what is chosen.
    pub focus: Rgb,
    /// The button to play.
    pub play: Rgb,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            ground: Rgb(14, 20, 27),
            ground2: Rgb(27, 40, 56),
            panel: Rgb(35, 38, 46),
            text: Rgb(255, 255, 255),
            muted: Rgb(139, 146, 154),
            accent: Rgb(26, 159, 255),
            on_accent: Rgb(255, 255, 255),
            focus: Rgb(255, 255, 255),
            play: Rgb(89, 191, 64),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    pub author: String,
    pub about: String,
    /// Family of the letter, if the system has it. Empty is the one of the system.
    pub font: String,
    pub colors: Colors,
    pub home: Look,
    pub library: Look,
    pub background: Background,
    pub motion: Motion,
    pub bar: Bar,
    #[serde(skip)]
    pub id: String,
    #[serde(skip)]
    pub css: String,
    /// None for the ones that come with it.
    #[serde(skip)]
    pub folder: Option<PathBuf>,
}

/// `~/.config/miau-shell/tv`
pub fn folder() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("miau-shell/tv")
}

fn themes_folder() -> PathBuf {
    folder().join("temas")
}

/// The ones that come with it and the installed ones.
pub fn all() -> Vec<Theme> {
    let own = OWN.iter().filter_map(|(id, json, css)| {
        let theme: Theme = serde_json::from_str(json).ok()?;
        Some(Theme { id: id.to_string(), css: css.to_string(), motion: theme.motion.clone().sane(), ..theme })
    });
    let mut installed: Vec<Theme> = fs::read_dir(themes_folder()).into_iter().flatten().flatten().filter_map(|e| read(&e.path()).ok()).collect();
    installed.sort_by_key(|t| t.name.to_lowercase());
    own.chain(installed).collect()
}

/// The one with this id, or the usual one.
pub fn get(id: &str) -> Theme {
    let mut all = all();
    let at = all.iter().position(|t| t.id == id).unwrap_or(0);
    all.swap_remove(at)
}

/// The theme of a folder.
fn read(from: &Path) -> Result<Theme, String> {
    let json = fs::read_to_string(from.join("tema.json")).map_err(|_| "No trae un tema.json".to_string())?;
    let theme: Theme = serde_json::from_str(&json).map_err(|e| format!("Su tema.json tiene un error en la línea {}", e.line()))?;
    let css = fs::read_to_string(from.join("estilo.css")).unwrap_or_default();
    if !stays_here(&css) {
        return Err("Su estilo pide cosas de fuera del tema".into());
    }
    let id = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let name = if theme.name.trim().is_empty() { id.clone() } else { theme.name.trim().chars().take(40).collect() };
    Ok(Theme { id, name, css, folder: Some(from.to_path_buf()), motion: theme.motion.clone().sane(), ..theme })
}

/// A style can only use the pictures of its folder: with an address it could tell somebody that it is used.
fn stays_here(css: &str) -> bool {
    let css = css.to_lowercase();
    // A name written with codes would hide what it says
    !css.contains('\\') && !css.contains("@import") && css.split("url(").skip(1).all(|u| {
        let to = u.split(')').next().unwrap_or_default().trim_matches([' ', '"', '\'', '\n', '\t']);
        !to.contains(':') && !to.starts_with('/') && !to.contains("..")
    })
}

/// Installs the ones there are in a file or in a folder. Says the id it has now.
pub fn install(from: &Path) -> Result<Theme, String> {
    let to = themes_folder();
    fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    // Beside them, to only have to change its name in the end
    let work = to.join(format!(".nuevo-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let done = unpack(from, &work).and_then(|inside| {
        let theme = read(&inside)?;
        let base = slug(&theme.name);
        let id = if OWN.iter().any(|o| o.0 == base) { format!("{base}-2") } else { base };
        let place = to.join(&id);
        // The same one again is an update
        if place.exists() {
            fs::remove_dir_all(&place).map_err(|e| e.to_string())?;
        }
        fs::rename(&inside, &place).map_err(|e| e.to_string())?;
        read(&place)
    });
    let _ = fs::remove_dir_all(&work);
    done
}

/// Leaves it in `work`, and says in which folder the `tema.json` is.
fn unpack(from: &Path, work: &Path) -> Result<PathBuf, String> {
    let bad = || "No es un tema, o el archivo está dañado".to_string();
    if from.is_dir() {
        if folder_size(from) > MOST {
            return Err("El tema es demasiado grande".into());
        }
        copy(from, work).map_err(|e| e.to_string())?;
    } else {
        let list = Command::new("bsdtar").arg("-tvf").arg(from).stdin(Stdio::null()).output().map_err(|_| "Falta el programa bsdtar (libarchive)".to_string())?;
        if !list.status.success() {
            return Err(bad());
        }
        let size: u64 = String::from_utf8_lossy(&list.stdout).lines().filter_map(|l| l.split_whitespace().nth(4)?.parse::<u64>().ok()).sum();
        if size > MOST {
            return Err("El tema es demasiado grande".into());
        }
        fs::create_dir_all(work).map_err(|e| e.to_string())?;
        // By itself it refuses to write outside of the folder
        let out = Command::new("bsdtar").args(["--no-same-owner", "--no-same-permissions", "-xf"]).arg(from).arg("-C").arg(work).stdin(Stdio::null()).stderr(Stdio::null()).status();
        if !out.is_ok_and(|s| s.success()) {
            return Err(bad());
        }
    }
    only_files(work);
    let inside = std::iter::once(work.to_path_buf()).chain(fs::read_dir(work).into_iter().flatten().flatten().map(|e| e.path()));
    inside.into_iter().find(|d| d.join("tema.json").is_file()).ok_or_else(bad)
}

/// Links could lead to other places.
fn only_files(folder: &Path) {
    for e in fs::read_dir(folder).into_iter().flatten().flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() => only_files(&e.path()),
            Ok(t) if t.is_file() => {}
            _ => {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

fn folder_size(folder: &Path) -> u64 {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => folder_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten() {
        let kind = e.file_type()?;
        if kind.is_dir() {
            copy(&e.path(), &to.join(e.file_name()))?;
        } else if kind.is_file() {
            fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

fn slug(name: &str) -> String {
    let plain = name.to_lowercase().replace(['á', 'à', 'ä'], "a").replace(['é', 'è'], "e").replace(['í', 'ì'], "i").replace(['ó', 'ò', 'ö'], "o").replace(['ú', 'ù', 'ü'], "u").replace('ñ', "n");
    let words: Vec<&str> = plain.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.is_empty() { "tema".into() } else { words.join("-").chars().take(40).collect() }
}

/// A copy of `theme` for the user to change, with the instructions. Says in which folder.
pub fn duplicate(theme: &Theme) -> Result<PathBuf, String> {
    let to = (1..).map(|n| themes_folder().join(if n == 1 { "mi-tema".into() } else { format!("mi-tema-{n}") })).find(|p| !p.exists()).ok_or("")?;
    let text = |e: std::io::Error| e.to_string();
    match (&theme.folder, OWN.iter().find(|o| o.0 == theme.id)) {
        (Some(folder), _) => copy(folder, &to).map_err(text)?,
        (None, Some((_, json, css))) => {
            fs::create_dir_all(&to).map_err(text)?;
            fs::write(to.join("tema.json"), json).map_err(text)?;
            fs::write(to.join("estilo.css"), css).map_err(text)?;
        }
        _ => return Err("Ese tema ya no está".into()),
    }
    let file = to.join("tema.json");
    if let Some(mut json) = fs::read(&file).ok().and_then(|d| serde_json::from_slice::<serde_json::Value>(&d).ok()) {
        json["name"] = format!("Mi {}", theme.name).into();
        let _ = fs::write(&file, serde_json::to_string_pretty(&json).unwrap_or_default());
    }
    fs::write(to.join("LEEME.md"), GUIDE).map_err(text)?;
    fs::write(to.join("ANIMACIONES.md"), MOTION_GUIDE).map_err(text)?;
    Ok(to)
}

/// Only the installed ones.
pub fn remove(theme: &Theme) -> Result<(), String> {
    match &theme.folder {
        Some(f) if f.parent() == Some(&themes_folder()) => fs::remove_dir_all(f).map_err(|e| e.to_string()),
        _ => Err("Este viene con miau-shell".into()),
    }
}

/// Themes that have just been downloaded and are not installed yet.
pub fn downloaded() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = [dirs::download_dir(), dirs::desktop_dir()]
        .into_iter()
        .flatten()
        .flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)))
        .collect();
    found.sort();
    found
}

impl Theme {
    /// One of its files. The ones that come with the program have none.
    pub fn file(&self, name: &str) -> Option<PathBuf> {
        let path = Path::new(name);
        let inside = !name.is_empty() && path.components().all(|c| matches!(c, std::path::Component::Normal(_)));
        self.folder.as_ref().filter(|_| inside).map(|f| f.join(path)).filter(|p| p.is_file())
    }

    /// An animation: the one of the user, for any theme, or the one of this one.
    pub fn clip(&self, name: &str) -> Option<PathBuf> {
        Some(folder().join(name)).filter(|f| f.is_file()).or_else(|| self.file(name))
    }

    /// The colors as variables, ours, and what the theme says.
    pub fn style(&self, unit: f32) -> String {
        let c = &self.colors;
        let mut out = format!("window.tv {{ --u: {unit:.4}px;");
        for (name, color) in [
            ("ground", c.ground), ("ground2", c.ground2), ("panel", c.panel), ("text", c.text), ("muted", c.muted),
            ("accent", c.accent), ("on-accent", c.on_accent), ("focus", c.focus), ("play", c.play),
        ] {
            out += &format!(" --{name}: {};", color.hex());
        }
        let family = self.font.replace(['"', '\\', '\n', ';', '}'], "");
        if !family.is_empty() {
            out += &format!(" font-family: \"{family}\", sans-serif;");
        }
        out + " }\n" + CSS + &self.css
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ones_that_come_with_it() {
        for (id, json, css) in OWN {
            let t: Theme = serde_json::from_str(json).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(!t.name.is_empty() && !t.about.is_empty() && stays_here(css), "{id}");
        }
        // Different in more than the color
        let views: Vec<_> = OWN.iter().map(|o| serde_json::from_str::<Theme>(o.1).unwrap().home.view).collect();
        assert!((0..4).all(|n| !views[n + 1..].contains(&views[n])));
        assert_eq!(OWN[0].0, USUAL);
    }

    #[test]
    fn a_theme_with_little_in_it() {
        let t: Theme = serde_json::from_str(r##"{"name":"Poco","colors":{"accent":"#FF0000"},"home":{"view":"wheel"}}"##).unwrap();
        assert_eq!((t.colors.accent, t.colors.text, t.home.view, t.library.view), (Rgb(255, 0, 0), Rgb::WHITE, ViewKind::Wheel, ViewKind::Row));
        assert!(t.style(1.0).contains("--accent: #FF0000;"));
    }

    #[test]
    fn movement_with_mistakes() {
        let t: Theme = serde_json::from_str(r#"{"motion":{"pages":"slide","cards":"zoom","cards_ms":90000,"speed":0}}"#).unwrap();
        let m = t.motion.sane();
        assert_eq!((m.pages, m.pages_ms, m.cards, m.cards_ms, m.speed), (Pages::Slide, 190, Cards::Zoom, 1500, 0.25));
    }

    #[test]
    fn styles_do_not_call_anybody() {
        assert!(stays_here("window { background: url(\"fondo.png\"); }"));
        for bad in ["a { background: url(https://x.com/a.png) }", "@import \"b.css\";", "a { background: url('/etc/x') }", "a { background: u\\72l(http://x) }", "a { background: URL( ../../x.png ) }"] {
            assert!(!stays_here(bad), "{bad}");
        }
    }

    #[test]
    fn names_of_folders() {
        assert_eq!(slug("  Año Nuevo: ¡Neón! "), "ano-nuevo-neon");
        assert_eq!(slug("../.."), "tema");
        let t = Theme { folder: Some("/tmp".into()), ..Default::default() };
        assert!(t.file("../etc/passwd").is_none() && t.file("/etc/passwd").is_none() && t.file("").is_none());
    }
}
