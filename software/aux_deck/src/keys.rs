//! Linux evdev key codes, the US layout and the `SUPER+SHIFT+S` combo parser.

pub const KEY_ESC: u16 = 1;
pub const KEY_BACKSPACE: u16 = 14;
pub const KEY_TAB: u16 = 15;
pub const KEY_ENTER: u16 = 28;
pub const KEY_LEFTCTRL: u16 = 29;
pub const KEY_LEFTSHIFT: u16 = 42;
pub const KEY_LEFTALT: u16 = 56;
pub const KEY_SPACE: u16 = 57;
pub const KEY_LEFTMETA: u16 = 125;
pub const KEY_U: u16 = 22;
pub const KEY_MAX_USED: u16 = 248;

pub const BTN_LEFT: u16 = 0x110;
pub const BTN_RIGHT: u16 = 0x111;
pub const BTN_MIDDLE: u16 = 0x112;

/// Letters in evdev order: rows q-p, a-l, z-m.
const LETTERS: [(char, u16); 26] = [
    ('q', 16),
    ('w', 17),
    ('e', 18),
    ('r', 19),
    ('t', 20),
    ('y', 21),
    ('u', 22),
    ('i', 23),
    ('o', 24),
    ('p', 25),
    ('a', 30),
    ('s', 31),
    ('d', 32),
    ('f', 33),
    ('g', 34),
    ('h', 35),
    ('j', 36),
    ('k', 37),
    ('l', 38),
    ('z', 44),
    ('x', 45),
    ('c', 46),
    ('v', 47),
    ('b', 48),
    ('n', 49),
    ('m', 50),
];

/// Digits 1..9,0 are codes 2..=11.
fn digit_code(d: char) -> Option<u16> {
    match d {
        '1'..='9' => Some(2 + (d as u16 - '1' as u16)),
        '0' => Some(11),
        _ => None,
    }
}

/// (unshifted char, shifted char, code) for the punctuation keys of a US keyboard.
const PUNCT: [(char, char, u16); 11] = [
    ('-', '_', 12),
    ('=', '+', 13),
    ('[', '{', 26),
    (']', '}', 27),
    (';', ':', 39),
    ('\'', '"', 40),
    ('`', '~', 41),
    ('\\', '|', 43),
    (',', '<', 51),
    ('.', '>', 52),
    ('/', '?', 53),
];
const SHIFTED_DIGITS: &str = "!@#$%^&*()";

/// Key code and "needs Shift" for one ASCII character on a US layout.
pub fn char_key(c: char) -> Option<(u16, bool)> {
    if c == ' ' {
        return Some((KEY_SPACE, false));
    }
    if c == '\n' {
        return Some((KEY_ENTER, false));
    }
    if c == '\t' {
        return Some((KEY_TAB, false));
    }
    if let Some(&(_, code)) = LETTERS.iter().find(|(l, _)| *l == c.to_ascii_lowercase()) {
        return Some((code, c.is_ascii_uppercase()));
    }
    if let Some(code) = digit_code(c) {
        return Some((code, false));
    }
    if let Some(i) = SHIFTED_DIGITS.find(c) {
        return digit_code(if i == 9 {
            '0'
        } else {
            (b'1' + i as u8) as char
        })
        .map(|k| (k, true));
    }
    PUNCT.iter().find_map(|&(a, b, k)| {
        if c == a {
            Some((k, false))
        } else if c == b {
            Some((k, true))
        } else {
            None
        }
    })
}

/// Evdev code for a hex digit (used by Unicode entry).
pub fn hex_digit_key(d: char) -> Option<u16> {
    match d.to_ascii_lowercase() {
        c @ '0'..='9' => digit_code(c),
        c @ 'a'..='f' => LETTERS.iter().find(|(l, _)| *l == c).map(|&(_, k)| k),
        _ => None,
    }
}

