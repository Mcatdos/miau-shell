//! What each button is called: by the kernel, by the user, and by keyd.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const LEFT: u16 = 0x110;
pub const RIGHT: u16 = 0x111;
pub const MIDDLE: u16 = 0x112;
pub const BACK: u16 = 0x113;
pub const FORWARD: u16 = 0x114;

/// The triggers, wherever each controller says them: see `devices::Axes`.
pub const LEFT_TRIGGER: u16 = 0x102;
pub const RIGHT_TRIGGER: u16 = 0x105;

/// The number, how the user calls it, and how keyd does.
const KEYS: &[(u16, &str, &str)] = &[
    (1, "Esc", "esc"),
    (2, "1", "1"),
    (3, "2", "2"),
    (4, "3", "3"),
    (5, "4", "4"),
    (6, "5", "5"),
    (7, "6", "6"),
    (8, "7", "7"),
    (9, "8", "8"),
    (10, "9", "9"),
    (11, "0", "0"),
    (12, "", "minus"),
    (13, "", "equal"),
    (14, "Retroceso", "backspace"),
    (15, "Tab", "tab"),
    (16, "Q", "q"),
    (17, "W", "w"),
    (18, "E", "e"),
    (19, "R", "r"),
    (20, "T", "t"),
    (21, "Y", "y"),
    (22, "U", "u"),
    (23, "I", "i"),
    (24, "O", "o"),
    (25, "P", "p"),
    (28, "Enter", "enter"),
    (29, "Ctrl", "leftcontrol"),
    (30, "A", "a"),
    (31, "S", "s"),
    (32, "D", "d"),
    (33, "F", "f"),
    (34, "G", "g"),
    (35, "H", "h"),
    (36, "J", "j"),
    (37, "K", "k"),
    (38, "L", "l"),
    (39, "", "semicolon"),
    (40, "", "apostrophe"),
    (41, "", "grave"),
    (42, "Mayús", "leftshift"),
    (44, "Z", "z"),
    (45, "X", "x"),
    (46, "C", "c"),
    (47, "V", "v"),
    (48, "B", "b"),
    (49, "N", "n"),
    (50, "M", "m"),
    (51, "", "comma"),
    (52, "", "dot"),
    (53, "", "slash"),
    (54, "Mayús derecha", "rightshift"),
    (55, "Num *", "kpasterisk"),
    (56, "Alt", "leftalt"),
    (57, "Espacio", "space"),
    (58, "Bloq Mayús", "capslock"),
    (59, "F1", "f1"),
    (60, "F2", "f2"),
    (61, "F3", "f3"),
    (62, "F4", "f4"),
    (63, "F5", "f5"),
    (64, "F6", "f6"),
    (65, "F7", "f7"),
    (66, "F8", "f8"),
    (67, "F9", "f9"),
    (68, "F10", "f10"),
    (69, "Bloq Num", "numlock"),
    (70, "Bloq Despl", "scrolllock"),
    (71, "Num 7", "kp7"),
    (72, "Num 8", "kp8"),
    (73, "Num 9", "kp9"),
    (74, "Num -", "kpminus"),
    (75, "Num 4", "kp4"),
    (76, "Num 5", "kp5"),
    (77, "Num 6", "kp6"),
    (78, "Num +", "kpplus"),
    (79, "Num 1", "kp1"),
    (80, "Num 2", "kp2"),
    (81, "Num 3", "kp3"),
    (82, "Num 0", "kp0"),
    (83, "Num .", "kpdot"),
    (87, "F11", "f11"),
    (88, "F12", "f12"),
    (96, "Num Enter", "kpenter"),
    (97, "Ctrl derecha", "rightcontrol"),
    (98, "Num /", "kpslash"),
    (99, "Impr Pant", "sysrq"),
    (100, "Alt Gr", "rightalt"),
    (102, "Inicio", "home"),
    (103, "Arriba", "up"),
    (104, "Re Pág", "pageup"),
    (105, "Izquierda", "left"),
    (106, "Derecha", "right"),
    (107, "Fin", "end"),
    (108, "Abajo", "down"),
    (109, "Av Pág", "pagedown"),
    (110, "Insert", "insert"),
    (111, "Supr", "delete"),
    (113, "Silenciar", "mute"),
    (114, "Bajar volumen", "volumedown"),
    (115, "Subir volumen", "volumeup"),
    (116, "Encendido", "power"),
    (119, "Pausa", "pause"),
    (125, "Win", "leftmeta"),
    (126, "Win derecha", "rightmeta"),
    (127, "Menú", "compose"),
    (128, "Detener", "stop"),
    (131, "Deshacer", "undo"),
    (133, "Copiar", "copy"),
    (135, "Pegar", "paste"),
    (137, "Cortar", "cut"),
    (138, "Ayuda", "help"),
    (139, "Menú", "menu"),
    (140, "Calculadora", "calc"),
    (142, "Suspender", "sleep"),
    (143, "Despertar", "wakeup"),
    (148, "App 1", "prog1"),
    (149, "App 2", "prog2"),
    (150, "Navegador", "www"),
    (152, "Bloquear", "coffee"),
    (155, "Correo", "mail"),
    (156, "Favoritos", "bookmarks"),
    (157, "Equipo", "computer"),
    (158, "Atrás", "back"),
    (159, "Adelante", "forward"),
    (163, "Siguiente", "nextsong"),
    (164, "Reproducir", "playpause"),
    (165, "Anterior", "previoussong"),
    (166, "Detener", "stopcd"),
    (167, "Grabar", "record"),
    (168, "Retroceder", "rewind"),
    (171, "Configuración", "config"),
    (172, "Inicio (casa)", "homepage"),
    (173, "Actualizar", "refresh"),
    (174, "Salir", "exit"),
    (183, "F13", "f13"),
    (184, "F14", "f14"),
    (185, "F15", "f15"),
    (186, "F16", "f16"),
    (187, "F17", "f17"),
    (188, "F18", "f18"),
    (189, "F19", "f19"),
    (190, "F20", "f20"),
    (191, "F21", "f21"),
    (192, "F22", "f22"),
    (193, "F23", "f23"),
    (194, "F24", "f24"),
    (200, "Reproducir", "playcd"),
    (201, "Pausa", "pausecd"),
    (207, "Reproducir", "play"),
    (208, "Avanzar", "fastforward"),
    (210, "Imprimir", "print"),
    (212, "Cámara", "camera"),
    (217, "Buscar", "search"),
    (224, "Bajar brillo", "brightnessdown"),
    (225, "Subir brillo", "brightnessup"),
    (226, "Multimedia", "media"),
    (248, "Micrófono", "micmute"),
    (LEFT, "Clic izquierdo", "leftmouse"),
    (RIGHT, "Clic derecho", "rightmouse"),
    (MIDDLE, "Clic del medio", "middlemouse"),
    (BACK, "Botón de atrás", "mouseback"),
    (FORWARD, "Botón de adelante", "mouseforward"),
    // The ones of the remote controls
    (0x160, "OK", ""),
    (0x161, "OK", ""),
    (0x164, "Encendido", ""),
    (0x166, "Información", ""),
    (0x16a, "Programa", ""),
    (0x16c, "Favoritos", ""),
    (0x16d, "Guía", ""),
    (0x172, "Subtítulos", ""),
    (0x177, "Fuente", ""),
    (0x179, "TV", ""),
    (0x18e, "Rojo", ""),
    (0x18f, "Verde", ""),
    (0x190, "Amarillo", ""),
    (0x191, "Azul", ""),
    (0x192, "Canal siguiente", ""),
    (0x193, "Canal anterior", ""),
    (0x246, "Voz", ""),
    (0x247, "Asistente", ""),
];

