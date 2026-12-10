//! Connectivity monitor (`Event::Offline`), Raspberry Pi system health reader, and the problem log behind the
//! Health page (`report`, a bounded ring plus a small rotating file under `<data>/health/`).

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use tokio::net::TcpStream;

use crate::bus::{Bus, Event};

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

async fn check_online() -> bool {
    let targets: [SocketAddr; 2] = [([1, 1, 1, 1], 443).into(), ([8, 8, 8, 8], 53).into()];
    check_online_at(&targets, Duration::from_secs(3)).await
}

/// Can any of `targets` be reached within `limit` each? (Split out so a test can point it at a closed port.)
pub async fn check_online_at(targets: &[SocketAddr], limit: Duration) -> bool {
    for addr in targets {
        if let Ok(Ok(_)) = tokio::time::timeout(limit, TcpStream::connect(addr)).await {
            return true;
        }
    }
    false
}

/// Spawn lightweight connectivity check every 60s emitting `Event::Offline(bool)`.
pub fn spawn(bus: Bus, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        let mut last_offline: Option<bool> = None;
        let mut rx = bus.subscribe();
        loop {
            let offline = !check_online().await;
            if last_offline != Some(offline) {
                last_offline = Some(offline);
                bus.emit(Event::Offline(offline));
            }
            // Check again sooner while offline, so the cloud voice comes back quickly.
            let wait = Duration::from_secs(if offline { 15 } else { 60 });
            let sleep = tokio::time::sleep(wait);
            tokio::pin!(sleep);
            loop {
                tokio::select! {
                    _ = &mut sleep => break,
                    // The voice loop also reports what it sees: keep in step with it.
                    ev = rx.recv() => match ev {
                        Ok(Event::Offline(off)) => last_offline = Some(off),
                        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    },
                }
            }
        }
    });
}

/// This device's address on the local network (no packet is sent to find it).
pub fn local_ip() -> String {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("192.0.2.1:9")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_default()
}

/// Emit `Event::SystemStats` every 10 s for the stats home card (#9).
pub fn spawn_stats(bus: Bus, data_dir: std::path::PathBuf, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(10));
        loop {
            ticker.tick().await;
            let dir = data_dir.clone();
            let Ok(s) = tokio::task::spawn_blocking(move || read_system_status(&dir)).await else {
                continue;
            };
            bus.emit(Event::SystemStats(crate::bus::SystemStats {
                cpu_temp_c: s.cpu_temp_c.unwrap_or(0.0),
                load_1m: s.load_1m.unwrap_or(0.0),
                rss_mb: s.rss_mb.unwrap_or(0.0),
                wifi_pct: s.wifi_link_pct.unwrap_or(0),
                disk_free_mb: s.disk_free_mb.unwrap_or(0),
                uptime_s: s.uptime_s.unwrap_or(0),
                ip: local_ip(),
            }));
        }
    });
}

// ------------------------------------------------------------------ problem log ("what failed, when and why")

use std::collections::VecDeque;
use std::io::Write as _;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

/// Entries kept in memory.
pub const RING_MAX: usize = 100;
/// One log file may grow to this size, then it becomes `health.log.1` (the older `.1` is overwritten): 2 x 512 KB.
pub const LOG_FILE_MAX: u64 = 512 * 1024;
const MESSAGE_MAX: usize = 200;
/// The same problem again within this many seconds only raises the counter.
const REPEAT_WINDOW_S: i64 = 60;

/// What kind of problem: "service", "network", "guard", "config", "restart", "update", "backup".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// Unix seconds.
    pub at: i64,
    pub kind: String,
    /// The part that reports it ("watchdog", "guards", "backup", ...).
    pub source: String,
    /// One plain sentence. Never holds secrets, mail or message text.
    pub message: String,
    #[serde(default = "one")]
    pub count: u32,
}

fn one() -> u32 {
    1
}

impl Problem {
    /// "14:05" today, "09.12. 14:05" for an older day.
    pub fn when_text(&self, now: i64) -> String {
        use chrono::TimeZone;
        let Some(t) = chrono::Local.timestamp_opt(self.at, 0).single() else {
            return String::new();
        };
        let same_day = chrono::Local
            .timestamp_opt(now, 0)
            .single()
            .is_some_and(|n| n.date_naive() == t.date_naive());
        t.format(if same_day { "%H:%M" } else { "%d.%m. %H:%M" })
            .to_string()
    }
}

