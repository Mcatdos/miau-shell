//! What there is in this computer, and how to ask its programs.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const SERVICE: &str = "miau-shell.service";
pub const PLASMA: &str = "plasma-plasmashell.service";

/// What a program says, if it ends well.
pub fn said(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn runs(program: &str, args: &[&str]) -> bool {
    Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

pub fn systemctl(args: &[&str]) -> bool {
    runs("systemctl", &[&["--user"], args].concat())
}

pub fn has(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|all| std::env::split_paths(&all).any(|p| p.join(program).is_file()))
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

fn folder(variable: &str, usual: &str) -> PathBuf {
    std::env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(usual))
}

pub fn unit_file() -> PathBuf {
    folder("XDG_CONFIG_HOME", ".config").join("systemd/user").join(SERVICE)
}

/// The program that a unit starts.
fn program_of(unit: &str) -> Option<PathBuf> {
    let order = unit.lines().find_map(|l| l.trim().strip_prefix("ExecStart="))?.trim();
    let path = match order.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => order.split_whitespace().next()?,
    };
    Some(path.into())
}

/// Where miau-shell is, or where it is going to be. One that already starts with the session stays where it is.
pub fn place() -> PathBuf {
    let started = std::fs::read_to_string(unit_file()).ok().and_then(|t| program_of(&t));
    let usual = folder("XDG_DATA_HOME", ".local/share").join("miau-shell");
    started.filter(|p| p.is_file()).and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or(usual)
}

pub fn version_of(program: &Path) -> Option<String> {
    let text = said(&program.to_string_lossy(), &["--version"])?;
    text.lines().next()?.strip_prefix("miau-shell ").map(str::to_string)
}

/// The one that is installed. `Some("")`: there is one, but it does not start.
pub fn installed() -> Option<String> {
    let program = place().join("miau-shell");
    program.is_file().then(|| version_of(&program).unwrap_or_default())
}

/// miau-shell is the desktop.
pub fn is_ours() -> bool {
    let plasma = Command::new("systemctl").args(["--user", "is-enabled", PLASMA]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    systemctl(&["--quiet", "is-enabled", SERVICE]) && plasma.is_ok_and(|o| o.stdout.starts_with(b"masked"))
}

const EFFECTS: &str = "/usr/lib/qt6/plugins/kwin/effects/plugins";

pub fn has_effect(name: &str) -> bool {
    let files = std::fs::read_dir(EFFECTS).into_iter().flatten().flatten();
    files.map(|f| f.file_name().to_string_lossy().into_owned()).any(|f| f.starts_with(name) && f.ends_with(".so"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_of_units() {
        let of = |t: &str| program_of(t).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        assert_eq!(of("[Service]\nExecStart=/a/miau-shell\n"), "/a/miau-shell");
        assert_eq!(of("ExecStart=\"/con espacio/miau-shell\" x"), "/con espacio/miau-shell");
        assert_eq!(program_of("[Unit]"), None);
    }
}
