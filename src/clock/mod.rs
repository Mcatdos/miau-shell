//! The clock: alarms, timers, a stopwatch and the time in other places. What it has to remember lives here,
//! in the shell, so nothing stops when its panel closes; and in a file, so nothing is lost if the shell
//! starts again.

pub mod panel;
mod ring;
mod sound;
mod times;

use crate::notifications::{Notice, NotificationCenter};
use crate::state::SharedState;
use chrono::{DateTime, Local, TimeZone};
use gtk4::glib;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
pub use times::Alarm;

/// How long it sounds if nobody comes. An alarm is then left for later, some times.
const PATIENCE: Duration = Duration::from_secs(10 * 60);
const INSIST: u32 = 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Timer {
    pub id: u64,
    pub label: String,
    /// Thousandths of a second in all.
    pub total: i64,
    /// When it ends, in thousandths since 1970. None if it is paused.
    pub ends: Option<i64>,
    /// What was left when it was paused.
    pub left: i64,
}

impl Default for Timer {
    fn default() -> Self {
        Self { id: 0, label: String::new(), total: 60_000, ends: None, left: 60_000 }
    }
}

impl Timer {
    pub fn left(&self) -> i64 {
        self.ends.map_or(self.left, |e| e - now_ms()).max(0)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stopwatch {
    /// Thousandths since 1970, if it is running.
    pub since: Option<i64>,
    pub before: i64,
    /// The time there was at each lap.
    pub laps: Vec<i64>,
}

impl Stopwatch {
    pub fn time(&self) -> i64 {
        self.before + self.since.map_or(0, |s| (now_ms() - s).max(0))
    }
}

/// An alarm that was left for a while.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Later {
    at: i64,
    alarm: Alarm,
    /// Times that nobody answered.
    alone: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    alarms: Vec<Alarm>,
    timers: Vec<Timer>,
    stopwatch: Stopwatch,
    cities: Vec<String>,
    later: Vec<Later>,
    /// The one that is sounding: if the shell starts again meanwhile, it goes on.
    ringing: Option<Later>,
    volume: u32,
    everywhere: bool,
    gently: bool,
    last_id: u64,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            alarms: Vec::new(),
            timers: Vec::new(),
            stopwatch: Stopwatch::default(),
            cities: Vec::new(),
            later: Vec::new(),
            ringing: None,
            volume: 85,
            everywhere: true,
            gently: true,
            last_id: 0,
        }
    }
}

/// What is sounding.
enum Call {
    Alarm(Alarm, u32),
    Timer(Timer),
}

struct Inner {
    data: RefCell<Data>,
    window: ring::Window,
    notifs: NotificationCenter,
    now: RefCell<Option<(Call, sound::Ringing)>>,
    trying: RefCell<Option<sound::Ringing>>,
    turn: Cell<u32>,
    call: Cell<u32>,
    /// Told when something sounds or is changed without the panel.
    on_rang: RefCell<Vec<Rc<dyn Fn()>>>,
    /// The part of the panel that was open.
    tab: Cell<usize>,
}

#[derive(Clone)]
pub struct Clock(Rc<Inner>);

fn now_ms() -> i64 {
    Local::now().timestamp_millis()
}

fn file() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("miau-shell/clock.json")
}

