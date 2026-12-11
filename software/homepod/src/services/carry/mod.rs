//! School Carry Mode and Carry Mode: two one-tap tiles in the Tools tab.
//!
//! * **School Carry Mode** — alive in the school bag, doing nothing: screen off at once, speaker and amplifier off, mic,
//!   camera, radar and LEDs off, radios blocked (or low-power Wi-Fi with `keep_wifi_powersave`), ports off, background
//!   jobs frozen, CPU capped at 1.0 GHz. One knob click wakes the screen at 30 % (60 Hz, as always) for the Study Hub;
//!   it sleeps again after 15–20 s. A zipped bag gets hot: at 68 °C the device syncs and powers off; it also powers off
//!   after `carry_auto_off_hours`. A double click of the knob does nothing here: "❓ Confused Here" exists only while a
//!   class recording runs.
//! * **Carry Mode** — travel (car, train, hotel): speaker and media stay ready. Bag-lock when the screen sleeps, live
//!   battery countdown, pre-trip 100 % charge, power-bank widget with the 20 % cut, hot-car guard (warn 62 °C, power off
//!   68 °C), deep off, the Car Dashboard (ONLY when its button in Tools is pressed), screen-off audio, sunlight boost,
//!   offline-first, travel cinema, iPhone USB tethering, hotel Ethernet → private Wi-Fi, captive-portal helper, desk-only
//!   services paused, external monitor picker, privacy lock, offline trip card, and "Welcome Home" auto-exit.
//!   Bluetooth is never reconnected automatically: the user connects it by hand.
//!
//! What the machine does in each mode is decided by `power_save::plan`; this module owns the mode itself, its switches,
//! the guards (thermal, auto-off, USB cut, welcome home) and the view for the tiles. All decisions are pure functions.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::school::{self, CarryKind};
use super::schooltypes::{CarryView, Phrase, TripCard};
use super::ServiceState;
use crate::bus::{Bus, Command, Event, PowerInfo};
use crate::config::Config;

mod flags;
mod rules;
mod runtime;
mod service;

pub use self::flags::*;
pub use self::rules::*;
use self::runtime::*;
pub use self::service::*;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CarryConfig {
    /// School carry: keep low-power Wi-Fi instead of blocking every radio (typed questions and Matrix still arrive).
    pub keep_wifi_powersave: bool,
    /// School carry: take CPU cores 2–3 offline (they are back in well under 50 ms on wake).
    pub offline_cores: bool,
    /// School carry: power off after this many hours (0 = never).
    pub carry_auto_off_hours: u32,
    /// School carry: leave the mode when wall power is back (at home).
    pub school_auto_exit_on_wall_power: bool,
    /// Brightness of the knob wake-up in percent, and how long the screen stays awake.
    pub wake_brightness_pct: u8,
    pub wake_idle_secs: u32,
    /// Side buttons need this long a hold while the screen is off.
    pub button_hold_ms: u64,
    pub thermal_warn_c: f32,
    pub thermal_off_c: f32,
    /// Phone charging stops at this battery level.
    pub usb_cut_percent: f32,
    /// Battery health limit at home, percent.
    pub charge_limit_pct: u32,
    /// Sunlight boost brightness, percent (90–100).
    pub sun_boost_pct: u8,
    /// Wi-Fi names that mean "home".
    pub home_ssids: Vec<String>,
    /// Default gateway on Ethernet that means "home" ("" = Ethernet never counts).
    pub home_gateway: String,
    /// Hotel router: also route through the Tailscale exit node.
    pub hotel_exit_node: bool,
    pub trip: TripConfig,
}

impl Default for CarryConfig {
    fn default() -> Self {
        Self {
            keep_wifi_powersave: false,
            offline_cores: false,
            carry_auto_off_hours: 4,
            school_auto_exit_on_wall_power: true,
            wake_brightness_pct: 30,
            wake_idle_secs: 18,
            button_hold_ms: 1500,
            thermal_warn_c: 62.0,
            thermal_off_c: 68.0,
            usb_cut_percent: 20.0,
            charge_limit_pct: 80,
            sun_boost_pct: 95,
            home_ssids: Vec::new(),
            home_gateway: String::new(),
            hotel_exit_node: false,
            trip: TripConfig::default(),
        }
    }
}

/// `[carry.trip]`: the offline trip card.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TripConfig {
    pub hotel_name: String,
    pub hotel_address: String,
    /// Flight / train lines, e.g. `"FR1234 PRG → AGP 14 Dec 06:40, seat 12A"`.
    pub bookings: Vec<String>,
    /// Extra numbers as `"Label: number"`.
    pub emergency: Vec<String>,
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut events = st.bus.subscribe();
    let mut commands = st.bus.subscribe_commands();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        // A mode that was on before a restart stays on; the pre-trip limit too.
        let f = st.carry.flags();
        if f.pretrip_charge {
            super::power::set_charge_limit(100);
        } else {
            super::power::set_charge_limit(st.carry.cfg.charge_limit_pct);
        }
        if f.mode != CarryKind::Off {
            tracing::info!("carry: {} mode was on: staying in it", f.mode.as_str());
            if f.mode == CarryKind::School {
                school::request_sleep();
            }
            st.carry.emit();
        }
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        let mut power = PowerInfo::default();
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    let temp = super::guards::read_cpu_temp(Path::new("/sys/class/thermal"));
                    let home = home_signals(&st, &power).await;
                    let tethered = net_drivers(Path::new("/sys/class/net")).iter().any(|(_, d)| is_iphone_tether(d));
                    let hdmi = hdmi_connected_in(Path::new("/sys/class/drm"));
                    let effects = st.carry.tick(chrono::Utc::now().timestamp(), temp, home, tethered, hdmi);
                    let quiet = effects.is_empty();
                    run_effects(&st, effects).await;
                    if quiet && st.carry.mode() != CarryKind::Off && !school::screen_off() {
                        st.carry.emit(); // the countdown on the tile
                    }
                }
                ev = events.recv() => match ev {
                    Ok(Event::Power(p)) => {
                        power = p.clone();
                        let effects = st.carry.on_power(&p);
                        if !effects.is_empty() {
                            run_effects(&st, effects).await;
                            st.carry.emit();
                        }
                    }
                    Ok(Event::Offline(off)) => {
                        if st.carry.on_offline(off) {
                            st.bus.emit(Event::Toast(if off { "No connection: using what is on the device".into() } else { "Back online".into() }));
                            st.carry.emit();
                        }
                    }
                    Ok(Event::Playing(p)) => st.carry.live.lock().unwrap().music_playing = p,
                    Ok(Event::CinemaPlayback(p)) => st.carry.live.lock().unwrap().cinema_playing = p.state == "playing",
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                cmd = commands.recv() => match cmd {
                    Ok(Command::SetCarryMode(mode)) => match CarryKind::parse(&mode) {
                        Some(kind) => {
                            let effects = st.carry.set_mode(kind, chrono::Utc::now().timestamp());
                            run_effects(&st, effects).await;
                        }
                        None => tracing::warn!("carry: unknown mode {mode}"),
                    },
                    Ok(Command::CarryAction { action, value }) => {
                        let effects = st.carry.action(&action, &value);
                        run_effects(&st, effects).await;
                    }
                    Ok(Command::UiReady) => st.carry.emit(),
                    Ok(Command::Quit) => break,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
        }
    });
}

#[cfg(test)]
mod tests;
