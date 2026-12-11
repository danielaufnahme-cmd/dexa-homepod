//! Command password gate: stored hash formats, attempt lockout and the timed command session.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredHash {
    Argon2(String),
    Sha256([u8; 32]),
}

pub fn parse_stored_hash(s: &str) -> Option<StoredHash> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("sha256:") {
        let hex = hex.trim();
        if hex.len() != 64 || !hex.is_ascii() {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
        }
        return Some(StoredHash::Sha256(out));
    }
    if s.starts_with("$argon2") {
        argon2::password_hash::PasswordHash::new(s).ok()?;
        return Some(StoredHash::Argon2(s.to_owned()));
    }
    None
}

impl StoredHash {
    pub fn verify(&self, password: &str) -> bool {
        use argon2::password_hash::{PasswordHash, PasswordVerifier};
        match self {
            StoredHash::Argon2(phc) => PasswordHash::new(phc).is_ok_and(|h| {
                argon2::Argon2::default()
                    .verify_password(password.as_bytes(), &h)
                    .is_ok()
            }),
            StoredHash::Sha256(want) => {
                use sha2::{Digest, Sha256};
                let got = Sha256::digest(password.as_bytes());
                ct_eq(&got, want)
            }
        }
    }
}

/// A new Argon2id hash (PHC string, random salt) for `password`.
pub fn hash_password(password: &str) -> Result<String> {
    use argon2::password_hash::{PasswordHasher, SaltString};
    let mut salt = [0u8; 16];
    std::io::Read::read_exact(
        &mut std::fs::File::open("/dev/urandom").context("open /dev/urandom")?,
        &mut salt,
    )?;
    let salt = SaltString::encode_b64(&salt).map_err(|e| anyhow::anyhow!("salt: {e}"))?;
    let hash = argon2::Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("hash: {e}"))?;
    Ok(hash.to_string())
}

/// `homepod --hash-password`: read a password from stdin, print its Argon2id hash.
pub fn hash_password_cli() -> Result<()> {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let password = line.trim_end_matches(['\n', '\r']);
    anyhow::ensure!(
        password.chars().count() >= 8,
        "The password must have at least 8 characters."
    );
    println!("{}", hash_password(password)?);
    eprintln!("Put this line in secrets.toml:  MATRIX_CMD_PASSWORD_HASH = \"<the hash above>\"");
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    Granted,
    /// No password or session: ask for it.
    NeedPassword,
    /// No hash configured: sensitive commands are off.
    Disabled,
    LockedOut {
        retry_secs: u64,
    },
    WrongPassword {
        attempts_left: u32,
    },
}

#[derive(Debug, Default, Clone)]
pub(super) struct SenderState {
    fails: u32,
    locked_until: u64,
    session_until: u64,
}

/// The command-password gate. Time is passed in (unix seconds) so every rule is tested.
#[derive(Debug)]
pub struct PasswordGate {
    hash: Option<StoredHash>,
    session_secs: u64,
    senders: HashMap<String, SenderState>,
}

impl PasswordGate {
    pub fn new(hash: Option<StoredHash>, session_minutes: u64) -> Self {
        Self {
            hash,
            session_secs: session_minutes.max(1) * 60,
            senders: HashMap::new(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.hash.is_some()
    }

    /// Is a sensitive command allowed for `sender` right now (`password` given with the command, or a session)?
    pub fn check(&mut self, sender: &str, cmd: &str, password: Option<&str>, now: u64) -> Access {
        self.attempt(sender, cmd, password, now, false)
    }

    /// `/auth <password>`: on success open a session window.
    pub fn open_session(&mut self, sender: &str, password: &str, now: u64) -> Access {
        self.attempt(sender, "auth", Some(password), now, true)
    }

    pub fn end_session(&mut self, sender: &str) {
        if let Some(s) = self.senders.get_mut(sender) {
            s.session_until = 0;
        }
    }

    pub fn session_left(&self, sender: &str, now: u64) -> u64 {
        self.senders
            .get(sender)
            .map_or(0, |s| s.session_until.saturating_sub(now))
    }

    fn attempt(
        &mut self,
        sender: &str,
        cmd: &str,
        password: Option<&str>,
        now: u64,
        open: bool,
    ) -> Access {
        let Some(hash) = self.hash.clone() else {
            return Access::Disabled;
        };
        let st = self.senders.entry(sender.to_owned()).or_default();
        if st.locked_until > now {
            return Access::LockedOut {
                retry_secs: st.locked_until - now,
            };
        }
        let Some(pw) = password else {
            return if st.session_until > now {
                Access::Granted
            } else {
                Access::NeedPassword
            };
        };
        if hash.verify(pw) {
            st.fails = 0;
            if open {
                st.session_until = now + self.session_secs;
            }
            return Access::Granted;
        }
        // Never the password itself: who and which command only.
        tracing::warn!("matrix: wrong command password from {sender} for /{cmd}");
        st.fails += 1;
        if st.fails >= MAX_ATTEMPTS {
            st.fails = 0;
            st.session_until = 0;
            st.locked_until = now + LOCKOUT_SECS;
            tracing::warn!(
                "matrix: {sender} is locked out for {} minutes",
                LOCKOUT_SECS / 60
            );
            return Access::LockedOut {
                retry_secs: LOCKOUT_SECS,
            };
        }
        Access::WrongPassword {
            attempts_left: MAX_ATTEMPTS - st.fails,
        }
    }
}
