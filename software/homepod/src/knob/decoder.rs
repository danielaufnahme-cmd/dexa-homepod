//! Quadrature decoder: turns CLK/DT pin levels into clockwise / counter-clockwise detents.

/// Full-step quadrature decoder (one step per detent). Both pins idle high (pull-ups).
/// Bounces and impossible jumps never produce a step: the state machine only completes a step after
/// a full, valid four-phase sequence.
#[derive(Debug, Clone)]
pub struct QuadratureDecoder {
    state: u8,
    invert: bool,
}

const R_START: u8 = 0x0;
const R_CW_FINAL: u8 = 0x1;
const R_CW_BEGIN: u8 = 0x2;
const R_CW_NEXT: u8 = 0x3;
const R_CCW_BEGIN: u8 = 0x4;
const R_CCW_FINAL: u8 = 0x5;
const R_CCW_NEXT: u8 = 0x6;
const DIR_CW: u8 = 0x10;
const DIR_CCW: u8 = 0x20;

/// Rows: state. Columns: pin state `(clk << 1) | dt`.
const TABLE: [[u8; 4]; 7] = [
    [R_START, R_CW_BEGIN, R_CCW_BEGIN, R_START],
    [R_CW_NEXT, R_START, R_CW_FINAL, R_START | DIR_CW],
    [R_CW_NEXT, R_CW_BEGIN, R_START, R_START],
    [R_CW_NEXT, R_CW_BEGIN, R_CW_FINAL, R_START],
    [R_CCW_NEXT, R_START, R_CCW_BEGIN, R_START],
    [R_CCW_NEXT, R_CCW_FINAL, R_START, R_START | DIR_CCW],
    [R_CCW_NEXT, R_CCW_FINAL, R_CCW_BEGIN, R_START],
];

impl QuadratureDecoder {
    pub fn new(invert: bool) -> Self {
        Self {
            state: R_START,
            invert,
        }
    }

    /// Feed the pin levels after any edge. `Some(+1)` clockwise detent, `Some(-1)` counter-clockwise.
    pub fn update(&mut self, clk: bool, dt: bool) -> Option<i32> {
        let pins = ((clk as usize) << 1) | dt as usize;
        let next = TABLE[(self.state & 0x0f) as usize][pins];
        self.state = next;
        let dir = match next & 0x30 {
            DIR_CW => 1,
            DIR_CCW => -1,
            _ => return None,
        };
        Some(if self.invert { -dir } else { dir })
    }
}
