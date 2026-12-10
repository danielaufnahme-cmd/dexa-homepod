//! Sticky modifiers: one tap latches for the next key, a quick second tap locks, another tap clears.

use crate::keys::{KEY_LEFTALT, KEY_LEFTCTRL, KEY_LEFTMETA, KEY_LEFTSHIFT};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mod {
    Shift,
    Ctrl,
    Alt,
    Super,
}

impl Mod {
    pub const ALL: [Mod; 4] = [Mod::Shift, Mod::Ctrl, Mod::Alt, Mod::Super];

    pub fn code(self) -> u16 {
        match self {
            Mod::Shift => KEY_LEFTSHIFT,
            Mod::Ctrl => KEY_LEFTCTRL,
            Mod::Alt => KEY_LEFTALT,
            Mod::Super => KEY_LEFTMETA,
        }
    }

    fn idx(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Off,
    Latched,
    Locked,
}

/// Two taps within this time lock the modifier.
pub const DOUBLE_TAP_MS: u64 = 500;

#[derive(Default)]
pub struct Sticky {
    levels: [Option<Level>; 4],
    last_tap: [u64; 4],
}

impl Sticky {
    pub fn level(&self, m: Mod) -> Level {
        self.levels[m.idx()].unwrap_or(Level::Off)
    }

    pub fn tap(&mut self, m: Mod, now_ms: u64) {
        let i = m.idx();
        let next = match self.level(m) {
            Level::Off => Level::Latched,
            Level::Latched if now_ms.saturating_sub(self.last_tap[i]) <= DOUBLE_TAP_MS => {
                Level::Locked
            }
            Level::Latched | Level::Locked => Level::Off,
        };
        self.levels[i] = Some(next);
        self.last_tap[i] = now_ms;
    }

    /// Modifiers to hold around the next key press, in fixed order. Latched ones are used up; locked stay.
    pub fn consume(&mut self) -> Vec<Mod> {
        let mut out = Vec::new();
        for m in Mod::ALL {
            match self.level(m) {
                Level::Off => {}
                Level::Latched => {
                    out.push(m);
                    self.levels[m.idx()] = Some(Level::Off);
                }
                Level::Locked => out.push(m),
            }
        }
        out
    }

    pub fn active(&self, m: Mod) -> bool {
        self.level(m) != Level::Off
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_tap_latches_for_one_key() {
        let mut s = Sticky::default();
        s.tap(Mod::Shift, 0);
        assert_eq!(s.level(Mod::Shift), Level::Latched);
        assert_eq!(s.consume(), vec![Mod::Shift]);
        assert_eq!(s.level(Mod::Shift), Level::Off);
        assert!(s.consume().is_empty());
    }

    #[test]
    fn double_tap_locks_until_tapped_again() {
        let mut s = Sticky::default();
        s.tap(Mod::Ctrl, 1000);
        s.tap(Mod::Ctrl, 1300);
        assert_eq!(s.level(Mod::Ctrl), Level::Locked);
        assert_eq!(s.consume(), vec![Mod::Ctrl]);
        assert_eq!(s.consume(), vec![Mod::Ctrl]);
        s.tap(Mod::Ctrl, 5000);
        assert_eq!(s.level(Mod::Ctrl), Level::Off);
    }

    #[test]
    fn slow_second_tap_clears() {
        let mut s = Sticky::default();
        s.tap(Mod::Alt, 0);
        s.tap(Mod::Alt, 2000);
        assert_eq!(s.level(Mod::Alt), Level::Off);
    }

    #[test]
    fn several_modifiers_combine_in_fixed_order() {
        let mut s = Sticky::default();
        s.tap(Mod::Super, 0);
        s.tap(Mod::Shift, 10);
        assert_eq!(s.consume(), vec![Mod::Shift, Mod::Super]);
    }
}
