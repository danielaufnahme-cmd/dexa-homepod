//! Tests of the LD2410C frame parser.

use super::super::*;

/// A valid LD2410C basic report.
fn frame_bytes(state: u8, mdist: u16, men: u8, sdist: u16, sen: u8) -> Vec<u8> {
    let mut data = vec![0x02, 0xAA, state];
    data.extend(mdist.to_le_bytes());
    data.push(men);
    data.extend(sdist.to_le_bytes());
    data.push(sen);
    data.extend(0u16.to_le_bytes());
    data.extend([0x55, 0x00]);
    let mut f = HEADER.to_vec();
    f.extend((data.len() as u16).to_le_bytes());
    f.extend(data);
    f.extend(FOOTER);
    f
}

#[test]
fn parses_a_valid_frame() {
    let mut p = Ld2410Parser::default();
    let frames = p.feed(&frame_bytes(3, 120, 60, 95, 40));
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].state, 3);
    assert_eq!(
        frames[0].moving,
        RadarTarget {
            distance_cm: 120,
            energy: 60
        }
    );
    assert_eq!(
        frames[0].stationary,
        RadarTarget {
            distance_cm: 95,
            energy: 40
        }
    );
}

#[test]
fn parses_frames_split_over_reads_and_back_to_back() {
    let bytes = frame_bytes(1, 200, 80, 0, 0);
    let mut p = Ld2410Parser::default();
    let mut got = Vec::new();
    for chunk in bytes.chunks(3) {
        got.extend(p.feed(chunk));
    }
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].moving.distance_cm, 200);
    // Two frames in one read.
    let mut two = frame_bytes(2, 0, 0, 150, 30);
    two.extend(frame_bytes(0, 0, 0, 0, 0));
    assert_eq!(Ld2410Parser::default().feed(&two).len(), 2);
}

#[test]
fn resyncs_after_garbage() {
    let mut p = Ld2410Parser::default();
    let mut noise = vec![
        0x00, 0xF4, 0xF3, 0x12, 0xFF, 0xF4, 0xF3, 0xF2, 0xF1, 0xFF, 0xFF,
    ]; // a fake header with a huge length
    noise.extend(frame_bytes(2, 0, 0, 80, 50));
    let frames = p.feed(&noise);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].stationary.distance_cm, 80);
    // A frame with a bad footer is skipped, the next good one still parses.
    let mut bad = frame_bytes(1, 100, 10, 0, 0);
    let n = bad.len();
    bad[n - 1] = 0x00;
    bad.extend(frame_bytes(1, 130, 10, 0, 0));
    let frames = Ld2410Parser::default().feed(&bad);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].moving.distance_cm, 130);
    // Non-report data types are ignored.
    let mut other = frame_bytes(1, 100, 10, 0, 0);
    other[6] = 0x01;
    assert!(Ld2410Parser::default().feed(&other).is_empty());
    // Pure noise leaves nothing behind that could grow forever.
    let mut p = Ld2410Parser::default();
    for _ in 0..100 {
        assert!(p.feed(&[0x11; 50]).is_empty());
    }
    assert!(p.buf.len() <= 3);
}

#[test]
fn far_targets_and_ignored_gates_are_dropped() {
    let f = |state, md, sd| Frame {
        state,
        moving: RadarTarget {
            distance_cm: md,
            energy: 50,
        },
        stationary: RadarTarget {
            distance_cm: sd,
            energy: 50,
        },
    };
    // Inside the range, nothing ignored.
    let r = filter_frame(&f(3, 100, 200), 300, &[]);
    assert!(r.moving.is_some() && r.stationary.is_some());
    assert_eq!(r.nearest_cm(), Some(100));
    // Beyond max distance: dropped.
    let r = filter_frame(&f(3, 100, 301), 300, &[]);
    assert!(r.moving.is_some() && r.stationary.is_none());
    assert!(!filter_frame(&f(1, 450, 0), 300, &[]).present());
    // Gate = distance / 75: 100 cm is gate 1, 200 cm is gate 2.
    assert_eq!(gate_of(100), 1);
    assert_eq!(gate_of(74), 0);
    let r = filter_frame(&f(3, 100, 200), 300, &[1]);
    assert!(r.moving.is_none() && r.stationary.is_some());
    assert!(!filter_frame(&f(3, 100, 200), 300, &[1, 2]).present());
    // The state byte decides what exists.
    assert!(!filter_frame(&f(0, 100, 100), 300, &[]).present());
    let r = filter_frame(&f(2, 100, 100), 300, &[]);
    assert!(r.moving.is_none() && r.stationary.is_some());
}
