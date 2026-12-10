//! Push notifications to the owner's phone through an ntfy server.
//!
//! Config: `[ntfy] server = "https://ntfy.example.org"`, `topic = "dexa-homepod"`; the access token
//! (optional, for a protected topic) is the secret `NTFY_TOKEN`. Not configured = one info line and
//! nothing else. Messages go out as JSON to the server root (UTF-8 safe), over HTTPS only (plain
//! HTTP is accepted for a loopback server, which is how the tests run).
//!
//! Sent for: urgent alerts (power outage, power bank cut-off), watchdog down / up (called from
//! `watchdog.rs`), price drops (sent by `pricewatch.rs` through `daily::alert_owner`), battery below 15 %
//! once per discharge, urgent reminders, and "find my phone" (maximum priority, voice tool + web button).
//! Equal messages are not repeated within a few minutes, and at most 60 go out per hour.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::bus::{Event, PowerInfo, Ringing};
use crate::services::ServiceState;

pub const PRIORITY_LOW: u8 = 2;
pub const PRIORITY_DEFAULT: u8 = 3;
pub const PRIORITY_HIGH: u8 = 4;
pub const PRIORITY_MAX: u8 = 5;

const DUPLICATE_WINDOW_S: u64 = 300;
const MAX_PER_HOUR: usize = 60;
const BATTERY_LOW_PERCENT: f32 = 15.0;
/// The battery warning is armed again once the charge is back above this (or the charger is on).
const BATTERY_REARM_PERCENT: f32 = 25.0;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct NtfyConfig {
    pub server: String,
    pub topic: String,
}

/// What goes over the wire: a POST of `body` as JSON to `url`, with an optional bearer token.
#[derive(Debug, Clone, PartialEq)]
pub struct NtfyRequest {
    pub url: String,
    pub body: Value,
    pub bearer: Option<String>,
}

fn is_loopback_http(server: &str) -> bool {
    ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|p| {
            server.strip_prefix(p).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with(':') || rest.starts_with('/')
            })
        })
}

fn valid_topic(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 64
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// The request for one message. Pure: nothing is sent.
pub fn build_request(
    cfg: &NtfyConfig,
    token: Option<&str>,
    title: &str,
    message: &str,
    priority: u8,
    tags: &[&str],
) -> Result<NtfyRequest, String> {
    let server = cfg.server.trim().trim_end_matches('/');
    if server.is_empty() || cfg.topic.trim().is_empty() {
        return Err("ntfy is not configured ([ntfy] server and topic)".into());
    }
    if !server.starts_with("https://") && !is_loopback_http(server) {
        return Err("ntfy server must be an https:// address".into());
    }
    let topic = cfg.topic.trim();
    if !valid_topic(topic) {
        return Err("ntfy topic may only contain letters, digits, - and _".into());
    }
    let clip = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    let message = clip(message.trim(), 4000);
    if message.is_empty() {
        return Err("empty ntfy message".into());
    }
    Ok(NtfyRequest {
        url: server.to_owned(),
        body: json!({
            "topic": topic,
            "title": clip(title.trim(), 200),
            "message": message,
            "priority": priority.clamp(1, 5),
            "tags": tags,
        }),
        bearer: token
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned),
    })
}

/// Duplicate and flood guard. `now` is in seconds, so tests need no clock.
#[derive(Debug, Default)]
pub struct Dedupe {
    seen: HashMap<String, u64>,
    sent: Vec<u64>,
}

impl Dedupe {
    /// True when a message with this key may go out now (and it is recorded as sent).
    pub fn allow(&mut self, key: &str, window_s: u64, now: u64) -> bool {
        self.seen.retain(|_, t| now.saturating_sub(*t) < 3600);
        self.sent.retain(|t| now.saturating_sub(*t) < 3600);
        if self
            .seen
            .get(key)
            .is_some_and(|t| now.saturating_sub(*t) < window_s)
            || self.sent.len() >= MAX_PER_HOUR
        {
            return false;
        }
        self.seen.insert(key.to_owned(), now);
        self.sent.push(now);
        true
    }
}

