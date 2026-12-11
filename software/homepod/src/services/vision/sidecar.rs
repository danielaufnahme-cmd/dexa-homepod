//! Starting the camera sidecar (`vision.py`) and reading its events until it ends.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command as TokioCommand;

use crate::bus::Bus;
use crate::services::ServiceState;

use super::events::{handle_vision_event, VisionEvent};

pub(super) fn resolve_vision_script() -> Option<PathBuf> {
    let candidates = [
        PathBuf::from("vision/vision.py"),
        PathBuf::from("software/vision/vision.py"),
        PathBuf::from("../vision/vision.py"),
        PathBuf::from("/opt/homepod/vision/vision.py"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

/// Start the camera sidecar and handle its events (idles without a camera).
pub fn spawn(bus: Bus, st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        let Some(script) = resolve_vision_script() else {
            tracing::info!("vision/vision.py not found; camera sidecar disabled");
            return;
        };
        let vision_dir = st.data_dir.join("vision");
        let _ = std::fs::create_dir_all(vision_dir.join("faces"));

        loop {
            let cfg = st.vision.snapshot();
            // A class recording and both carry modes: the camera process is not running at all.
            if !cfg.enabled || !crate::services::school::camera_allowed() {
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }

            let mut child = match TokioCommand::new("python3")
                .arg(&script)
                .arg("--data-dir")
                .arg(&vision_dir)
                .arg("--models-dir")
                .arg(st.data_dir.join("models"))
                .arg("--idle-fps")
                .arg(cfg.idle_fps.to_string())
                .arg("--active-fps")
                .arg(cfg.active_fps.to_string())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
            {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("failed to spawn vision.py: {e}");
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    continue;
                }
            };

            let Some(stdout) = child.stdout.take() else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            let mut lines = BufReader::new(stdout).lines();
            let mut camera_off = false;
            loop {
                let line = tokio::select! {
                    l = lines.next_line() => l,
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {
                        if crate::services::school::camera_allowed() { continue; }
                        camera_off = true;
                        break;
                    }
                };
                let Ok(Some(line)) = line else { break };
                if let Ok(ev) = serde_json::from_str::<VisionEvent>(&line) {
                    handle_vision_event(ev, &bus, &st);
                }
            }

            if camera_off {
                tracing::info!("camera off: class recording or carry mode");
                let _ = child.kill().await;
                continue;
            }
            let _ = child.wait().await;
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}
