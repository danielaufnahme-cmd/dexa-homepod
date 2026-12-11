//! Linux implementation: `/dev/gpiochipN` and its uAPI v2 ioctls.

use std::path::{Path, PathBuf};

use anyhow::Result;

use super::flags::{
    input_flags, parse_edge_event, FLAG_EDGE_FALLING, FLAG_EDGE_RISING, FLAG_OUTPUT,
};
use super::types::{Edge, EdgeEvent, Pull};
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

    pub fn request_output(&self, offset: u32, initial_high: bool, consumer: &str) -> Result<Lines> {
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
            let n = unsafe { libc::read(self.fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
            out.extend(
                buf[..n as usize]
                    .as_chunks::<48>()
                    .0
                    .iter()
                    .filter_map(|raw| parse_edge_event(raw)),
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
