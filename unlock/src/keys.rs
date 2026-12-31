//! Which keys type a character on a US keyboard, as the login screen reads it.

pub const SHIFT: u16 = 42;
pub const CTRL: u16 = 29;
pub const BACKSPACE: u16 = 14;
pub const ENTER: u16 = 28;
pub const A: u16 = 30;

/// Rows of keys: their first code, without Shift and with it.
const ROWS: [(u16, &str, &str); 4] = [
    (2, "1234567890-=", "!@#$%^&*()_+"),
    (16, "qwertyuiop[]", "QWERTYUIOP{}"),
    (30, "asdfghjkl;'`", "ASDFGHJKL:\"~"),
    (43, "\\zxcvbnm,./", "|ZXCVBNM<>?"),
];

/// The key for `c` and whether Shift is held. `None` for what a US keyboard has
/// no key for.
pub fn of(c: char) -> Option<(u16, bool)> {
    if c == ' ' {
        return Some((57, false));
    }
    ROWS.iter().find_map(|&(first, plain, shifted)| {
        let at = |row: &str| row.chars().position(|k| k == c).map(|i| first + i as u16);
        at(plain)
            .map(|code| (code, false))
            .or_else(|| at(shifted).map(|code| (code, true)))
    })
}

#[cfg(test)]
mod tests {
    use super::of;

    #[test]
    fn types_every_printable_character_and_nothing_else() {
        for c in (' '..='~').collect::<Vec<_>>() {
            assert!(of(c).is_some(), "{c:?}");
        }
        assert_eq!(of('a'), Some((30, false)));
        assert_eq!(of('A'), Some((30, true)));
        assert_eq!(of('0'), Some((11, false)));
        assert_eq!(of('/'), Some((53, false)));
        assert_eq!(of('é'), None);
        assert_eq!(of('\n'), None);
    }
}
