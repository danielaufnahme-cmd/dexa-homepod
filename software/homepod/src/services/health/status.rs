//! Raspberry Pi system status: temperature, process memory, Wi-Fi, disk, and the readable summary.

use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct SystemStatus {
    pub cpu_temp_c: Option<f32>,
    pub rss_mb: Option<f32>,
    pub wifi_iface: Option<String>,
    pub wifi_link_pct: Option<u8>,
    pub wifi_signal_dbm: Option<i32>,
    pub disk_free_mb: Option<u64>,
    pub disk_total_mb: Option<u64>,
    pub uptime_s: Option<u64>,
    pub load_1m: Option<f32>,
}

/// Parse `/sys/class/thermal/thermal_zone0/temp` content (millidegrees C -> Celsius).
pub fn parse_thermal_temp_c(raw: &str) -> Option<f32> {
    let milli: f32 = raw.trim().parse().ok()?;
    Some(if milli > 200.0 { milli / 1000.0 } else { milli })
}

/// Parse `VmRSS` in MB from `/proc/self/status`.
pub fn parse_proc_rss_mb(status_text: &str) -> Option<f32> {
    for line in status_text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: f32 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024.0);
        }
    }
    None
}

/// Parse `/proc/net/wireless` into `(iface, link_pct, signal_dbm)`.
pub fn parse_proc_net_wireless(text: &str) -> Option<(String, u8, i32)> {
    for line in text.lines().skip(2) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((iface, rest)) = trimmed.split_once(':') else {
            continue;
        };
        let cols: Vec<&str> = rest.split_whitespace().collect();
        if cols.len() < 3 {
            continue;
        }
        let link_raw: f32 = cols[1].trim_end_matches('.').parse().ok()?;
        let level_raw: f32 = cols[2].trim_end_matches('.').parse().ok()?;
        // Linux wireless link quality is typically 0..70
        let pct = ((link_raw / 70.0) * 100.0).round().clamp(0.0, 100.0) as u8;
        let dbm = level_raw.round() as i32;
        return Some((iface.trim().to_string(), pct, dbm));
    }
    None
}

/// Parse `df -k <path>` output into `(free_mb, total_mb)`.
pub fn parse_df_k_mb(output: &str) -> Option<(u64, u64)> {
    for line in output.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        // Filesystem 1K-blocks Used Available Use% Mounted
        if cols.len() >= 4 {
            let total_kb: u64 = cols[1].parse().ok()?;
            let avail_kb: u64 = cols[3].parse().ok()?;
            return Some((avail_kb / 1024, total_kb / 1024));
        }
    }
    None
}

pub fn read_system_status(data_dir: &Path) -> SystemStatus {
    let mut st = SystemStatus::default();

    if let Ok(raw) = std::fs::read_to_string("/sys/class/thermal/thermal_zone0/temp") {
        st.cpu_temp_c = parse_thermal_temp_c(&raw);
    }
    if let Ok(raw) = std::fs::read_to_string("/proc/self/status") {
        st.rss_mb = parse_proc_rss_mb(&raw);
    }
    if let Ok(raw) = std::fs::read_to_string("/proc/net/wireless") {
        if let Some((iface, pct, dbm)) = parse_proc_net_wireless(&raw) {
            st.wifi_iface = Some(iface);
            st.wifi_link_pct = Some(pct);
            st.wifi_signal_dbm = Some(dbm);
        }
    }
    let check_path = if data_dir.exists() {
        data_dir
    } else {
        Path::new("/")
    };
    if let Ok(out) = std::process::Command::new("df")
        .arg("-k")
        .arg(check_path)
        .output()
    {
        if out.status.success() {
            let txt = String::from_utf8_lossy(&out.stdout);
            if let Some((free_mb, total_mb)) = parse_df_k_mb(&txt) {
                st.disk_free_mb = Some(free_mb);
                st.disk_total_mb = Some(total_mb);
            }
        }
    }
    if let Ok(raw) = std::fs::read_to_string("/proc/uptime") {
        if let Some(secs) = raw
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<f64>().ok())
        {
            st.uptime_s = Some(secs.round() as u64);
        }
    }
    if let Ok(raw) = std::fs::read_to_string("/proc/loadavg") {
        if let Some(load) = raw
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<f32>().ok())
        {
            st.load_1m = Some(load);
        }
    }
    st
}

pub fn format_system_status(st: &SystemStatus) -> String {
    let mut parts = Vec::new();
    if let Some(t) = st.cpu_temp_c {
        parts.push(format!("CPU temp: {t:.1}°C"));
    }
    if let Some(rss) = st.rss_mb {
        parts.push(format!("Memory (RSS): {rss:.1} MB"));
    }
    if let (Some(iface), Some(pct), Some(dbm)) =
        (&st.wifi_iface, st.wifi_link_pct, st.wifi_signal_dbm)
    {
        parts.push(format!("Wi-Fi ({iface}): {pct}% ({dbm} dBm)"));
    }
    if let (Some(free), Some(total)) = (st.disk_free_mb, st.disk_total_mb) {
        parts.push(format!("Disk free: {free} MB / {total} MB"));
    }
    if let Some(load) = st.load_1m {
        parts.push(format!("Load (1m): {load:.2}"));
    }
    if let Some(up) = st.uptime_s {
        let hours = up / 3600;
        let mins = (up % 3600) / 60;
        parts.push(format!("Uptime: {hours}h {mins}m"));
    }
    if parts.is_empty() {
        "System status metrics unavailable on this host.".into()
    } else {
        parts.join("\n")
    }
}
