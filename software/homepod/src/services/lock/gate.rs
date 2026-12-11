//! Who may change the PIN, and the `ensure` check used by tools.

use super::areas::Area;
use super::service::allowed;
use anyhow::Result;

/// Verdict of [`pin_change_gate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinChangeGate {
    Allowed,
    /// No PIN yet and the request came over the network.
    NeedLoopback,
    /// A PIN is set, the session is open, and a network client gave no old PIN.
    NeedOldPin,
}

/// May the web panel (which has no login) set, change or remove the PIN? Without a PIN anyone on the LAN could
/// set the first one and lock the owner out, so the first PIN can only be set from the device itself
/// (loopback). With a PIN, a network client must give the old PIN even while the session is open; a
/// loopback client on an open session may change it without. While locked, `LockService::set_pin` always
/// demands the old PIN.
pub fn pin_change_gate(
    has_pin: bool,
    locked: bool,
    from_loopback: bool,
    old_given: bool,
) -> PinChangeGate {
    if !has_pin {
        return if from_loopback {
            PinChangeGate::Allowed
        } else {
            PinChangeGate::NeedLoopback
        };
    }
    if locked || from_loopback || old_given {
        PinChangeGate::Allowed
    } else {
        PinChangeGate::NeedOldPin
    }
}

/// `Ok` while `area` is open; otherwise the error text every guarded entry point gives back. Tools that return
/// meeting, receipt or email content call this themselves, so they stay closed even if a caller skips `tool_area`.
pub fn ensure(area: Area) -> Result<()> {
    anyhow::ensure!(
        allowed(area),
        "The privacy lock is closed. Ask the user to unlock Dexa with Face ID or their PIN."
    );
    Ok(())
}