/// Make a problem text safe to store and show: one line, no secrets, no e-mail addresses, no long token-like
/// strings, no URL query strings, at most 200 characters. The secret check is the same one the backup uses.
pub fn sanitize(text: &str) -> String {
    if crate::services::backup::contains_secret(text) {
        return "(details hidden: they looked like a key or password)".to_owned();
    }
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let words: Vec<String> = one_line
        .split(' ')
        .map(|w| {
            let core = w.trim_matches(|c: char| ",.;:()[]\"'".contains(c));
            if core.contains('@') && core.contains('.') && !core.contains("://") {
                return "<address>".to_owned();
            }
            let w = match w.split_once('?') {
                Some((head, _)) if w.contains("://") => head.to_owned(),
                _ => w.to_owned(),
            };
            if w.len() >= 32
                && w.chars()
                    .filter(|c| c.is_ascii_alphanumeric() || "-_+/=".contains(*c))
                    .count()
                    == w.len()
                && !w.contains("://")
                && !w.starts_with('/')
            {
                "<hidden>".to_owned()
            } else {
                w
            }
        })
        .collect();
    let joined = words.join(" ");
    if joined.chars().count() > MESSAGE_MAX {
        format!(
            "{}...",
            joined.chars().take(MESSAGE_MAX).collect::<String>()
        )
    } else {
        joined
    }
}

pub struct ProblemLog {
    ring: Mutex<VecDeque<Problem>>,
    file: Option<PathBuf>,
    file_max: u64,
}

use std::path::PathBuf;

impl ProblemLog {
    /// A log that keeps its file in `dir` (None = memory only). Entries of earlier runs are read back.
    pub fn new(dir: Option<&Path>, file_max: u64) -> Self {
        let file = dir.map(|d| d.join("health.log"));
        let mut ring = VecDeque::new();
        if let Some(f) = &file {
            let mut lines = Vec::new();
            for p in [f.with_extension("log.1"), f.clone()] {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    lines.extend(
                        text.lines()
                            .filter_map(|l| serde_json::from_str::<Problem>(l).ok()),
                    );
                }
            }
            let skip = lines.len().saturating_sub(RING_MAX);
            ring.extend(lines.into_iter().skip(skip));
        }
        Self {
            ring: Mutex::new(ring),
            file,
            file_max,
        }
    }

    /// Record a problem (sanitized). The same text again within a minute only counts up.
    pub fn report_at(&self, at: i64, kind: &str, source: &str, message: &str) {
        let message = sanitize(message);
        let entry = {
            let mut ring = self.ring.lock().unwrap();
            if let Some(last) = ring.back_mut() {
                if last.source == source
                    && last.kind == kind
                    && last.message == message
                    && at - last.at <= REPEAT_WINDOW_S
                {
                    last.count += 1;
                    last.at = at;
                    return;
                }
            }
            let p = Problem {
                at,
                kind: kind.to_owned(),
                source: source.to_owned(),
                message,
                count: 1,
            };
            if ring.len() >= RING_MAX {
                ring.pop_front();
            }
            ring.push_back(p.clone());
            p
        };
        if let Err(e) = self.append(&entry) {
            tracing::debug!("health log file: {e}");
        }
    }

    fn append(&self, p: &Problem) -> std::io::Result<()> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if std::fs::metadata(path).is_ok_and(|m| m.len() >= self.file_max) {
            std::fs::rename(path, path.with_extension("log.1"))?;
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        writeln!(f, "{}", serde_json::to_string(p).unwrap_or_default())
    }

    /// The newest `n` problems, newest first.
    pub fn recent(&self, n: usize) -> Vec<Problem> {
        self.ring
            .lock()
            .unwrap()
            .iter()
            .rev()
            .take(n)
            .cloned()
            .collect()
    }
}

static LOG: OnceLock<ProblemLog> = OnceLock::new();

/// Start the log in `<data_dir>/health/` and note the start-up. Call once.
pub fn init_log(data_dir: &Path) {
    let log = LOG.get_or_init(|| ProblemLog::new(Some(&data_dir.join("health")), LOG_FILE_MAX));
    log.report_at(
        chrono::Local::now().timestamp(),
        "restart",
        "homepot",
        "Homepot started",
    );
}

/// The one function other services call to say that something failed. Safe to call from anywhere, also
/// before `init_log` (then the entry is only kept in memory).
pub fn report(kind: &str, source: &str, message: &str) {
    LOG.get_or_init(|| ProblemLog::new(None, LOG_FILE_MAX))
        .report_at(chrono::Local::now().timestamp(), kind, source, message);
}

pub fn recent_problems(n: usize) -> Vec<Problem> {
    LOG.get().map(|l| l.recent(n)).unwrap_or_default()
}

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

