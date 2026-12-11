//! Gesture actions: the finger-count timer and the user's gesture map (photo, timer, music, ...).

use std::sync::Arc;

use crate::bus::{Bus, Command, Event};
use crate::services::ServiceState;

/// #14 Quick finger-count timer: n raised fingers = an n-minute countdown.
pub fn start_finger_timer(st: &Arc<ServiceState>, count: u32) {
    if !(1..=5).contains(&count) {
        return;
    }
    let label = format!("{count} min");
    match st.timers.add_timer(count as u64 * 60, &label) {
        Ok(_) => {
            st.bus.emit(Event::WakeScreen);
            st.bus
                .emit(Event::Toast(format!("{count}-minute timer started")));
            st.bus
                .send(Command::Speak(format!("{count} minute timer started.")));
        }
        Err(e) => tracing::warn!("finger timer failed: {e}"),
    }
}

/// Run the action mapped to a gesture (`photo_path` is where a photo goes).
pub fn dispatch_gesture_action(action: &str, photo_path: &str, bus: &Bus, st: &Arc<ServiceState>) {
    match action {
        "music_toggle_play" => {
            bus.send(Command::MusicTogglePlay);
            bus.emit(Event::Toast("Playback toggled".into()));
        }
        "music_next" => {
            bus.send(Command::MusicNext);
            bus.emit(Event::Toast("Next track".into()));
        }
        "music_prev" => {
            bus.send(Command::MusicPrev);
            bus.emit(Event::Toast("Previous track".into()));
        }
        "volume_up" => bus.send(Command::VolumeDelta(0.10)),
        "volume_down" => bus.send(Command::VolumeDelta(-0.10)),
        "music_toggle_favorite" => bus.send(Command::MusicToggleFavorite),
        "photo_preview" => {
            if !photo_path.is_empty() {
                bus.emit(Event::WakeScreen);
                bus.emit(Event::PhotoPreview {
                    path: photo_path.to_owned(),
                });
            }
        }
        "greet_voice" => {
            let reply = match st.vision.recent_face_name() {
                Some(name) => format!("Hello, {name}!"),
                None => "Hello, how can I help you?".into(),
            };
            bus.send(Command::Speak(reply));
        }
        "silent_wake" => bus.send(Command::StartListeningSilent),
        "toggle_meeting_recording" => bus.send(Command::ToggleMeetingRecording),
        "toggle_night_mode" => {
            let on = !st.settings.snapshot().night_mode;
            bus.send(Command::SetNightMode(on));
        }
        _ => {}
    }
}
