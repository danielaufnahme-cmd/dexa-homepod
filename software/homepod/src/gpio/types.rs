//! Plain value types of the GPIO layer: pull mode, edge selection and edge events.

/// Pull resistor of an input line.
#[allow(dead_code)] // the whole variant set is the module's API; the Pi wiring uses some of it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pull {
    None,
    Up,
    Down,
}

/// Which edges produce events on an input line.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    None,
    Rising,
    Falling,
    Both,
}

/// One edge seen by the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeEvent {
    /// Line offset on the chip (BCM number on the Pi header).
    pub offset: u32,
    pub rising: bool,
    /// Kernel timestamp in nanoseconds (monotonic clock).
    pub timestamp_ns: u64,
}
