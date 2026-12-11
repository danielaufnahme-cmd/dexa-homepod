//! Shared fixtures of the radar tests: a brain, a "someone is here" input and an action finder.

use super::super::*;

pub(super) fn brain(verify: bool) -> RadarBrain {
    let cfg = RadarConfig {
        verify_with_camera: verify,
        ..Default::default()
    };
    RadarBrain::new(&cfg, Toggles::from_config(&cfg), true)
}

pub(super) fn present_input(dist: u16, moving: bool) -> Input {
    let t = RadarTarget {
        distance_cm: dist,
        energy: 50,
    };
    Input {
        out_high: Some(true),
        reading: Some(Reading {
            moving: moving.then_some(t),
            stationary: (!moving).then_some(t),
        }),
    }
}

pub(super) fn has(acts: &[Act], f: impl Fn(&Act) -> bool) -> bool {
    acts.iter().any(f)
}
