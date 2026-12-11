//! Travel mode: reversible battery saver (radios, LEDs, screen, CPU cap).

use super::config::TravelModeConfig;
use super::flags::{travel_mode, TRAVEL_ON};
use crate::bus::{Command, Event};
use crate::services::ServiceState;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// What travel mode changed, so it can be put back (also after a restart).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TravelSaved {
    pub on: bool,
    pub brightness: Option<f32>,
    pub vision_enabled: Option<bool>,
    pub governor: Option<String>,
    pub max_khz: Option<String>,
}

pub(super) fn cpu_dirs(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.starts_with("cpu") && n[3..].chars().all(|c| c.is_ascii_digit()) && n.len() > 3
            })
        })
        .map(|p| p.join("cpufreq"))
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

/// Cap the CPU: governor and `scaling_max_freq` of every core. `root` is `/sys/devices/system/cpu`.
/// Remembers the old values in `saved`. Returns false when there is no cpufreq (desktop VM, no permission).
pub fn cpu_cap(root: &Path, cfg: &TravelModeConfig, saved: &mut TravelSaved) -> bool {
    let dirs = cpu_dirs(root);
    let Some(first) = dirs.first() else {
        return false;
    };
    if saved.governor.is_none() {
        saved.governor = std::fs::read_to_string(first.join("scaling_governor"))
            .ok()
            .map(|s| s.trim().to_owned());
        saved.max_khz = std::fs::read_to_string(first.join("scaling_max_freq"))
            .ok()
            .map(|s| s.trim().to_owned());
    }
    let mut ok = false;
    for d in &dirs {
        ok |= std::fs::write(d.join("scaling_governor"), &cfg.governor).is_ok();
        ok |= std::fs::write(d.join("scaling_max_freq"), cfg.max_khz.to_string()).is_ok();
    }
    ok
}

/// Undo [`cpu_cap`].
pub fn cpu_uncap(root: &Path, saved: &TravelSaved) {
    for d in cpu_dirs(root) {
        if let Some(g) = &saved.governor {
            let _ = std::fs::write(d.join("scaling_governor"), g);
        }
        if let Some(f) = &saved.max_khz {
            let _ = std::fs::write(d.join("scaling_max_freq"), f);
        }
    }
}

pub(super) fn travel_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state").join("travel_mode.json")
}

pub fn load_travel(data_dir: &Path) -> TravelSaved {
    std::fs::read_to_string(travel_path(data_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub(super) fn save_travel(data_dir: &Path, saved: &TravelSaved) {
    let path = travel_path(data_dir);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string(saved) {
        let _ = std::fs::write(path, json);
    }
}

/// Switch travel mode. `cpu_root` is `/sys/devices/system/cpu` (a temp dir in tests).
pub async fn set_travel_mode(st: &Arc<ServiceState>, on: bool, cpu_root: &Path) {
    let cfg: TravelModeConfig = st.config.section("travel_mode");
    let mut saved = load_travel(&st.data_dir);
    if on == saved.on && on == travel_mode() {
        return;
    }
    if on {
        saved.on = true;
        saved.brightness = Some(st.settings.snapshot().ui.brightness);
        saved.vision_enabled = Some(st.vision.snapshot().enabled);
        cpu_cap(cpu_root, &cfg, &mut saved);
        save_travel(&st.data_dir, &saved);
        TRAVEL_ON.store(true, Ordering::Relaxed);
        let _ = st.vision.apply_patch(crate::services::vision::VisionPatch {
            enabled: Some(false),
            ..Default::default()
        });
        st.vision.set_gate(true);
        st.radar.set_suspended(true);
        st.net.stop_hotspot().await;
        st.bus
            .send(Command::SetBrightness(cfg.brightness.clamp(0.05, 1.0)));
        st.bus.emit(Event::Toast("Travel mode on".into()));
    } else {
        TRAVEL_ON.store(false, Ordering::Relaxed);
        cpu_uncap(cpu_root, &saved);
        if saved.vision_enabled == Some(true) {
            let _ = st.vision.apply_patch(crate::services::vision::VisionPatch {
                enabled: Some(true),
                ..Default::default()
            });
        }
        st.vision.set_gate(false);
        st.radar.set_suspended(false);
        if let Some(b) = saved.brightness {
            st.bus.send(Command::SetBrightness(b));
        }
        save_travel(&st.data_dir, &TravelSaved::default());
        st.bus.emit(Event::Toast("Travel mode off".into()));
    }
    st.bus.emit(Event::TravelMode(on));
}
