//! Finding the route (from, to) and a whole trip in calendar text; the text is data only, never run.

use super::codes::{
    parse_flight_code, parse_train_code, words, AIRLINES, TRAIN_ANY_CASE, TRAIN_EXACT,
};

fn has_word(lower: &str, list: &[&str]) -> bool {
    lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|t| list.contains(&t))
}

fn is_place_word(w: &str) -> bool {
    let first_upper = w.chars().next().is_some_and(char::is_uppercase);
    let lower = w.to_lowercase();
    first_upper
        && !w.chars().any(|c| c.is_ascii_digit())
        && ![
            "flight", "flug", "vuelo", "let", "train", "zug", "tren", "vlak", "trip", "reise",
            "viaje", "terminal", "gate", "platform", "gleis",
        ]
        .contains(&lower.as_str())
        && !AIRLINES.contains(&w)
        && !TRAIN_EXACT.contains(&w)
        && !TRAIN_ANY_CASE.contains(&w.to_uppercase().as_str())
}

/// Up to three place words at the end of `text` (walking backwards).
fn place_before(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for w in text.split_whitespace().rev() {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        if w.is_empty() || !is_place_word(w) || out.len() == 3 {
            break;
        }
        out.push(w);
    }
    out.reverse();
    out.join(" ")
}

/// Up to three place words at the start of `text`.
fn place_after(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for raw in text.split_whitespace() {
        let w = raw.trim_matches(|c: char| !c.is_alphanumeric());
        if w.is_empty() || !is_place_word(w) || out.len() == 3 {
            break;
        }
        out.push(w);
        if raw.ends_with([',', '.', ';', ')', ':']) {
            break;
        }
    }
    out.join(" ")
}

/// Origin and destination: "Prague → Madrid", "PRG-MAD", "from Prague to Madrid", "nach Wien".
pub fn parse_route(text: &str) -> (String, String) {
    for arrow in ["→", "➝", "->", " – ", " — ", " - "] {
        if let Some(p) = text.find(arrow) {
            let (a, b) = (
                place_before(&text[..p]),
                place_after(&text[p + arrow.len()..]),
            );
            if !a.is_empty() && !b.is_empty() {
                return (a, b);
            }
        }
    }
    // Airport codes: PRG-MAD
    for tok in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')')) {
        if let Some((a, b)) = tok.split_once(['-', '–', '/']) {
            let code = |s: &str| s.len() == 3 && s.bytes().all(|c| c.is_ascii_uppercase());
            if code(a) && code(b) {
                return (a.to_owned(), b.to_owned());
            }
        }
    }
    for (from, to) in [
        (" from ", " to "),
        (" von ", " nach "),
        (" de ", " a "),
        (" z ", " do "),
        (" ab ", " nach "),
    ] {
        let padded = format!(" {text} ");
        if let Some(pf) = padded.find(from) {
            let rest = &padded[pf + from.len()..];
            if let Some(pt) = rest.find(to) {
                let (a, b) = (
                    place_after(&rest[..pt]),
                    place_after(&rest[pt + to.len()..]),
                );
                if !a.is_empty() && !b.is_empty() {
                    return (a, b);
                }
            }
        }
    }
    for to in [" to ", " nach ", " do "] {
        if let Some(p) = text.find(to) {
            let b = place_after(&text[p + to.len()..]);
            if !b.is_empty() {
                return (String::new(), b);
            }
        }
    }
    (String::new(), String::new())
}

/// The short value after one of `keys` ("gate b14" → "B14").
fn value_after(text: &str, keys: &[&str]) -> String {
    let w = words(text);
    for (i, tok) in w.iter().enumerate() {
        if keys.contains(&tok.to_lowercase().as_str()) {
            if let Some(v) = w
                .get(i + 1)
                .filter(|v| v.len() <= 4 && v.chars().any(|c| c.is_ascii_digit()))
            {
                return v.to_uppercase();
            }
        }
    }
    String::new()
}

/// What a calendar event (or a sentence) says about a trip.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedTrip {
    pub kind: String,
    pub code: String,
    pub origin: String,
    pub destination: String,
    pub terminal: String,
    pub gate: String,
    pub platform: String,
}

/// Is this calendar event a trip? `summary` decides; `details` (description, location) only add facts.
pub fn parse_trip(summary: &str, details: &str) -> Option<ParsedTrip> {
    let lower = summary.to_lowercase();
    let all = format!("{summary} {details}");
    let flight_word = has_word(
        &lower,
        &["flight", "flug", "vuelo", "let", "letadlo", "abflug"],
    );
    let train_word = has_word(&lower, &["train", "zug", "tren", "vlak", "bahn", "railjet"]);
    let trip_word = has_word(
        &lower,
        &[
            "trip", "journey", "reise", "viaje", "výlet", "cesta", "bus", "ferry", "fähre",
        ],
    );

    let (kind, code) = if let Some(code) = parse_flight_code(summary) {
        ("flight", code)
    } else if let Some(code) = parse_train_code(summary) {
        ("train", code)
    } else if flight_word {
        ("flight", parse_flight_code(details).unwrap_or_default())
    } else if train_word {
        ("train", parse_train_code(details).unwrap_or_default())
    } else if trip_word {
        ("trip", String::new())
    } else {
        return None;
    };
    let (mut origin, mut destination) = parse_route(summary);
    if destination.is_empty() {
        (origin, destination) = parse_route(details);
    }
    Some(ParsedTrip {
        kind: kind.into(),
        code,
        origin,
        destination,
        terminal: value_after(&all, &["terminal"]),
        gate: value_after(&all, &["gate", "flugsteig", "puerta"]),
        platform: value_after(
            &all,
            &[
                "platform",
                "gleis",
                "andén",
                "anden",
                "nástupiště",
                "nastupiste",
                "track",
                "voie",
                "bahnsteig",
            ],
        ),
    })
}
