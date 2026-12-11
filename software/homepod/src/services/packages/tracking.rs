//! Reading carriers and tracking numbers out of email text.

fn has_word(lower: &str, word: &str) -> bool {
    lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|t| t == word)
}

/// The carrier or shop named in a piece of (lower-case) text.
pub fn carrier_hint(lower: &str) -> Option<&'static str> {
    if lower.contains("aliexpress") || lower.contains("cainiao") {
        Some("AliExpress")
    } else if lower.contains("nkon") {
        Some("NKON")
    } else if lower.contains("amazon") {
        Some("Amazon")
    } else if lower.contains("correos") {
        Some("Correos")
    } else if lower.contains("dhl") {
        Some("DHL")
    } else if has_word(lower, "ups") || lower.contains("united parcel") {
        Some("UPS")
    } else if has_word(lower, "gls") {
        Some("GLS")
    } else {
        None
    }
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

pub(super) fn all_alnum(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// A token whose shape alone says it is a tracking number. `Some("")` = a postal (S10) number of
/// a country we have no carrier name for.
pub fn carrier_of_number(token: &str) -> Option<&'static str> {
    let t = token;
    if !t.is_ascii() {
        return None;
    }
    let n = t.len();
    if n == 18 && t.starts_with("1Z") && all_alnum(t) {
        return Some("UPS");
    }
    if n == 15 && t.starts_with("TBA") && all_digits(&t[3..]) {
        return Some("Amazon");
    }
    if n == 16 && t.starts_with("LP") && all_digits(&t[2..]) {
        return Some("AliExpress");
    }
    if n == 23 && t.starts_with("PQ") && all_alnum(t) {
        return Some("Correos");
    }
    if (n >= 15 && t.starts_with("JJD") && all_digits(&t[3..]))
        || (n >= 12 && t.starts_with("JVGL") && all_digits(&t[4..]))
    {
        return Some("DHL");
    }
    // UPU S10: two letters, nine digits, two-letter country.
    if n == 13
        && t[..2].bytes().all(|b| b.is_ascii_uppercase())
        && all_digits(&t[2..11])
        && t[11..].bytes().all(|b| b.is_ascii_uppercase())
    {
        return Some(match &t[11..] {
            "CN" => "AliExpress",
            "ES" => "Correos",
            "DE" => "DHL",
            _ => "",
        });
    }
    None
}

const NUMBER_KEYWORDS: &[&str] = &[
    "tracking number",
    "tracking no",
    "tracking id",
    "tracking code",
    "tracking:",
    "track your",
    "sendungsnummer",
    "sendungsverfolgung",
    "paketnummer",
    "número de seguimiento",
    "numero de seguimiento",
    "número de envío",
    "numero de envio",
    "código de envío",
    "codigo de envio",
    "číslo zásilky",
    "cislo zasilky",
    "sledování zásilky",
    "parcel number",
    "shipment number",
    "waybill",
    "awb",
];

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
}

/// A number written right after "tracking number" and its friends.
fn number_after_keyword(lower: &str) -> Option<String> {
    for kw in NUMBER_KEYWORDS {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(kw) {
            let start = from + pos + kw.len();
            let tail: String = lower[start..].chars().take(80).collect();
            for tok in tokens(&tail).take(6) {
                let digits = tok.bytes().filter(u8::is_ascii_digit).count();
                if (8..=30).contains(&tok.len()) && digits >= 6 {
                    return Some(tok.to_ascii_uppercase());
                }
            }
            from = start;
        }
    }
    None
}

/// Amazon order number `123-1234567-1234567` (used when the email has no TBA tracking number).
fn amazon_order(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let shape = [3usize, 7, 7];
    let mut i = 0;
    'outer: while i + 19 <= b.len() {
        if i > 0 && b[i - 1].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        let mut j = i;
        for (k, len) in shape.iter().enumerate() {
            if j + len > b.len() || !b[j..j + len].iter().all(u8::is_ascii_digit) {
                i += 1;
                continue 'outer;
            }
            j += len;
            if k < 2 {
                if b.get(j) != Some(&b'-') {
                    i += 1;
                    continue 'outer;
                }
                j += 1;
            }
        }
        if b.get(j).is_some_and(u8::is_ascii_digit) {
            i += 1;
            continue;
        }
        return Some(text[i..j].to_owned());
    }
    None
}

/// Carrier and tracking number in a text. `hint` = carrier named by the sender or the subject.
pub fn find_tracking(text: &str, hint: Option<&'static str>) -> Option<(String, String)> {
    // 1. Numbers that can only be tracking numbers.
    for tok in tokens(text) {
        let up = tok.to_ascii_uppercase();
        // Lower-case words never count: "1Zabc…" style numbers are printed in capitals.
        if up != tok && !tok.starts_with("1z") {
            continue;
        }
        if let Some(carrier) = carrier_of_number(&up) {
            let carrier = hint
                .or((!carrier.is_empty()).then_some(carrier))
                .unwrap_or("Post");
            return Some((carrier.to_owned(), up));
        }
    }
    let lower = text.to_lowercase();
    let carrier = hint.or_else(|| carrier_hint(&lower));
    // 2. "Tracking number: …"
    if let Some(number) = number_after_keyword(&lower) {
        return Some((carrier.unwrap_or("Post").to_owned(), number));
    }
    // 3. Carriers with plain digit numbers, only when the carrier is known.
    match carrier {
        Some(c @ ("DHL" | "GLS")) => {
            let lens: &[usize] = if c == "DHL" { &[10, 12, 20] } else { &[11, 12] };
            tokens(text)
                .find(|t| all_digits(t) && lens.contains(&t.len()))
                .map(|t| (c.to_owned(), t.to_owned()))
        }
        Some("Amazon") => amazon_order(text).map(|n| ("Amazon".to_owned(), n)),
        _ => None,
    }
}
