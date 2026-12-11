//! Pushing the current state of every service to the UI, and the sleep-sound event watcher.

use super::mirror::MIRROR_ON;
use super::*;
use crate::bus::Bus;

/// Send the current state of every service to whoever is listening (start-up and `Command::UiReady`).
pub fn emit_state(st: &ServiceState) {
    use crate::bus::Event;
    st.settings.emit_all();
    st.vision.emit_settings();
    st.timers.emit_timers();
    st.timers.emit_alarms();
    st.bus.emit(Event::Volume(st.music.current_volume()));
    st.prefs.emit();
    st.power.emit();
    st.net.emit();
    st.bus
        .emit(Event::SleepSound(web_api::current_sleep_sound(st)));
    st.frame.emit();
    st.meetings.emit_state();
    st.bus.emit(Event::MeetingList(st.meetings.list("")));
    st.packages.emit();
    st.travel.emit();
    st.study.emit();
    st.radar.emit();
    st.slides.emit();
    st.daily.emit_state();
    toolhub::emit_state(st);
    st.bus.emit(Event::TravelMode(guards::travel_mode()));
    st.bus.emit(Event::Mirror {
        on: MIRROR_ON.load(std::sync::atomic::Ordering::Relaxed),
        frame_path: st.vision.live_frame_path().to_string_lossy().into_owned(),
    });
}

/// `Event::SleepSound` follows what is playing: a sleep loop or anything else (#4).
pub(super) fn spawn_sleep_sound_watch(bus: Bus, rt: &tokio::runtime::Handle) {
    let mut rx = bus.subscribe();
    rt.spawn(async move {
        let mut last = String::new();
        loop {
            match rx.recv().await {
                Ok(crate::bus::Event::NowPlaying(track)) => {
                    let kind = track
                        .and_then(|t| t.id.strip_prefix("sleep:").map(str::to_owned))
                        .unwrap_or_default();
                    if kind != last {
                        last = kind.clone();
                        bus.emit(crate::bus::Event::SleepSound(kind));
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}
