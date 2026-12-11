//! A person, which nudges are due today and how a person is described.

use super::dates::{milestone_today, next_occurrence, Milestone};
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub id: u64,
    pub name: String,
    pub month: u32,
    pub day: u32,
    #[serde(default)]
    pub year: Option<i32>,
    /// Nudge after this many days without a logged contact (0 = never).
    #[serde(default)]
    pub check_in_days: u32,
    /// YYYY-MM-DD of the last logged contact ("" = since they were added).
    #[serde(default)]
    pub last_contact: String,
    #[serde(default)]
    pub added: String,
    /// "<celebration year>:<milestone>" already announced.
    #[serde(default)]
    pub fired: Vec<String>,
    #[serde(default)]
    pub last_nudge: String,
}

impl Person {
    /// Age they turn at the next celebration, if the birth year is known.
    pub fn turning(&self, celebration: NaiveDate) -> Option<i32> {
        self.year
            .map(|y| celebration.year() - y)
            .filter(|a| (1..130).contains(a))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Nudge {
    pub person_id: u64,
    pub title: String,
    pub text: String,
}

pub(super) fn date_of(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}

/// Is a "check in" nudge due? Days since the last contact (or since the person was added) reach `check_in_days`,
/// and the last nudge was at least that long ago.
pub fn check_in_due(p: &Person, today: NaiveDate) -> bool {
    if p.check_in_days == 0 {
        return false;
    }
    let since = date_of(&p.last_contact)
        .or_else(|| date_of(&p.added))
        .unwrap_or(today);
    let gap = i64::from(p.check_in_days);
    (today - since).num_days() >= gap
        && date_of(&p.last_nudge).is_none_or(|n| (today - n).num_days() >= gap)
}

pub(super) fn possessive(name: &str) -> String {
    if name.ends_with('s') {
        format!("{name}'")
    } else {
        format!("{name}'s")
    }
}

/// Alerts that are due on `today`; marks them as sent in `people`. Pure apart from that.
pub fn collect_due(people: &mut [Person], today: NaiveDate) -> Vec<Nudge> {
    let mut out = Vec::new();
    for p in people.iter_mut() {
        if let Some((m, celebration)) = milestone_today(p.month, p.day, today) {
            let key = format!("{}:{}", celebration.year(), m.key());
            if !p.fired.contains(&key) {
                p.fired.push(key);
                let years = p
                    .turning(celebration)
                    .map(|a| format!(", turning {a}"))
                    .unwrap_or_default();
                let (title, text) = match m {
                    Milestone::Today => (
                        format!("Birthday: {}", p.name),
                        format!("Today is {} birthday{years}!", possessive(&p.name)),
                    ),
                    _ => (
                        format!("Birthday {}: {}", m.phrase(), p.name),
                        format!("{} birthday is {}{years}.", possessive(&p.name), m.phrase()),
                    ),
                };
                out.push(Nudge {
                    person_id: p.id,
                    title,
                    text,
                });
            }
            // keep the list small: only this and next year's marks
            p.fired.retain(|k| {
                k.split(':')
                    .next()
                    .and_then(|y| y.parse::<i32>().ok())
                    .is_some_and(|y| y >= today.year())
            });
        }
        if check_in_due(p, today) {
            p.last_nudge = today.format("%Y-%m-%d").to_string();
            out.push(Nudge {
                person_id: p.id,
                title: format!("Check in with {}", p.name),
                text: format!(
                    "You have not been in touch with {} for a while. Maybe say hi.",
                    p.name
                ),
            });
        }
    }
    out
}

/// "Anna: 14 March (turns 31 in 95 days)".
pub fn describe(p: &Person, today: NaiveDate) -> String {
    let when = next_occurrence(p.month, p.day, today);
    let date = when
        .map(|d| d.format("%-d %B").to_string())
        .unwrap_or_default();
    let mut s = format!("{}: {date}", p.name);
    if let Some(d) = when {
        let days = (d - today).num_days();
        let age = p.turning(d).map(|a| format!("turns {a} "));
        s.push_str(&match (age, days) {
            (Some(a), 0) => format!(" ({}today)", a),
            (None, 0) => " (today)".to_owned(),
            (Some(a), n) => format!(" ({a}in {n} day{})", if n == 1 { "" } else { "s" }),
            (None, n) => format!(" (in {n} day{})", if n == 1 { "" } else { "s" }),
        });
    }
    s
}
