//! Pure helpers (tested everywhere): uAPI v2 line flags, edge-event parsing and chip choice.

use std::path::{Path, PathBuf};

use super::types::{Edge, EdgeEvent, Pull};

pub(super) const FLAG_INPUT: u64 = 1 << 2;
pub(super) const FLAG_OUTPUT: u64 = 1 << 3;
pub(super) const FLAG_EDGE_RISING: u64 = 1 << 4;
pub(super) const FLAG_EDGE_FALLING: u64 = 1 << 5;
pub(super) const FLAG_BIAS_PULL_UP: u64 = 1 << 8;
pub(super) const FLAG_BIAS_PULL_DOWN: u64 = 1 << 9;
pub(super) const FLAG_BIAS_DISABLED: u64 = 1 << 10;

/// `GPIO_V2_LINE_FLAG_*` bits for an input.
pub fn input_flags(pull: Pull, edge: Edge) -> u64 {
    let bias = match pull {
        Pull::None => FLAG_BIAS_DISABLED,
        Pull::Up => FLAG_BIAS_PULL_UP,
        Pull::Down => FLAG_BIAS_PULL_DOWN,
    };
    let edges = match edge {
        Edge::None => 0,
        Edge::Rising => FLAG_EDGE_RISING,
        Edge::Falling => FLAG_EDGE_FALLING,
        Edge::Both => FLAG_EDGE_RISING | FLAG_EDGE_FALLING,
    };
    FLAG_INPUT | bias | edges
}

/// Pick the Pi header chip from `(device path, chip label)` pairs: the one whose label contains
/// `pinctrl-rp1`, else `/dev/gpiochip4`, else `/dev/gpiochip0`.
pub fn pick_chip(chips: &[(PathBuf, String)]) -> Option<PathBuf> {
    if let Some((path, _)) = chips
        .iter()
        .find(|(_, label)| label.contains("pinctrl-rp1"))
    {
        return Some(path.clone());
    }
    for wanted in ["/dev/gpiochip4", "/dev/gpiochip0"] {
        if let Some((path, _)) = chips.iter().find(|(p, _)| p == Path::new(wanted)) {
            return Some(path.clone());
        }
    }
    None
}

/// Decode one 48-byte `gpio_v2_line_event`.
pub fn parse_edge_event(raw: &[u8]) -> Option<EdgeEvent> {
    if raw.len() < 48 {
        return None;
    }
    let timestamp_ns = u64::from_le_bytes(raw[0..8].try_into().ok()?);
    let id = u32::from_le_bytes(raw[8..12].try_into().ok()?);
    let offset = u32::from_le_bytes(raw[12..16].try_into().ok()?);
    match id {
        1 => Some(EdgeEvent {
            offset,
            rising: true,
            timestamp_ns,
        }),
        2 => Some(EdgeEvent {
            offset,
            rising: false,
            timestamp_ns,
        }),
        _ => None,
    }
}
