//! Subject detection from text and the school timetable.

use super::*;

/// (subject, keywords). A spoken word counts when it starts with a keyword. English names are the canonical ones.
pub const SUBJECT_KEYWORDS: &[(&str, &[&str])] = &[
    (
        "Math",
        &[
            "integral",
            "derivative",
            "derivada",
            "ableitung",
            "derivace",
            "equation",
            "ecuaci",
            "gleichung",
            "rovnic",
            "matrix",
            "matriz",
            "theorem",
            "teorema",
            "logarithm",
            "polynom",
            "trigonom",
            "algebra",
            "geometr",
        ],
    ),
    (
        "Physics",
        &[
            "kirchhoff",
            "voltage",
            "voltaje",
            "spannung",
            "napětí",
            "newton",
            "momentum",
            "resistor",
            "capacitor",
            "kondensator",
            "kondenzátor",
            "velocity",
            "geschwindigkeit",
            "rychlost",
            "ohm",
            "magnetic",
            "fyzik",
            "physik",
            "física",
        ],
    ),
    (
        "German",
        &[
            "konjunktiv",
            "akkusativ",
            "dativ",
            "genitiv",
            "grammatik",
            "adjektiv",
            "präteritum",
            "perfekt",
            "satzbau",
        ],
    ),
    (
        "Biology",
        &[
            "mitosis",
            "mitose",
            "meiosis",
            "meióza",
            "cell",
            "célula",
            "zelle",
            "buňk",
            "dna",
            "photosynth",
            "fotosíntesis",
            "fotosynt",
            "enzyme",
            "enzym",
            "chromosom",
            "genetic",
        ],
    ),
    (
        "Chemistry",
        &[
            "molecule",
            "molécula",
            "molekül",
            "molekul",
            "oxidation",
            "oxidaci",
            "periodic",
            "periodensystem",
            "reaction",
            "reacción",
            "reaktion",
            "reakce",
            "kyselin",
            "covalent",
            "chemie",
            "química",
        ],
    ),
    (
        "History",
        &[
            "revolution",
            "revolución",
            "revolucí",
            "empire",
            "imperio",
            "reich",
            "treaty",
            "tratado",
            "krieg",
            "guerra",
            "válka",
            "dynast",
            "medieval",
            "mittelalter",
            "středověk",
        ],
    ),
    (
        "English",
        &[
            "shakespeare",
            "essay",
            "literature",
            "vocabulary",
            "present perfect",
            "past simple",
        ],
    ),
    (
        "Spanish",
        &["subjuntivo", "pretérito", "conjugaci", "ser y estar"],
    ),
    (
        "Geography",
        &[
            "continent",
            "climate",
            "clima",
            "klima",
            "latitude",
            "population",
            "bevölkerung",
        ],
    ),
    (
        "Computer Science",
        &[
            "algorithm",
            "algoritmo",
            "algorithmus",
            "variable",
            "compiler",
            "programm",
            "recursion",
            "database",
        ],
    ),
];

/// The subject whose keywords are spoken most. `None` when none was heard.
pub fn detect_subject(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let mut best: Option<(&str, usize)> = None;
    for (subject, words) in SUBJECT_KEYWORDS {
        let mut score = 0;
        for w in *words {
            let w = w.trim();
            score += if w.contains(' ') {
                lower.matches(w).count()
            } else {
                tokens.iter().filter(|t| t.starts_with(w)).count()
            };
        }
        if score > 0 && best.is_none_or(|(_, b)| score > b) {
            best = Some((subject, score));
        }
    }
    best.map(|(s, _)| s.to_owned())
}

/// Other languages' names for the canonical subjects, for calendar events and the timetable.
pub(super) const SUBJECT_ALIASES: &[(&str, &[&str])] = &[
    (
        "Math",
        &[
            "math",
            "maths",
            "mathematics",
            "mathe",
            "mathematik",
            "matemáticas",
            "matematicas",
            "matemática",
            "matematika",
            "matika",
        ],
    ),
    (
        "Physics",
        &["physics", "physik", "física", "fisica", "fyzika"],
    ),
    (
        "German",
        &[
            "german",
            "deutsch",
            "alemán",
            "aleman",
            "němčina",
            "nemcina",
            "němčina",
        ],
    ),
    ("Biology", &["biology", "biologie", "biología", "biologia"]),
    ("Chemistry", &["chemistry", "chemie", "química", "quimica"]),
    (
        "History",
        &["history", "geschichte", "historia", "dějepis", "dejepis"],
    ),
    (
        "English",
        &[
            "english",
            "englisch",
            "inglés",
            "ingles",
            "angličtina",
            "anglictina",
        ],
    ),
    (
        "Spanish",
        &[
            "spanish",
            "spanisch",
            "español",
            "espanol",
            "španělština",
            "spanelstina",
        ],
    ),
    (
        "Geography",
        &[
            "geography",
            "geografie",
            "geografía",
            "erdkunde",
            "zeměpis",
            "zemepis",
        ],
    ),
    (
        "Computer Science",
        &[
            "computer science",
            "informatik",
            "informática",
            "informatica",
            "ict",
            "cs",
        ],
    ),
];

