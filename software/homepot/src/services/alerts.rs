//! Away Mode acoustic & visual security (#20).
//!
//! While Away Mode is on, a sustained smoke-alarm beep, knocking, breaking glass or a loud noise
//! heard by the Sound Guard raises an alert: a camera frame is saved, the alert is written to the
//! log shown in the Web Control Panel, and both go to Telegram.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::bus::Event;
use crate::services::vision::is_safe_file_name;
use crate::services::{telegram, ServiceState};

const MAX_LOG: usize = 200;
/// The same kind of sound is not reported again within this time.
const REPEAT_GUARD: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlertEntry {
    /// "2026-12-08 14:03:11"
    pub time: String,
    pub kind: String,
    pub label: String,
    pub confidence: f32,
    /// Camera frame in `<data_dir>/alerts/`, or "" when the camera gave none.
    pub photo: String,
    pub telegram: bool,
}

/// Sounds that mean something while nobody is home.
pub fn away_label(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "smoke_alarm" => "Smoke alarm beeping",
        "glass_break" => "Glass breaking",
        "knocking" => "Knocking",
        "loud_noise" => "Loud noise",
        "person_detected" => "Person detected by the radar",
        _ => return None,
    })
}

pub struct AlertLog {
    path: PathBuf,
    dir: PathBuf,
    inner: Mutex<Vec<AlertEntry>>,
    last: Mutex<Vec<(String, Instant)>>,
}

impl AlertLog {
    pub fn new_in(data_dir: &Path) -> Self {
        let path = data_dir.join("state").join("alerts.json");
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            dir: data_dir.join("alerts"),
            inner: Mutex::new(entries),
            last: Mutex::new(Vec::new()),
        }
    }

    /// Newest first.
    pub fn list(&self) -> Vec<AlertEntry> {
        self.inner.lock().unwrap().iter().rev().cloned().collect()
    }

    pub fn photo_path(&self, file: &str) -> Option<PathBuf> {
        if !is_safe_file_name(file) {
            return None;
        }
        let path = self.dir.join(file);
        path.is_file().then_some(path)
    }

    fn persist(&self, entries: &[AlertEntry]) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(entries) {
            let _ = std::fs::write(&self.path, text);
        }
    }

    pub fn push(&self, entry: AlertEntry) {
        let mut all = self.inner.lock().unwrap();
        all.push(entry);
        // Old entries leave the log; their pictures stay on disk.
        let extra = all.len().saturating_sub(MAX_LOG);
        all.drain(..extra);
        self.persist(&all);
    }

    pub fn clear(&self) {
        let mut all = self.inner.lock().unwrap();
        all.clear();
        self.persist(&all);
    }

    /// False when this kind was reported a moment ago.
    fn claim(&self, kind: &str, now: Instant) -> bool {
        let mut last = self.last.lock().unwrap();
        last.retain(|(_, t)| now.duration_since(*t) < REPEAT_GUARD);
        if last.iter().any(|(k, _)| k == kind) {
            return false;
        }
        last.push((kind.to_owned(), now));
        true
    }

    fn save_photo(&self, stamp: &str, kind: &str, jpeg: &[u8]) -> Option<String> {
        std::fs::create_dir_all(&self.dir).ok()?;
        let file = format!("alert-{stamp}-{kind}.jpg");
        std::fs::write(self.dir.join(&file), jpeg).ok()?;
        Some(file)
    }
}

/// Handle one Sound Guard detection. Does nothing unless Away Mode is on.
pub async fn on_sound(st: &Arc<ServiceState>, kind: &str, confidence: f32) {
    let Some(label) = away_label(kind) else {
        return;
    };
    if !st.vision.snapshot().away_mode || !st.alerts.claim(kind, Instant::now()) {
        return;
    }
    let now = chrono::Local::now();
    let jpeg = match st.vision.capture_hires().await {
        Some(path) => tokio::fs::read(path).await.ok(),
        None => None,
    };
    let photo = jpeg
        .as_deref()
        .and_then(|j| {
            st.alerts
                .save_photo(&now.format("%Y%m%d-%H%M%S").to_string(), kind, j)
        })
        .unwrap_or_default();

    let caption = format!(
        "Dexa HomePod Away Mode: {label} at {} ({:.0}% sure).",
        now.format("%H:%M"),
        confidence * 100.0
    );
    let sent = match &jpeg {
        Some(j) => telegram::send_photo_to_allowed(&st.config, &caption, j).await,
        None => {
            telegram::send_to_allowed(&st.config, &format!("{caption} No camera picture.")).await
        }
    };
    if let Err(e) = &sent {
        tracing::warn!("away alert: Telegram failed: {e:#}");
    }
    st.alerts.push(AlertEntry {
        time: now.format("%Y-%m-%d %H:%M:%S").to_string(),
        kind: kind.to_owned(),
        label: label.to_owned(),
        confidence,
        photo,
        telegram: sent.is_ok(),
    });
    // The phone and Matrix hear about it too.
    crate::services::ntfy::send_bg(
        "Away alert",
        &format!("{label} at {}.", now.format("%H:%M")),
        crate::services::ntfy::PRIORITY_MAX,
        &["rotating_light"],
    );
    crate::services::matrix::send_owner(&format!(
        "Away alert: {label} at {} ({:.0}% sure).",
        now.format("%H:%M"),
        confidence * 100.0
    ));
    st.bus.emit(Event::Notification {
        kind: "alert".into(),
        title: "Away alert".into(),
        text: label.to_owned(),
    });
    st.bus.emit(Event::WakeScreen);
    st.bus.emit(Event::Toast(format!("Away alert: {label}")));
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut rx = st.bus.subscribe();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Event::SoundAlert { kind, confidence }) => {
                    let st = st.clone();
                    tokio::spawn(async move { on_sound(&st, &kind, confidence).await });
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

    #[test]
    fn log_keeps_the_newest_entries_and_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("homepot-alerts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = AlertLog::new_in(&dir);
        for i in 0..(MAX_LOG + 5) {
            log.push(AlertEntry {
                time: format!("t{i}"),
                kind: "knocking".into(),
                label: "Knocking".into(),
                confidence: 0.8,
                photo: String::new(),
                telegram: false,
            });
        }
        let again = AlertLog::new_in(&dir);
        let list = again.list();
        assert_eq!(list.len(), MAX_LOG);
        assert_eq!(list[0].time, format!("t{}", MAX_LOG + 4));

        let file = again
            .save_photo("20261208-140311", "knocking", &[0xFF, 0xD8])
            .unwrap();
        assert!(again.photo_path(&file).is_some());
        assert!(again.photo_path("../state/alerts.json").is_none());
        again.clear();
        assert!(AlertLog::new_in(&dir).list().is_empty());
        assert!(
            again.photo_path(&file).is_some(),
            "clearing the log keeps the pictures"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_security_sounds_count_and_repeats_are_held_back() {
        assert_eq!(away_label("knocking"), Some("Knocking"));
        assert_eq!(away_label("dog_bark"), None);
        let log = AlertLog::new_in(&std::env::temp_dir().join("homepot-alerts-claim"));
        let t = Instant::now();
        assert!(log.claim("knocking", t));
        assert!(!log.claim("knocking", t + Duration::from_secs(30)));
        assert!(log.claim("glass_break", t + Duration::from_secs(30)));
        assert!(log.claim("knocking", t + Duration::from_secs(61)));
    }
}
