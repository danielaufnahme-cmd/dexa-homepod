//! Server watchdog: checks a list of servers every `interval_secs` and tells the owner when one goes
//! down and when it is back (with how long it was down).
//!
//! ```toml
//! [watchdog]
//! interval_secs = 60
//! failures_to_down = 2          # consecutive failed checks before "down"
//! [[watchdog.servers]]
//! name = "Calendar"
//! kind = "http"                 # http | tcp | tls | ping
//! target = "https://cloud.example.com"
//! ```
//!
//! * `http`  GET, up when the status is below 500
//! * `tcp`   connect to `host:port`
//! * `tls`   TLS handshake (certificate checked against the web roots) and days until it expires; warns below 14 days
//! * `ping`  one ICMP echo through the `ping` binary (argv only). Target `gateway` = the default gateway, auto-detected
//!
//! Down and recovery go to ntfy, Matrix, the notification feed and a toast. The servers can be edited in the
//! web panel (`GET/POST /api/watchdog`); edits are kept in `<data_dir>/state/watchdog.json`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::bus::{Bus, Event};
use crate::services::{matrix, ntfy, ServiceState};

pub const CERT_WARN_DAYS: i64 = 14;
const MIN_INTERVAL_S: u64 = 10;
const MAX_SERVERS: usize = 30;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct ServerCfg {
    pub name: String,
    /// "http" | "tcp" | "tls" | "ping"
    pub kind: String,
    pub target: String,
    pub enabled: bool,
}

impl Default for ServerCfg {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: "http".into(),
            target: String::new(),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct WatchdogConfig {
    pub enabled: bool,
    pub interval_secs: u64,
    pub failures_to_down: u32,
    pub timeout_secs: u64,
    pub servers: Vec<ServerCfg>,
}

impl Default for WatchdogConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_secs: 60,
            failures_to_down: 2,
            timeout_secs: 8,
            servers: default_servers(),
        }
    }
}

fn server(name: &str, kind: &str, target: &str, enabled: bool) -> ServerCfg {
    ServerCfg {
        name: name.into(),
        kind: kind.into(),
        target: target.into(),
        enabled,
    }
}

/// Used when `[[watchdog.servers]]` is not in the config: only two generic checks, no personal server. Add your own
/// servers in the config or in the web panel.
pub fn default_servers() -> Vec<ServerCfg> {
    vec![
        server("Internet", "ping", "1.1.1.1", true),
        server("Gateway", "ping", "gateway", true),
    ]
}

// ------------------------------------------------------------ validation

fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && !h.starts_with('-')
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

fn split_host_port(target: &str, default_port: Option<u16>) -> Option<(String, u16)> {
    let t = target.trim();
    if let Some(rest) = t.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if tail.is_empty() => default_port?,
            None => return None,
        };
        return Some((host.to_owned(), port));
    }
    match t.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Some((h.to_owned(), p.parse().ok()?)),
        Some(_) => None,
        None => Some((t.to_owned(), default_port?)),
    }
}

/// Is this entry something the watchdog may run?
pub fn validate_server(s: &ServerCfg) -> Result<(), String> {
    let name = s.name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("Give every server a name of up to 40 characters".into());
    }
    let ok = match s.kind.as_str() {
        "http" => url::Url::parse(s.target.trim())
            .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some()),
        "tcp" => split_host_port(&s.target, None).is_some_and(|(h, p)| valid_host(&h) && p > 0),
        "tls" => {
            split_host_port(&s.target, Some(443)).is_some_and(|(h, p)| valid_host(&h) && p > 0)
        }
        "ping" => s.target.trim() == "gateway" || valid_host(s.target.trim()),
        _ => return Err("kind must be http, tcp, tls or ping".into()),
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "'{}' is not a valid {} target",
            s.target.trim(),
            s.kind
        ))
    }
}

// -------------------------------------------------------------- state machine

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transition {
    None,
    WentDown,
    /// Back up; `downtime_s` counts from the first failed check of the outage.
    Recovered {
        downtime_s: u64,
    },
}

