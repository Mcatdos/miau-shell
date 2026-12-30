//! What there is to press in this computer, read from `/sys`.

use super::codes::{Button, LEFT_TRIGGER, RIGHT_TRIGGER};
use serde::{Deserialize, Serialize};
use std::fs;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Pad,
    Keyboard,
    Remote,
}

impl Kind {
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Pad => "input-gaming-symbolic",
            Kind::Keyboard => "input-keyboard-symbolic",
            Kind::Remote => "video-television-symbolic",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Pad => "Control",
            Kind::Keyboard => "Teclado",
            Kind::Remote => "Control remoto o botones",
        }
    }
}

/// One of the files that a device is made of: the keys, the volume wheel, the pointer...
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// `event7`
    pub event: String,
    pub axes: Axes,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Bus, numbers of the maker, and its own: the same wherever it is plugged.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub vendor: u16,
    pub bluetooth: bool,
    pub nodes: Vec<Node>,
    /// Another program has taken it for itself.
    pub taken: bool,
}

/// Maker and model, out of `Found::id`.
pub fn numbers(id: &str) -> Option<(u16, u16)> {
    let mut parts = id.split(':').skip(1).map(|p| u16::from_str_radix(p, 16).ok());
    Some((parts.next()??, parts.next()??))
}

/// The bits of `/sys`: words of 64, the last one first.
#[derive(Clone, Debug, Default, PartialEq)]
struct Bits(Vec<u64>);

impl Bits {
    fn read(text: &str) -> Self {
        Self(text.split_whitespace().rev().map(|w| u64::from_str_radix(w, 16).unwrap_or(0)).collect())
    }

    fn has(&self, bit: u16) -> bool {
        self.0.get(bit as usize / 64).is_some_and(|w| w >> (bit % 64) & 1 == 1)
    }

    fn any(&self) -> bool {
        self.0.iter().any(|w| *w != 0)
    }
}

/// The axes of a controller. Not all of them say the right stick and the triggers in the same ones.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Axes {
    pub there: u16,
    hats: bool,
}

impl Axes {
    fn read(bits: &Bits) -> Self {
        let there = (0..=10u16).filter(|a| bits.has(*a)).fold(0, |all, a| all | 1 << a);
        Self { there, hats: bits.has(16) || bits.has(17) }
    }

    fn has(self, axis: u16) -> bool {
        self.there >> axis & 1 == 1
    }

    pub fn list(self) -> impl Iterator<Item = u16> {
        (0..=10).filter(move |a| self.has(*a)).chain([16, 17].into_iter().filter(move |_| self.hats))
    }

    /// The same number for the same thing in all the controllers, and whether it goes both ways.
    pub fn means(self, axis: u16) -> Option<(u16, bool)> {
        let triggers_apart = self.has(9) || self.has(10);
        let right_stick = self.has(3) && self.has(4);
        Some(match axis {
            0 | 1 | 16 | 17 => (axis, true),
            3 | 4 if right_stick => (axis, true),
            2 | 5 if right_stick && !triggers_apart => (if axis == 2 { LEFT_TRIGGER } else { RIGHT_TRIGGER }, false),
            2 if !right_stick => (3, true),
            5 if !right_stick => (4, true),
            9 => (RIGHT_TRIGGER, false),
            10 => (LEFT_TRIGGER, false),
            _ => return None,
        })
    }
}

/// The cross is keys in some controllers and axes in the others.
pub fn same_key(code: u16) -> Button {
    match code {
        0x220 => Button::axis(17, -1),
        0x221 => Button::axis(17, 1),
        0x222 => Button::axis(16, -1),
        0x223 => Button::axis(16, 1),
        c => Button::key(c),
    }
}

/// What a file says about itself.
#[derive(Clone, Debug, Default)]
struct About {
    event: String,
    name: String,
    unique: String,
    bus: u16,
    vendor: u16,
    product: u16,
    /// Invented by a program.
    invented: bool,
    keys: Bits,
    axes: Bits,
}

fn read_all() -> Vec<About> {
    let mut all: Vec<About> = fs::read_dir("/sys/class/input")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let event = e.file_name().to_string_lossy().into_owned();
            event.strip_prefix("event")?;
            let at = e.path().join("device");
            let text = |what: &str| fs::read(at.join(what)).map(|t| String::from_utf8_lossy(&t).trim().to_string()).unwrap_or_default();
            let number = |what: &str| u16::from_str_radix(&text(what), 16).unwrap_or(0);
            Some(About {
                name: text("name"),
                unique: text("uniq"),
                bus: number("id/bustype"),
                vendor: number("id/vendor"),
                product: number("id/product"),
                invented: fs::canonicalize(e.path()).is_ok_and(|p| p.starts_with("/sys/devices/virtual/input")),
                keys: Bits::read(&text("capabilities/key")),
                axes: Bits::read(&text("capabilities/abs")),
                event,
            })
        })
        .collect();
    all.sort_by_key(|a| a.event[5..].parse::<u32>().unwrap_or(0));
    all
}

