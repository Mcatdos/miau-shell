//! Weather of the city the user chooses, from Open-Meteo (free, without an account). Nothing is asked
//! until there is one.

use crate::state::SharedState;
use crate::ui;
use chrono::{Datelike, NaiveDate};
use gtk4::glib;
use gtk4::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct City {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub now: i32,
    pub feels: i32,
    code: u32,
    day: bool,
    /// Date, kind of weather, lowest and highest.
    pub days: Vec<(NaiveDate, u32, i32, i32)>,
}

/// How long an answer is good for.
const FRESH: Duration = Duration::from_secs(20 * 60);

thread_local! {
    static LAST: RefCell<Option<(City, Instant, Weather)>> = const { RefCell::new(None) };
}

fn download(url: &str) -> Option<Value> {
    let out = Command::new("curl")
        .args(["--silent", "--fail", "--max-time", "12", "--user-agent", "miau-shell", url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    serde_json::from_slice(&out.stdout).ok()
}

fn cities(text: &str) -> Vec<(City, String)> {
    let name = glib::Uri::escape_string(text, None, false);
    let url = format!("https://geocoding-api.open-meteo.com/v1/search?name={name}&count=6&language=es&format=json");
    download(&url).map(|v| parse_cities(&v)).unwrap_or_default()
}

/// Each city with the state and the country it is in.
fn parse_cities(v: &Value) -> Vec<(City, String)> {
    let list = v["results"].as_array().into_iter().flatten();
    list.filter_map(|c| {
        let place: Vec<&str> = [&c["admin1"], &c["country"]].into_iter().filter_map(|p| p.as_str()).collect();
        let city = City {
            name: c["name"].as_str()?.to_string(),
            latitude: c["latitude"].as_f64()?,
            longitude: c["longitude"].as_f64()?,
        };
        Some((city, place.join(", ")))
    })
    .collect()
}

fn parse_weather(v: &Value) -> Option<Weather> {
    let round = |v: &Value| v.as_f64().map(|n| n.round() as i32);
    let (now, daily) = (&v["current"], &v["daily"]);
    let days = daily["time"].as_array()?.iter().enumerate().filter_map(|(i, d)| {
        Some((
            d.as_str()?.parse().ok()?,
            daily["weather_code"][i].as_u64()? as u32,
            round(&daily["temperature_2m_min"][i])?,
            round(&daily["temperature_2m_max"][i])?,
        ))
    });
    Some(Weather {
        now: round(&now["temperature_2m"])?,
        feels: round(&now["apparent_temperature"])?,
        code: now["weather_code"].as_u64()? as u32,
        day: now["is_day"].as_u64() != Some(0),
        days: days.collect(),
    })
}

/// Icon and words for each code of the World Meteorological Organization.
fn describe(code: u32, day: bool) -> (&'static str, &'static str) {
    match (code, day) {
        (0, true) => ("weather-clear", "Despejado"),
        (0, false) => ("weather-clear-night", "Despejado"),
        (1, true) => ("weather-few-clouds", "Casi despejado"),
        (1, false) => ("weather-few-clouds-night", "Casi despejado"),
        (2, true) => ("weather-clouds", "Parcialmente nublado"),
        (2, false) => ("weather-clouds-night", "Parcialmente nublado"),
        (3, _) => ("weather-many-clouds", "Nublado"),
        (45 | 48, _) => ("weather-fog", "Niebla"),
        (51..=57, _) => ("weather-showers-scattered", "Llovizna"),
        (61 | 63 | 66, _) => ("weather-showers", "Lluvia"),
        (65 | 67, _) => ("weather-showers", "Lluvia fuerte"),
        (71..=77 | 85 | 86, _) => ("weather-snow", "Nieve"),
        (80..=82, _) => ("weather-showers", "Chubascos"),
        (95..=99, _) => ("weather-storm", "Tormenta"),
        _ => ("weather-none-available", "Sin datos"),
    }
}

impl Weather {
    pub fn icon(&self) -> &'static str {
        describe(self.code, self.day).0
    }

    pub fn words(&self) -> &'static str {
        describe(self.code, self.day).1
    }
}

/// The last known weather of the city, asking for it again if it is old.
pub async fn read(city: City) -> Option<Weather> {
    let known = LAST.with_borrow(|l| l.clone().filter(|(c, ..)| *c == city));
    if let Some((_, _, w)) = known.as_ref().filter(|(_, when, _)| when.elapsed() < FRESH) {
        return Some(w.clone());
    }
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.2}&longitude={:.2}\
         &current=temperature_2m,apparent_temperature,weather_code,is_day\
         &daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=5",
        city.latitude, city.longitude
    );
    let answer = gtk4::gio::spawn_blocking(move || download(&url).as_ref().and_then(parse_weather)).await.ok()?;
    match answer {
        Some(w) => {
            LAST.set(Some((city, Instant::now(), w.clone())));
            Some(w)
        }
        // Without internet, an old one is better than nothing
        None => known.map(|(_, _, w)| w),
    }
}

/// The part of the calendar panel with the weather. `refit` is called when its size changes.
pub fn card(state: &SharedState, refit: Rc<dyn Fn()>) -> gtk4::Box {
    let root = ui::vbox(0);
    fill(&root, state.clone(), refit);
    root
}

