//! Looking for a face in an uploaded image with the camera sidecar's detector.

use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command as TokioCommand;

use super::faces::next_id_suffix;
use super::sidecar::resolve_vision_script;

/// Result of looking for a face in an image with the camera sidecar's detector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceCheck {
    Found,
    NotFound,
    /// No detector on this machine (OpenCV missing): the image could not be checked.
    Unavailable,
}

/// Ask `vision.py --check-face` whether the image shows a face.
pub async fn check_face(image_bytes: &[u8], scratch_dir: &std::path::Path) -> FaceCheck {
    let Some(script) = resolve_vision_script() else {
        return FaceCheck::Unavailable;
    };
    let _ = tokio::fs::create_dir_all(scratch_dir).await;
    let tmp = scratch_dir.join(format!("enroll-check-{}.img", next_id_suffix()));
    if tokio::fs::write(&tmp, image_bytes).await.is_err() {
        return FaceCheck::Unavailable;
    }
    let run = TokioCommand::new("python3")
        .arg(&script)
        .arg("--check-face")
        .arg(&tmp)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status();
    let result = match tokio::time::timeout(Duration::from_secs(12), run).await {
        Ok(Ok(status)) => match status.code() {
            Some(0) => FaceCheck::Found,
            Some(1) => FaceCheck::NotFound,
            _ => FaceCheck::Unavailable,
        },
        _ => FaceCheck::Unavailable,
    };
    let _ = tokio::fs::remove_file(&tmp).await;
    result
}
