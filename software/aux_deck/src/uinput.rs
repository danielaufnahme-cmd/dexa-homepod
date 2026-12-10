//! Virtual keyboard and relative mouse through `/dev/uinput` (legacy `uinput_user_dev` setup, plain libc).

use crate::keys::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, KEY_MAX_USED};
use crate::sink::InputSink;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

const UI_DEV_CREATE: u64 = 0x5501;
const UI_DEV_DESTROY: u64 = 0x5502;
const UI_SET_EVBIT: u64 = 0x4004_5564;
const UI_SET_KEYBIT: u64 = 0x4004_5565;
const UI_SET_RELBIT: u64 = 0x4004_5566;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const BUS_VIRTUAL: u16 = 0x06;

#[repr(C)]
struct UserDev {
    name: [u8; 80],
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
    ff_effects_max: u32,
    absmax: [i32; 64],
    absmin: [i32; 64],
    absfuzz: [i32; 64],
    absflat: [i32; 64],
}

struct Device {
    file: File,
    failed_once: bool,
}

impl Device {
    fn create(path: &str, name: &str, keys: &[u16], rels: &[u16]) -> io::Result<Device> {
        let mut file = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        let fd = file.as_raw_fd();
        let set = |req: u64, val: u16| -> io::Result<()> {
            // SAFETY: plain ioctl with an int argument on a descriptor we own.
            let r = unsafe { libc::ioctl(fd, req as libc::Ioctl, val as libc::c_int) };
            if r < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        };
        set(UI_SET_EVBIT, EV_KEY)?;
        set(UI_SET_EVBIT, EV_SYN)?;
        for &k in keys {
            set(UI_SET_KEYBIT, k)?;
        }
        if !rels.is_empty() {
            set(UI_SET_EVBIT, EV_REL)?;
            for &r in rels {
                set(UI_SET_RELBIT, r)?;
            }
        }
        let mut dev = UserDev {
            name: [0; 80],
            bustype: BUS_VIRTUAL,
            vendor: 0x1d6b,
            product: 0x0a01,
            version: 1,
            ff_effects_max: 0,
            absmax: [0; 64],
            absmin: [0; 64],
            absfuzz: [0; 64],
            absflat: [0; 64],
        };
        dev.name[..name.len().min(79)].copy_from_slice(&name.as_bytes()[..name.len().min(79)]);
        // SAFETY: UserDev is repr(C) plain data; we view it as bytes for the one write the kernel expects.
        let bytes = unsafe {
            std::slice::from_raw_parts(
                &dev as *const UserDev as *const u8,
                std::mem::size_of::<UserDev>(),
            )
        };
        file.write_all(bytes)?;
        // SAFETY: UI_DEV_CREATE takes no argument.
        if unsafe { libc::ioctl(fd, UI_DEV_CREATE as libc::Ioctl) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Device {
            file,
            failed_once: false,
        })
    }

    fn emit(&mut self, kind: u16, code: u16, value: i32) {
        let ev = libc::input_event {
            time: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
            type_: kind,
            code,
            value,
        };
        // SAFETY: input_event is plain data.
        let bytes = unsafe {
            std::slice::from_raw_parts(
                &ev as *const libc::input_event as *const u8,
                std::mem::size_of::<libc::input_event>(),
            )
        };
        if let Err(e) = self.file.write_all(bytes) {
            if !self.failed_once {
                eprintln!("homepod-aux: uinput write failed: {e}");
                self.failed_once = true;
            }
        }
    }

    fn sync(&mut self) {
        self.emit(EV_SYN, 0, 0);
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: no argument.
        unsafe { libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY as libc::Ioctl) };
    }
}

pub struct Uinput {
    kbd: Device,
    mouse: Device,
}

impl Uinput {
    pub fn open() -> io::Result<Uinput> {
        let path = "/dev/uinput";
        let keys: Vec<u16> = (1..=KEY_MAX_USED).collect();
        let kbd = Device::create(path, "Dexa HomePod Aux Keyboard", &keys, &[])?;
        let mouse = Device::create(
            path,
            "Dexa HomePod Aux Mouse",
            &[BTN_LEFT, BTN_RIGHT, BTN_MIDDLE],
            &[REL_X, REL_Y, REL_WHEEL, REL_HWHEEL],
        )?;
        Ok(Uinput { kbd, mouse })
    }
}

impl InputSink for Uinput {
    fn key(&mut self, code: u16, down: bool) {
        self.kbd.emit(EV_KEY, code, down as i32);
        self.kbd.sync();
    }
    fn rel(&mut self, dx: i32, dy: i32) {
        if dx != 0 {
            self.mouse.emit(EV_REL, REL_X, dx);
        }
        if dy != 0 {
            self.mouse.emit(EV_REL, REL_Y, dy);
        }
        self.mouse.sync();
    }
    fn wheel(&mut self, v: i32, h: i32) {
        if v != 0 {
            self.mouse.emit(EV_REL, REL_WHEEL, v);
        }
        if h != 0 {
            self.mouse.emit(EV_REL, REL_HWHEEL, h);
        }
        self.mouse.sync();
    }
    fn button(&mut self, code: u16, down: bool) {
        self.mouse.emit(EV_KEY, code, down as i32);
        self.mouse.sync();
    }
}
