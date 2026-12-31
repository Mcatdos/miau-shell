//! What Steam has installed, with the pictures it keeps in the disk, and what the user has added to it.
//! Everything is read from its files: Steam does not have to be running.

use super::{Art, Game, Start};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub fn games() -> Vec<Game> {
    let Some(root) = root() else { return Vec::new() };
    let user = user(&root);
    let times = user.as_deref().map(times).unwrap_or_default();
    let mut all: Vec<Game> = manifests(&root)
        .filter_map(|text| installed(&text))
        .map(|mut g| {
            let Start::Steam(id) = g.start else { return g };
            if let Some((last, minutes)) = times.get(&id) {
                (g.last, g.minutes) = (g.last.max(*last), *minutes);
            }
            g.art = pictures(&root.join("appcache/librarycache").join(id.to_string()));
            if let Some(user) = &user {
                own_pictures(&user.join("config/grid"), &id.to_string(), &mut g.art);
            }
            g
        })
        .collect();
    if let Some(user) = &user {
        all.extend(added(user));
    }
    all
}

/// What each installed game takes in the disk.
pub fn sizes() -> HashMap<u64, u64> {
    let Some(root) = root() else { return HashMap::new() };
    manifests(&root)
        .filter_map(|text| installed(&text))
        .filter_map(|g| match g.start {
            Start::Steam(id) => Some((id, g.bytes)),
            _ => None,
        })
        .collect()
}

fn manifests(root: &Path) -> impl Iterator<Item = String> {
    libraries(root)
        .into_iter()
        .flat_map(|l| fs::read_dir(l.join("steamapps")).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "acf"))
        .filter_map(|p| fs::read_to_string(p).ok())
}

fn root() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    [".local/share/Steam", ".steam/steam", ".var/app/com.valvesoftware.Steam/.local/share/Steam"].iter().map(|p| home.join(p)).find(|p| p.join("steamapps").is_dir())
}

/// Folder of whoever used it last.
fn user(root: &Path) -> Option<PathBuf> {
    fs::read_dir(root.join("userdata"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n != "0"))
        .max_by_key(|p| fs::metadata(p.join("config/localconfig.vdf")).and_then(|m| m.modified()).ok())
}

fn libraries(root: &Path) -> Vec<PathBuf> {
    let text = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
    let mut all = vec![root.to_path_buf()];
    for library in parse(&text).group("libraryfolders").into_iter().flat_map(|l| l.0.iter()) {
        if let Some(path) = library.1.group().and_then(|g| g.text("path")).map(PathBuf::from) {
            if !all.iter().any(|a| fs::canonicalize(a).ok() == fs::canonicalize(&path).ok()) {
                all.push(path);
            }
        }
    }
    all
}

/// An `appmanifest_*.acf`.
fn installed(text: &str) -> Option<Game> {
    let file = parse(text);
    let app = file.group("AppState")?;
    let id: u64 = app.text("appid")?.parse().ok()?;
    let name = app.text("name")?.to_string();
    let number = |key| app.text(key).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
    // What the games need to run is not a game. The third bit says that it is all there
    let tool = ["Proton ", "Steam Linux Runtime", "Steamworks Common"].iter().any(|t| name.starts_with(t));
    if tool || number("StateFlags") & 4 == 0 {
        return None;
    }
    Some(Game {
        id: format!("steam:{id}"),
        name,
        source: "Steam",
        art: Art::default(),
        icon: format!("steam_icon_{id}"),
        last: number("LastPlayed"),
        minutes: 0,
        bytes: number("SizeOnDisk"),
        start: Start::Steam(id),
    })
}

/// When each one was played for the last time, and how many minutes in all.
fn times(user: &Path) -> HashMap<u64, (u64, u32)> {
    let text = fs::read_to_string(user.join("config/localconfig.vdf")).unwrap_or_default();
    let file = parse(&text);
    let apps = ["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"].iter().try_fold(&file, |at, name| at.group(name));
    apps.into_iter()
        .flat_map(|a| a.0.iter())
        .filter_map(|(id, about)| {
            let about = about.group()?;
            let number = |key| about.text(key).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
            Some((id.parse().ok()?, (number("LastPlayed"), number("Playtime") as u32)))
        })
        .collect()
}

