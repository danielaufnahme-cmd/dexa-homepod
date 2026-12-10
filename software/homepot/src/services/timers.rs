//! Timers, alarms (with optional music wake-up, sunrise glow & morning briefing), and reminders.
//! Persisted in `<data_dir>/timers.json`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Local, NaiveDate, TimeZone, Timelike};
use serde::{Deserialize, Serialize};

use crate::bus::{AlarmView, Bus, Command, Event, Ringing, Timer};
use crate::services::ServiceState;

const SUNRISE_WINDOW_SECS: i64 = 600;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlarmItem {
    pub id: u64,
    pub hour: u8,
    pub minute: u8,
    pub label: String,
    pub music_query: Option<String>,
    pub briefing: bool,
    pub repeat_daily: bool,
    pub enabled: bool,
    pub last_fired_date: Option<NaiveDate>,
    /// #22 This alarm needs Face ID or a solved sum before it can be silenced.
    #[serde(default)]
    pub anti_oversleep: bool,
    /// Minutes of sunrise glow (screen brightness and warm colour) before the alarm; 0 = none.
    #[serde(default = "default_sunrise_minutes")]
    pub sunrise_minutes: u32,
    /// Alarm music (and briefing) starts quietly and fades up to the set volume over `RAMP_SECS`.
    #[serde(default)]
    pub gentle_ramp: bool,
}

fn default_sunrise_minutes() -> u32 {
    (SUNRISE_WINDOW_SECS / 60) as u32
}

/// Length of the gentle volume ramp of an alarm.
pub const RAMP_SECS: u32 = 90;
/// The ramp starts at this part of the set volume.
pub const RAMP_START: f32 = 0.08;

/// Volume `elapsed_s` seconds into the gentle ramp: a smooth rise from `start` to `target`, never louder than `target`
/// (and never below the quieter of the two). Pure.
pub fn ramp_volume(elapsed_s: f32, ramp_s: f32, start: f32, target: f32) -> f32 {
    let (lo, hi) = (start.min(target), target);
    if ramp_s <= 0.0 || elapsed_s >= ramp_s {
        return hi.clamp(0.0, 1.0);
    }
    let t = (elapsed_s / ramp_s).clamp(0.0, 1.0);
    let smooth = t * t * (3.0 - 2.0 * t);
    (lo + (hi - lo) * smooth).clamp(lo, hi).clamp(0.0, 1.0)
}

/// What the screen shows at sunrise `progress` (0..=1): brightness 5 % -> 100 % and a colour from deep orange to warm white.
pub fn sunrise_look(progress: f32) -> (f32, [u8; 3]) {
    let p = progress.clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| (a + (b - a) * p).round() as u8;
    (
        0.05 + 0.95 * p,
        [lerp(150.0, 255.0), lerp(40.0, 214.0), lerp(10.0, 160.0)],
    )
}

/// What makes a reminder fire (#U6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ReminderTrigger {
    /// At a set time (the classic reminder).
    Time(DateTime<Local>),
    /// The next time Face ID recognizes this person (None = any enrolled user).
    OnFaceSeen { user_name: Option<String> },
    /// The first Face ID recognition on or after `start_hour`, e.g. next morning at the desk.
    OnNextMorningSight {
        user_name: Option<String>,
        start_hour: u8,
    },
}

impl Default for ReminderTrigger {
    /// Only for reminders saved before triggers existed: replaced by `Time(at)` when loading.
    fn default() -> Self {
        Self::Time(DateTime::<Local>::default())
    }
}

impl ReminderTrigger {
    pub fn is_time(&self) -> bool {
        matches!(self, Self::Time(_))
    }

