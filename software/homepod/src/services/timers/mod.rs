//! Timers, alarms (with optional music wake-up, sunrise glow & morning briefing), and reminders.
//! Persisted in `<data_dir>/timers.json`.

mod alarms;
mod badge;
mod items;
mod loops;
mod reminders;
mod tick;
mod wake;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Local, Timelike};
use serde::{Deserialize, Serialize};

use crate::bus::{AlarmView, Bus, Command, Event, Ringing, Timer};

#[derive(Debug, Default, Serialize, Deserialize)]
struct TimerStore {
    next_id: u64,
    timers: Vec<Timer>,
    alarms: Vec<AlarmItem>,
    reminders: Vec<ReminderItem>,
}

/// Timers, alarms and reminders, persisted in `timers.json`.
pub struct TimerService {
    bus: Bus,
    path: PathBuf,
    inner: Mutex<TimerStore>,
    ringing: Mutex<Option<Ringing>>,
    last_sunrise: Mutex<f32>,
    last_badge: Mutex<String>,
    /// The alarm that fired in the latest tick (picked up by the tick loop).
    fired_alarm: Mutex<Option<AlarmItem>>,
}

impl TimerService {
    /// Load (or create) the store in `data_dir`.
    pub fn new_in(bus: Bus, data_dir: PathBuf) -> Self {
        let path = data_dir.join("timers.json");
        let mut store: TimerStore = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if store.next_id == 0 {
            let max_t = store.timers.iter().map(|t| t.id).max().unwrap_or(0);
            let max_a = store.alarms.iter().map(|a| a.id).max().unwrap_or(0);
            let max_r = store.reminders.iter().map(|r| r.id).max().unwrap_or(0);
            store.next_id = max_t.max(max_a).max(max_r) + 1;
        }
        // Reminders saved before triggers existed are time reminders.
        for r in &mut store.reminders {
            if r.trigger.is_time() {
                r.trigger = ReminderTrigger::Time(r.at);
            }
        }
        Self {
            bus,
            path,
            inner: Mutex::new(store),
            ringing: Mutex::new(None),
            last_sunrise: Mutex::new(0.0),
            last_badge: Mutex::new(String::new()),
            fired_alarm: Mutex::new(None),
        }
    }

    fn persist(&self, store: &TimerStore) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(store)?)?;
        std::fs::rename(tmp, &self.path)?;
        Ok(())
    }

    /// Send the running timers to the screen.
    pub fn emit_timers(&self) {
        let timers = self.inner.lock().unwrap().timers.clone();
        self.bus.emit(Event::Timers(timers));
    }

    /// Recompute the morning badge from today's reminders and send it when it changed.
    pub fn update_morning_badge(&self, now: DateTime<Local>) {
        let badge = {
            let store = self.inner.lock().unwrap();
            morning_badge_for_reminders(&store.reminders, now.date_naive()).unwrap_or_default()
        };
        let mut last = self.last_badge.lock().unwrap();
        if *last != badge {
            *last = badge.clone();
            drop(last);
            self.bus.emit(Event::MorningBadge(badge));
        }
    }

    /// Start a countdown of `duration_s` seconds.
    pub fn add_timer(&self, duration_s: u64, label: &str) -> Result<Timer> {
        anyhow::ensure!(
            duration_s > 0,
            "Timer duration must be greater than 0 seconds"
        );
        let mut store = self.inner.lock().unwrap();
        let id = store.next_id.max(1);
        store.next_id = id + 1;
        let timer = Timer {
            id,
            label: label.trim().to_string(),
            ends_at: Local::now() + chrono::Duration::seconds(duration_s as i64),
            total_s: duration_s,
        };
        store.timers.push(timer.clone());
        self.persist(&store)?;
        let snapshot = store.timers.clone();
        drop(store);
        self.bus.emit(Event::Timers(snapshot));
        Ok(timer)
    }

    /// Knob timer dial: move the end of the timer that rings first by `delta_s` seconds (never below 10 s left).
    pub fn adjust_active(&self, delta_s: i64) -> Result<()> {
        let mut store = self.inner.lock().unwrap();
        let now = Local::now();
        let Some(t) = store.timers.iter_mut().min_by_key(|t| t.ends_at) else {
            anyhow::bail!("No timer running");
        };
        let earliest = now + chrono::Duration::seconds(10);
        let new_end = (t.ends_at + chrono::Duration::seconds(delta_s)).max(earliest);
        let moved = (new_end - t.ends_at).num_seconds();
        t.ends_at = new_end;
        t.total_s = (t.total_s as i64 + moved).max(10) as u64;
        self.persist(&store)?;
        let snapshot = store.timers.clone();
        drop(store);
        self.bus.emit(Event::Timers(snapshot));
        Ok(())
    }

    /// Remove a timer. `Ok(false)` = no such timer.
    pub fn cancel_timer(&self, id: u64) -> Result<bool> {
        let mut store = self.inner.lock().unwrap();
        let before = store.timers.len();
        store.timers.retain(|t| t.id != id);
        let removed = store.timers.len() != before;
        if removed {
            self.persist(&store)?;
            let snapshot = store.timers.clone();
            drop(store);
            self.bus.emit(Event::Timers(snapshot));
        }
        Ok(removed)
    }

    /// Every timer, alarm and pending reminder.
    pub fn list_all(&self) -> (Vec<Timer>, Vec<AlarmItem>, Vec<ReminderItem>) {
        let store = self.inner.lock().unwrap();
        (
            store.timers.clone(),
            store.alarms.clone(),
            store
                .reminders
                .iter()
                .filter(|r| !r.fired)
                .cloned()
                .collect(),
        )
    }
}

pub use badge::morning_badge_for_reminders;
use items::default_sunrise_minutes;
pub use items::{next_hour_after, AlarmItem, ReminderItem, ReminderTrigger};
pub use loops::{spawn_face_listener, spawn_tick};
pub use wake::{
    compute_sunrise_progress, next_alarm_at, ramp_volume, sunrise_look, RAMP_SECS, RAMP_START,
};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod wake_tests;
