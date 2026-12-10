//! Birthday and friends nudger.
//!
//! People `{name, birthday (month, day, optional year), check_in_days}` live in `<data_dir>/state/birthdays.json`
//! (web panel, or by voice). The owner is told exactly 1 month, 2 weeks, 1 week, 3 days, 2 days and 1 day before,
//! and on the day (each milestone once per year; a 29 February birthday is kept on 28 February in other years).
//! With `check_in_days` set, a "check in with X" nudge comes when no contact was logged for that many days.
//! Alerts go to the notification feed, ntfy and Matrix.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use chrono::{Datelike, Months, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::services::whereis::match_score;

pub const MAX_PEOPLE: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Milestone {
    Month,
    TwoWeeks,
    Week,
    Days3,
    Days2,
    Day1,
    Today,
}

impl Milestone {
    pub fn key(self) -> &'static str {
        match self {
            Self::Month => "month",
            Self::TwoWeeks => "2weeks",
            Self::Week => "week",
            Self::Days3 => "3days",
            Self::Days2 => "2days",
            Self::Day1 => "1day",
            Self::Today => "today",
        }
    }

    fn phrase(self) -> &'static str {
        match self {
            Self::Month => "in a month",
            Self::TwoWeeks => "in 2 weeks",
            Self::Week => "in a week",
            Self::Days3 => "in 3 days",
            Self::Days2 => "in 2 days",
            Self::Day1 => "tomorrow",
            Self::Today => "today",
        }
    }
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// The day the birthday is celebrated in `year` (29 February becomes 28 February in other years).
pub fn occurrence(month: u32, day: u32, year: i32) -> Option<NaiveDate> {
    if month == 2 && day == 29 && !is_leap(year) {
        return NaiveDate::from_ymd_opt(year, 2, 28);
    }
    NaiveDate::from_ymd_opt(year, month, day)
}

/// The next celebration on or after `today`.
pub fn next_occurrence(month: u32, day: u32, today: NaiveDate) -> Option<NaiveDate> {
    let this = occurrence(month, day, today.year())?;
    if this >= today {
        Some(this)
    } else {
        occurrence(month, day, today.year() + 1)
    }
}

/// Which milestone falls exactly on `today` for a birthday on `month`/`day`, and the celebration it counts down to.
pub fn milestone_today(month: u32, day: u32, today: NaiveDate) -> Option<(Milestone, NaiveDate)> {
    let next = next_occurrence(month, day, today)?;
    let days = (next - today).num_days();
    let m = match days {
        0 => Milestone::Today,
        1 => Milestone::Day1,
        2 => Milestone::Days2,
        3 => Milestone::Days3,
        7 => Milestone::Week,
        14 => Milestone::TwoWeeks,
        _ if next.checked_sub_months(Months::new(1)) == Some(today) => Milestone::Month,
        _ => return None,
    };
    Some((m, next))
}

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

