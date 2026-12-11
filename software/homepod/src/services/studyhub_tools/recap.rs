//! Recap: facts picked from the notes for a short daily quiz.

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub date: String,
    pub subject: String,
    pub text: String,
    /// "exam" (🔥), "formula", "miss" or "note".
    pub kind: String,
}

/// Key facts of one note: 🔥 hints and formulas.
pub fn facts_from_note(subject: &str, date: &str, md: &str) -> Vec<Fact> {
    md_to_blocks(md)
        .into_iter()
        .filter(|b| matches!(b.kind.as_str(), "exam" | "formula"))
        .map(|b| Fact {
            date: date.into(),
            subject: subject.into(),
            text: b.text,
            kind: b.kind,
        })
        .collect()
}

/// The 5 facts for the pre-sleep review: today's misses first, then today's 🔥 hints and formulas, then other facts of today,
/// then older ones; duplicates removed.
pub fn pick_recap(facts: &[Fact], today: &str, n: usize) -> Vec<Fact> {
    let rank = |f: &Fact| -> u8 {
        match (f.date == today, f.kind.as_str()) {
            (true, "miss") => 0,
            (true, "exam") => 1,
            (true, "formula") => 2,
            (true, _) => 3,
            (false, "miss") => 4,
            (false, "exam") => 5,
            _ => 6,
        }
    };
    let mut idx: Vec<usize> = (0..facts.len()).collect();
    idx.sort_by_key(|&i| (rank(&facts[i]), std::cmp::Reverse(facts[i].date.clone()), i));
    let mut seen = std::collections::HashSet::new();
    idx.into_iter()
        .map(|i| &facts[i])
        .filter(|f| !f.text.trim().is_empty() && seen.insert(f.text.trim().to_lowercase()))
        .take(n)
        .cloned()
        .collect()
}

/// Facts as the model polishes them: the model's `facts` list, or the originals when its answer is unusable.
pub fn polished_facts(answer: &str, fallback: &[Fact]) -> Vec<String> {
    let from_model: Vec<String> = parse_object(answer)
        .and_then(|v| {
            v.get("facts").and_then(Value::as_array).map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .take(5)
                    .collect::<Vec<_>>()
            })
        })
        .unwrap_or_default();
    if from_model.is_empty() {
        fallback.iter().map(|f| f.text.clone()).collect()
    } else {
        from_model
    }
}