#[derive(Debug, Clone)]
pub struct Tracker {
    up: bool,
    fails: u32,
    first_fail: Option<u64>,
    down_since: Option<u64>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self {
            up: true,
            fails: 0,
            first_fail: None,
            down_since: None,
        }
    }
}

impl Tracker {
    /// Feed one check result. `need` consecutive failures make it "down"; the first success brings it back.
    pub fn observe(&mut self, ok: bool, now: u64, need: u32) -> Transition {
        if ok {
            let t = match (self.up, self.down_since) {
                (false, Some(since)) => Transition::Recovered {
                    downtime_s: now.saturating_sub(since),
                },
                (false, None) => Transition::Recovered { downtime_s: 0 },
                _ => Transition::None,
            };
            *self = Self::default();
            return t;
        }
        self.fails += 1;
        self.first_fail.get_or_insert(now);
        if self.up && self.fails >= need.max(1) {
            self.up = false;
            self.down_since = self.first_fail;
            return Transition::WentDown;
        }
        Transition::None
    }

    pub fn is_up(&self) -> bool {
        self.up
    }

    pub fn failing(&self) -> bool {
        self.fails > 0
    }

    pub fn down_since(&self) -> Option<u64> {
        self.down_since
    }
}

/// True once when the certificate is close to expiry; re-armed when it is renewed.
pub fn cert_warning(days_left: i64, warned: &mut bool) -> bool {
    if days_left >= CERT_WARN_DAYS {
        *warned = false;
        return false;
    }
    !std::mem::replace(warned, true)
}

/// Whole days from `now` until `not_after` (both unix seconds); negative once expired.
pub fn days_until(not_after: i64, now: i64) -> i64 {
    (not_after - now).div_euclid(86_400)
}

pub fn fmt_downtime(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min", secs / 60),
        3600..=86_399 => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
        _ => format!("{} d {} h", secs / 86_400, secs % 86_400 / 3600),
    }
}

// ------------------------------------------------------------ certificate parsing

/// One DER element: (tag, content, rest).
fn der_next(buf: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *buf.first()?;
    let first = *buf.get(1)?;
    let (len, hdr) = if first < 0x80 {
        (first as usize, 2)
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 || buf.len() < 2 + n {
            return None;
        }
        (
            buf[2..2 + n]
                .iter()
                .fold(0usize, |a, b| (a << 8) | *b as usize),
            2 + n,
        )
    };
    let end = hdr.checked_add(len)?;
    Some((tag, buf.get(hdr..end)?, buf.get(end..)?))
}

fn parse_asn1_time(tag: u8, bytes: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(bytes).ok()?;
    let digits = s.strip_suffix('Z')?;
    let (year, rest) = match tag {
        0x17 if digits.len() == 12 => {
            let yy: i32 = digits[..2].parse().ok()?;
            (if yy < 50 { 2000 + yy } else { 1900 + yy }, &digits[2..])
        }
        0x18 if digits.len() == 14 => (digits[..4].parse().ok()?, &digits[4..]),
        _ => return None,
    };
    let part = |i: usize| rest.get(i..i + 2)?.parse::<u32>().ok();
    let date = chrono::NaiveDate::from_ymd_opt(year, part(0)?, part(2)?)?;
    Some(
        date.and_hms_opt(part(4)?, part(6)?, part(8)?)?
            .and_utc()
            .timestamp(),
    )
}

/// The `notAfter` time (unix seconds) of a DER certificate.
pub fn cert_not_after(der: &[u8]) -> Option<i64> {
    let (_, cert, _) = der_next(der)?;
    let (_, tbs, _) = der_next(cert)?;
    // [0] version (optional), serial, signature algorithm, issuer, validity
    let (tag, _, after_version) = der_next(tbs)?;
    let rest = if tag == 0xA0 { after_version } else { tbs };
    let (_, _, rest) = der_next(rest)?; // serial
    let (_, _, rest) = der_next(rest)?; // signature algorithm
    let (_, _, rest) = der_next(rest)?; // issuer
    let (_, validity, _) = der_next(rest)?;
    let (_, _, after_start) = der_next(validity)?; // notBefore
    let (tag, end, _) = der_next(after_start)?; // notAfter
    parse_asn1_time(tag, end)
}

