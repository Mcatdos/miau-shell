//! Finds applications by what the user types: the closest match goes first.
//!
//! Every word typed has to appear somewhere in the application. Where it appears decides the
//! score: its name counts most, then its program, what kind of application it is, its keywords
//! and, last, its description. Paths never count: with a home called `/home/miau`, searching
//! "miau" used to find everything installed in it.

use crate::apps::DesktopApp;

const EXACT: u32 = 100;
const NAME_START: u32 = 90;
const WORD_START: u32 = 80;
const WHOLE_WORD: u32 = 5;
const INITIALS: u32 = 70;
const INSIDE_NAME: u32 = 60;
/// Taken from a match in the name the application has in English.
const OTHER_NAME: u32 = 3;
const PROGRAM: u32 = 55;
const KIND: u32 = 50;
const KEYWORD: u32 = 45;
const NAME_MEANS: u32 = 46;
const MEANS: u32 = 42;
const TYPO: u32 = 40;
const CATEGORY: u32 = 30;
const DESCRIPTION: u32 = 20;

/// Words that say nothing when there are others.
const FILLER: [&str; 12] = ["de", "del", "la", "el", "los", "las", "para", "y", "un", "una", "of", "the"];

/// Different words for the same thing: the system calls "Preferencias" what many call "ajustes".
const MEANINGS: [&[&str]; 9] = [
    &["ajustes", "configuracion", "preferencias", "settings"],
    &["sonido", "audio", "volumen", "volume", "sound"],
    &["musica", "music"],
    &["fotos", "imagen", "photo", "image"],
    &["navegador", "browser"],
    &["archivos", "carpetas", "files"],
    &["correo", "email", "mail"],
    &["juegos", "games"],
    &["captura", "screenshot"],
];

/// Programs that only start another one: they do not tell applications apart.
const STARTERS: [&str; 14] = [
    "env", "flatpak", "steam", "waydroid", "wine", "sh", "bash", "fish", "zsh", "python", "python3", "java", "xdg-open", "gtk-launch",
];

/// A name without spaces, accents or capitals, remembering where its words started.
/// "MiauShell" and "Miau Shell" are the same name.
#[derive(Debug, Default)]
struct Name {
    text: String,
    starts: Vec<usize>,
    initials: String,
}

impl Name {
    fn new(name: &str) -> Self {
        let mut out = Self::default();
        let chars: Vec<char> = name.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            if !c.is_alphanumeric() {
                continue;
            }
            let starts = match i.checked_sub(1).map(|p| chars[p]) {
                Some(before) if before.is_alphanumeric() => {
                    let next_is_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
                    (c.is_uppercase() && (!before.is_uppercase() || next_is_lower))
                        || (c.is_numeric() && !before.is_numeric())
                }
                // An apostrophe does not start a word: "Papa's"
                Some('\'' | '’') => false,
                _ => true,
            };
            let at = out.text.len();
            fold_char(c, &mut out.text);
            if starts {
                out.starts.push(at);
                out.initials.extend(out.text[at..].chars().next());
            }
        }
        out
    }

    fn score(&self, wanted: &str) -> u32 {
        if self.text == wanted {
            return EXACT;
        }
        let best = self
            .starts
            .iter()
            .filter(|&&at| self.text[at..].starts_with(wanted))
            .map(|&at| {
                let end = at + wanted.len();
                let whole = end == self.text.len() || self.starts.contains(&end);
                match (at, whole) {
                    (0, _) => NAME_START,
                    (_, true) => WORD_START + WHOLE_WORD,
                    _ => WORD_START,
                }
            })
            .max();
        if let Some(best) = best {
            return best;
        }
        if wanted.len() >= 2 && self.initials.starts_with(wanted) {
            INITIALS + if self.initials == wanted { WHOLE_WORD } else { 0 }
        } else if wanted.len() >= 3 && self.text.contains(wanted) {
            INSIDE_NAME
        } else {
            0
        }
    }

    fn almost(&self, wanted: &str) -> bool {
        self.starts.iter().any(|&at| almost(wanted, &self.text[at..]))
    }
}

/// What can be searched of an application, prepared once when it is read.
#[derive(Debug, Default)]
pub struct SearchText {
    name: Name,
    other_name: Option<Name>,
    // The rest are words with a space before each one, so " word" finds where they start
    title: String,
    program: String,
    kind: String,
    keywords: String,
    category: String,
    description: String,
}

pub struct Searchable<'a> {
    pub name: &'a str,
    pub other_name: &'a str,
    pub id: &'a str,
    pub exec: &'a str,
    pub kind: &'a str,
    pub keywords: &'a str,
    pub category: &'a str,
    pub description: &'a str,
}

