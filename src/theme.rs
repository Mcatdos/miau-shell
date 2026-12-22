//! Colors and shape of the whole interface. `style.css` only uses the variables written here, and the
//! KWin effect receives the tint and the edge color of the glass.

use crate::wallpaper::SharedRgbBuf;
use gtk4::gdk;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const WHITE: Rgb = Rgb(255, 255, 255);
    pub const BLACK: Rgb = Rgb(0, 0, 0);

    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.strip_prefix('#')?;
        if s.len() != 6 || !s.is_ascii() {
            return None;
        }
        let v = u32::from_str_radix(s, 16).ok()?;
        Some(Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }

    pub fn to_f32(self) -> [f32; 3] {
        [self.0, self.1, self.2].map(|c| c as f32 / 255.0)
    }

    pub fn from_f32(c: [f32; 3]) -> Self {
        let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        Rgb(r, g, b)
    }

    /// `amount` of `other`, from 0 to 1.
    pub fn mix(self, other: Rgb, amount: f32) -> Rgb {
        let (a, b) = (self.to_f32(), other.to_f32());
        Rgb::from_f32(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * amount))
    }

    /// Perceived brightness, from 0 to 1.
    fn luma(self) -> f32 {
        let [r, g, b] = self.to_f32();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// Black or white, whichever reads better on top.
    fn readable(self) -> Rgb {
        if self.luma() > 0.55 {
            Rgb(12, 14, 20)
        } else {
            Rgb::WHITE
        }
    }

    pub fn to_rgba(self) -> gdk::RGBA {
        let [r, g, b] = self.to_f32();
        gdk::RGBA::new(r, g, b, 1.0)
    }

    pub fn from_rgba(c: &gdk::RGBA) -> Self {
        Rgb::from_f32([c.red(), c.green(), c.blue()])
    }

    /// Fits exactly in the spare floats of the shared memory; 0 means "not set".
    pub fn packed(self) -> f32 {
        ((self.0 as u32) << 16 | (self.1 as u32) << 8 | self.2 as u32) as f32 + 1.0
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgb::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("color no válido: {s}")))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    pub accent: Rgb,
    /// Color of the glass itself.
    pub tint: Rgb,
    pub text: Rgb,
    pub edge: Rgb,
    /// Extra line around every panel, from 0 (only the reflection of the glass) to 1.
    pub edge_strength: f32,
    /// Multiplies every corner radius.
    pub roundness: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self::preset("Medianoche", Rgb(56, 189, 248), Rgb(19, 24, 37))
    }
}

impl Theme {
    fn preset(name: &str, accent: Rgb, tint: Rgb) -> Self {
        Self {
            name: name.into(),
            accent,
            tint,
            text: Rgb::WHITE,
            edge: Rgb::WHITE,
            edge_strength: 0.0,
            roundness: 1.0,
        }
    }

    pub fn presets() -> Vec<Theme> {
        vec![
            Self::default(),
            Self::preset("Natsuki", Rgb(255, 121, 176), Rgb(48, 18, 34)),
            Self::preset("Violeta", Rgb(167, 139, 250), Rgb(30, 22, 54)),
            Self::preset("Bosque", Rgb(74, 222, 128), Rgb(12, 34, 26)),
            Self::preset("Ámbar", Rgb(251, 191, 36), Rgb(42, 28, 12)),
            Self::preset("Cereza", Rgb(248, 113, 113), Rgb(44, 14, 18)),
            Self::preset("Grafito", Rgb(212, 212, 216), Rgb(26, 26, 28)),
        ]
    }

    /// Same colors and shape, whatever the name.
    pub fn looks_like(&self, other: &Theme) -> bool {
        let unnamed = |t: &Theme| Theme {
            name: String::new(),
            ..t.clone()
        };
        unnamed(self) == unnamed(other)
    }

    /// Glass color for the dark or the light mode.
    pub fn glass(&self, dark: bool) -> Rgb {
        if dark {
            self.tint
        } else {
            Rgb(242, 245, 250).mix(self.accent, 0.10)
        }
    }

    fn css(&self) -> String {
        let vars = |fg: Rgb, edge: Rgb, panel: Rgb, hi: Rgb, soft: Rgb| {
            format!(
                "--fg: {}; --edge: {}; --panel: {}; --accent: {}; --accent-hi: {}; \
                 --accent-text: {}; --on-accent: {}; --round: {:.3};",
                fg.hex(),
                edge.hex(),
                panel.hex(),
                self.accent.hex(),
                hi.hex(),
                soft.hex(),
                self.accent.readable().hex(),
                self.roundness,
            )
        };
        let on_dark = vars(
            self.text,
            self.edge,
            self.tint.mix(Rgb::BLACK, 0.15),
            self.accent.mix(Rgb::WHITE, 0.35),
            self.accent.mix(Rgb::WHITE, 0.72),
        );
        // Light glass needs dark ink. A text color that is dark already is kept
        let ink = if self.text.luma() > 0.45 {
            Rgb(15, 23, 42)
        } else {
            self.text
        };
        let on_light = vars(
            ink,
            if self.edge.luma() > 0.6 { ink } else { self.edge },
            Rgb::WHITE,
            self.accent.mix(Rgb::BLACK, 0.25),
            self.accent.mix(Rgb::BLACK, 0.50),
        );
        format!(":root {{ {on_dark} }}\n.light-glass-text {{ {on_light} }}\n")
    }
}

