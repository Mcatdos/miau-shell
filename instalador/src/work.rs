//! Everything that is done to the computer, one step after another. It runs in its own thread and tells how it
//! goes; whoever listens decides how it is seen.

use crate::system::{self, has, runs, said, systemctl};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

const LATEST: &str = "https://github.com/Mcatdos/miau-shell/releases/latest";
const PACKAGE: &str = "miau-shell-linux-x86_64.tar.gz";
/// Without these it does not open.
const NEEDS: [&str; 3] = ["gtk4", "gtk4-layer-shell", "curl"];
/// To build the effect for this very KWin.
const TO_BUILD: [&str; 6] = ["gcc", "python", "qt6-base", "qt6-tools", "libepoxy", "kwin"];
/// What records, reads text and codes, and knows more formats.
const TOOLS: [&str; 7] = ["gpu-screen-recorder", "tesseract", "tesseract-data-spa", "zbar", "imagemagick", "ffmpeg", "pacman-contrib"];

/// What it takes the place of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub desktop: bool,
    pub glass: bool,
    pub photos: bool,
    pub alt_tab: bool,
    pub menus: bool,
    pub tools: bool,
}

impl Plan {
    /// The menus are left out: they disappear from every window, and not everybody wants that.
    pub fn everything() -> Self {
        Self { desktop: true, glass: true, photos: true, alt_tab: true, menus: false, tools: true }
    }

    pub fn nothing() -> Self {
        Self { desktop: false, glass: false, photos: false, alt_tab: false, menus: false, tools: false }
    }