impl SearchText {
    pub fn new(app: Searchable) -> Self {
        let id = app.id.trim_end_matches(".desktop");
        let id = id.rsplit('.').next().unwrap_or(id);
        Self {
            name: Name::new(app.name),
            other_name: (app.other_name != app.name).then(|| Name::new(app.other_name)),
            title: words(&format!("{} {}", app.name, app.other_name)),
            program: words(&format!("{} {id}", program(app.exec))),
            kind: words(app.kind),
            keywords: words(app.keywords),
            category: words(app.category),
            description: words(app.description),
        }
    }

    fn score_name(&self, wanted: &str) -> u32 {
        let other = self.other_name.as_ref().map_or(0, |n| n.score(wanted).saturating_sub(OTHER_NAME));
        self.name.score(wanted).max(other)
    }

    fn almost(&self, wanted: &str) -> bool {
        self.name.almost(wanted)
            || self.other_name.as_ref().is_some_and(|n| n.almost(wanted))
            || [&self.program, &self.kind].iter().any(|t| t.split_whitespace().any(|w| almost(wanted, w)))
    }

    /// How well it matches other words that mean the same as `wanted`.
    fn score_meaning(&self, wanted: &str) -> u32 {
        MEANINGS
            .iter()
            .filter(|group| group.iter().any(|w| w.starts_with(wanted)))
            .flat_map(|group| group.iter())
            .map(|w| {
                let spaced = format!(" {w}");
                if self.title.split_whitespace().any(|t| t == *w) {
                    NAME_MEANS
                } else if self.kind.contains(&spaced) || self.keywords.contains(&spaced) {
                    MEANS
                } else {
                    0
                }
            })
            .max()
            .unwrap_or(0)
    }

    fn score_word(&self, wanted: &str, with_typos: bool) -> u32 {
        let name = self.score_name(wanted);
        if name > 0 {
            return name;
        }
        let spaced = format!(" {wanted}");
        let long = wanted.chars().count();
        let meaning = if long >= 4 { self.score_meaning(wanted) } else { 0 };
        if long >= 2 && self.program.contains(&spaced) {
            PROGRAM
        } else if long >= 2 && self.kind.contains(&spaced) {
            KIND
        } else if meaning == NAME_MEANS {
            meaning
        } else if long >= 2 && self.keywords.contains(&spaced) {
            KEYWORD
        } else if meaning > 0 {
            meaning
        } else if with_typos && self.almost(wanted) {
            TYPO
        } else if long >= 4 && self.category.contains(&spaced) {
            CATEGORY
        } else if long >= 3 && self.description.contains(&spaced) {
            DESCRIPTION
        } else {
            0
        }
    }

    /// 0 when some word is nowhere to be found.
    fn score(&self, query: &[String], with_typos: bool) -> u32 {
        let mut sum = 0;
        for word in query {
            match self.score_word(word, with_typos) {
                0 => return 0,
                n => sum += n,
            }
        }
        let average = sum / query.len().max(1) as u32;
        if query.len() > 1 {
            // Written in the same order as the name is worth more than scattered words
            average.max(self.score_name(&query.concat()))
        } else {
            average
        }
    }
}

/// The applications that match, each with its score, in the order they came.
/// With nothing to look for, all of them with the same score.
pub fn search<'a>(apps: impl Iterator<Item = &'a DesktopApp> + Clone, query: &str) -> Vec<(u32, &'a DesktopApp)> {
    let all: Vec<String> = words(query).split_whitespace().map(str::to_string).collect();
    if all.is_empty() {
        return apps.map(|a| (0, a)).collect();
    }
    let useful: Vec<String> = all.iter().filter(|w| !FILLER.contains(&w.as_str())).cloned().collect();
    let query = if useful.is_empty() { all } else { useful };
    let look = |with_typos| -> Vec<(u32, &'a DesktopApp)> {
        apps.clone()
            .map(|a| (a.search.score(&query, with_typos), a))
            .filter(|(score, _)| *score > 0)
            .collect()
    };
    let mut found = look(false);
    let best = found.iter().map(|(score, _)| *score).max().unwrap_or(0);
    if best <= TYPO {
        // Typos are only forgiven when nothing is really called that
        return look(true);
    }
    if best >= WORD_START {
        // The description of every Steam game says "Play this game on Steam"
        found.retain(|(score, _)| *score > DESCRIPTION);
    }
    found
}

/// The name of the program an `Exec` line runs, without its folder.
fn program(exec: &str) -> String {
    if let Some(inside) = exec.split_whitespace().find_map(|w| w.strip_prefix("--command=")) {
        return inside.to_string();
    }
    // A web page installed from the browser: the program is the browser, not the application
    if exec.contains("--app-id=") {
        return String::new();
    }
    let mut rest = exec.trim_start();
    loop {
        let (token, after) = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
        };
        if token == "env" || (token.contains('=') && !token.starts_with('/')) {
            rest = after.trim_start();
            continue;
        }
        let file = token.rsplit('/').next().unwrap_or(token);
        return if STARTERS.contains(&file) { String::new() } else { file.to_string() };
    }
}