/// Code for one name of a combo (`SUPER`, `F5`, `enter`, `s`, ...).
pub fn name_to_code(name: &str) -> Option<u16> {
    let n = name.trim().to_ascii_lowercase();
    let code = match n.as_str() {
        "super" | "meta" | "win" | "logo" | "mod4" => KEY_LEFTMETA,
        "ctrl" | "control" => KEY_LEFTCTRL,
        "shift" => KEY_LEFTSHIFT,
        "alt" => KEY_LEFTALT,
        "esc" | "escape" => KEY_ESC,
        "tab" => KEY_TAB,
        "enter" | "return" => KEY_ENTER,
        "space" => KEY_SPACE,
        "backspace" => KEY_BACKSPACE,
        "delete" | "del" => 111,
        "insert" => 110,
        "home" => 102,
        "end" => 107,
        "pageup" | "pgup" => 104,
        "pagedown" | "pgdn" => 109,
        "up" => 103,
        "down" => 108,
        "left" => 105,
        "right" => 106,
        "print" | "printscreen" => 99,
        "mute" => 113,
        "volumedown" => 114,
        "volumeup" => 115,
        "playpause" => 164,
        _ => {
            if let Some(num) = n.strip_prefix('f').and_then(|x| x.parse::<u16>().ok()) {
                return match num {
                    1..=10 => Some(58 + num),
                    11 => Some(87),
                    12 => Some(88),
                    _ => None,
                };
            }
            let mut chars = n.chars();
            return match (chars.next(), chars.next()) {
                (Some(c), None) => char_key(c).map(|(k, _)| k),
                _ => None,
            };
        }
    };
    Some(code)
}

/// `"SUPER+SHIFT+S"` -> codes in press order (modifiers first as written).
pub fn parse_combo(s: &str) -> Result<Vec<u16>, String> {
    let parts: Vec<&str> = s.split('+').map(str::trim).collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Err(format!("empty key name in combo '{s}'"));
    }
    parts
        .iter()
        .map(|p| name_to_code(p).ok_or_else(|| format!("unknown key '{p}' in combo '{s}'")))
        .collect()
}

/// Press order, then release in reverse.
pub fn combo_events(codes: &[u16]) -> Vec<(u16, bool)> {
    codes
        .iter()
        .map(|&c| (c, true))
        .chain(codes.iter().rev().map(|&c| (c, false)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combo_parses_modifiers_and_key() {
        assert_eq!(
            parse_combo("SUPER+SHIFT+S").unwrap(),
            vec![KEY_LEFTMETA, KEY_LEFTSHIFT, 31]
        );
        assert_eq!(
            parse_combo("ctrl + alt + Delete").unwrap(),
            vec![KEY_LEFTCTRL, KEY_LEFTALT, 111]
        );
        assert_eq!(parse_combo("SUPER+7").unwrap(), vec![KEY_LEFTMETA, 8]);
        assert_eq!(parse_combo("F12").unwrap(), vec![88]);
    }

    #[test]
    fn combo_rejects_garbage() {
        assert!(parse_combo("SUPER+").is_err());
        assert!(parse_combo("SUPER+banana").is_err());
        assert!(parse_combo("").is_err());
        assert!(parse_combo("F13").is_err());
    }

    #[test]
    fn combo_events_release_in_reverse() {
        let ev = combo_events(&[KEY_LEFTMETA, 31]);
        assert_eq!(
            ev,
            vec![
                (KEY_LEFTMETA, true),
                (31, true),
                (31, false),
                (KEY_LEFTMETA, false)
            ]
        );
    }

    #[test]
    fn us_layout_chars() {
        assert_eq!(char_key('a'), Some((30, false)));
        assert_eq!(char_key('A'), Some((30, true)));
        assert_eq!(char_key('!'), Some((2, true)));
        assert_eq!(char_key(')'), Some((11, true)));
        assert_eq!(char_key('?'), Some((53, true)));
        assert_eq!(char_key('ä'), None);
    }

    #[test]
    fn hex_digits() {
        assert_eq!(hex_digit_key('0'), Some(11));
        assert_eq!(hex_digit_key('f'), Some(33));
        assert_eq!(hex_digit_key('A'), Some(30));
        assert_eq!(hex_digit_key('g'), None);
    }
}