// ---------------------------------------------------------------- checks

#[derive(Debug, Clone, Default, Serialize)]
pub struct CheckResult {
    pub ok: bool,
    pub detail: String,
    pub ms: u64,
    pub cert_days: Option<i64>,
}

fn fail(detail: impl Into<String>, started: Instant) -> CheckResult {
    CheckResult {
        ok: false,
        detail: detail.into(),
        ms: started.elapsed().as_millis() as u64,
        cert_days: None,
    }
}

pub async fn check_http(url: &str, timeout: Duration) -> CheckResult {
    let t0 = Instant::now();
    let client = match reqwest::Client::builder()
        .timeout(timeout)
        .user_agent("dexa-homepod-watchdog")
        .build()
    {
        Ok(c) => c,
        Err(e) => return fail(e.to_string(), t0),
    };
    match client.get(url).send().await {
        Ok(r) => {
            let code = r.status().as_u16();
            CheckResult {
                ok: code < 500,
                detail: format!("HTTP {code}"),
                ms: t0.elapsed().as_millis() as u64,
                cert_days: None,
            }
        }
        Err(e) if e.is_timeout() => fail("timed out", t0),
        Err(e) if e.is_connect() => fail("connection failed", t0),
        Err(_) => fail("request failed", t0),
    }
}

pub async fn check_tcp(target: &str, timeout: Duration) -> CheckResult {
    let t0 = Instant::now();
    let Some((host, port)) = split_host_port(target, None) else {
        return fail("bad target", t0);
    };
    match tokio::time::timeout(timeout, TcpStream::connect((host.as_str(), port))).await {
        Ok(Ok(_)) => CheckResult {
            ok: true,
            detail: "connected".into(),
            ms: t0.elapsed().as_millis() as u64,
            cert_days: None,
        },
        Ok(Err(_)) => fail("connection refused or unreachable", t0),
        Err(_) => fail("timed out", t0),
    }
}

pub async fn check_tls(target: &str, timeout: Duration) -> CheckResult {
    let t0 = Instant::now();
    let Some((host, port)) = split_host_port(target, Some(443)) else {
        return fail("bad target", t0);
    };
    let run = async {
        let cfg = crate::services::email::tls_client_config();
        let name = rustls_pki_types::ServerName::try_from(host.clone())
            .map_err(|_| anyhow::anyhow!("bad host name"))?;
        let tcp = TcpStream::connect((host.as_str(), port))
            .await
            .context("connect")?;
        let tls = tokio_rustls::TlsConnector::from(Arc::new(cfg))
            .connect(name, tcp)
            .await
            .context("TLS handshake")?;
        let cert = tls
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|c| c.first())
            .context("no certificate")?;
        let not_after = cert_not_after(cert.as_ref()).context("unreadable certificate")?;
        Ok::<i64, anyhow::Error>(days_until(not_after, chrono::Utc::now().timestamp()))
    };
    match tokio::time::timeout(timeout, run).await {
        Ok(Ok(days)) => CheckResult {
            ok: days >= 0,
            detail: format!("certificate valid for {days} more days"),
            ms: t0.elapsed().as_millis() as u64,
            cert_days: Some(days),
        },
        Ok(Err(e)) => fail(format!("{e:#}"), t0),
        Err(_) => fail("timed out", t0),
    }
}

pub async fn check_ping(target: &str, timeout: Duration) -> CheckResult {
    let t0 = Instant::now();
    let host = if target == "gateway" {
        match crate::services::netsetup::default_gateway().await {
            Some(g) => g,
            None => return fail("no default gateway", t0),
        }
    } else {
        target.to_owned()
    };
    if !valid_host(&host) {
        return fail("bad target", t0);
    }
    let secs = timeout.as_secs().clamp(1, 30).to_string();
    let run = tokio::process::Command::new("ping")
        .args(["-c", "1", "-W", &secs, "--", &host])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match tokio::time::timeout(timeout + Duration::from_secs(2), run).await {
        Ok(Ok(s)) if s.success() => CheckResult {
            ok: true,
            detail: format!("reply from {host}"),
            ms: t0.elapsed().as_millis() as u64,
            cert_days: None,
        },
        Ok(Ok(_)) => fail(format!("no reply from {host}"), t0),
        Ok(Err(_)) => fail("ping is not available on this machine", t0),
        Err(_) => fail("timed out", t0),
    }
}

