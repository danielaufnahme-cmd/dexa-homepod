//! The one shared chip and the helpers callers use to open input and output lines.

use std::sync::{Arc, OnceLock};

use super::flags::pick_chip;
use super::sys::{Chip, Lines};
use super::types::{Edge, Pull};

static CHIP: OnceLock<Option<Arc<Chip>>> = OnceLock::new();

/// The Pi header chip, opened once. `None` = no GPIO hardware (logged once at info level).
pub fn chip() -> Option<Arc<Chip>> {
    CHIP.get_or_init(|| {
        if std::env::var_os("HOMEPOD_NO_GPIO").is_some() {
            tracing::info!("GPIO: disabled by HOMEPOD_NO_GPIO");
            return None;
        }
        let chosen = pick_chip(&Chip::list()).and_then(|p| Chip::open_path(&p).ok());
        match chosen {
            Some(chip) => {
                tracing::info!("GPIO: using {} ({})", chip.path.display(), chip.label);
                Some(Arc::new(chip))
            }
            None => {
                tracing::info!(
                    "GPIO: no gpiochip found; hardware buttons, knob, radar and power pins are off"
                );
                None
            }
        }
    })
    .clone()
}

/// True when the GPIO chip exists (used to gate dangerous actions like power off).
pub fn available() -> bool {
    chip().is_some()
}

/// Request input lines on the shared chip. `None` = no hardware or refused (one info line, no retry).
pub fn inputs(offsets: &[u32], pull: Pull, edge: Edge, consumer: &str) -> Option<Lines> {
    let chip = chip()?;
    match chip.request_inputs(offsets, pull, edge, consumer) {
        Ok(l) => Some(l),
        Err(e) => {
            tracing::info!("GPIO input {consumer} unavailable: {e:#}");
            None
        }
    }
}

/// Request one output line on the shared chip. `None` = no hardware or refused.
pub fn output(offset: u32, initial_high: bool, consumer: &str) -> Option<Lines> {
    let chip = chip()?;
    match chip.request_output(offset, initial_high, consumer) {
        Ok(l) => Some(l),
        Err(e) => {
            tracing::info!("GPIO output {consumer} unavailable: {e:#}");
            None
        }
    }
}
