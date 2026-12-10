//! Key repeat timing (software repeat: every repeat is a full tap).

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RepeatTiming {
    pub delay_ms: u64,
    pub interval_ms: u64,
}

impl Default for RepeatTiming {
    fn default() -> Self {
        RepeatTiming {
            delay_ms: 400,
            interval_ms: 40,
        }
    }
}

impl RepeatTiming {
    /// How many repeats are due after the key has been held `held_ms` (0 before the delay).
    pub fn due(&self, held_ms: u64) -> u64 {
        if held_ms < self.delay_ms {
            0
        } else {
            1 + (held_ms - self.delay_ms) / self.interval_ms.max(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_before_delay_then_steady() {
        let t = RepeatTiming {
            delay_ms: 400,
            interval_ms: 40,
        };
        assert_eq!(t.due(0), 0);
        assert_eq!(t.due(399), 0);
        assert_eq!(t.due(400), 1);
        assert_eq!(t.due(439), 1);
        assert_eq!(t.due(440), 2);
        assert_eq!(t.due(1000), 16);
    }

    #[test]
    fn zero_interval_does_not_divide_by_zero() {
        let t = RepeatTiming {
            delay_ms: 10,
            interval_ms: 0,
        };
        assert_eq!(t.due(20), 11);
    }
}
