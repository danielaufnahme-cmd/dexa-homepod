//! The ThinkPad-style US keyboard: 15 units wide, 5 rows, positions in key units.

use crate::keys::*;
use crate::sticky::Mod;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyAction {
    Code(u16),
    Mod(Mod),
    Fn,
    Symbols,
}

#[derive(Clone, Debug)]
pub struct KeyDef {
    pub action: KeyAction,
    pub base: &'static str,
    pub shift: &'static str,
    /// Label and code on the Fn layer.
    pub fn_layer: Option<(&'static str, u16)>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[cfg(test)]
const COLS: f32 = 15.0;
#[cfg(test)]
const ROWS: f32 = 5.0;

struct Spec {
    action: KeyAction,
    base: &'static str,
    shift: &'static str,
    fn_layer: Option<(&'static str, u16)>,
    w: f32,
}

fn s(code: u16, base: &'static str, shift: &'static str) -> Spec {
    Spec {
        action: KeyAction::Code(code),
        base,
        shift,
        fn_layer: None,
        w: 1.0,
    }
}

fn wide(mut sp: Spec, w: f32) -> Spec {
    sp.w = w;
    sp
}

fn with_fn(mut sp: Spec, label: &'static str, code: u16) -> Spec {
    sp.fn_layer = Some((label, code));
    sp
}

fn m(md: Mod, label: &'static str, w: f32) -> Spec {
    Spec {
        action: KeyAction::Mod(md),
        base: label,
        shift: label,
        fn_layer: None,
        w,
    }
}

fn letters(row: &str, codes: &[u16]) -> Vec<Spec> {
    const UP: [&str; 26] = [
        "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R",
        "S", "T", "U", "V", "W", "X", "Y", "Z",
    ];
    row.chars()
        .zip(codes)
        .map(|(c, &k)| {
            s(
                k,
                UP[(c as u8 - b'a') as usize],
                UP[(c as u8 - b'a') as usize],
            )
        })
        .collect()
}

pub fn keyboard() -> Vec<KeyDef> {
    let digits: [(&str, &str, &str, u16); 10] = [
        ("1", "!", "F1", 59),
        ("2", "@", "F2", 60),
        ("3", "#", "F3", 61),
        ("4", "$", "F4", 62),
        ("5", "%", "F5", 63),
        ("6", "^", "F6", 64),
        ("7", "&", "F7", 65),
        ("8", "*", "F8", 66),
        ("9", "(", "F9", 67),
        ("0", ")", "F10", 68),
    ];
    let mut r0 = vec![s(KEY_ESC, "Esc", "Esc")];
    for (i, (b, sh, fl, fc)) in digits.iter().enumerate() {
        r0.push(with_fn(s(2 + i as u16, b, sh), fl, *fc));
    }
    r0.push(with_fn(s(12, "-", "_"), "F11", 87));
    r0.push(with_fn(s(13, "=", "+"), "F12", 88));
    r0.push(with_fn(
        wide(s(KEY_BACKSPACE, "Bksp", "Bksp"), 2.0),
        "Del",
        111,
    ));
    // That is 1 + 10 + 2 + 2 = 15 units; with 1-unit Esc, 10 digits, '-', '=' and a 2-unit Backspace.
    let mut r1 = vec![wide(s(KEY_TAB, "Tab", "Tab"), 1.5)];
    r1.extend(letters(
        "qwertyuiop",
        &[16, 17, 18, 19, 20, 21, 22, 23, 24, 25],
    ));
    r1.push(s(26, "[", "{"));
    r1.push(s(27, "]", "}"));
    r1.push(wide(s(43, "\\", "|"), 1.5));
    let mut r2 = vec![wide(s(41, "`", "~"), 1.75)];
    r2.extend(letters("asdfghjkl", &[30, 31, 32, 33, 34, 35, 36, 37, 38]));
    r2.push(s(39, ";", ":"));
    r2.push(s(40, "'", "\""));
    r2.push(wide(s(KEY_ENTER, "Enter", "Enter"), 2.25));
    let mut r3 = vec![m(Mod::Shift, "Shift", 2.25)];
    r3.extend(letters("zxcvbnm", &[44, 45, 46, 47, 48, 49, 50]));
    r3.push(s(51, ",", "<"));
    r3.push(s(52, ".", ">"));
    r3.push(s(53, "/", "?"));
    r3.push(m(Mod::Shift, "Shift", 2.75));

    let mut out = Vec::new();
    for (y, row) in [r0, r1, r2, r3].into_iter().enumerate() {
        let mut x = 0.0;
        for sp in row {
            out.push(KeyDef {
                action: sp.action,
                base: sp.base,
                shift: sp.shift,
                fn_layer: sp.fn_layer,
                x,
                y: y as f32,
                w: sp.w,
                h: 1.0,
            });
            x += sp.w;
        }
    }
    // Bottom row.
    let bottom: Vec<Spec> = vec![
        Spec {
            action: KeyAction::Fn,
            base: "Fn",
            shift: "Fn",
            fn_layer: None,
            w: 1.25,
        },
        m(Mod::Ctrl, "Ctrl", 1.25),
        m(Mod::Super, "Super", 1.25),
        m(Mod::Alt, "Alt", 1.25),
        wide(s(KEY_SPACE, "", ""), 6.0),
        Spec {
            action: KeyAction::Symbols,
            base: "\u{00e4}\u{20ac}",
            shift: "\u{00e4}\u{20ac}",
            fn_layer: None,
            w: 1.0,
        },
        with_fn(s(105, "\u{2190}", "\u{2190}"), "Home", 102),
    ];
    let mut x = 0.0;
    for sp in bottom {
        out.push(KeyDef {
            action: sp.action,
            base: sp.base,
            shift: sp.shift,
            fn_layer: sp.fn_layer,
            x,
            y: 4.0,
            w: sp.w,
            h: 1.0,
        });
        x += sp.w;
    }
    // Up / Down share one cell, half a row each; then Right.
    out.push(KeyDef {
        action: KeyAction::Code(103),
        base: "\u{2191}",
        shift: "\u{2191}",
        fn_layer: Some(("PgUp", 104)),
        x,
        y: 4.0,
        w: 1.0,
        h: 0.5,
    });
    out.push(KeyDef {
        action: KeyAction::Code(108),
        base: "\u{2193}",
        shift: "\u{2193}",
        fn_layer: Some(("PgDn", 109)),
        x,
        y: 4.5,
        w: 1.0,
        h: 0.5,
    });
    x += 1.0;
    out.push(KeyDef {
        action: KeyAction::Code(106),
        base: "\u{2192}",
        shift: "\u{2192}",
        fn_layer: Some(("End", 107)),
        x,
        y: 4.0,
        w: 1.0,
        h: 1.0,
    });
    out
}

/// What a key shows and sends right now.
pub fn resolve(k: &KeyDef, shift_on: bool, fn_on: bool) -> (String, Option<u16>) {
    if fn_on {
        if let Some((label, code)) = k.fn_layer {
            return (label.to_string(), Some(code));
        }
    }
    let label = if shift_on { k.shift } else { k.base };
    let code = match k.action {
        KeyAction::Code(c) => Some(c),
        _ => None,
    };
    (label.to_string(), code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_exactly_15_units_and_do_not_overlap() {
        let keys = keyboard();
        for row in 0..4 {
            let r: Vec<&KeyDef> = keys.iter().filter(|k| k.y == row as f32).collect();
            let total: f32 = r.iter().map(|k| k.w).sum();
            assert_eq!(total, COLS, "row {row}");
            for pair in r.windows(2) {
                assert_eq!(pair[0].x + pair[0].w, pair[1].x);
            }
        }
        let bottom: f32 = keys
            .iter()
            .filter(|k| k.y == 4.0 || k.y == 4.5)
            .map(|k| k.w)
            .sum::<f32>()
            - 1.0; // up+down share a cell
        assert_eq!(bottom, COLS);
        assert!(keys.iter().all(|k| k.x + k.w <= COLS && k.y + k.h <= ROWS));
    }

    #[test]
    fn full_us_letter_and_digit_coverage() {
        let keys = keyboard();
        for c in r#"abcdefghijklmnopqrstuvwxyz0123456789-=[]\;',./`"#.chars() {
            let (code, _) = char_key(c).unwrap();
            assert!(
                keys.iter().any(|k| k.action == KeyAction::Code(code)),
                "missing {c}"
            );
        }
        for code in [
            KEY_ESC,
            KEY_TAB,
            KEY_ENTER,
            KEY_BACKSPACE,
            KEY_SPACE,
            103,
            105,
            106,
            108,
        ] {
            assert!(
                keys.iter().any(|k| k.action == KeyAction::Code(code)),
                "missing code {code}"
            );
        }
    }

    #[test]
    fn fn_layer_reaches_f1_to_f12() {
        let keys = keyboard();
        let mut f: Vec<u16> = keys
            .iter()
            .filter_map(|k| resolve(k, false, true).1)
            .filter(|&c| (59..=68).contains(&c) || c == 87 || c == 88)
            .collect();
        f.sort();
        assert_eq!(f.len(), 12);
    }

    #[test]
    fn shift_changes_label_not_code() {
        let keys = keyboard();
        let one = keys
            .iter()
            .find(|k| k.action == KeyAction::Code(2))
            .unwrap();
        assert_eq!(resolve(one, false, false), ("1".into(), Some(2)));
        assert_eq!(resolve(one, true, false), ("!".into(), Some(2)));
        assert_eq!(resolve(one, false, true), ("F1".into(), Some(59)));
    }
}
