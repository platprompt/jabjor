//! Keyboard shortcuts: a key with Ctrl, Alt, Shift or Win, kept in the settings by name ("Ctrl+F9").
use crate::lang::tr;
use serde::{Deserialize, Serialize};

pub const CTRL: u8 = 1;
pub const ALT: u8 = 2;
pub const SHIFT: u8 = 4;
pub const WIN: u8 = 8;
const MODS: [(u8, &str); 4] = [(CTRL, "Ctrl"), (ALT, "Alt"), (SHIFT, "Shift"), (WIN, "Win")];

const PRINT_SCREEN: u8 = 0x2C;
const NAMES: [(u8, &str); 31] = [
    (PRINT_SCREEN, "PrintScreen"), (0x13, "Pause"), (0x03, "Break"), (0x91, "ScrollLock"), (0x08, "Backspace"), (0x09, "Tab"),
    (0x0D, "Enter"), (0x1B, "Esc"), (0x20, "Space"), (0x21, "PageUp"), (0x22, "PageDown"), (0x23, "End"), (0x24, "Home"),
    (0x25, "Left"), (0x26, "Up"), (0x27, "Right"), (0x28, "Down"), (0x2D, "Insert"), (0x2E, "Delete"),
    (0xBA, ";"), (0xBB, "="), (0xBC, ","), (0xBD, "-"), (0xBE, "."), (0xBF, "/"), (0xC0, "`"), (0xDB, "["), (0xDC, "\\"),
    (0xDD, "]"), (0xDE, "'"), (0x14, "CapsLock"),
];

/// `vk` is the Windows key number; 0 means no shortcut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Key {
    pub vk: u8,
    pub mods: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    /// Taking it would stop people from typing.
    Typing,
    /// Copy, paste, switching windows and the like.
    Needed,
}

impl Key {
    pub const NONE: Key = Key { vk: 0, mods: 0 };
    pub const fn print_screen(mods: u8) -> Key {
        Key { vk: PRINT_SCREEN, mods }
    }
    pub fn is_set(self) -> bool {
        self.vk != 0
    }
    /// One number, for passing between threads and in messages.
    pub fn pack(self) -> u32 {
        (self.mods as u32) << 8 | self.vk as u32
    }
    pub fn unpack(n: u32) -> Key {
        Key { vk: n as u8, mods: (n >> 8) as u8 }
    }
    /// "Ctrl+Shift+" for the keys held down.
    pub fn mods_name(mods: u8) -> String {
        MODS.iter().filter(|m| mods & m.0 != 0).map(|m| format!("{}+", m.1)).collect()
    }
    pub fn name(self) -> String {
        let key = match self.vk {
            0 => return String::new(),
            k @ (b'A'..=b'Z' | b'0'..=b'9') => (k as char).to_string(),
            k @ 0x60..=0x69 => format!("Num{}", k - 0x60),
            k @ 0x70..=0x87 => format!("F{}", k - 0x6F),
            k => NAMES.iter().find(|n| n.0 == k).map_or_else(|| format!("Key{k}"), |n| n.1.to_string()),
        };
        Self::mods_name(self.mods) + &key
    }
    /// Anything unreadable is no shortcut, so a damaged file never stops the app.
    pub fn parse(s: &str) -> Key {
        let (mut mods, mut rest) = (0, s.trim());
        while let Some((bit, tail)) = MODS.iter().find_map(|m| rest.strip_prefix(m.1)?.strip_prefix('+').map(|t| (m.0, t))) {
            mods |= bit;
            rest = tail;
        }
        let number = |p: &str| rest.strip_prefix(p).and_then(|n| n.parse::<u8>().ok());
        let vk = match rest.as_bytes() {
            [k @ (b'A'..=b'Z' | b'0'..=b'9')] => Some(*k),
            _ => NAMES.iter().find(|n| n.1 == rest).map(|n| n.0)
                .or_else(|| number("F").filter(|n| (1..=24).contains(n)).map(|n| n + 0x6F))
                .or_else(|| number("Num").filter(|n| *n < 10).map(|n| n + 0x60))
                .or_else(|| number("Key")),
        };
        vk.filter(|k| *k != 0).map_or(Key::NONE, |vk| Key { vk, mods })
    }
    pub fn problem(self) -> Option<Problem> {
        let alone = matches!(self.vk, PRINT_SCREEN | 0x13 | 0x03 | 0x91 | 0x70..=0x87 | 0xA6..=0xB7);
        let needed = match self.mods {
            CTRL => matches!(self.vk, b'A' | b'C' | b'V' | b'X' | b'Z'),
            ALT => matches!(self.vk, 0x73 | 0x09 | 0x1B | 0x20),
            WIN => self.vk == b'L',
            m => m == CTRL | ALT && self.vk == 0x2E,
        };
        if needed || (self.mods == CTRL && self.vk == 0x1B) {
            Some(Problem::Needed)
        } else if !alone && self.mods & !SHIFT == 0 {
            Some(Problem::Typing)
        } else {
            None
        }
    }
}
impl From<String> for Key {
    fn from(s: String) -> Key {
        Key::parse(&s)
    }
}
impl From<Key> for String {
    fn from(k: Key) -> String {
        k.name()
    }
}

