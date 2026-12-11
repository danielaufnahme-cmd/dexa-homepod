//! The watchdog service: state of every server, saved edits, announcements and the check loop.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bus::{Bus, Event};
use crate::services::{matrix, ntfy, ServiceState};

use super::*;

#[derive(Default)]
struct Entry {
    tracker: Tracker,
    last: Option<CheckResult>,
    last_time: String,
    cert_warned: bool,
}

/// The watchdog: one tracker per server and the saved server list.
pub struct Watchdog {
    bus: Bus,
    state_file: std::path::PathBuf,
    pub(super) cfg: Mutex<WatchdogConfig>,
    entries: Mutex<HashMap<String, Entry>>,
    now_check: tokio::sync::Notify,
}

static DOG: OnceLock<Arc<Watchdog>> = OnceLock::new();

/// The running watchdog, once `spawn` has started it.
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
    /// Build a watchdog on `data_dir`; saved edits replace the config's servers.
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

    /// Ask for a check round right away.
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
        self.bus.emit(Event::Toast(title.to_string()));
    }

    /// The state of every server as JSON for the panel.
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

/// Start the periodic check loop (idles without servers).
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
