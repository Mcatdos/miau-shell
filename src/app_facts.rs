//! What is known of each application besides its `.desktop`: how much disk it takes and how often it is
//! opened from the shell.

use crate::apps::DesktopApp;
use gtk4::glib;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------- size

thread_local! {
    static SIZES: RefCell<HashMap<String, u64>> = RefCell::default();
    /// The list of applications that has been looked at.
    static SEEN: Cell<u64> = const { Cell::new(0) };
}

pub fn size(id: &str) -> Option<u64> {
    SIZES.with_borrow(|s| s.get(id).copied())
}

pub fn size_text(id: &str) -> String {
    size(id).map_or("—".into(), |b| glib::format_size(b).into())
}

/// Looks for the sizes on another thread, unless they are known already. `done` when there is something new.
pub fn find_sizes(apps: &[DesktopApp], done: impl FnOnce() + 'static) {
    let list = apps.iter().filter(|a| !a.is_setting());
    let print = list.clone().fold(1u64, |p, a| p.wrapping_mul(31).wrapping_add(a.modified_secs ^ a.exec.len() as u64));
    if SEEN.replace(print) == print {
        return;
    }
    let wanted: Vec<_> = list.map(|a| (a.id.clone(), a.file.clone(), a.exec.clone())).collect();
    crate::ui::background(move || measure(wanted), move |found| {
        SIZES.set(found);
        done();
    });
}

fn measure(apps: Vec<(String, PathBuf, String)>) -> HashMap<String, u64> {
    let packages = Packages::load();
    let games = crate::tv::steam_sizes();
    let home = dirs::home_dir().unwrap_or_default();
    let size = |id: &str, file: &Path, exec: &str| {
        if let Some(game) = steam_game(exec) {
            return games.get(&game).copied();
        }
        if exec.contains("--app-id=") {
            // A page of the browser
            return None;
        }
        if let Some(files) = flatpak(id, file) {
            return Some(weight(&files));
        }
        let program = program(exec)?;
        let named = program.rsplit('/').next().unwrap_or_default();
        packages.desktops.get(file.to_str()?).copied().or_else(|| {
            const FOR_OTHERS: [&str; 12] =
                ["sh", "bash", "python", "python3", "java", "node", "wine", "electron", "flatpak", "steam", "xdg-open", "gapplication"];
            if FOR_OTHERS.contains(&named) {
                return None;
            }
            if !program.starts_with('/') || program.starts_with("/usr/bin/") {
                return packages.programs.get(named).copied();
            }
            let path = fs::canonicalize(&program).ok()?;
            match own_folder(&path, &home) {
                Some(folder) => Some(weight(&folder)),
                // One file with everything, unless it only starts something else
                None => fs::metadata(&path).ok().map(|m| m.len()).filter(|b| *b > 1 << 20),
            }
        })
    };
    apps.into_iter().filter_map(|(id, file, exec)| Some((size(&id, &file, &exec)?, id))).map(|(s, id)| (id, s)).collect()
}

/// What pacman installed: size of the package of each `.desktop` and of each program. Reading its lists
/// takes a while: they are kept until something is installed.
#[derive(Default, Serialize, Deserialize)]
struct Packages {
    stamp: u64,
    desktops: HashMap<String, u64>,
    programs: HashMap<String, u64>,
}

impl Packages {
    fn load() -> Self {
        let list = Path::new("/var/lib/pacman/local");
        let stamp = fs::metadata(list).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        let kept = dirs::cache_dir().map(|d| d.join("miau-shell/tamanos.json"));
        let before = kept.as_ref().and_then(|p| serde_json::from_slice::<Self>(&fs::read(p).ok()?).ok());
        if let Some(before) = before.filter(|b| b.stamp == stamp) {
            return before;
        }
        let mut all = Self { stamp, ..Self::default() };
        for package in fs::read_dir(list).into_iter().flatten().flatten() {
            let read = |name: &str| fs::read_to_string(package.path().join(name)).unwrap_or_default();
            let bytes = package_size(&read("desc"));
            for line in read("files").lines() {
                if line.ends_with(".desktop") && line.starts_with("usr/share/applications/") {
                    all.desktops.insert(format!("/{line}"), bytes);
                } else if let Some(program) = line.strip_prefix("usr/bin/").filter(|p| !p.is_empty()) {
                    all.programs.insert(program.to_string(), bytes);
                }
            }
        }
        if let (Some(kept), Ok(text)) = (kept, serde_json::to_vec(&all)) {
            let _ = kept.parent().map(fs::create_dir_all);
            let _ = fs::write(kept, text);
        }
        all
    }
}