/// The Health page from the log and the numbers: newest problem first; "Homepot started" lines are listed too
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
            row("09.12. 18:01", "Restart", "Homepot started"),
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

/// Turn events other services already send into problem entries, so the watchdog, the guards and the update
/// check show up on the Health page without being changed. (The backup and the guards also call [`report`].)
pub fn spawn_log(bus: Bus, data_dir: PathBuf, rt: &tokio::runtime::Handle) {
    init_log(&data_dir);
    // The "ready" marker `deploy/update.sh` waits for: written a few seconds after start-up, once the event loop runs.
    let marker_dir = data_dir.join("health");
    rt.spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let _ = std::fs::create_dir_all(&marker_dir);
        let _ = std::fs::write(
            marker_dir.join("ready"),
            format!("{}\n", chrono::Local::now().to_rfc3339()),
        );
    });
    let mut rx = bus.subscribe();
    let mut cmds = bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            let ev = tokio::select! {
                e = rx.recv() => e,
                c = cmds.recv() => {
                    match c {
                        Ok(crate::bus::Command::HealthRefresh) => {
                            let dir = data_dir.clone();
                            if let Ok(v) = tokio::task::spawn_blocking(move || current_view(&dir, 30)).await {
                                bus.emit(Event::HealthReport(v));
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        _ => {}
                    }
                    continue;
                }
            };
            match ev {
                Ok(Event::Notification { kind, title, text }) if kind == "watchdog" && (title.contains("DOWN") || title.contains("certificate")) => {
                    report("service", "watchdog", &format!("{title}: {text}"));
                }
                Ok(Event::UrgentAlert { title, body }) => report("guard", "guards", &format!("{title}: {body}")),
                Ok(Event::Offline(true)) => report("network", "connectivity", "No internet connection (the device keeps working offline)"),
                Ok(Event::UpdateStatus(msg)) if msg.to_lowercase().contains("fail") || msg.to_lowercase().contains("error") => report("update", "update", &msg),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                _ => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pi_proc_and_sys_metrics() {
        assert!((parse_thermal_temp_c("48234\n").unwrap() - 48.234).abs() < 0.01);

        let status = "Name:\thomepot\nVmSize:\t180000 kB\nVmRSS:\t42500 kB\n";
        assert!((parse_proc_rss_mb(status).unwrap() - 41.5039).abs() < 0.01);

        let wireless = "\
Inter-| sta-|   Quality        |   Discarded packets               | Missed | WE
 face | tus | link level noise |  nwid  crypt   frag  retry   misc | beacon | 22
 wlan0: 0000   56.  -54.  -256        0      0      0      0      0        0
";
        let (iface, pct, dbm) = parse_proc_net_wireless(wireless).unwrap();
        assert_eq!(iface, "wlan0");
        assert_eq!(pct, 80);
        assert_eq!(dbm, -54);

        let df_out = "\
Filesystem     1K-blocks      Used Available Use% Mounted on
/dev/mmcblk0p2  29812340   4123456  24150000  15% /
";
        let (free, total) = parse_df_k_mb(df_out).unwrap();
        assert_eq!(free, 24150000 / 1024);
        assert_eq!(total, 29812340 / 1024);
    }

    // ---------------------------------------------------------------- problem log

    #[test]
    fn sanitize_hides_secrets_addresses_and_tokens() {
        assert!(sanitize("login failed, password = hunter2hunter2").contains("hidden"));
        assert!(sanitize("key sk-ant-abcdef123456").contains("hidden"));
        let s = sanitize("Mail from bob@example.com failed: https://x.org/cb?code=abc123 token 0123456789abcdef0123456789abcdef0123");
        assert!(
            !s.contains("bob@") && !s.contains("code=abc123") && !s.contains("0123456789abcdef"),
            "{s}"
        );
        assert!(
            s.contains("<address>") && s.contains("https://x.org/cb"),
            "{s}"
        );
        assert!(sanitize(&"x ".repeat(300)).chars().count() <= MESSAGE_MAX + 3);
        assert!(!sanitize("a\nb\r\nc").contains('\n'));
    }

    #[test]
    fn ring_is_bounded_counts_repeats_and_the_file_rotates() {
        let dir = std::env::temp_dir().join(format!("homepot-health-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = ProblemLog::new(Some(&dir), 2000);
        for i in 0..300 {
            log.report_at(
                1_000 + i * 100,
                "service",
                "watchdog",
                &format!("problem number {i} with some words to fill the file"),
            );
        }
        assert_eq!(log.recent(1000).len(), RING_MAX);
        assert!(log.recent(1)[0].message.contains("299"), "newest first");
        // Same text within a minute: one entry, counted.
        log.report_at(100_000, "network", "x", "down");
        log.report_at(100_010, "network", "x", "down");
        assert_eq!((log.recent(1)[0].count, log.recent(2).len()), (2, 2));
        // Two files of at most file_max (+ one line) each.
        let size = |n: &str| std::fs::metadata(dir.join(n)).map(|m| m.len()).unwrap_or(0);
        assert!(
            size("health.log") <= 2000 + 300 && size("health.log.1") <= 2000 + 300,
            "{} {}",
            size("health.log"),
            size("health.log.1")
        );
        assert!(size("health.log.1") > 0);
        // A new log reads the old entries back.
        let again = ProblemLog::new(Some(&dir), 2000);
        assert!(!again.recent(5).is_empty());
        // No secret reached the file.
        log.report_at(
            200_000,
            "backup",
            "backup",
            "push failed token = abcdefgh12345678",
        );
        let text = std::fs::read_to_string(dir.join("health.log")).unwrap();
        assert!(!text.contains("abcdefgh12345678"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn view_counts_problems_but_not_restarts() {
        let p = |kind: &str| Problem {
            at: 1_000_000,
            kind: kind.into(),
            source: "s".into(),
            message: "m".into(),
            count: 1,
        };
        let v = build_view(
            &[p("restart"), p("service")],
            &HealthNumbers::default(),
            1_000_000,
        );
        assert_eq!(v.summary, "1 problem recorded");
        assert_eq!(v.problems.len(), 2);
        assert_eq!(v.numbers.len(), 4);
        assert!(v.numbers.iter().all(|(_, d)| d == "not available"));
        assert_eq!(
            parse_meminfo_mb("MemTotal: 8192000 kB\nMemAvailable: 4096000 kB\n"),
            Some((4000, 8000))
        );
    }

    // ---------------------------------------------------------------- works without internet

    #[tokio::test]
    async fn connectivity_check_with_a_closed_port_says_offline_fast() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        drop(l); // closed port: connection refused
        let started = std::time::Instant::now();
        assert!(!check_online_at(&[addr], Duration::from_secs(2)).await);
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[tokio::test]
    async fn offline_the_clock_timers_backup_selftest_and_health_still_work() {
        use crate::bus::{Bus, Event};
        use crate::services::{backup, selftest, ServiceState};
        let dir = std::env::temp_dir().join(format!("homepot-offline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("state")).unwrap();
        std::fs::write(dir.join("state/alarms.json"), "[]").unwrap();
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let st = ServiceState::new_for_test(
            bus.clone(),
            std::sync::Arc::new(crate::config::Config::default()),
            dir.clone(),
        );
        bus.emit(Event::Offline(true));

        // Timers and alarms are local.
        assert!(st.timers.add_timer(60, "tea").is_ok());
        assert_eq!(st.timers.list_all().0.len(), 1);

        // The nightly backup in "local" mode needs no network: it makes a compressed copy and says so.
        st.backup
            .set_config(None, None, Some("local"), None)
            .unwrap();
        let conf = dir.join("conf");
        std::fs::create_dir_all(&conf).unwrap();
        let status = tokio::time::timeout(Duration::from_secs(20), st.backup.run_now(&conf))
            .await
            .expect("no hang")
            .unwrap();
        assert!(status.contains("archive"), "{status}");
        assert_eq!(
            backup::list_archives(&dir.join(backup::ARCHIVE_DIR)).len(),
            1
        );

        // The self-test never hangs and, without hardware, reports "not available" for every hardware part.
        let probes: std::sync::Arc<dyn selftest::Probes> =
            std::sync::Arc::new(selftest::RealProbes::with_hardware(st.clone(), false));
        let started = std::time::Instant::now();
        let results = selftest::run_auto(probes, Duration::from_secs(5)).await;
        assert!(started.elapsed() < Duration::from_secs(5));
        for (id, status, detail) in &results {
            if id != "network" {
                assert_eq!(*status, selftest::Status::Unavailable, "{id}");
                assert_eq!(detail, "not available on this machine");
            }
        }

        // The Health page is built from local data.
        report("network", "connectivity", "No internet connection");
        assert!(!current_view(&dir, 10).problems.is_empty());

        // Going offline raised no error toast.
        let mut toasts = 0;
        while let Ok(e) = rx.try_recv() {
            if matches!(e, Event::Toast(_)) {
                toasts += 1;
            }
        }
        assert_eq!(toasts, 0, "no error toast");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
