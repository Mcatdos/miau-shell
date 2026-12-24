//! How the screens are arranged: only one, the same picture in both, or one beside the other. KDE's own
//! tool applies it, so System Settings sees the same.

use crate::notifications::{Notice, NotificationCenter};
use crate::ui;
use gtk4::glib;
use serde_json::Value;
use std::cell::Cell;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub name: String,
    id: i64,
    pub enabled: bool,
    pos: (i64, i64),
    size: (i64, i64),
    scale: f64,
    mode: String,
    priority: i64,
    /// Identifier of the one it copies.
    copies: i64,
}

impl Screen {
    fn is_inside(&self) -> bool {
        ["eDP", "LVDS", "DSI"].iter().any(|k| self.name.starts_with(k))
    }

    /// Name for people.
    pub fn label(&self) -> String {
        if self.is_inside() {
            "Portátil".into()
        } else {
            format!("Externa ({})", self.name)
        }
    }

    fn width(&self) -> i64 {
        (self.size.0 as f64 / self.scale.max(0.25)).round() as i64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    OnlyFirst,
    Same,
    /// The second one to the right of the first.
    Right,
    Left,
    OnlySecond,
}

impl Layout {
    pub const ALL: [Self; 5] = [Self::OnlyFirst, Self::Same, Self::Right, Self::Left, Self::OnlySecond];
}

fn parse(v: &Value) -> Vec<Screen> {
    let mut list: Vec<Screen> = v["outputs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o["connected"].as_bool() == Some(true))
        .filter_map(|o| {
            let whole = |v: &Value| v.as_i64().unwrap_or(0);
            Some(Screen {
                name: o["name"].as_str()?.to_string(),
                id: whole(&o["id"]),
                enabled: o["enabled"].as_bool()?,
                pos: (whole(&o["pos"]["x"]), whole(&o["pos"]["y"])),
                size: (whole(&o["size"]["width"]), whole(&o["size"]["height"])),
                scale: o["scale"].as_f64().unwrap_or(1.0),
                mode: o["currentModeId"].as_str().unwrap_or_default().to_string(),
                priority: whole(&o["priority"]),
                copies: whole(&o["replicationSource"]),
            })
        })
        .collect();
    // The one of the laptop first
    list.sort_by_key(|s| (!s.is_inside(), s.name.clone()));
    list
}

/// The connected screens, the one of the laptop first.
pub fn read() -> Vec<Screen> {
    let out = Command::new("kscreen-doctor").arg("-j").stdin(Stdio::null()).stderr(Stdio::null()).output();
    let text = out.map(|o| o.stdout).unwrap_or_default();
    parse(&serde_json::from_slice(&text).unwrap_or_default())
}

/// How they are now, if it is one of the ways offered here.
pub fn current(list: &[Screen]) -> Option<Layout> {
    let [a, b, ..] = list else {
        return None;
    };
    Some(match (a.enabled, b.enabled) {
        (true, false) => Layout::OnlyFirst,
        (false, true) => Layout::OnlySecond,
        (true, true) if a.copies != 0 || b.copies != 0 || a.pos == b.pos => Layout::Same,
        (true, true) if b.pos.0 >= a.pos.0 + a.width() => Layout::Right,
        (true, true) if a.pos.0 >= b.pos.0 + b.width() => Layout::Left,
        _ => return None,
    })
}

/// Orders for `kscreen-doctor`.
fn orders(list: &[Screen], layout: Layout) -> Vec<String> {
    let [a, b, ..] = list else {
        return Vec::new();
    };
    let set = |s: &Screen, what: String| format!("output.{}.{what}", s.name);
    let at = |s: &Screen, x: i64| set(s, format!("position.{x},0"));
    let (on, off, alone) = ("enable".to_string(), "disable".to_string(), "mirror.none".to_string());
    match layout {
        Layout::OnlyFirst => vec![set(a, on), set(a, alone), at(a, 0), set(b, off)],
        Layout::OnlySecond => vec![set(b, on), set(b, alone), at(b, 0), set(a, off)],
        Layout::Same => vec![set(a, on.clone()), set(a, alone), at(a, 0), set(b, on), set(b, format!("mirror.{}", a.name))],
        Layout::Right | Layout::Left => {
            let (first, second) = if layout == Layout::Right { (a, b) } else { (b, a) };
            let mut o = Vec::new();
            for s in [a, b] {
                o.extend([set(s, on.clone()), set(s, alone.clone())]);
            }
            o.extend([at(first, 0), at(second, first.width())]);
            o
        }
    }
}

/// Orders to leave everything as it was.
fn back(list: &[Screen]) -> Vec<String> {
    let mut o = Vec::new();
    // First the ones that stay on: there must always be one
    let (on, off): (Vec<_>, Vec<_>) = list.iter().partition(|s| s.enabled);
    for s in on {
        let name = format!("output.{}", s.name);
        let source = list.iter().find(|m| m.id == s.copies && s.copies != 0).map_or("none", |m| m.name.as_str());
        o.push(format!("{name}.enable"));
        o.push(format!("{name}.mode.{}", s.mode));
        o.push(format!("{name}.scale.{}", s.scale));
        o.push(format!("{name}.mirror.{source}"));
        o.push(format!("{name}.position.{},{}", s.pos.0, s.pos.1));
        o.push(format!("{name}.priority.{}", s.priority));
    }
    o.extend(off.iter().map(|s| format!("output.{}.disable", s.name)));
    o
}

fn run(orders: Vec<String>) {
    std::thread::spawn(move || {
        let _ = Command::new("kscreen-doctor")
            .args(&orders)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

/// Changes the arrangement, and goes back by itself if the user does not say that it looks fine: the
/// screen that stays on may be one that shows nothing.
pub fn apply(list: Vec<Screen>, layout: Layout, notifs: &NotificationCenter) {
    if list.len() < 2 || current(&list) == Some(layout) {
        return;
    }
    run(orders(&list, layout));
    let answered = Rc::new(Cell::new(false));
    let notifs = notifs.clone();
    glib::timeout_add_local_once(Duration::from_millis(1800), move || {
        let undo = back(&list);
        let notice = Notice {
            app_name: "Pantallas".into(),
            icon: "preferences-desktop-display".into(),
            summary: "¿Se ve bien así?".into(),
            body: "Si no respondes, en 15 segundos vuelve a como estaba.".into(),
            actions: vec![("keep".into(), "Conservar".into()), ("undo".into(), "Volver".into())],
            critical: true,
            transient: true,
            ..Default::default()
        };
        let id = {
            let (answered, undo) = (answered.clone(), undo.clone());
            notifs.tell(notice, move |action| {
                if !answered.replace(true) && action == "undo" {
                    run(undo.clone());
                }
            })
        };
        glib::timeout_add_seconds_local_once(15, move || {
            if !answered.replace(true) {
                run(undo);
                notifs.remove(id);
            }
        });
    });
}

/// Text and icon of each arrangement, for these screens.
pub fn choices(list: &[Screen]) -> Vec<(Layout, &'static str, String)> {
    let [a, b, ..] = list else {
        return Vec::new();
    };
    let one = |s: &Screen| if s.is_inside() { "Solo esta".to_string() } else { "Solo externa".into() };
    Layout::ALL
        .into_iter()
        .map(|l| match l {
            Layout::OnlyFirst => (l, "computer-symbolic", one(a)),
            Layout::Same => (l, "edit-copy-symbolic", "Duplicar".into()),
            Layout::Right => (l, "go-next-symbolic", "A la derecha".into()),
            Layout::Left => (l, "go-previous-symbolic", "A la izquierda".into()),
            Layout::OnlySecond => (l, "video-display-symbolic", if a.is_inside() { "Solo externa".into() } else { b.name.clone() }),
        })
        .collect()
}

pub fn summary(list: &[Screen]) -> &'static str {
    match (list.len(), current(list)) {
        (0 | 1, _) => "Una pantalla",
        (_, Some(Layout::Same)) => "Duplicadas",
        (_, Some(Layout::Right | Layout::Left)) | (_, None) => "Una junto a la otra",
        (_, Some(_)) => "Solo una encendida",
    }
}

/// One line for each screen.
pub fn rows(list: &[Screen]) -> gtk4::Box {
    use gtk4::prelude::*;
    let v = ui::vbox(0);
    for s in list {
        let icon = if s.is_inside() { "computer-symbolic" } else { "video-display-symbolic" };
        let detail = if s.enabled { format!("{} × {}", s.size.0, s.size.1) } else { "Apagada".into() };
        let row = ui::row(Some(&ui::icon(icon, 18)), &s.label(), &detail);
        row.add_css_class("p-block");
        v.append(&row);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two(second: Value) -> Vec<Screen> {
        let mut b = serde_json::json!({
            "name": "HDMI-A-1", "id": 1, "connected": true, "enabled": true, "pos": {"x": 1366, "y": 0},
            "size": {"width": 1360, "height": 768}, "scale": 1, "currentModeId": "1", "priority": 1, "replicationSource": 0
        });
        for (k, v) in second.as_object().unwrap() {
            b[k] = v.clone();
        }
        parse(&serde_json::json!({"outputs": [b, {
            "name": "eDP-1", "id": 2, "connected": true, "enabled": true, "pos": {"x": 0, "y": 0},
            "size": {"width": 1366, "height": 768}, "scale": 1, "currentModeId": "41", "priority": 2, "replicationSource": 0
        }, {"name": "DP-1", "connected": false, "enabled": false}]}))
    }

    #[test]
    fn arrangements_are_recognized() {
        let now = two(serde_json::json!({}));
        assert_eq!((now.len(), now[0].name.as_str(), current(&now)), (2, "eDP-1", Some(Layout::Right)));
        assert_eq!(current(&two(serde_json::json!({"enabled": false}))), Some(Layout::OnlyFirst));
        assert_eq!(current(&two(serde_json::json!({"replicationSource": 2}))), Some(Layout::Same));
        assert_eq!(current(&two(serde_json::json!({"pos": {"x": -1360, "y": 0}}))), Some(Layout::Left));
    }

    #[test]
    fn orders_and_the_way_back() {
        let now = two(serde_json::json!({}));
        let left = orders(&now, Layout::Left).join(" ");
        assert!(left.ends_with("output.HDMI-A-1.position.0,0 output.eDP-1.position.1360,0"), "{left}");
        assert!(orders(&now, Layout::Same).contains(&"output.HDMI-A-1.mirror.eDP-1".to_string()));
        assert_eq!(orders(&now, Layout::OnlyFirst).last().unwrap(), "output.HDMI-A-1.disable");
        let undo = back(&two(serde_json::json!({"enabled": false})));
        assert!(undo[0] == "output.eDP-1.enable" && undo.last().unwrap() == "output.HDMI-A-1.disable");
        assert!(back(&now).contains(&"output.HDMI-A-1.position.1366,0".to_string()));
    }
}
