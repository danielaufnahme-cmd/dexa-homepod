//! PIN storage: Argon2id hashing, constant-time compare and the lockout schedule.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub(super) const KDF_M_KIB: u32 = 8 * 1024;
pub(super) const KDF_T: u32 = 2;
pub(super) const KDF_P: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PinRecord {
    pub salt: String,
    pub hash: String,
    pub m: u32,
    pub t: u32,
    pub p: u32,
}

pub(super) fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub(super) fn from_hex(s: &str) -> Option<Vec<u8>> {
    s.len().is_multiple_of(2).then_some(())?;
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// A PIN is exactly four ASCII digits.
pub fn valid_pin(pin: &str) -> bool {
    pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit())
}

pub(super) fn derive(pin: &str, salt: &[u8], m: u32, t: u32, p: u32) -> Result<[u8; 32]> {
    let params = argon2::Params::new(m, t, p, Some(32))
        .map_err(|e| anyhow::anyhow!("argon2 params: {e}"))?;
    let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = [0u8; 32];
    a.hash_password_into(pin.as_bytes(), salt, &mut out)
        .map_err(|e| anyhow::anyhow!("argon2: {e}"))?;
    Ok(out)
}

pub fn hash_pin(pin: &str) -> Result<PinRecord> {
    let mut salt = [0u8; 16];
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut salt))
        .context("no random source for the PIN salt")?;
    let hash = derive(pin, &salt, KDF_M_KIB, KDF_T, KDF_P)?;
    Ok(PinRecord {
        salt: to_hex(&salt),
        hash: to_hex(&hash),
        m: KDF_M_KIB,
        t: KDF_T,
        p: KDF_P,
    })
}

/// Constant-time comparison.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn pin_matches(rec: &PinRecord, pin: &str) -> bool {
    let (Some(salt), Some(want)) = (from_hex(&rec.salt), from_hex(&rec.hash)) else {
        return false;
    };
    match derive(pin, &salt, rec.m, rec.t, rec.p) {
        Ok(got) => ct_eq(&got, &want),
        Err(_) => false,
    }
}

/// Seconds of lockout after the `strikes`-th block of 5 wrong tries: 60, 120, 240 ... up to 900.
pub fn lockout_secs(strikes: u32) -> u64 {
    if strikes == 0 {
        return 0;
    }
    (60u64 << (strikes - 1).min(10)).min(900)
}
