//! Background loops of the timer service: the Face ID reminder listener, the gentle alarm ramp and the 1 s tick.

use std::sync::Arc;

use chrono::{Local, Timelike};

use super::*;
use crate::bus::Event;
use crate::services::ServiceState;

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

/// Start the once-a-second loop that runs timers, alarms and reminders.
pub fn spawn_tick(state: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(1));
        let mut last_auto_night: Option<bool> = None;

        loop {
            ticker.tick().await;
            let now = Local::now();
            let briefings = state.timers.tick_at(now);
            if let Some(alarm) = state.timers.take_fired_alarm() {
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

            for _ in 0..briefings {
                let st = state.clone();
                tokio::spawn(async move {
                    let _ = crate::services::briefing::run_morning_briefing(&st, true).await;
                });
            }
        }
    });
}
