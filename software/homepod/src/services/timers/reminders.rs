//! Reminders of the timer service: timed and Face ID reminders, and delivering them when someone is seen.

use anyhow::Result;
use chrono::{DateTime, Local};

use super::*;

impl TimerService {
    /// A reminder that fires at `at`.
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

    /// Remove a reminder. `Ok(false)` = no such reminder.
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
            who.as_deref().is_none_or(|w| {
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
}
