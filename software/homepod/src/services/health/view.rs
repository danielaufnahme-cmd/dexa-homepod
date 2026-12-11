//! The Health page view model: problem rows, numbers and the summary line.

use super::numbers::{numbers_lines, read_numbers, HealthNumbers};
use super::problems::{recent_problems, Problem};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// One line of the Health page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProblemView {
    /// "14:05" or "09.12. 14:05".
    pub when: String,
    /// "Service", "Network", ...
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthView {
    pub problems: Vec<ProblemView>,
    /// (title, detail): temperature, memory, disk, uptime.
    pub numbers: Vec<(String, String)>,
    /// "All good" or "3 problems recently".
    pub summary: String,
}

pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "service" => "Service",
        "network" => "Network",
        "guard" => "Safety",
        "config" => "Settings",
        "restart" => "Restart",
        "update" => "Update",
        "backup" => "Backup",
        _ => "Problem",
    }
}

/// The Health page from the log and the numbers: newest problem first; "HomePod started" lines are listed too
/// (they show restarts) but do not count as a problem in the summary.
pub fn build_view(problems: &[Problem], numbers: &HealthNumbers, now: i64) -> HealthView {
    let real = problems.iter().filter(|p| p.kind != "restart").count();
    let rows = problems
        .iter()
        .map(|p| ProblemView {
            when: p.when_text(now),
            kind: kind_label(&p.kind).to_owned(),
            text: if p.count > 1 {
                format!("{} (x{})", p.message, p.count)
            } else {
                p.message.clone()
            },
        })
        .collect();
    HealthView {
        problems: rows,
        numbers: numbers_lines(numbers),
        summary: match real {
            0 => "No problems recorded".to_owned(),
            1 => "1 problem recorded".to_owned(),
            n => format!("{n} problems recorded"),
        },
    }
}

/// Made-up content for the screenshot set.
pub fn demo_view() -> HealthView {
    let row = |when: &str, kind: &str, text: &str| ProblemView {
        when: when.into(),
        kind: kind.into(),
        text: text.into(),
    };
    HealthView {
        problems: vec![
            row(
                "14:05",
                "Service",
                "Mail is DOWN: Mail is not answering since 14:02.",
            ),
            row(
                "13:40",
                "Network",
                "No internet connection (the device keeps working offline) (x3)",
            ),
            row(
                "09:12",
                "Safety",
                "Too hot (84 \u{b0}C): the quiet fan mode was ended",
            ),
            row(
                "03:30",
                "Backup",
                "Backup failed: git push: could not resolve host",
            ),
            row("09.12. 22:10", "Update", "Update failed (exit 1)"),
            row("09.12. 18:01", "Restart", "HomePod started"),
        ],
        numbers: numbers_lines(&HealthNumbers {
            temp_c: Some(52.0),
            mem_free_mb: Some(5300),
            mem_total_mb: Some(8000),
            disk_free_mb: Some(212_000),
            disk_total_mb: Some(256_000),
            uptime_s: Some(3 * 86_400 + 5 * 3600),
        }),
        summary: "5 problems recorded".into(),
    }
}

pub fn current_view(data_dir: &Path, n: usize) -> HealthView {
    build_view(
        &recent_problems(n),
        &read_numbers(data_dir),
        chrono::Local::now().timestamp(),
    )
}
