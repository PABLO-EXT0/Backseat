//! The keyboard layout given to the compositor. ASCII sits on the keys of a US
//! keyboard, because a virtual machine is sent key positions, not characters:
//! an ordinary layout inside it then reads them correctly. Any other character
//! gets a spare key, which works on the laptop itself but not inside a VM.

use std::collections::VecDeque;

pub const SHIFT: u32 = 42;
pub const CTRL: u32 = 29;
pub const ALT: u32 = 56;
pub const SUPER: u32 = 125;

/// (evdev code, plain, with Shift)
const PRINTING: &[(u32, char, char)] = &[
    (2, '1', '!'),
    (3, '2', '@'),
    (4, '3', '#'),
    (5, '4', '$'),
    (6, '5', '%'),
    (7, '6', '^'),
    (8, '7', '&'),
    (9, '8', '*'),
    (10, '9', '('),
    (11, '0', ')'),
    (12, '-', '_'),
    (13, '=', '+'),
    (16, 'q', 'Q'),
    (17, 'w', 'W'),
    (18, 'e', 'E'),
    (19, 'r', 'R'),
    (20, 't', 'T'),
    (21, 'y', 'Y'),
    (22, 'u', 'U'),
    (23, 'i', 'I'),
    (24, 'o', 'O'),
    (25, 'p', 'P'),
    (26, '[', '{'),
    (27, ']', '}'),
    (30, 'a', 'A'),
    (31, 's', 'S'),
    (32, 'd', 'D'),
    (33, 'f', 'F'),
    (34, 'g', 'G'),
    (35, 'h', 'H'),
    (36, 'j', 'J'),
    (37, 'k', 'K'),
    (38, 'l', 'L'),
    (39, ';', ':'),
    (40, '\'', '"'),
    (41, '`', '~'),
    (43, '\\', '|'),
    (44, 'z', 'Z'),
    (45, 'x', 'X'),
    (46, 'c', 'C'),
    (47, 'v', 'V'),
    (48, 'b', 'B'),
    (49, 'n', 'N'),
    (50, 'm', 'M'),
    (51, ',', '<'),
    (52, '.', '>'),
    (53, '/', '?'),
    (57, ' ', ' '),
];

const NAMED: &[(&str, u32, &str)] = &[
    ("escape", 1, "Escape"),
    ("backspace", 14, "BackSpace"),
    ("tab", 15, "Tab"),
    ("enter", 28, "Return"),
    ("home", 102, "Home"),
    ("up", 103, "Up"),
    ("page_up", 104, "Prior"),
    ("left", 105, "Left"),
    ("right", 106, "Right"),
    ("end", 107, "End"),
    ("down", 108, "Down"),
    ("page_down", 109, "Next"),
    ("insert", 110, "Insert"),
    ("delete", 111, "Delete"),
    ("play_pause", 164, "XF86AudioPlay"),
    ("print", 99, "Print"),
    ("menu", 127, "Menu"),
    ("f1", 59, "F1"),
    ("f2", 60, "F2"),
    ("f3", 61, "F3"),
    ("f4", 62, "F4"),
    ("f5", 63, "F5"),
    ("f6", 64, "F6"),
    ("f7", 65, "F7"),
    ("f8", 66, "F8"),
    ("f9", 67, "F9"),
    ("f10", 68, "F10"),
    ("f11", 87, "F11"),
    ("f12", 88, "F12"),
];

const MODIFIERS: &[(u32, &str, &str)] = &[
    (SHIFT, "Shift_L", "Shift"),
    (CTRL, "Control_L", "Control"),
    (ALT, "Alt_L", "Mod1"),
    (SUPER, "Super_L", "Mod4"),
];

/// Evdev codes not used above. XKB numbers them 8 higher, at most 255.
const SPARE: std::ops::RangeInclusive<u32> = 183..=247;

