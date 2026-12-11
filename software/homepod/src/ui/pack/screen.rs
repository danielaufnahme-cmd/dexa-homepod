//! Screen size and UI scale: the `[display]` config, `HOMEPOD_SCREEN` parsing and the Slint scale factor.

use std::sync::atomic::{AtomicU32, Ordering};

use serde::Deserialize;

use crate::config::Config;

/// The UI is laid out 400 logical px tall; the width follows the screen.
pub const LOGICAL_HEIGHT: f32 = 400.0;
/// Official 7" Touch Display 2 in landscape (scale 1.8: 711x400 logical).
pub const DEFAULT_SCREEN: (u32, u32) = (1280, 720);
/// Sizes rendered by `--render-screenshots` (the device first, then the older 5" and 3.5" panels).
pub const SCREENSHOT_SIZES: [(u32, u32); 3] = [(1280, 720), (800, 480), (480, 320)];

/// `[display]` section in config.toml (0 = not set).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct DisplayConfig {
    pub width: u32,
    pub height: u32,
}

fn sane_screen(w: u32, h: u32) -> Option<(u32, u32)> {
    ((320..=4096).contains(&w) && (240..=2160).contains(&h)).then_some((w, h))
}

/// Parse `"800x480"` (also `800X480`, `800*480`).
pub fn parse_screen(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.trim().split_once(['x', 'X', '*'])?;
    sane_screen(w.trim().parse().ok()?, h.trim().parse().ok()?)
}

/// Physical screen size: env `HOMEPOD_SCREEN=WxH`, else config `[display] width/height`, else 1280x720.
pub fn screen_size(config: Option<&Config>) -> (u32, u32) {
    if let Some(size) = std::env::var("HOMEPOD_SCREEN")
        .ok()
        .as_deref()
        .and_then(parse_screen)
    {
        return size;
    }
    if let Some(cfg) = config {
        let d: DisplayConfig = cfg.section("display");
        if let Some(size) = sane_screen(d.width, d.height) {
            return size;
        }
    }
    DEFAULT_SCREEN
}

/// Scale factor that makes a screen `height_px` tall exactly 400 logical px tall.
pub fn scale_for(height_px: u32) -> f32 {
    height_px as f32 / LOGICAL_HEIGHT
}

/// Logical window size that fills a `screen` (physical px) at `scale`: `physical / scale`.
pub fn logical_window_size(screen: (u32, u32), scale: f32) -> (f32, f32) {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    (screen.0 as f32 / scale, screen.1 as f32 / scale)
}

static UI_SCALE_MILLI: AtomicU32 = AtomicU32::new(1000);

/// Remember the scale so pictures are decoded at physical pixel sizes (sharp at 1.5x).
pub fn set_ui_scale(scale: f32) {
    UI_SCALE_MILLI.store(
        (scale.clamp(0.5, 4.0) * 1000.0).round() as u32,
        Ordering::Relaxed,
    );
}

pub fn ui_scale() -> f32 {
    UI_SCALE_MILLI.load(Ordering::Relaxed) as f32 / 1000.0
}

/// A logical pixel count in physical pixels at the current scale.
pub fn px(logical: u32) -> u32 {
    ((logical as f32 * ui_scale()).round() as u32).max(1)
}

/// Tell the Slint backends (winit on a PC, linuxkms on the Pi) which scale to use, unless the user
/// already set `SLINT_SCALE_FACTOR`. Must run before the first window is created.
pub fn prepare_display_env(screen: (u32, u32)) -> f32 {
    let scale = match std::env::var("SLINT_SCALE_FACTOR")
        .ok()
        .and_then(|s| s.parse::<f32>().ok())
    {
        Some(user) if user > 0.0 => user,
        _ => {
            let scale = scale_for(screen.1);
            std::env::set_var("SLINT_SCALE_FACTOR", format!("{scale}"));
            scale
        }
    };
    set_ui_scale(scale);
    scale
}
