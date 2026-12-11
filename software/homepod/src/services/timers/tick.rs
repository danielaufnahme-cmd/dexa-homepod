//! The once-a-second tick of the timer service: expired timers, due alarms and reminders, ringing, snooze, sunrise.

use anyhow::Result;
use chrono::{DateTime, Local};

use super::*;

impl TimerService {
    /// Back to no sunrise glow: remember it and tell the screen (the event is sent every time).
    fn reset_sunrise(&self) {
        *self.last_sunrise.lock().unwrap() = 0.0;
        self.bus.emit(Event::SunriseProgress(0.0));
    }

    /// The alarm that fired in the latest tick, once.
    pub fn take_fired_alarm(&self) -> Option<AlarmItem> {
        self.fired_alarm.lock().unwrap().take()
    }

    /// Stop whatever is ringing (timer or alarm).
    pub fn dismiss_ringing(&self) {
        let was = self.ringing.lock().unwrap().take();
        if was.is_some() {
            self.bus.emit(Event::Ringing(None));
        }
        self.reset_sunrise();
        if matches!(was, Some(Ringing::Alarm { .. })) {
            self.bus.emit(Event::AlarmDismissed);
        }
    }

    /// Stop what is ringing and start a 9-minute snooze timer.
    pub fn snooze(&self) -> Result<()> {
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
    /// Returns how many fired alarms asked for the morning briefing (run async by the caller).
    pub fn tick_at(&self, now: DateTime<Local>) -> usize {
        let mut fired_timers = Vec::new();
        let mut fired_alarms: Vec<(AlarmItem, bool)> = Vec::new();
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
                    fired_alarms.push((alarm.clone(), alarm.briefing));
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

        let mut briefings = 0;
        for (a, briefing) in fired_alarms {
            *self.fired_alarm.lock().unwrap() = Some(a.clone());
            let r = Ringing::Alarm {
                id: a.id,
                label: a.label,
            };
            *self.ringing.lock().unwrap() = Some(r.clone());
            self.bus.emit(Event::Ringing(Some(r)));
            self.bus.emit(Event::WakeScreen);
            self.bus.send(Command::PlayChime);
            if briefing {
                briefings += 1;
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
        briefings
    }
}
