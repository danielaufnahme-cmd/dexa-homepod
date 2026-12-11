//! Backup settings and the schedule/remote checks.

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupConfig {
    pub enabled: bool,
    /// Nightly run, "HH:MM".
    pub time: String,
    /// "git" | "tailscale_rsync" | "local" (compressed archives on this device only)
    pub mode: String,
    /// Git: `git@github.com:you/homepod-backup.git`. Tailscale: `you@your-pc:/home/you/homepod-backup/`.
    pub remote: String,
    /// RFC 3339; "" = never.
    pub last_run: String,
    pub last_status: String,
    pub last_ok: bool,
    // Local-copy limits: set in the `[backup]` section of config.toml (read as `BackupLimits`; listed here so the
    // config check knows the keys).
    pub keep_local: bool,
    pub max_mb: u64,
    pub keep_daily: usize,
    pub keep_weekly: usize,
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            time: "03:30".into(),
            mode: "git".into(),
            remote: String::new(),
            last_run: String::new(),
            last_status: "Never run".into(),
            last_ok: false,
            keep_local: true,
            max_mb: 256,
            keep_daily: 7,
            keep_weekly: 4,
        }
    }
}

/// "03:30" → (3, 30).
pub fn parse_time(s: &str) -> Option<(u32, u32)> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// Refuse remotes that could be read as a command option, hold a password, or are not a
/// repository / host path at all.
pub fn check_remote(mode: &str, remote: &str) -> Result<()> {
    let r = remote.trim();
    if mode == "local" {
        return Ok(()); // compressed archives on this device only: no target needed
    }
    anyhow::ensure!(!r.is_empty(), "Set the backup target first");
    anyhow::ensure!(!r.starts_with('-'), "The target cannot start with a dash");
    anyhow::ensure!(
        !r.chars().any(|c| c.is_whitespace() || c.is_control()),
        "The target cannot contain spaces"
    );
    if let Some((_, rest)) = r.split_once("://") {
        let authority = rest.split('/').next().unwrap_or("");
        if let Some((user, _)) = authority.rsplit_once('@') {
            anyhow::ensure!(
                !user.contains(':'),
                "Do not put a password or token in the target. Use an SSH key."
            );
        }
    }
    match mode {
        "git" => Ok(()),
        "tailscale_rsync" => {
            let (host, path) = r
                .split_once(':')
                .context("Use user@host:/path for a Tailscale target")?;
            anyhow::ensure!(
                !host.is_empty() && !path.is_empty() && !path.starts_with('-'),
                "Use user@host:/path for a Tailscale target"
            );
            Ok(())
        }
        other => anyhow::bail!("Unknown backup mode '{other}' (git, tailscale_rsync or local)"),
    }
}
