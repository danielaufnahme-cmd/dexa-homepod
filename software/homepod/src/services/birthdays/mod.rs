//! Birthday and friends nudger.
//!
//! People `{name, birthday (month, day, optional year), check_in_days}` live in `<data_dir>/state/birthdays.json`
//! (web panel, or by voice). The owner is told exactly 1 month, 2 weeks, 1 week, 3 days, 2 days and 1 day before,
//! and on the day (each milestone once per year; a 29 February birthday is kept on 28 February in other years).
//! With `check_in_days` set, a "check in with X" nudge comes when no contact was logged for that many days.
//! Alerts go to the notification feed, ntfy and Matrix.

mod dates;
mod nudges;
mod store;
mod worker;

// Every public name of the former single-file module stays reachable as `birthdays::<name>`.
#[allow(unused_imports)]
pub use dates::{milestone_today, next_occurrence, occurrence, Milestone};
#[allow(unused_imports)]
pub use nudges::{check_in_due, collect_due, describe, Nudge, Person};
#[allow(unused_imports)]
pub use store::{Birthdays, MAX_PEOPLE};
#[allow(unused_imports)]
pub use worker::spawn;

#[cfg(test)]
mod tests;
