//! Voice-tool search over past meetings.

use super::*;

pub(super) const STOP_WORDS: [&str; 30] = [
    "the", "and", "what", "did", "say", "said", "about", "last", "week", "was", "were", "that",
    "this", "with", "from", "have", "has", "who", "when", "where", "how", "why", "meeting", "our",
    "you", "for", "der", "die", "das", "und",
];

pub(super) fn search_words(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2 && !STOP_WORDS.contains(w))
        .map(str::to_owned)
        .collect()
}

/// Text for Claude: the meetings that match `query` best, each with its summary and the transcript
/// lines around the matches.
pub fn search_text(svc: &MeetingService, query: &str, limit: usize) -> String {
    let words = search_words(query);
    if words.is_empty() {
        return "Give some words to search for (a name, a topic).".into();
    }
    let mut hits: Vec<(usize, String)> = Vec::new();
    for meta in svc.all().into_iter().filter(|m| m.status == "done") {
        let md = svc.summary_md(&meta.id);
        let transcript = svc.transcript(&meta.id);
        let lines: Vec<&str> = transcript.lines().collect();
        let count = |hay: &str| {
            let h = hay.to_lowercase();
            words.iter().filter(|w| h.contains(w.as_str())).count()
        };
        let score = 3 * count(&md) + lines.iter().map(|l| count(l)).sum::<usize>();
        if score == 0 {
            continue;
        }
        // The best matching transcript lines, each with the line before and after it.
        let mut ranked: Vec<(usize, usize)> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| (count(l), i))
            .filter(|(c, _)| *c > 0)
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut picked: Vec<usize> = ranked
            .iter()
            .take(4)
            .flat_map(|(_, i)| i.saturating_sub(1)..=(*i + 1).min(lines.len().saturating_sub(1)))
            .collect();
        picked.sort_unstable();
        picked.dedup();
        let quotes: String = picked
            .iter()
            .map(|i| lines[*i].chars().take(400).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        hits.push((
            score,
            format!(
                "=== Meeting {} (id {}) ===\n{}\nTranscript excerpts:\n{}\n",
                meta.date,
                meta.id,
                md.trim(),
                if quotes.is_empty() {
                    "(no matching lines)"
                } else {
                    &quotes
                }
            ),
        ));
    }
    if hits.is_empty() {
        return format!("No saved meeting mentions: {}.", words.join(", "));
    }
    hits.sort_by_key(|hit| std::cmp::Reverse(hit.0));
    hits.into_iter()
        .take(limit.max(1))
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Text for Claude: the newest meeting summary (with the start of its transcript).
pub fn latest_text(svc: &MeetingService) -> String {
    match svc.all().into_iter().find(|m| m.status == "done") {
        Some(meta) => {
            let transcript: String = svc.transcript(&meta.id).chars().take(3000).collect();
            format!(
                "=== Latest meeting {} (id {}) ===\n{}\nTranscript (start):\n{}",
                meta.date,
                meta.id,
                svc.summary_md(&meta.id).trim(),
                transcript
            )
        }
        None => "There are no saved meeting summaries yet.".into(),
    }
}
