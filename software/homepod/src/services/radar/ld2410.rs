//! LD2410 radar module frame parser and target filtering.

use super::*;

/// One basic-target report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// 0 none, 1 moving, 2 stationary, 3 both.
    pub state: u8,
    pub moving: RadarTarget,
    pub stationary: RadarTarget,
}

pub(super) const HEADER: [u8; 4] = [0xF4, 0xF3, 0xF2, 0xF1];
pub(super) const FOOTER: [u8; 4] = [0xF8, 0xF7, 0xF6, 0xF5];
/// Report frames are about 13 bytes of data; anything much bigger is garbage.
pub(super) const MAX_DATA_LEN: usize = 64;

/// Byte-stream parser: `F4 F3 F2 F1 <len LE u16> <data> F8 F7 F6 F5`, data type `0x02` = basic target.
/// It resyncs after garbage and copes with frames split over several reads.
#[derive(Debug, Default)]
pub struct Ld2410Parser {
    pub(super) buf: Vec<u8>,
}

impl Ld2410Parser {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Frame> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            // Throw away everything before the next header (keep a possible partial header at the end).
            match self.buf.windows(4).position(|w| w == HEADER) {
                Some(0) => {}
                Some(n) => {
                    self.buf.drain(..n);
                }
                None => {
                    let keep = self.buf.len().min(3);
                    let drop = self.buf.len() - keep;
                    self.buf.drain(..drop);
                    break;
                }
            }
            if self.buf.len() < 6 {
                break;
            }
            let len = u16::from_le_bytes([self.buf[4], self.buf[5]]) as usize;
            if len == 0 || len > MAX_DATA_LEN {
                self.buf.drain(..1); // not a real header: look further
                continue;
            }
            let total = 6 + len + 4;
            if self.buf.len() < total {
                break; // wait for the rest
            }
            if self.buf[6 + len..total] != FOOTER {
                self.buf.drain(..1);
                continue;
            }
            if let Some(frame) = parse_data(&self.buf[6..6 + len]) {
                out.push(frame);
            }
            self.buf.drain(..total);
        }
        out
    }
}

pub(super) fn parse_data(d: &[u8]) -> Option<Frame> {
    // type 0x02, head 0xAA, state, moving (dist u16, energy), stationary (dist u16, energy), detect dist u16, tail 0x55 0x00
    if d.len() < 11 || d[0] != 0x02 || d[1] != 0xAA {
        return None;
    }
    let target = |i: usize| RadarTarget {
        distance_cm: u16::from_le_bytes([d[i], d[i + 1]]),
        energy: d[i + 2],
    };
    Some(Frame {
        state: d[2],
        moving: target(3),
        stationary: target(6),
    })
}

/// The targets of one frame that are real: reported by the state byte, inside `max_distance_cm` and not
/// in an ignored gate (gate = distance / 75 cm).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reading {
    pub moving: Option<RadarTarget>,
    pub stationary: Option<RadarTarget>,
}

impl Reading {
    pub fn present(&self) -> bool {
        self.moving.is_some() || self.stationary.is_some()
    }

    /// Distance of the nearest target.
    pub fn nearest_cm(&self) -> Option<u32> {
        [self.moving, self.stationary]
            .into_iter()
            .flatten()
            .map(|t| t.distance_cm as u32)
            .min()
    }
}

pub fn gate_of(distance_cm: u16) -> u32 {
    distance_cm as u32 / 75
}

pub fn filter_frame(f: &Frame, max_distance_cm: u32, ignored_gates: &[u32]) -> Reading {
    let keep = |t: RadarTarget| {
        (t.distance_cm as u32 <= max_distance_cm
            && !ignored_gates.contains(&gate_of(t.distance_cm)))
        .then_some(t)
    };
    Reading {
        moving: (f.state & 1 != 0).then(|| keep(f.moving)).flatten(),
        stationary: (f.state & 2 != 0).then(|| keep(f.stationary)).flatten(),
    }
}
