//! Files: the last ones of each program, and the ones that have a name like what is being searched.

use crate::apps::DesktopApp;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub path: PathBuf,
    /// As it was written, which sorts by itself: "2026-12-24T20:44:12.393000Z".
    when: String,
    /// Names and commands of the programs that opened it.
    by: Vec<(String, String)>,
}

/// What GTK and KDE write down of every file that is opened.
pub fn read() -> Vec<Recent> {
    let file = dirs::data_dir().unwrap_or_default().join("recently-used.xbel");
    std::fs::read_to_string(file).map(|t| parse(&t)).unwrap_or_default()
}

fn parse(text: &str) -> Vec<Recent> {
    let attribute = |tag: &str, name: &str| {
        let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
        Some(rest.split_once('"')?.0.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
    };
    let mut all: Vec<Recent> = text
        .split("<bookmark ")
        .skip(1)
        .filter_map(|b| {
            let tag = format!(" {}", b.split_once('>')?.0);
            let path = gio::File::for_uri(&attribute(&tag, "href")?).path()?;
            let by = b.split("<bookmark:application ").skip(1).filter_map(|a| {
                let tag = format!(" {}", a.split_once('>')?.0);
                Some((attribute(&tag, "name")?, attribute(&tag, "exec").unwrap_or_default()))
            });
            Some(Recent { path, when: attribute(&tag, "modified").unwrap_or_default(), by: by.collect() })
        })
        .collect();
    all.sort_by(|a, b| b.when.cmp(&a.when));
    all
}

fn program(command: &str) -> &str {
    let first = command.trim_start_matches(['\'', '"']).split([' ', '\'', '"']).next().unwrap_or_default();
    first.rsplit('/').next().unwrap_or(first)
}

/// The last files that this program has opened and are still there.
pub fn of(app: &DesktopApp, most: usize) -> Vec<PathBuf> {
    let id = app.id.trim_end_matches(".desktop").to_lowercase();
    let command = program(&app.exec).to_lowercase();
    let mine = |(name, exec): &(String, String)| name.to_lowercase() == id || (!command.is_empty() && command != "env" && program(exec).to_lowercase() == command);
    read().into_iter().filter(|r| r.by.iter().any(mine)).map(|r| r.path).filter(|p| p.exists()).take(most).collect()
}

/// Folders with thousands of files that nobody looks for by name.
const SKIP: [&str; 10] = ["node_modules", "target", "__pycache__", "venv", "site-packages", "steamapps", "dist-newstyle", "vendor", "build", "Trash"];
const MOST: usize = 24;

fn simple(text: &str) -> String {
    text.to_lowercase().replace('á', "a").replace('é', "e").replace('í', "i").replace('ó', "o").replace(['ú', 'ü'], "u")
}

/// Whether the name of a file has these words.
pub fn fits(query: &str, path: &Path) -> bool {
    let name = path.file_name().map(|n| simple(&n.to_string_lossy())).unwrap_or_default();
    simple(query).split_whitespace().all(|w| name.contains(w))
}

/// Files and folders of the user with these words in their name: first the recent ones, then the closest to
/// home. It looks at the disk for a moment at most, and stops as soon as `wanted` says no.
pub fn search(query: &str, home: &Path, wanted: impl Fn() -> bool) -> Vec<PathBuf> {
    let query = simple(query);
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() || query.trim().chars().count() < 3 {
        return Vec::new();
    }
    let fits = |name: &str| {
        let name = simple(name);
        words.iter().all(|w| name.contains(w))
    };
    let name_of = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut found: Vec<PathBuf> = read().into_iter().map(|r| r.path).filter(|p| p.starts_with(home) && fits(&name_of(p)) && p.exists()).take(8).collect();
    let until = Instant::now() + Duration::from_millis(900);
    let mut left = VecDeque::from([home.to_path_buf()]);
    while let Some(folder) = left.pop_front() {
        if found.len() >= MOST || Instant::now() > until || !wanted() {
            break;
        }
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || SKIP.contains(&name.as_str()) {
                continue;
            }
            let path = entry.path();
            if fits(&name) && !found.contains(&path) {
                found.push(path.clone());
            }
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                left.push_back(path);
            }
        }
    }
    found.truncate(MOST);
    found
}

/// Name of the icon of a file.
pub fn icon_of(path: &Path) -> String {
    if path.is_dir() {
        return "folder".into();
    }
    let (kind, _) = gio::content_type_guess(Some(path), None::<&[u8]>);
    let icon = gio::content_type_get_icon(&kind).downcast::<gio::ThemedIcon>().ok();
    let names = icon.map(|i| i.names()).unwrap_or_default();
    let theme = gtk4::gdk::Display::default().map(|d| gtk4::IconTheme::for_display(&d));
    let there = names.iter().find(|n| theme.as_ref().is_some_and(|t| t.has_icon(n)));
    there.map_or("text-x-generic".into(), glib::GString::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_ones_first() {
        let text = r#"<xbel><bookmark href="file:///tmp/a%20b.png" modified="2026-01-01T00:00:00Z" visited="x"><info><bookmark:application name="org.kde.gwenview" exec="gwenview %u" count="1"/></info></bookmark>
            <bookmark href="file:///tmp/c&amp;d.txt" modified="2026-02-01T00:00:00Z"><bookmark:application name="Kate" exec="'/usr/bin/kate' %u"/></bookmark>
            <bookmark href="https://x.org/a" modified="2027-01-01T00:00:00Z"></bookmark></xbel>"#;
        let all = parse(text);
        assert_eq!(all.iter().map(|r| r.path.to_str().unwrap()).collect::<Vec<_>>(), ["/tmp/c&d.txt", "/tmp/a b.png"]);
        assert_eq!(program(&all[0].by[0].1), "kate");
        assert_eq!(program(&all[1].by[0].1), "gwenview");
    }

    #[test]
    fn a_search_looks_near_first() {
        let home = std::env::temp_dir().join(format!("miau-buscar-{}", std::process::id()));
        for f in ["x/y/Canción final.mp3", "cancion.txt", ".oculto/cancion.md", "node_modules/cancion.js", "otra.txt"] {
            std::fs::create_dir_all(home.join(f).parent().unwrap()).unwrap();
            std::fs::write(home.join(f), "").unwrap();
        }
        let found = search("CANCIÓN", &home, || true);
        assert_eq!(found, [home.join("cancion.txt"), home.join("x/y/Canción final.mp3")]);
        assert_eq!(search("final cancion", &home, || true).len(), 1);
        assert!(search("ca", &home, || true).is_empty() && search("cancion", &home, || false).is_empty());
        std::fs::remove_dir_all(home).unwrap();
    }
}