/// `trying`: only the ones that programs invent with this name, to try this without touching the real ones.
fn sort_out(all: Vec<About>, trying: Option<&str>) -> Vec<Found> {
    const USB: u16 = 3;
    const BLUETOOTH: u16 = 5;
    const BUILT_IN: u16 = 0x11;
    let mut groups: Vec<(String, Vec<About>)> = Vec::new();
    for a in all {
        let ours = a.name.starts_with(super::engine::OUR_NAME);
        // A touch surface is not something to press
        let touch = a.keys.has(0x14a) || a.axes.has(0x35);
        let wanted = trying.map_or(!a.invented, |name| a.invented && a.name.starts_with(name));
        if ours || touch || !wanted || !a.keys.any() || ![USB, BLUETOOTH, BUILT_IN].contains(&a.bus) {
            continue;
        }
        let unique: String = a.unique.chars().filter(|c| c.is_ascii_alphanumeric() || *c == ':').collect();
        let id = format!("{:04x}:{:04x}:{:04x}:{}", a.bus, a.vendor, a.product, unique.to_lowercase());
        match groups.iter_mut().find(|g| g.0 == id) {
            Some(g) => g.1.push(a),
            None => groups.push((id, vec![a])),
        }
    }
    let mut found: Vec<Found> = groups
        .into_iter()
        .filter_map(|(id, parts)| {
            let first = parts.iter().min_by_key(|a| a.name.chars().count())?;
            let name = first.name.clone();
            let lower = name.to_lowercase();
            let pad = parts.iter().any(|a| a.keys.has(0x130) || a.keys.has(0x120));
            let letters = parts.iter().any(|a| (16..=25).chain(30..=38).chain(44..=50).all(|k| a.keys.has(k)));
            let kind = match () {
                _ if pad => Kind::Pad,
                _ if ["mouse", "ratón"].iter().any(|w| lower.contains(w)) => return None,
                _ if ["remote", "remoto", "fire tv", "google tv", "chromecast", "roku", "rcu"].iter().any(|w| lower.contains(w)) => Kind::Remote,
                _ if letters => Kind::Keyboard,
                _ => Kind::Remote,
            };
            Some(Found {
                name,
                kind,
                vendor: first.vendor,
                bluetooth: first.bus == BLUETOOTH,
                nodes: parts.iter().map(|a| Node { event: a.event.clone(), axes: if pad { Axes::read(&a.axes) } else { Axes::default() } }).collect(),
                taken: false,
                id,
            })
        })
        .collect();
    // The ones that come and go first: they are what this is for
    found.sort_by_key(|f| (!f.bluetooth, f.kind != Kind::Pad, f.kind == Kind::Remote, f.name.to_lowercase(), f.id.clone()));
    found
}

pub fn find() -> Vec<Found> {
    sort_out(read_all(), std::env::var("MIAU_CONTROLS_INVENTED").ok().as_deref())
}

/// Who has taken a device, if it is known.
pub fn keyd_runs() -> bool {
    fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| fs::read_to_string(e.path().join("comm")).is_ok_and(|n| n.trim() == "keyd"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(event: &str, name: &str, bus: u16, model: (u16, u16), keys: &str, axes: &str) -> About {
        About {
            event: event.into(),
            name: name.into(),
            bus,
            vendor: model.0,
            product: model.1,
            keys: Bits::read(keys),
            axes: Bits::read(axes),
            ..Default::default()
        }
    }

    const LETTERS: &str = "402000000 3803078f800d001 feffffdfffefffff fffffffffffffffe";
    const PAD: &str = "7fdb000000000000 0 0 0 0";

    #[test]
    fn who_is_who() {
        let all = vec![
            part("event1", "Power Button", 0x19, (0, 1), "10000000000000 0", "0"),
            part("event2", "AT Translated Set 2 keyboard", 0x11, (1, 1), LETTERS, "0"),
            part("event3", "Logitech Gaming Mouse", 3, (0x46d, 1), "ffff0000 0 0 0 0", "0"),
            part("event4", "Logitech Gaming Mouse Keyboard", 3, (0x46d, 1), LETTERS, "0"),
            part("event5", "Big Keyboard Consumer Control", 3, (0x258a, 1), "1 0 0 0", "0"),
            part("event6", "Big Keyboard", 3, (0x258a, 1), LETTERS, "0"),
            part("event7", "Xbox Wireless Controller", 5, (0x45e, 1), PAD, "3001b"),
            part("event8", "Fire TV Remote", 5, (0x171, 1), LETTERS, "0"),
            part("event9", "Pad Touchpad", 5, (0x54c, 1), "2420 10000 0 0 0 0", "260800000000003"),
        ];
        let mut invented = part("event10", "Steam pad", 3, (0x28de, 1), PAD, "3001b");
        invented.invented = true;
        let found = sort_out(all.into_iter().chain([invented]).collect(), None);
        let seen: Vec<_> = found.iter().map(|f| (f.name.as_str(), f.kind, f.nodes.len())).collect();
        assert_eq!(
            seen,
            [
                ("Xbox Wireless Controller", Kind::Pad, 1),
                ("Fire TV Remote", Kind::Remote, 1),
                ("AT Translated Set 2 keyboard", Kind::Keyboard, 1),
                ("Big Keyboard", Kind::Keyboard, 2),
            ]
        );
        assert_eq!(numbers(&found[0].id), Some((0x45e, 1)));
    }

    #[test]
    fn the_same_thing_in_every_controller() {
        let axes = |bits: &str| Axes::read(&Bits::read(bits));
        // By cable, by Bluetooth, and an old one
        let (cable, air, old) = (axes("3003f"), axes("30627"), axes("30027"));
        assert_eq!((cable.means(3), cable.means(2), cable.means(5)), (Some((3, true)), Some((LEFT_TRIGGER, false)), Some((RIGHT_TRIGGER, false))));
        assert_eq!((air.means(2), air.means(5), air.means(9), air.means(10)), (Some((3, true)), Some((4, true)), Some((RIGHT_TRIGGER, false)), Some((LEFT_TRIGGER, false))));
        assert_eq!((old.means(2), old.means(5), old.means(16)), (Some((3, true)), Some((4, true)), Some((16, true))));
        assert_eq!(cable.list().collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 16, 17]);
        assert_eq!(same_key(0x222), Button::axis(16, -1));
    }
}