fn date_of(s: &str) -> Option<NaiveDate> {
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

fn possessive(name: &str) -> String {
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

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    next_id: u64,
    people: Vec<Person>,
}

pub struct Birthdays {
    path: PathBuf,
    inner: Mutex<Stored>,
}

impl Birthdays {
    pub fn new_in(data_dir: &Path) -> Self {
        let path = data_dir.join("state").join("birthdays.json");
        let stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            inner: Mutex::new(stored),
        }
    }

    fn persist(&self, s: &Stored) -> Result<()> {
        if let Some(d) = self.path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(s)?)?;
        std::fs::rename(tmp, &self.path)?;
        Ok(())
    }

    pub fn list(&self) -> Vec<Person> {
        self.inner.lock().unwrap().people.clone()
    }

    pub fn add(
        &self,
        name: &str,
        month: u32,
        day: u32,
        year: Option<i32>,
        check_in_days: u32,
        today: NaiveDate,
    ) -> Result<Person> {
        let name: String = name
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .trim()
            .chars()
            .take(60)
            .collect();
        if name.is_empty() {
            bail!("I need a name");
        }
        // 29 February is a real birthday; any other impossible date is not
        if occurrence(month, day, 2024).is_none() {
            bail!("That is not a real date");
        }
        if let Some(y) = year {
            let ok = NaiveDate::from_ymd_opt(y, month, day).is_some()
                || (month == 2 && day == 29 && is_leap(y));
            if !(1900..=today.year()).contains(&y) || !ok {
                bail!("That birth year does not fit");
            }
        }
        if check_in_days > 3650 {
            bail!("Check-in days must be at most 3650");
        }
        let mut g = self.inner.lock().unwrap();
        if g.people.len() >= MAX_PEOPLE {
            bail!("The list is full");
        }
        g.next_id = g.next_id.max(1);
        let id = g.next_id;
        g.next_id += 1;
        let p = Person {
            id,
            name,
            month,
            day,
            year,
            check_in_days,
            last_contact: String::new(),
            added: today.format("%Y-%m-%d").to_string(),
            fired: Vec::new(),
            last_nudge: String::new(),
        };
        g.people.push(p.clone());
        self.persist(&g)?;
        Ok(p)
    }

    pub fn update(&self, id: u64, patch: &serde_json::Value, today: NaiveDate) -> Result<Person> {
        let mut g = self.inner.lock().unwrap();
        let p = g
            .people
            .iter_mut()
            .find(|p| p.id == id)
            .context("No such person")?;
        let mut next = p.clone();
        if let Some(n) = patch.get("name").and_then(|v| v.as_str()) {
            next.name = n
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .chars()
                .take(60)
                .collect();
            anyhow::ensure!(!next.name.is_empty(), "I need a name");
        }
        if let Some(m) = patch.get("month").and_then(|v| v.as_u64()) {
            next.month = m as u32;
        }
        if let Some(d) = patch.get("day").and_then(|v| v.as_u64()) {
            next.day = d as u32;
        }
        if let Some(y) = patch.get("year") {
            next.year = y.as_i64().map(|y| y as i32);
        }
        if let Some(c) = patch.get("check_in_days").and_then(|v| v.as_u64()) {
            anyhow::ensure!(c <= 3650, "Check-in days must be at most 3650");
            next.check_in_days = c as u32;
        }
        anyhow::ensure!(
            occurrence(next.month, next.day, 2024).is_some(),
            "That is not a real date"
        );
        if let Some(y) = next.year {
            anyhow::ensure!(
                (1900..=today.year()).contains(&y),
                "That birth year does not fit"
            );
        }
        if (next.month, next.day) != (p.month, p.day) {
            next.fired.clear();
        }
        *p = next.clone();
        self.persist(&g)?;
        Ok(next)
    }

    pub fn remove(&self, id: u64) -> Result<bool> {
        let mut g = self.inner.lock().unwrap();
        let before = g.people.len();
        g.people.retain(|p| p.id != id);
        let changed = g.people.len() != before;
        if changed {
            self.persist(&g)?;
        }
        Ok(changed)
    }

    pub fn find(&self, name: &str) -> Option<Person> {
        let g = self.inner.lock().unwrap();
        g.people
            .iter()
            .map(|p| (match_score(name, &p.name), p))
            .filter(|(s, _)| *s >= 0.5)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, p)| p.clone())
    }

    pub fn log_contact(&self, id: u64, today: NaiveDate) -> Result<Person> {
        let mut g = self.inner.lock().unwrap();
        let p = g
            .people
            .iter_mut()
            .find(|p| p.id == id)
            .context("No such person")?;
        p.last_contact = today.format("%Y-%m-%d").to_string();
        let out = p.clone();
        self.persist(&g)?;
        Ok(out)
    }

    /// Everything due today (each only once).
    pub fn take_due(&self, today: NaiveDate) -> Vec<Nudge> {
        let mut g = self.inner.lock().unwrap();
        let nudges = collect_due(&mut g.people, today);
        if !nudges.is_empty() {
            let _ = self.persist(&g);
        }
        nudges
    }

    /// "Today is Anna's birthday." for the morning briefing (empty when nobody has one today).
    pub fn briefing_line(&self, today: NaiveDate) -> String {
        let g = self.inner.lock().unwrap();
        let names: Vec<String> = g
            .people
            .iter()
            .filter(|p| {
                milestone_today(p.month, p.day, today).is_some_and(|(m, _)| m == Milestone::Today)
            })
            .map(|p| p.name.clone())
            .collect();
        match names.len() {
            0 => String::new(),
            1 => format!("Today is {} birthday.", possessive(&names[0])),
            _ => format!("Birthdays today: {}.", names.join(" and ")),
        }
    }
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

