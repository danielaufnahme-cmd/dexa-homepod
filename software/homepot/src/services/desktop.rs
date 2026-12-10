//! Desktop Mode switch (`Command::EnterDesktopMode`, from Tools -> Desktop).
//!
//! Only the device build (`pi` feature) with the helper `/usr/local/bin/homepod-desktop` installed acts, and only
//! while the privacy lock area Desktop is open. The helper is started detached through
//! `sudo -n /usr/local/bin/homepod-desktop --from-service` (argv only, no shell; the sudoers rule allows exactly
//! that command). On any other machine this answers with a toast and does nothing: it never stops a service or
//! starts a compositor there.

use std::path::Path;
use std::process::{Command as Proc, Stdio};
use std::sync::Arc;

use crate::bus::{Command, Event};
use crate::services::lock::{self, Area};
use crate::services::ServiceState;

pub const HELPER: &str = "/usr/local/bin/homepod-desktop";
const ONLY_DEVICE: &str = "Desktop Mode is only available on the device";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// The privacy lock keeps Desktop closed.
    Locked,
    /// Not the device build, or the helper is not installed.
    Unavailable,
    Go,
}

/// The whole policy, with its inputs made explicit so it can be tested.
pub fn decide(lock_open: bool, helper_installed: bool, device_build: bool) -> Decision {
    if !lock_open {
        Decision::Locked
    } else if !device_build || !helper_installed {
        Decision::Unavailable
    } else {
        Decision::Go
    }
}

/// The toast for a refusal.
pub fn refusal_text(d: Decision) -> Option<&'static str> {
    match d {
        Decision::Locked => Some("The privacy lock is closed. Unlock Dexa first."),
        Decision::Unavailable => Some(ONLY_DEVICE),
        Decision::Go => None,
    }
}

/// argv of the detached start (first item is the program).
pub fn start_argv() -> [&'static str; 4] {
    ["sudo", "-n", HELPER, "--from-service"]
}

fn start() -> std::io::Result<()> {
    let argv = start_argv();
    let mut c = Proc::new(argv[0]);
    c.args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    // Not waited for: the helper stops this very service.
    c.spawn().map(|_| ())
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut cmds = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match cmds.recv().await {
                Ok(Command::EnterDesktopMode) => {
                    let d = decide(
                        lock::allowed(Area::Desktop),
                        Path::new(HELPER).exists(),
                        cfg!(feature = "pi"),
                    );
                    match refusal_text(d) {
                        Some(t) => st.bus.emit(Event::Toast(t.into())),
                        None => match start() {
                            Ok(()) => st
                                .bus
                                .emit(Event::Toast("Switching to Desktop Mode...".into())),
                            Err(e) => st
                                .bus
                                .emit(Event::Toast(format!("Desktop Mode did not start: {e}"))),
                        },
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_decision_covers_every_case() {
        assert_eq!(decide(false, true, true), Decision::Locked);
        assert_eq!(decide(false, false, false), Decision::Locked);
        assert_eq!(decide(true, false, true), Decision::Unavailable);
        assert_eq!(decide(true, true, false), Decision::Unavailable);
        assert_eq!(decide(true, true, true), Decision::Go);
        assert_eq!(
            refusal_text(Decision::Unavailable),
            Some("Desktop Mode is only available on the device")
        );
        assert!(refusal_text(Decision::Go).is_none());
    }

    #[test]
    fn the_start_command_is_one_fixed_argv() {
        assert_eq!(
            start_argv(),
            [
                "sudo",
                "-n",
                "/usr/local/bin/homepod-desktop",
                "--from-service"
            ]
        );
    }
}
