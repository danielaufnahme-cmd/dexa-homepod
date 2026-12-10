//! Typing Unicode characters: Ctrl+Shift+U hex entry through uinput, or an external command such as `wtype`.

use crate::keys::{hex_digit_key, KEY_LEFTCTRL, KEY_LEFTSHIFT, KEY_SPACE, KEY_U};

pub const SYMBOLS: [char; 30] = [
    '€', '°', '→', '±', '×', '÷', '≤', '≥', '≠', 'ä', 'ö', 'ü', 'ß', 'Ä', 'Ö', 'Ü', 'č', 'ř', 'š',
    'ž', 'ě', 'ý', 'á', 'í', 'é', 'ů', 'ú', 'ň', 'ť', 'ď',
];

/// Key events for GTK/IBus-style hex entry: Ctrl+Shift+U, the hex digits, then Space to commit.
pub fn hex_entry_events(c: char) -> Vec<(u16, bool)> {
    let mut ev = vec![
        (KEY_LEFTCTRL, true),
        (KEY_LEFTSHIFT, true),
        (KEY_U, true),
        (KEY_U, false),
        (KEY_LEFTSHIFT, false),
        (KEY_LEFTCTRL, false),
    ];
    for d in format!("{:x}", c as u32).chars() {
        let k = hex_digit_key(d).expect("hex digits always map");
        ev.push((k, true));
        ev.push((k, false));
    }
    ev.push((KEY_SPACE, true));
    ev.push((KEY_SPACE, false));
    ev
}

/// `wtype`-style external command: the configured argv plus the character.
pub fn external_argv(cmd: &[String], c: char) -> Vec<String> {
    let mut v = cmd.to_vec();
    v.push(c.to_string());
    v
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Uinput,
    External,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn euro_is_20ac() {
        let ev = hex_entry_events('€');
        // ctrl+shift+u released, then 2 0 a c, then space
        let down: Vec<u16> = ev.iter().skip(6).filter(|e| e.1).map(|e| e.0).collect();
        assert_eq!(down, vec![3, 11, 30, 46, KEY_SPACE]);
        assert_eq!(
            &ev[..3],
            &[(KEY_LEFTCTRL, true), (KEY_LEFTSHIFT, true), (KEY_U, true)]
        );
    }

    #[test]
    fn every_symbol_has_a_sequence_and_is_balanced() {
        for c in SYMBOLS {
            let ev = hex_entry_events(c);
            let downs = ev.iter().filter(|e| e.1).count();
            assert_eq!(downs * 2, ev.len(), "{c}");
        }
        assert_eq!(SYMBOLS.len(), 30);
    }

    #[test]
    fn external_appends_char() {
        assert_eq!(external_argv(&["wtype".into()], 'ß'), vec!["wtype", "ß"]);
    }
}