/// The canonical subject a spoken or written word names ("fyziky" -> "Physics"): an exact alias, or a longer alias
/// with its last letter cut so that "fyziky" and "matiky" match too.
pub fn alias_canonical(word: &str) -> Option<&'static str> {
    let w = word.trim().to_lowercase();
    if w.is_empty() {
        return None;
    }
    for (canon, aliases) in SUBJECT_ALIASES {
        for a in *aliases {
            if w == *a
                || (a.chars().count() >= 6
                    && w.starts_with(&a[..a.char_indices().last().map_or(0, |(i, _)| i)]))
            {
                return Some(canon);
            }
        }
    }
    None
}

/// A subject name folded to its canonical English one ("Fyzika" -> "Physics"); unknown names stay as written.
pub fn canonical_subject(name: &str) -> String {
    alias_canonical(name)
        .map(str::to_owned)
        .unwrap_or_else(|| clean_subject(name))
}

/// A subject name safe as a folder name: letters, digits, space, `-`, `_`; first letter upper case; at most 40 characters.
pub fn clean_subject(raw: &str) -> String {
    let s: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .take(40)
        .collect();
    let s = s.trim().to_owned();
    let mut cs = s.chars();
    match cs.next() {
        Some(f) => f.to_uppercase().collect::<String>() + cs.as_str(),
        None => String::new(),
    }
}

/// Where a class belongs: the name said by hand wins, then the timetable, then the spoken keywords, else "General".
pub fn resolve_subject(explicit: &str, timetable: Option<&str>, transcript: &str) -> String {
    let e = clean_subject(explicit);
    if !e.is_empty() {
        return canonical_subject(&e);
    }
    if let Some(t) = timetable.map(clean_subject).filter(|t| !t.is_empty()) {
        return canonical_subject(&t);
    }
    detect_subject(transcript).unwrap_or_else(|| "General".into())
}

// ------------------------------------------------------------------ timetable

/// One lesson of the weekly timetable (`day` 0 = Monday, minutes since midnight).
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub day: u32,
    pub start: u32,
    pub end: u32,
    pub subject: String,
}

pub(super) fn day_index(key: &str) -> Option<u32> {
    let k = key.trim().to_lowercase();
    ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
        .iter()
        .position(|d| k.starts_with(d))
        .map(|i| i as u32)
}

pub(super) fn hhmm(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// `mon = ["08:00-08:45 Math", "08:55-09:40 Physics"]` -> slots. Bad entries are skipped.
pub fn parse_timetable(table: &BTreeMap<String, Vec<String>>) -> Vec<Slot> {
    let mut out = Vec::new();
    for (key, entries) in table {
        let Some(day) = day_index(key) else { continue };
        for e in entries {
            let Some((range, subject)) = e.trim().split_once(char::is_whitespace) else {
                continue;
            };
            let Some((a, b)) = range.split_once('-') else {
                continue;
            };
            let (Some(start), Some(end)) = (hhmm(a), hhmm(b)) else {
                continue;
            };
            let subject = clean_subject(subject);
            if !subject.is_empty() && end > start {
                out.push(Slot {
                    day,
                    start,
                    end,
                    subject,
                });
            }
        }
    }
    out
}

/// The lesson running at `minute` of weekday `day` (a lesson counts from 10 minutes before it starts).
pub fn timetable_subject(slots: &[Slot], day: u32, minute: u32) -> Option<String> {
    slots
        .iter()
        .find(|s| s.day == day && minute + 10 >= s.start && minute < s.end)
        .map(|s| s.subject.clone())
}

/// The lesson that runs now (by the clock).
pub fn timetable_subject_now(slots: &[Slot]) -> Option<String> {
    use chrono::{Datelike, Timelike};
    let n = chrono::Local::now();
    timetable_subject(
        slots,
        n.weekday().num_days_from_monday(),
        n.hour() * 60 + n.minute(),
    )
}