    /// As the shell understands it.
    fn words(&self) -> String {
        let all = [(self.photos, "fotos"), (self.alt_tab, "alt-tab"), (self.menus, "menus")];
        all.iter().filter(|(on, _)| *on).map(|(_, w)| *w).collect::<Vec<_>>().join(",")
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Job {
    Install(Plan),
    /// The new version, with everything else as it is.
    Update,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Look,
    Download,
    Needs,
    Put,
    Glass,
    Desktop,
    GiveBack,
    Delete,
}

impl Step {
    pub fn name(self) -> &'static str {
        match self {
            Self::Look => "Revisar el equipo",
            Self::Download => "Descargar miau-shell",
            Self::Needs => "Instalar lo que necesita",
            Self::Put => "Ponerla en su lugar",
            Self::Glass => "Preparar el cristal para tu KWin",
            Self::Desktop => "Dejarla como tu escritorio",
            Self::GiveBack => "Devolver lo de KDE",
            Self::Delete => "Borrar miau-shell",
        }
    }
}

impl Job {
    pub fn steps(self) -> Vec<Step> {
        use Step::*;
        match self {
            Self::Install(p) => {
                let last = if p.desktop { &[Desktop][..] } else { &[] };
                let glass = if p.glass { &[Glass][..] } else { &[] };
                [&[Look, Download, Needs, Put], glass, last].concat()
            }
            Self::Update => vec![Look, Download, Needs, Put, Glass],
            Self::Remove => vec![Look, GiveBack, Delete],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// The last version that there is. `None`: there is no way to ask.
    Latest(Option<String>),
    Begin(Step),
    /// Below the name of the step.
    Detail(String),
    /// From 0 to 1.
    Progress(f32),
    /// Something that was not possible, but the rest goes on.
    Warning(String),
    Done,
    Failed(String),
}

type Tell<'a> = &'a dyn Fn(News);

/// The version of the last release: its page is the one of its label.
pub fn latest() -> Option<String> {
    let args = ["--silent", "--head", "--max-time", "15", "--proto", "=https", "--output", "/dev/null", "--write-out", "%{redirect_url}", LATEST];
    let page = said("curl", &args)?;
    page.rsplit_once("/tag/v").map(|(_, v)| v.to_string()).filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
}

pub fn run(job: Job, tell: Tell) {
    let done = match job {
        Job::Install(plan) => install(Some(plan), tell),
        Job::Update => install(None, tell),
        Job::Remove => remove(tell),
    };
    tell(match done {
        Ok(()) => News::Done,
        Err(why) => News::Failed(why),
    });
}

fn look(tell: Tell) -> Result<(), String> {
    tell(News::Begin(Step::Look));
    if rustix::process::geteuid().is_root() {
        return Err("Ábrelo con tu usuario, no como administrador: miau-shell se instala en tu carpeta.".into());
    }
    if cfg!(not(target_arch = "x86_64")) || said("uname", &["-m"]).as_deref() != Some("x86_64") {
        return Err("Solo hay versión para equipos de 64 bits (x86_64).".into());
    }
    if !has("systemctl") {
        return Err("Este sistema no usa systemd, y miau-shell lo necesita para abrir con tu sesión.".into());
    }
    Ok(())
}

// ------------------------------------------------------------------- install

/// Without a plan, what is there is only brought up to date.
fn install(plan: Option<Plan>, tell: Tell) -> Result<(), String> {
    look(tell)?;
    if !has("pacman") {
        return Err("Está hecha para Arch, CachyOS y los que se basan en ellos: aquí no hay pacman.".into());
    }
    if !has("kwin_wayland") {
        return Err("Necesita KDE Plasma con Wayland: aquí no está KWin.".into());
    }
    let place = system::place();
    let glass = plan.map_or_else(|| system::has_effect("miau_liquid_glass"), |p| p.glass);

    tell(News::Begin(Step::Download));
    let new = place.join(".miau-nueva");
    let _ = fs::remove_dir_all(&new);
    fs::create_dir_all(&new).map_err(|e| format!("No puedo escribir en {}: {e}", place.display()))?;
    let done = download(&new, tell).and_then(|()| finish(plan, glass, &place, &new, tell));
    let _ = fs::remove_dir_all(&new);
    done
}

fn finish(plan: Option<Plan>, glass: bool, place: &Path, new: &Path, tell: Tell) -> Result<(), String> {
    tell(News::Begin(Step::Needs));
    let mut root = Root::default();
    let needs = missing(&NEEDS);
    let mut extras = if glass { missing(&TO_BUILD) } else { Vec::new() };
    if plan.is_some_and(|p| p.tools) {
        extras.extend(missing(&TOOLS).into_iter().filter(|p| runs("pacman", &["-Si", p])));
    }
    if !extras.is_empty() && !missing(&["jack"]).is_empty() {
        // ffmpeg asks for one of two: this is the one that lives with the sound of Plasma
        extras.push("pipewire-jack".into());
    }
    if !needs.is_empty() {
        root.packages(&needs, tell).map_err(|why| format!("Sin {} no puede abrir. {why}", needs.join(" y ")))?;
    }
    if !extras.is_empty() {
        if let Err(why) = root.packages(&extras, tell) {
            tell(News::Warning(format!("No se instaló {}. {why}", extras.join(", "))));
        }
    }

    tell(News::Begin(Step::Put));
    let Some(version) = system::version_of(&new.join("miau-shell")) else {
        return Err("La versión nueva no arranca en este equipo, y no cambié nada. Actualiza el sistema (sudo pacman -Syu) e inténtalo otra vez.".into());
    };
    tell(News::Detail(format!("miau-shell {version} en {}", tilde(place))));
    let (program, code) = put(place, new).map_err(|e| format!("No pude copiarla a {}: {e}", place.display()))?;

    if glass {
        tell(News::Begin(Step::Glass));
        if let Err(why) = put_glass(&code, new, &mut root, tell) {
            tell(News::Warning(format!("El cristal con refracción no quedó: {why} Se puede intentar después en Ajustes, en la parte de Cristal.")));
        }
    }
    drop(root);

    let running = systemctl(&["--quiet", "is-active", system::SERVICE]);
    let Some(plan) = plan else {
        if running && !systemctl(&["restart", system::SERVICE]) {
            return Err("La versión nueva está puesta, pero no pude reiniciar miau-shell. Cierra sesión y vuelve a entrar.".into());
        }
        return Ok(());
    };
    if plan.desktop {
        tell(News::Begin(Step::Desktop));
    }
    if running {
        // It would write its configuration over the new one
        systemctl(&["stop", system::SERVICE]);
    }
    let program = program.to_string_lossy().into_owned();
    if !runs(&program, &["--preparar", &plan.words()]) {
        tell(News::Warning("No pude guardar algunas de tus elecciones: se cambian en Ajustes.".into()));
    }
    if plan.desktop {
        order(&program, "--sustituir-plasma")?;
    } else if running {
        systemctl(&["start", system::SERVICE]);
    }
    Ok(())
}

/// Something that only the shell knows how to do.
fn order(program: &str, word: &str) -> Result<(), String> {
    let out = Command::new(program).arg(word).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let why = String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("miau-shell no respondió").to_string();
    if out.status.success() { Ok(()) } else { Err(why) }
}

fn download(new: &Path, tell: Tell) -> Result<(), String> {
    if let Some(here) = std::env::var_os("MIAU_PAQUETE") {
        // One that is already here, to try it before it is published
        return unpack(Path::new(&here), new);
    }
    let url = format!("{LATEST}/download/{PACKAGE}");
    let package = new.join(PACKAGE);
    let common = ["--silent", "--fail", "--location", "--proto", "=https", "--retry", "2"];
    // The last answer is the one of the file: the others only say where it is
    let head = said("curl", &[&common[..], &["--head", "--max-time", "30", &url]].concat()).ok_or("No pude descargarla. Revisa tu internet e inténtalo otra vez.")?;
    let size = size_in(&head);
    let mut curl = Command::new("curl")
        .args(common)
        .args(["--max-time", "900", "--output"])
        .arg(&package)
        .arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mb = |b: u64| format!("{:.1}", b as f64 / 1e6);
    let ended = loop {
        if let Some(status) = curl.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        let now = fs::metadata(&package).map_or(0, |m| m.len());
        if size > 0 {
            tell(News::Progress((now as f32 / size as f32).min(1.0)));
            tell(News::Detail(format!("{} de {} MB", mb(now), mb(size))));
        }
        std::thread::sleep(Duration::from_millis(80));
    };
    if !ended.success() {
        return Err("La descarga se cortó. Revisa tu internet e inténtalo otra vez.".into());
    }
    let sum = said("curl", &[&common[..], &["--max-time", "30", &format!("{url}.sha256")]].concat()).ok_or("No pude descargar la comprobación.")?;
    let ours = said("sha256sum", &[&package.to_string_lossy()]).unwrap_or_default();
    let first = |t: &str| t.split_whitespace().next().unwrap_or_default().to_lowercase();
    if first(&sum).len() != 64 || first(&sum) != first(&ours) {
        return Err("La descarga llegó dañada: no instalé nada. Inténtalo otra vez.".into());
    }
    unpack(&package, new)
}

fn unpack(package: &Path, new: &Path) -> Result<(), String> {
    let text = |p: &Path| p.to_string_lossy().into_owned();
    if !runs("tar", &["-xzf", &text(package), "-C", &text(new), "--no-same-owner"]) {
        return Err("No pude abrir lo que descargué.".into());
    }
    Ok(())
}

/// The size of the file, from the headers of all the answers.
fn size_in(head: &str) -> u64 {
    let sizes = head.lines().filter_map(|l| l.split_once(':')).filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"));
    sizes.filter_map(|(_, v)| v.trim().parse().ok()).last().unwrap_or(0)
}

/// The ones of these packages that nobody provides.
fn missing(wanted: &[&str]) -> Vec<String> {
    let out = Command::new("pacman").arg("-T").args(wanted).stdin(Stdio::null()).stderr(Stdio::null()).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().map(str::to_string).collect()).unwrap_or_default()
}

/// Everything in its place, each thing in a single step: there is always a shell that opens. Returns it, and
/// where the code of the effect is.
fn put(place: &Path, new: &Path) -> std::io::Result<(PathBuf, PathBuf)> {
    let program = place.join("miau-shell");
    if program.is_file() {
        fs::copy(&program, place.join("miau-shell.anterior"))?;
    }
    fs::rename(new.join("miau-shell"), &program)?;
    let mut code = place.join("kwin-miau-glass");
    let own = place.join("../kwin-miau-glass");
    if own.is_dir() {
        // Inside of the repository, its own copy is the good one
        code = own;
    } else {
        let _ = fs::remove_dir_all(&code);
        fs::rename(new.join("kwin-miau-glass"), &code)?;
    }
    let bin = system::home().join(".local/bin");
    fs::create_dir_all(&bin)?;
    let link = bin.join("miau-shell");
    if link.symlink_metadata().is_ok() {
        fs::remove_file(&link)?;
    }
    std::os::unix::fs::symlink(&program, link)?;
    Ok((program, code))
}

fn put_glass(code: &Path, new: &Path, root: &mut Root, tell: Tell) -> Result<(), String> {
    let script = code.join("build-and-install.sh");
    let script = script.to_string_lossy();
    tell(News::Detail("Compilándolo: unos segundos".into()));
    let made = new.join("efecto");
    let log = Command::new("bash").args([&*script, "--build-only"]).arg(&made).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let built = fs::read_dir(&made).into_iter().flatten().flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|e| e == "so"));
    let (true, Some(built)) = (log.status.success(), built) else {
        let text = String::from_utf8_lossy(&log.stderr).into_owned();
        let line = text.lines().find(|l| l.contains("error")).or(text.lines().last()).unwrap_or_default();
        return Err(format!("no se pudo compilar ({}).", line.trim()));
    };
    let name = built.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    if !system::has_effect(&name) {
        let version = said("kwin_wayland", &["--version"]).and_then(|t| t.split_whitespace().nth(1).map(str::to_string)).unwrap_or("unknown".into());
        root.effect(&script, &built.to_string_lossy(), &version, &name, tell)?;
    }
    if runs("bash", &[&script, "--activate", &name]) { Ok(()) } else { Err("KWin no lo quiso cargar.".into()) }
}

