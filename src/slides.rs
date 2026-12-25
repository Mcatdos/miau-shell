//! Wallpapers that change by themselves, from a folder.

use crate::state::{notify_visual_change, SharedState};
use crate::wallpaper::BackdropPyramid;
use gtk4::{gio, glib};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slides {
    pub folder: String,
    pub minutes: u32,
}

thread_local! {
    static CHANGED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Checks every minute whether it is time for the next one.
pub fn start(state: SharedState) {
    CHANGED.set(Some(Instant::now()));
    glib::timeout_add_seconds_local(60, move || {
        let minutes = state.borrow().config.wallpaper_slides.as_ref().map(|s| s.minutes);
        let since = CHANGED.get().map_or(Duration::ZERO, |t| t.elapsed());
        // The clock of the timer may be a little ahead
        if minutes.is_some_and(|m| since + Duration::from_secs(5) >= Duration::from_secs(m as u64 * 60)) {
            next(&state);
        }
        glib::ControlFlow::Continue
    });
}

fn pictures(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let kind = p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
            matches!(kind.as_str(), "png" | "jpg" | "jpeg" | "webp") && p.is_file()
        })
        .collect();
    found.sort();
    found
}

/// The one after `current`, in a random jump so that it is not always the same order.
fn pick(all: &[PathBuf], current: Option<&str>, luck: usize) -> Option<PathBuf> {
    let at = all.iter().position(|p| Some(p.to_string_lossy().as_ref()) == current);
    match (all.len(), at) {
        (0, _) => None,
        (1, Some(_)) => None,
        (n, Some(i)) => Some(all[(i + 1 + luck % (n - 1)) % n].clone()),
        (n, None) => Some(all[luck % n].clone()),
    }
}

/// Changes the wallpaper now.
pub fn next(state: &SharedState) {
    CHANGED.set(Some(Instant::now()));
    let (folder, current, w, h) = {
        let s = state.borrow();
        let Some(slides) = &s.config.wallpaper_slides else {
            return;
        };
        let current = s.config.wallpaper_for_monitor(s.primary_connector.as_deref()).map(str::to_string);
        (slides.folder.clone(), current, s.screen_w, s.screen_h)
    };
    let state = state.clone();
    glib::spawn_future_local(async move {
        // Reading and preparing a big photo takes a while
        let ready = gio::spawn_blocking(move || {
            let luck = glib::random_int() as usize;
            let path = pick(&pictures(Path::new(&folder)), current.as_deref(), luck)?;
            let path = path.to_string_lossy().into_owned();
            let picture = BackdropPyramid::load_for_screen(w, h, Some(&path));
            Some((path, Arc::new(picture)))
        })
        .await;
        if let Ok(Some((path, picture))) = ready {
            state.borrow_mut().show_wallpaper(path, picture);
            notify_visual_change(&state);
        }
    });
}

/// Puts one in particular. The ones that change by themselves stop.
pub fn put(state: &SharedState, path: String) {
    let (w, h) = {
        let mut s = state.borrow_mut();
        s.config.wallpaper_slides = None;
        (s.screen_w, s.screen_h)
    };
    let state = state.clone();
    glib::spawn_future_local(async move {
        let file = path.clone();
        if let Ok(picture) = gio::spawn_blocking(move || Arc::new(BackdropPyramid::load_for_screen(w, h, Some(&file)))).await {
            state.borrow_mut().show_wallpaper(path, picture);
            notify_visual_change(&state);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_the_same_twice() {
        let all: Vec<PathBuf> = ["a", "b", "c"].map(PathBuf::from).to_vec();
        for luck in 0..9 {
            assert_ne!(pick(&all, Some("b"), luck), Some(PathBuf::from("b")));
            assert!(pick(&all, None, luck).is_some());
        }
        assert_eq!(pick(&all[..1], Some("a"), 5), None);
        assert_eq!(pick(&[], None, 5), None);
    }
}