#[derive(Default)]
pub struct Keymap {
    /// Characters on spare keys, oldest first.
    spare: VecDeque<(char, u32)>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Stroke {
    pub code: u32,
    pub shift: bool,
    /// The layout changed and must be sent again before this stroke.
    pub new_layout: bool,
}

impl Keymap {
    /// The key that types `c`. `None` for control characters.
    pub fn character(&mut self, c: char) -> Option<Stroke> {
        let plain = |code, shift| {
            Some(Stroke {
                code,
                shift,
                new_layout: false,
            })
        };
        match c {
            '\n' => return plain(28, false),
            '\t' => return plain(15, false),
            c if c.is_control() => return None,
            _ => {}
        }
        if let Some(&(code, low, _)) = PRINTING.iter().find(|k| k.1 == c || k.2 == c) {
            return plain(code, c != low);
        }
        if let Some(&(_, code)) = self.spare.iter().find(|k| k.0 == c) {
            return plain(code, false);
        }
        let code = if self.spare.len() < SPARE.count() {
            SPARE.start() + self.spare.len() as u32
        } else {
            self.spare.pop_front()?.1
        };
        self.spare.push_back((c, code));
        Some(Stroke {
            code,
            shift: false,
            new_layout: true,
        })
    }

    pub fn named(name: &str) -> Option<u32> {
        // A modifier tapped by itself, such as Super.
        match name {
            "shift" => Some(SHIFT),
            "ctrl" => Some(CTRL),
            "alt" => Some(ALT),
            "super" => Some(SUPER),
            _ => NAMED.iter().find(|k| k.0 == name).map(|k| k.1),
        }
    }

    /// The layout in XKB text form.
    pub fn xkb(&self) -> String {
        let mut keys: Vec<(u32, String)> = Vec::new();
        for &(code, low, high) in PRINTING {
            keys.push((code, format!("U{:04X}, U{:04X}", low as u32, high as u32)));
        }
        keys.extend(NAMED.iter().map(|&(_, code, sym)| (code, sym.to_string())));
        keys.extend(
            MODIFIERS
                .iter()
                .map(|&(code, sym, _)| (code, sym.to_string())),
        );
        keys.extend(
            self.spare
                .iter()
                .map(|&(c, code)| (code, format!("U{:04X}", c as u32))),
        );

        let mut codes = String::new();
        let mut symbols = String::new();
        for (code, syms) in keys {
            let x = code + 8;
            codes += &format!("<K{x}> = {x};\n");
            symbols += &format!("key <K{x}> {{ [ {syms} ] }};\n");
        }
        for &(code, _, modifier) in MODIFIERS {
            symbols += &format!("modifier_map {modifier} {{ <K{}> }};\n", code + 8);
        }
        format!(
            "xkb_keymap {{\n\
             xkb_keycodes \"remote\" {{\nminimum = 8;\nmaximum = 255;\n{codes}}};\n\
             xkb_types \"remote\" {{ include \"complete\" }};\n\
             xkb_compatibility \"remote\" {{ include \"complete\" }};\n\
             xkb_symbols \"remote\" {{\n{symbols}}};\n}};\n"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_uses_us_key_positions() {
        let mut map = Keymap::default();
        assert_eq!(
            map.character('a'),
            Some(Stroke {
                code: 30,
                shift: false,
                new_layout: false
            })
        );
        assert_eq!(
            map.character('?'),
            Some(Stroke {
                code: 53,
                shift: true,
                new_layout: false
            })
        );
        assert_eq!(map.character('\r'), None);
    }

    #[test]
    fn other_characters_share_the_spare_keys() {
        let mut map = Keymap::default();
        let first = map.character('é').unwrap();
        assert!(first.new_layout);
        assert!(!map.character('é').unwrap().new_layout);
        for i in 0..SPARE.count() as u32 {
            let c = char::from_u32(0x4E00 + i).unwrap();
            assert!(SPARE.contains(&map.character(c).unwrap().code));
        }
        assert!(
            map.character('é').unwrap().new_layout,
            "the oldest was given away"
        );
    }
}
