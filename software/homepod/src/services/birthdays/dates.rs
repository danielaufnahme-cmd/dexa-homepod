//! Birthday dates: next occurrence (29 February aware) and the reminder milestones.

use chrono::{Datelike, Months, NaiveDate};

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

    pub(super) fn phrase(self) -> &'static str {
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

pub(super) fn is_leap(y: i32) -> bool {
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
