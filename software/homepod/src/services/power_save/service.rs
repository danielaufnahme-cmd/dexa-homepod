//! The `PowerSave` service that watches the inputs and applies the plan.

use super::*;

/// Hardware lines the service itself holds.
pub(super) struct Pins {
    pub(super) amp: Option<crate::gpio::Lines>,
    pub(super) amp_active_low: bool,
    pub(super) radar: Option<crate::gpio::Lines>,
}

pub struct PowerSave {
    pub cfg: PowerSaveConfig,
    pub(super) plan: Mutex<Option<Plan>>,
}

impl PowerSave {
    pub fn new_in(config: &crate::config::Config) -> Self {
        Self {
            cfg: config.section("power_save"),
            plan: Mutex::new(None),
        }
    }

    pub fn plan(&self) -> Option<Plan> {
        *self.plan.lock().unwrap()
    }
}

/// Is this the device (the `pi` build with its GPIO chip)? Only then is the machine really changed.
pub(super) fn on_device() -> bool {
    cfg!(feature = "pi") && crate::gpio::available()
}

/// Run `homepod-power <args>` as root through `sudo -n`. False when the helper or the sudoers rule is missing.
pub async fn run_helper(args: &[&str]) -> bool {
    if !on_device() {
        tracing::debug!("power: would run homepod-power {}", args.join(" "));
        return true;
    }
    let out = tokio::process::Command::new("sudo")
        .arg("-n")
        .arg(HELPER_BIN)
        .args(args)
        .output()
        .await;
    match out {
        Ok(o) if o.status.success() => true,
        Ok(o) => {
            tracing::warn!(
                "power: homepod-power {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&o.stderr).trim()
            );
            false
        }
        Err(e) => {
            tracing::info!("power: homepod-power not available ({e})");
            false
        }
    }
}

pub(super) async fn run_action(st: &Arc<ServiceState>, pins: &Pins, a: Action) {
    if let Some(args) = helper_args(&a) {
        run_helper(&args).await;
        return;
    }
    match a {
        Action::Usb { on } => {
            let cfg: crate::services::guards::UsbGuardConfig = st.config.section("usb_guard");
            if on_device() {
                let _ = tokio::process::Command::new("uhubctl")
                    .args(crate::services::guards::uhubctl_args(&cfg, on))
                    .output()
                    .await;
            }
        }
        Action::Amp { shutdown } => {
            if let Some(l) = &pins.amp {
                // SD is active low on the PAM8610 board: low = shutdown.
                let _ = l.set(0, shutdown != pins.amp_active_low);
            }
        }
        Action::Radar { powered } => {
            if let Some(l) = &pins.radar {
                let _ = l.set(0, powered);
            }
            st.radar
                .set_suspended(!powered || crate::services::guards::travel_mode());
        }
        Action::HotspotOff => st.net.stop_hotspot().await,
        Action::UnloadLlm => {
            if let Some(ai) = crate::services::offline_ai::global() {
                ai.unload().await;
            }
        }
        _ => {}
    }
}

/// `sync`, then power off through the helper (`systemctl poweroff`; with `POWER_OFF_ON_HALT=1` the board draws ~0.01 W).
/// On a PC it only says so.
pub fn shutdown_now(bus: &Bus, why: &str) {
    if !crate::services::guards::power_off_allowed() {
        tracing::info!("power: would power off here ({why}); ignored: not the device");
        bus.emit(Event::Toast("Power off (ignored on this machine)".into()));
        return;
    }
    tracing::warn!("power: powering off ({why})");
    bus.emit(Event::Toast("Powering off…".into()));
    let _ = std::thread::Builder::new()
        .name("homepod-poweroff".into())
        .spawn(|| {
            let _ = std::process::Command::new("sync").status();
            let ok = std::process::Command::new("sudo")
                .args(["-n", HELPER_BIN, "poweroff"])
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                let _ = std::process::Command::new("systemctl")
                    .arg("poweroff")
                    .status();
            }
        });
}

/// What the countdown does with one button event. Pure but for the bus: tested with a `Bus`.
pub fn handle_power_evt(bus: &Bus, evt: PowerEvt, ringing: bool) {
    match evt {
        PowerEvt::Click if ringing => bus.send(Command::DismissRinging),
        // In the bag a bump on POWER does nothing; a deliberate hold still shows the countdown.
        PowerEvt::Click if school::buttons_need_hold() => {}
        PowerEvt::Click => bus.send(Command::Standby(!school::standby())),
        PowerEvt::Countdown(n) => bus.emit(Event::PowerCountdown(Some(n))),
        PowerEvt::Cancelled => bus.emit(Event::PowerCountdown(None)),
        PowerEvt::Shutdown => shutdown_now(bus, "POWER held to 0"),
    }
}

pub(super) fn inputs_now(st: &ServiceState, power: &PowerInfo, hdmi: bool, bt: bool) -> Inputs {
    let lock = school::inputs();
    let c = st.carry.flags();
    Inputs {
        on_battery: crate::services::guards::on_battery(power),
        carry: lock.carry,
        recording: lock.recording,
        audio_muted: !school::audio_allowed_for(&lock),
        standby: lock.standby,
        keep_wifi: c.keep_wifi,
        offline_cores: c.offline_cores,
        hdmi_connected: hdmi,
        bluetooth_in_use: bt,
        usb_wanted: c.usb_on,
        usb_cut: c.usb_cut,
        sun_boost: c.sun_boost,
    }
}
