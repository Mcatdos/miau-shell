//! The month that opens from the clock.

use crate::ui;
use chrono::{Datelike, Days, Local, Months, NaiveDate};
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

const MONTHS: [&str; 12] = [
    "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre",
    "diciembre",
];
const DAYS: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];

/// "miércoles 24 de diciembre"
pub fn long_date(d: NaiveDate) -> String {
    format!("{} {} de {}", DAYS[d.weekday().num_days_from_monday() as usize], d.day(), MONTHS[d.month0() as usize])
}

pub fn short_day(day: chrono::Weekday) -> &'static str {
    ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"][day.num_days_from_monday() as usize]
}

fn capitalized(text: &str) -> String {
    let mut c = text.chars();
    c.next().map_or_else(String::new, |first| first.to_uppercase().chain(c).collect())
}

/// How far a day is from today, in words.
fn distance(day: NaiveDate, today: NaiveDate) -> String {
    match (day - today).num_days() {
        0 => "hoy".into(),
        1 => "mañana".into(),
        -1 => "ayer".into(),
        n if n > 0 => format!("en {n} días"),
        n => format!("hace {} días", -n),
    }
}

/// The six weeks shown for the month of `first`, from Monday.
fn weeks(first: NaiveDate) -> Vec<NaiveDate> {
    let start = first - Days::new(first.weekday().num_days_from_monday() as u64);
    (0..42).map(|i| start + Days::new(i)).collect()
}

struct Calendar {
    today: NaiveDate,
    /// First day of the month on screen.
    month: Cell<NaiveDate>,
    picked: Cell<NaiveDate>,
    name: gtk4::Label,
    detail: gtk4::Label,
    cells: Vec<gtk4::Button>,
}

pub fn build(body: &gtk4::Box, weather: &gtk4::Box) {
    let today = Local::now().date_naive();
    let (head, detail) = ui::header(&capitalized(&long_date(today)), "");
    detail.set_visible(true);
    body.append(&head);

    let bar = ui::hbox(2);
    bar.add_css_class("cal-bar");
    let name = ui::label("", "p-name");
    name.set_hexpand(true);
    let back = ui::icon_button("go-previous-symbolic", "Mes anterior");
    let now = ui::text_button("Hoy");
    let next = ui::icon_button("go-next-symbolic", "Mes siguiente");
    bar.append(&name);
    for b in [&back, &now, &next] {
        bar.append(b);
    }
    body.append(&bar);

    let grid = gtk4::Grid::new();
    grid.add_css_class("cal-grid");
    grid.set_column_homogeneous(true);
    grid.set_row_homogeneous(true);
    for (i, day) in DAYS.iter().enumerate() {
        let l = gtk4::Label::new(Some(&day.chars().take(2).collect::<String>()));
        l.add_css_class("cal-weekday");
        grid.attach(&l, i as i32, 0, 1, 1);
    }
    let cells: Vec<_> = (0..42)
        .map(|i| {
            let b = gtk4::Button::with_label("");
            b.add_css_class("cal-day");
            grid.attach(&b, i % 7, i / 7 + 1, 1, 1);
            b
        })
        .collect();
    body.append(&grid);

    let first = today.with_day(1).unwrap_or(today);
    let cal = Rc::new(Calendar { today, month: Cell::new(first), picked: Cell::new(today), name, detail, cells });
    // Weak everywhere: the buttons are inside of what they would hold
    for (i, b) in cal.cells.iter().enumerate() {
        let me = Rc::downgrade(&cal);
        b.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.picked.set(weeks(me.month.get())[i]);
                me.draw();
            }
        });
    }
    for (b, by) in [(back, -1), (next, 1)] {
        let me = Rc::downgrade(&cal);
        b.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.turn(by);
            }
        });
    }
    {
        let me = Rc::downgrade(&cal);
        now.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.month.set(first);
                me.picked.set(today);
                me.draw();
            }
        });
    }
    let wheel = gtk4::EventControllerScroll::new(
        gtk4::EventControllerScrollFlags::VERTICAL | gtk4::EventControllerScrollFlags::DISCRETE,
    );
    cal.draw();
    // The grid keeps the calendar alive for as long as it is on screen
    wheel.connect_scroll(move |_, _, dy| {
        cal.turn(if dy > 0.0 { 1 } else { -1 });
        glib::Propagation::Stop
    });
    grid.add_controller(wheel);
    body.append(weather);
}

impl Calendar {
    fn turn(&self, months: i32) {
        let by = Months::new(months.unsigned_abs());
        let at = self.month.get();
        let to = if months < 0 { at.checked_sub_months(by) } else { at.checked_add_months(by) };
        self.month.set(to.unwrap_or(at));
        self.draw();
    }

    fn draw(&self) {
        let (month, picked) = (self.month.get(), self.picked.get());
        self.name.set_text(&format!("{} de {}", capitalized(MONTHS[month.month0() as usize]), month.year()));
        let when = distance(picked, self.today);
        self.detail.set_text(&if picked == self.today {
            format!("Semana {} · día {} del año", picked.iso_week().week(), picked.ordinal())
        } else {
            format!("{} de {}: {when}", capitalized(&long_date(picked)), picked.year())
        });
        for (b, day) in self.cells.iter().zip(weeks(month)) {
            b.set_label(&day.day().to_string());
            for (class, on) in [
                ("cal-other", day.month() != month.month()),
                ("cal-today", day == self.today),
                ("cal-picked", day == picked && day != self.today),
            ] {
                if on {
                    b.add_css_class(class);
                } else {
                    b.remove_css_class(class);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn months_start_on_monday_and_fit_in_six_weeks() {
        for (y, m) in [(2026, 12), (2027, 2), (2027, 8), (2028, 2)] {
            let shown = weeks(day(y, m, 1));
            assert_eq!(shown[0].weekday(), chrono::Weekday::Mon);
            let last = day(y, m, 1) + Months::new(1) - Days::new(1);
            assert!(shown.contains(&day(y, m, 1)) && shown.contains(&last), "{y}-{m}");
        }
    }

    #[test]
    fn dates_in_words() {
        let today = day(2026, 12, 24);
        assert_eq!(long_date(today), "jueves 24 de diciembre");
        assert_eq!(distance(day(2027, 1, 1), today), "en 8 días");
        assert_eq!(distance(day(2026, 12, 23), today), "ayer");
        assert_eq!(capitalized("ñu"), "Ñu");
    }
}
