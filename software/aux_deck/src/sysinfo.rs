//! This Pi's own temperature, load and RAM, plus the PC link telemetry reply. Parsers are pure.

use serde_json::Value;

pub fn parse_millidegrees(text: &str) -> Option<f32> {
    text.trim().parse::<f32>().ok().map(|m| m / 1000.0)
}

/// First field of /proc/loadavg (1-minute load).
pub fn parse_load1(text: &str) -> Option<f32> {
    text.split_whitespace().next()?.parse().ok()
}

/// (total_kb, available_kb) from /proc/meminfo.
pub fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| -> Option<u64> {
        text.lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|r| r.trim().trim_end_matches("kB").trim().parse().ok())
    };
    let total = field("MemTotal:")?;
    let avail = field("MemAvailable:")?;
    (total > 0).then_some((total, avail.min(total)))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PiStats {
    pub temp_c: Option<f32>,
    pub load1: Option<f32>,
    /// (used_kb, total_kb)
    pub ram: Option<(u64, u64)>,
}

pub fn read_pi_stats() -> PiStats {
    let rd = |p: &str| std::fs::read_to_string(p).ok();
    PiStats {
        temp_c: rd("/sys/class/thermal/thermal_zone0/temp").and_then(|t| parse_millidegrees(&t)),
        load1: rd("/proc/loadavg").and_then(|t| parse_load1(&t)),
        ram: rd("/proc/meminfo")
            .and_then(|t| parse_meminfo(&t))
            .map(|(t, a)| (t - a, t)),
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PcTelemetry {
    pub cpu_temp: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub build: Option<String>,
}

/// Parse the HomePod's `GET /api/pc` answer (`services/link.rs` `LinkHub::state_json`):
///
/// ```json
/// {"enabled":true,"connected":true,"pc_version":"0.1.0",
///  "telemetry":{"cpu_temp_c":61.5,"gpu_temp_c":55.0,"ram_used_mb":9000,"ram_total_mb":32000,"load1":0.5},
///  "clipboard_entries":3,"drops":[],"last_screenshot":null}
/// ```
///
/// `None` = the PC is not linked (link off, no companion connected, no telemetry yet) or the body is not
/// that JSON. Temperatures are `null` when the PC has no sensor. The HomePod has no build status, so
/// `build` stays `None`.
pub fn parse_pc_telemetry(body: &str) -> Option<PcTelemetry> {
    let v: Value = serde_json::from_str(body).ok()?;
    if v.get("enabled").and_then(Value::as_bool) == Some(false)
        || v.get("connected").and_then(Value::as_bool) != Some(true)
    {
        return None;
    }
    let t = v.get("telemetry").filter(|t| t.is_object())?;
    let num = |k: &str| t.get(k).and_then(Value::as_f64).map(|x| x as f32);
    Some(PcTelemetry {
        cpu_temp: num("cpu_temp_c"),
        gpu_temp: num("gpu_temp_c"),
        build: None,
    })
}

/// curl is used for the one GET so the deck needs no HTTP/TLS stack of its own. The pairing token goes
/// in the `X-Dexa-Token` header, the same one the PC companion sends.
pub fn pc_fetch_argv(url: &str, token: Option<&str>) -> Vec<String> {
    let mut v: Vec<String> = ["curl", "-sS", "--fail", "--max-time", "4"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(t) = token {
        v.push("-H".into());
        v.push(format!("X-Dexa-Token: {t}"));
    }
    v.push(url.to_string());
    v
}

/// Workspace (MangoWC tag) state for the workspace tiles: the current one and the window count of 1..9.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Workspaces {
    /// 1..9, or 0 when no tag is active.
    pub active: i32,
    pub windows: [i32; 9],
}

/// Read-only query of the local MangoWC (the Desktop Mode compositor the SUPER+n tiles talk to).
/// `mmsg get ...` only reads; it needs MANGO_INSTANCE_SIGNATURE, which mango sets for the apps it starts.
pub fn workspaces_argv() -> Vec<String> {
    ["mmsg", "get", "all-monitors"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// Parse `mmsg get all-monitors` (MangoWC IPC, `src/ipc/ipc.c` `build_monitor_json`):
///
/// ```json
/// {"monitors":[{"name":"HDMI-A-1","active":true,
///   "tags":[{"index":1,"is_active":true,"is_urgent":false,"layout":"T","client_count":2}, ...], ...}]}
/// ```
///
/// SUPER+n acts on the focused monitor ("active"). The deck's own output (`--output`, e.g. DSI-1) is skipped
/// when another monitor exists, because touching the deck can focus it. `None` = not that JSON / no monitors.
pub fn parse_workspaces(body: &str, own_output: Option<&str>) -> Option<Workspaces> {
    let v: Value = serde_json::from_str(body).ok()?;
    let mons: Vec<&Value> = v
        .get("monitors")?
        .as_array()?
        .iter()
        .filter(|m| m.get("tags").and_then(Value::as_array).is_some())
        .collect();
    let name = |m: &Value| m.get("name").and_then(Value::as_str).map(str::to_string);
    let others: Vec<&Value> = mons
        .iter()
        .copied()
        .filter(|m| own_output.is_none() || name(m).as_deref() != own_output)
        .collect();
    let pool = if others.is_empty() { &mons } else { &others };
    let mon = pool
        .iter()
        .find(|m| m.get("active").and_then(Value::as_bool) == Some(true))
        .or_else(|| pool.first())?;
    let mut ws = Workspaces::default();
    for t in mon.get("tags")?.as_array()? {
        let Some(i) = t
            .get("index")
            .and_then(Value::as_i64)
            .filter(|i| (1..=9).contains(i))
        else {
            continue;
        };
        ws.windows[(i - 1) as usize] = t
            .get("client_count")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .clamp(0, 999) as i32;
        if t.get("is_active").and_then(Value::as_bool) == Some(true) && ws.active == 0 {
            ws.active = i as i32;
        }
    }
    Some(ws)
}

/// ("61 C" text, 0..1 bar fill) or ("--", -1) when unknown. 100 C = full bar.
pub fn fmt_temp(t: Option<f32>) -> (String, f32) {
    match t {
        Some(t) => (format!("{:.0} \u{b0}C", t), (t / 100.0).clamp(0.0, 1.0)),
        None => ("--".into(), -1.0),
    }
}

/// Load is shown as a number; the bar is load per core.
pub fn fmt_load(l: Option<f32>, cores: usize) -> (String, f32) {
    match l {
        Some(l) => (format!("{l:.2}"), (l / cores.max(1) as f32).clamp(0.0, 1.0)),
        None => ("--".into(), -1.0),
    }
}

/// (used_kb, total_kb) -> "312 / 948 MB".
pub fn fmt_ram(r: Option<(u64, u64)>) -> (String, f32) {
    match r {
        Some((used, total)) if total > 0 => (
            format!("{} / {} MB", used / 1024, total / 1024),
            (used as f32 / total as f32).clamp(0.0, 1.0),
        ),
        _ => ("--".into(), -1.0),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn formatting() {
        assert_eq!(
            super::fmt_temp(Some(61.4)),
            ("61 \u{b0}C".to_string(), 0.614)
        );
        assert_eq!(super::fmt_temp(None).1, -1.0);
        assert_eq!(super::fmt_load(Some(2.0), 4), ("2.00".to_string(), 0.5));
        assert_eq!(
            super::fmt_ram(Some((512 * 1024, 1024 * 1024))),
            ("512 / 1024 MB".to_string(), 0.5)
        );
        assert_eq!(super::fmt_ram(None).0, "--");
    }

    use super::*;

    #[test]
    fn temp_load_mem() {
        assert_eq!(parse_millidegrees("48312\n"), Some(48.312));
        assert_eq!(parse_millidegrees("x"), None);
        assert_eq!(parse_load1("0.52 0.40 0.31 1/200 1234"), Some(0.52));
        let mem = "MemTotal:         948304 kB\nMemFree:  1 kB\nMemAvailable:     512000 kB\n";
        assert_eq!(parse_meminfo(mem), Some((948304, 512000)));
        assert_eq!(parse_meminfo("MemTotal: 5 kB"), None);
    }

    #[test]
    fn pc_telemetry_is_the_homepod_api_pc_shape() {
        let body = r#"{"enabled":true,"connected":true,"pc_version":"0.1.0","telemetry":{"cpu_temp_c":61.5,"gpu_temp_c":55.0,"ram_used_mb":9000,"ram_total_mb":32000,"load1":0.5},"clipboard_entries":3,"drops":[],"last_screenshot":null}"#;
        assert_eq!(
            parse_pc_telemetry(body).unwrap(),
            PcTelemetry {
                cpu_temp: Some(61.5),
                gpu_temp: Some(55.0),
                build: None
            }
        );
        // No GPU sensor: null temperature.
        let b = r#"{"enabled":true,"connected":true,"telemetry":{"cpu_temp_c":40.0,"gpu_temp_c":null,"ram_used_mb":1,"ram_total_mb":2,"load1":0.0}}"#;
        assert_eq!(parse_pc_telemetry(b).unwrap().gpu_temp, None);
        // Link off, PC not connected, or connected but no telemetry yet: not linked.
        assert!(parse_pc_telemetry(r#"{"enabled":false,"connected":false}"#).is_none());
        assert!(
            parse_pc_telemetry(r#"{"enabled":true,"connected":false,"telemetry":null}"#).is_none()
        );
        assert!(
            parse_pc_telemetry(r#"{"enabled":true,"connected":true,"telemetry":null}"#).is_none()
        );
        assert!(parse_pc_telemetry("not json").is_none());
        assert!(parse_pc_telemetry("{}").is_none());
    }

    fn mon(name: &str, active: bool, tags: &[(i64, bool, i64)]) -> String {
        let t: Vec<String> = tags
            .iter()
            .map(|(i, a, c)| format!(r#"{{"index":{i},"is_active":{a},"is_urgent":false,"layout":"T","client_count":{c}}}"#))
            .collect();
        format!(
            r#"{{"name":"{name}","active":{active},"x":0,"tags":[{}],"active_tags":[]}}"#,
            t.join(",")
        )
    }

    #[test]
    fn workspaces_from_mmsg_all_monitors() {
        let hdmi = mon(
            "HDMI-A-1",
            false,
            &[(1, false, 2), (2, false, 0), (3, true, 1), (9, false, 4)],
        );
        let dsi = mon("DSI-1", true, &[(1, true, 1)]);
        let body = format!(r#"{{"monitors":[{dsi},{hdmi}]}}"#);
        // The deck's own output is skipped even though it is focused.
        let w = parse_workspaces(&body, Some("DSI-1")).unwrap();
        assert_eq!(w.active, 3);
        assert_eq!(w.windows, [2, 0, 1, 0, 0, 0, 0, 0, 4]);
        // Without --output: the focused monitor.
        let w = parse_workspaces(&body, None).unwrap();
        assert_eq!((w.active, w.windows[0]), (1, 1));
        // Only the own output exists: use it.
        let w = parse_workspaces(&format!(r#"{{"monitors":[{dsi}]}}"#), Some("DSI-1")).unwrap();
        assert_eq!(w.active, 1);
        // Two other monitors: the focused one wins; none focused: the first.
        let b = mon("DP-2", true, &[(5, true, 0)]);
        assert_eq!(
            parse_workspaces(&format!(r#"{{"monitors":[{hdmi},{b}]}}"#), Some("DSI-1"))
                .unwrap()
                .active,
            5
        );
        assert_eq!(
            parse_workspaces(&format!(r#"{{"monitors":[{hdmi},{dsi}]}}"#), Some("X"))
                .unwrap()
                .active,
            1
        );
        // Out-of-range tags are ignored.
        let w = parse_workspaces(
            &format!(
                r#"{{"monitors":[{}]}}"#,
                mon("A", true, &[(0, true, 3), (12, false, 1), (4, true, 2)])
            ),
            None,
        )
        .unwrap();
        assert_eq!((w.active, w.windows[3]), (4, 2));
        // Not the expected answer: no data.
        assert!(parse_workspaces(r#"{"monitors":[]}"#, None).is_none());
        assert!(parse_workspaces(r#"{"error":"unknown command"}"#, None).is_none());
        assert!(parse_workspaces("MANGO_INSTANCE_SIGNATURE is not set", None).is_none());
        assert_eq!(workspaces_argv(), vec!["mmsg", "get", "all-monitors"]);
    }

    #[test]
    fn fetch_argv_carries_token() {
        let v = pc_fetch_argv("http://pc/t", Some("s3"));
        assert_eq!(v.last().unwrap(), "http://pc/t");
        assert!(v.contains(&"X-Dexa-Token: s3".to_string()));
        assert!(!v.iter().any(|a| a.contains("Authorization")));
        assert!(!pc_fetch_argv("http://pc/t", None).contains(&"-H".to_string()));
    }
}
