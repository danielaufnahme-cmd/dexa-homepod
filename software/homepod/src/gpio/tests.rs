use super::flags::{input_flags, parse_edge_event, pick_chip};
use super::sys;
use super::types::{Edge, EdgeEvent, Pull};
use super::{available, chip, inputs, output};
use std::path::PathBuf;

#[test]
fn flags_match_the_kernel_header() {
    assert_eq!(input_flags(Pull::Up, Edge::None), (1 << 2) | (1 << 8));
    assert_eq!(
        input_flags(Pull::Down, Edge::Rising),
        (1 << 2) | (1 << 9) | (1 << 4)
    );
    assert_eq!(
        input_flags(Pull::None, Edge::Both),
        (1 << 2) | (1 << 10) | (1 << 4) | (1 << 5)
    );
    assert_eq!(
        input_flags(Pull::Up, Edge::Falling),
        (1 << 2) | (1 << 8) | (1 << 5)
    );
}

#[test]
fn chip_choice_prefers_the_rp1_label() {
    let chips = |v: &[(&str, &str)]| -> Vec<(PathBuf, String)> {
        v.iter()
            .map(|(p, l)| (PathBuf::from(p), l.to_string()))
            .collect()
    };
    // Label wins even when it is not chip 4.
    let c = chips(&[
        ("/dev/gpiochip0", "gpio-brcmstb"),
        ("/dev/gpiochip3", "pinctrl-rp1"),
        ("/dev/gpiochip4", "other"),
    ]);
    assert_eq!(pick_chip(&c), Some(PathBuf::from("/dev/gpiochip3")));
    // No label: chip 4, then chip 0.
    let c = chips(&[("/dev/gpiochip0", "a"), ("/dev/gpiochip4", "b")]);
    assert_eq!(pick_chip(&c), Some(PathBuf::from("/dev/gpiochip4")));
    let c = chips(&[("/dev/gpiochip0", "a"), ("/dev/gpiochip1", "b")]);
    assert_eq!(pick_chip(&c), Some(PathBuf::from("/dev/gpiochip0")));
    assert_eq!(pick_chip(&[]), None);
    assert_eq!(pick_chip(&chips(&[("/dev/gpiochip2", "x")])), None);
}

#[test]
fn edge_events_decode() {
    let mut raw = [0u8; 48];
    raw[0..8].copy_from_slice(&123_456_789u64.to_le_bytes());
    raw[8..12].copy_from_slice(&1u32.to_le_bytes());
    raw[12..16].copy_from_slice(&23u32.to_le_bytes());
    assert_eq!(
        parse_edge_event(&raw),
        Some(EdgeEvent {
            offset: 23,
            rising: true,
            timestamp_ns: 123_456_789
        })
    );
    raw[8..12].copy_from_slice(&2u32.to_le_bytes());
    assert!(!parse_edge_event(&raw).unwrap().rising);
    raw[8..12].copy_from_slice(&9u32.to_le_bytes());
    assert_eq!(parse_edge_event(&raw), None);
    assert_eq!(parse_edge_event(&raw[..10]), None);
}

#[cfg(target_os = "linux")]
#[test]
fn ioctl_numbers_match_linux_gpio_h() {
    assert_eq!(sys::GET_CHIPINFO, 0x8044_B401);
    assert_eq!(sys::GET_LINE, 0xC250_B407);
    assert_eq!(sys::GET_VALUES, 0xC010_B40E);
    assert_eq!(sys::SET_VALUES, 0xC010_B40F);
}

#[test]
fn a_missing_chip_is_not_an_error_for_callers() {
    // On a PC without the header chip this is None; with one it is Some. It never panics.
    let _ = chip();
    if !available() {
        assert!(inputs(&[17], Pull::Up, Edge::None, "test").is_none());
        assert!(output(17, false, "test").is_none());
    }
}