fn fill(root: &gtk4::Box, state: SharedState, refit: Rc<dyn Fn()>) {
    ui::clear(root);
    let Some(city) = state.borrow().config.weather_city.clone() else {
        choose_city(root, state, refit);
        return;
    };
    let line = ui::hbox(6);
    line.add_css_class("p-card");
    line.set_margin_top(12);
    line.set_margin_bottom(0);
    root.append(&line);
    let change = {
        let (root, state, refit) = (root.downgrade(), state.clone(), refit.clone());
        let b = ui::icon_button("document-edit-symbolic", "Cambiar de ciudad");
        b.connect_clicked(move |_| {
            // Later: this button is inside of what goes away
            let (root, state, refit) = (root.clone(), state.clone(), refit.clone());
            glib::idle_add_local_once(move || {
                if let Some(root) = root.upgrade() {
                    ui::clear(&root);
                    choose_city(&root, state, refit.clone());
                    refit();
                }
            });
        });
        b
    };
    line.append(&ui::row(None, &city.name, "Consultando el clima…"));
    line.append(&change);
    let (root, line) = (root.downgrade(), line.downgrade());
    glib::spawn_future_local(async move {
        let weather = read(city.clone()).await;
        let (Some(root), Some(line)) = (root.upgrade(), line.upgrade()) else {
            return;
        };
        if let Some(old) = line.first_child() {
            line.remove(&old);
        }
        let Some(w) = weather else {
            line.prepend(&ui::row(None, &city.name, "No se pudo consultar el clima"));
            return;
        };
        let detail = format!("{} · se siente de {}°", w.words(), w.feels);
        let icon = crate::icons::make_themed_icon(w.icon(), 32);
        line.prepend(&ui::row(Some(&icon), &format!("{}° en {}", w.now, city.name), &detail));
        let days = ui::hbox(2);
        days.set_homogeneous(true);
        days.set_margin_top(6);
        for (date, code, low, high) in w.days.iter().skip(1).take(4) {
            let day = ui::vbox(2);
            let name = gtk4::Label::new(Some(crate::calendar::short_day(date.weekday())));
            name.add_css_class("p-detail");
            day.append(&name);
            day.append(&crate::icons::make_themed_icon(describe(*code, true).0, 24));
            let range = gtk4::Label::new(Some(&format!("{high}° {low}°")));
            range.add_css_class("p-detail");
            day.append(&range);
            day.set_tooltip_text(Some(describe(*code, true).1));
            days.append(&day);
        }
        root.append(&days);
        refit();
    });
}

fn choose_city(root: &gtk4::Box, state: SharedState, refit: Rc<dyn Fn()>) {
    root.append(&ui::section("Clima"));
    let entry = gtk4::Entry::new();
    entry.add_css_class("p-entry");
    entry.set_margin_start(8);
    entry.set_margin_end(8);
    entry.set_placeholder_text(Some("Escribe tu ciudad y pulsa Enter"));
    root.append(&entry);
    let results = ui::vbox(0);
    root.append(&results);
    let root = root.downgrade();
    entry.connect_activate(move |e| {
        let text = e.text().trim().to_string();
        if text.is_empty() {
            return;
        }
        ui::clear(&results);
        results.append(&ui::empty("Buscando…"));
        refit();
        let (root, results, state, refit) = (root.clone(), results.clone(), state.clone(), refit.clone());
        ui::background(
            move || cities(&text),
            move |found| {
                ui::clear(&results);
                if found.is_empty() {
                    results.append(&ui::empty("No la encontré. Prueba con otra cercana, o revisa tu conexión."));
                }
                for (city, place) in found {
                    let b = ui::row_button(&ui::row(None, &city.name, &place));
                    let (root, state, refit) = (root.clone(), state.clone(), refit.clone());
                    b.connect_clicked(move |_| {
                        {
                            let mut s = state.borrow_mut();
                            s.config.weather_city = Some(city.clone());
                            s.config.save();
                        }
                        crate::state::notify_weather_change(&state);
                        let (root, state, refit) = (root.clone(), state.clone(), refit.clone());
                        glib::idle_add_local_once(move || {
                            if let Some(root) = root.upgrade() {
                                fill(&root, state, refit.clone());
                                refit();
                            }
                        });
                    });
                    results.append(&b);
                }
                refit();
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_of_the_service() {
        let v = serde_json::json!({
            "current": {"temperature_2m": 21.6, "apparent_temperature": 20.4, "weather_code": 2, "is_day": 0},
            "daily": {"time": ["2026-12-24", "2026-12-25"], "weather_code": [2, 61],
                      "temperature_2m_max": [25.5, 19.0], "temperature_2m_min": [9.4, -0.4]}
        });
        let w = parse_weather(&v).unwrap();
        assert_eq!((w.now, w.feels, w.icon(), w.words()), (22, 20, "weather-clouds-night", "Parcialmente nublado"));
        assert_eq!(w.days[1], (NaiveDate::from_ymd_opt(2026, 12, 25).unwrap(), 61, 0, 19));
        assert_eq!(parse_weather(&serde_json::json!({"error": true})), None);
        let c = parse_cities(&serde_json::json!({"results": [
            {"name": "Madrid", "latitude": 40.4, "longitude": -3.7, "admin1": "Madrid", "country": "España"}, {"name": "x"}
        ]}));
        assert_eq!((c.len(), c[0].0.name.as_str(), c[0].1.as_str()), (1, "Madrid", "Madrid, España"));
    }
}
