//! The numbers shown on the Health page: temperature, memory, disk and uptime.

use super::status::read_system_status;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Memory of the whole machine from `/proc/meminfo`: (available MB, total MB).
pub fn parse_meminfo_mb(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| -> Option<u64> {
        let line = text.lines().find(|l| l.starts_with(name))?;
        Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? / 1024)
    };
    Some((field("MemAvailable:")?, field("MemTotal:")?))
}

/// What the Health page shows next to the problem list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HealthNumbers {
    pub temp_c: Option<f32>,
    pub mem_free_mb: Option<u64>,
    pub mem_total_mb: Option<u64>,
    pub disk_free_mb: Option<u64>,
    pub disk_total_mb: Option<u64>,
    pub uptime_s: Option<u64>,
}

pub fn read_numbers(data_dir: &Path) -> HealthNumbers {
    let s = read_system_status(data_dir);
    let mem = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|t| parse_meminfo_mb(&t));
    HealthNumbers {
        temp_c: s.cpu_temp_c,
        mem_free_mb: mem.map(|m| m.0),
        mem_total_mb: mem.map(|m| m.1),
        disk_free_mb: s.disk_free_mb,
        disk_total_mb: s.disk_total_mb,
        uptime_s: s.uptime_s,
    }
}

pub fn fmt_uptime(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs % 86_400 / 3600, secs % 3600 / 60);
    match (d, h) {
        (0, 0) => format!("{m} min"),
        (0, _) => format!("{h} h {m} min"),
        _ => format!("{d} d {h} h"),
    }
}

/// The page as plain text rows: `(title, detail)` for the numbers.
pub fn numbers_lines(n: &HealthNumbers) -> Vec<(String, String)> {
    let mb = |v: u64| {
        if v >= 102_400 {
            format!("{:.0} GB", v as f64 / 1024.0)
        } else if v >= 1024 {
            format!("{:.1} GB", v as f64 / 1024.0)
        } else {
            format!("{v} MB")
        }
    };
    vec![
        (
            "Temperature".into(),
            n.temp_c
                .map_or("not available".into(), |t| format!("{t:.0} \u{b0}C")),
        ),
        (
            "Memory".into(),
            match (n.mem_free_mb, n.mem_total_mb) {
                (Some(f), Some(_)) => format!("{} free", mb(f)),
                _ => "not available".into(),
            },
        ),
        (
            "Disk".into(),
            match (n.disk_free_mb, n.disk_total_mb) {
                (Some(f), Some(_)) => format!("{} free", mb(f)),
                _ => "not available".into(),
            },
        ),
        (
            "Running for".into(),
            n.uptime_s.map_or("not available".into(), fmt_uptime),
        ),
    ]
}
