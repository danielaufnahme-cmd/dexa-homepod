//! Simulator callbacks for the settings switches: each flips the value and shows a toast.

use super::apply::trigger_toast;
use super::state::SharedSim;
use super::*;

/// Auto night, sound guard, display mode, vision and EQ switches.
pub(super) fn wire_settings(win: &MainWindow, sim: &SharedSim) {
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_auto_night(move || {
            let Some(w) = weak.upgrade() else { return };
            let next = !w.get_setting_auto_night();
            w.set_setting_auto_night(next);
            trigger_toast(
                &w,
                &sim,
                if next {
                    "Auto night: on"
                } else {
                    "Auto night: manual"
                },
            );
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_sound_guard(move || {
            let Some(w) = weak.upgrade() else { return };
            let next = !w.get_setting_sound_guard();
            w.set_setting_sound_guard(next);
            trigger_toast(
                &w,
                &sim,
                if next {
                    "Sound Guard: active"
                } else {
                    "Sound Guard: off"
                },
            );
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_set_display_mode(move |mode| {
            let Some(w) = weak.upgrade() else { return };
            if callbacks::display_mode_from_label(&mode).is_none() {
                return;
            }
            w.set_setting_display_mode(mode.clone());
            trigger_toast(&w, &sim, &format!("Screen: {mode}"));
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_vision(move |key| {
            let Some(w) = weak.upgrade() else { return };
            let msg = match key.as_str() {
                "enabled" => {
                    w.set_vision_enabled(!w.get_vision_enabled());
                    format!(
                        "Camera: {}",
                        if w.get_vision_enabled() { "on" } else { "off" }
                    )
                }
                "wake_owner_only" => {
                    w.set_vision_owner_only(!w.get_vision_owner_only());
                    format!(
                        "Face ID lock: {}",
                        if w.get_vision_owner_only() {
                            "owner only"
                        } else {
                            "anyone"
                        }
                    )
                }
                "greet_on_face" => {
                    w.set_vision_greet(!w.get_vision_greet());
                    format!(
                        "Face greeting: {}",
                        if w.get_vision_greet() { "on" } else { "off" }
                    )
                }
                "ambient_dimming" => {
                    w.set_vision_auto_dim(!w.get_vision_auto_dim());
                    format!(
                        "Auto-dim: {}",
                        if w.get_vision_auto_dim() {
                            "camera"
                        } else {
                            "manual"
                        }
                    )
                }
                "away_mode" => {
                    w.set_vision_away(!w.get_vision_away());
                    format!(
                        "Away mode: {}",
                        if w.get_vision_away() { "armed" } else { "off" }
                    )
                }
                _ => "Add users at http://homepod:8080".to_string(),
            };
            trigger_toast(&w, &sim, &msg);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_set_eq_preset(move |preset| {
            let Some(w) = weak.upgrade() else { return };
            if callbacks::eq_preset_from_label(&preset).is_none() {
                return;
            }
            w.set_setting_eq_preset(preset.clone());
            trigger_toast(&w, &sim, &format!("Audio EQ: {preset}"));
        });
    }
}