/// The files may be in the folder or each one in another inside of it.
fn pictures(folder: &Path) -> Art {
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path()));
        } else {
            files.push(path);
        }
    }
    let find = |names: &[&str]| names.iter().find_map(|n| files.iter().find(|f| f.file_name().is_some_and(|x| x == *n)).cloned());
    Art {
        portrait: find(&["library_600x900.jpg", "library_capsule.jpg"]),
        wide: find(&["library_header.jpg", "header.jpg"]),
        hero: find(&["library_hero.jpg"]),
        blur: find(&["library_hero_blur.jpg"]),
        logo: find(&["logo.png"]),
        icon: None,
    }
}

/// The ones that the user has put in Steam go first.
fn own_pictures(grid: &Path, id: &str, art: &mut Art) {
    let find = |end: &str| ["png", "jpg", "jpeg", "webp"].iter().map(|e| grid.join(format!("{id}{end}.{e}"))).find(|p| p.is_file());
    for (slot, end) in [(&mut art.portrait, "p"), (&mut art.wide, ""), (&mut art.hero, "_hero"), (&mut art.logo, "_logo")] {
        if let Some(own) = find(end) {
            *slot = Some(own);
            if end == "_hero" {
                art.blur = None;
            }
        }
    }
}

/// The programs that the user has added to Steam.
fn added(user: &Path) -> Vec<Game> {
    let data = fs::read(user.join("config/shortcuts.vdf")).unwrap_or_default();
    shortcuts(&data)
        .into_iter()
        .map(|(id, name, last)| {
            let mut art = Art::default();
            own_pictures(&user.join("config/grid"), &id.to_string(), &mut art);
            Game {
                id: format!("steam+:{id}"),
                name: name.trim_end_matches(".exe").to_string(),
                source: "Fuera de Steam",
                art,
                icon: "applications-games".into(),
                last: last as u64,
                minutes: 0,
                bytes: 0,
                // This is how Steam numbers what is not its own
                start: Start::Steam((id as u64) << 32 | 0x0200_0000),
            }
        })
        .collect()
}

/// Number, name and last time of what is in a `shortcuts.vdf`, which is not text: each value has its kind
/// before (0 a group, 1 text, 2 a number), and 8 ends a group.
fn shortcuts(data: &[u8]) -> Vec<(u32, String, u32)> {
    let mut out = Vec::new();
    let mut now: (u32, String, u32) = Default::default();
    let (mut at, mut depth) = (0, 0);
    let word = |at: &mut usize| {
        let end = data.get(*at..)?.iter().position(|b| *b == 0)? + *at;
        let text = String::from_utf8_lossy(&data[*at..end]).into_owned();
        *at = end + 1;
        Some(text)
    };
    while let Some(kind) = data.get(at) {
        at += 1;
        if *kind == 8 {
            // The end of one of them
            if depth == 2 && now.0 != 0 && !now.1.is_empty() {
                out.push(std::mem::take(&mut now));
            }
            if depth == 0 {
                break;
            }
            depth -= 1;
            continue;
        }
        let Some(key) = word(&mut at) else { break };
        match kind {
            0 => depth += 1,
            1 => {
                let Some(text) = word(&mut at) else { break };
                if key.eq_ignore_ascii_case("appname") {
                    now.1 = text;
                }
            }
            2 => {
                let Some(n) = data.get(at..at + 4) else { break };
                let n = u32::from_le_bytes([n[0], n[1], n[2], n[3]]);
                at += 4;
                if key.eq_ignore_ascii_case("appid") {
                    now.0 = n;
                } else if key.eq_ignore_ascii_case("lastplaytime") {
                    now.2 = n;
                }
            }
            _ => break,
        }
    }
    out
}