fn tilde(p: &Path) -> String {
    p.strip_prefix(system::home()).map_or_else(|_| p.display().to_string(), |rest| format!("~/{}", rest.display()))
}

// ------------------------------------------------------------------- the administrator

/// What runs as administrator: it does what it is asked, line by line, so that the password is given only once.
/// Each order ends with "@bien" or "@mal".
const HELPER: &str = r#"
while IFS=$'\t' read -r -a order; do
    case "${order[0]}" in
        paquetes) pacman -S --needed --noconfirm -- "${order[@]:1}" 2>&1 ;;
        efecto) bash "${order[1]}" --install-built "${order[@]:2}" 2>&1 ;;
        *) false ;;
    esac && echo "@bien" || echo "@mal"
done
"#;

#[derive(Default)]
struct Root {
    open: Option<(Child, ChildStdin, BufReader<ChildStdout>)>,
    /// The user did not want to give the password: it is not asked again.
    refused: bool,
}

const REFUSED: &str = "No se dio la contraseña.";

impl Root {
    fn packages(&mut self, names: &[String], tell: Tell) -> Result<(), String> {
        let mut order = vec!["paquetes"];
        order.extend(names.iter().map(String::as_str));
        self.order(&order, tell).map_err(|log| match log {
            Some(line) => format!("pacman no pudo: {line}. Actualiza el sistema (sudo pacman -Syu) e inténtalo otra vez."),
            None => REFUSED.into(),
        })
    }

