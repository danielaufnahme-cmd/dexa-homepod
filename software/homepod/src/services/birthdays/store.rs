//! The birthday list, persisted in `<data_dir>/state/birthdays.json`.

use super::dates::{is_leap, milestone_today, occurrence, Milestone};
use super::nudges::{collect_due, possessive, Nudge, Person};
use crate::services::whereis::match_score;
use anyhow::{bail, Context, Result};
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const MAX_PEOPLE: usize = 300;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Stored {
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
