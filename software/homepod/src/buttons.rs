//! Hardware GPIO buttons (POWER, MUTE, MODE, ACTION) with 40 ms debounce and short/long press detection.
//! The ACTION button (the 4th one, formerly AUX_MODE, same pin) does what Settings > Action button says
//! ([`ACTION_CHOICES`], saved as the `action_button` preference).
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
    /// 4th button, ACTION (does what Settings > Action button says). An older config's `aux_mode` is read
    /// as this (see `RENAMED` in `config.rs`).
    pub action: u32,
    pub active_low: bool,
    pub long_press_ms: u64,
}

impl Default for ButtonsConfig {
    fn default() -> Self {
        Self {
            power: 17,
            mute: 27,
            mode: 22,
            action: 6,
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
        let offsets = [bcfg.power, bcfg.mute, bcfg.mode, bcfg.action];
        let lines = tokio::task::spawn_blocking(move || {
            // One request for all four buttons, pull-ups on (active-low wiring) or pull-downs.
            let pull = if bcfg.active_low { crate::gpio::Pull::Up } else { crate::gpio::Pull::Down };
            crate::gpio::inputs(&offsets, pull, crate::gpio::Edge::None, "homepod-buttons")
        })
        .await
        .ok()
        .flatten();

        let Some(lines) = lines else {
            tracing::debug!("GPIO buttons unavailable; hardware buttons disabled");
            return;
        };

        tracing::info!(
            "GPIO buttons active (power={}, mute={}, mode={}, action={}, active_low={})",
            bcfg.power,
            bcfg.mute,
            bcfg.mode,
            bcfg.action,
            bcfg.active_low
        );

        let mut trackers = [
            ButtonTracker::new(Button::Power, bcfg.active_low, bcfg.long_press_ms),
            ButtonTracker::new(Button::Mute, bcfg.active_low, bcfg.long_press_ms),
            ButtonTracker::new(Button::Mode, bcfg.active_low, bcfg.long_press_ms),
            ButtonTracker::new(Button::Action, bcfg.active_low, bcfg.long_press_ms),
        ];
        // While the screen is off in a carry mode a side button must be held 1.5 s to do anything (it wakes the screen).
        let hold_ms: u64 = 1500;
        let mut bag_trackers = [
            ButtonTracker::new(Button::Mute, bcfg.active_low, hold_ms),
            ButtonTracker::new(Button::Mode, bcfg.active_low, hold_ms),
            ButtonTracker::new(Button::Action, bcfg.active_low, hold_ms),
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

/// What the ACTION button can do: `(preference value, label)`. The first one is the default (what the
/// button always did: change the knob mode).
pub const ACTION_CHOICES: [(&str, &str); 8] = [
    ("knob_mode", "Knob mode"),
    ("dnd", "Do Not Disturb"),
    ("timer5", "5-min timer"),
    ("play_pause", "Play / pause"),
    ("next_track", "Next track"),
    ("bedtime", "Bedtime"),
    ("camera", "Camera on/off"),
    ("screen_off", "Screen off"),
];

/// Label of the timer the ACTION button starts and stops.
pub const ACTION_TIMER_LABEL: &str = "5-minute timer";

/// A saved choice, or the default when it is empty or unknown.
pub fn action_choice(saved: &str) -> &'static str {
    ACTION_CHOICES
        .iter()
        .find(|(k, _)| *k == saved)
        .map_or(ACTION_CHOICES[0].0, |(k, _)| *k)
}

/// The ACTION button's current job (the default without services, e.g. in tests).
pub fn current_action() -> &'static str {
    let saved = crate::services::state()
        .map(|st| st.prefs.snapshot().action_button)
        .unwrap_or_default();
    action_choice(&saved)
}

/// One short press of ACTION. "knob_mode" is done by the knob task (it owns the knob mode).
pub fn run_action(st: &Arc<crate::services::ServiceState>, action: &str) {
    let toast = |t: &str| st.bus.emit(Event::Toast(t.to_owned()));
    match action_choice(action) {
        "dnd" => {
            let on = !st.prefs.snapshot().dnd;
            match st.prefs.set("dnd", if on { "true" } else { "false" }) {
                Ok(_) => toast(if on {
                    "Do Not Disturb on"
                } else {
                    "Do Not Disturb off"
                }),
                Err(e) => tracing::warn!("action button: dnd: {e:#}"),
            }
        }
        "timer5" => {
            let (timers, _, _) = st.timers.list_all();
            let mine: Vec<u64> = timers
                .iter()
                .filter(|t| t.label == ACTION_TIMER_LABEL)
                .map(|t| t.id)
                .collect();
            if mine.is_empty() {
                match st.timers.add_timer(5 * 60, ACTION_TIMER_LABEL) {
                    Ok(_) => toast("5-minute timer started"),
                    Err(e) => tracing::warn!("action button: timer: {e:#}"),
                }
            } else {
                for id in mine {
                    let _ = st.timers.cancel_timer(id);
                }
                toast("5-minute timer stopped");
            }
        }
        "play_pause" => st.bus.send(Command::MusicTogglePlay),
        "next_track" => st.bus.send(Command::MusicNext),
        "bedtime" => {
            if st.prefs.snapshot().bedtime {
                crate::services::bedtime::end(st);
                toast("Bedtime off");
            } else {
                crate::services::bedtime::start(st);
            }
        }
        "camera" => {
            // vision.toggle shows "Camera: on / off" itself.
            if let Err(e) = st.vision.toggle("enabled") {
                tracing::warn!("action button: camera: {e:#}");
            }
        }
        "screen_off" => st.bus.emit(Event::ScreenSleep),
        _ => {} // knob_mode: see knob.rs
    }
}

fn trackers_button(index: usize) -> Button {
    [Button::Power, Button::Mute, Button::Mode, Button::Action][index.min(3)]
}

/// What a side button (MUTE, MODE, ACTION) does.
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
mod tests;