pub async fn run_check(s: &ServerCfg, timeout: Duration) -> CheckResult {
    match s.kind.as_str() {
        "http" => check_http(s.target.trim(), timeout).await,
        "tcp" => check_tcp(&s.target, timeout).await,
        "tls" => check_tls(&s.target, timeout).await,
        "ping" => check_ping(s.target.trim(), timeout).await,
        _ => fail("unknown kind", Instant::now()),
    }
}

// --------------------------------------------------------------- service

#[derive(Default)]
struct Entry {
    tracker: Tracker,
    last: Option<CheckResult>,
    last_time: String,
    cert_warned: bool,
}

pub struct Watchdog {
    bus: Bus,
    state_file: std::path::PathBuf,
    cfg: Mutex<WatchdogConfig>,
    entries: Mutex<HashMap<String, Entry>>,
    now_check: tokio::sync::Notify,
}

static DOG: OnceLock<Arc<Watchdog>> = OnceLock::new();

pub fn instance() -> Option<Arc<Watchdog>> {
    DOG.get().cloned()
}

#[derive(Serialize, Deserialize)]
struct Saved {
    servers: Vec<ServerCfg>,
    interval_secs: Option<u64>,
    failures_to_down: Option<u32>,
}

impl Watchdog {
    pub fn new(bus: Bus, data_dir: &std::path::Path, mut cfg: WatchdogConfig) -> Self {
        let state_file = data_dir.join("state").join("watchdog.json");
        if let Some(saved) = std::fs::read_to_string(&state_file)
            .ok()
            .and_then(|s| serde_json::from_str::<Saved>(&s).ok())
        {
            cfg.servers = saved.servers;
            cfg.interval_secs = saved.interval_secs.unwrap_or(cfg.interval_secs);
            cfg.failures_to_down = saved.failures_to_down.unwrap_or(cfg.failures_to_down);
        }
        cfg.servers.retain(|s| match validate_server(s) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("watchdog: ignoring server '{}': {e}", s.name);
                false
            }
        });
        cfg.servers.truncate(MAX_SERVERS);
        cfg.interval_secs = cfg.interval_secs.max(MIN_INTERVAL_S);
        Self {
            bus,
            state_file,
            cfg: Mutex::new(cfg),
            entries: Mutex::new(HashMap::new()),
            now_check: tokio::sync::Notify::new(),
        }
    }

    pub fn check_now(&self) {
        self.now_check.notify_one();
    }

    /// Replace the server list (from the web panel). Everything is validated first; nothing changes on error.
    pub fn set_servers(
        &self,
        servers: Vec<ServerCfg>,
        interval: Option<u64>,
        failures: Option<u32>,
    ) -> Result<(), String> {
        if servers.len() > MAX_SERVERS {
            return Err(format!("At most {MAX_SERVERS} servers"));
        }
        for s in &servers {
            validate_server(s)?;
        }
        let mut names: Vec<&str> = servers.iter().map(|s| s.name.trim()).collect();
        names.sort_unstable();
        if names.windows(2).any(|w| w[0] == w[1]) {
            return Err("Server names must be different".into());
        }
        let mut cfg = self.cfg.lock().unwrap();
        cfg.servers = servers
            .into_iter()
            .map(|mut s| {
                s.name = s.name.trim().into();
                s.target = s.target.trim().into();
                s
            })
            .collect();
        if let Some(i) = interval {
            cfg.interval_secs = i.clamp(MIN_INTERVAL_S, 86_400);
        }
        if let Some(f) = failures {
            cfg.failures_to_down = f.clamp(1, 10);
        }
        let saved = Saved {
            servers: cfg.servers.clone(),
            interval_secs: Some(cfg.interval_secs),
            failures_to_down: Some(cfg.failures_to_down),
        };
        drop(cfg);
        if let Some(dir) = self.state_file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(&saved) {
            let _ = std::fs::write(&self.state_file, text);
        }
        self.check_now();
        Ok(())
    }

    /// Record one check and announce a change. `now` is unix seconds.
    pub fn apply(&self, name: &str, result: CheckResult, now: u64) -> Transition {
        let need = self.cfg.lock().unwrap().failures_to_down;
        let (transition, warn_cert, down_since) = {
            let mut entries = self.entries.lock().unwrap();
            let e = entries.entry(name.to_owned()).or_default();
            let t = e.tracker.observe(result.ok, now, need);
            let warn = result
                .cert_days
                .is_some_and(|d| cert_warning(d, &mut e.cert_warned));
            e.last_time = chrono::Local::now().format("%H:%M:%S").to_string();
            let days = result.cert_days;
            e.last = Some(result);
            (t, warn.then_some(days).flatten(), e.tracker.down_since())
        };
        match transition {
            Transition::WentDown => {
                let since = down_since
                    .map(|s| format!(" since {}", fmt_clock(s)))
                    .unwrap_or_default();
                self.announce(
                    &format!("{name} is DOWN"),
                    &format!("{name} is not answering{since}."),
                    ntfy::PRIORITY_HIGH,
                    &["x"],
                );
            }
            Transition::Recovered { downtime_s } => {
                self.announce(
                    &format!("{name} is back up"),
                    &format!(
                        "{name} is answering again after {} of downtime.",
                        fmt_downtime(downtime_s)
                    ),
                    ntfy::PRIORITY_DEFAULT,
                    &["white_check_mark"],
                );
            }
            Transition::None => {}
        }
        if let Some(days) = warn_cert {
            let text = if days < 0 {
                format!("The certificate of {name} has expired.")
            } else {
                format!("The certificate of {name} expires in {days} days.")
            };
            self.announce(
                &format!("{name}: certificate"),
                &text,
                ntfy::PRIORITY_HIGH,
                &["warning"],
            );
        }
        transition
    }

    fn announce(&self, title: &str, text: &str, priority: u8, tags: &[&str]) {
        tracing::info!("watchdog: {title}: {text}");
        ntfy::send_bg(title, text, priority, tags);
        matrix::send_owner(&format!("{title}: {text}"));
        self.bus.emit(Event::Notification {
            kind: "watchdog".into(),
            title: title.to_owned(),
            text: text.to_owned(),
        });
        self.bus.emit(Event::Toast(format!("{title}")));
    }

    pub fn snapshot(&self) -> Value {
        let cfg = self.cfg.lock().unwrap().clone();
        let entries = self.entries.lock().unwrap();
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let servers: Vec<Value> = cfg
            .servers
            .iter()
            .map(|s| {
                let e = entries.get(&s.name);
                let state = match e {
                    _ if !s.enabled => "disabled",
                    None => "unknown",
                    Some(e) if !e.tracker.is_up() => "down",
                    Some(e) if e.tracker.failing() => "degraded",
                    Some(_) => "up",
                };
                json!({
                    "name": s.name, "kind": s.kind, "target": s.target, "enabled": s.enabled,
                    "state": state,
                    "detail": e.and_then(|e| e.last.as_ref()).map(|r| r.detail.clone()),
                    "ms": e.and_then(|e| e.last.as_ref()).map(|r| r.ms),
                    "cert_days": e.and_then(|e| e.last.as_ref()).and_then(|r| r.cert_days),
                    "checked": e.map(|e| e.last_time.clone()),
                    "down_for": e.and_then(|e| e.tracker.down_since()).map(|s| fmt_downtime(now.saturating_sub(s))),
                })
            })
            .collect();
        json!({ "enabled": cfg.enabled, "interval_secs": cfg.interval_secs, "failures_to_down": cfg.failures_to_down, "servers": servers })
    }

    async fn run_round(self: &Arc<Self>) {
        let (servers, timeout) = {
            let c = self.cfg.lock().unwrap();
            (
                c.servers
                    .iter()
                    .filter(|s| s.enabled)
                    .cloned()
                    .collect::<Vec<_>>(),
                Duration::from_secs(c.timeout_secs.clamp(1, 60)),
            )
        };
        let checks = servers
            .iter()
            .map(|s| async move { (s.name.clone(), run_check(s, timeout).await) });
        let results = futures_util::future::join_all(checks).await;
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        for (name, result) in results {
            self.apply(&name, result, now);
        }
    }
}

