//! Alarms of the timer service: add, cancel, switch, move, the on-screen list and the wake-up options.

use anyhow::Result;

use super::*;

impl TimerService {
    /// Add an alarm; the saved record is returned.
    pub fn add_alarm(
        &self,
        hour: u8,
        minute: u8,
        label: &str,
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
            music_query: None,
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

    /// Remove an alarm. `Ok(false)` = no such alarm.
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

    /// Send the alarm list to the screen.
    pub fn emit_alarms(&self) {
        self.bus.emit(Event::Alarms(self.alarm_views()));
    }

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
}
