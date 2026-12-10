//! Bedtime routine: one tap turns on night mode, starts the last picked sleep sound with the sleep timer from
//! Settings, turns on Do Not Disturb and shows the next alarm (or says that none is set).
//!
//! It ends when an alarm is dismissed (the morning) or when it is switched off (the Bedtime tile or button again):
//! Do Not Disturb and night mode go off and a still playing sleep sound stops. Snoozing does not end it.

use std::sync::Arc;

use chrono::{DateTime, Local};

use crate::bus::{AlarmView, Event};
use crate::services::{timers, web_api, ServiceState};

/// The line shown when bedtime starts.
pub fn summary(next: Option<&(DateTime<Local>, AlarmView)>, use_24h: bool) -> String {
    match next {
        Some((at, _)) => {
            let time = if use_24h {
                at.format("%H:%M").to_string()
            } else {
                at.format("%-I:%M %p").to_string()
            };
            format!("Bedtime · alarm at {time}")
        }
        None => "Bedtime · no alarm is set".into(),
    }
}

/// Start the routine. Every step is tried even if an earlier one fails (a missing sleep sound must not keep
/// Do Not Disturb off).
pub fn start(st: &Arc<ServiceState>) {
    st.music.set_night_mode(true);
    if let Err(e) = st.settings.set_night_mode(true) {
        tracing::warn!("bedtime: night mode: {e:#}");
    }
    let prefs = st.prefs.snapshot();
    if let Err(e) =
        web_api::start_sleep_sound(st, &prefs.sleep_sound, u64::from(prefs.sleep_minutes))
    {
        tracing::warn!("bedtime: sleep sound: {e:#}");
    }
    for key in ["dnd", "bedtime"] {
        if let Err(e) = st.prefs.set(key, "true") {
            tracing::warn!("bedtime: {key}: {e:#}");
        }
    }
    let next = timers::next_alarm_at(&st.timers.alarm_views(), Local::now());
    st.bus.emit(Event::Toast(summary(
        next.as_ref(),
        st.settings.snapshot().ui.use_24h,
    )));
}

/// End the routine (also when it is not on: the Bedtime switch always leaves a clean "awake" state).
pub fn end(st: &Arc<ServiceState>) {
    for key in ["dnd", "bedtime"] {
        if let Err(e) = st.prefs.set(key, "false") {
            tracing::warn!("bedtime: {key}: {e:#}");
        }
    }
    if !web_api::current_sleep_sound(st).is_empty() {
        let _ = web_api::start_sleep_sound(st, "", 0);
    }
    st.music.set_night_mode(false);
    if let Err(e) = st.settings.set_night_mode(false) {
        tracing::warn!("bedtime: night mode: {e:#}");
    }
}

/// The morning: dismissing an alarm ends a running bedtime routine.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut rx = st.bus.subscribe();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            match rx.recv().await {
                Ok(Event::AlarmDismissed) if st.prefs.snapshot().bedtime => end(&st),
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::Bus;
    use crate::config::Config;
    use chrono::TimeZone;

    #[test]
    fn the_summary_names_the_next_alarm_or_says_none_is_set() {
        let at = Local.with_ymd_and_hms(2026, 12, 10, 7, 5, 0).unwrap();
        let a = AlarmView {
            id: 1,
            hour: 7,
            minute: 5,
            label: String::new(),
            repeat_daily: true,
            enabled: true,
        };
        assert_eq!(
            summary(Some(&(at, a.clone())), true),
            "Bedtime · alarm at 07:05"
        );
        assert_eq!(summary(Some(&(at, a)), false), "Bedtime · alarm at 7:05 AM");
        assert_eq!(summary(None, true), "Bedtime · no alarm is set");
    }

    #[tokio::test]
    async fn bedtime_turns_everything_on_and_the_dismissed_alarm_ends_it() {
        let dir = std::env::temp_dir().join(format!("homepot-bedtime-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let st = ServiceState::new_for_test(bus.clone(), Arc::new(Config::default()), dir.clone());
        st.prefs.set("sleep_minutes", "30").unwrap();
        st.prefs.set("sleep_sound", "ocean").unwrap();
        st.timers.add_alarm(7, 0, "", None, false, true).unwrap();

        start(&st);
        let p = st.prefs.snapshot();
        assert!(p.dnd && p.bedtime && bus.dnd());
        assert!(st.settings.snapshot().night_mode);
        assert_eq!(web_api::current_sleep_sound(&st), "ocean");
        let evs: Vec<Event> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(
            evs.iter()
                .any(|e| matches!(e, Event::Toast(t) if t.starts_with("Bedtime · alarm at"))),
            "{evs:?}"
        );
        // Interruptions stay away while it is on.
        bus.emit(Event::HealthNudge("Stand up".into()));
        assert!(rx.try_recv().is_err());

        spawn(st.clone(), &tokio::runtime::Handle::current());
        tokio::task::yield_now().await;
        bus.emit(Event::AlarmDismissed);
        for _ in 0..50 {
            if !st.prefs.snapshot().bedtime {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let p = st.prefs.snapshot();
        assert!(!p.dnd && !p.bedtime && !bus.dnd());
        assert!(!st.settings.snapshot().night_mode);
        assert_eq!(web_api::current_sleep_sound(&st), "");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
