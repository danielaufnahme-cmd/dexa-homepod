//! Hardware GPIO buttons (POWER, MUTE, MODE, AUX_MODE) with 40 ms debounce and short/long press detection.
//! Read through the GPIO character device (`crate::gpio`); without a chip the buttons are simply off.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::bus::{Bus, Button, Command, DisplayMode, Event, Press};
use crate::config::Config;

const DEBOUNCE_MS: u64 = 40;
const POLL_INTERVAL_MS: u64 = 15;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ButtonsConfig {
    pub power: u32,
    pub mute: u32,
    pub mode: u32,
    /// 4th button: cycles the knob mode.
    pub aux_mode: u32,
    pub active_low: bool,
    pub long_press_ms: u64,
}

impl Default for ButtonsConfig {
    fn default() -> Self {
        Self {
            power: 17,
            mute: 27,
            mode: 22,
            aux_mode: 6,
            active_low: true,
            long_press_ms: 700,
        }
    }
}

/// Levels of the button pins from the latest poll (for the diagnostics page). Empty without hardware.
static LEVELS: std::sync::Mutex<Vec<(u32, bool)>> = std::sync::Mutex::new(Vec::new());

/// The last level read on a button pin (`true` = high), if the buttons are on real hardware.
pub fn last_level(pin: u32) -> Option<bool> {
    LEVELS
        .lock()
        .ok()?
        .iter()
        .find(|(p, _)| *p == pin)
        .map(|(_, v)| *v)
}

/// Debounce and short/long-press detector for a single button.
pub struct ButtonTracker {
    button: Button,
    active_low: bool,
    long_press: Duration,
    stable_pressed: bool,
    pending_raw: bool,
    pending_since: Option<Instant>,
    pressed_at: Option<Instant>,
    long_fired: bool,
}

impl ButtonTracker {
    pub fn new(button: Button, active_low: bool, long_press_ms: u64) -> Self {
        Self {
            button,
            active_low,
            long_press: Duration::from_millis(long_press_ms),
            stable_pressed: false,
            pending_raw: false,
            pending_since: None,
            pressed_at: None,
            long_fired: false,
        }
    }

    /// Feed a raw GPIO logic level (`true` = high, `false` = low) at `now`.
    pub fn update(&mut self, level_high: bool, now: Instant) -> Option<(Button, Press)> {
        let raw_pressed = if self.active_low {
            !level_high
        } else {
            level_high
        };
        if raw_pressed != self.pending_raw {
            self.pending_raw = raw_pressed;
            self.pending_since = Some(now);
        }

        if let Some(since) = self.pending_since {
            if now.duration_since(since) >= Duration::from_millis(DEBOUNCE_MS) {
                self.pending_since = None;
                if self.pending_raw != self.stable_pressed {
                    self.stable_pressed = self.pending_raw;
                    if self.stable_pressed {
                        self.pressed_at = Some(now);
                        self.long_fired = false;
                    } else {
                        self.pressed_at = None;
                        if !self.long_fired {
                            return Some((self.button, Press::Short));
                        }
                    }
                }
            }
        }

        if self.stable_pressed && !self.long_fired {
            if let Some(t0) = self.pressed_at {
                if now.duration_since(t0) >= self.long_press {
                    self.long_fired = true;
                    return Some((self.button, Press::Long));
                }
            }
        }

        None
    }
}

fn next_display_mode(mode: DisplayMode) -> (DisplayMode, &'static str) {
    match mode {
        DisplayMode::Off => (DisplayMode::TouchWake, "Screen: touch to wake"),
        DisplayMode::TouchWake => (DisplayMode::AlwaysOn, "Screen: always on"),
        DisplayMode::AlwaysOn => (DisplayMode::Off, "Screen: off"),
    }
}