impl Clock {
    pub fn start(app: &gtk4::Application, state: &SharedState, notifs: NotificationCenter) -> Self {
        let mut data: Data = std::fs::read(file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        let now = Local::now().timestamp();
        data.later.extend(data.ringing.take().filter(|r| now - r.at < times::LATE));
        // Written by hand
        data.alarms.iter_mut().filter(|a| a.seen == 0).for_each(|a| a.seen = now);
        let me = Self(Rc::new(Inner {
            data: RefCell::new(data),
            window: ring::Window::new(app, state),
            notifs,
            now: RefCell::default(),
            trying: RefCell::default(),
            turn: Cell::default(),
            call: Cell::default(),
            on_rang: RefCell::default(),
            tab: Cell::default(),
        }));
        {
            let weak = Rc::downgrade(&me.0);
            me.0.window.connect_answer(move |again| {
                if let Some(me) = weak.upgrade().map(Clock) {
                    me.answer(again, false);
                }
            });
        }
        me.look();
        me
    }

    pub fn connect_rang(&self, run: impl Fn() + 'static) {
        self.0.on_rang.borrow_mut().push(Rc::new(run));
    }

    fn rang(&self) {
        for run in self.0.on_rang.borrow().clone() {
            run();
        }
    }

    /// For the panel of the calendar.
    pub fn summary(&self) -> String {
        match self.next_alarm() {
            Some((at, a)) => format!("Alarma {} a las {}", times::until(at, Local::now()), a.time()),
            None => "Alarmas, temporizador, cronómetro y hora mundial".into(),
        }
    }

    fn change<T>(&self, how: impl FnOnce(&mut Data) -> T) -> T {
        let out = how(&mut self.0.data.borrow_mut());
        self.save();
        self.look();
        out
    }

    /// First beside it: with the disk full the old one stays.
    fn save(&self) {
        let (file, new) = (file(), file().with_extension("json.new"));
        let _ = file.parent().map(std::fs::create_dir_all);
        let Ok(text) = serde_json::to_string_pretty(&*self.0.data.borrow()) else { return };
        if std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &file)).is_err() {
            let _ = std::fs::remove_file(new);
        }
    }

    fn new_id(&self) -> u64 {
        let mut d = self.0.data.borrow_mut();
        d.last_id += 1;
        d.last_id
    }

    // ------------------------------------------------------------------ alarms

    pub fn alarms(&self) -> Vec<Alarm> {
        let mut all = self.0.data.borrow().alarms.clone();
        all.sort_by_key(|a| (a.hour, a.minute));
        all
    }

    /// Leaves it as it is given, on. Without number it is a new one.
    pub fn put_alarm(&self, mut alarm: Alarm) {
        if alarm.id == 0 {
            alarm.id = self.new_id();
        }
        (alarm.on, alarm.seen) = (true, Local::now().timestamp());
        self.change(|d| {
            d.later.retain(|l| l.alarm.id != alarm.id);
            match d.alarms.iter_mut().find(|a| a.id == alarm.id) {
                Some(a) => *a = alarm,
                None => d.alarms.push(alarm),
            }
        });
    }

    pub fn switch_alarm(&self, id: u64, on: bool) {
        self.change(|d| {
            d.later.retain(|l| l.alarm.id != id);
            if let Some(a) = d.alarms.iter_mut().find(|a| a.id == id) {
                (a.on, a.seen) = (on, Local::now().timestamp());
            }
        });
    }

    pub fn remove_alarm(&self, id: u64) {
        self.change(|d| {
            d.later.retain(|l| l.alarm.id != id);
            d.alarms.retain(|a| a.id != id);
        });
    }

    /// The next one that will sound, also if it was left for later.
    pub fn next_alarm(&self) -> Option<(DateTime<Local>, Alarm)> {
        let (d, now) = (self.0.data.borrow(), Local::now());
        let own = d.alarms.iter().filter(|a| a.on).filter_map(|a| Some((a.next(now)?, a.clone())));
        let later = d.later.iter().filter_map(|l| Some((Local.timestamp_opt(l.at, 0).earliest()?, l.alarm.clone())));
        own.chain(later).min_by_key(|(at, _)| *at)
    }

    /// From outside: "5:45 Despertar". Says when it will be.
    pub fn quick_alarm(&self, text: &str) {
        let Some((hour, minute, label)) = times::read(text) else {
            return self.tell("No entendí la hora", "Escríbela como 5:45 o 7:30 pm");
        };
        let alarm = Alarm { hour, minute, label, ..Default::default() };
        let when = alarm.next(Local::now()).map(|w| times::until(w, Local::now())).unwrap_or_default();
        self.tell(&format!("Alarma a las {}", alarm.time()), &format!("Suena {when}"));
        self.put_alarm(alarm);
        self.rang();
    }

    fn tell(&self, summary: &str, body: &str) {
        let notice = Notice { app_name: "Reloj".into(), icon: "alarm-symbolic".into(), summary: summary.into(), body: body.into(), transient: true, ..Default::default() };
        self.0.notifs.tell(notice, |_| {});
    }

    // ------------------------------------------------------------------ timers

    pub fn timers(&self) -> Vec<Timer> {
        self.0.data.borrow().timers.clone()
    }

    pub fn add_timer(&self, seconds: i64, label: &str) {
        let (id, total) = (self.new_id(), seconds.clamp(1, 360_000) * 1000);
        self.change(|d| d.timers.push(Timer { id, label: label.into(), total, ends: Some(now_ms() + total), left: total }));
    }

    pub fn change_timer(&self, id: u64, how: impl FnOnce(&mut Timer)) {
        self.change(|d| {
            if let Some(t) = d.timers.iter_mut().find(|t| t.id == id) {
                how(t);
            }
        });
    }

    pub fn remove_timer(&self, id: u64) {
        self.change(|d| d.timers.retain(|t| t.id != id));
    }

    pub fn stopwatch(&self) -> Stopwatch {
        self.0.data.borrow().stopwatch.clone()
    }

    pub fn change_stopwatch(&self, how: impl FnOnce(&mut Stopwatch)) {
        self.change(|d| how(&mut d.stopwatch));
    }

    pub fn cities(&self) -> Vec<String> {
        self.0.data.borrow().cities.clone()
    }

    pub fn change_cities(&self, how: impl FnOnce(&mut Vec<String>)) {
        self.change(|d| how(&mut d.cities));
    }

    /// Volume, whether it sounds everywhere and whether it grows little by little.
    pub fn sound(&self) -> (u32, bool, bool) {
        let d = self.0.data.borrow();
        (d.volume, d.everywhere, d.gently)
    }

    pub fn set_sound(&self, how: (u32, bool, bool)) {
        // Nothing of what is on screen depends on it
        {
            let mut d = self.0.data.borrow_mut();
            (d.volume, d.everywhere, d.gently) = how;
        }
        self.save();
    }

    fn how(&self, file: &str, lasts: Duration, gently: bool) -> sound::How {
        let (volume, everywhere, slowly) = self.sound();
        sound::How { file: file.into(), volume, everywhere, gently: gently && slowly, lasts }
    }

    /// Lets it be heard for a moment, or stops it.
    pub fn try_sound(&self, file: Option<&str>) {
        *self.0.trying.borrow_mut() = file.map(|f| sound::ring(self.how(f, Duration::from_secs(5), false)));
    }

    // ----------------------------------------------------------------- waiting

    /// Sounds what is due, and waits for what comes next. The clock of the wall may jump, and the computer
    /// may sleep, so it never waits for long without looking at it.
    fn look(&self) {
        let now = Local::now();
        let mut due: Vec<Call> = Vec::new();
        let mut missed: Vec<Alarm> = Vec::new();
        let mut next = i64::MAX;
        let changed = {
            let mut d = self.0.data.borrow_mut();
            let before = d.clone();
            for a in d.alarms.iter_mut().filter(|a| a.on) {
                let Some(from) = Local.timestamp_opt(a.seen, 0).earliest() else { continue };
                let Some(when) = a.next(from) else { continue };
                if when > now {
                    next = next.min(when.timestamp_millis());
                    continue;
                }
                if (now - when).num_seconds() < times::LATE {
                    due.push(Call::Alarm(a.clone(), 0));
                } else {
                    missed.push(a.clone());
                }
                a.seen = now.timestamp();
                a.on = a.days.contains(&true);
                if let Some(when) = a.next(now).filter(|_| a.on) {
                    next = next.min(when.timestamp_millis());
                }
            }
            for l in std::mem::take(&mut d.later) {
                if l.at > now.timestamp() {
                    next = next.min(l.at * 1000);
                    d.later.push(l);
                } else {
                    due.push(Call::Alarm(l.alarm, l.alone));
                }
            }
            for t in &mut d.timers {
                match t.ends {
                    Some(at) if at <= now.timestamp_millis() => {
                        (t.ends, t.left) = (None, t.total);
                        due.push(Call::Timer(t.clone()));
                    }
                    Some(at) => next = next.min(at),
                    None => {}
                }
            }
            *d != before
        };
        if changed {
            self.save();
        }
        for a in missed {
            self.tell(&format!("No sonó la alarma de las {}", a.time()), "El equipo estaba apagado o suspendido");
        }
        for call in due {
            self.sound_now(call);
        }
        let turn = self.0.turn.get().wrapping_add(1);
        self.0.turn.set(turn);
        let wait = (next.saturating_sub(now_ms())).clamp(5, 20_000) as u64;
        let weak = Rc::downgrade(&self.0);
        glib::timeout_add_local_once(Duration::from_millis(wait), move || {
            if let Some(me) = weak.upgrade().map(Clock).filter(|me| me.0.turn.get() == turn) {
                let before = me.0.call.get();
                me.look();
                if me.0.call.get() != before {
                    me.rang();
                }
            }
        });
    }

    fn sound_now(&self, call: Call) {
        // Another one that was sounding is left for later
        self.answer(true, true);
        let turn = self.0.call.get().wrapping_add(1);
        self.0.call.set(turn);
        let (title, label, file, snooze) = match &call {
            Call::Alarm(a, _) => (Local::now().format("%-H:%M").to_string(), if a.label.is_empty() { "Alarma".to_string() } else { a.label.clone() }, a.sound.clone(), a.snooze),
            Call::Timer(t) => (times::long(t.total / 1000), if t.label.is_empty() { "Se acabó el tiempo".to_string() } else { t.label.clone() }, String::new(), 0),
        };
        let ringing = sound::ring(self.how(&file, PATIENCE, matches!(call, Call::Alarm(..))));
        self.0.window.open(&title, &label, snooze);
        if let Call::Alarm(alarm, alone) = &call {
            self.0.data.borrow_mut().ringing = Some(Later { at: Local::now().timestamp(), alarm: alarm.clone(), alone: *alone });
            self.save();
        }
        *self.0.now.borrow_mut() = Some((call, ringing));
        let weak = Rc::downgrade(&self.0);
        glib::timeout_add_local_once(PATIENCE, move || {
            if let Some(me) = weak.upgrade().map(Clock).filter(|me| me.0.call.get() == turn) {
                me.answer(true, true);
            }
        });
    }

    /// Whoever hears it wants it again in a while, or not. `alone` if nobody has said anything.
    fn answer(&self, again: bool, alone: bool) {
        let Some((call, ringing)) = self.0.now.take() else { return };
        drop(ringing);
        self.0.window.close();
        if self.0.data.borrow_mut().ringing.take().is_some() {
            self.save();
        }
        if let Call::Alarm(alarm, times) = call {
            let times = if alone { times + 1 } else { 0 };
            if again && alarm.snooze > 0 && times <= INSIST {
                let at = Local::now().timestamp() + alarm.snooze as i64 * 60;
                self.change(|d| d.later.push(Later { at, alarm, alone: times }));
            } else if alone {
                self.tell(&format!("Nadie apagó la alarma de las {}", alarm.time()), &alarm.label);
            }
        }
    }
}

