//! The PTY layer: open a pseudo-terminal, start a program on it, resize it and poll it for output.

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;

/// A running program on a pseudo-terminal: the master side and the child process.
pub struct Pty {
    pub(super) master: std::fs::File,
    pub(super) child: std::process::Child,
}

/// Start `program args` on a fresh pseudo-terminal (own session, controlling terminal, `TERM=xterm-256color`).
pub fn spawn_pty(
    program: &str,
    args: &[String],
    cols: u16,
    rows: u16,
    cwd: Option<&std::path::Path>,
) -> std::io::Result<Pty> {
    let ws = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let (mut m, mut s) = (0i32, 0i32);
    // SAFETY: plain libc call with valid out-pointers; the fds are wrapped right after.
    let rc = unsafe { libc::openpty(&mut m, &mut s, std::ptr::null_mut(), std::ptr::null(), &ws) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: openpty returned two fresh descriptors that nothing else owns.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(m), OwnedFd::from_raw_fd(s)) };
    // SAFETY: fcntl on a descriptor we own.
    unsafe {
        libc::fcntl(master.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC);
    }
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY");
    if let Some(dir) = cwd.filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    cmd.stdin(slave.try_clone()?)
        .stdout(slave.try_clone()?)
        .stderr(slave);
    // SAFETY: only async-signal-safe calls (setsid, ioctl) run between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    let child = cmd.spawn()?;
    drop(cmd);
    Ok(Pty {
        master: std::fs::File::from(master),
        child,
    })
}

pub(super) fn set_winsize(master: &std::fs::File, cols: u16, rows: u16) {
    let ws = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: ioctl on a descriptor we own with a valid winsize pointer.
    unsafe {
        libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &ws);
    }
}

pub(super) fn poll_readable(fd: i32, timeout_ms: i32) -> (bool, bool) {
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd.
    let rc = unsafe { libc::poll(&mut p, 1, timeout_ms) };
    (
        rc > 0 && p.revents & libc::POLLIN != 0,
        rc > 0 && p.revents & (libc::POLLHUP | libc::POLLERR) != 0,
    )
}
