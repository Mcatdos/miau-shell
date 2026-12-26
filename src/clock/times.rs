//! When each thing is due. Only sums with dates: nothing here waits or sounds.

use chrono::{DateTime, Datelike, Days, Duration, Local, NaiveTime, Offset, TimeZone};
use serde::{Deserialize, Serialize};

/// An alarm that nobody heard is worth sounding only for a while after its time.
pub const LATE: i64 = 15 * 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alarm {
    pub id: u64,
    pub hour: u32,
    pub minute: u32,
    /// From Monday. None of them is only once.
    pub days: [bool; 7],
    pub label: String,
    /// File of its sound, or empty for the usual one.
    pub sound: String,
    /// Minutes, or 0 not to offer it.
    pub snooze: u32,
    pub on: bool,
    /// Seconds since 1970 until which it has already been looked at.
    pub seen: i64,
}

impl Default for Alarm {
    fn default() -> Self {
        Self { id: 0, hour: 7, minute: 0, days: [false; 7], label: String::new(), sound: String::new(), snooze: 5, on: true, seen: 0 }
    }
}

impl Alarm {
    /// The first time it sounds after `from`, whether it is on or not.
    pub fn next(&self, from: DateTime<Local>) -> Option<DateTime<Local>> {
        let at = NaiveTime::from_hms_opt(self.hour, self.minute, 0)?;
        (0..=8).find_map(|n| {
            let day = from.date_naive() + Days::new(n);
            if self.days.contains(&true) && !self.days[day.weekday().num_days_from_monday() as usize] {
                return None;
            }
            // An hour that does not exist because the clocks change: the one after
            let when = Local.from_local_datetime(&day.and_time(at)).earliest().or_else(|| Local.from_local_datetime(&(day.and_time(at) + Duration::hours(1))).earliest())?;
            (when > from).then_some(when)
        })
    }

    pub fn time(&self) -> String {
        format!("{}:{:02}", self.hour, self.minute)
    }

    /// "Una vez", "Todos los días", "Lunes a viernes", "lun, mié".
    pub fn repeats(&self) -> String {
        match self.days {
            d if !d.contains(&true) => "Una vez".into(),
            [true, true, true, true, true, true, true] => "Todos los días".into(),
            [true, true, true, true, true, false, false] => "Lunes a viernes".into(),
            [false, false, false, false, false, true, true] => "Fin de semana".into(),
            d => ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"].iter().zip(d).filter(|(_, on)| *on).map(|(n, _)| *n).collect::<Vec<_>>().join(", "),
        }
    }
}

/// "en 4 h 30 min", "en 2 días".
pub fn until(when: DateTime<Local>, now: DateTime<Local>) -> String {
    // The minute that has begun counts
    let minutes = ((when - now).num_seconds() + 59) / 60;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, 0 | 1) => "en 1 min".into(),
        (0, 0, m) => format!("en {m} min"),
        (0, h, 0) => format!("en {h} h"),
        (0, h, m) => format!("en {h} h {m} min"),
        (1, 0, _) => "en 1 día".into(),
        (1, h, _) => format!("en 1 día y {h} h"),
        (d, ..) => format!("en {d} días"),
    }
}

