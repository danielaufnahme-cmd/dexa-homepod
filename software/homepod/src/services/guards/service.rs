//! The guards' background task: reads power, temperature and buttons and applies the decisions.

use super::config::{FanGuardConfig, UsbGuardConfig};
use super::fan::{fan_decision, fan_hold, find_fan, read_cpu_temp, FanAction, FanGuard};
use super::flags::{IN_CALL, TRAVEL_ON};
use super::power::OutageDetector;
use super::travel::{load_travel, set_travel_mode};
use super::usb::{on_battery, run_uhubctl, usb_decision, UsbAction, UsbMode};
use crate::bus::{Command, Event, PowerInfo, VoiceState};
use crate::services::ServiceState;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let fan_cfg: FanGuardConfig = st.config.section("fan_guard");
    let usb_cfg: UsbGuardConfig = st.config.section("usb_guard");
    let mut events = st.bus.subscribe();
    let mut commands = st.bus.subscribe_commands();

    // Travel mode survives a restart.
    let resumed = load_travel(&st.data_dir).on;

    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let cpu_root = PathBuf::from("/sys/devices/system/cpu");
        if resumed {
            tracing::info!("travel mode was on: staying in travel mode");
            TRAVEL_ON.store(false, Ordering::Relaxed); // let set_travel_mode apply everything again
            set_travel_mode(&st, true, &cpu_root).await;
        }
        let mut fan = if fan_cfg.enabled { find_fan(Path::new("/sys/class/hwmon")).map(FanGuard::new) } else { None };
        let usb_mode = UsbMode::parse(&usb_cfg.mode);
        let mut listening = false;
        let mut power = PowerInfo::default();
        let mut usb_done = false;
        let mut usb_tool_missing = false;
        let mut outage = OutageDetector::default();
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                ev = events.recv() => match ev {
                    Ok(Event::Voice(v)) => listening = v == VoiceState::Listening,
                    Ok(Event::Power(p)) => {
                        if outage.update(&p, Instant::now()) {
                            let body = format!("Wall power was lost. Running on battery ({:.0}%).", p.percent);
                            st.bus.emit(Event::UrgentAlert { title: "Power outage".into(), body });
                            st.bus.emit(Event::WakeScreen);
                            st.bus.emit(Event::Toast("Power outage: on battery".into()));
                        }
                        if usb_cfg.enabled {
                            let on_bat = on_battery(&p);
                            match usb_decision(usb_mode, on_bat, p.percent, usb_cfg.percent, usb_done) {
                                UsbAction::Cut => {
                                    usb_done = true;
                                    st.bus.emit(Event::UrgentAlert { title: "Battery low".into(), body: format!("{:.0}% left: USB ports switched off to save power.", p.percent) });
                                    if !usb_tool_missing && !run_uhubctl(&usb_cfg, false).await { usb_tool_missing = true; }
                                }
                                UsbAction::Warn => {
                                    usb_done = true;
                                    st.bus.emit(Event::UrgentAlert { title: "Battery low".into(), body: format!("{:.0}% left. Plug in soon.", p.percent) });
                                }
                                UsbAction::Restore => {
                                    usb_done = false;
                                    if usb_mode == UsbMode::Cut && !usb_tool_missing && !run_uhubctl(&usb_cfg, true).await { usb_tool_missing = true; }
                                }
                                UsbAction::Keep => {}
                            }
                        }
                        power = p;
                    }
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                cmd = commands.recv() => match cmd {
                    Ok(Command::SetTravelMode(on)) => set_travel_mode(&st, on, &cpu_root).await,
                    Ok(Command::Quit) => break,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                _ = tick.tick() => {
                    if let Some(f) = fan.as_mut() {
                        let quiet = listening || IN_CALL.load(Ordering::Relaxed) || crate::services::meetings::recording();
                        let temp = read_cpu_temp(Path::new("/sys/class/thermal"));
                        // Battery saver: 0 RPM below its limit (75 °C while a class records, 60–65 °C on battery and in the bag).
                        let (quiet, max_temp_c) = fan_hold(quiet, fan_cfg.max_temp_c, crate::services::power_save::fan_zero_below());
                        match fan_decision(quiet, temp, f.paused(), max_temp_c) {
                            FanAction::Pause => f.pause(),
                            FanAction::Restore => {
                                if let Some(t) = temp.filter(|t| *t >= max_temp_c) {
                                    crate::services::health::report("guard", "guards", &format!("Too hot ({t:.0} \u{b0}C): the quiet fan mode was ended"));
                                }
                                f.restore();
                            }
                            FanAction::Keep => {}
                        }
                    }
                }
            }
        }
        let _ = power;
        // `fan` drops here and puts the cooler back to automatic control.
    });
}
