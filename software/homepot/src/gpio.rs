//! Linux GPIO character device (uAPI v2): `/dev/gpiochipN` and its ioctls, no sysfs.
//!
//! The Pi 5 header is on the RP1 chip (label `pinctrl-rp1`, usually `/dev/gpiochip4`; older
//! kernels `/dev/gpiochip0`). Everything here is "no hardware" friendly: on a PC, on another OS, with a
//! missing chip or a refused request the constructors return an `Err` / `None`, and callers just carry on
//! without that device. The missing chip is logged once, at info level, and never retried.
//!
//! * [`Chip::request_inputs`]  one or more input lines, pull-up / pull-down / none, optional edge events
//! * [`Chip::request_output`]  one output line
//! * [`Lines::values`] / [`Lines::set`]  polled reads and writes
//! * [`Lines::read_events`]  non-blocking edge events with kernel timestamps

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use anyhow::Result;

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

// ------------------------------------------------------------------ pure parts (tested everywhere)

const FLAG_INPUT: u64 = 1 << 2;
const FLAG_OUTPUT: u64 = 1 << 3;
const FLAG_EDGE_RISING: u64 = 1 << 4;
const FLAG_EDGE_FALLING: u64 = 1 << 5;
const FLAG_BIAS_PULL_UP: u64 = 1 << 8;
const FLAG_BIAS_PULL_DOWN: u64 = 1 << 9;
const FLAG_BIAS_DISABLED: u64 = 1 << 10;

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

