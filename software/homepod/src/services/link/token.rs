//! Pairing-token check for the PC link (constant-time compare).

/// Compare two byte strings without stopping at the first difference.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u64;
    for i in 0..a.len().max(b.len()) {
        diff |= u64::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

/// Is `presented` the configured pairing token? No (or empty) configured token = never.
pub fn token_ok(configured: Option<&str>, presented: Option<&str>) -> bool {
    match (configured, presented) {
        (Some(c), Some(p)) if !c.is_empty() => ct_eq(c.as_bytes(), p.trim().as_bytes()),
        _ => false,
    }
}
