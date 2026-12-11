//! Exam hints spoken in a lecture, merged with the model's hints.

pub(super) const EXAM_CUES: &[&str] = &[
    // English
    "will be on the test",
    "will be on the exam",
    "will be on the quiz",
    "on the test",
    "on the exam",
    "remember this formula",
    "remember this",
    "common mistake",
    "classic mistake",
    "important for the exam",
    "you need to know this",
    // Spanish
    "entra en el examen",
    "entra en la prueba",
    "cae en el examen",
    "va a caer",
    "recuerden esta fórmula",
    "recuerda esta fórmula",
    "error común",
    "error típico",
    "importante para el examen",
    // German
    "kommt in der klausur",
    "kommt in der prüfung",
    "kommt im test",
    "klausurrelevant",
    "prüfungsrelevant",
    "merkt euch",
    "häufiger fehler",
    "typischer fehler",
    "kommt dran",
    // Czech
    "bude v testu",
    "bude v písemce",
    "bude u zkoušky",
    "bude u maturity",
    "zapamatujte si",
    "pamatujte si",
    "častá chyba",
    "typická chyba",
    "důležité pro test",
];

/// Sentences of the transcript that sound like an exam hint (EN / ES / DE / CS). At most 12, no repeats.
pub fn detect_exam_cues(transcript: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in transcript.lines() {
        let line = line.trim();
        let line = match (line.starts_with('['), line.find(']')) {
            (true, Some(e)) => line[e + 1..].trim(),
            _ => line,
        };
        for sentence in line.split(['.', '!', '?']) {
            let s = sentence.trim();
            let lower = s.to_lowercase().replace(['’', '`'], "'");
            if !s.is_empty() && EXAM_CUES.iter().any(|c| lower.contains(c)) {
                let s: String = s.chars().take(220).collect();
                if !out.iter().any(|o| same_text(o, &s)) {
                    out.push(s);
                }
            }
        }
        if out.len() >= 12 {
            break;
        }
    }
    out.truncate(12);
    out
}

pub fn norm_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn same_text(a: &str, b: &str) -> bool {
    let (a, b) = (norm_key(a), norm_key(b));
    !a.is_empty()
        && (a == b || (a.len() > 20 && b.contains(&a)) || (b.len() > 20 && a.contains(&b)))
}

/// Hints from the model and from the local detector, without repeats (the model's wording first).
pub fn merge_hints(model: &[String], local: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for h in model.iter().chain(local) {
        let h = h.trim();
        if !h.is_empty() && !out.iter().any(|o| same_text(o, h)) {
            out.push(h.to_owned());
        }
    }
    out
}
