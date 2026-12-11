//! The power plan: CPU, camera and Wi-Fi levels chosen from the inputs.

use super::*;

/// CPU profile; the helper turns it into a governor and a frequency cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cpu {
    /// Wall power: full 2.4 GHz.
    Full,
    /// Battery: `powersave`, 1.2–1.5 GHz cap.
    Battery,
    /// School Carry Mode: `powersave`, 1.0 GHz cap.
    School,
}

impl Cpu {
    pub fn helper_word(self) -> &'static str {
        match self {
            Cpu::Full => "full",
            Cpu::Battery => "battery",
            Cpu::School => "school",
        }
    }
    /// The cap the helper applies by default (kHz); `/etc/homepod/power.env` may change the battery value within 1.2–1.5 GHz.
    #[cfg(test)]
    pub fn default_max_khz(self) -> u32 {
        match self {
            Cpu::Full => 2_400_000,
            Cpu::Battery => 1_500_000,
            Cpu::School => 1_000_000,
        }
    }
    #[cfg(test)]
    pub fn governor(self) -> &'static str {
        match self {
            Cpu::Full => "ondemand",
            Cpu::Battery | Cpu::School => "powersave",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Camera {
    /// Normal: the radar gates it as before.
    Normal,
    /// Asleep unless the radar asks for a short look.
    Gated,
    /// The camera process is not running.
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wifi {
    On,
    /// `iw … set power_save on`.
    PowerSave,
    /// `rfkill block wifi`.
    Blocked,
}

/// What the state of the device asks for.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Inputs {
    pub on_battery: bool,
    pub carry: CarryKind,
    pub recording: bool,
    /// The school mute is on (school mode, recording or School Carry Mode without allowed sound).
    pub audio_muted: bool,
    pub standby: bool,
    /// School carry: keep low-power Wi-Fi.
    pub keep_wifi: bool,
    /// School carry: take cores 2–3 offline.
    pub offline_cores: bool,
    pub hdmi_connected: bool,
    /// A Bluetooth device is connected (never blocked then, outside School Carry Mode).
    pub bluetooth_in_use: bool,
    /// Something is plugged into USB-A or the power-bank switch is on.
    pub usb_wanted: bool,
    /// The 20 % rule cut phone charging.
    pub usb_cut: bool,
    /// Carry Mode sunlight boost.
    pub sun_boost: bool,
}

/// What every part should be doing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// Always [`REFRESH_HZ`].
    pub refresh_hz: u32,
    pub cpu: Cpu,
    /// CPU cores kept online (4, or 2 in School Carry Mode with `offline_cores`).
    pub cores: u8,
    /// Allowed brightness range in percent (`None` = the user's setting as it is).
    pub brightness: Option<(u8, u8)>,
    /// Screen auto-sleep in seconds (`None` = the display mode's own rule).
    pub screen_sleep_s: Option<u32>,
    pub camera: Camera,
    /// PAM8610 amplifier in hardware shutdown.
    pub amp_shutdown: bool,
    /// LD2410C radar powered.
    pub radar_power: bool,
    pub usb_power: bool,
    pub wifi: Wifi,
    pub bluetooth_blocked: bool,
    pub ethernet_up: bool,
    pub tailscale_up: bool,
    pub hotspot_allowed: bool,
    /// USB-C gadget network.
    pub gadget_up: bool,
    /// Micro-HDMI transmitter on.
    pub hdmi_on: bool,
    /// ReSpeaker APA102 and the Pi's PWR / ACT LEDs on.
    pub leds_on: bool,
    /// NVMe link in its deepest ASPM policy.
    pub aspm_powersave: bool,
    /// The fan stays at 0 RPM below this temperature (`None` = the normal curve).
    pub fan_zero_below_c: Option<f32>,
    /// Idle seconds until the local model is unloaded (0 = unload now and keep it out).
    pub llm_unload_s: u64,
    /// Slowest polling of mail, weather, stocks, watchdog (`None` = their own pace).
    pub poll_s: Option<u64>,
    /// Background jobs (IMAP, weather, stocks, price watch, server watchdog, calendar sync) do not run at all.
    pub background_frozen: bool,
    /// Desk-only services (radar automations, PC git sync, watchdog, price checks) are paused.
    pub desk_services: bool,
    /// The UI does no work while the screen is off.
    pub render_suspended: bool,
    pub music_allowed: bool,
    pub wake_word: bool,
    /// Bluetooth devices are reconnected automatically. Never in a carry mode: the user connects by hand.
    pub bluetooth_auto_reconnect: bool,
}

