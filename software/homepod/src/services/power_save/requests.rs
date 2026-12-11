//! What the other services ask of power saving (camera gate, Bluetooth reconnect).

use super::*;

pub(super) static FROZEN: AtomicBool = AtomicBool::new(false);
pub(super) static DESK_SERVICES: AtomicBool = AtomicBool::new(true);
pub(super) static POLL_S: AtomicU64 = AtomicU64::new(0);
pub(super) static LLM_UNLOAD_S: AtomicU64 = AtomicU64::new(u64::MAX);
pub(super) static LEDS_ON: AtomicBool = AtomicBool::new(true);
pub(super) static RENDER_SUSPENDED: AtomicBool = AtomicBool::new(false);
pub(super) static CAMERA_GATED: AtomicBool = AtomicBool::new(false);
/// Fan held at 0 RPM below this many tenths of a degree (0 = normal curve).
pub(super) static FAN_ZERO_BELOW_DC: AtomicU32 = AtomicU32::new(0);
pub(super) static BT_AUTO_RECONNECT: AtomicBool = AtomicBool::new(true);
/// Brightness range in percent packed as `lo << 8 | hi` (0 = none).
pub(super) static BRIGHTNESS_RANGE: AtomicU32 = AtomicU32::new(0);
pub(super) static SCREEN_SLEEP_S: AtomicU32 = AtomicU32::new(0);

pub(super) fn publish(p: &Plan) {
    FROZEN.store(p.background_frozen, Ordering::Relaxed);
    DESK_SERVICES.store(p.desk_services, Ordering::Relaxed);
    POLL_S.store(p.poll_s.unwrap_or(0), Ordering::Relaxed);
    LLM_UNLOAD_S.store(p.llm_unload_s, Ordering::Relaxed);
    LEDS_ON.store(p.leds_on, Ordering::Relaxed);
    RENDER_SUSPENDED.store(p.render_suspended, Ordering::Relaxed);
    CAMERA_GATED.store(p.camera == Camera::Gated, Ordering::Relaxed);
    FAN_ZERO_BELOW_DC.store(
        p.fan_zero_below_c.map_or(0, |t| (t * 10.0) as u32),
        Ordering::Relaxed,
    );
    BT_AUTO_RECONNECT.store(p.bluetooth_auto_reconnect, Ordering::Relaxed);
    BRIGHTNESS_RANGE.store(
        p.brightness
            .map_or(0, |(lo, hi)| (lo as u32) << 8 | hi as u32),
        Ordering::Relaxed,
    );
    SCREEN_SLEEP_S.store(p.screen_sleep_s.unwrap_or(0), Ordering::Relaxed);
}

/// Background jobs (mail, weather, stocks, price watch, watchdog, calendar sync) must not run now.
pub fn frozen() -> bool {
    FROZEN.load(Ordering::Relaxed)
}

/// Desk-only services may run (false in the carry modes).
pub fn desk_services() -> bool {
    DESK_SERVICES.load(Ordering::Relaxed)
}

/// How long a polling loop should wait: its own pace on wall power, never faster than the battery pace on battery.
pub fn poll_delay(normal: Duration) -> Duration {
    normal.max(Duration::from_secs(POLL_S.load(Ordering::Relaxed)))
}

/// Sleep one polling period: the loop's own pace on wall power, the slower battery pace on battery, and for as long
/// as background jobs are frozen (School Carry Mode).
pub async fn poll_sleep(normal: Duration) {
    tokio::time::sleep(poll_delay(normal)).await;
    while frozen() {
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

/// The same for desk-only jobs (server watchdog, price checks): they also wait while a carry mode is on.
pub async fn desk_sleep(normal: Duration) {
    tokio::time::sleep(normal).await;
    while frozen() || !desk_services() {
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

/// Idle seconds after which the local model is unloaded (`u64::MAX` = its own setting).
pub fn llm_unload_secs() -> u64 {
    LLM_UNLOAD_S.load(Ordering::Relaxed)
}

pub fn leds_on() -> bool {
    LEDS_ON.load(Ordering::Relaxed)
}

/// The UI skips its periodic work while this is on and the screen is off.
pub fn render_suspended() -> bool {
    RENDER_SUSPENDED.load(Ordering::Relaxed)
}

/// On battery the camera sleeps unless the radar asks for a short look.
#[cfg(test)]
pub fn camera_gated() -> bool {
    CAMERA_GATED.load(Ordering::Relaxed)
}

/// The fan must stay at 0 RPM below this temperature right now (`None` = normal rules).
pub fn fan_zero_below() -> Option<f32> {
    match FAN_ZERO_BELOW_DC.load(Ordering::Relaxed) {
        0 => None,
        dc => Some(dc as f32 / 10.0),
    }
}

/// May Bluetooth devices be reconnected automatically? Never in a carry mode.
#[cfg(test)]
pub fn bluetooth_auto_reconnect() -> bool {
    BT_AUTO_RECONNECT.load(Ordering::Relaxed)
}

/// The brightness range of the present plan.
pub fn brightness_range() -> Option<(u8, u8)> {
    match BRIGHTNESS_RANGE.load(Ordering::Relaxed) {
        0 => None,
        v => Some(((v >> 8) as u8, (v & 0xff) as u8)),
    }
}

/// Screen auto-sleep of the present plan in seconds (0 = the display mode's own rule).
pub fn screen_sleep_secs() -> u32 {
    SCREEN_SLEEP_S.load(Ordering::Relaxed)
}