    /// "when Ana is next seen" | "next morning (from 6:00) when anyone is seen" | "at 14:30 Dec 8".
    pub fn describe(&self) -> String {
        let who = |n: &Option<String>| n.clone().unwrap_or_else(|| "anyone".into());
        match self {
            Self::Time(at) => format!("at {}", at.format("%H:%M %b %-d")),
            Self::OnFaceSeen { user_name } => format!("when {} is next seen", who(user_name)),
            Self::OnNextMorningSight {
                user_name,
                start_hour,
            } => {
                format!(
                    "next morning (from {start_hour}:00) when {} is seen",
                    who(user_name)
                )
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReminderItem {
    pub id: u64,
    pub text: String,
    /// `Time`: when it fires. Face triggers: from when it may fire (now, or the next `start_hour`).
    pub at: DateTime<Local>,
    pub fired: bool,
    #[serde(default)]
    pub trigger: ReminderTrigger,
}

/// The next time the clock shows `hour`:00 after `now`.
pub fn next_hour_after(now: DateTime<Local>, hour: u8) -> DateTime<Local> {
    let at = |date: NaiveDate| {
        date.and_hms_opt(hour.min(23) as u32, 0, 0)
            .and_then(|n| Local.from_local_datetime(&n).earliest())
    };
    let today = now.date_naive();
    match at(today) {
        Some(t) if t > now => t,
        _ => at(today + chrono::Duration::days(1)).unwrap_or(now + chrono::Duration::days(1)),
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct TimerStore {
    next_id: u64,
    timers: Vec<Timer>,
    alarms: Vec<AlarmItem>,
    reminders: Vec<ReminderItem>,
}

pub struct TimerService {
    bus: Bus,
    path: PathBuf,
    inner: Mutex<TimerStore>,
    ringing: Mutex<Option<Ringing>>,
    last_sunrise: Mutex<f32>,
    last_badge: Mutex<String>,
    /// #22 While set, the ringing alarm cannot be dismissed or snoozed.
    dismiss_locked: std::sync::atomic::AtomicBool,
    /// The alarm that fired in the latest tick (picked up by the tick loop).
    fired_alarm: Mutex<Option<AlarmItem>>,
}

impl TimerService {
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
            dismiss_locked: std::sync::atomic::AtomicBool::new(false),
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

    pub fn emit_timers(&self) {
        let timers = self.inner.lock().unwrap().timers.clone();
        self.bus.emit(Event::Timers(timers));
    }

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

    pub fn add_alarm(
        &self,
        hour: u8,
        minute: u8,
        label: &str,
        music_query: Option<String>,
        briefing: bool,
        repeat_daily: bool,
    ) -> Result<AlarmItem> {
        anyhow::ensure!(
            hour < 24 && minute < 60,
            "Invalid alarm time {hour}:{minute}"
        );
        let mut store = self.inner.lock().unwrap();
        let id = store.next_id.max(1);
        store.next_id = id + 1;
        let alarm = AlarmItem {
            id,
            hour,
            minute,
            label: label.trim().to_string(),
            music_query: music_query
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            briefing,
            repeat_daily,
            enabled: true,
            last_fired_date: None,
            anti_oversleep: false,
            sunrise_minutes: default_sunrise_minutes(),
            gentle_ramp: false,
        };
        store.alarms.push(alarm.clone());
        self.persist(&store)?;
        drop(store);
        self.emit_alarms();
        Ok(alarm)
    }

    pub fn cancel_alarm(&self, id: u64) -> Result<bool> {
        let mut store = self.inner.lock().unwrap();
        let before = store.alarms.len();
        store.alarms.retain(|a| a.id != id);
        let removed = store.alarms.len() != before;
        if removed {
            self.persist(&store)?;
            drop(store);
            self.emit_alarms();
        }
        Ok(removed)
    }

    /// Switch an alarm on or off and keep it. Ok(false) = no such alarm.
    pub fn set_alarm_enabled(&self, id: u64, on: bool) -> Result<bool> {
        let mut store = self.inner.lock().unwrap();
        let Some(a) = store.alarms.iter_mut().find(|a| a.id == id) else {
            return Ok(false);
        };
        a.enabled = on;
        self.persist(&store)?;
        drop(store);
        self.emit_alarms();
        Ok(true)
    }

    /// Move an alarm to a new time. It is switched on, and it may ring again today even if it already rang.
    pub fn set_alarm_time(&self, id: u64, hour: u8, minute: u8) -> Result<bool> {
        anyhow::ensure!(
            hour < 24 && minute < 60,
            "Invalid alarm time {hour}:{minute}"
        );
        let mut store = self.inner.lock().unwrap();
        let Some(a) = store.alarms.iter_mut().find(|a| a.id == id) else {
            return Ok(false);
        };
        a.hour = hour;
        a.minute = minute;
        a.enabled = true;
        a.last_fired_date = None;
        self.persist(&store)?;
        drop(store);
        self.emit_alarms();
        Ok(true)
    }

    /// The alarms as the screen shows them, sorted by time of day.
    pub fn alarm_views(&self) -> Vec<AlarmView> {
        let store = self.inner.lock().unwrap();
        let mut v: Vec<AlarmView> = store
            .alarms
            .iter()
            .map(|a| AlarmView {
                id: a.id,
                hour: a.hour,
                minute: a.minute,
                label: a.label.clone(),
                repeat_daily: a.repeat_daily,
                enabled: a.enabled,
            })
            .collect();
        v.sort_by_key(|a| (a.hour, a.minute, a.id));
        v
    }

    pub fn emit_alarms(&self) {
        self.bus.emit(Event::Alarms(self.alarm_views()));
    }

    pub fn add_reminder(&self, text: &str, at: DateTime<Local>) -> Result<ReminderItem> {
        let trimmed = text.trim();
        anyhow::ensure!(!trimmed.is_empty(), "Reminder text cannot be empty");
        let mut store = self.inner.lock().unwrap();
        let id = store.next_id.max(1);
        store.next_id = id + 1;
        let rem = ReminderItem {
            id,
            text: trimmed.to_string(),
            at,
            fired: false,
            trigger: ReminderTrigger::Time(at),
        };
        store.reminders.push(rem.clone());
        self.persist(&store)?;
        drop(store);
        self.update_morning_badge(Local::now());
        Ok(rem)
    }

    /// #U6 A reminder that waits for Face ID instead of the clock.
    pub fn add_context_reminder(
        &self,
        text: &str,
        trigger: ReminderTrigger,
        now: DateTime<Local>,
    ) -> Result<ReminderItem> {
        let trimmed = text.trim();
        anyhow::ensure!(!trimmed.is_empty(), "Reminder text cannot be empty");
        let clean = |n: Option<String>| n.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
        let (trigger, at) = match trigger {
            ReminderTrigger::Time(at) => return self.add_reminder(trimmed, at),
            ReminderTrigger::OnFaceSeen { user_name } => (
                ReminderTrigger::OnFaceSeen {
                    user_name: clean(user_name),
                },
                now,
            ),
            ReminderTrigger::OnNextMorningSight {
                user_name,
                start_hour,
            } => {
                anyhow::ensure!(start_hour < 24, "start_hour must be 0-23");
                (
                    ReminderTrigger::OnNextMorningSight {
                        user_name: clean(user_name),
                        start_hour,
                    },
                    next_hour_after(now, start_hour),
                )
            }
        };
        let mut store = self.inner.lock().unwrap();
        let id = store.next_id.max(1);
        store.next_id = id + 1;
        let rem = ReminderItem {
            id,
            text: trimmed.to_string(),
            at,
            fired: false,
            trigger,
        };
        store.reminders.push(rem.clone());
        self.persist(&store)?;
        Ok(rem)
    }

    /// Pending reminders that wait for Face ID (for the Web Panel).
    pub fn context_reminders(&self) -> Vec<ReminderItem> {
        self.inner
            .lock()
            .unwrap()
            .reminders
            .iter()
            .filter(|r| !r.fired && !r.trigger.is_time())
            .cloned()
            .collect()
    }

    pub fn cancel_reminder(&self, id: u64) -> Result<bool> {
        let mut store = self.inner.lock().unwrap();
        let before = store.reminders.len();
        store.reminders.retain(|r| r.id != id || r.fired);
        let removed = store.reminders.len() != before;
        if removed {
            self.persist(&store)?;
            drop(store);
            self.update_morning_badge(Local::now());
        }
        Ok(removed)
    }

    /// #U6 Face ID recognized `name`: deliver every waiting reminder meant for this person
    /// (on screen and aloud) and mark it delivered, so it never repeats.
    pub fn on_face_seen(&self, name: &str, now: DateTime<Local>) -> Vec<ReminderItem> {
        let name = name.trim();
        if name.is_empty() {
            return Vec::new();
        }
        let for_me = |who: &Option<String>| {
            who.as_deref().map_or(true, |w| {
                w.eq_ignore_ascii_case(name) || w.to_lowercase() == name.to_lowercase()
            })
        };
        let mut fired = Vec::new();
        {
            let mut store = self.inner.lock().unwrap();
            for rem in &mut store.reminders {
                let due = match &rem.trigger {
                    ReminderTrigger::Time(_) => false,
                    ReminderTrigger::OnFaceSeen { user_name } => for_me(user_name),
                    ReminderTrigger::OnNextMorningSight { user_name, .. } => {
                        for_me(user_name) && now >= rem.at
                    }
                };
                if due && !rem.fired {
                    rem.fired = true;
                    fired.push(rem.clone());
                }
            }
            if fired.is_empty() {
                return fired;
            }
            if let Err(e) = self.persist(&store) {
                tracing::warn!("reminders: not saved: {e:#}");
            }
        }
        for rem in &fired {
            let r = Ringing::Reminder {
                id: rem.id,
                text: rem.text.clone(),
            };
            *self.ringing.lock().unwrap() = Some(r.clone());
            self.bus.emit(Event::Ringing(Some(r)));
        }
        self.bus.emit(Event::WakeScreen);
        let texts: Vec<&str> = fired.iter().map(|r| r.text.as_str()).collect();
        self.bus.send(Command::Speak(format!(
            "{name}, a reminder for you: {}",
            texts.join(". Also: ")
        )));
        fired
    }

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

    fn reset_sunrise(&self) {
        let mut last = self.last_sunrise.lock().unwrap();
        if *last != 0.0 {
            *last = 0.0;
            drop(last);
            self.bus.emit(Event::SunriseProgress(0.0));
        } else {
            drop(last);
            self.bus.emit(Event::SunriseProgress(0.0));
        }
    }

    pub fn set_dismiss_locked(&self, locked: bool) {
        self.dismiss_locked
            .store(locked, std::sync::atomic::Ordering::Relaxed);
    }

    fn refuse_if_locked(&self) -> bool {
        let locked = self
            .dismiss_locked
            .load(std::sync::atomic::Ordering::Relaxed);
        if locked {
            self.bus
                .emit(Event::Toast("Solve the sum or look at the camera".into()));
        }
        locked
    }

    pub fn take_fired_alarm(&self) -> Option<AlarmItem> {
        self.fired_alarm.lock().unwrap().take()
    }

    /// Switch anti-oversleep on or off for one alarm (#22).
    /// Sunrise minutes (0..=60, 0 = off) and the gentle volume ramp of one alarm. Ok(false) = no such alarm.
    pub fn set_alarm_wake(
        &self,
        id: u64,
        sunrise_minutes: Option<u32>,
        gentle_ramp: Option<bool>,
    ) -> Result<bool> {
        anyhow::ensure!(
            sunrise_minutes.is_none_or(|m| m <= 60),
            "Sunrise minutes must be 0 to 60"
        );
        let mut store = self.inner.lock().unwrap();
        let Some(a) = store.alarms.iter_mut().find(|a| a.id == id) else {
            return Ok(false);
        };
        if let Some(m) = sunrise_minutes {
            a.sunrise_minutes = m;
        }
        if let Some(g) = gentle_ramp {
            a.gentle_ramp = g;
        }
        self.persist(&store)?;
        Ok(true)
    }

    pub fn set_alarm_anti_oversleep(&self, id: u64, on: bool) -> Result<bool> {
        let mut store = self.inner.lock().unwrap();
        let Some(alarm) = store.alarms.iter_mut().find(|a| a.id == id) else {
            return Ok(false);
        };
        alarm.anti_oversleep = on;
        self.persist(&store)?;
        Ok(true)
    }

    /// What an alarm plays: a search query, or `fresh:...` for a new song each morning (see `alarmsong`). None = no music.
    pub fn set_alarm_music(&self, id: u64, query: Option<String>) -> Result<bool> {
        let mut store = self.inner.lock().unwrap();
        let Some(alarm) = store.alarms.iter_mut().find(|a| a.id == id) else {
            return Ok(false);
        };
        alarm.music_query = query
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.persist(&store)?;
        Ok(true)
    }

    pub fn dismiss_ringing(&self) {
        if self.refuse_if_locked() {
            return;
        }
        let was = self.ringing.lock().unwrap().take();
        if was.is_some() {
            self.bus.emit(Event::Ringing(None));
        }
        self.reset_sunrise();
        if matches!(was, Some(Ringing::Alarm { .. })) {
            self.bus.emit(Event::AlarmDismissed);
        }
    }

    pub fn snooze(&self) -> Result<()> {
        if self.refuse_if_locked() {
            return Ok(());
        }
        let prev = self.ringing.lock().unwrap().take();
        self.bus.emit(Event::Ringing(None));
        self.reset_sunrise();
        let label = match prev {
            Some(Ringing::Alarm { label, .. }) if !label.is_empty() => format!("Snooze: {label}"),
            Some(Ringing::Timer { label, .. }) if !label.is_empty() => format!("Snooze: {label}"),
            _ => "Snooze".to_string(),
        };
        self.add_timer(9 * 60, &label)?;
        self.bus.emit(Event::Toast("Snoozed for 9 minutes".into()));
        Ok(())
    }

    /// Check expired timers, due alarms, due reminders, sunrise wake-up progress, and morning badges.
    /// Returns any alarm actions to run async.
    pub fn tick_at(&self, now: DateTime<Local>) -> Vec<(Option<String>, bool)> {
        let mut fired_timers = Vec::new();
        let mut fired_alarms: Vec<(AlarmItem, Option<String>, bool)> = Vec::new();
        let mut fired_reminders = Vec::new();
        let mut changed = false;
        let mut alarms_changed = false;
        let sunrise_raw: f32;

        {
            let mut store = self.inner.lock().unwrap();
            // 1. Timers
            let mut i = 0;
            while i < store.timers.len() {
                if store.timers[i].ends_at <= now {
                    fired_timers.push(store.timers.remove(i));
                    changed = true;
                } else {
                    i += 1;
                }
            }

            // 2. Alarms
            let today = now.date_naive();
            let h = now.hour() as u8;
            let m = now.minute() as u8;
            for alarm in &mut store.alarms {
                if alarm.enabled
                    && alarm.hour == h
                    && alarm.minute == m
                    && alarm.last_fired_date != Some(today)
                {
                    alarm.last_fired_date = Some(today);
                    if !alarm.repeat_daily {
                        alarm.enabled = false;
                        alarms_changed = true;
                    }
                    fired_alarms.push((alarm.clone(), alarm.music_query.clone(), alarm.briefing));
                    changed = true;
                }
            }

            // 3. Reminders
            for rem in &mut store.reminders {
                if !rem.fired && rem.trigger.is_time() && rem.at <= now {
                    rem.fired = true;
                    fired_reminders.push(rem.clone());
                    changed = true;
                }
            }

            if changed {
                let _ = self.persist(&store);
            }

            sunrise_raw = compute_sunrise_progress(&store.alarms, now);
        }

        if changed {
            self.emit_timers();
        }
        if alarms_changed {
            self.emit_alarms();
        }

        for t in fired_timers {
            let r = Ringing::Timer {
                id: t.id,
                label: t.label,
            };
            *self.ringing.lock().unwrap() = Some(r.clone());
            self.bus.emit(Event::Ringing(Some(r)));
            self.bus.emit(Event::WakeScreen);
            self.bus.send(Command::PlayChime);
        }

        let mut actions = Vec::new();
        for (a, music_query, briefing) in fired_alarms {
            *self.fired_alarm.lock().unwrap() = Some(a.clone());
            let r = Ringing::Alarm {
                id: a.id,
                label: a.label,
                music: music_query.is_some(),
            };
            *self.ringing.lock().unwrap() = Some(r.clone());
            self.bus.emit(Event::Ringing(Some(r)));
            self.bus.emit(Event::WakeScreen);
            self.bus.send(Command::PlayChime);
            if music_query.is_some() || briefing {
                actions.push((music_query, briefing));
            }
        }

        for rem in fired_reminders {
            let r = Ringing::Reminder {
                id: rem.id,
                text: rem.text.clone(),
            };
            *self.ringing.lock().unwrap() = Some(r.clone());
            self.bus.emit(Event::Ringing(Some(r)));
            self.bus.emit(Event::WakeScreen);
            self.bus
                .send(Command::Speak(format!("Reminder: {}", rem.text)));
        }

        // Sunrise progress: hold at 1.0 while an alarm is ringing, otherwise ramp 0.0..=1.0 over 10m.
        let alarm_ringing = matches!(*self.ringing.lock().unwrap(), Some(Ringing::Alarm { .. }));
        let sunrise = if alarm_ringing { 1.0 } else { sunrise_raw };
        {
            let mut prev = self.last_sunrise.lock().unwrap();
            let diff = (sunrise - *prev).abs();
            if diff >= 0.005 || (sunrise == 0.0 && *prev > 0.0) || (sunrise == 1.0 && *prev < 1.0) {
                *prev = sunrise;
                drop(prev);
                self.bus.emit(Event::SunriseProgress(sunrise));
                let (brightness, rgb) = sunrise_look(sunrise);
                self.bus.emit(Event::Sunrise {
                    progress: sunrise,
                    brightness,
                    rgb,
                });
            }
        }

        self.update_morning_badge(now);
        actions
    }
}

/// When the next switched-on alarm rings after `now` (today if its minute is still ahead, else tomorrow).
pub fn next_alarm_at(
    alarms: &[AlarmView],
    now: DateTime<Local>,
) -> Option<(DateTime<Local>, AlarmView)> {
    let today = now.date_naive();
    alarms
        .iter()
        .filter(|a| a.enabled)
        .filter_map(|a| {
            let ahead = (u32::from(a.hour), u32::from(a.minute)) > (now.hour(), now.minute());
            let day = if ahead { today } else { today.succ_opt()? };
            let at = Local
                .from_local_datetime(&day.and_hms_opt(u32::from(a.hour), u32::from(a.minute), 0)?)
                .earliest()?;
            Some((at, a.clone()))
        })
        .min_by_key(|(at, _)| *at)
}

/// Compute sunrise wake-up progress (0.0..=1.0) within 10 minutes (600s) before the next enabled alarm.
pub fn compute_sunrise_progress(alarms: &[AlarmItem], now: DateTime<Local>) -> f32 {
    let today = now.date_naive();
    let tomorrow = today + chrono::Duration::days(1);
    let mut best = 0.0_f32;

    for alarm in alarms {
        if !alarm.enabled || alarm.sunrise_minutes == 0 {
            continue;
        }
        let window = i64::from(alarm.sunrise_minutes) * 60;
        let dates = if alarm.last_fired_date == Some(today) {
            [Some(tomorrow), None]
        } else {
            [Some(today), Some(tomorrow)]
        };
        for d in dates.into_iter().flatten() {
            let Some(ndt) = d.and_hms_opt(alarm.hour as u32, alarm.minute as u32, 0) else {
                continue;
            };
            let Some(alarm_dt) = Local.from_local_datetime(&ndt).earliest() else {
                continue;
            };
            let secs_until = (alarm_dt - now).num_seconds();
            if (0..=window).contains(&secs_until) {
                let prog = ((window - secs_until) as f32 / window as f32).clamp(0.0, 1.0);
                if prog > best {
                    best = prog;
                }
            }
        }
    }
    best
}

/// Scan today's unfired reminders for delivery / package / flight keywords (EN + CS)
/// and return a concise morning badge string if any match.
pub fn morning_badge_for_reminders(reminders: &[ReminderItem], today: NaiveDate) -> Option<String> {
    let mut matches: Vec<&ReminderItem> = Vec::new();
    let mut has_flight = false;

    for r in reminders {
        if r.fired || !r.trigger.is_time() || r.at.date_naive() != today {
            continue;
        }
        let low = r.text.to_lowercase();
        let flight_hit = has_any_substring(&low, &["flight", "airline", "boarding"])
            || has_whole_word(&low, "let");
        let pkg_hit = has_any_substring(
            &low,
            &[
                "delivery",
                "package",
                "parcel",
                "balík",
                "balik",
                "zásilka",
                "zasilka",
                "zásilkovna",
                "zasilkovna",
                "dhl",
                "dpd",
                "ppl",
            ],
        );
        if flight_hit || pkg_hit {
            if flight_hit {
                has_flight = true;
            }
            matches.push(r);
        }
    }

    if matches.is_empty() {
        return None;
    }
    if matches.len() == 1 {
        let icon = if has_flight { "✈" } else { "📦" };
        Some(format!("{icon} {}", matches[0].text))
    } else {
        let icon = if has_flight { "✈" } else { "📦" };
        Some(format!(
            "{icon} {} today ({})",
            matches[0].text,
            matches.len()
        ))
    }
}

fn has_any_substring(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

fn has_whole_word(haystack: &str, word: &str) -> bool {
    haystack
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| tok == word)
}

/// #U6 Deliver face-triggered reminders when the camera recognizes an enrolled user.
pub fn spawn_face_listener(state: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut rx = state.bus.subscribe();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Event::FaceRecognized { name, known: true }) => {
                    state.timers.on_face_seen(&name, Local::now());
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

/// Gentle alarm: drop the volume to a quiet start and raise it to the user's volume over `RAMP_SECS`.
/// It always ends exactly at the user's volume, never louder.
fn spawn_gentle_ramp(state: &Arc<ServiceState>) {
    let target = state.music.user_volume();
    state.music.set_volume(ramp_volume(
        0.0,
        RAMP_SECS as f32,
        target * RAMP_START,
        target,
    ));
    let st = state.clone();
    tokio::spawn(async move {
        let started = std::time::Instant::now();
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let elapsed = started.elapsed().as_secs_f32();
            st.music.set_volume(ramp_volume(
                elapsed,
                RAMP_SECS as f32,
                target * RAMP_START,
                target,
            ));
            if elapsed >= RAMP_SECS as f32 {
                break;
            }
        }
    });
}

pub fn spawn_tick(state: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(1));
        let mut last_auto_night: Option<bool> = None;

        loop {
            ticker.tick().await;
            let now = Local::now();
            let actions = state.timers.tick_at(now);
            // #22 Anti-oversleep: for every alarm when the setting is on, or for a marked alarm.
            if let Some(alarm) = state.timers.take_fired_alarm() {
                if alarm.anti_oversleep || state.prefs.snapshot().anti_oversleep {
                    crate::services::oversleep::arm(&state);
                }
                if alarm.gentle_ramp {
                    spawn_gentle_ramp(&state);
                }
            }

            // Opt-in auto night mode (#17): ONLY runs when auto_night_mode == true.
            let snap = state.settings.snapshot();
            if snap.auto_night_mode {
                let should_night = crate::services::settings::is_night_hour(
                    now.hour() as u8,
                    snap.night_start_hour,
                    snap.night_end_hour,
                );
                if last_auto_night != Some(should_night) {
                    last_auto_night = Some(should_night);
                    if snap.night_mode != should_night {
                        state.music.set_night_mode(should_night);
                        let _ = state.settings.set_night_mode(should_night);
                    }
                }
            } else {
                last_auto_night = None;
            }

            for (music_query, briefing) in actions {
                let st = state.clone();
                tokio::spawn(async move {
                    if briefing {
                        let _ = crate::services::briefing::run_morning_briefing(
                            &st,
                            music_query.is_none(),
                        )
                        .await;
                    }
                    if let Some(q) = music_query {
                        crate::services::alarmsong::play_alarm_music(&st, &q).await;
                    }
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_fires_and_snooze_adds_nine_minutes() {
        let dir = std::env::temp_dir().join(format!("homepot-timers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let svc = TimerService::new_in(bus, dir.clone());

        let t = svc.add_timer(10, "Tea").unwrap();
        assert_eq!(svc.list_all().0.len(), 1);

        // Tick after ends_at -> fires Ringing::Timer
        let future = t.ends_at + chrono::Duration::seconds(1);
        svc.tick_at(future);
        assert!(svc.list_all().0.is_empty());

        let mut saw_ringing = false;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, Event::Ringing(Some(Ringing::Timer { .. }))) {
                saw_ringing = true;
            }
        }
        assert!(saw_ringing);

        svc.snooze().unwrap();
        let (timers, _, _) = svc.list_all();
        assert_eq!(timers.len(), 1);
        assert_eq!(timers[0].total_s, 540);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn alarms_switch_off_and_on_move_and_go_without_losing_settings() {
        let dir = std::env::temp_dir().join(format!("homepot-alarm-edit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let svc = TimerService::new_in(bus.clone(), dir.clone());
        let a = svc
            .add_alarm(7, 0, "Work", Some("jazz".into()), true, true)
            .unwrap();
        let b = svc.add_alarm(6, 30, "", None, false, false).unwrap();
        let views = |rx: &mut tokio::sync::broadcast::Receiver<Event>| {
            let mut last = None;
            while let Ok(ev) = rx.try_recv() {
                if let Event::Alarms(v) = ev {
                    last = Some(v);
                }
            }
            last.expect("an Alarms event")
        };
        let v = views(&mut rx);
        assert_eq!(
            v.iter().map(|a| a.id).collect::<Vec<_>>(),
            vec![b.id, a.id],
            "sorted by time"
        );

        assert!(svc.set_alarm_enabled(a.id, false).unwrap());
        assert!(
            !views(&mut rx)
                .iter()
                .find(|x| x.id == a.id)
                .unwrap()
                .enabled
        );
        let kept = svc.list_all().1.into_iter().find(|x| x.id == a.id).unwrap();
        assert_eq!(
            (
                kept.label.as_str(),
                kept.music_query.as_deref(),
                kept.briefing,
                kept.repeat_daily
            ),
            ("Work", Some("jazz"), true, true)
        );

        assert!(svc.set_alarm_time(a.id, 8, 15).unwrap());
        let moved = svc.list_all().1.into_iter().find(|x| x.id == a.id).unwrap();
        assert_eq!(
            (
                moved.hour,
                moved.minute,
                moved.enabled,
                moved.last_fired_date
            ),
            (8, 15, true, None)
        );
        assert!(svc.set_alarm_time(a.id, 24, 0).is_err());
        assert!(!svc.set_alarm_time(999, 8, 0).unwrap());
        assert!(!svc.set_alarm_enabled(999, true).unwrap());

        assert!(svc.cancel_alarm(b.id).unwrap());
        assert_eq!(views(&mut rx).len(), 1);
        // Saved: a restart sees the same alarms.
        let again = TimerService::new_in(bus, dir.clone());
        assert_eq!(again.alarm_views().len(), 1);
        assert_eq!(
            (again.alarm_views()[0].hour, again.alarm_views()[0].minute),
            (8, 15)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_one_shot_alarm_switches_itself_off_and_only_an_alarm_dismissal_is_announced() {
        let dir = std::env::temp_dir().join(format!("homepot-alarm-fire-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let svc = TimerService::new_in(bus, dir.clone());
        let a = svc.add_alarm(6, 45, "", None, false, false).unwrap();
        let at = Local
            .from_local_datetime(&Local::now().date_naive().and_hms_opt(6, 45, 5).unwrap())
            .earliest()
            .unwrap();
        svc.tick_at(at);
        let mut off = false;
        while let Ok(ev) = rx.try_recv() {
            if let Event::Alarms(v) = ev {
                off = v.iter().any(|x| x.id == a.id && !x.enabled);
            }
        }
        assert!(off, "the screen hears that the one-shot alarm is now off");
        svc.dismiss_ringing();
        let evs: Vec<Event> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(evs.contains(&Event::AlarmDismissed));

        let t = svc.add_timer(5, "Tea").unwrap();
        svc.tick_at(t.ends_at + chrono::Duration::seconds(1));
        while rx.try_recv().is_ok() {}
        svc.dismiss_ringing();
        let evs: Vec<Event> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(
            !evs.contains(&Event::AlarmDismissed),
            "a timer is not the morning alarm"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_next_alarm_is_the_soonest_switched_on_one() {
        use chrono::Datelike;
        let mk = |id, hour, minute, enabled| AlarmView {
            id,
            hour,
            minute,
            label: String::new(),
            repeat_daily: false,
            enabled,
        };
        let now = Local
            .from_local_datetime(
                &NaiveDate::from_ymd_opt(2026, 12, 9)
                    .unwrap()
                    .and_hms_opt(22, 30, 0)
                    .unwrap(),
            )
            .earliest()
            .unwrap();
        assert!(next_alarm_at(&[], now).is_none());
        assert!(
            next_alarm_at(&[mk(1, 7, 0, false)], now).is_none(),
            "a switched-off alarm is not next"
        );
        let (at, a) = next_alarm_at(
            &[mk(1, 7, 0, true), mk(2, 23, 0, true), mk(3, 6, 0, false)],
            now,
        )
        .unwrap();
        assert_eq!(
            (a.id, at.day(), at.hour()),
            (2, 9, 23),
            "later tonight beats tomorrow morning"
        );
        let (at, a) = next_alarm_at(&[mk(1, 7, 0, true), mk(2, 22, 30, true)], now).unwrap();
        assert_eq!(
            (a.id, at.day()),
            (1, 10),
            "this very minute is already past: tomorrow"
        );
    }

    #[test]
    fn sunrise_progress_ramps_and_resets_on_dismiss() {
        let dir = std::env::temp_dir().join(format!("homepot-sunrise-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let svc = TimerService::new_in(bus, dir.clone());

        let now = Local::now();
        let target = now + chrono::Duration::seconds(300); // 5 min from now (mid-sunrise)
        let today_ndt = target
            .date_naive()
            .and_hms_opt(target.hour(), target.minute(), 0)
            .unwrap();
        let alarm_dt = Local.from_local_datetime(&today_ndt).earliest().unwrap();
        let mid_dt = alarm_dt - chrono::Duration::seconds(300);

        svc.add_alarm(
            target.hour() as u8,
            target.minute() as u8,
            "Wake up",
            None,
            false,
            false,
        )
        .unwrap();

        svc.tick_at(mid_dt);
        let mut saw_half = false;
        while let Ok(ev) = rx.try_recv() {
            if let Event::SunriseProgress(p) = ev {
                if (p - 0.5).abs() < 0.05 {
                    saw_half = true;
                }
            }
        }
        assert!(saw_half);

        // Fire alarm -> sunrise 1.0, then dismiss -> resets to 0.0
        svc.tick_at(alarm_dt);
        svc.dismiss_ringing();
        let mut saw_zero = false;
        while let Ok(ev) = rx.try_recv() {
            if let Event::SunriseProgress(p) = ev {
                if p == 0.0 {
                    saw_zero = true;
                }
            }
        }
        assert!(saw_zero);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn face_seen_reminder_fires_once_for_the_right_person() {
        let dir = std::env::temp_dir().join(format!("homepot-facerem-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut events = bus.subscribe();
        let mut commands = bus.subscribe_commands();
        let svc = TimerService::new_in(bus.clone(), dir.clone());
        let now = Local::now();

        svc.add_context_reminder(
            "Call the bank",
            ReminderTrigger::OnFaceSeen {
                user_name: Some("Ana".into()),
            },
            now,
        )
        .unwrap();
        svc.add_context_reminder(
            "Water the plants",
            ReminderTrigger::OnFaceSeen { user_name: None },
            now,
        )
        .unwrap();
        assert_eq!(svc.context_reminders().len(), 2);

        // The clock never fires them, however late it gets.
        svc.tick_at(now + chrono::Duration::days(3));
        assert_eq!(svc.context_reminders().len(), 2);

        // Somebody else: only the "anyone" reminder.
        let fired = svc.on_face_seen("Daniel", now);
        assert_eq!(
            fired.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            vec!["Water the plants"]
        );
        // Ana (any letter case): hers, and nothing twice.
        let fired = svc.on_face_seen("ana", now);
        assert_eq!(
            fired.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            vec!["Call the bank"]
        );
        assert!(
            svc.on_face_seen("Ana", now).is_empty(),
            "a delivered reminder does not repeat"
        );
        assert!(svc.context_reminders().is_empty());

        let mut shown = Vec::new();
        while let Ok(ev) = events.try_recv() {
            if let Event::Ringing(Some(Ringing::Reminder { text, .. })) = ev {
                shown.push(text);
            }
        }
        assert_eq!(
            shown,
            vec!["Water the plants".to_owned(), "Call the bank".to_owned()]
        );
        let mut spoken = Vec::new();
        while let Ok(c) = commands.try_recv() {
            if let Command::Speak(s) = c {
                spoken.push(s);
            }
        }
        assert_eq!(spoken.len(), 2);
        assert!(spoken[1].contains("Call the bank"));

        // Delivered state survives a restart.
        assert!(TimerService::new_in(bus, dir.clone())
            .context_reminders()
            .is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn next_morning_reminder_waits_for_the_start_hour() {
        let dir = std::env::temp_dir().join(format!("homepot-mornrem-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let svc = TimerService::new_in(Bus::new(), dir.clone());
        let day = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let at = |d: NaiveDate, h: u32, m: u32| {
            Local
                .from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap())
                .earliest()
                .unwrap()
        };
        let next = day + chrono::Duration::days(1);

        // Set at 22:30 for "next morning from 6".
        let evening = at(day, 22, 30);
        let rem = svc
            .add_context_reminder(
                "Send the invoice",
                ReminderTrigger::OnNextMorningSight {
                    user_name: None,
                    start_hour: 6,
                },
                evening,
            )
            .unwrap();
        assert_eq!(rem.at, at(next, 6, 0));
        assert_eq!(
            next_hour_after(at(day, 1, 0), 6),
            at(day, 6, 0),
            "after midnight the same morning counts"
        );

        assert!(
            svc.on_face_seen("Daniel", at(day, 23, 10)).is_empty(),
            "still the same evening"
        );
        assert!(
            svc.on_face_seen("Daniel", at(next, 5, 59)).is_empty(),
            "before the start hour"
        );
        assert!(
            svc.on_face_seen("", at(next, 7, 0)).is_empty(),
            "an unknown face has no name"
        );
        assert_eq!(svc.on_face_seen("Daniel", at(next, 7, 12)).len(), 1);
        assert!(svc.on_face_seen("Daniel", at(next, 7, 13)).is_empty());

        // A reminder saved by an older version (no trigger) is a time reminder again.
        let old = r#"{"next_id":5,"timers":[],"alarms":[],"reminders":[{"id":4,"text":"Old","at":"2026-12-08T10:00:00+01:00","fired":false}]}"#;
        std::fs::write(dir.join("timers.json"), old).unwrap();
        let svc = TimerService::new_in(Bus::new(), dir.clone());
        let (_, _, reminders) = svc.list_all();
        assert_eq!(reminders[0].trigger, ReminderTrigger::Time(reminders[0].at));
        assert!(svc.cancel_reminder(4).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn morning_badge_detects_delivery_and_flight_keywords() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let dt = Local
            .from_local_datetime(&d.and_hms_opt(10, 0, 0).unwrap())
            .earliest()
            .unwrap();
        let items = vec![
            ReminderItem {
                id: 1,
                text: "Buy milk".into(),
                at: dt,
                fired: false,
                trigger: ReminderTrigger::Time(dt),
            },
            ReminderItem {
                id: 2,
                text: "Balík z Alzy".into(),
                at: dt,
                fired: false,
                trigger: ReminderTrigger::Time(dt),
            },
        ];
        let badge = morning_badge_for_reminders(&items, d).unwrap();
        assert!(badge.contains("Balík z Alzy"));

        // "let" should only match whole word, not "omlet"
        let non_match = vec![ReminderItem {
            id: 3,
            text: "Make omelet".into(),
            at: dt,
            fired: false,
            trigger: ReminderTrigger::Time(dt),
        }];
        assert!(morning_badge_for_reminders(&non_match, d).is_none());

        let flight = vec![ReminderItem {
            id: 4,
            text: "Let do Londýna".into(),
            at: dt,
            fired: false,
            trigger: ReminderTrigger::Time(dt),
        }];
        assert!(morning_badge_for_reminders(&flight, d)
            .unwrap()
            .contains("✈"));
    }
}

#[cfg(test)]
mod wake_tests {
    use super::*;

    #[test]
    fn the_gentle_ramp_rises_smoothly_and_never_passes_the_set_volume() {
        let (start, target) = (0.04, 0.5);
        assert_eq!(ramp_volume(0.0, 90.0, start, target), start);
        assert!((ramp_volume(45.0, 90.0, start, target) - 0.27).abs() < 0.01);
        assert_eq!(ramp_volume(90.0, 90.0, start, target), target);
        assert_eq!(ramp_volume(500.0, 90.0, start, target), target);
        let mut prev = 0.0;
        for i in 0..=180 {
            let v = ramp_volume(i as f32 * 0.5, 90.0, start, target);
            assert!(
                v >= prev - 1e-6 && v <= target + 1e-6 && v >= start - 1e-6,
                "{i}: {v}"
            );
            prev = v;
        }
        // a quiet target stays quiet: the start is never above it
        assert!(ramp_volume(0.0, 90.0, 0.8, 0.3) <= 0.3);
        assert_eq!(ramp_volume(10.0, 0.0, 0.1, 0.4), 0.4);
        assert!(ramp_volume(-5.0, 90.0, 0.1, 0.4) >= 0.1);
    }

    #[test]
    fn the_sunrise_follows_each_alarms_own_minutes() {
        let now = Local.with_ymd_and_hms(2026, 12, 9, 6, 50, 0).unwrap();
        let mk = |sunrise_minutes| AlarmItem {
            id: 1,
            hour: 7,
            minute: 0,
            label: String::new(),
            music_query: None,
            briefing: false,
            repeat_daily: true,
            enabled: true,
            last_fired_date: None,
            anti_oversleep: false,
            sunrise_minutes,
            gentle_ramp: false,
        };
        // 10 minutes before a 07:00 alarm: a 20-minute sunrise is half done, a 10-minute one just starts, off stays dark
        assert!((compute_sunrise_progress(&[mk(20)], now) - 0.5).abs() < 0.01);
        assert!(compute_sunrise_progress(&[mk(10)], now) < 0.01);
        assert_eq!(compute_sunrise_progress(&[mk(0)], now), 0.0);
        assert!((compute_sunrise_progress(&[mk(5)], now)).abs() < f32::EPSILON); // not started yet
        let (b0, c0) = sunrise_look(0.0);
        let (b1, c1) = sunrise_look(1.0);
        assert!(b0 < 0.1 && (b1 - 1.0).abs() < 1e-6);
        assert!(c0[0] > c0[2] && c1[0] == 255); // warm: red above blue all the way
        assert!(c1[2] > c0[2]);
    }

    #[test]
    fn wake_options_are_stored_with_the_alarm() {
        let dir = std::env::temp_dir().join(format!("homepot-wake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let svc = TimerService::new_in(Bus::new(), dir.clone());
        let a = svc.add_alarm(7, 0, "Work", None, false, true).unwrap();
        assert_eq!((a.sunrise_minutes, a.gentle_ramp), (10, false));
        assert!(svc.set_alarm_wake(a.id, Some(25), Some(true)).unwrap());
        assert!(!svc.set_alarm_wake(99, Some(5), None).unwrap());
        assert!(svc.set_alarm_wake(a.id, Some(90), None).is_err());
        let again = TimerService::new_in(Bus::new(), dir);
        let got = again
            .list_all()
            .1
            .into_iter()
            .find(|x| x.id == a.id)
            .unwrap();
        assert_eq!((got.sunrise_minutes, got.gentle_ramp), (25, true));
    }
}
