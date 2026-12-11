//! File names for notes and the "Ask My Classes" scoring.

/// `kirchhoffs-laws`: lower case ASCII, accents folded, `-` between words.
pub fn slugify(s: &str, max: usize) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'ě' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' | 'ů' => 'u',
            'ý' => 'y',
            'ñ' | 'ň' => 'n',
            'č' | 'ç' => 'c',
            'ř' => 'r',
            'š' | 'ß' => 's',
            'ž' => 'z',
            'ď' => 'd',
            'ť' => 't',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() && c != '\'' {
            out.push('-');
        }
    }
    let out: String = out.trim_matches('-').chars().take(max).collect();
    let out = out.trim_matches('-').to_owned();
    if out.is_empty() {
        "class".into()
    } else {
        out
    }
}

// ------------------------------------------------------------------ "Ask My Classes" scoring

pub(super) const STOP_WORDS: &[&str] = &[
    // English
    "what",
    "did",
    "the",
    "say",
    "said",
    "about",
    "my",
    "teacher",
    "how",
    "does",
    "was",
    "were",
    "and",
    "for",
    "with",
    "that",
    "this",
    "from",
    "have",
    "has",
    "are",
    "can",
    "you",
    "tell",
    "me",
    "last",
    "week",
    // Spanish
    "qué",
    "que",
    "dijo",
    "mi",
    "profesor",
    "profesora",
    "sobre",
    "como",
    "cómo",
    "los",
    "las",
    "una",
    "uno",
    "del",
    "por",
    "para",
    "con",
    "sus",
    "fue",
    // German
    "was",
    "sagte",
    "meine",
    "mein",
    "lehrer",
    "lehrerin",
    "über",
    "wie",
    "der",
    "die",
    "das",
    "und",
    "ein",
    "eine",
    "ist",
    "den",
    "dem",
    "zum",
    "zur",
    // Czech
    "co",
    "řekl",
    "řekla",
    "můj",
    "moje",
    "učitel",
    "učitelka",
    "jak",
    "byl",
    "jsou",
    "pro",
    "nebo",
    "tom",
    "ten",
    "ale",
];

pub fn query_tokens(q: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in q.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        if (t.chars().count() >= 3 || t.chars().all(|c| c.is_ascii_digit()) && !t.is_empty())
            && !STOP_WORDS.contains(&t)
            && !out.iter().any(|o| o == t)
        {
            out.push(t.to_owned());
        }
    }
    out
}

/// How well a note answers the words: hits in the text (a word counts at most 5 times), a bonus for the title and the
/// exam hints. A word also matches with a plural "s" ("law" finds "laws").
pub fn score_note(tokens: &[String], text_lower: &str, topic_lower: &str) -> u32 {
    let mut score = 0;
    for t in tokens {
        let stem = t
            .strip_suffix('s')
            .filter(|s| s.chars().count() >= 3)
            .unwrap_or(t);
        let hits = text_lower.matches(stem).count() as u32;
        if hits > 0 {
            score += hits.min(5) + 2;
            if topic_lower.contains(stem) {
                score += 5;
            }
        }
    }
    score
}

/// The line of the note that holds the most of the words (the heading and the date line do not count).
pub fn snippet_for(text: &str, tokens: &[String]) -> String {
    let stem = |t: &String| {
        t.strip_suffix('s')
            .filter(|s| s.chars().count() >= 3)
            .unwrap_or(t)
            .to_owned()
    };
    let stems: Vec<String> = tokens.iter().map(stem).collect();
    let mut best: Option<(usize, &str)> = None;
    for line in text.lines() {
        if line.trim().is_empty() || line.starts_with('#') || line.starts_with('*') {
            continue;
        }
        let l = line.to_lowercase();
        let n = stems.iter().filter(|t| l.contains(t.as_str())).count();
        if n > 0 && best.is_none_or(|(b, _)| n > b) {
            best = Some((n, line));
        }
    }
    best.map(|(_, l)| {
        l.trim()
            .trim_start_matches(['-', '>', ' '])
            .chars()
            .take(200)
            .collect()
    })
    .unwrap_or_default()
}