pub const COUNT: usize = 6;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keys {
    pub area: Key,
    pub screen: Key,
    pub window: Key,
    pub long_page: Key,
    pub record: Key,
    pub delayed: Key,
}
impl Default for Keys {
    fn default() -> Self {
        Keys {
            area: Key::print_screen(0),
            screen: Key::print_screen(CTRL),
            window: Key::print_screen(ALT),
            long_page: Key::print_screen(CTRL | SHIFT),
            record: Key::print_screen(SHIFT),
            delayed: Key::NONE,
        }
    }
}
impl Keys {
    pub fn all(&self) -> [Key; COUNT] {
        [self.area, self.screen, self.window, self.long_page, self.record, self.delayed]
    }
    fn at(&mut self, n: usize) -> &mut Key {
        [&mut self.area, &mut self.screen, &mut self.window, &mut self.long_page, &mut self.record, &mut self.delayed].into_iter().nth(n).expect("one of COUNT")
    }
    /// Give shortcut `n` a key. One key does one thing: whatever had it before loses it and is returned.
    pub fn set(&mut self, n: usize, key: Key) -> Option<usize> {
        let before = self.all().iter().enumerate().position(|(i, k)| i != n && key.is_set() && *k == key);
        if let Some(i) = before {
            *self.at(i) = Key::NONE;
        }
        *self.at(n) = key;
        before
    }
}

/// How to start a capture, in the words for the key in use.
pub fn hint(s: &crate::settings::Settings) -> String {
    if s.own_print_screen && s.keys.area.is_set() {
        format!("{} {} {}", tr("Press", "กด"), s.keys.area.name(), tr("to capture", "เพื่อแคป"))
    } else {
        tr("Click the jabjor icon beside the clock to capture", "คลิกไอคอน jabjor ข้างนาฬิกาเพื่อแคป").into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_keeps_its_name() {
        for vk in 1..=255 {
            for mods in 0..16 {
                let k = Key { vk, mods };
                assert_eq!(Key::parse(&k.name()), k, "{}", k.name());
                assert_eq!(Key::unpack(k.pack()), k);
            }
        }
        assert_eq!(Key { vk: 0x78, mods: CTRL | SHIFT }.name(), "Ctrl+Shift+F9");
        for bad in ["", "Ctrl+", "F25", "Num10", "Key0", "Key999", "hello"] {
            assert_eq!(Key::parse(bad), Key::NONE, "{bad}");
        }
    }

    #[test]
    fn keys_people_need_are_refused() {
        let p = |s| Key::parse(s).problem();
        assert_eq!((p("A"), p("Shift+5"), p("Space"), p("Shift+Insert")), (Some(Problem::Typing), Some(Problem::Typing), Some(Problem::Typing), Some(Problem::Typing)));
        assert_eq!((p("Ctrl+C"), p("Alt+F4"), p("Alt+Tab"), p("Win+L")), (Some(Problem::Needed), Some(Problem::Needed), Some(Problem::Needed), Some(Problem::Needed)));
        for ok in ["PrintScreen", "F9", "Pause", "Ctrl+Shift+C", "Win+Shift+S", "Alt+1", "Ctrl+PrintScreen"] {
            assert_eq!(p(ok), None, "{ok}");
        }
    }

    #[test]
    fn a_key_does_one_thing() {
        let mut k = Keys::default();
        assert_eq!(k.set(1, Key::parse("PrintScreen")), Some(0));
        assert_eq!((k.area, k.screen), (Key::NONE, Key::print_screen(0)));
        assert_eq!(k.set(1, Key::parse("PrintScreen")), None);
        assert_eq!((k.set(2, Key::NONE), k.set(3, Key::NONE)), (None, None));
    }
}