/// Spawn GPIO button polling (if hardware sysfs GPIO is present) and default button action handler.
pub fn spawn(bus: Bus, config: Arc<Config>, rt: &tokio::runtime::Handle) {
    let bcfg: ButtonsConfig = config.section("buttons");

    // 1. Default button action handler + state tracker (works for hardware and simulated Command::Button).
    {
        let bus_act = bus.clone();
        let mut evt_rx = bus.subscribe();
        let mut cmd_rx = bus.subscribe_commands();
        rt.spawn(async move {
            let mut muted = false;
            let mut display_mode = DisplayMode::default();
            let mut is_ringing = false;

            loop {
                tokio::select! {
                    ev = evt_rx.recv() => {
                        match ev {
                            Ok(Event::Muted(m)) => muted = m,
                            Ok(Event::DisplayMode(d)) => display_mode = d,
                            Ok(Event::Ringing(r)) => is_ringing = r.is_some(),
                            Ok(_) => {}
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Ok(Command::Button(Button::Mute, Press::Short)) => {
                                bus_act.send(Command::Mute(!muted));
                            }
                            Ok(Command::Button(Button::Mode, Press::Short)) => {
                                let (next, toast) = next_display_mode(display_mode);
                                display_mode = next;
                                bus_act.send(Command::SetDisplayMode(next));
                                bus_act.emit(Event::Toast(toast.to_owned()));
                            }
                            // One click of POWER: standby (screen off, low power). POWER or the knob wakes it.
                            // (From the web panel or the simulator; the real button goes through `Command::PowerButton`.)
                            Ok(Command::Button(Button::Power, Press::Short)) => {
                                crate::services::power_save::handle_power_evt(&bus_act, crate::services::power_save::PowerEvt::Click, is_ringing);
                            }
                            Ok(Command::Button(Button::Power, Press::Long)) => {
                                // On the device the hold is the 3 → 2 → 1 → 0 countdown; on a development PC it closes the window.
                                if !crate::services::guards::power_off_allowed() {
                                    bus_act.send(Command::Quit);
                                }
                            }
                            Ok(Command::Quit) => break,
                            Ok(_) => {}
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
        });
    }

    // 2. Hardware GPIO poller (a no-op when there is no GPIO chip or the lines are refused).
    rt.spawn(async move {
        let mut cmd_rx = bus.subscribe_commands();
        let offsets = [bcfg.power, bcfg.mute, bcfg.mode, bcfg.aux_mode];
        let lines = tokio::task::spawn_blocking(move || {
            // One request for all four buttons, pull-ups on (active-low wiring) or pull-downs.
            let pull = if bcfg.active_low { crate::gpio::Pull::Up } else { crate::gpio::Pull::Down };
            crate::gpio::inputs(&offsets, pull, crate::gpio::Edge::None, "homepot-buttons")
        })
        .await
        .ok()
        .flatten();

        let Some(lines) = lines else {
            tracing::debug!("GPIO buttons unavailable; hardware buttons disabled");
            return;
        };

        tracing::info!(
            "GPIO buttons active (power={}, mute={}, mode={}, aux_mode={}, active_low={})",
            bcfg.power,
            bcfg.mute,
            bcfg.mode,
            bcfg.aux_mode,
            bcfg.active_low
        );

        let mut trackers = [
            ButtonTracker::new(Button::Power, bcfg.active_low, bcfg.long_press_ms),
            ButtonTracker::new(Button::Mute, bcfg.active_low, bcfg.long_press_ms),
            ButtonTracker::new(Button::Mode, bcfg.active_low, bcfg.long_press_ms),
            ButtonTracker::new(Button::AuxMode, bcfg.active_low, bcfg.long_press_ms),
        ];
        // While the screen is off in a carry mode a side button must be held 1.5 s to do anything (it wakes the screen).
        let hold_ms: u64 = 1500;
        let mut bag_trackers = [
            ButtonTracker::new(Button::Mute, bcfg.active_low, hold_ms),
            ButtonTracker::new(Button::Mode, bcfg.active_low, hold_ms),
            ButtonTracker::new(Button::AuxMode, bcfg.active_low, hold_ms),
        ];
        let mut power_down_was = false;
        let mut ticker = tokio::time::interval(Duration::from_millis(POLL_INTERVAL_MS));
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let now = Instant::now();
                    let Ok(bits) = lines.values() else { continue };
                    if let Ok(mut l) = LEVELS.lock() {
                        *l = offsets.iter().enumerate().map(|(i, p)| (*p, bits >> i & 1 == 1)).collect();
                    }
                    let need_hold = crate::services::school::buttons_need_hold();
                    for (i, tracker) in trackers.iter_mut().enumerate() {
                        let high = bits >> i & 1 == 1;
                        let normal = tracker.update(high, now);
                        // POWER has its own click / hold-to-shutdown handling below.
                        if i == 0 {
                            continue;
                        }
                        let held = bag_trackers[i - 1].update(high, now).is_some_and(|(_, p)| p == Press::Long);
                        match side_button(need_hold, normal.map(|(_, p)| p), held) {
                            // The hardware self-test screen takes the press (it ticks the button off instead).
                            SideButton::Pass(_) if crate::services::selftest::capture_button(trackers_button(i)) => {}
                            SideButton::Pass(press) => bus.send(Command::Button(trackers_button(i), press)),
                            SideButton::Wake => bus.send(Command::KnobWake),
                            SideButton::Nothing => {}
                        }
                    }
                    // POWER: the level goes to the battery saver, which counts 3 → 2 → 1 → 0.
                    let power_down = if bcfg.active_low { bits & 1 == 0 } else { bits & 1 == 1 };
                    if power_down != power_down_was {
                        power_down_was = power_down;
                        if !crate::services::selftest::capture_power(power_down) {
                            bus.send(Command::PowerButton(power_down));
                        }
                    }
                }
                cmd = cmd_rx.recv() => {
                    if matches!(cmd, Ok(Command::Quit) | Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                        break;
                    }
                }
            }
        }
    });
}

fn trackers_button(index: usize) -> Button {
    [Button::Power, Button::Mute, Button::Mode, Button::AuxMode][index.min(3)]
}

/// What a side button (MUTE, MODE, AUX) does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideButton {
    Pass(Press),
    /// Held 1.5 s in the bag: wake the screen.
    Wake,
    Nothing,
}

