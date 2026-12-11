//! Reading and formatting quantities ("1 1/2 cups", "2-3 tbsp", unicode fractions) and the cooking-unit tables.

fn unicode_fraction_value(c: char) -> Option<f64> {
    match c {
        '½' => Some(0.5),
        '⅓' => Some(1.0 / 3.0),
        '⅔' => Some(2.0 / 3.0),
        '¼' => Some(0.25),
        '¾' => Some(0.75),
        '⅕' => Some(0.2),
        '⅖' => Some(0.4),
        '⅗' => Some(0.6),
        '⅘' => Some(0.8),
        '⅙' => Some(1.0 / 6.0),
        '⅚' => Some(5.0 / 6.0),
        '⅛' => Some(0.125),
        '⅜' => Some(0.375),
        '⅝' => Some(0.625),
        '⅞' => Some(0.875),
        _ => None,
    }
}

/// Parse a single quantity starting at `s[0..]` (integers, decimals, `1/2`, `1 1/2`, `½`, `1½`).
/// Returns `(value, byte_len_consumed, had_fraction)`.
pub(super) fn parse_quantity_at(s: &str) -> Option<(f64, usize, bool)> {
    let first = s.chars().next()?;
    if let Some(uf) = unicode_fraction_value(first) {
        return Some((uf, first.len_utf8(), true));
    }
    if !first.is_ascii_digit() {
        return None;
    }

    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }

    // Decimal like `1.5`
    if i < bytes.len() && bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let val: f64 = s[..i].parse().ok()?;
        return Some((val, i, false));
    }

    let whole: f64 = s[..i].parse().ok()?;

    // Attached unicode fraction like `1½`
    if let Some(ch) = s[i..].chars().next() {
        if let Some(uf) = unicode_fraction_value(ch) {
            return Some((whole + uf, i + ch.len_utf8(), true));
        }
    }

    // Simple fraction `a/b` (avoid dates like `12/07/2026`)
    if bytes.get(i) == Some(&b'/') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
        let mut j = i + 1;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if bytes.get(j) != Some(&b'/') {
            let den: f64 = s[i + 1..j].parse().ok()?;
            if den > 0.0 {
                return Some((whole / den, j, true));
            }
        }
    }

    // Mixed fraction `1 1/2`
    let mut sp = i;
    while sp < bytes.len() && bytes[sp] == b' ' {
        sp += 1;
    }
    if sp > i && bytes.get(sp).is_some_and(u8::is_ascii_digit) {
        let mut n_end = sp;
        while n_end < bytes.len() && bytes[n_end].is_ascii_digit() {
            n_end += 1;
        }
        if bytes.get(n_end) == Some(&b'/') && bytes.get(n_end + 1).is_some_and(u8::is_ascii_digit) {
            let mut d_end = n_end + 1;
            while d_end < bytes.len() && bytes[d_end].is_ascii_digit() {
                d_end += 1;
            }
            if bytes.get(d_end) != Some(&b'/') {
                let num: f64 = s[sp..n_end].parse().ok()?;
                let den: f64 = s[n_end + 1..d_end].parse().ok()?;
                if den > 0.0 {
                    return Some((whole + num / den, d_end, true));
                }
            }
        }
    }

    Some((whole, i, false))
}

pub(super) fn next_unit_token(s: &str) -> (&str, bool) {
    let trimmed = s.trim_start();
    if trimmed.starts_with('°') {
        let after = &trimmed['°'.len_utf8()..];
        let after_trim = after.trim_start();
        if let Some(ch) = after_trim.chars().next() {
            if ch == 'c' || ch == 'C' {
                return ("°c", true);
            }
            if ch == 'f' || ch == 'F' {
                return ("°f", true);
            }
        }
        return ("°", true);
    }
    if trimmed.starts_with('%') {
        return ("%", true);
    }
    let end = trimmed
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(trimmed.len());
    (&trimmed[..end], false)
}

pub(super) fn is_skip_unit(unit_lower: &str) -> bool {
    matches!(
        unit_lower,
        "°" | "°c"
            | "°f"
            | "degree"
            | "degrees"
            | "%"
            | "s"
            | "sec"
            | "secs"
            | "second"
            | "seconds"
            | "min"
            | "mins"
            | "minute"
            | "minutes"
            | "hr"
            | "hrs"
            | "hour"
            | "hours"
            | "cm"
            | "mm"
            | "inch"
            | "inches"
    )
}

pub(super) fn is_cooking_unit(unit_lower: &str) -> bool {
    matches!(
        unit_lower,
        "g" | "gram"
            | "grams"
            | "kg"
            | "mg"
            | "oz"
            | "ounce"
            | "ounces"
            | "lb"
            | "lbs"
            | "pound"
            | "pounds"
            | "ml"
            | "l"
            | "liter"
            | "liters"
            | "dl"
            | "cl"
            | "cup"
            | "cups"
            | "tbsp"
            | "tablespoon"
            | "tablespoons"
            | "tsp"
            | "teaspoon"
            | "teaspoons"
            | "clove"
            | "cloves"
            | "slice"
            | "slices"
            | "piece"
            | "pieces"
            | "pinch"
            | "pinches"
            | "can"
            | "cans"
            | "bunch"
            | "bunches"
            | "egg"
            | "eggs"
            | "stick"
            | "sticks"
            | "drop"
            | "drops"
            | "handful"
            | "handfuls"
            | "sprig"
            | "sprigs"
            | "head"
            | "heads"
            | "stalk"
            | "stalks"
            | "fillet"
            | "fillets"
            | "sheet"
            | "sheets"
            | "dash"
            | "dashes"
            | "serving"
            | "servings"
            | "portion"
            | "portions"
    )
}

pub(super) fn is_range_sep(s: &str) -> Option<usize> {
    let mut i = 0usize;
    let b = s.as_bytes();
    while i < b.len() && b[i] == b' ' {
        i += 1;
    }
    if s[i..].starts_with('-') || s[i..].starts_with('–') {
        let sep_len = s[i..].chars().next().unwrap().len_utf8();
        let mut j = i + sep_len;
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        return Some(j);
    }
    if s[i..].to_ascii_lowercase().starts_with("to ") && i > 0 {
        let mut j = i + 3;
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        return Some(j);
    }
    None
}

pub fn format_qty(val: f64, prefer_fraction: bool) -> String {
    if !val.is_finite() || val <= 0.0 {
        return "0".into();
    }
    if prefer_fraction && val < 12.0 {
        let whole = val.floor();
        let frac = val - whole;
        if frac < 0.025 {
            return format!("{}", (whole.max(1.0)) as u64);
        }
        if 1.0 - frac < 0.025 {
            return format!("{}", (whole + 1.0) as u64);
        }
        const FRACS: &[(u64, u64)] = &[
            (1, 8),
            (1, 4),
            (1, 3),
            (3, 8),
            (1, 2),
            (5, 8),
            (2, 3),
            (3, 4),
            (7, 8),
        ];
        for &(n, d) in FRACS {
            if (frac - (n as f64 / d as f64)).abs() <= 0.025 {
                if whole >= 1.0 {
                    return format!("{} {n}/{d}", whole as u64);
                }
                return format!("{n}/{d}");
            }
        }
    }
    let rounded = (val * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-4 {
        format!("{}", rounded.round() as i64)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}
