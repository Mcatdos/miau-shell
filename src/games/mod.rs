//! Game mode. While a game fills a screen, what is in the background is slowed down, put on hold or has its
//! memory compressed, and everything goes back to how it was as soon as the game stops being in front.
//!
//! - `mod`: knows when there is a game, and comes and goes.
//! - `survey`: what is open and what it is doing.
//! - `treat`: what is done with each thing. It is where what must not be touched is decided.
//! - `units`: does it, and undoes it whatever happens.

mod survey;
mod treat;
mod units;

use crate::state::SharedState;
use crate::windows::Place;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};
pub use treat::Treatment;
use units::Held;

/// `miau-shell juego`: says what it would do right now, without doing it.
pub const WORD: &str = "juego";
/// A video that is opened by mistake, or a game that is only loading, do not turn everything around.
const SETTLE: Duration = Duration::from_secs(3);
/// What has been opened or has become quiet meanwhile.
const AGAIN: u32 = 60;
/// Coming back from another window, the memory is already as it should be.
const RECENT: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rule {
    /// Whatever it is doing, it is left alone.
    Leave,
    /// In full screen it counts as a game.
    Game,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameConfig {
    pub on: bool,
    /// Puts on hold what nobody is using, instead of only slowing it down.
    pub pause: bool,
    pub memory: bool,
    /// By the name of the application.
    pub rules: BTreeMap<String, Rule>,
}

impl Default for GameConfig {
    fn default() -> Self {
        Self { on: true, pause: true, memory: true, rules: BTreeMap::new() }
    }
}

/// What was done the last time, to tell it.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub game: String,
    pub paused: Vec<String>,
    pub slowed: Vec<String>,
    /// The ones that were left alone, and why.
    pub left: Vec<(String, &'static str)>,
    /// Bytes that were free before and after.
    pub before: u64,
    pub after: u64,
}

struct Inner {
    state: SharedState,
    /// Window of the game in front.
    game: RefCell<Option<String>>,
    /// Changes with every game, so that what is late knows it.
    turn: Cell<u32>,
    on: Cell<bool>,
    held: RefCell<Vec<Held>>,
    guard: RefCell<Option<units::Guard>>,
    /// Stops the work of the memory.
    stop: RefCell<Arc<AtomicBool>>,
    emptied: Cell<Option<Instant>>,
    report: RefCell<Report>,
    /// Who is a game does not change: reading it again every time would.
    known: RefCell<Vec<(String, bool)>>,
}

#[derive(Clone)]
pub struct GameMode(Rc<Inner>);

thread_local! {
    static ONE: RefCell<Option<GameMode>> = const { RefCell::new(None) };
}

/// What was done with the last game, if there has been one.
pub fn report() -> Option<(bool, Report)> {
    ONE.with_borrow(|o| o.as_ref().map(|m| (m.0.on.get(), m.0.report.borrow().clone()))).filter(|(_, r)| !r.game.is_empty())
}

/// The configuration has changed.
pub fn look_again() {
    if let Some(mode) = ONE.with_borrow(|o| o.clone()) {
        mode.0.known.borrow_mut().clear();
        mode.leave();
        // As if it had just come
        mode.0.game.take();
        mode.0.turn.set(mode.0.turn.get().wrapping_add(1));
        mode.look();
    }
}

pub fn watch(state: &SharedState) {
    // If it did not end well, something may have been left on hold
    units::undo_leftovers();
    let me = GameMode(Rc::new(Inner {
        state: state.clone(),
        game: RefCell::default(),
        turn: Cell::default(),
        on: Cell::default(),
        held: RefCell::default(),
        guard: RefCell::default(),
        stop: RefCell::default(),
        emptied: Cell::default(),
        report: RefCell::default(),
        known: RefCell::default(),
    }));
    let (a, b) = (me.clone(), me.clone());
    {
        let mut st = state.borrow_mut();
        st.on_windows_change.push(Rc::new(move || a.look()));
        st.on_dock_overlay_change.push(Rc::new(move |_| b.look()));
    }
    ONE.set(Some(me));
}

impl GameMode {
    fn config(&self) -> GameConfig {
        self.0.state.borrow().config.games.clone()
    }

    fn look(&self) {
        let i = &self.0;
        let now = self.game();
        let same = now.as_ref().map(|(w, _)| w) == i.game.borrow().as_ref();
        if same {
            if i.on.get() {
                self.let_go_of_what_is_seen();
            }
            return;
        }
        *i.game.borrow_mut() = now.as_ref().map(|(w, _)| w.clone());
        let turn = i.turn.get().wrapping_add(1);
        i.turn.set(turn);
        self.leave();
        let Some((_, name)) = now else { return };
        let me = self.clone();
        glib::timeout_add_local_once(SETTLE, move || {
            if me.0.turn.get() == turn {
                me.enter(name, turn);
            }
        });
    }

    /// The window of the game that fills a screen, and its name.
    fn game(&self) -> Option<(String, String)> {
        let st = self.0.state.borrow();
        // With the applications or a panel open something else is going to be used
        if !st.config.games.on || st.dock_is_raised() {
            return None;
        }
        let places = st.window_tracker.places();
        let screens = screens();
        let active = places.iter().find(|p| p.active);
        let fills = |p: &&Place| !p.minimized && screens.iter().any(|s| covers(p, s));
        // While something is used on the other screen the game is still there
        let candidates = active.iter().copied().filter(fills).chain(places.iter().filter(|p| {
            let elsewhere = active.is_none_or(|a| screen_of(a, &screens) != screen_of(p, &screens));
            elsewhere && fills(p) && Some(&p.id) == self.0.game.borrow().as_ref()
        }));
        let mut known = self.0.known.borrow_mut();
        known.retain(|(id, _)| places.iter().any(|p| p.id == *id));
        for p in candidates {
            let is = match known.iter().find(|(id, _)| *id == p.id) {
                Some((_, is)) => *is,
                None => {
                    let app = st.find_app_for_window(&p.app_id);
                    let name = app.map_or(p.app_id.as_str(), |a| a.name.as_str());
                    let is = match st.config.games.rules.get(name) {
                        Some(rule) => *rule == Rule::Game,
                        None => treat::is_game(&p.app_id, app.map(|a| a.categories.as_str()), &survey::environment(p.pid), &survey::program(p.pid)),
                    };
                    // Before its name and its process are known there is nothing to say
                    if !p.app_id.is_empty() {
                        known.push((p.id.clone(), is));
                    }
                    is
                }
            };
            if is {
                let title = if p.title.trim().is_empty() { p.app_id.clone() } else { p.title.clone() };
                return Some((p.id.clone(), title));
            }
        }
        None
    }

    fn enter(&self, game: String, turn: u32) {
        let i = &self.0;
        i.on.set(true);
        *i.report.borrow_mut() = Report { game, before: units::available(), ..Report::default() };
        i.stop.replace(Arc::default());
        // The shell is in the background too
        crate::state::trim_heap();
        crate::state::release_code_soon();
        self.hold(turn);
        let me = self.clone();
        glib::timeout_add_seconds_local(AGAIN, move || {
            if me.0.turn.get() != turn {
                return glib::ControlFlow::Break;
            }
            me.hold(turn);
            glib::ControlFlow::Continue
        });
    }

    /// Looks at what there is and deals with it.
    fn hold(&self, turn: u32) {
        let (me, config) = (self.clone(), self.config());
        let windows = self.windows();
        let held: Vec<String> = self.0.held.borrow().iter().map(|h| h.unit.clone()).collect();
        glib::spawn_future_local(async move {
            let still = || me.0.turn.get() == turn && me.0.on.get();
            let rules = config.clone();
            let Ok(all) = gtk4::gio::spawn_blocking(move || survey::all(&windows, &rules)).await else { return };
            if !still() {
                return;
            }
            let (mut new, mut left) = (Vec::new(), Vec::new());
            for app in all.iter().filter(|a| !held.contains(&a.unit)) {
                match treat::decide(app, &config) {
                    Treatment::Leave(why) => left.push((app.name.clone(), why)),
                    how => new.push(Held { unit: app.unit.clone(), folder: app.folder.clone(), name: app.name.clone(), paused: how == Treatment::Pause }),
                }
            }
            left.sort();
            left.dedup();
            me.0.report.borrow_mut().left = left;
            if new.is_empty() {
                return me.measure();
            }
            me.0.held.borrow_mut().extend(new.iter().cloned());
            me.write_down();
            units::hold(&new).await;
            if !still() {
                // It was left meanwhile, and these were too late to be let go
                units::let_go(&new).await;
                return me.write_down();
            }
            me.measure();
            // The ones that come later are always new
            let rested = !held.is_empty() || me.0.emptied.get().is_none_or(|t| t.elapsed() > RECENT);
            if config.memory && rested {
                me.0.emptied.set(Some(Instant::now()));
                let stop = me.0.stop.borrow().clone();
                let _ = gtk4::gio::spawn_blocking(move || units::empty(&new, &stop)).await;
                if still() {
                    me.measure();
                }
            }
        });
    }

    /// Who has windows, and whether they are seen.
    fn windows(&self) -> Vec<survey::Window> {
        let st = self.0.state.borrow();
        let places = st.window_tracker.places();
        let screens = screens();
        let game = self.0.game.borrow().clone();
        let covered = places.iter().find(|p| Some(&p.id) == game.as_ref()).and_then(|p| screen_of(p, &screens));
        places
            .iter()
            .map(|p| (p, st.find_app_for_window(&p.app_id)))
            .map(|(p, app)| survey::Window {
                pid: p.pid,
                name: app.map_or_else(|| p.app_id.clone(), |a| a.name.clone()),
                kinds: app.map(|a| a.categories.clone()).unwrap_or_default(),
                game: Some(&p.id) == game.as_ref(),
                seen: p.active || !p.minimized && screens.iter().enumerate().any(|(n, s)| Some(n) != covered && touches(p, s)),
            })
            .collect()
    }

    /// Something that was on hold has been brought to the other screen.
    fn let_go_of_what_is_seen(&self) {
        let seen: Vec<u32> = self.windows().iter().filter(|w| w.seen && !w.game).map(|w| w.pid).collect();
        let is_seen = |h: &Held| h.paused && seen.iter().any(|pid| survey::unit_of(*pid).is_some_and(|u| u == h.unit));
        if !self.0.held.borrow().iter().any(|h| h.paused) {
            return;
        }
        let out: Vec<Held> = self.0.held.borrow_mut().extract_if(.., |h| is_seen(h)).collect();
        if !out.is_empty() {
            self.write_down();
            self.measure();
            glib::spawn_future_local(async move { units::let_go(&out).await });
        }
    }

    fn leave(&self) {
        let i = &self.0;
        if !i.on.replace(false) {
            return;
        }
        i.stop.borrow().store(true, Relaxed);
        let held = i.held.take();
        let me = self.clone();
        glib::spawn_future_local(async move {
            units::let_go(&held).await;
            me.write_down();
        });
    }

    /// The names, for whoever asks, and how much is free.
    fn measure(&self) {
        let held = self.0.held.borrow();
        let names = |paused: bool| {
            let mut all: Vec<String> = held.iter().filter(|h| h.paused == paused).map(|h| h.name.clone()).collect();
            all.sort();
            all.dedup();
            all
        };
        let mut r = self.0.report.borrow_mut();
        (r.paused, r.slowed, r.after) = (names(true), names(false), units::available());
    }

    /// If this ends in the middle, somebody else knows what has to be undone.
    fn write_down(&self) {
        let held = self.0.held.borrow();
        units::write_down(&held);
        let mut guard = self.0.guard.borrow_mut();
        if held.is_empty() {
            *guard = None;
        } else if guard.is_none() {
            *guard = units::Guard::new();
        }
    }
}

// ----------------------------------------------------------------- screens

type Screen = (i32, i32, i32, i32);

fn screens() -> Vec<Screen> {
    let Some(all) = gdk::Display::default().map(|d| d.monitors()) else { return Vec::new() };
    (0..all.n_items()).filter_map(|n| all.item(n).and_downcast::<gdk::Monitor>()).map(|m| m.geometry()).map(|g| (g.x(), g.y(), g.width(), g.height())).collect()
}

/// In full screen, or without borders and of its size.
fn covers(p: &Place, s: &Screen) -> bool {
    if p.fullscreen {
        return touches(p, s);
    }
    p.w > 0 && p.x <= s.0 && p.y <= s.1 && p.x + p.w >= s.0 + s.2 && p.y + p.h >= s.1 + s.3
}

/// More than an edge of it is there.
fn touches(p: &Place, s: &Screen) -> bool {
    let w = (p.x + p.w).min(s.0 + s.2) - p.x.max(s.0);
    let h = (p.y + p.h).min(s.1 + s.3) - p.y.max(s.1);
    // Without a place it is better to think that it is seen
    p.w == 0 || (w > 24 && h > 24)
}

fn screen_of(p: &Place, screens: &[Screen]) -> Option<usize> {
    let (x, y) = (p.x + p.w / 2, p.y + p.h / 2);
    screens.iter().position(|s| x >= s.0 && x < s.0 + s.2 && y >= s.1 && y < s.1 + s.3)
}

// ---------------------------------------------------------------- terminal

/// Says what there is open and what would be done with each thing.
pub fn rehearse() {
    let config = crate::liquid_glass::ShellConfig::load().games;
    let tracker = crate::windows::WindowTracker::start();
    std::thread::sleep(Duration::from_millis(700));
    let windows: Vec<survey::Window> =
        tracker.places().iter().map(|p| survey::Window { pid: p.pid, name: p.app_id.clone(), kinds: String::new(), game: false, seen: false }).collect();
    println!("Si ahora hubiera un juego en pantalla completa:\n");
    let mut all: Vec<_> = survey::all(&windows, &config).into_iter().map(|a| (treat::decide(&a, &config), a)).collect();
    all.sort_by_key(|(how, a)| (how.order(), std::cmp::Reverse(a.bytes)));
    for (how, a) in all {
        let what = match how {
            Treatment::Pause => "se pausa".to_string(),
            Treatment::Slow => "se frena".to_string(),
            Treatment::Leave(why) => format!("no se toca: {why}"),
        };
        println!("  {:<28} {:>5} MB  {:>4.0} % CPU  {what}", a.name, a.bytes >> 20, a.load.cpu);
    }
    println!("\nMemoria libre: {} MB. El modo juego está {}.", units::available() >> 20, if config.on { "encendido" } else { "apagado" });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, y: i32, w: i32, h: i32) -> Place {
        Place { x, y, w, h, ..Place::default() }
    }

    #[test]
    fn who_fills_a_screen() {
        let (left, right) = ((0, 0, 1366, 768), (1366, 0, 1360, 768));
        assert!(covers(&at(0, 0, 1366, 768), &left) && !covers(&at(0, 0, 1366, 768), &right));
        assert!(!covers(&at(0, 0, 1366, 716), &left), "over the taskbar it is only maximized");
        assert!(covers(&Place { fullscreen: true, ..at(1366, 0, 1360, 768) }, &right));
        assert!(!covers(&Place { fullscreen: true, ..at(1366, 0, 1360, 768) }, &left));
        assert!(touches(&at(1300, 100, 400, 300), &right) && !touches(&at(1000, 0, 380, 300), &right));
        assert_eq!(screen_of(&at(1400, 10, 100, 100), &[left, right]), Some(1));
    }

    #[test]
    fn a_config_of_before() {
        let c: GameConfig = serde_json::from_str(r#"{"pause":false,"rules":{"Blender":"Leave"}}"#).unwrap();
        assert!(c.on && !c.pause && c.memory && c.rules["Blender"] == Rule::Leave);
    }
}
