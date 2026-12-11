//! Maps knob detents to a volume, brightness or timer change for the current mode.

use crate::bus::Command;

use super::mode::{KnobCtx, KnobMode, QUICK_TIMER_MAX_MIN};

/// What turning the knob does: commands to send and the HUD text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rotation {
    pub commands: Vec<Command>,
    pub hud: String,
    /// New volume to remember right away (the echo from the music service comes later).
    pub volume_pct: Option<f32>,
    /// New quick-timer draft (Timer mode).
    pub quick_min: Option<u32>,
}

/// Turn `steps` detents (+ clockwise) in the current mode.
pub fn rotate(ctx: &KnobCtx, steps: i32, step_pct: u32) -> Rotation {
    let mut out = Rotation::default();
    if steps == 0 {
        return out;
    }
    match ctx.mode {
        KnobMode::Volume => {
            let pct = (ctx.volume_pct + (steps * step_pct as i32) as f32)
                .clamp(0.0, 100.0)
                .round();
            out.commands.push(Command::SetVolume(pct / 100.0));
            out.hud = format!("Volume {}%", pct as u32);
            out.volume_pct = Some(pct);
        }
        KnobMode::Scroll => {
            out.commands.push(Command::KnobScroll(steps));
            out.hud = if steps > 0 {
                "Scroll down".into()
            } else {
                "Scroll up".into()
            };
        }
        KnobMode::Timer => {
            let m =
                (ctx.quick_min as i64 + steps as i64).clamp(0, QUICK_TIMER_MAX_MIN as i64) as u32;
            out.quick_min = Some(m);
            out.hud = if m == 0 {
                "Timer: turn to set minutes".into()
            } else {
                format!("Timer {m} min · click to start")
            };
        }
        KnobMode::TimerDial => {
            if ctx.timer_active {
                out.commands.push(Command::AdjustTimer {
                    delta_s: 60 * steps as i64,
                });
                out.hud = format!("Timer {:+} min", steps);
            } else {
                out.hud = "No timer running".into();
            }
        }
    }
    out
}
