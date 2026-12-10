//! Playback speed 0.75x to 2.0x (steps of 0.05, pitch kept) for speech: meeting playback, podcasts, audiobooks.
//!
//! Also here: `Command::SetSummaryLanguage` (the summary language default is a meeting setting kept by `meetings`).
//!
//! The speed is a setting (`Command::SetPlaybackSpeed`, `PlaybackSpeedDelta`, `Event::PlaybackSpeed`, kept in
//! `<data_dir>/state/playback_speed.toml`). The time stretching itself is `services::stretch`, applied where this
//! app holds the audio (the meeting playback endpoint). `vendor/player` has no tempo control, so songs from the
//! music player are NOT sped up (see the report).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::bus::{Command, Event};
use crate::services::stretch::{clamp_speed, step_speed};
use crate::services::ServiceState;

static SPEED_BITS: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    speed: Option<f32>,
}

pub fn current() -> f32 {
    f32::from_bits(SPEED_BITS.load(Ordering::Relaxed))
}

fn store(v: f32) -> f32 {
    let v = clamp_speed(v);
    SPEED_BITS.store(v.to_bits(), Ordering::Relaxed);
    geonix_player::set_music_speed(v);
    let _ = crate::config::save_state("playback_speed", &Saved { speed: Some(v) });
    v
}

pub fn set(speed: f32) -> f32 {
    store(speed)
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let saved: Saved = crate::config::load_state("playback_speed");
    if let Some(s) = saved.speed {
        SPEED_BITS.store(clamp_speed(s).to_bits(), Ordering::Relaxed);
        geonix_player::set_music_speed(clamp_speed(s));
    }
    st.bus.emit(Event::PlaybackSpeed(current()));
    st.bus.emit(Event::SummaryLanguage {
        default: st.meetings.settings().summary_language,
    });
    let mut cmds = st.bus.subscribe_commands();
    rt.spawn(async move {
        while let Ok(c) = cmds.recv().await {
            match c {
                Command::SetPlaybackSpeed(v) => st.bus.emit(Event::PlaybackSpeed(store(v))),
                Command::PlaybackSpeedDelta(steps) => st
                    .bus
                    .emit(Event::PlaybackSpeed(store(step_speed(current(), steps)))),
                Command::SetSummaryLanguage(l) => match st.meetings.set_default_language(&l) {
                    Ok(s) => st.bus.emit(Event::SummaryLanguage {
                        default: s.summary_language,
                    }),
                    Err(e) => st.bus.emit(Event::Toast(e.to_string())),
                },
                Command::UiReady => {
                    st.bus.emit(Event::PlaybackSpeed(current()));
                    st.bus.emit(Event::SummaryLanguage {
                        default: st.meetings.settings().summary_language,
                    });
                }
                _ => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn music_speed_follows_setting() {
        super::set(1.5);
        assert_eq!(geonix_player::music_speed(), 1.5);
        super::set(1.0);
        assert_eq!(geonix_player::music_speed(), 1.0);
    }
}
