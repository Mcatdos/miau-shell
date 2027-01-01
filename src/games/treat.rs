//! What is done with each application while there is a game. When in doubt, nothing.

use super::survey::App;
use super::{GameConfig, Rule};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Treatment {
    /// And why, as it is told to the user.
    Leave(&'static str),
    /// It only has the processor and the disk that nobody else wants.
    Slow,
    /// It does not run at all until the game is left.
    Pause,
}

impl Treatment {
    pub fn order(self) -> u8 {
        match self {
            Treatment::Pause => 0,
            Treatment::Slow => 1,
            Treatment::Leave(_) => 2,
        }
    }
}

/// People keep them on while they play, they work on their own, or the game itself needs them. One of these in
/// the name of the application, of one of its programs or of its window.
const NEVER: [&str; 47] = [
    "discord", "vesktop", "webcord", "legcord", "armcord", "rustcord", "teamspeak", "mumble", "telegram", "whatsapp", "zapzap", "miautify", "spotify",
    "easyeffects", "qpwgraph", "helvum", "blender", "obs-studio", "gpu-screen-recorder", "kdenlive", "resolve", "handbrake", "ffmpeg", "audacity",
    "reaper", "ardour", "lmms", "filmcraft", "effectcraft", "photocraft", "touchhle", "claude", "miaumouse", "miau-shell", "antimicrox", "input-remapper",
    "openrgb", "corectrl", "goverlay", "steam", "heroic", "lutris", "sunshine", "moonlight", "qemu", "virtualbox", "waydroid",
];
/// The ones too short to look for them inside of another word.
const NEVER_WHOLE: [&str; 4] = ["obs", "krunner", "signal", "element"];
const NEVER_KINDS: [&str; 15] = [
    "3DGraphics", "AudioVideoEditing", "Recorder", "Music", "Player", "Midi", "Mixer", "Sequencer", "InstantMessaging", "Chat", "Telephony",
    "VideoConference", "TerminalEmulator", "RemoteAccess", "HardwareSettings",
];
/// A page may be uploading or receiving something without it being noticed, and hidden ones already rest.
const ONLY_SLOW: [&str; 7] = ["WebBrowser", "P2P", "FileTransfer", "Development", "IDE", "Email", "PackageManager"];
/// Services without a window that work whenever they can.
const INDEXERS: [&str; 7] = ["syncthing", "baloo", "tracker-miner", "localsearch", "akonadi", "nextcloud", "kio-fuse"];

/// Part of one core that is real work: a render, something being compiled.
const WORKING: f64 = 0.5;
/// Bytes per second that are a download and not a program breathing.
const MOVING: f64 = 60_000.0;

fn has(kinds: &str, some: &[&str]) -> bool {
    kinds.split(';').any(|k| some.contains(&k.trim()))
}

pub fn decide(app: &App, config: &GameConfig) -> Treatment {
    use Treatment::*;
    if app.game {
        return Leave("es el juego");
    }
    if app.names().any(|n| config.rules.get(n) == Some(&Rule::Leave)) {
        return Leave("lo elegiste");
    }
    let known = app.words.iter().any(|w| NEVER.iter().any(|n| w.contains(n)) || NEVER_WHOLE.contains(&w.as_str()));
    if known || has(&app.kinds, &NEVER_KINDS) {
        return Leave("protegida");
    }
    if app.sounds {
        return Leave("está usando el sonido");
    }
    if app.windows == 0 {
        let indexer = app.words.iter().any(|w| INDEXERS.iter().any(|n| w.contains(n)));
        return if indexer { Slow } else { Leave("trabaja sin ventana") };
    }
    if app.seen {
        return Leave("la estás viendo");
    }
    if app.cores() >= WORKING {
        return Leave("está trabajando");
    }
    if !config.pause || has(&app.kinds, &ONLY_SLOW) || app.load.net > MOVING || app.load.disk > MOVING {
        return Slow;
    }
    Pause
}

/// Where the launchers say which game it is.
const SIGNS: [&str; 7] = ["SteamAppId", "SteamGameId", "STEAM_COMPAT_APP_ID", "LUTRIS_GAME_UUID", "HEROIC_APP_NAME", "UMU_ID", "MIAU_GAME"];
const CLASSES: [&str; 8] = ["steam_app_", "steam_proton", "gamescope", "minecraft", "lwjgl", "retroarch", "love", "godot_game"];
/// Tools that are sold in Steam as if they were games, or that are opened from one.
const NOT_GAMES: [&str; 11] = ["Graphics", "3DGraphics", "AudioVideo", "Video", "Audio", "Player", "Development", "Network", "WebBrowser", "Office", "System"];

/// `kinds` are the categories of its application, if it is known.
pub fn is_game(class: &str, kinds: Option<&str>, environment: &[String], program: &str) -> bool {
    let class = class.to_lowercase();
    if class.is_empty() || ["steam", "steamwebhelper", "heroic", "lutris", "modrinth"].iter().any(|l| class == *l || (*l == "modrinth" && class.starts_with(l))) {
        return false;
    }
    if class.starts_with("dev.obed.") {
        return false;
    }
    if CLASSES.iter().any(|c| class.starts_with(c)) {
        return true;
    }
    match kinds {
        Some(k) if has(k, &["Game", "Emulator"]) => return true,
        Some(k) if has(k, &NOT_GAMES) => return false,
        _ => {}
    }
    program.contains("/steamapps/common/") || environment.iter().any(|v| SIGNS.contains(&v.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, kinds: &str) -> App {
        App { name: name.into(), words: vec![name.to_lowercase()], kinds: kinds.into(), windows: 1, ..App::default() }
    }

    #[test]
    fn what_must_not_be_touched() {
        let c = GameConfig::default();
        let left = |a: &App| matches!(decide(a, &c), Treatment::Leave(_));
        for name in ["Blender", "Discord", "RustCord", "Miautify", "Claude", "OBS"] {
            assert!(left(&app(name, "")), "{name}");
        }
        assert!(left(&app("Otra de chat", "Network;InstantMessaging;")) && left(&app("Konsole", "Qt;KDE;System;TerminalEmulator;")));
        assert!(left(&App { sounds: true, ..app("Navegador", "WebBrowser") }));
        assert!(left(&App { seen: true, ..app("Notas", "Utility") }));
        assert!(left(&App { windows: 0, ..app("Ayudante", "Utility") }));
        let mut busy = app("Compilador", "Utility");
        busy.threads = 8;
        busy.load.cpu = 7.0;
        assert!(left(&busy), "seven percent of eight is more than half of one");
        busy.load.cpu = 3.0;
        assert_eq!(decide(&busy, &c), Treatment::Pause);
        let mine = GameConfig { rules: [("Notas".to_string(), Rule::Leave)].into(), ..GameConfig::default() };
        assert!(matches!(decide(&app("Notas", "Utility"), &mine), Treatment::Leave(_)));
    }

    #[test]
    fn what_is_slowed_down_or_put_on_hold() {
        let c = GameConfig::default();
        assert_eq!(decide(&app("Modrinth App", "Game;"), &c), Treatment::Pause);
        assert_eq!(decide(&app("Brave", "Network;WebBrowser;"), &c), Treatment::Slow);
        let mut down = app("Tienda", "Utility");
        down.load.net = 900_000.0;
        assert_eq!(decide(&down, &c), Treatment::Slow);
        assert_eq!(decide(&app("Notas", "Utility"), &GameConfig { pause: false, ..c.clone() }), Treatment::Slow);
        assert_eq!(decide(&App { windows: 0, ..app("syncthing", "") }, &c), Treatment::Slow);
    }

    #[test]
    fn who_is_a_game() {
        let steam = ["PATH".to_string(), "SteamAppId".to_string()];
        assert!(is_game("steam_app_686060", None, &[], "") && is_game("Minecraft 1.21.1", None, &[], "/usr/bin/java"));
        assert!(is_game("hl2_linux", None, &steam, "") && is_game("factorio", None, &[], "/mnt/x/steamapps/common/Factorio/bin/factorio"));
        assert!(is_game("dolphin-emu", Some("Game;Emulator;"), &[], ""));
        // Blender is installed from Steam
        assert!(!is_game("blender", Some("Graphics;3DGraphics;"), &steam, "/home/x/steamapps/common/Blender/blender"));
        assert!(!is_game("steam", None, &steam, "") && !is_game("brave-browser", Some("Network;WebBrowser;"), &[], ""));
        assert!(!is_game("mpv", Some("AudioVideo;Player;"), &[], "") && !is_game("ModrinthApp", Some("Game;"), &[], "") && !is_game("dev.obed.MiauTV", Some("Game;"), &[], ""));
    }
}