/// The text files of Steam: names with a text or with a group between braces.
#[derive(Default)]
struct Group(Vec<(String, Value)>);

enum Value {
    Text(String),
    Group(Group),
}

impl Value {
    fn group(&self) -> Option<&Group> {
        match self {
            Value::Group(g) => Some(g),
            Value::Text(_) => None,
        }
    }
}

impl Group {
    fn find(&self, name: &str) -> Option<&Value> {
        self.0.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v)
    }

    fn group(&self, name: &str) -> Option<&Group> {
        self.find(name)?.group()
    }

    fn text(&self, name: &str) -> Option<&str> {
        match self.find(name)? {
            Value::Text(t) => Some(t),
            Value::Group(_) => None,
        }
    }
}

fn parse(text: &str) -> Group {
    let mut open: Vec<(String, Group)> = vec![(String::new(), Group::default())];
    let mut name: Option<String> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let mut word = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => word.extend(chars.next().map(|c| if c == 'n' { '\n' } else { c })),
                        c => word.push(c),
                    }
                }
                match name.take() {
                    Some(n) => open.last_mut().expect("the first one never closes").1 .0.push((n, Value::Text(word))),
                    None => name = Some(word),
                }
            }
            '{' => open.push((name.take().unwrap_or_default(), Group::default())),
            '}' if open.len() > 1 => {
                let (n, group) = open.pop().expect("there are two");
                open.last_mut().expect("the first one never closes").1 .0.push((n, Value::Group(group)));
            }
            _ => {}
        }
    }
    // A file cut in half: what there is
    while open.len() > 1 {
        let (n, group) = open.pop().expect("there are two");
        open.last_mut().expect("the first one never closes").1 .0.push((n, Value::Group(group)));
    }
    open.pop().expect("the first one never closes").1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_installed_game() {
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"105600\"\n\t\"name\"\t\t\"Terraria\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"LastPlayed\"\t\t\"1784353036\"\n\t\"SizeOnDisk\"\t\t\"840040963\"\n\t\"UserConfig\"\n\t{\n\t\t\"language\"\t\t\"spanish\"\n\t}\n}\n";
        let g = installed(text).unwrap();
        assert_eq!((g.id.as_str(), g.name.as_str(), g.last, g.bytes), ("steam:105600", "Terraria", 1784353036, 840040963));
        assert_eq!(g.start, Start::Steam(105600));
        assert!(installed(&text.replace("\"4\"", "\"1026\"")).is_none(), "half downloaded");
        assert!(installed(&text.replace("Terraria", "Proton 9.0 (Beta)")).is_none());
        assert!(installed("").is_none());
    }

    #[test]
    fn groups_inside_groups() {
        let g = parse("\"a\" { \"b\" { \"C\" \"1 \\\"2\\\"\" } } \"d\" { \"e\" \"f\"");
        assert_eq!(g.group("A").unwrap().group("b").unwrap().text("c"), Some("1 \"2\""));
        assert_eq!(g.group("d").unwrap().text("e"), Some("f"));
    }

    #[test]
    fn added_by_the_user() {
        let mut data = b"\0shortcuts\0".to_vec();
        for (n, id, name) in [("0", 0xEBAC_7BD1u32, "Lunacraft.exe"), ("1", 7, "ES-DE")] {
            data.extend([&b"\0"[..], n.as_bytes(), b"\0\x02appid\0", &id.to_le_bytes(), b"\x01AppName\0", name.as_bytes(), b"\0\x02LastPlayTime\0"].concat());
            data.extend(5u32.to_le_bytes());
            data.extend(b"\0tags\0\x08\x08");
        }
        data.extend(b"\x08\x08");
        assert_eq!(shortcuts(&data), [(0xEBAC_7BD1, "Lunacraft.exe".into(), 5), (7, "ES-DE".into(), 5)]);
        assert!(shortcuts(&data[..data.len() / 3]).is_empty());
        assert!(shortcuts(b"").is_empty());
    }
}
