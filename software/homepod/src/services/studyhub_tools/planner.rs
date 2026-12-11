//! Exam planner (chapters, study blocks) and the subject balance tracker.

use super::*;

/// Chapters typed as a list (commas, semicolons or lines).
pub fn split_chapters(text: &str) -> Vec<String> {
    text.split([',', ';', '\n'])
        .map(|s| {
            s.trim()
                .trim_start_matches(['-', '*', '•'])
                .trim()
                .to_owned()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn parse_date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim().get(..10)?, "%Y-%m-%d").ok()
}

/// One 20-minute review block per chapter, spread evenly from today up to the day before the exam. An exam today or
/// tomorrow puts everything on today; a date in the past gives nothing.
pub fn plan_blocks(
    chapters: &[String],
    exam: NaiveDate,
    today: NaiveDate,
) -> Vec<(NaiveDate, String)> {
    let days = (exam - today).num_days();
    if days < 0 || chapters.is_empty() {
        return Vec::new();
    }
    let span = days.max(1);
    let n = chapters.len() as i64;
    chapters
        .iter()
        .enumerate()
        .map(|(i, c)| (today + Duration::days(i as i64 * span / n), c.clone()))
        .collect()
}

/// Calendar times of the blocks: from `start_hour` on, 20 minutes each, several chapters of one day one after the other.
/// (start `YYYY-MM-DDTHH:MM`, end, title)
pub fn block_times(
    plan: &[(NaiveDate, String)],
    start_hour: u32,
    subject: &str,
) -> Vec<(String, String, String)> {
    let mut per_day: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    plan.iter()
        .map(|(d, chapter)| {
            let k = per_day.entry(*d).or_insert(0);
            let start = d.and_hms_opt(start_hour.min(22), 0, 0).unwrap_or_default()
                + Duration::minutes(20 * *k);
            *k += 1;
            let end = start + Duration::minutes(20);
            let title = if subject.is_empty() {
                format!("Review: {chapter}")
            } else {
                format!("Review {subject}: {chapter}")
            };
            (
                start.format("%Y-%m-%dT%H:%M").to_string(),
                end.format("%Y-%m-%dT%H:%M").to_string(),
                title,
            )
        })
        .collect()
}

// ---- Subject balance -----------------------------------------------------------------------------------------------

pub const BASE_SUBJECTS: [&str; 4] = ["Math", "Physics", "CS", "Languages"];

/// ISO week key like `2026-W50`.
pub fn iso_week_key(d: NaiveDate) -> String {
    let w = d.iso_week();
    format!("{}-W{:02}", w.year(), w.week())
}

/// Study time per subject and ISO week. A running subject earns seconds only while the radar sees someone at the desk.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BalanceTracker {
    /// week -> subject -> seconds
    pub weeks: BTreeMap<String, BTreeMap<String, f64>>,
    #[serde(skip)]
    pub running: Option<String>,
    /// `None` = no radar report yet: counts as present (nothing can say otherwise).
    #[serde(skip)]
    pub present: Option<bool>,
}

impl BalanceTracker {
    pub fn start(&mut self, subject: &str) {
        let s = subject.trim();
        self.running = (!s.is_empty()).then(|| s.to_owned());
    }
    pub fn stop(&mut self) {
        self.running = None;
    }
    pub fn set_present(&mut self, present: bool) {
        self.present = Some(present);
    }
    /// Is time counting right now?
    pub fn counting(&self) -> bool {
        self.running.is_some() && self.present.unwrap_or(true)
    }
    /// `secs` went by in `week`: add them when counting. Returns true when they were added.
    pub fn tick(&mut self, secs: f64, week: &str) -> bool {
        if !self.counting() || secs <= 0.0 {
            return false;
        }
        let subject = self.running.clone().unwrap_or_default();
        *self
            .weeks
            .entry(week.to_owned())
            .or_default()
            .entry(subject)
            .or_insert(0.0) += secs;
        true
    }
    /// Whole minutes per subject of a week: the four base subjects first, then any others with time.
    pub fn minutes(&self, week: &str) -> Vec<(String, u32)> {
        let w = self.weeks.get(week);
        let mins = |s: &str| w.and_then(|m| m.get(s)).map_or(0, |v| (*v / 60.0) as u32);
        let mut out: Vec<(String, u32)> = BASE_SUBJECTS
            .iter()
            .map(|s| (s.to_string(), mins(s)))
            .collect();
        if let Some(m) = w {
            for s in m.keys().filter(|s| !BASE_SUBJECTS.contains(&s.as_str())) {
                out.push((s.clone(), mins(s)));
            }
        }
        out
    }
}