pub fn spawn(st: std::sync::Arc<crate::services::ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        loop {
            let today = chrono::Local::now().date_naive();
            for n in st.daily.birthdays.take_due(today) {
                crate::services::daily::alert_owner(&st, "info", &n.title, &n.text);
            }
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn milestones_fall_exactly_on_their_days() {
        // birthday 14 March, in 2027
        let cases = [
            (d(2027, 2, 14), Some(Milestone::Month)),
            (d(2027, 2, 28), Some(Milestone::TwoWeeks)),
            (d(2027, 3, 7), Some(Milestone::Week)),
            (d(2027, 3, 11), Some(Milestone::Days3)),
            (d(2027, 3, 12), Some(Milestone::Days2)),
            (d(2027, 3, 13), Some(Milestone::Day1)),
            (d(2027, 3, 14), Some(Milestone::Today)),
            (d(2027, 2, 15), None),
            (d(2027, 3, 10), None),
            (d(2027, 3, 15), None),
            (d(2027, 3, 6), None),
        ];
        for (today, want) in cases {
            assert_eq!(milestone_today(3, 14, today).map(|x| x.0), want, "{today}");
        }
        // across the new year: 2 January, looked at on 2 December and 19 December
        assert_eq!(
            milestone_today(1, 2, d(2026, 12, 2)).map(|x| x.0),
            Some(Milestone::Month)
        );
        assert_eq!(
            milestone_today(1, 2, d(2026, 12, 19)).map(|x| x.0),
            Some(Milestone::TwoWeeks)
        );
        assert_eq!(
            milestone_today(1, 2, d(2026, 12, 19)).unwrap().1,
            d(2027, 1, 2)
        );
    }

    #[test]
    fn a_month_before_handles_short_months() {
        // 31 March: "a month before" is 28 February (or 29), never skipped
        assert_eq!(
            milestone_today(3, 31, d(2027, 2, 28)).map(|x| x.0),
            Some(Milestone::Month)
        );
        assert_eq!(
            milestone_today(3, 31, d(2028, 2, 29)).map(|x| x.0),
            Some(Milestone::Month)
        );
        assert!(milestone_today(3, 31, d(2027, 2, 27)).is_none());
    }

    #[test]
    fn leap_day_birthdays_move_to_28_february_in_other_years() {
        assert_eq!(occurrence(2, 29, 2027), Some(d(2027, 2, 28)));
        assert_eq!(occurrence(2, 29, 2028), Some(d(2028, 2, 29)));
        assert_eq!(
            milestone_today(2, 29, d(2027, 2, 28)).map(|x| x.0),
            Some(Milestone::Today)
        );
        assert_eq!(
            milestone_today(2, 29, d(2027, 2, 21)).map(|x| x.0),
            Some(Milestone::Week)
        );
        assert_eq!(
            milestone_today(2, 29, d(2028, 2, 29)).map(|x| x.0),
            Some(Milestone::Today)
        );
        assert_eq!(
            milestone_today(2, 29, d(2028, 2, 28)).map(|x| x.0),
            Some(Milestone::Day1)
        );
        // the day after a passed birthday counts down to next year's
        assert_eq!(next_occurrence(3, 14, d(2027, 3, 15)), Some(d(2028, 3, 14)));
    }

    fn person(check: u32) -> Person {
        Person {
            id: 1,
            name: "Anna".into(),
            month: 3,
            day: 14,
            year: Some(1996),
            check_in_days: check,
            last_contact: String::new(),
            added: "2026-12-01".into(),
            fired: vec![],
            last_nudge: String::new(),
        }
    }

    #[test]
    fn each_milestone_is_told_once_per_year() {
        let mut people = vec![person(0)];
        let n = collect_due(&mut people, d(2027, 3, 7));
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].text, "Anna's birthday is in a week, turning 31.");
        assert!(collect_due(&mut people, d(2027, 3, 7)).is_empty()); // same day again
        let on = collect_due(&mut people, d(2027, 3, 14));
        assert_eq!(on[0].text, "Today is Anna's birthday, turning 31!");
        // next year they are told again
        assert_eq!(collect_due(&mut people, d(2028, 3, 7)).len(), 1);
        // names ending in s
        let mut p = vec![Person {
            name: "Chris".into(),
            year: None,
            ..person(0)
        }];
        assert_eq!(
            collect_due(&mut p, d(2027, 3, 13))[0].text,
            "Chris' birthday is tomorrow."
        );
    }

    #[test]
    fn check_ins_come_after_the_quiet_days_and_not_every_day() {
        let mut p = person(14); // added 2026-12-01
        assert!(!check_in_due(&p, d(2026, 12, 14)));
        assert!(check_in_due(&p, d(2026, 12, 15)));
        let mut people = vec![p.clone()];
        let n = collect_due(&mut people, d(2026, 12, 15));
        assert_eq!(n[0].title, "Check in with Anna");
        assert!(collect_due(&mut people, d(2026, 12, 16)).is_empty()); // not nagged daily
        assert_eq!(collect_due(&mut people, d(2026, 12, 29)).len(), 1); // again after another 14 days
                                                                        // a logged contact resets the clock
        p.last_contact = "2026-12-14".into();
        assert!(!check_in_due(&p, d(2026, 12, 20)));
        assert!(check_in_due(&p, d(2026, 12, 28)));
        assert!(!check_in_due(&person(0), d(2030, 1, 1)));
    }

    #[test]
    fn the_list_is_validated_stored_and_searched() {
        let dir = std::env::temp_dir().join(format!("homepot-bday-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let b = Birthdays::new_in(&dir);
        let today = d(2026, 12, 9);
        assert!(b.add("", 3, 14, None, 0, today).is_err());
        assert!(b.add("X", 2, 30, None, 0, today).is_err());
        assert!(b.add("X", 13, 1, None, 0, today).is_err());
        assert!(b.add("X", 3, 14, Some(2100), 0, today).is_err());
        assert!(b.add("X", 2, 29, Some(1997), 0, today).is_err()); // 1997 was not a leap year
        assert!(b.add("Leap", 2, 29, Some(1996), 0, today).is_ok());
        let anna = b.add("Anna Novak", 3, 14, Some(1996), 30, today).unwrap();
        assert_eq!(b.find("anna").unwrap().id, anna.id);
        assert!(b.find("zoltan").is_none());
        assert_eq!(
            b.update(
                anna.id,
                &serde_json::json!({"day": 15, "check_in_days": 7}),
                today
            )
            .unwrap()
            .day,
            15
        );
        assert!(b
            .update(anna.id, &serde_json::json!({"month": 2, "day": 31}), today)
            .is_err());
        assert_eq!(
            b.log_contact(anna.id, today).unwrap().last_contact,
            "2026-12-09"
        );
        assert_eq!(Birthdays::new_in(&dir).list().len(), 2);
        assert_eq!(
            b.briefing_line(d(2027, 3, 15)),
            "Today is Anna Novak's birthday."
        );
        assert_eq!(b.briefing_line(d(2027, 3, 16)), "");
        assert_eq!(
            describe(&anna, d(2027, 3, 1)).starts_with("Anna Novak: 14 March (turns 31"),
            true
        );
        assert!(b.remove(anna.id).unwrap());
    }
}
