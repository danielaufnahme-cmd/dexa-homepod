//! The self-test list: timeouts, item status, the fixed list of parts and its summary line.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// How long one automatic check may take.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the screen waits for a button press or a knob turn before it says "timed out".
pub const OPERATE_TIMEOUT: Duration = Duration::from_secs(60);
/// Taps the touch test needs to count as working.
pub const TOUCH_TAPS_NEEDED: usize = 4;
pub(super) const UNAVAILABLE: &str = "not available on this machine";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    NotTested,
    /// Waiting for the user to press / turn it.
    Waiting,
    Ok,
    Failed,
    Unavailable,
    Timeout,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::NotTested => "Not tested",
            Status::Waiting => "Waiting",
            Status::Ok => "OK",
            Status::Failed => "Failed",
            Status::Unavailable => "Not available",
            Status::Timeout => "Timed out",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub status: Status,
    /// One line: why.
    pub detail: String,
    /// "auto" (checked by itself), "operate" (the user presses or turns it) or "action" (a button on the screen starts it).
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelfTestView {
    pub items: Vec<Item>,
    pub running: bool,
    /// "9 of 15 OK, 2 failed".
    pub summary: String,
    /// Live microphone level, dBFS.
    pub mic_db: Option<f32>,
}

/// (id, label, kind)
pub const ITEMS: &[(&str, &str, &str)] = &[
    ("touch", "Touch screen", "action"),
    ("btn_power", "Button POWER", "operate"),
    ("btn_mute", "Button MUTE", "operate"),
    ("btn_mode", "Button MODE", "operate"),
    ("btn_action", "Button ACTION", "operate"),
    ("knob_turn", "Knob: turn", "operate"),
    ("knob_press", "Knob: press", "operate"),
    ("mic", "Microphone", "auto"),
    ("speaker", "Speaker tone", "action"),
    ("radar", "Radar", "auto"),
    ("camera", "Camera", "auto"),
    ("battery", "Battery sensor", "auto"),
    ("thermal", "Temperature and fan", "auto"),
    ("storage", "Storage (NVMe)", "auto"),
    ("network", "Network", "auto"),
];

pub fn blank_items() -> Vec<Item> {
    ITEMS
        .iter()
        .map(|(id, label, kind)| Item {
            id: (*id).into(),
            label: (*label).into(),
            status: Status::NotTested,
            detail: String::new(),
            kind: (*kind).into(),
        })
        .collect()
}

pub fn summary(items: &[Item]) -> String {
    let ok = items.iter().filter(|i| i.status == Status::Ok).count();
    let failed = items
        .iter()
        .filter(|i| matches!(i.status, Status::Failed | Status::Timeout))
        .count();
    let na = items
        .iter()
        .filter(|i| i.status == Status::Unavailable)
        .count();
    let mut s = format!("{ok} of {} OK", items.len());
    if failed > 0 {
        s.push_str(&format!(", {failed} failed"));
    }
    if na > 0 {
        s.push_str(&format!(", {na} not available"));
    }
    s
}
