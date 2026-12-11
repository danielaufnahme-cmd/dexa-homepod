//! Which PC macro / output names are valid, and when the privacy lock blocks them.

/// Names the PC may be asked to run: letters, digits and `_ - .`, never a command line.
pub fn valid_macro_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

pub(super) fn valid_output(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

/// Err while the privacy lock keeps `area` closed (always Ok when no PIN is set).
pub(super) fn lock_open(area: crate::services::lock::Area) -> Result<(), String> {
    if crate::services::lock::allowed(area) {
        Ok(())
    } else {
        Err("The privacy lock is closed. Unlock Dexa first.".into())
    }
}

/// Macros that still run while the privacy lock is closed: locking the PC screen only protects.
pub fn macro_needs_unlock(id: &str) -> bool {
    id != "lock"
}