static ROUNDNESS: AtomicU32 = AtomicU32::new(0x3F80_0000); // 1.0

/// Corner radius of a panel with the current theme. Negative means "pill".
pub fn radius(base: f32) -> f32 {
    let k = f32::from_bits(ROUNDNESS.load(Ordering::Relaxed));
    if base >= 0.0 {
        base * k
    } else if k < 0.98 {
        // The taskbar is ~49 px high: half of it is a full pill
        25.0 * k
    } else {
        base
    }
}

thread_local! {
    static PROVIDER: RefCell<Option<(gtk4::CssProvider, String)>> = const { RefCell::new(None) };
}

/// Makes `theme` the current one for every window.
pub fn apply(theme: &Theme) {
    ROUNDNESS.store(theme.roundness.to_bits(), Ordering::Relaxed);
    let css = theme.css();
    PROVIDER.with_borrow_mut(|slot| {
        let (provider, current) = slot.get_or_insert_with(|| {
            let provider = gtk4::CssProvider::new();
            if let Some(display) = gdk::Display::default() {
                gtk4::style_context_add_provider_for_display(
                    &display,
                    &provider,
                    gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
                );
            }
            (provider, String::new())
        });
        if *current != css {
            provider.load_from_string(&css);
            *current = css;
        }
    });
}

/// Accent and glass tint taken from a picture: its most present vivid color, and a dark version of it.
pub fn from_wallpaper(img: &SharedRgbBuf) -> (Rgb, Rgb) {
    const BINS: usize = 24;
    let mut bins = [(0.0f32, [0.0f32; 3]); BINS];
    let mut total = ([0.0f32; 3], 0.0f32);
    let (w, h) = (img.w as f32, img.h as f32);
    const STEPS: u32 = 96;
    for y in 0..STEPS {
        for x in 0..STEPS {
            let px = img.sample_rgb(
                (x as f32 + 0.5) / STEPS as f32 * (w - 1.0),
                (y as f32 + 0.5) / STEPS as f32 * (h - 1.0),
            );
            for (sum, c) in total.0.iter_mut().zip(px) {
                *sum += c;
            }
            total.1 += 1.0;
            let (hue, sat, val) = hsv(px);
            let weight = sat * sat * val;
            let bin = &mut bins[((hue / 360.0 * BINS as f32) as usize).min(BINS - 1)];
            bin.0 += weight;
            for (sum, c) in bin.1.iter_mut().zip(px) {
                *sum += c * weight;
            }
        }
    }
    let average = total.0.map(|c| c / total.1.max(1.0));
    let best = bins
        .iter()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|b| b.0 > 0.01 * total.1);
    let Some((weight, sum)) = best else {
        // Black and white picture
        let gray = Rgb::from_f32(average);
        return (Rgb(212, 212, 216), Rgb(26, 26, 28).mix(gray, 0.05));
    };
    let (hue, sat, _) = hsv(sum.map(|c| c / weight));
    (
        from_hsv(hue, sat.clamp(0.45, 0.78), 0.96),
        from_hsv(hue, sat.clamp(0.35, 0.62), 0.17),
    )
}

fn hsv([r, g, b]: [f32; 3]) -> (f32, f32, f32) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let hue = if d < 1e-5 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (hue, if max > 0.0 { d / max } else { 0.0 }, max)
}

fn from_hsv(h: f32, s: f32, v: f32) -> Rgb {
    let f = |n: f32| {
        let k = (n + h / 60.0).rem_euclid(6.0);
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    Rgb::from_f32([f(5.0), f(3.0), f(1.0)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_round_trip() {
        assert_eq!(Rgb::parse("#38BDF8"), Some(Rgb(56, 189, 248)));
        assert_eq!(Rgb(56, 189, 248).hex(), "#38BDF8");
        for bad in ["38BDF8", "#38BDF", "#GGGGGG", "", "#ñññ"] {
            assert_eq!(Rgb::parse(bad), None, "{bad}");
        }
        for c in [Rgb(255, 0, 0), Rgb(12, 200, 90), Rgb(250, 120, 240)] {
            let (h, s, v) = hsv(c.to_f32());
            assert_eq!(from_hsv(h, s, v), c);
        }
        assert_eq!(Rgb::WHITE.packed(), 16_777_216.0);
        assert_eq!(Rgb::BLACK.packed(), 1.0);
    }

    #[test]
    fn a_theme_survives_missing_fields() {
        let t: Theme = serde_json::from_str(r##"{"accent":"#FF0000"}"##).unwrap();
        assert_eq!((t.accent, t.roundness), (Rgb(255, 0, 0), 1.0));
        assert!(t.looks_like(&Theme { accent: Rgb(255, 0, 0), ..Theme::default() }));
    }
}