/// "Battery below 15 %" once per discharge.
#[derive(Debug, Default)]
pub struct BatteryWatch {
    warned: bool,
}

impl BatteryWatch {
    /// True exactly once when the charge first drops below 15 % while not charging.
    pub fn observe(&mut self, info: &PowerInfo) -> bool {
        if !info.available {
            return false;
        }
        if info.charging || info.percent >= BATTERY_REARM_PERCENT {
            self.warned = false;
            return false;
        }
        if info.percent < BATTERY_LOW_PERCENT && !self.warned {
            self.warned = true;
            return true;
        }
        false
    }
}

/// A reminder the owner marked as important gets a push as well.
pub fn is_urgent_reminder(text: &str) -> bool {
    let t = text.to_lowercase();
    [
        "urgent",
        "important",
        "dringend",
        "wichtig",
        "urgente",
        "důležit",
        "dulezit",
        "naléhav",
    ]
    .iter()
    .any(|w| t.contains(w))
}

pub struct Ntfy {
    cfg: NtfyConfig,
    token: Option<String>,
    http: reqwest::Client,
    dedupe: Mutex<Dedupe>,
    rt: tokio::runtime::Handle,
}

static NTFY: OnceLock<Arc<Ntfy>> = OnceLock::new();

fn unix_now() -> u64 {
    chrono::Utc::now().timestamp().max(0) as u64
}

impl Ntfy {
    fn new(cfg: NtfyConfig, token: Option<String>, rt: tokio::runtime::Handle) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            cfg,
            token,
            http,
            dedupe: Mutex::new(Dedupe::default()),
            rt,
        }
    }

    fn configured(&self) -> bool {
        build_request(&self.cfg, None, "t", "m", 3, &[]).is_ok()
    }

    async fn publish(
        &self,
        key: &str,
        window_s: u64,
        title: &str,
        body: &str,
        priority: u8,
        tags: &[&str],
    ) -> Result<bool> {
        let req = build_request(
            &self.cfg,
            self.token.as_deref(),
            title,
            body,
            priority,
            tags,
        )
        .map_err(anyhow::Error::msg)?;
        if !self.dedupe.lock().unwrap().allow(key, window_s, unix_now()) {
            tracing::debug!("ntfy: duplicate or rate-limited, not sent");
            return Ok(false);
        }
        let mut r = self.http.post(&req.url).json(&req.body);
        if let Some(t) = &req.bearer {
            r = r.bearer_auth(t);
        }
        let resp = r.send().await.context("ntfy request")?;
        anyhow::ensure!(
            resp.status().is_success(),
            "ntfy answered HTTP {}",
            resp.status()
        );
        Ok(true)
    }
}

fn instance() -> Option<Arc<Ntfy>> {
    NTFY.get().filter(|n| n.configured()).cloned()
}

/// Is ntfy set up (for the web panel)?
pub fn is_configured() -> bool {
    instance().is_some()
}

/// Send a push now. `Ok(false)` = skipped as a duplicate / over the hourly cap.
pub async fn send(title: &str, body: &str, priority: u8, tags: &[&str]) -> Result<bool> {
    let n = instance().context("ntfy is not configured ([ntfy] server and topic)")?;
    let key = format!("{title}|{body}");
    n.publish(&key, DUPLICATE_WINDOW_S, title, body, priority, tags)
        .await
}

