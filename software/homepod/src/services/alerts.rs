//! Away Mode acoustic & visual security (#20).
//!
//! While Away Mode is on, a sustained smoke-alarm beep, knocking, breaking glass or a loud noise
//! heard by the Sound Guard raises an alert: a camera frame is saved, the alert is written to the
//! log shown in the Web Control Panel, and the alert goes to ntfy and Matrix.
//!
//! Every other Sound Guard detection (Away Mode off, or a sound Away Mode does not watch) goes to
//! the phone through ntfy, at most once a minute per kind.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::bus::Event;
use crate::services::vision::is_safe_file_name;
use crate::services::ServiceState;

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

/// Title, text and ntfy priority of the phone push for a Sound Guard detection that Away Mode
/// does not handle. `None` when Away Mode already reports it (with a picture).
pub fn phone_alert(kind: &str, away_mode: bool, confidence: f32) -> Option<(String, u8)> {
    if away_mode && away_label(kind).is_some() {
        return None;
    }
    let (label, priority) = match kind {
        "smoke_alarm" => ("Smoke alarm beeping", crate::services::ntfy::PRIORITY_MAX),
        "glass_break" => ("Glass breaking", crate::services::ntfy::PRIORITY_HIGH),
        "dog_bark" => ("Dog barking", crate::services::ntfy::PRIORITY_DEFAULT),
        "baby_cry" => ("Baby crying", crate::services::ntfy::PRIORITY_HIGH),
        "knocking" => ("Knocking", crate::services::ntfy::PRIORITY_DEFAULT),
        "loud_noise" => ("Loud noise", crate::services::ntfy::PRIORITY_DEFAULT),
        "person_detected" => (
            "Person detected by the radar",
            crate::services::ntfy::PRIORITY_HIGH,
        ),
        // The camera's Away Mode motion check sends "Motion detected (<photo path>)".
        k if k.starts_with("Motion detected") => {
            ("Motion detected", crate::services::ntfy::PRIORITY_HIGH)
        }
        _ => ("Unusual sound", crate::services::ntfy::PRIORITY_DEFAULT),
    };
    Some((
        format!("{label} ({:.0}% sure).", confidence * 100.0),
        priority,
    ))
}

/// Sound Guard detections that Away Mode does not handle go to the phone through ntfy.
fn on_guard_sound(st: &ServiceState, kind: &str, confidence: f32) {
    let Some((text, priority)) = phone_alert(kind, st.vision.snapshot().away_mode, confidence)
    else {
        return;
    };
    // Kinds like "Motion detected (<path>)" share one repeat guard.
    let key = format!("phone:{}", kind.split(" (").next().unwrap_or(kind));
    if !st.alerts.claim(&key, Instant::now()) {
        return;
    }
    crate::services::ntfy::send_bg("Sound Guard", &text, priority, &["ear"]);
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

    st.alerts.push(AlertEntry {
        time: now.format("%Y-%m-%d %H:%M:%S").to_string(),
        kind: kind.to_owned(),
        label: label.to_owned(),
        confidence,
        photo,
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
                    on_guard_sound(&st, &kind, confidence);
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
        let dir = std::env::temp_dir().join(format!("homepod-alerts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = AlertLog::new_in(&dir);
        for i in 0..(MAX_LOG + 5) {
            log.push(AlertEntry {
                time: format!("t{i}"),
                kind: "knocking".into(),
                label: "Knocking".into(),
                confidence: 0.8,
                photo: String::new(),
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
        let log = AlertLog::new_in(&std::env::temp_dir().join("homepod-alerts-claim"));
        let t = Instant::now();
        assert!(log.claim("knocking", t));
        assert!(!log.claim("knocking", t + Duration::from_secs(30)));
        assert!(log.claim("glass_break", t + Duration::from_secs(30)));
        assert!(log.claim("knocking", t + Duration::from_secs(61)));
    }

    #[test]
    fn guard_sounds_reach_the_phone_unless_away_mode_reports_them() {
        // Away Mode reports its own sounds with a picture.
        assert_eq!(phone_alert("knocking", true, 0.9), None);
        // Everything else goes to ntfy.
        let (text, p) = phone_alert("knocking", false, 0.9).unwrap();
        assert_eq!(text, "Knocking (90% sure).");
        assert_eq!(p, crate::services::ntfy::PRIORITY_DEFAULT);
        let (text, _) = phone_alert("baby_cry", true, 0.5).unwrap();
        assert!(text.starts_with("Baby crying"));
        let (_, p) = phone_alert("smoke_alarm", false, 1.0).unwrap();
        assert_eq!(p, crate::services::ntfy::PRIORITY_MAX);
        let (text, _) = phone_alert("Motion detected (/tmp/x.jpg)", true, 1.0).unwrap();
        assert!(!text.contains("/tmp"), "no file paths in the push");
    }
}
