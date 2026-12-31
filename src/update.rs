//! New versions: of the shell, from its repository, and of the programs of the system.

use crate::state::SharedState;
use gtk4::glib;
use serde_json::Value;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://api.github.com/repos/Mcatdos/miau-shell/releases/latest";
pub const PAGE: &str = "https://github.com/Mcatdos/miau-shell";
const PACKAGE: &str = "miau-shell-linux-x86_64.tar.gz";
/// Name of the one before, beside the new one.
const BEFORE: &str = "miau-shell.anterior";
const EVERY: Duration = Duration::from_secs(6 * 3600);

/// A version that can be downloaded.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    package: String,
    sum: String,
}

/// What is known after looking.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct News {
    pub shell: Option<Release>,
    /// Programs of pacman, and of the AUR.
    pub system: Vec<String>,
    /// Without internet, or without the program that looks.
    pub trouble: Option<String>,
}

thread_local! {
    static KNOWN: RefCell<Option<News>> = const { RefCell::new(None) };
}

pub fn known() -> Option<News> {
    KNOWN.with_borrow(Clone::clone)
}

fn numbers(version: &str) -> Vec<u32> {
    version.trim_start_matches('v').split(['.', '-']).map_while(|n| n.parse().ok()).collect()
}

fn is_newer(than: &str, version: &str) -> bool {
    numbers(version) > numbers(than)
}

