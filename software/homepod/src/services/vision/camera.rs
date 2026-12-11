//! Camera frames: the latest snapshot, the live 10 fps frame and requests to the camera sidecar.

use std::path::PathBuf;
use std::time::Duration;

use super::*;

impl VisionService {
    /// The latest camera frame, only if the camera wrote it just now.
    pub fn fresh_camera_frame(&self) -> Option<Vec<u8>> {
        let age = std::fs::metadata(&self.snapshot_path)
            .ok()?
            .modified()
            .ok()?
            .elapsed()
            .ok()?;
        if age > MAX_CAMERA_FRAME_AGE {
            return None;
        }
        std::fs::read(&self.snapshot_path).ok()
    }

    /// Ask the camera sidecar for something by touching `<vision dir>/<name>.request`:
    /// `live` (10 fps `live.jpg`), `hires` (one full-resolution frame), `fingers`, `facefast`.
    pub fn request(&self, name: &str) {
        let _ = std::fs::create_dir_all(&self.vision_dir);
        let _ = std::fs::write(self.vision_dir.join(format!("{name}.request")), b"");
    }

    /// Camera power gate: while `camera.sleep` exists the sidecar skips all heavy computer vision and
    /// only wakes for a `verify` request (radar sees nobody, or only a pet).
    pub fn set_gate(&self, asleep: bool) {
        let flag = self.vision_dir.join("camera.sleep");
        if asleep {
            let _ = std::fs::create_dir_all(&self.vision_dir);
            let _ = std::fs::write(flag, b"");
        } else {
            let _ = std::fs::remove_file(flag);
        }
    }

    /// Where the sidecar writes the 10 fps frames while `live` is requested.
    pub fn live_frame_path(&self) -> PathBuf {
        self.vision_dir.join("live.jpg")
    }

    /// The newest live frame if it is really live (written within the last 3 s).
    pub fn live_frame(&self) -> Option<Vec<u8>> {
        let path = self.live_frame_path();
        let age = std::fs::metadata(&path)
            .ok()?
            .modified()
            .ok()?
            .elapsed()
            .ok()?;
        (age < Duration::from_secs(3))
            .then(|| std::fs::read(&path).ok())
            .flatten()
    }

    /// One full-resolution camera frame (document scan). Waits up to 3 s for the
    /// sidecar; falls back to the small preview frame if only that is there.
    pub async fn capture_hires(&self) -> Option<PathBuf> {
        let asked = std::time::SystemTime::now();
        self.request("hires");
        let hires = self.vision_dir.join("hires.jpg");
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let fresh = std::fs::metadata(&hires)
                .ok()
                .and_then(|m| m.modified().ok())
                .is_some_and(|t| t >= asked);
            if fresh {
                return Some(hires);
            }
        }
        let age = std::fs::metadata(&self.snapshot_path)
            .ok()?
            .modified()
            .ok()?
            .elapsed()
            .ok()?;
        (age <= MAX_CAMERA_FRAME_AGE).then(|| self.snapshot_path.clone())
    }
}
