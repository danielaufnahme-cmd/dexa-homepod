//! Finding flight and train numbers in calendar text: airline codes, train kinds and the number rules.

/// IATA airline codes that count as a flight number prefix.
pub(super) const AIRLINES: &[&str] = &[
    "FR", "IB", "LH", "BA", "AF", "KL", "U2", "W6", "VY", "UX", "TP", "AZ", "LX", "OS", "SN", "SK",
    "AY", "DY", "D8", "TK", "PC", "EK", "QR", "EY", "AA", "DL", "UA", "AC", "OK", "QS", "LO", "RO",
    "FB", "JU", "OU", "A3", "EI", "EW", "DE", "X3", "4U", "HV", "TO", "V7", "I2", "NT", "YW", "LS",
    "BY", "W4", "W9", "RK", "WK", "XQ", "PS", "BT", "FI", "LG", "KM", "MS", "ET", "SQ", "CX", "QF",
    "NH", "JL", "KE", "OZ", "AI", "TG", "MH", "BR", "CI", "CA", "MU", "CZ", "WN", "B6", "AS", "F9",
    "NK", "WS", "AM", "LA", "AV", "CM", "G3", "AR", "NZ", "VS",
];

/// Train categories written exactly like this…
pub(super) const TRAIN_EXACT: &[&str] = &[
    "IC", "EC", "RJ", "EN", "NJ", "RE", "RB", "SC", "LE", "IR", "Ex", "Os", "Sp", "R",
];
/// …and the longer ones in any letter case.
pub(super) const TRAIN_ANY_CASE: &[&str] = &[
    "ICE", "ECE", "RJX", "TGV", "AVE", "AVLO", "IRE", "EST", "THA", "ALVIA", "TALGO",
];

pub(super) fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect()
}

fn is_digits(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit())
}

/// A flight number in the text: `FR1234`, `IB 3456`, `LH1120` → "FR1234". Airline codes must be
/// in capitals and known, so "at 1500" or "to 2026" are not flights.
pub fn parse_flight_code(text: &str) -> Option<String> {
    let w = words(text);
    for (i, tok) in w.iter().enumerate() {
        if !tok.is_ascii() {
            continue;
        }
        if AIRLINES.contains(tok) && w.get(i + 1).is_some_and(|n| is_digits(n, 4)) {
            return Some(format!("{tok}{}", w[i + 1]));
        }
        if tok.len() >= 3
            && tok.len() <= 6
            && AIRLINES.contains(&&tok[..2])
            && is_digits(&tok[2..], 4)
        {
            return Some((*tok).to_owned());
        }
    }
    None
}

/// A train in the text: `ICE 592`, `RJ71`, `AVE 3142`, `Ex 142` → "ICE 592".
pub fn parse_train_code(text: &str) -> Option<String> {
    let category = |s: &str| -> Option<String> {
        if TRAIN_EXACT.contains(&s) {
            return Some(s.to_owned());
        }
        let up = s.to_uppercase();
        TRAIN_ANY_CASE.contains(&up.as_str()).then_some(up)
    };
    let w = words(text);
    for (i, tok) in w.iter().enumerate() {
        if !tok.is_ascii() {
            continue;
        }
        if let (Some(cat), Some(num)) = (category(tok), w.get(i + 1)) {
            // A lone "R" needs a real train number, not "R 2".
            if is_digits(num, 5) && (cat != "R" || num.len() >= 3) {
                return Some(format!("{cat} {num}"));
            }
        }
        let split = tok.find(|c: char| c.is_ascii_digit()).unwrap_or(tok.len());
        if split >= 2 && split < tok.len() && is_digits(&tok[split..], 5) {
            if let Some(cat) = category(&tok[..split]) {
                return Some(format!("{cat} {}", &tok[split..]));
            }
        }
    }
    None
}