fn download(url: &str) -> Option<Vec<u8>> {
    let out = Command::new("curl")
        .args(["--silent", "--fail", "--location", "--max-time", "120", "--proto", "=https", "--user-agent", "miau-shell", url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

fn release(v: &Value) -> Option<Release> {
    let version = v["tag_name"].as_str()?.trim_start_matches('v').to_string();
    let file = |name: &str| {
        let assets = v["assets"].as_array()?;
        let one = assets.iter().find(|a| a["name"].as_str() == Some(name))?;
        one["browser_download_url"].as_str().filter(|u| u.starts_with("https://github.com/")).map(str::to_string)
    };
    Some(Release {
        version,
        notes: v["body"].as_str().unwrap_or_default().trim().to_string(),
        package: file(PACKAGE)?,
        sum: file(&format!("{PACKAGE}.sha256"))?,
    })
}

fn lines(program: &str, args: &[&str]) -> Vec<String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

/// The program that knows what is new in the AUR.
fn helper() -> Option<&'static str> {
    ["paru", "yay"].into_iter().find(|p| crate::tools::has(p))
}

/// Asks everybody. It takes seconds: not for the main thread.
fn look() -> News {
    let mut news = News::default();
    match download(LATEST).map(|d| serde_json::from_slice::<Value>(&d)) {
        Some(Ok(v)) => news.shell = release(&v).filter(|r| is_newer(VERSION, &r.version)),
        _ => news.trouble = Some("No pude preguntarle al repositorio".into()),
    }
    if crate::tools::has("checkupdates") {
        // It works with a copy of the list of packages: it does not touch the one of the system
        news.system = lines("checkupdates", &["--nocolor"]);
    }
    if let Some(helper) = helper() {
        news.system.extend(lines(helper, &["-Qua", "--color", "never"]));
    }
    news
}

pub fn check(done: impl FnOnce(News) + 'static) {
    crate::ui::background(look, move |news| {
        KNOWN.set(Some(news.clone()));
        done(news);
    });
}

/// Opens a terminal with the update of the system, where the user gives the password and sees what it does.
pub fn update_system() {
    let order = helper().map_or("sudo pacman -Syu".to_string(), |h| format!("{h} -Syu"));
    let script = format!("{order}; echo; read -rp 'Listo. Enter para cerrar.' _");
    let terminal = ["konsole", "kitty", "alacritty", "foot", "xterm"].into_iter().find(|t| crate::tools::has(t)).unwrap_or("xterm");
    crate::apps::run_command(terminal, &["-e", "bash", "-c", &script]);
}

/// Where this program is, if it is somewhere that can be written.
fn home_of_ours() -> Result<(PathBuf, PathBuf), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // The system says this of a program that was replaced while it was running
    let exe = PathBuf::from(exe.to_string_lossy().trim_end_matches(" (deleted)"));
    let folder = exe.parent().ok_or("No sé dónde está instalada")?.to_path_buf();
    let probe = folder.join(".miau-prueba");
    std::fs::write(&probe, "").map_err(|_| format!("No puedo escribir en {}", folder.display()))?;
    let _ = std::fs::remove_file(probe);
    Ok((exe, folder))
}

fn run(program: &str, args: &[&str]) -> bool {
    Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Downloads it, checks it and puts it in the place of this one. The next start is already the new one.
fn install_now(r: &Release) -> Result<(), String> {
    let (exe, folder) = home_of_ours()?;
    let new = folder.join(".miau-nueva");
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(|e| e.to_string())?;
    let result = unpack(r, &new).and_then(|()| {
        // The old one stays at hand, and the change is a single step: there is always one that works
        std::fs::copy(&exe, folder.join(BEFORE)).map_err(|e| e.to_string())?;
        std::fs::rename(new.join("miau-shell"), &exe).map_err(|e| e.to_string())?;
        let glass = new.join("kwin-miau-glass");
        // Inside of the repository its own copy is the good one
        if glass.is_dir() && !folder.join("../kwin-miau-glass").is_dir() {
            let _ = std::fs::remove_dir_all(folder.join("kwin-miau-glass"));
            let _ = std::fs::rename(glass, folder.join("kwin-miau-glass"));
        }
        Ok(())
    });
    let _ = std::fs::remove_dir_all(&new);
    result
}

fn unpack(r: &Release, into: &Path) -> Result<(), String> {
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let package = into.join(PACKAGE);
    let sum = download(&r.sum).ok_or("No pude descargar la comprobación")?;
    let sum = String::from_utf8_lossy(&sum).split_whitespace().next().unwrap_or_default().to_lowercase();
    std::fs::write(&package, download(&r.package).ok_or("No pude descargarla")?).map_err(|e| e.to_string())?;
    let ours = lines("sha256sum", &[&text(&package)]);
    let ours = ours.first().and_then(|l| l.split_whitespace().next()).unwrap_or_default();
    if sum.len() != 64 || ours != sum {
        return Err("La descarga llegó dañada: no la instalé".into());
    }
    if !run("tar", &["-xzf", &text(&package), "-C", &text(into), "--no-same-owner"]) {
        return Err("No pude abrir la descarga".into());
    }
    let program = into.join("miau-shell");
    // One that does not even start (another system, a library too old) would leave the user without a desktop
    let says = lines(&text(&program), &["--version"]);
    if says.first().map(String::as_str) != Some(&format!("miau-shell {}", r.version)) {
        return Err("La versión nueva no arranca en este equipo: actualiza antes el sistema".into());
    }
    Ok(())
}

pub fn install(r: Release, done: impl FnOnce(Result<(), String>) + 'static) {
    crate::ui::background(move || install_now(&r), done);
}

/// Starts again as what is installed now.
pub fn restart() {
    if run("systemctl", &["--user", "--quiet", "is-active", crate::setup::SERVICE]) {
        // Not from inside: it stops us halfway
        crate::apps::run_command("systemctl", &["--user", "restart", crate::setup::SERVICE]);
    }
}

/// Looks from time to time, and tells what is new.
pub fn start(state: &SharedState, notifs: crate::notifications::NotificationCenter) {
    let told: Rc<RefCell<(String, usize)>> = Rc::default();
    let state = state.clone();
    glib::spawn_future_local(async move {
        glib::timeout_future(Duration::from_secs(180)).await;
        loop {
            if state.borrow().config.look_for_updates {
                let (notifs, told) = (notifs.clone(), told.clone());
                check(move |news| tell(&news, &notifs, &told));
            }
            glib::timeout_future(EVERY).await;
        }
    });
}

fn tell(news: &News, notifs: &crate::notifications::NotificationCenter, told: &RefCell<(String, usize)>) {
    let mut told = told.borrow_mut();
    let notice = |summary: String, body: String| crate::notifications::Notice {
        app_name: "Actualizaciones".into(),
        icon: "system-software-update".into(),
        summary,
        body,
        actions: vec![("default".into(), "Ver".into())],
        ..Default::default()
    };
    let open = |_: &str| crate::quick_panel::open_settings("shell");
    if let Some(r) = news.shell.as_ref().filter(|r| r.version != told.0) {
        told.0 = r.version.clone();
        notifs.tell(notice(format!("miau-shell {} ya está", r.version), "Se instala con un clic, sin cerrar nada".into()), open);
    }
    // Only when they are many more than the last time
    if news.system.len() >= told.1 + 20 {
        told.1 = news.system.len();
        notifs.tell(notice(format!("{} programas por actualizar", told.1), "Del sistema y sus aplicaciones".into()), open);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_one_is_newer() {
        assert!(is_newer("0.41.0", "v0.42.0") && is_newer("0.9.9", "0.10.0") && is_newer("0.41.0", "1.0"));
        assert!(!is_newer("0.41.0", "0.41.0") && !is_newer("0.41.0", "0.40.9") && !is_newer("0.41.0", ""));
    }

    #[test]
    fn what_the_repository_answers() {
        let url = format!("https://github.com/Mcatdos/miau-shell/releases/download/v0.42.0/{PACKAGE}");
        let mut v = serde_json::json!({ "tag_name": "v0.42.0", "body": "- Algo\n", "assets": [
            { "name": PACKAGE, "browser_download_url": url },
            { "name": format!("{PACKAGE}.sha256"), "browser_download_url": format!("{url}.sha256") },
        ]});
        let r = release(&v).unwrap();
        assert_eq!((r.version.as_str(), r.notes.as_str()), ("0.42.0", "- Algo"));
        // Without the sum, or from another place, there is nothing to install
        v["assets"][1]["browser_download_url"] = "https://example.com/x".into();
        assert_eq!(release(&v), None);
        assert_eq!(release(&serde_json::json!({ "message": "Not Found" })), None);
    }
}
