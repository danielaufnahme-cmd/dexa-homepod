//! Home read-outs: clock parts, power and battery rows, radar text and system stats.

use chrono::Timelike;
use chrono::{DateTime, Local};
use slint::ComponentHandle;
use slint::{ModelRc, SharedString, VecModel};

use crate::bus::{PowerInfo, SystemStats};
use crate::ui::{MainWindow, Pack, KV};

/// `192` minutes -> `"3:12"`.
pub fn format_runtime(minutes: u32) -> String {
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

/// Compact home read-out: `"7.4 W · 3:12 left"`, `"7.4 W · charging"` or just `"7.4 W"`.
pub fn power_text(p: &PowerInfo) -> String {
    let watts = format!("{:.1} W", p.watts.abs());
    if p.charging {
        format!("{watts} · charging")
    } else if let Some(min) = p.runtime_min {
        format!("{watts} · {} left", format_runtime(min))
    } else {
        watts
    }
}

pub fn format_disk(free_mb: u64) -> String {
    if free_mb >= 1024 {
        format!("{:.1} GB", free_mb as f64 / 1024.0)
    } else {
        format!("{free_mb} MB")
    }
}

pub(super) fn kv(label: &str, value: String) -> KV {
    KV {
        label: label.into(),
        value: value.into(),
    }
}

/// Rows of the Battery column (empty = "No battery sensor").
pub fn battery_rows(p: &PowerInfo) -> Vec<(&'static str, String)> {
    if !p.available {
        return Vec::new();
    }
    let runtime = if p.charging {
        "Charging".to_string()
    } else {
        p.runtime_min
            .map(|m| format!("{} left", format_runtime(m)))
            .unwrap_or_else(|| "—".into())
    };
    vec![
        ("Charge", format!("{:.0}%", p.percent.clamp(0.0, 100.0))),
        ("Runtime", runtime),
        ("Power", format!("{:.1} W", p.watts)),
    ]
}

/// "person 120 cm" for the System Info card; "" while nobody is there or there is no radar.
pub fn radar_text(present: bool, target: crate::bus::TargetKind, distance_cm: u32) -> String {
    if !present {
        return String::new();
    }
    let name = crate::services::radar::kind_name(target).replace('_', " ");
    if distance_cm > 0 {
        format!("{name} {distance_cm} cm")
    } else {
        name
    }
}

/// Rows of the System column.
pub fn system_rows(s: &SystemStats) -> Vec<(&'static str, String)> {
    vec![
        ("CPU temp", format!("{:.1} °C", s.cpu_temp_c)),
        ("Memory", format!("{:.0} MB", s.rss_mb)),
        ("Wi-Fi", format!("{}%", s.wifi_pct.min(100))),
        ("Disk free", format_disk(s.disk_free_mb)),
        (
            "IP",
            if s.ip.is_empty() {
                "—".into()
            } else {
                s.ip.clone()
            },
        ),
    ]
}

fn kv_model(rows: Vec<(&'static str, String)>) -> ModelRc<KV> {
    ModelRc::new(VecModel::from(
        rows.into_iter().map(|(l, v)| kv(l, v)).collect::<Vec<_>>(),
    ))
}

pub fn apply_power(w: &MainWindow, p: &PowerInfo) {
    let pack = w.global::<Pack>();
    pack.set_power_available(p.available);
    pack.set_power_percent(p.percent.clamp(0.0, 100.0).round() as i32);
    pack.set_power_charging(p.charging);
    pack.set_power_text(if p.available {
        power_text(p).into()
    } else {
        SharedString::new()
    });
    pack.set_stats_battery(kv_model(battery_rows(p)));
}

pub fn apply_system_stats(w: &MainWindow, s: &SystemStats) {
    w.global::<Pack>()
        .set_stats_system(kv_model(system_rows(s)));
}

/// Feed the analog hands.
pub fn apply_clock_parts(w: &MainWindow, now: DateTime<Local>) {
    let pack = w.global::<Pack>();
    pack.set_clock_h(now.hour() as i32);
    pack.set_clock_m(now.minute() as i32);
    pack.set_clock_s(now.second() as i32);
}
