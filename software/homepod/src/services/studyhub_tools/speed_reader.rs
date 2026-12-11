//! Speed reader (RSVP), cloze questions and loose answer matching.

pub const WPM_MIN: u32 = 200;
pub const WPM_MAX: u32 = 600;
pub const WPM_STEP: u32 = 20;

pub fn clamp_wpm(w: i64) -> u32 {
    w.clamp(WPM_MIN as i64, WPM_MAX as i64) as u32
}

/// Phrases of at most 3 words, broken early at punctuation.
pub fn chunk_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for w in text.split_whitespace() {
        cur.push(w);
        let ends = w.ends_with(['.', '!', '?', ',', ';', ':']);
        if cur.len() >= 3 || ends {
            out.push(cur.join(" "));
            cur.clear();
        }
    }
    if !cur.is_empty() {
        out.push(cur.join(" "));
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct Rsvp {
    pub chunks: Vec<String>,
    pub idx: usize,
    pub wpm: u32,
    pub playing: bool,
}

impl Rsvp {
    pub fn new(text: &str, wpm: u32) -> Self {
        Self {
            chunks: chunk_text(text),
            idx: 0,
            wpm: clamp_wpm(wpm as i64),
            playing: true,
        }
    }
    pub fn current(&self) -> &str {
        self.chunks.get(self.idx).map(String::as_str).unwrap_or("")
    }
    pub fn finished(&self) -> bool {
        self.idx >= self.chunks.len()
    }
    /// ±1 detent = ±20 WPM, kept between 200 and 600.
    pub fn knob(&mut self, delta: i32) {
        self.wpm = clamp_wpm(self.wpm as i64 + delta as i64 * WPM_STEP as i64);
    }
    /// Next phrase; false when the text is over.
    pub fn advance(&mut self) -> bool {
        if self.idx < self.chunks.len() {
            self.idx += 1;
        }
        !self.finished()
    }
    /// How long the current phrase stays on screen (a sentence end rests half as long again).
    pub fn delay_ms(&self) -> u64 {
        let words = self.current().split_whitespace().count().max(1) as u64;
        let base = words * 60_000 / self.wpm.max(1) as u64;
        if self.current().ends_with(['.', '!', '?']) {
            base + base / 2
        } else {
            base
        }
    }
    pub fn progress(&self) -> f32 {
        if self.chunks.is_empty() {
            0.0
        } else {
            self.idx as f32 / self.chunks.len() as f32
        }
    }
    pub fn score(&self) -> String {
        format!("{} WPM", self.wpm)
    }
}

/// Two fill-in-the-blank questions built from the text itself: (question, answer).
pub fn cloze_questions(text: &str, n: usize) -> Vec<(String, String)> {
    let sentences: Vec<&str> = text
        .split_inclusive(['.', '!', '?'])
        .map(str::trim)
        .filter(|s| s.split_whitespace().count() >= 6)
        .collect();
    let mut out = Vec::new();
    let step = (sentences.len() / n.max(1)).max(1);
    for s in sentences.iter().step_by(step).take(n) {
        let words: Vec<&str> = s.split_whitespace().collect();
        let strip = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_owned();
        let Some((i, target)) = words
            .iter()
            .enumerate()
            .map(|(i, w)| (i, strip(w)))
            .max_by_key(|(_, w)| w.chars().count())
        else {
            continue;
        };
        if target.chars().count() < 4 {
            continue;
        }
        let q: Vec<String> = words
            .iter()
            .enumerate()
            .map(|(j, w)| {
                if j == i {
                    w.replace(&target, "_____")
                } else {
                    w.to_string()
                }
            })
            .collect();
        out.push((q.join(" "), target));
    }
    out
}

/// Is a typed answer close enough to the expected one? (case, punctuation and small slips ignored)
pub fn loosely_matches(expected: &str, typed: &str) -> bool {
    let norm = |s: &str| {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric() || c.is_whitespace())
            .collect::<String>()
    };
    let (e, t) = (norm(expected), norm(typed));
    let (e, t) = (e.trim(), t.trim());
    if e.is_empty() || t.is_empty() {
        return false;
    }
    e == t
        || (t.len() >= 3 && (e.contains(t) || t.contains(e)))
        || edit_distance(e, t) <= (e.chars().count() / 5).max(1)
}

pub(super) fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        for j in 1..=b.len() {
            cur.push(
                (prev[j] + 1)
                    .min(cur[j - 1] + 1)
                    .min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1])),
            );
        }
        prev = cur;
    }
    prev[b.len()]
}
