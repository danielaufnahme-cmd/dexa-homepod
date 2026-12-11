//! Adaptive battery saver and the POWER button.
//!
//! One pure function, [`plan`], turns "what is going on" ([`Inputs`]: wall power or battery, a carry mode, a class
//! recording, the mute) into "what every part should be doing" ([`Plan`]). [`diff`] turns two plans into the few
//! [`Action`]s that change the machine; the service runs them. Nothing here ever lowers the display refresh rate:
//! the screen is 60 Hz in every plan ([`REFRESH_HZ`]); battery is saved with brightness, a short screen sleep, the CPU cap
//! and by switching unused parts off.
//!
//! Root-only switches (CPU governor, radios, ports, LEDs, power off) go through `/usr/local/bin/homepod-power`
//! (`deploy/power.sh`), which the service may run through `sudo -n` with a closed list of arguments. On a development PC
//! (no `pi` feature) the actions are only logged.
//!
//! POWER (`GPIO 17`): one click = standby (screen off; POWER or the knob wakes it). Hold = a big 3 → 2 → 1 → 0 on the
//! screen; let go early and nothing happens, hold to 0 and the device syncs and powers off ([`PowerButton`]).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::school::{self, CarryKind};
use super::ServiceState;
use crate::bus::{Bus, Command, Event, PowerInfo};

mod actions;
mod plan;
mod power_button;
mod requests;
mod service;

pub use self::actions::*;
pub use self::plan::*;
pub use self::power_button::*;
pub use self::requests::*;
pub use self::service::*;

/// The display refresh rate. Never anything else.
pub const REFRESH_HZ: u32 = 60;
pub const HELPER_BIN: &str = "/usr/local/bin/homepod-power";

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PowerSaveConfig {
    pub enabled: bool,
    /// Indoor brightness on battery, percent (the user's brightness is kept inside this range).
    pub battery_brightness_min: u8,
    pub battery_brightness_max: u8,
    /// Screen auto-sleep on battery, seconds (20–30).
    pub screen_sleep_secs: u32,
    /// Fan PWM stays at 0 below this on battery (60–65 °C).
    pub fan_off_below_c: f32,
    /// Unload the local 2B / 3B model after this long idle on battery.
    pub llm_unload_secs: u64,
    /// Mail, weather, stocks and watchdog polling on battery (300–600 s).
    pub poll_secs: u64,
    /// Switch idle USB-A ports off on battery.
    pub usb_idle_off: bool,
    pub leds_off_on_battery: bool,
    pub wifi_iface: String,
}

impl Default for PowerSaveConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            battery_brightness_min: 25,
            battery_brightness_max: 40,
            screen_sleep_secs: 25,
            fan_off_below_c: 62.0,
            llm_unload_secs: 120,
            poll_secs: 480,
            usb_idle_off: true,
            leds_off_on_battery: true,
            wifi_iface: "wlan0".into(),
        }
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let pcfg: super::power::PowerConfig = st.config.section("power");
    let mut events = st.bus.subscribe();
    let mut commands = st.bus.subscribe_commands();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let pins = Pins {
            amp: (pcfg.amp_mute_gpio != 0).then(|| crate::gpio::output(pcfg.amp_mute_gpio, pcfg.amp_mute_active_low, "homepod-amp")).flatten(),
            amp_active_low: pcfg.amp_mute_active_low,
            radar: (pcfg.radar_power_gpio != 0).then(|| crate::gpio::output(pcfg.radar_power_gpio, true, "homepod-radar-power")).flatten(),
        };
        let mut power = PowerInfo::default();
        let mut bt = false;
        let mut ringing = false;
        let mut button = PowerButton::default();
        let mut level = false;
        let mut slow = tokio::time::interval(Duration::from_secs(5));
        let mut fast = tokio::time::interval(Duration::from_millis(50));
        loop {
            let mut replan = false;
            tokio::select! {
                _ = slow.tick() => replan = true,
                _ = fast.tick(), if button.active() => {
                    if let Some(evt) = button.update(level, Instant::now()) {
                        handle_power_evt(&st.bus, evt, ringing);
                    }
                }
                ev = events.recv() => match ev {
                    Ok(Event::Power(p)) => { power = p; replan = true; }
                    Ok(Event::Bluetooth { connected }) => { bt = connected.is_some(); replan = true; }
                    Ok(Event::Ringing(r)) => ringing = r.is_some(),
                    Ok(Event::Lecture(_)) | Ok(Event::Carry(_)) | Ok(Event::School(_)) | Ok(Event::Standby(_)) => replan = true,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                cmd = commands.recv() => match cmd {
                    Ok(Command::PowerButton(down)) => {
                        level = down;
                        if let Some(evt) = button.update(level, Instant::now()) {
                            handle_power_evt(&st.bus, evt, ringing);
                        }
                    }
                    Ok(Command::Standby(on)) => {
                        school::set_standby(on);
                        if on {
                            school::request_sleep();
                            st.music.pause_for_mute();
                        }
                        st.bus.emit(Event::Standby(on));
                        replan = true;
                    }
                    Ok(Command::Quit) => break,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
            if !replan {
                continue;
            }
            let next = plan(&st.power_save.cfg, &inputs_now(&st, &power, st.carry.hdmi_connected(), bt));
            let old = st.power_save.plan();
            if old.as_ref() == Some(&next) {
                continue;
            }
            publish(&next);
            *st.power_save.plan.lock().unwrap() = Some(next);
            for a in diff(old.as_ref(), &next) {
                run_action(&st, &pins, a).await;
            }
            // The radar's camera gate: asleep on battery, awake again on wall power.
            if old.map(|o| o.camera) != Some(next.camera) {
                match next.camera {
                    Camera::Gated => st.vision.set_gate(true),
                    Camera::Normal => st.vision.set_gate(false),
                    Camera::Off => {}
                }
            }
            if !next.music_allowed {
                st.music.pause_for_mute();
            }
        }
    });
}

#[cfg(test)]
mod tests;
