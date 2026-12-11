//! Profanity filter applied to transcripts (second safety layer).

/// Word starts that are never academic (EN / ES / DE / CS). A word is dropped when it begins with one of these.
pub(super) const PROFANITY_PREFIXES: &[&str] = &[
    "fuck",
    "shit",
    "bitch",
    "asshole",
    "bastard",
    "dickhead",
    "bullshit",
    "motherfuck", // EN
    "mierda",
    "joder",
    "gilipollas",
    "cabrón",
    "cabron",
    "hostia",
    "coño",
    "pendejo", // ES
    "scheiß",
    "scheiss",
    "arschloch",
    "fotze",
    "wichser",
    "verdammt", // DE
    "kurv",
    "hovn",
    "píč",
    "čurák",
    "zasran",
    "hajzl",
    "prdel", // CS
];
pub(super) const PROFANITY_EXACT: &[&str] = &[
    "pic", "damn", "crap", "piss", "puta", "putas", "puto", "dick", "fck", "wtf",
];

pub(super) fn is_profane(word: &str) -> bool {
    let w = word
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '*')
        .to_lowercase();
    if w.is_empty() {
        return false;
    }
    // "f***", "sh*t": letters hidden behind stars (not maths such as "2*x").
    if w.contains("**") && w.chars().count() <= 8 && !w.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    PROFANITY_EXACT.contains(&w.as_str()) || PROFANITY_PREFIXES.iter().any(|p| w.starts_with(p))
}

/// Remove swear words, line by line (the line structure stays). The model is told to do this too; this is the safety net.
pub fn sanitize_text(text: &str) -> String {
    text.lines()
        .map(|line| {
            let kept: Vec<&str> = line.split_whitespace().filter(|w| !is_profane(w)).collect();
            let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
            if kept.is_empty() {
                String::new()
            } else {
                format!("{indent}{}", kept.join(" "))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