/// Bag guard for the side buttons: with the screen off in a carry mode (`need_hold`) short and normal long presses
/// are bumps and do nothing; only a deliberate 1.5 s hold (`held_1500`) counts, and it wakes the screen.
pub fn side_button(need_hold: bool, normal: Option<Press>, held_1500: bool) -> SideButton {
    if need_hold {
        return if held_1500 {
            SideButton::Wake
        } else {
            SideButton::Nothing
        };
    }
    normal.map_or(SideButton::Nothing, SideButton::Pass)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_buttons_need_a_long_hold_in_the_bag() {
        // Screen off in a carry mode: a bump (short press) and a 0.7 s press do nothing.
        assert_eq!(
            side_button(true, Some(Press::Short), false),
            SideButton::Nothing
        );
        assert_eq!(
            side_button(true, Some(Press::Long), false),
            SideButton::Nothing
        );
        assert_eq!(side_button(true, None, true), SideButton::Wake);
        // Otherwise the buttons work as always.
        assert_eq!(
            side_button(false, Some(Press::Short), false),
            SideButton::Pass(Press::Short)
        );
        assert_eq!(
            side_button(false, Some(Press::Long), true),
            SideButton::Pass(Press::Long)
        );
        assert_eq!(side_button(false, None, true), SideButton::Nothing);
        // The 1.5 s tracker itself.
        let t0 = Instant::now();
        let mut tr = ButtonTracker::new(Button::Mute, true, 1500);
        let mut got = Vec::new();
        for ms in (0..2000).step_by(15) {
            if let Some(e) = tr.update(false, t0 + Duration::from_millis(ms)) {
                got.push((ms, e.1));
            }
        }
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1, Press::Long);
        assert!(
            (1500..1600).contains(&got[0].0),
            "fires at about 1.5 s, was {} ms",
            got[0].0
        );
    }

    #[test]
    fn debounce_and_short_vs_long_press() {
        let t0 = Instant::now();
        let mut tr = ButtonTracker::new(Button::Power, true, 700);

        // Bounce < 40 ms -> ignored
        assert_eq!(tr.update(false, t0), None);
        assert_eq!(tr.update(true, t0 + Duration::from_millis(15)), None);

        // Clean press held for 100 ms then released -> Short
        let t1 = t0 + Duration::from_millis(50);
        assert_eq!(tr.update(false, t1), None);
        assert_eq!(tr.update(false, t1 + Duration::from_millis(45)), None);
        assert_eq!(tr.update(true, t1 + Duration::from_millis(120)), None);
        assert_eq!(
            tr.update(true, t1 + Duration::from_millis(165)),
            Some((Button::Power, Press::Short))
        );

        // Long press held past 700 ms -> Long fires once, release does not emit Short
        let t2 = t1 + Duration::from_millis(300);
        assert_eq!(tr.update(false, t2), None);
        assert_eq!(tr.update(false, t2 + Duration::from_millis(50)), None);
        assert_eq!(
            tr.update(false, t2 + Duration::from_millis(750)),
            Some((Button::Power, Press::Long))
        );
        assert_eq!(tr.update(true, t2 + Duration::from_millis(800)), None);
        assert_eq!(tr.update(true, t2 + Duration::from_millis(850)), None);
    }

    #[test]
    fn four_buttons_have_their_own_pins_and_trackers() {
        let c = ButtonsConfig::default();
        assert_eq!((c.power, c.mute, c.mode, c.aux_mode), (17, 27, 22, 6));
        let t0 = Instant::now();
        let mut trackers = [
            ButtonTracker::new(Button::Power, true, 700),
            ButtonTracker::new(Button::Mute, true, 700),
            ButtonTracker::new(Button::Mode, true, 700),
            ButtonTracker::new(Button::AuxMode, true, 700),
        ];
        // Only AUX_MODE (index 3) is pressed and released; the others stay high (not pressed).
        let mut out = Vec::new();
        for (ms, aux_high) in [(0u64, false), (50, false), (120, true), (170, true)] {
            for (i, t) in trackers.iter_mut().enumerate() {
                let high = if i == 3 { aux_high } else { true };
                if let Some(ev) = t.update(high, t0 + Duration::from_millis(ms)) {
                    out.push(ev);
                }
            }
        }
        assert_eq!(out, vec![(Button::AuxMode, Press::Short)]);
        // A config file can move any of the four pins.
        let c: ButtonsConfig = toml::from_str("aux_mode = 12\npower = 5").unwrap();
        assert_eq!((c.power, c.mute, c.aux_mode), (5, 27, 12));
    }

    #[test]
    fn display_mode_cycles_in_order() {
        let (m1, _) = next_display_mode(DisplayMode::Off);
        assert_eq!(m1, DisplayMode::TouchWake);
        let (m2, _) = next_display_mode(m1);
        assert_eq!(m2, DisplayMode::AlwaysOn);
        let (m3, _) = next_display_mode(m2);
        assert_eq!(m3, DisplayMode::Off);
    }
}