/// "7", "7:45", "07.45", "7:45 pm", with a name after if there is one.
pub fn read(text: &str) -> Option<(u32, u32, String)> {
    let text = text.trim();
    let end = text.find(|c: char| !c.is_ascii_digit() && c != ':' && c != '.').unwrap_or(text.len());
    let (time, rest) = text.split_at(end);
    let (h, m) = time.split_once([':', '.']).unwrap_or((time, "0"));
    let (mut h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    let mut rest = rest.trim();
    for (half, after) in [("am", false), ("pm", true), ("a. m.", false), ("p. m.", true)] {
        if rest.get(..half.len()).is_some_and(|r| r.eq_ignore_ascii_case(half)) && (1..=12).contains(&h) {
            h = h % 12 + if after { 12 } else { 0 };
            rest = rest[half.len()..].trim();
            break;
        }
    }
    (h < 24 && m < 60).then(|| (h, m, rest.to_string()))
}

/// "1:05:09", "5:09".
pub fn long(seconds: i64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// "5:09.31"
pub fn exact(ms: i64) -> String {
    format!("{}.{:02}", long(ms / 1000), ms % 1000 / 10)
}

/// Time in another place, and how it is with respect to here: "+7 h", "mañana, +13 h".
pub fn there(zone: &str) -> Option<(String, String)> {
    // One that does not exist would be taken for the one of Greenwich
    if zone.contains("..") || !std::path::Path::new("/usr/share/zoneinfo").join(zone).is_file() {
        return None;
    }
    let tz = gtk4::glib::TimeZone::new(Some(zone));
    let at = gtk4::glib::DateTime::now(&tz).ok()?;
    let here = Local::now();
    let apart = at.utc_offset().as_seconds() - here.offset().fix().local_minus_utc() as i64;
    let day = match (at.day_of_month() as i64 - here.day() as i64).signum() * if at.month() as u32 == here.month() { 1 } else { -1 } {
        1 => "mañana",
        -1 => "ayer",
        _ => "hoy",
    };
    Some((format!("{}:{:02}", at.hour(), at.minute()), format!("{day}, {}", apart_text(apart))))
}

fn apart_text(seconds: i64) -> String {
    let (sign, m) = (if seconds < 0 { "−" } else { "+" }, seconds.abs() / 60);
    match (m / 60, m % 60) {
        (0, 0) => "misma hora".into(),
        (h, 0) => format!("{sign}{h} h"),
        (h, m) => format!("{sign}{h}:{m:02} h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(d: u32, h: u32, m: u32) -> DateTime<Local> {
        // Saturday 26 of December of 2026
        Local.with_ymd_and_hms(2026, 12, d, h, m, 0).unwrap()
    }

    #[test]
    fn when_it_sounds() {
        let once = Alarm { hour: 5, minute: 45, ..Default::default() };
        assert_eq!(once.next(at(26, 1, 40)), Some(at(26, 5, 45)));
        assert_eq!(once.next(at(26, 5, 45)), Some(at(27, 5, 45)), "not twice in the same minute");
        let monday = Alarm { days: [true, false, false, false, false, false, false], ..once.clone() };
        assert_eq!(monday.next(at(26, 1, 40)), Some(at(28, 5, 45)));
        assert_eq!(monday.next(at(28, 6, 0)).map(|d| d.day()), Some(4));
        assert_eq!((once.time(), once.repeats(), monday.repeats()), ("5:45".into(), "Una vez".into(), "lun".into()));
    }

    #[test]
    fn how_long_is_left() {
        assert_eq!(until(at(26, 5, 45), at(26, 1, 15)), "en 4 h 30 min");
        assert_eq!(until(at(26, 5, 45), at(26, 5, 44)), "en 1 min");
        assert_eq!(until(at(27, 6, 0), at(26, 1, 0)), "en 1 día y 5 h");
        assert_eq!(until(at(29, 6, 0), at(26, 1, 0)), "en 3 días");
    }

    #[test]
    fn times_as_people_write_them() {
        assert_eq!(read("5:45"), Some((5, 45, String::new())));
        assert_eq!(read(" 05.45 Despertar "), Some((5, 45, "Despertar".into())));
        assert_eq!(read("7 pm Cena"), Some((19, 0, "Cena".into())));
        assert_eq!(read("12:30 AM"), Some((0, 30, String::new())));
        for bad in ["25:00", "7:61", "mañana", ""] {
            assert_eq!(read(bad), None, "{bad}");
        }
    }

    #[test]
    fn numbers_of_a_clock() {
        assert_eq!((long(9), long(309), long(3909)), ("0:09".into(), "5:09".into(), "1:05:09".into()));
        assert_eq!(exact(61_239), "1:01.23");
        assert_eq!((apart_text(0), apart_text(25_200), apart_text(-12_600)), ("misma hora".into(), "+7 h".into(), "−3:30 h".into()));
    }
}
