//! Rapid-fire drill: shuffled questions with a score and a streak.

use super::*;

/// A small seeded shuffle (the drill must not repeat the same order, and tests must be able to fix it).
pub fn shuffle<T>(v: &mut [T], seed: u64) {
    let mut x = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407)
        | 1;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrillQ {
    pub q: String,
    pub options: Vec<String>,
    pub correct: usize,
}

pub const DRILL_SECONDS: u32 = 120;

#[derive(Debug, Clone, Default)]
pub struct Drill {
    pub qs: Vec<DrillQ>,
    pub idx: usize,
    /// The highlighted option.
    pub sel: usize,
    pub right: u32,
    pub answered: u32,
    pub remaining_s: u32,
    pub missed: Vec<String>,
}

impl Drill {
    /// All bank questions in a seeded order, with up to 3 saved-word questions mixed in near the front.
    /// `vocab` = (word, meaning) pairs of the saved words in `picks` order; `pool` = every saved meaning (for wrong options).
    pub fn new(seed: u64, vocab: &[(String, String)], pool: &[String]) -> Self {
        let mut qs: Vec<DrillQ> = DRILL_BANK
            .iter()
            .enumerate()
            .map(|(i, (q, ok, wrong))| {
                let mut opts = vec![
                    ok.to_string(),
                    wrong[0].to_string(),
                    wrong[1].to_string(),
                    wrong[2].to_string(),
                ];
                shuffle(&mut opts, seed.wrapping_add(i as u64 * 7919));
                let correct = opts.iter().position(|o| o == ok).unwrap_or(0);
                DrillQ {
                    q: q.to_string(),
                    options: opts,
                    correct,
                }
            })
            .collect();
        shuffle(&mut qs, seed);
        for (n, (word, meaning)) in vocab.iter().enumerate() {
            let mut wrong: Vec<&String> = pool.iter().filter(|m| *m != meaning).collect();
            if wrong.len() < 3 {
                continue;
            }
            shuffle(&mut wrong, seed.wrapping_add(31 * n as u64 + 5));
            let mut opts: Vec<String> = std::iter::once(meaning.clone())
                .chain(wrong.into_iter().take(3).cloned())
                .collect();
            shuffle(&mut opts, seed.wrapping_add(97 * n as u64 + 11));
            let correct = opts.iter().position(|o| o == meaning).unwrap_or(0);
            let at = (n * 3 + 2).min(qs.len());
            qs.insert(
                at,
                DrillQ {
                    q: format!("What does \"{word}\" mean?"),
                    options: opts,
                    correct,
                },
            );
        }
        Self {
            qs,
            idx: 0,
            sel: 0,
            right: 0,
            answered: 0,
            remaining_s: DRILL_SECONDS,
            missed: Vec::new(),
        }
    }
    pub fn finished(&self) -> bool {
        self.remaining_s == 0 || self.idx >= self.qs.len()
    }
    pub fn current(&self) -> Option<&DrillQ> {
        if self.finished() {
            None
        } else {
            self.qs.get(self.idx)
        }
    }
    /// The knob moves the highlighted option (wraps around).
    pub fn knob(&mut self, delta: i32) {
        if let Some(q) = self.current() {
            let n = q.options.len() as i32;
            self.sel = (self.sel as i32 + delta).rem_euclid(n.max(1)) as usize;
        }
    }
    /// Take the highlighted option. Returns whether it was right (`None` = nothing to answer).
    pub fn pick(&mut self) -> Option<bool> {
        let q = self.current()?.clone();
        let ok = self.sel == q.correct;
        self.answered += 1;
        if ok {
            self.right += 1;
        } else {
            self.missed
                .push(format!("{} → {}", q.q, q.options[q.correct]));
        }
        self.idx += 1;
        self.sel = 0;
        Some(ok)
    }
    /// A keyboard digit 1..=4 picks that option at once.
    #[cfg(test)]
    pub fn digit(&mut self, n: usize) -> Option<bool> {
        let len = self.current()?.options.len();
        if n == 0 || n > len {
            return None;
        }
        self.sel = n - 1;
        self.pick()
    }
    /// The 2-minute clock.
    pub fn tick(&mut self, secs: u32) {
        self.remaining_s = self.remaining_s.saturating_sub(secs);
    }
    pub fn score(&self) -> String {
        format!("{} / {}", self.right, self.answered)
    }
}