pub const CTRL: u16 = 29;
pub const SHIFT: u16 = 42;
pub const ALT: u16 = 56;
pub const META: u16 = 125;
pub const ENTER: u16 = 28;
pub const ESC: u16 = 1;

pub fn from_keyd(name: &str) -> Option<u16> {
    let name = match name {
        "escape" => "esc",
        "-" => "minus",
        "=" => "equal",
        "," => "comma",
        "." => "dot",
        "/" => "slash",
        ";" => "semicolon",
        "'" => "apostrophe",
        "`" => "grave",
        n => n,
    };
    KEYS.iter().find(|k| !k.2.is_empty() && k.2 == name).map(|k| k.0)
}

pub fn is_mouse(code: u16) -> bool {
    (0x110..0x118).contains(&code)
}

/// Of the ones that a keyboard has: not those of mice, controllers nor drawing tablets.
pub fn is_key(code: u16) -> bool {
    (1..0x100).contains(&code) || (0x160..0x220).contains(&code) || (0x224..0x2c0).contains(&code)
}

pub fn is_modifier(code: u16) -> bool {
    [CTRL, SHIFT, ALT, META, 54, 97, 100, 126].contains(&code)
}

/// The key as the user reads it. What a symbol key writes depends on the layout, that `written` knows.
pub fn key_name(code: u16, written: impl Fn(u16) -> Option<String>) -> String {
    match KEYS.iter().find(|k| k.0 == code) {
        Some((_, name, _)) if !name.is_empty() => name.to_string(),
        _ => written(code).unwrap_or_else(|| format!("Tecla {code}")),
    }
}

/// Something that can be pressed: a key, or one of the ways an axis goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Button {
    pub code: u16,
    /// 0 in the keys; -1 or 1 in the axes.
    pub side: i8,
}

