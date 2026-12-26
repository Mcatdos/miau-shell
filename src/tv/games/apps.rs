//! The applications of the system that say they are games, and are not of Steam.

use super::{Art, Game, Start};

/// They say they are games, but what they do is something else.
const TOOLS: &[&str] = &["goverlay", "protonplus", "protonup", "antimicrox", "mangohud", "obs", "steam-runtime"];

pub fn games() -> Vec<Game> {
    let (apps, _) = crate::apps::scan_applications();
    apps.into_iter()
        .filter(|a| is_game(&a.categories, &a.exec) && !TOOLS.iter().any(|t| a.id.to_lowercase().split(['.', '-', ' ', '_']).any(|p| p == *t)))
        .map(|a| Game {
            id: format!("app:{}", a.id),
            name: a.name,
            source: "Fuera de Steam",
            // Its icon may be a picture somewhere
            art: Art { icon: Some(std::path::PathBuf::from(&a.icon)).filter(|p| p.is_absolute() && p.is_file()), ..Default::default() },
            icon: a.icon,
            last: 0,
            minutes: 0,
            bytes: 0,
            start: Start::App(a.file),
        })
        .collect()
}

fn is_game(categories: &str, exec: &str) -> bool {
    categories.split(';').any(|c| c.trim().eq_ignore_ascii_case("game")) && !exec.contains("steam://") && !categories.split(';').any(|c| c == "Utility" || c == "Settings")
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_is_a_game() {
        assert!(super::is_game("Game;ActionGame;", "minecraft-launcher"));
        assert!(!super::is_game("Game;", "steam steam://rungameid/105600"));
        assert!(!super::is_game("Game;Utility;", "miaujoy"));
        assert!(!super::is_game("Graphics;", "gimp"));
    }
}
