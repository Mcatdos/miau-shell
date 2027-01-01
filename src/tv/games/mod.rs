//! The games, wherever they come from. Each source is a file here with a function that lists them: to add
//! another store it is enough to write it and put it in `SOURCES`.

mod apps;
mod steam;

use std::path::PathBuf;

/// The pictures of a game, the ones it has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Art {
    /// 2:3, like a box.
    pub portrait: Option<PathBuf>,
    /// 460x215.
    pub wide: Option<PathBuf>,
    /// The big one behind.
    pub hero: Option<PathBuf>,
    /// The same one, already blurred.
    pub blur: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub icon: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Start {
    /// `steam://rungameid/…`
    Steam(u64),
    /// Its `.desktop` file.
    App(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    /// The same one every time, to remember the favorites.
    pub id: String,
    pub name: String,
    /// "Steam", "Fuera de Steam"...
    pub source: &'static str,
    pub art: Art,
    /// Name of its icon, for the ones that have no picture.
    pub icon: String,
    /// Seconds since 1970, or 0 if it is not known.
    pub last: u64,
    pub minutes: u32,
    pub bytes: u64,
    pub start: Start,
}

const SOURCES: &[fn() -> Vec<Game>] = &[steam::games, apps::games];

pub use steam::sizes as steam_sizes;

/// All of them, by name. It reads files: not for the main thread.
pub fn find() -> Vec<Game> {
    let mut all: Vec<Game> = SOURCES.iter().flat_map(|source| source()).collect();
    all.sort_by_cached_key(|g| g.name.to_lowercase());
    all.dedup_by(|a, b| a.id == b.id);
    all
}

impl Game {
    pub fn play(&self) {
        match &self.start {
            // If it was closed, without its window
            Start::Steam(id) => crate::apps::run_command("steam", &["-silent", &format!("steam://rungameid/{id}")]),
            Start::App(file) => {
                if let Some(app) = crate::apps::read_launcher(file) {
                    app.launch();
                }
            }
        }
    }

    /// "12.3 h", "45 min" or nothing.
    pub fn played(&self) -> Option<String> {
        match self.minutes {
            0 => None,
            m @ 1..60 => Some(format!("{m} min")),
            m if m < 6000 => Some(format!("{:.1} h", m as f64 / 60.0)),
            m => Some(format!("{} h", m / 60)),
        }
    }

    pub fn size(&self) -> Option<String> {
        (self.bytes > 0).then(|| match self.bytes as f64 / 1e9 {
            gb if gb >= 1.0 => format!("{gb:.1} GB"),
            gb => format!("{:.0} MB", gb * 1000.0),
        })
    }

    /// "Hoy", "Ayer", "Hace 5 días", "Marzo de 2025".
    pub fn last_time(&self) -> Option<String> {
        use chrono::{DateTime, Datelike, Local};
        let when = DateTime::from_timestamp(self.last as i64, 0).filter(|_| self.last > 0)?.with_timezone(&Local).date_naive();
        Some(match (Local::now().date_naive() - when).num_days() {
            ..=0 => "Hoy".into(),
            1 => "Ayer".into(),
            n @ 2..=30 => format!("Hace {n} días"),
            _ => {
                let months = ["Enero", "Febrero", "Marzo", "Abril", "Mayo", "Junio", "Julio", "Agosto", "Septiembre", "Octubre", "Noviembre", "Diciembre"];
                format!("{} de {}", months[when.month0() as usize], when.year())
            }
        })
    }
}
