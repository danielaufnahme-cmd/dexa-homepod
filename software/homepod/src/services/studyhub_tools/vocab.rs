//! Vocabulary: word lookup detection, language guess and quiz word picking.

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub word: String,
    /// "en", "de", "cs" or "es".
    pub lang: String,
    pub meaning: String,
    pub seen: u32,
    pub added: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lookup {
    pub word: String,
    /// Language of the question.
    pub qlang: &'static str,
}

/// "what does X mean", "was heißt X", "co znamená X", "qué significa X" … → the looked-up word (pure).
pub fn detect_lookup(text: &str) -> Option<Lookup> {
    let t = text.trim().trim_end_matches(['?', '.', '!']).trim();
    let l = t.to_lowercase();
    // (prefix, suffix, question language)
    const PATTERNS: [(&str, &str, &str); 14] = [
        ("what does ", " mean", "en"),
        ("what is the meaning of ", "", "en"),
        ("what's the meaning of ", "", "en"),
        ("meaning of ", "", "en"),
        ("define ", "", "en"),
        ("was heißt ", "", "de"),
        ("was heisst ", "", "de"),
        ("was bedeutet ", "", "de"),
        ("co znamená ", "", "cs"),
        ("co znamena ", "", "cs"),
        ("co to znamená ", "", "cs"),
        ("qué significa ", "", "es"),
        ("que significa ", "", "es"),
        ("qué quiere decir ", "", "es"),
    ];
    for (prefix, suffix, qlang) in PATTERNS {
        if let Some(rest) = l.strip_prefix(prefix) {
            let rest = if suffix.is_empty() {
                rest
            } else {
                rest.strip_suffix(suffix)?
            };
            // Cut the same range out of the original text so letter case stays.
            let start = t.len() - l.len() + prefix.len();
            let orig = t.get(start..start + rest.len()).unwrap_or(rest);
            let word = orig
                .trim()
                .trim_matches(['"', '\'', '«', '»', '„', '“', '”', '‚', '‘', '’'])
                .trim()
                .to_owned();
            if !word.is_empty() && word.split_whitespace().count() <= 3 {
                return Some(Lookup { word, qlang });
            }
        }
    }
    None
}

/// Best guess of a word's language from its letters; falls back to the language of the question.
pub fn guess_lang(word: &str, qlang: &str) -> String {
    let l = word.to_lowercase();
    if l.chars()
        .any(|c| matches!(c, 'ě' | 'š' | 'č' | 'ř' | 'ž' | 'ů' | 'ď' | 'ť' | 'ň'))
    {
        "cs".into()
    } else if l.chars().any(|c| matches!(c, 'ä' | 'ö' | 'ü' | 'ß')) {
        "de".into()
    } else if l.chars().any(|c| matches!(c, 'ñ' | '¿' | '¡')) {
        "es".into()
    } else {
        qlang.into()
    }
}

/// Indices of the `n` words to slip into a quiz: least-seen first, oldest first on a tie.
pub fn pick_quiz_words(words: &[Word], n: usize) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..words.len()).collect();
    idx.sort_by(|&a, &b| {
        words[a]
            .seen
            .cmp(&words[b].seen)
            .then_with(|| words[a].added.cmp(&words[b].added))
            .then(a.cmp(&b))
    });
    idx.truncate(n);
    idx
}
