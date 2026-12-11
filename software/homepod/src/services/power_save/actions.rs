//! Power actions: the helper commands that apply a plan.

use super::*;

/// One change to the machine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Cpu(Cpu),
    Cores(u8),
    Wifi(Wifi),
    Bluetooth {
        blocked: bool,
    },
    Ethernet {
        up: bool,
    },
    Tailscale {
        up: bool,
    },
    Gadget {
        up: bool,
    },
    Hdmi {
        on: bool,
    },
    Leds {
        on: bool,
    },
    Aspm {
        powersave: bool,
    },
    Usb {
        on: bool,
    },
    /// PAM8610 SD / MUTE pin (`[power] amp_mute_gpio`).
    Amp {
        shutdown: bool,
    },
    /// LD2410C supply (`[power] radar_power_gpio`).
    Radar {
        powered: bool,
    },
    HotspotOff,
    UnloadLlm,
}

/// What must change to get from `old` to `new` (`old` = `None`: everything is unknown, apply it all).
pub fn diff(old: Option<&Plan>, new: &Plan) -> Vec<Action> {
    let mut out = Vec::new();
    macro_rules! on_change {
        ($field:ident, $action:expr) => {
            if old.map_or(true, |o| o.$field != new.$field) {
                out.push($action);
            }
        };
    }
    // Waking up first: cores and clock before anything that needs them.
    on_change!(cores, Action::Cores(new.cores));
    on_change!(cpu, Action::Cpu(new.cpu));
    on_change!(wifi, Action::Wifi(new.wifi));
    on_change!(
        bluetooth_blocked,
        Action::Bluetooth {
            blocked: new.bluetooth_blocked
        }
    );
    on_change!(
        ethernet_up,
        Action::Ethernet {
            up: new.ethernet_up
        }
    );
    on_change!(
        tailscale_up,
        Action::Tailscale {
            up: new.tailscale_up
        }
    );
    on_change!(gadget_up, Action::Gadget { up: new.gadget_up });
    on_change!(hdmi_on, Action::Hdmi { on: new.hdmi_on });
    on_change!(leds_on, Action::Leds { on: new.leds_on });
    on_change!(
        aspm_powersave,
        Action::Aspm {
            powersave: new.aspm_powersave
        }
    );
    on_change!(usb_power, Action::Usb { on: new.usb_power });
    on_change!(
        amp_shutdown,
        Action::Amp {
            shutdown: new.amp_shutdown
        }
    );
    on_change!(
        radar_power,
        Action::Radar {
            powered: new.radar_power
        }
    );
    if !new.hotspot_allowed && old.is_none_or(|o| o.hotspot_allowed) {
        out.push(Action::HotspotOff);
    }
    if new.llm_unload_s == 0 && old.is_none_or(|o| o.llm_unload_s != 0) {
        out.push(Action::UnloadLlm);
    }
    out
}

/// The `homepod-power` arguments of an action (`None` = not a helper action: a GPIO, `uhubctl`, a bus command).
pub fn helper_args(a: &Action) -> Option<[&'static str; 2]> {
    let onoff = |b: bool| if b { "on" } else { "off" };
    let updown = |b: bool| if b { "up" } else { "down" };
    Some(match *a {
        Action::Cpu(c) => ["cpu", c.helper_word()],
        Action::Cores(n) => ["cores", if n >= 4 { "4" } else { "2" }],
        Action::Wifi(Wifi::On) => ["wifi", "on"],
        Action::Wifi(Wifi::PowerSave) => ["wifi", "powersave"],
        Action::Wifi(Wifi::Blocked) => ["wifi", "block"],
        Action::Bluetooth { blocked } => ["bluetooth", if blocked { "block" } else { "unblock" }],
        Action::Ethernet { up } => ["ethernet", updown(up)],
        Action::Tailscale { up } => ["tailscale", updown(up)],
        Action::Gadget { up } => ["gadget", updown(up)],
        Action::Hdmi { on } => ["hdmi", onoff(on)],
        Action::Leds { on } => ["leds", onoff(on)],
        Action::Aspm { powersave } => ["aspm", if powersave { "powersave" } else { "default" }],
        Action::Usb { .. }
        | Action::Amp { .. }
        | Action::Radar { .. }
        | Action::HotspotOff
        | Action::UnloadLlm => return None,
    })
}

/// The exact helper commands the sudoers rule must allow (also what `deploy/lib.sh` writes; a test keeps them equal).
#[cfg(test)]
pub fn helper_commands() -> Vec<String> {
    let mut v = Vec::new();
    for c in [Cpu::Full, Cpu::Battery, Cpu::School] {
        v.push(format!("cpu {}", c.helper_word()));
    }
    for pair in [
        ["cores", "2"],
        ["cores", "4"],
        ["wifi", "on"],
        ["wifi", "powersave"],
        ["wifi", "block"],
        ["bluetooth", "block"],
        ["bluetooth", "unblock"],
        ["ethernet", "up"],
        ["ethernet", "down"],
        ["tailscale", "up"],
        ["tailscale", "down"],
        ["gadget", "up"],
        ["gadget", "down"],
        ["hdmi", "on"],
        ["hdmi", "off"],
        ["leds", "on"],
        ["leds", "off"],
        ["aspm", "powersave"],
        ["aspm", "default"],
    ] {
        v.push(pair.join(" "));
    }
    v.push("poweroff".into());
    v
}