impl Button {
    pub const fn key(code: u16) -> Self {
        Self { code, side: 0 }
    }

    pub const fn axis(code: u16, side: i8) -> Self {
        Self { code, side }
    }

    pub fn name(self, vendor: u16, written: impl Fn(u16) -> Option<String>) -> String {
        if self.side != 0 {
            let (what, ways) = match self.code {
                0 | 1 => ("Palanca izquierda", true),
                16 | 17 => ("Cruceta", true),
                3 | 4 => ("Palanca derecha", true),
                RIGHT_TRIGGER => ("Gatillo derecho", false),
                LEFT_TRIGGER => ("Gatillo izquierdo", false),
                _ => return format!("Eje {} {}", self.code, if self.side < 0 { "−" } else { "+" }),
            };
            if !ways {
                return what.into();
            }
            let level = matches!(self.code, 0 | 3 | 16);
            let way = match (level, self.side < 0) {
                (true, true) => "a la izquierda",
                (true, false) => "a la derecha",
                (false, true) => "arriba",
                (false, false) => "abajo",
            };
            return format!("{what} {way}");
        }
        let pad = match (vendor, self.code) {
            (0x054c, 0x130) => "✕",
            (0x054c, 0x131) => "◯",
            (0x054c, 0x133) => "△",
            (0x054c, 0x134) => "□",
            (0x057e, 0x130) => "B",
            (0x057e, 0x131) => "A",
            (_, 0x130) => "A",
            (_, 0x131) => "B",
            (_, 0x133) => "X",
            (_, 0x134) => "Y",
            (0x054c, 0x136) => "L1",
            (0x054c, 0x137) => "R1",
            (0x054c, 0x138) => "L2",
            (0x054c, 0x139) => "R2",
            (0x057e, 0x136) => "L",
            (0x057e, 0x137) => "R",
            (0x057e, 0x138) => "ZL",
            (0x057e, 0x139) => "ZR",
            (_, 0x136) => "LB",
            (_, 0x137) => "RB",
            (_, 0x138) => "LT",
            (_, 0x139) => "RT",
            (_, 0x13a) => "Select",
            (_, 0x13b) => "Start",
            (_, 0x13c) => "Botón del centro",
            (_, 0x13d) => "Palanca izquierda (hundida)",
            (_, 0x13e) => "Palanca derecha (hundida)",
            (_, 0x120..=0x12f) => return format!("Botón {}", self.code - 0x11f),
            (_, 0x130..=0x15f) => return format!("Botón {}", self.code - 0x12f),
            (_, 0x2c0..=0x2e7) => return format!("Botón extra {}", self.code - 0x2bf),
            _ => return key_name(self.code, written),
        };
        pad.into()
    }

    fn write(self) -> String {
        match self.side {
            0 => self.code.to_string(),
            s => format!("eje{}{}", self.code, if s < 0 { '-' } else { '+' }),
        }
    }

    fn read(text: &str) -> Option<Self> {
        let Some(axis) = text.strip_prefix("eje") else {
            return text.parse().ok().map(Self::key);
        };
        let (number, side) = axis.strip_suffix('-').map(|n| (n, -1)).or_else(|| axis.strip_suffix('+').map(|n| (n, 1)))?;
        number.parse().ok().map(|code| Self::axis(code, side))
    }
}

impl Serialize for Button {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&self.write())
    }
}

impl<'de> Deserialize<'de> for Button {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        Self::read(&text).ok_or_else(|| serde::de::Error::custom("no es un botón"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_are_kept_as_they_are() {
        for b in [Button::key(30), Button::axis(0, -1), Button::axis(17, 1), Button::axis(RIGHT_TRIGGER, 1)] {
            assert_eq!(Button::read(&b.write()), Some(b));
        }
        assert_eq!(Button::read("eje3"), None);
        assert_eq!(Button::read("w"), None);
    }

    #[test]
    fn what_they_are_called() {
        let none = |_: u16| None;
        assert_eq!(Button::key(17).name(0, none), "W");
        assert_eq!(Button::key(0x133).name(0x045e, none), "X");
        assert_eq!(Button::key(0x133).name(0x054c, none), "△");
        assert_eq!(Button::axis(1, -1).name(0, none), "Palanca izquierda arriba");
        assert_eq!(Button::axis(RIGHT_TRIGGER, 1).name(0, none), "Gatillo derecho");
        assert_eq!(Button::key(26).name(0, |_| Some("´".into())), "´");
        assert_eq!(Button::key(26).name(0, none), "Tecla 26");
        assert_eq!((from_keyd("kp8"), from_keyd("leftmouse"), from_keyd("nope"), from_keyd("")), (Some(72), Some(LEFT), None, None));
    }
}