// ------------------------------------------------------------------ Linux implementation

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ChipInfo {
        name: [u8; 32],
        label: [u8; 32],
        lines: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct LineAttribute {
        id: u32,
        padding: u32,
        value: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct LineConfigAttribute {
        attr: LineAttribute,
        mask: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct LineConfig {
        flags: u64,
        num_attrs: u32,
        padding: [u32; 5],
        attrs: [LineConfigAttribute; 10],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct LineRequest {
        offsets: [u32; 64],
        consumer: [u8; 32],
        config: LineConfig,
        num_lines: u32,
        event_buffer_size: u32,
        padding: [u32; 5],
        fd: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct LineValues {
        bits: u64,
        mask: u64,
    }

    const _: () = assert!(std::mem::size_of::<ChipInfo>() == 68);
    const _: () = assert!(std::mem::size_of::<LineConfig>() == 272);
    const _: () = assert!(std::mem::size_of::<LineRequest>() == 592);
    const _: () = assert!(std::mem::size_of::<LineValues>() == 16);

    /// `_IOC(dir, type, nr, size)` of the Linux ioctl encoding.
    pub const fn ioc(dir: u32, nr: u32, size: usize) -> u32 {
        (dir << 30) | ((size as u32) << 16) | (0xB4 << 8) | nr
    }
    const READ: u32 = 2;
    const RDWR: u32 = 3;
    pub const GET_CHIPINFO: u32 = ioc(READ, 0x01, std::mem::size_of::<ChipInfo>());
    pub const GET_LINE: u32 = ioc(RDWR, 0x07, std::mem::size_of::<LineRequest>());
    pub const GET_VALUES: u32 = ioc(RDWR, 0x0E, std::mem::size_of::<LineValues>());
    pub const SET_VALUES: u32 = ioc(RDWR, 0x0F, std::mem::size_of::<LineValues>());

    fn ioctl<T>(fd: RawFd, request: u32, arg: &mut T) -> std::io::Result<()> {
        // SAFETY: `arg` is a live, correctly sized repr(C) struct for this request number.
        let rc = unsafe { libc::ioctl(fd, request as _, arg as *mut T) };
        if rc < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn c_string(raw: &[u8]) -> String {
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        String::from_utf8_lossy(&raw[..end]).into_owned()
    }

    pub struct Chip {
        file: std::fs::File,
        pub path: PathBuf,
        pub label: String,
    }

    impl Chip {
        pub fn open_path(path: &Path) -> Result<Self> {
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)?;
            let mut info = ChipInfo {
                name: [0; 32],
                label: [0; 32],
                lines: 0,
            };
            ioctl(file.as_raw_fd(), GET_CHIPINFO, &mut info)?;
            Ok(Self {
                file,
                path: path.to_owned(),
                label: c_string(&info.label),
            })
        }

        /// Labels of the chips in `/dev`, for [`pick_chip`].
        pub fn list() -> Vec<(PathBuf, String)> {
            let mut out = Vec::new();
            for entry in std::fs::read_dir("/dev").into_iter().flatten().flatten() {
                let path = entry.path();
                let is_chip = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("gpiochip"));
                if !is_chip {
                    continue;
                }
                if let Ok(chip) = Chip::open_path(&path) {
                    out.push((path, chip.label));
                }
            }
            out.sort();
            out
        }

        fn request(
            &self,
            offsets: &[u32],
            flags: u64,
            output_values: u64,
            consumer: &str,
        ) -> Result<Lines> {
            anyhow::ensure!(
                !offsets.is_empty() && offsets.len() <= 64,
                "1 to 64 GPIO lines per request"
            );
            // SAFETY: all-zero is a valid value for this plain-data C struct.
            let mut req: LineRequest = unsafe { std::mem::zeroed() };
            req.offsets[..offsets.len()].copy_from_slice(offsets);
            for (dst, src) in req.consumer.iter_mut().zip(consumer.bytes().take(31)) {
                *dst = src;
            }
            req.num_lines = offsets.len() as u32;
            req.config.flags = flags;
            if flags & FLAG_OUTPUT != 0 {
                // attribute id 2 = output values (bit i = line i)
                req.config.num_attrs = 1;
                req.config.attrs[0].attr.id = 2;
                req.config.attrs[0].attr.value = output_values;
                req.config.attrs[0].mask = (1u64 << offsets.len()) - 1;
            }
            if flags & (FLAG_EDGE_RISING | FLAG_EDGE_FALLING) != 0 {
                req.event_buffer_size = 64;
            }
            ioctl(self.file.as_raw_fd(), GET_LINE, &mut req).map_err(|e| {
                anyhow::anyhow!("GPIO lines {offsets:?} on {}: {e}", self.path.display())
            })?;
            // SAFETY: the kernel just handed us this fd; nothing else owns it.
            let fd = unsafe { OwnedFd::from_raw_fd(req.fd) };
            // Reads of edge events must never block the caller.
            // SAFETY: plain fcntl calls on an fd we own.
            unsafe {
                let fl = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
                libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, fl | libc::O_NONBLOCK);
            }
            Ok(Lines {
                fd,
                offsets: offsets.to_vec(),
            })
        }

        pub fn request_inputs(
            &self,
            offsets: &[u32],
            pull: Pull,
            edge: Edge,
            consumer: &str,
        ) -> Result<Lines> {
            self.request(offsets, input_flags(pull, edge), 0, consumer)
        }

        pub fn request_output(
            &self,
            offset: u32,
            initial_high: bool,
            consumer: &str,
        ) -> Result<Lines> {
            self.request(&[offset], FLAG_OUTPUT, initial_high as u64, consumer)
        }
    }

    /// One request: one or more lines of the same chip, all inputs or all outputs.
    pub struct Lines {
        fd: OwnedFd,
        offsets: Vec<u32>,
    }

    impl Lines {
        /// Levels as bits: bit `i` is the line `offsets()[i]` (1 = high).
        pub fn values(&self) -> Result<u64> {
            let mut v = LineValues {
                bits: 0,
                mask: (1u64 << self.offsets.len()) - 1,
            };
            ioctl(self.fd.as_raw_fd(), GET_VALUES, &mut v)?;
            Ok(v.bits)
        }

        /// Level of one line of the request.
        pub fn get(&self, index: usize) -> Result<bool> {
            Ok(self.values()? >> index & 1 == 1)
        }

        pub fn set(&self, index: usize, high: bool) -> Result<()> {
            let mut v = LineValues {
                bits: (high as u64) << index,
                mask: 1 << index,
            };
            ioctl(self.fd.as_raw_fd(), SET_VALUES, &mut v)?;
            Ok(())
        }

        /// All edge events waiting right now (does not block).
        pub fn read_events(&self) -> Vec<EdgeEvent> {
            let mut out = Vec::new();
            let mut buf = [0u8; 48 * 16];
            loop {
                // SAFETY: reading into a stack buffer of the stated length.
                let n =
                    unsafe { libc::read(self.fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    break;
                }
                out.extend(
                    buf[..n as usize]
                        .chunks_exact(48)
                        .filter_map(parse_edge_event),
                );
            }
            out
        }

        /// Wait until an edge event is waiting or `timeout_ms` passed. Returns true when there is one.
        pub fn wait_event(&self, timeout_ms: i32) -> bool {
            let mut p = libc::pollfd {
                fd: self.fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid pollfd.
            let rc = unsafe { libc::poll(&mut p, 1, timeout_ms) };
            rc > 0 && p.revents & libc::POLLIN != 0
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod sys {
    use super::*;

    pub struct Chip {
        pub path: PathBuf,
        pub label: String,
    }

    impl Chip {
        pub fn open_path(_: &Path) -> Result<Self> {
            anyhow::bail!("GPIO character devices exist on Linux only")
        }
        pub fn list() -> Vec<(PathBuf, String)> {
            Vec::new()
        }
        pub fn request_inputs(&self, _: &[u32], _: Pull, _: Edge, _: &str) -> Result<Lines> {
            anyhow::bail!("no GPIO on this OS")
        }
        pub fn request_output(&self, _: u32, _: bool, _: &str) -> Result<Lines> {
            anyhow::bail!("no GPIO on this OS")
        }
    }

    pub struct Lines {
        offsets: Vec<u32>,
    }

    impl Lines {
        pub fn values(&self) -> Result<u64> {
            anyhow::bail!("no GPIO on this OS")
        }
        pub fn get(&self, _: usize) -> Result<bool> {
            anyhow::bail!("no GPIO on this OS")
        }
        pub fn set(&self, _: usize, _: bool) -> Result<()> {
            anyhow::bail!("no GPIO on this OS")
        }
        pub fn read_events(&self) -> Vec<EdgeEvent> {
            Vec::new()
        }
        pub fn wait_event(&self, _: i32) -> bool {
            false
        }
    }
}

pub use sys::{Chip, Lines};

// ------------------------------------------------------------------ the one shared chip

static CHIP: OnceLock<Option<Arc<Chip>>> = OnceLock::new();

/// The Pi header chip, opened once. `None` = no GPIO hardware (logged once at info level).
pub fn chip() -> Option<Arc<Chip>> {
    CHIP.get_or_init(|| {
        if std::env::var_os("HOMEPOT_NO_GPIO").is_some() {
            tracing::info!("GPIO: disabled by HOMEPOT_NO_GPIO");
            return None;
        }
        let chosen = pick_chip(&Chip::list()).and_then(|p| Chip::open_path(&p).ok());
        match chosen {
            Some(chip) => {
                tracing::info!("GPIO: using {} ({})", chip.path.display(), chip.label);
                Some(Arc::new(chip))
            }
            None => {
                tracing::info!(
                    "GPIO: no gpiochip found; hardware buttons, knob, radar and power pins are off"
                );
                None
            }
        }
    })
    .clone()
}

/// True when the GPIO chip exists (used to gate dangerous actions like power off).
pub fn available() -> bool {
    chip().is_some()
}

/// Request input lines on the shared chip. `None` = no hardware or refused (one info line, no retry).
pub fn inputs(offsets: &[u32], pull: Pull, edge: Edge, consumer: &str) -> Option<Lines> {
    let chip = chip()?;
    match chip.request_inputs(offsets, pull, edge, consumer) {
        Ok(l) => Some(l),
        Err(e) => {
            tracing::info!("GPIO input {consumer} unavailable: {e:#}");
            None
        }
    }
}

/// Request one output line on the shared chip. `None` = no hardware or refused.
pub fn output(offset: u32, initial_high: bool, consumer: &str) -> Option<Lines> {
    let chip = chip()?;
    match chip.request_output(offset, initial_high, consumer) {
        Ok(l) => Some(l),
        Err(e) => {
            tracing::info!("GPIO output {consumer} unavailable: {e:#}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
