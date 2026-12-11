//! The travel board's clock: alerts, the 30 s tick that updates countdowns, and the background loop.

use super::calendar_sync::poll_flights;
use super::*;

impl TravelService {
    fn alert(&self, text: String, speak: bool) {
        self.bus.emit(Event::WakeScreen);
        self.bus.emit(Event::Toast(text.clone()));
        if speak {
            self.bus.send(Command::Speak(text));
        }
    }

    /// Departed trips leave the board, statuses follow the clock, and due alerts go out once.
    pub fn tick_at(&self, now: DateTime<Local>) {
        let mut alerts: Vec<String> = Vec::new();
        let mut changed = false;
        let speak;
        {
            let mut store = self.inner.lock().unwrap();
            let s = store.settings.clone();
            speak = s.speak;
            let before = store.trips.len();
            store.trips.retain(|t| {
                now < t.trip.depart
                    + chrono::Duration::minutes(t.trip.delay_min as i64)
                    + chrono::Duration::hours(KEEP_AFTER_DEPARTURE_H)
            });
            changed |= store.trips.len() != before;

            for t in &mut store.trips {
                let departs = t.trip.depart + chrono::Duration::minutes(t.trip.delay_min as i64);
                let name = describe(&t.trip);
                if t.trip.status == "Cancelled" {
                    continue;
                }
                if now >= departs {
                    if t.trip.status != "Departed" {
                        t.trip.status = "Departed".into();
                        changed = true;
                    }
                    continue;
                }
                if t.trip.delay_min != t.announced_delay {
                    alerts.push(if t.trip.delay_min > 0 {
                        format!(
                            "{name} is delayed {} minutes. Leave by {}.",
                            t.trip.delay_min,
                            t.trip.leave_by.format("%H:%M")
                        )
                    } else {
                        format!(
                            "{name} is back on time. Leave by {}.",
                            t.trip.leave_by.format("%H:%M")
                        )
                    });
                    t.announced_delay = t.trip.delay_min;
                    changed = true;
                }
                if now >= t.trip.leave_by {
                    if !t.warned_leave {
                        t.warned_leave = true;
                        t.warned_soon = true;
                        alerts.push(format!("Time to leave for {name}."));
                        changed = true;
                    }
                } else if now >= t.trip.leave_by - chrono::Duration::minutes(s.heads_up_min as i64)
                    && !t.warned_soon
                {
                    t.warned_soon = true;
                    let mins = ((t.trip.leave_by - now).num_seconds() as f64 / 60.0).ceil() as i64;
                    alerts.push(format!("Leave in {mins} minutes for {name}."));
                    changed = true;
                }
            }
            if changed {
                let _ = self.persist(&store);
            }
        }
        // The countdown on the card follows the clock, so the board is re-sent on every tick.
        self.emit();
        for a in alerts {
            self.alert(a, speak);
        }
    }

    pub(super) fn set_live(&self, id: u64, live: &TripItem) {
        let patch = TripPatch {
            delay_min: Some(live.delay_min),
            terminal: Some(live.terminal.clone()),
            gate: Some(live.gate.clone()),
            cancelled: Some(live.status == "Cancelled"),
            ..Default::default()
        };
        if let Err(e) = self.edit(id, &patch) {
            tracing::warn!("travel: live update not saved: {e:#}");
        }
    }
}

/// Start the loops: the 30 s tick, the calendar sync and the live flight poll.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .ok();
        let key = st
            .config
            .secret("AVIATIONSTACK_API_KEY")
            .filter(|k| !k.is_empty());
        let mut ticker = tokio::time::interval(TICK_EVERY);
        let mut last_calendar: Option<std::time::Instant> = None;
        let mut last_flights: Option<std::time::Instant> = None;
        loop {
            ticker.tick().await;
            if last_calendar.is_none_or(|t| t.elapsed() >= CALENDAR_EVERY) {
                last_calendar = Some(std::time::Instant::now());
                if let Err(e) = sync_calendar(&st).await {
                    tracing::debug!("travel: calendar sync skipped: {e:#}");
                }
            }
            if let (Some(http), Some(key)) = (&http, &key) {
                if last_flights.is_none_or(|t| t.elapsed() >= FLIGHT_POLL_EVERY) {
                    last_flights = Some(std::time::Instant::now());
                    poll_flights(&st, http, key).await;
                }
            }
            st.travel.tick_at(Local::now());
        }
    });
}
