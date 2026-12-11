//! The JSON-lines events of the camera sidecar and what each one does (greetings, QR codes, gestures, ambient light).

use std::sync::Arc;

use serde::Deserialize;

use crate::bus::{Bus, Command, Event};
use crate::services::ServiceState;

use super::*;

#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(super) enum VisionEvent {
    FaceDetected {
        #[serde(default)]
        name: String,
        known: bool,
        /// Enrolled face picture that matched (the sidecar knows files, not names).
        #[serde(default)]
        file: String,
    },
    Presence {
        detected: bool,
    },
    /// Every 30 s: is somebody at the desk? (Was read by the removed health coach; still sent by the camera, ignored.)
    PresenceBeat {},
    /// 1-5 fingers held steady right after a wake (#14).
    FingerCount {
        count: u32,
    },
    /// Every 5 s: frames per second of the camera loop (diagnostics, #25).
    Stats {
        fps: f32,
    },
    AmbientLux {
        level: f32,
    },
    Gesture {
        name: String,
        #[serde(default)]
        photo_path: String,
    },
    QrCode {
        payload: String,
    },
    MotionAway {
        photo_path: String,
    },
    /// Answer to `verify.request`: what the radar target is (`person`, `dog`, `cat`, `other`, `unknown_dark`).
    Verify {
        target: String,
        #[serde(default)]
        score: f32,
    },
}

pub(super) fn handle_vision_event(ev: VisionEvent, bus: &Bus, st: &Arc<ServiceState>) {
    let cfg = st.vision.snapshot();
    if !cfg.enabled {
        return;
    }

    match ev {
        VisionEvent::FaceDetected { name, known, file } => {
            // The sidecar reports which enrolled picture matched: turn that into the user's name.
            let name = if name.is_empty() && known {
                cfg.users
                    .iter()
                    .find(|u| u.image_file == file)
                    .map(|u| u.name.clone())
                    .unwrap_or_default()
            } else {
                name
            };
            let known = known && !name.is_empty();
            if known {
                st.vision.record_face(&name);
            }
            // The camera repeats itself every couple of seconds: announce a face once a while.
            if st.vision.should_announce(&name, known) {
                bus.emit(Event::FaceRecognized {
                    name: name.clone(),
                    known,
                });
            }
            // First-sight morning briefing (#15).
            if known && st.first_sight.claim(chrono::Local::now()) {
                let (st2, who) = (st.clone(), name.clone());
                st.rt.spawn(async move {
                    crate::services::briefing::run_first_sight(&st2, &who).await;
                });
            }

            // Only enrolled users count: owners may wake a locked screen, anyone enrolled is greeted.
            let user = if known { cfg.find_user(&name) } else { None };
            let is_owner = known && cfg.is_owner(&name);
            if !cfg.wake_owner_only || is_owner {
                bus.emit(Event::WakeScreen);
            }
            if let Some(user) = user {
                if cfg.greet_on_face && !bus.dnd() && st.vision.should_greet_now() {
                    bus.send(Command::Speak(format!("Hello, {}!", user.name)));
                }
            }
        }
        VisionEvent::Presence { detected } => {
            if detected && !cfg.wake_owner_only {
                bus.emit(Event::WakeScreen);
            }
        }
        VisionEvent::PresenceBeat { .. } => {}
        VisionEvent::FingerCount { count } => start_finger_timer(st, count),
        VisionEvent::Stats { fps } => st.diag.note_camera_fps(fps),
        VisionEvent::AmbientLux { level } => {
            st.radar.on_lux(level);
            if cfg.ambient_dimming {
                let brightness = (0.12 + level.clamp(0.0, 1.0) * 0.88).clamp(0.10, 1.0);
                bus.send(Command::SetBrightness(brightness));
            }
        }
        VisionEvent::Gesture { name, photo_path } => {
            let action = cfg
                .gesture_map
                .get(&name)
                .map(String::as_str)
                // A gesture map saved before the meeting recorder existed has no entry for it.
                .unwrap_or(if name == "meeting_toggle" {
                    "toggle_meeting_recording"
                } else {
                    "none"
                });
            dispatch_gesture_action(action, &photo_path, bus, st);
        }
        VisionEvent::QrCode { payload } => {
            let trimmed = payload.trim();
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                bus.emit(Event::Toast("QR link detected".to_string()));
                tracing::info!("QR URL scanned: {trimmed}");
            } else if trimmed.starts_with("WIFI:") {
                bus.emit(Event::Toast("Wi-Fi QR detected".into()));
            }
        }
        VisionEvent::Verify { target, score } => {
            if let Some(kind) = crate::services::radar::parse_kind(&target) {
                st.radar.on_verify(kind, score);
            }
        }
        VisionEvent::MotionAway { photo_path } => {
            if cfg.away_mode {
                bus.emit(Event::SoundAlert {
                    kind: format!("Motion detected ({photo_path})"),
                    confidence: 1.0,
                });
            }
        }
    }
}