/// Puts it among the applications.
pub fn install() {
    let Some(data) = dirs::data_dir() else { return };
    let text = "[Desktop Entry]\nType=Application\nName=Reloj\nGenericName=Alarmas y temporizador\nComment=Alarmas, temporizador, cronómetro y hora mundial\n\
                Exec=gapplication action dev.obed.MiauShell panel \"'clock'\"\nIcon=preferences-system-time\nTerminal=false\nCategories=Utility;\n\
                Keywords=alarma;despertador;temporizador;cronómetro;hora;reloj;timer;clock;alarm;\n";
    crate::photos::put(data.join("applications/dev.obed.MiauReloj.desktop"), text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_can_be_read() {
        let d = Data { alarms: vec![Alarm { id: 3, hour: 5, minute: 45, ..Default::default() }], last_id: 3, ..Default::default() };
        let text = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Data>(&text).unwrap(), d);
        let little: Data = serde_json::from_str(r#"{"alarms":[{"hour":6}]}"#).unwrap();
        assert!(little.alarms[0].on && little.everywhere && little.volume == 85);
    }

    #[test]
    fn a_timer_that_is_paused_does_not_run() {
        let t = Timer { total: 5000, left: 3000, ..Default::default() };
        assert_eq!(t.left(), 3000);
        assert_eq!(Timer { ends: Some(now_ms() - 10), ..t.clone() }.left(), 0);
        assert!((1..=2000).contains(&Timer { ends: Some(now_ms() + 2000), ..t }.left()));
        let s = Stopwatch { before: 700, since: Some(now_ms() - 300), ..Default::default() };
        assert!((1000..1400).contains(&s.time()));
    }
}
