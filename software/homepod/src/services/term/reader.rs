//! One terminal session's lifetime: hang up the child process group and the thread that reads its output.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::bus::{Bus, Event};

use super::pty::poll_readable;
use super::service::Session;
use super::*;

pub(super) fn kill_session(pid: i32, alive: &Arc<AtomicBool>) {
    // The child leads its own session/process group (setsid), so `-pid` reaches everything it started.
    // SAFETY: kill(2) with a pid we spawned and have not yet reaped (alive is still true).
    if alive.load(Ordering::SeqCst) {
        unsafe { libc::kill(-pid, libc::SIGHUP) };
        let alive = alive.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            if alive.load(Ordering::SeqCst) {
                // SAFETY: still not reaped, so the pid has not been reused.
                unsafe { libc::kill(-pid, libc::SIGKILL) };
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_reader(
    mut reader: std::fs::File,
    mut writer: std::fs::File,
    child: &mut std::process::Child,
    screen: Arc<Mutex<Screen>>,
    offset: Arc<Mutex<usize>>,
    last_input: Arc<Mutex<Instant>>,
    alive: Arc<AtomicBool>,
    bus: Bus,
    idle: Duration,
    gen: u64,
    slot: Arc<Mutex<Option<Session>>>,
) {
    let fd = reader.as_raw_fd();
    let mut buf = [0u8; 4096];
    let mut dirty = false;
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let mut note = "closed";
    let pid = child.id() as i32;
    loop {
        let (readable, hup) = poll_readable(fd, if dirty { 30 } else { 500 });
        if readable {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let reply = {
                        let mut s = screen.lock().unwrap();
                        s.feed(&buf[..n]);
                        s.take_reply()
                    };
                    if !reply.is_empty() {
                        let _ = writer.write_all(&reply);
                    }
                    dirty = true;
                }
            }
        } else if hup {
            break;
        }
        if dirty && last_emit.elapsed() >= Duration::from_millis(30) {
            let off = *offset.lock().unwrap();
            bus.emit(Event::TermOutput(
                screen.lock().unwrap().view(off, true, ""),
            ));
            last_emit = Instant::now();
            dirty = false;
        }
        if last_input.lock().unwrap().elapsed() > idle {
            note = "idle timeout";
            kill_session(pid, &alive);
            // keep looping: the HUP arrives when the child is gone
            *last_input.lock().unwrap() = Instant::now();
        }
    }
    let _ = child.wait();
    alive.store(false, Ordering::SeqCst);
    // Final picture: whatever the program printed last, marked closed.
    let mut view = screen.lock().unwrap().view(0, false, note);
    view.cursor_visible = false;
    {
        let mut g = slot.lock().unwrap();
        if g.as_ref().is_some_and(|s| s.gen == gen) {
            *g = None;
        }
    }
    bus.emit(Event::TermOutput(view));
}
