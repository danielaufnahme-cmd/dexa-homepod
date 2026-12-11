//! Power and thermal guards for the Pi 5. Each one is a no-op when its sysfs path or tool is missing
//! (a desktop PC has none of them), and each decision is a pure function so it is tested without hardware.
//!
//! * fan pause     the cooler PWM goes to 0 while the mic is listening, in a call or recording a meeting,
//!   only while the CPU is below 75 °C; automatic control always comes back
//! * USB cut-off   on a power bank with 20 % or less left, `uhubctl` switches the USB-A ports off (`cut`)
//!   or only warns (`warn`); they come back when wall power returns
//! * travel mode   one tap: camera, radar, hotspot, LEDs off, screen dimmed, CPU capped; reversible
//! * outage alert  wall power lost unexpectedly: `Event::UrgentAlert` and a toast
//! * power hold    POWER held 4 s: `sync`, then `poweroff` (the device only, never a development PC)
//!
//! Config sections: `[fan_guard]`, `[usb_guard]`, `[travel_mode]`.

mod config;
mod fan;
mod flags;
mod power;
mod service;
mod travel;
mod usb;

// Every public name of the former single-file module stays reachable as `guards::<name>`; some are only used by tests.
#[allow(unused_imports)]
pub use config::{FanGuardConfig, TravelModeConfig, UsbGuardConfig};
#[allow(unused_imports)]
pub use fan::{fan_decision, fan_hold, find_fan, read_cpu_temp, FanAction, FanGuard, FanPaths};
#[allow(unused_imports)]
pub use flags::{set_in_call, travel_mode};
#[allow(unused_imports)]
pub use power::{power_off_allowed, OutageDetector};
#[cfg(test)]
#[allow(unused_imports)]
pub use power::{power_off_now, PowerHold, POWER_HOLD};
#[allow(unused_imports)]
pub use service::spawn;
#[allow(unused_imports)]
pub use travel::{cpu_cap, cpu_uncap, load_travel, set_travel_mode, TravelSaved};
#[allow(unused_imports)]
pub use usb::{on_battery, uhubctl_args, usb_decision, UsbAction, UsbMode};

#[cfg(test)]
mod tests;