    fn effect(&mut self, script: &str, so: &str, version: &str, name: &str, tell: Tell) -> Result<(), String> {
        self.order(&["efecto", script, so, version, name], tell).map_err(|log| log.map_or(REFUSED.into(), |line| format!("{line}.")))
    }

    /// The error is the last line that it said, or nothing if there is no permission.
    fn order(&mut self, words: &[&str], tell: Tell) -> Result<(), Option<String>> {
        if self.refused {
            return Err(None);
        }
        if self.open.is_none() {
            tell(News::Detail("Te va a pedir tu contraseña".into()));
            let child = Command::new("pkexec").args(["bash", "-c", HELPER, "miau-instalador"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
            let mut child = child.map_err(|e| Some(format!("pkexec: {e}")))?;
            let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else { return Err(None) };
            self.open = Some((child, to, BufReader::new(from)));
        }
        let Some((_, to, from)) = &mut self.open else { return Err(None) };
        let sent = writeln!(to, "{}", words.join("\t")).and_then(|()| to.flush());
        let mut last = String::new();
        if sent.is_ok() {
            for line in from.lines().map_while(Result::ok) {
                match line.trim() {
                    "@bien" => return Ok(()),
                    "@mal" => return Err(Some(last)),
                    "" => {}
                    text => {
                        last = text.trim_start_matches("error: ").to_string();
                        tell(News::Detail(last.clone()));
                    }
                }
            }
        }
        // It closed without answering
        self.refused = true;
        self.open = None;
        Err(None)
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        if let Some((mut child, to, _)) = self.open.take() {
            // Without more orders it ends
            drop(to);
            let _ = child.wait();
        }
    }
}

// ------------------------------------------------------------------- remove

fn remove(tell: Tell) -> Result<(), String> {
    look(tell)?;
    let place = system::place();
    let program = place.join("miau-shell");
    if !program.is_file() {
        return Err("miau-shell no está instalada.".into());
    }
    tell(News::Begin(Step::GiveBack));
    systemctl(&["stop", system::SERVICE]);
    let word = program.to_string_lossy().into_owned();
    // One of before 0.45 only knows how to give back the desktop
    if order(&word, "--deshacer").is_err() {
        order(&word, "--devolver-plasma")?;
    }
    if system::has_effect("miau_liquid_glass") {
        tell(News::Detail("Te va a pedir tu contraseña para quitar el cristal de KWin".into()));
        let script = [place.join("kwin-miau-glass"), place.join("../kwin-miau-glass"), "/usr/share/miau-shell/kwin-miau-glass".into()];
        let script = script.iter().map(|d| d.join("build-and-install.sh")).find(|p| fs::read_to_string(p).is_ok_and(|t| t.contains("--remove-files")));
        let gone = script.is_some_and(|s| runs("bash", &[&s.to_string_lossy(), "--remove"]));
        if !gone {
            tell(News::Warning("El efecto de cristal sigue en KWin: no estorba, y se apaga en Preferencias del sistema, en Efectos del escritorio.".into()));
        }
    }

    tell(News::Begin(Step::Delete));
    let _ = fs::remove_file(system::unit_file());
    let _ = fs::remove_file(system::home().join(".local/bin/miau-shell"));
    let _ = fs::remove_file(place.join("miau-shell.anterior"));
    let _ = fs::remove_dir_all(place.join("kwin-miau-glass"));
    fs::remove_file(&program).map_err(|e| format!("No pude borrar {}: {e}", program.display()))?;
    // Only if there is nothing else in it
    let _ = fs::remove_dir(&place);
    systemctl(&["daemon-reload"]);
    if !systemctl(&["start", system::PLASMA]) {
        tell(News::Warning("Plasma vuelve al cerrar sesión y entrar otra vez.".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_is_the_one_of_the_last_answer() {
        assert_eq!(size_in("HTTP/2 302\r\ncontent-length: 0\r\nlocation: x\r\n\r\nHTTP/2 200\r\nContent-Length: 6456360\r\n"), 6456360);
        assert_eq!(size_in("HTTP/2 200\n"), 0);
    }

    #[test]
    fn steps_follow_the_plan() {
        let all = Job::Install(Plan::everything()).steps();
        assert_eq!((all.len(), all[4], all[5]), (6, Step::Glass, Step::Desktop));
        assert_eq!(Job::Install(Plan::nothing()).steps().len(), 4);
        assert_eq!(Plan::everything().words(), "fotos,alt-tab");
        assert_eq!(Plan::nothing().words(), "");
    }

    #[test]
    fn the_helper_answers_each_order() {
        let mut bash = Command::new("bash").args(["-c", &HELPER.replace("pacman -S --needed --noconfirm --", "printf '%s|'")]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        bash.stdin.take().unwrap().write_all(b"paquetes\ta b\tc\nraro\t1\nefecto\t/no/existe\tx\n").unwrap();
        let said = String::from_utf8(bash.wait_with_output().unwrap().stdout).unwrap();
        assert!(said.starts_with("a b|c|@bien\n@mal\n") && said.ends_with("@mal\n"), "{said}");
    }
}