fn package_size(desc: &str) -> u64 {
    desc.lines().skip_while(|l| *l != "%SIZE%").nth(1).and_then(|n| n.trim().parse().ok()).unwrap_or(0)
}

fn steam_game(exec: &str) -> Option<u64> {
    let (_, rest) = exec.split_once("steam://rungameid/")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The program that a command runs, without the variables given to it.
fn program(exec: &str) -> Option<String> {
    let mut rest = exec.trim();
    loop {
        let (word, after) = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"')?,
            None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
        };
        if word.is_empty() {
            return None;
        }
        if word != "env" && !(word.contains('=') && !word.starts_with('/')) {
            return Some(word.to_string());
        }
        rest = after.trim_start();
    }
}

fn flatpak(id: &str, file: &Path) -> Option<PathBuf> {
    let base = file.to_str()?.split_once("/exports/share/applications/")?.0;
    let folder = Path::new(base).join("app").join(id.trim_end_matches(".desktop")).join("current/active/files");
    fs::canonicalize(folder).ok()
}

/// The folder that is only of this program, if it has one.
fn own_folder(program: &Path, home: &Path) -> Option<PathBuf> {
    let mut folder = program.parent()?;
    while matches!(folder.file_name()?.to_str()?, "bin" | "MacOS") {
        folder = folder.parent()?;
    }
    if let Ok(inside) = folder.strip_prefix("/opt") {
        return Some(Path::new("/opt").join(inside.components().next()?));
    }
    const SHARED: [&str; 14] = [
        "AppImages", "Applications", "Aplicaciones", "Descargas", "Downloads", "Documentos", "Documents", "Escritorio", "Desktop", "Juegos",
        "Games", "share", ".local", "usr",
    ];
    let is_shared = SHARED.contains(&folder.file_name()?.to_str()?);
    (folder.starts_with(home) && folder != home && !is_shared).then(|| folder.to_path_buf())
}

/// What a folder takes, without following links.
fn weight(folder: &Path) -> u64 {
    let mut sum = 0;
    let mut left = vec![folder.to_path_buf()];
    while let Some(folder) = left.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            match entry.metadata() {
                Ok(m) if m.is_dir() => left.push(entry.path()),
                Ok(m) => sum += m.len(),
                Err(_) => {}
            }
        }
    }
    sum
}

// ---------------------------------------------------------------- use

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct Use {
    pub times: u32,
    /// In seconds since 1970.
    pub last: u64,
}

fn uses_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("miau-shell/usos.json"))
}

pub fn uses() -> HashMap<String, Use> {
    uses_file().and_then(|p| serde_json::from_slice(&fs::read(p).ok()?).ok()).unwrap_or_default()
}

pub fn used(id: &str) {
    let mut all = uses();
    let one = all.entry(id.to_string()).or_default();
    one.times += 1;
    one.last = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let (Some(path), Ok(text)) = (uses_file(), serde_json::to_vec(&all)) {
        let part = path.with_extension("json.part");
        if fs::write(&part, text).is_ok() {
            let _ = fs::rename(part, path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_command_runs() {
        let of = |exec: &str| program(exec).unwrap_or_default();
        assert_eq!(of("env DESKTOPINTEGRATION=1 /home/a/AppImages/x.appimage --no-sandbox %U"), "/home/a/AppImages/x.appimage");
        assert_eq!(of("\"/home/a/mis cosas/x\" %F"), "/home/a/mis cosas/x");
        assert_eq!(of("claude-desktop %U"), "claude-desktop");
        assert_eq!(program("env A=1"), None);
        assert_eq!(steam_game("steam steam://rungameid/945360"), Some(945360));
        assert_eq!(steam_game("steam %U"), None);
        assert_eq!(package_size("%NAME%\nx\n\n%SIZE%\n1234\n\n"), 1234);
    }

    #[test]
    fn folders_of_one_program() {
        let of = |p: &str| own_folder(Path::new(p), Path::new("/home/a")).map(|f| f.to_string_lossy().into_owned());
        assert_eq!(of("/opt/brave-bin/lib/brave").as_deref(), Some("/opt/brave-bin"));
        assert_eq!(of("/home/a/horizon/horizon").as_deref(), Some("/home/a/horizon"));
        assert_eq!(of("/home/a/.local/share/hyun/bin/hyun").as_deref(), Some("/home/a/.local/share/hyun"));
        for shared in ["/home/a/AppImages/x.appimage", "/home/a/.local/bin/x", "/home/a/x", "/usr/lib/x"] {
            assert_eq!(of(shared), None, "{shared}");
        }
    }
}