/// Fire and forget version for code that is not async. Does nothing when ntfy is not configured.
pub fn send_bg(title: &str, body: &str, priority: u8, tags: &[&str]) {
    let Some(n) = instance() else { return };
    let (title, body) = (title.to_owned(), body.to_owned());
    let tags: Vec<String> = tags.iter().map(|t| (*t).to_owned()).collect();
    let n2 = n.clone();
    n.rt.spawn(async move {
        let tag_refs: Vec<&str> = tags.iter().map(String::as_str).collect();
        let key = format!("{title}|{body}");
        if let Err(e) = n2
            .publish(&key, DUPLICATE_WINDOW_S, &title, &body, priority, &tag_refs)
            .await
        {
            tracing::warn!("ntfy: {e:#}");
        }
    });
}

/// "Find my phone": a maximum-priority push that rings through Do Not Disturb on the ntfy app.
pub async fn find_phone() -> Result<bool> {
    let n = instance().context("ntfy is not configured ([ntfy] server and topic)")?;
    // A short window only stops a double tap.
    n.publish(
        "find-phone",
        20,
        "Find my phone",
        "Dexa HomePod is looking for your phone. Ring!",
        PRIORITY_MAX,
        &["loudspeaker", "iphone"],
    )
    .await
}

pub fn status_json() -> Value {
    json!({ "configured": is_configured() })
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let cfg: NtfyConfig = st.config.section("ntfy");
    let n = Arc::new(Ntfy::new(cfg, st.config.secret("NTFY_TOKEN"), rt.clone()));
    if !n.configured() {
        tracing::info!("ntfy: disabled ([ntfy] server and topic not set)");
        return;
    }
    tracing::info!("ntfy: push notifications enabled");
    let _ = NTFY.set(n);
    let mut rx = st.bus.subscribe();
    rt.spawn(async move {
        let mut battery = BatteryWatch::default();
        loop {
            match rx.recv().await {
                Ok(Event::UrgentAlert { title, body }) => {
                    send_bg(&title, &body, PRIORITY_MAX, &["rotating_light"])
                }
                Ok(Event::Power(info)) => {
                    if battery.observe(&info) {
                        send_bg(
                            "Battery low",
                            &format!(
                                "Dexa HomePod battery is at {:.0}%. Plug in soon.",
                                info.percent
                            ),
                            PRIORITY_HIGH,
                            &["battery"],
                        );
                    }
                }
                Ok(Event::Ringing(Some(Ringing::Reminder { text, .. })))
                    if is_urgent_reminder(&text) =>
                {
                    send_bg("Urgent reminder", &text, PRIORITY_HIGH, &["alarm_clock"]);
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(server: &str, topic: &str) -> NtfyConfig {
        NtfyConfig {
            server: server.into(),
            topic: topic.into(),
        }
    }

    #[test]
    fn request_is_built_without_sending() {
        let r = build_request(
            &cfg("https://ntfy.example.org/", "dexa-pod"),
            Some(" tk_abc "),
            "Power outage",
            "Wall power lost",
            9,
            &["warning", "zap"],
        )
        .unwrap();
        assert_eq!(r.url, "https://ntfy.example.org");
        assert_eq!(r.bearer.as_deref(), Some("tk_abc"));
        assert_eq!(
            r.body,
            json!({"topic": "dexa-pod", "title": "Power outage", "message": "Wall power lost", "priority": 5, "tags": ["warning", "zap"]})
        );
        assert_eq!(
            build_request(&cfg("https://n.org", "t"), None, "a", "b", 0, &[])
                .unwrap()
                .body["priority"],
            1
        );
        assert!(
            build_request(&cfg("https://n.org", "t"), Some(""), "a", "b", 3, &[])
                .unwrap()
                .bearer
                .is_none()
        );
    }

    #[test]
    fn bad_configuration_is_refused() {
        for (server, topic) in [
            ("", "t"),
            ("https://n.org", ""),
            ("http://n.org", "t"),
            ("ftp://n.org", "t"),
            ("https://n.org", "a/b"),
            ("https://n.org", "a b"),
            ("http://127.0.0.1.evil.org", "t"),
        ] {
            assert!(
                build_request(&cfg(server, topic), None, "a", "b", 3, &[]).is_err(),
                "{server} {topic}"
            );
        }
        assert!(build_request(&cfg("http://127.0.0.1:9", "t"), None, "a", "b", 3, &[]).is_ok());
        assert!(
            build_request(&cfg("http://localhost:9", "t"), None, "a", "   ", 3, &[]).is_err(),
            "empty message"
        );
    }

    #[test]
    fn long_text_is_cut() {
        let r = build_request(
            &cfg("https://n.org", "t"),
            None,
            &"T".repeat(500),
            &"m".repeat(9000),
            3,
            &[],
        )
        .unwrap();
        assert_eq!(r.body["title"].as_str().unwrap().len(), 200);
        assert_eq!(r.body["message"].as_str().unwrap().len(), 4000);
    }

    #[test]
    fn duplicates_wait_and_the_hour_is_capped() {
        let mut d = Dedupe::default();
        assert!(d.allow("a", 300, 1000));
        assert!(!d.allow("a", 300, 1100));
        assert!(d.allow("b", 300, 1100));
        assert!(d.allow("a", 300, 1301), "window over");
        let mut d = Dedupe::default();
        for i in 0..MAX_PER_HOUR {
            assert!(d.allow(&format!("k{i}"), 10, 5000 + i as u64));
        }
        assert!(!d.allow("one-more", 10, 5100), "hourly cap");
        assert!(d.allow("one-more", 10, 5000 + 3601), "cap is per hour");
    }

    #[test]
    fn battery_warns_once_per_discharge() {
        let info = |percent: f32, charging: bool| PowerInfo {
            available: true,
            percent,
            charging,
            ..PowerInfo::default()
        };
        let mut w = BatteryWatch::default();
        assert!(!w.observe(&info(40.0, false)));
        assert!(!w.observe(&info(15.0, false)), "15 is not below 15");
        assert!(w.observe(&info(14.0, false)));
        assert!(!w.observe(&info(13.0, false)), "only once");
        assert!(!w.observe(&info(20.0, false)), "not re-armed yet");
        assert!(!w.observe(&info(12.0, false)));
        w.observe(&info(30.0, false));
        assert!(w.observe(&info(10.0, false)), "re-armed after recovering");
        w.observe(&info(10.0, true));
        assert!(w.observe(&info(9.0, false)), "charging re-arms");
        assert!(
            !BatteryWatch::default().observe(&PowerInfo::default()),
            "no sensor, no warning"
        );
    }

    #[test]
    fn urgent_reminders_are_recognised() {
        assert!(is_urgent_reminder("URGENT: call the bank"));
        assert!(is_urgent_reminder("das ist wichtig"));
        assert!(!is_urgent_reminder("water the plants"));
    }

    #[tokio::test]
    async fn publishes_json_with_bearer_to_a_local_server_and_skips_duplicates() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let got = Arc::new(Mutex::new(Vec::<String>::new()));
        let got2 = got.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = s.read(&mut buf).await.unwrap_or(0);
                got2.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                    )
                    .await;
            }
        });
        let n = Ntfy::new(
            cfg(&format!("http://127.0.0.1:{port}"), "dexa"),
            Some("tk_secret".into()),
            tokio::runtime::Handle::current(),
        );
        assert!(n
            .publish("k", 300, "Hello", "World", 4, &["tag"])
            .await
            .unwrap());
        assert!(
            !n.publish("k", 300, "Hello", "World", 4, &["tag"])
                .await
                .unwrap(),
            "duplicate"
        );
        let reqs = got.lock().unwrap().clone();
        assert_eq!(reqs.len(), 1);
        assert!(reqs[0].starts_with("POST / HTTP/1.1"));
        assert!(reqs[0]
            .to_lowercase()
            .contains("authorization: bearer tk_secret"));
        assert!(reqs[0].contains("\"topic\":\"dexa\""));
    }
}
