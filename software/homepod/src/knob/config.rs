//! `[knob]` config section: pins, step size, direction and long-press time.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct KnobConfig {
    pub enabled: bool,
    pub clk_gpio: u32,
    pub dt_gpio: u32,
    pub sw_gpio: u32,
    /// Volume change per detent, in percent.
    pub step_pct: u32,
    /// Swap the turning direction.
    pub invert: bool,
    pub long_press_ms: u64,
}

impl Default for KnobConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            clk_gpio: 23,
            dt_gpio: 24,
            sw_gpio: 25,
            step_pct: 4,
            invert: false,
            long_press_ms: 700,
        }
    }
}
