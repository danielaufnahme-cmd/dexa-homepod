//! USB cut-off on a power bank with little charge left (`uhubctl`).

use super::config::UsbGuardConfig;
use crate::bus::PowerInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsbMode {
    Cut,
    Warn,
}

impl UsbMode {
    pub fn parse(text: &str) -> Self {
        if text.trim().eq_ignore_ascii_case("warn") {
            Self::Warn
        } else {
            Self::Cut
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsbAction {
    Keep,
    /// Switch the ports off.
    Cut,
    /// Wall power is back: switch them on / allow a new warning.
    Restore,
    Warn,
}

/// On battery at or below the threshold: cut (or warn once). Wall power again: restore.
/// `done` = the ports are already cut / the warning was already given.
pub fn usb_decision(
    mode: UsbMode,
    on_battery: bool,
    percent: f32,
    threshold: f32,
    done: bool,
) -> UsbAction {
    if !on_battery {
        return if done {
            UsbAction::Restore
        } else {
            UsbAction::Keep
        };
    }
    if percent <= threshold && !done {
        return match mode {
            UsbMode::Cut => UsbAction::Cut,
            UsbMode::Warn => UsbAction::Warn,
        };
    }
    UsbAction::Keep
}

/// The pack is really discharging (not charging, not idle on a wall adapter).
pub fn on_battery(p: &PowerInfo) -> bool {
    p.available && !p.charging && p.current_a > 0.05
}

/// `uhubctl` arguments to switch the hub ports on or off.
pub fn uhubctl_args(cfg: &UsbGuardConfig, on: bool) -> Vec<String> {
    let mut args = vec!["-a".to_owned(), if on { "on" } else { "off" }.to_owned()];
    if !cfg.location.trim().is_empty() {
        args.extend(["-l".to_owned(), cfg.location.trim().to_owned()]);
    }
    if !cfg.ports.trim().is_empty() {
        args.extend(["-p".to_owned(), cfg.ports.trim().to_owned()]);
    }
    args
}

/// Run `uhubctl`; false when the tool is missing (then it is not tried again).
pub(super) async fn run_uhubctl(cfg: &UsbGuardConfig, on: bool) -> bool {
    match tokio::process::Command::new("uhubctl")
        .args(uhubctl_args(cfg, on))
        .output()
        .await
    {
        Ok(out) => {
            if !out.status.success() {
                tracing::warn!("uhubctl exited with {}", out.status);
                crate::services::health::report(
                    "guard",
                    "guards",
                    &format!("USB power switch (uhubctl) failed: {}", out.status),
                );
            }
            true
        }
        Err(e) => {
            tracing::info!("uhubctl not available ({e}); USB power cut-off is off");
            false
        }
    }
}