/// The whole battery-saver policy.
pub fn plan(cfg: &PowerSaveConfig, i: &Inputs) -> Plan {
    let lock = school::LockInputs {
        recording: i.recording,
        carry: i.carry,
        ..Default::default()
    };
    let wall = Plan {
        refresh_hz: REFRESH_HZ,
        cpu: Cpu::Full,
        cores: 4,
        brightness: None,
        screen_sleep_s: None,
        camera: Camera::Normal,
        amp_shutdown: i.audio_muted,
        radar_power: true,
        usb_power: true,
        wifi: Wifi::On,
        bluetooth_blocked: false,
        ethernet_up: true,
        tailscale_up: true,
        hotspot_allowed: true,
        gadget_up: true,
        hdmi_on: true,
        leds_on: true,
        aspm_powersave: false,
        fan_zero_below_c: None,
        llm_unload_s: u64::MAX,
        poll_s: None,
        background_frozen: false,
        desk_services: true,
        render_suspended: false,
        music_allowed: !i.audio_muted,
        wake_word: school::wake_word_allowed_for(&lock),
        bluetooth_auto_reconnect: true,
    };
    let mut p = wall;
    // A class recording: camera off and the fan silent below 75 °C, on wall power too.
    if i.recording {
        p.camera = Camera::Off;
        p.fan_zero_below_c = Some(75.0);
    }
    if i.standby {
        p.render_suspended = true;
    }
    if !cfg.enabled {
        return match i.carry {
            CarryKind::Off => p,
            _ => carry_plan(cfg, i, p),
        };
    }
    if i.on_battery {
        p.cpu = Cpu::Battery;
        p.brightness = Some((
            cfg.battery_brightness_min.clamp(5, 100),
            cfg.battery_brightness_max
                .clamp(cfg.battery_brightness_min.clamp(5, 100), 100),
        ));
        p.screen_sleep_s = Some(cfg.screen_sleep_secs.clamp(20, 30));
        if p.camera == Camera::Normal {
            p.camera = Camera::Gated;
        }
        p.usb_power = !i.usb_cut && (i.usb_wanted || !cfg.usb_idle_off);
        p.wifi = Wifi::PowerSave;
        p.bluetooth_blocked = !i.bluetooth_in_use;
        p.hdmi_on = i.hdmi_connected;
        p.leds_on = !cfg.leds_off_on_battery;
        p.aspm_powersave = true;
        if p.fan_zero_below_c.is_none() {
            p.fan_zero_below_c = Some(cfg.fan_off_below_c.clamp(60.0, 65.0));
        }
        p.llm_unload_s = cfg.llm_unload_secs;
        p.poll_s = Some(cfg.poll_secs.clamp(300, 600));
    }
    carry_plan(cfg, i, p)
}

pub(super) fn carry_plan(_cfg: &PowerSaveConfig, i: &Inputs, mut p: Plan) -> Plan {
    match i.carry {
        CarryKind::Off => {}
        CarryKind::School => {
            p.cpu = Cpu::School;
            p.cores = if i.offline_cores { 2 } else { 4 };
            p.brightness = Some((30, 30));
            p.screen_sleep_s = Some(18);
            p.camera = Camera::Off;
            p.amp_shutdown = true;
            p.radar_power = false;
            p.usb_power = false;
            p.wifi = if i.keep_wifi {
                Wifi::PowerSave
            } else {
                Wifi::Blocked
            };
            p.bluetooth_blocked = true;
            p.ethernet_up = false;
            p.tailscale_up = false;
            p.hotspot_allowed = false;
            p.gadget_up = false;
            p.hdmi_on = false;
            p.leds_on = false;
            p.aspm_powersave = true;
            p.fan_zero_below_c = Some(if i.recording { 75.0 } else { 65.0 });
            p.llm_unload_s = 0;
            p.poll_s = None;
            p.background_frozen = true;
            p.desk_services = false;
            p.render_suspended = true;
            p.music_allowed = false;
            p.wake_word = false;
            p.bluetooth_auto_reconnect = false;
        }
        CarryKind::General => {
            // Travel: speaker and media stay ready; the desk-only parts sleep.
            p.camera = Camera::Off;
            p.radar_power = false;
            p.desk_services = false;
            p.bluetooth_auto_reconnect = false;
            // Bluetooth is the user's to switch: never blocked behind their back, never reconnected either.
            p.bluetooth_blocked = false;
            p.usb_power = i.usb_wanted && !i.usb_cut;
            p.hdmi_on = i.hdmi_connected;
            p.leds_on = false;
            if i.sun_boost {
                p.brightness = Some((90, 100));
            } else if p.brightness.is_none() {
                p.brightness = Some((30, 30));
            }
            if i.on_battery {
                p.screen_sleep_s = Some(p.screen_sleep_s.unwrap_or(25));
            }
        }
    }
    p
}

/// Keep the user's brightness inside the plan's range.
pub fn clamp_brightness(user: f32, range: Option<(u8, u8)>) -> f32 {
    match range {
        Some((lo, hi)) => user.clamp(lo as f32 / 100.0, hi as f32 / 100.0),
        None => user,
    }
}
