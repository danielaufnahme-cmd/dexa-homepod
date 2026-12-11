//! Camera vision, face recognition, ambient auto-dimming, QR codes, and custom gesture mapper.
//!
//! Spawns `software/vision/vision.py` (OpenCV + YuNet/SFace + MediaPipe Hands) as a JSON-lines
//! sidecar. Gracefully idles if no camera or OpenCV is present (e.g. on desktop dev).

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::bus::Bus;

mod camera;
mod events;
mod face_check;
mod faces;
mod gestures;
mod service;
mod settings;
mod sidecar;

pub use face_check::{check_face, FaceCheck};
pub use faces::is_safe_file_name;
pub use gestures::{dispatch_gesture_action, start_finger_timer};
pub use settings::{settings_event, RegisteredFace, VisionPatch, VisionSettings};
pub use sidecar::spawn;

pub(super) const MIN_FACE_SIDE: u32 = 64;
pub(super) const MAX_FACE_SIDE: u32 = 640;
pub(super) const MAX_NAME_CHARS: usize = 40;
/// A camera frame older than this is not a live capture any more.
pub(super) const MAX_CAMERA_FRAME_AGE: Duration = Duration::from_secs(15);

/// Face ID, camera and gesture state; its methods live in `service`, `faces` and `camera`.
pub struct VisionService {
    bus: Bus,
    state_path: PathBuf,
    snapshot_path: PathBuf,
    faces_dir: PathBuf,
    inner: Mutex<VisionSettings>,
    last_face_name: Mutex<Option<(String, Instant)>>,
    last_greeting: Mutex<Option<Instant>>,
    last_announced: Mutex<Option<(String, Instant)>>,
    vision_dir: PathBuf,
}

#[cfg(test)]
mod tests;