/// Lowercase words without accents, with a space before each one.
fn words(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 1);
    let mut inside = false;
    for c in text.chars() {
        if c.is_alphanumeric() {
            if !inside {
                out.push(' ');
            }
            fold_char(c, &mut out);
        }
        inside = c.is_alphanumeric();
    }
    out.shrink_to_fit();
    out
}

fn fold_char(c: char, out: &mut String) {
    for c in c.to_lowercase() {
        out.push(match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            // An accent written as its own character
            '\u{300}'..='\u{36f}' => continue,
            c => c,
        });
    }
}

/// Whether `text` starts like `wanted`, but for a letter or two.
fn almost(wanted: &str, text: &str) -> bool {
    let wanted: Vec<char> = wanted.chars().collect();
    let allowed = match wanted.len() {
        0..=3 => return false,
        4..=7 => 1,
        _ => 2,
    };
    let start: Vec<char> = text.chars().take(wanted.len() + allowed).collect();
    typos(&wanted, &start) <= allowed
}

/// Letters to change, add, remove or swap for `wanted` to become the start of `word`.
fn typos(wanted: &[char], word: &[char]) -> usize {
    let mut before: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=word.len()).collect();
    for i in 1..=wanted.len() {
        let mut row = vec![i; word.len() + 1];
        for j in 1..=word.len() {
            let same = wanted[i - 1] == word[j - 1];
            row[j] = (last[j - 1] + usize::from(!same)).min(last[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && wanted[i - 1] == word[j - 2] && wanted[i - 2] == word[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        before = std::mem::replace(&mut last, row);
    }
    last.into_iter().min().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::parse_desktop_entry;

    fn app(name: &str, exec: &str, more: &str) -> DesktopApp {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n{more}\n");
        parse_desktop_entry(&text, format!("{name}.desktop"), 0).unwrap()
    }

    fn some_apps() -> Vec<DesktopApp> {
        vec![
            app("Blender", "/home/miau/Steam/Blender/blender %f", "Categories=Graphics;"),
            app("RustCord", "/home/miau/.local/bin/rustcord", "GenericName=Discord Client"),
            app("Terraria", "steam steam://rungameid/105600", "Categories=Game;"),
            app("Steam", "/usr/bin/steam %U", "Categories=Game;"),
            app("Miautify", "env DESKTOPINTEGRATION=1 /home/miau/AppImages/miautify.appimage", "GenericName=Reproductor de música"),
            app("MiauShell", "/home/miau/miau-shell", ""),
            app("Photopea", "/opt/brave/brave --app-id=abc", ""),
            app("Brave", "brave %U", "GenericName=Web Browser\nGenericName[es]=Navegador web"),
            app("System Monitor", "plasma-systemmonitor", "Name[es]=Monitor del sistema"),
            app("Visual Studio Code", "/usr/bin/code %F", ""),
            app("Volume Control", "pavucontrol", ""),
            app("Notas", "notas", "Comment=Escribe para Steam y otros"),
        ]
    }

    fn names(query: &str) -> Vec<String> {
        let apps = some_apps();
        let mut found = search(apps.iter(), query);
        found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        found.into_iter().map(|(_, a)| a.name.clone()).collect()
    }

    #[test]
    fn the_home_folder_and_launchers_do_not_count() {
        assert_eq!(names("miau"), ["Miautify", "MiauShell"]);
        assert_eq!(names("steam"), ["Steam"]);
        assert_eq!(names("brave"), ["Brave"]);
    }

    #[test]
    fn accents_spaces_and_both_languages() {
        assert_eq!(names("musica"), ["Miautify"]);
        assert_eq!(names("MÚSICA"), ["Miautify"]);
        assert_eq!(names("miau shell"), ["MiauShell"]);
        assert_eq!(names("shell"), ["MiauShell"]);
        assert_eq!(names("navegador"), ["Brave"]);
        assert_eq!(names("browser"), ["Brave"]);
        assert_eq!(names("system monitor"), ["Monitor del sistema"]);
        assert_eq!(names("reproductor de musica"), ["Miautify"]);
    }

    #[test]
    fn initials_and_typos() {
        assert_eq!(names("vsc"), ["Visual Studio Code"]);
        assert_eq!(names("vs code"), ["Visual Studio Code"]);
        assert_eq!(names("blendr"), ["Blender"]);
        assert_eq!(names("balender"), ["Blender"]);
        assert_eq!(names("terarria"), ["Terraria"]);
        assert_eq!(names("discrod"), ["RustCord"]);
        assert!(names("zzzzzz").is_empty());
    }

    #[test]
    fn other_words_category_and_nothing() {
        assert_eq!(names("sonido"), ["Volume Control"]);
        assert_eq!(names("escribe"), ["Notas"]);
        assert_eq!(names("juegos"), ["Terraria", "Steam"]);
        assert_eq!(names("  ").len(), some_apps().len());
    }
}