fn fmt_clock(unix: u64) -> String {
    chrono::DateTime::from_timestamp(unix as i64, 0)
        .map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let cfg: WatchdogConfig = st.config.section("watchdog");
    let enabled = cfg.enabled;
    let dog = Arc::new(Watchdog::new(st.bus.clone(), &st.data_dir, cfg));
    let _ = DOG.set(dog.clone());
    if !enabled {
        tracing::info!("watchdog: disabled ([watchdog] enabled = false)");
        return;
    }
    let n = dog
        .cfg
        .lock()
        .unwrap()
        .servers
        .iter()
        .filter(|s| s.enabled)
        .count();
    if n == 0 {
        // Not an error: servers added later in the web panel are picked up by the next round.
        tracing::info!(
            "watchdog: no enabled servers yet (add some in the web panel or [[watchdog.servers]])"
        );
    } else {
        tracing::info!("watchdog: watching {n} servers");
    }
    rt.spawn(async move {
        // Let the network come up before the first round.
        tokio::time::sleep(Duration::from_secs(5)).await;
        loop {
            dog.run_round().await;
            // On battery the rounds are 5–10 minutes apart; in a carry mode (a desk-only job) there are none.
            let every = crate::services::power_save::poll_delay(Duration::from_secs(
                dog.cfg.lock().unwrap().interval_secs,
            ));
            tokio::select! {
                _ = crate::services::power_save::desk_sleep(every) => {}
                _ = dog.now_check.notified() => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    const CERT_UTC: &str = "MIIBVjCB/KADAgECAhQfFDekhLM3jBA/972toPa4UaG6WjAKBggqhkjOPQQDAjARMQ8wDQYDVQQDDAZhLnRlc3QwHhcNMjYxMjA5MDgxMDU1WhcNMzYxMjA2MDgxMDU1WjARMQ8wDQYDVQQDDAZhLnRlc3QwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAASnF9N2pGLAr8M1M1sf5zbLo7Qr5QBB4KOmeqDLTxu1jfT611JG1jWSypVijd+wKkRJn8IsGD3C2ga4IrZyn8SWozIwMDAdBgNVHQ4EFgQU0Dr2ScidvOIQUsEGncW5IwQCbYcwDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNJADBGAiEA9dA/pxBJUvGZoGPInWi/d9G+7XyPSWIiXrZ1xn/9+ksCIQCujS2chR4/Axw4t3e1H2737blVbUFVwSo0RiO3BOhqVg==";
    const CERT_GENERALIZED: &str = "MIIBVzCB/qADAgECAhRBzBs2fjuZFLHcZIbBAuWcbhmpmzAKBggqhkjOPQQDAjARMQ8wDQYDVQQDDAZiLnRlc3QwIBcNMjYxMjA5MDgxMDU1WhgPMjA1OTEwMTcwODEwNTVaMBExDzANBgNVBAMMBmIudGVzdDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABAwdxSZ8Z5Jfs5ouLRUvMAwkEDTkQMkuB+R9LuGaD+zztqehyWsHzxIXeErRNIyzDJXxHaO1V+DRaw/gGHbxJxGjMjAwMB0GA1UdDgQWBBS6NozEhZEqHKo6t3UaUMoWKY5f4zAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49BAMCA0gAMEUCIB03M/gYXJFyAva65Br573Nprd1HQn8LkiMFAWZOFfbnAiEAvamHfvUkh+iPwgiChxEgaEXYEMBNeE2TNhK01Ya7Eaw=";

    fn der(b64: &str) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap()
    }

    #[test]
    fn down_needs_consecutive_failures_and_recovery_reports_downtime() {
        let mut t = Tracker::default();
        assert_eq!(t.observe(false, 100, 2), Transition::None);
        assert!(t.is_up() && t.failing());
        assert_eq!(
            t.observe(true, 160, 2),
            Transition::None,
            "one blip is forgotten"
        );
        assert!(!t.failing());
        assert_eq!(t.observe(false, 200, 2), Transition::None);
        assert_eq!(t.observe(false, 260, 2), Transition::WentDown);
        assert!(!t.is_up());
        assert_eq!(
            t.observe(false, 320, 2),
            Transition::None,
            "no repeat alert while down"
        );
        assert_eq!(t.down_since(), Some(200));
        assert_eq!(
            t.observe(true, 500, 2),
            Transition::Recovered { downtime_s: 300 }
        );
        assert!(t.is_up());
        assert_eq!(t.observe(true, 560, 2), Transition::None);
        let mut one = Tracker::default();
        assert_eq!(one.observe(false, 1, 1), Transition::WentDown);
        assert_eq!(
            Tracker::default().observe(false, 1, 0),
            Transition::WentDown,
            "0 behaves like 1"
        );
    }

    #[test]
    fn downtime_text_and_expiry_maths() {
        assert_eq!(fmt_downtime(45), "45 s");
        assert_eq!(fmt_downtime(300), "5 min");
        assert_eq!(fmt_downtime(3 * 3600 + 120), "3 h 2 min");
        assert_eq!(fmt_downtime(2 * 86_400 + 5 * 3600), "2 d 5 h");
        assert_eq!(days_until(86_400 * 10 + 5, 0), 10);
        assert_eq!(days_until(86_400 * 10 - 1, 0), 9);
        assert_eq!(days_until(0, 3600), -1, "expired an hour ago");
        let mut warned = false;
        assert!(!cert_warning(30, &mut warned));
        assert!(!cert_warning(14, &mut warned), "14 days is still fine");
        assert!(cert_warning(13, &mut warned));
        assert!(!cert_warning(12, &mut warned), "once");
        assert!(!cert_warning(60, &mut warned));
        assert!(cert_warning(5, &mut warned), "re-armed after renewal");
    }

    #[test]
    fn certificate_end_date_is_read_from_der() {
        assert_eq!(cert_not_after(&der(CERT_UTC)), Some(2_112_163_855));
        assert_eq!(cert_not_after(&der(CERT_GENERALIZED)), Some(2_833_603_855));
        assert_eq!(cert_not_after(b"garbage"), None);
        assert_eq!(cert_not_after(&[]), None);
        let mut cut = der(CERT_UTC);
        cut.truncate(100);
        assert_eq!(cert_not_after(&cut), None);
    }

    #[test]
    fn server_entries_are_validated() {
        let ok =
            |kind: &str, target: &str| validate_server(&server("x", kind, target, true)).is_ok();
        assert!(
            ok("http", "https://cloud.example.com") && ok("http", "http://10.0.0.5:8080/health")
        );
        assert!(!ok("http", "ftp://x.org") && !ok("http", "cloud.example.com") && !ok("http", ""));
        assert!(ok("tcp", "192.168.1.10:22") && ok("tcp", "[::1]:22"));
        assert!(!ok("tcp", "192.168.1.10") && !ok("tcp", "host:99999") && !ok("tcp", "-bad:22"));
        assert!(ok("tls", "cloud.example.com") && ok("tls", "cloud.example.com:8443"));
        assert!(ok("ping", "1.1.1.1") && ok("ping", "gateway") && ok("ping", "example.org"));
        assert!(
            !ok("ping", "-f")
                && !ok("ping", "1.1.1.1; reboot")
                && !ok("ping", "a b")
                && !ok("ping", "")
        );
        assert!(!ok("icmp", "1.1.1.1"));
        assert!(validate_server(&server("", "ping", "1.1.1.1", true)).is_err());
        assert!(default_servers().iter().all(|s| validate_server(s).is_ok()));
        let names: Vec<_> = default_servers().into_iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            ["Internet", "Gateway"],
            "only generic checks, no personal server by default"
        );
        assert!(default_servers()
            .iter()
            .all(|s| s.target == "1.1.1.1" || s.target == "gateway"));
    }

    fn dog(name: &str) -> (Watchdog, Bus, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("homepot-dog-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        (
            Watchdog::new(bus.clone(), &dir, WatchdogConfig::default()),
            bus,
            dir,
        )
    }

    fn res(ok: bool) -> CheckResult {
        CheckResult {
            ok,
            detail: "x".into(),
            ms: 1,
            cert_days: None,
        }
    }

    #[test]
    fn down_and_recovery_are_announced_once_each() {
        let (d, bus, dir) = dog("announce");
        let mut rx = bus.subscribe();
        assert_eq!(d.apply("Mail", res(false), 1000), Transition::None);
        assert!(rx.try_recv().is_err(), "first failure is silent");
        assert_eq!(d.apply("Mail", res(false), 1060), Transition::WentDown);
        match rx.try_recv().unwrap() {
            Event::Notification { kind, title, .. } => assert_eq!(
                (kind.as_str(), title.as_str()),
                ("watchdog", "Mail is DOWN")
            ),
            e => panic!("{e:?}"),
        }
        assert!(matches!(rx.try_recv().unwrap(), Event::Toast(_)));
        assert_eq!(d.apply("Mail", res(false), 1120), Transition::None);
        assert!(rx.try_recv().is_err());
        assert_eq!(
            d.apply("Mail", res(true), 1300),
            Transition::Recovered { downtime_s: 300 }
        );
        match rx.try_recv().unwrap() {
            Event::Notification { text, .. } => assert!(text.contains("5 min"), "{text}"),
            e => panic!("{e:?}"),
        }
        assert_eq!(
            d.snapshot()["servers"].as_array().unwrap().len(),
            default_servers().len()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn certificate_warning_is_announced_once() {
        let (d, bus, dir) = dog("cert");
        let mut rx = bus.subscribe();
        let r = |days| CheckResult {
            ok: true,
            detail: String::new(),
            ms: 1,
            cert_days: Some(days),
        };
        d.apply("TLS", r(40), 1);
        assert!(rx.try_recv().is_err());
        d.apply("TLS", r(10), 2);
        assert!(
            matches!(rx.try_recv().unwrap(), Event::Notification { text, .. } if text.contains("expires in 10 days"))
        );
        let _ = rx.try_recv();
        d.apply("TLS", r(9), 3);
        assert!(rx.try_recv().is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edits_are_checked_saved_and_reloaded() {
        let (d, _, dir) = dog("edit");
        assert!(d
            .set_servers(vec![server("a", "ping", "-f", true)], None, None)
            .is_err());
        assert!(
            d.set_servers(
                vec![
                    server("a", "ping", "127.0.0.1", true),
                    server("a", "tcp", "127.0.0.1:1", true)
                ],
                None,
                None
            )
            .is_err(),
            "same name twice"
        );
        d.set_servers(
            vec![server(" local ", "tcp", "127.0.0.1:22", true)],
            Some(5),
            Some(3),
        )
        .unwrap();
        let again = Watchdog::new(Bus::new(), &dir, WatchdogConfig::default());
        let c = again.cfg.lock().unwrap().clone();
        assert_eq!(
            c.servers,
            vec![server("local", "tcp", "127.0.0.1:22", true)]
        );
        assert_eq!((c.interval_secs, c.failures_to_down), (MIN_INTERVAL_S, 3));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn tcp_and_http_checks_against_local_servers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let mut b = [0u8; 1024];
                let n = s.read(&mut b).await.unwrap_or(0);
                let code = if String::from_utf8_lossy(&b[..n]).contains("GET /boom") {
                    "503 Service Unavailable"
                } else {
                    "404 Not Found"
                };
                let _ = s
                    .write_all(
                        format!(
                            "HTTP/1.1 {code}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                        .as_bytes(),
                    )
                    .await;
            }
        });
        let t = Duration::from_secs(3);
        assert!(check_tcp(&format!("127.0.0.1:{port}"), t).await.ok);
        assert!(!check_tcp("127.0.0.1:1", t).await.ok);
        let r = check_http(&format!("http://127.0.0.1:{port}/missing"), t).await;
        assert!(r.ok, "404 is below 500: {}", r.detail);
        let r = check_http(&format!("http://127.0.0.1:{port}/boom"), t).await;
        assert!(!r.ok && r.detail == "HTTP 503");
        assert!(!check_http("http://127.0.0.1:1/", t).await.ok);
    }
}
