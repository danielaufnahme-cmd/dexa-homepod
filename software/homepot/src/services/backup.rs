//! #U9 Nightly backup over Git or Tailscale.
//!
//! Settings live in `<data_dir>/state/backup.toml`. A backup first builds a clean snapshot in
//! `<data_dir>/backup_stage/` (state/ with every settings and queue file, meetings/, notes/ with the dictation
//! audio, receipts/, whereis/, cheatsheets/, scans/, study/, faces/, favorites.json and config.toml), then either commits and pushes it to a private Git repository or copies it with
//! `rsync -az` (or `scp`) to a PC over Tailscale.
//!
//! Secrets never leave the device: `secrets.toml`, key files and anything that looks like an API
//! key or token is left out while staging, and the finished snapshot is checked once more
//! (`verify_stage`) before anything is committed or copied. A failed check stops the backup.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, Local, Timelike};
use serde::{Deserialize, Serialize};

use crate::bus::Event;
use crate::services::ServiceState;

/// Folders of the data dir that are backed up (faces = the enrolled Face ID photos).
const DIRS: &[(&str, &str)] = &[
    ("state", "state"),
    ("meetings", "meetings"),
    ("notes", "notes"),
    ("receipts", "receipts"),
    ("whereis", "whereis"),
    ("cheatsheets", "cheatsheets"),
    ("scans", "scans"),
    ("study", "study"),
    ("vision/faces", "faces"),
];
/// Folders that are never copied, wherever they sit inside a backed-up folder, and why. Everything else of the
/// data dir (`music`, `models`, `wiki`, ...) is simply not in `DIRS`; they are listed here too so a folder of
/// that name that ends up inside `notes/` or `state/` is still kept out.
const DENIED_DIRS: &[(&str, &str)] = &[
    ("ssh", "private keys"),
    (".ssh", "private keys"),
    ("models", "too large"),
    ("wiki", "too large"),
    ("music", "too large"),
    ("music_cache", "too large"),
    ("movies", "too large"),
    ("series", "too large"),
    ("backup_stage", "the snapshot itself"),
];
const STAGE_DIR: &str = "backup_stage";
/// Text files up to this size are searched for secrets.
const SCAN_MAX_BYTES: u64 = 1024 * 1024;
const RUN_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupConfig {
    pub enabled: bool,
    /// Nightly run, "HH:MM".
    pub time: String,
    /// "git" | "tailscale_rsync" | "local" (compressed archives on this device only)
    pub mode: String,
    /// Git: `git@github.com:you/homepot-backup.git`. Tailscale: `you@your-pc:/home/you/homepot-backup/`.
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

// ------------------------------------------------------------------ denylist

/// Why a folder of this name stays out of every backup (None = it may be copied).
pub fn denied_dir(name: &str) -> Option<&'static str> {
    let n = name.to_lowercase();
    DENIED_DIRS
        .iter()
        .find(|(d, _)| *d == n)
        .map(|(_, why)| *why)
}

/// File names that never go into a backup, whatever is in them. `lock.json` holds the privacy-lock PIN hash,
/// `matrix.json` the Matrix access token and keys, `hotspot.txt` and the two QR pictures the hotspot password.
pub fn is_denied_name(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "secrets.toml"
        || [
            "lock.json",
            "matrix.json",
            "hotspot.txt",
            "hotspot_qr.png",
            "wifi_qr.png",
        ]
        .contains(&n.as_str())
        || n == ".env"
        || n.starts_with(".env.")
        || n.starts_with("id_rsa")
        || n.starts_with("id_ed25519")
        || n.starts_with("id_ecdsa")
        || [".pem", ".key", ".p12", ".pfx", ".keystore", ".netrc"]
            .iter()
            .any(|e| n.ends_with(e))
        || [
            "secret",
            "token",
            "credential",
            "apikey",
            "api_key",
            "password",
            "passwd",
        ]
        .iter()
        .any(|w| n.contains(w))
}

/// Does this text hold an API key, token or password? (A key name with a value, or a known key shape.)
pub fn contains_secret(text: &str) -> bool {
    if [
        "sk-ant-",
        "-----BEGIN",
        "xoxb-",
        "xoxp-",
        "ghp_",
        "github_pat_",
        "AKIA",
    ]
    .iter()
    .any(|m| text.contains(m))
    {
        return true;
    }
    for line in text.lines() {
        let lower = line.to_lowercase();
        let Some(sep) = lower.find(['=', ':']) else {
            continue;
        };
        let key = lower[..sep].trim().trim_matches(|c| c == '"' || c == '\'');
        let named = [
            "api_key",
            "apikey",
            "api-key",
            "token",
            "password",
            "passwd",
            "secret",
            "access_key",
            "private_key",
        ]
        .iter()
        .any(|w| key.ends_with(w) || key.contains(&format!("{w}_")));
        if !named {
            continue;
        }
        let value = line[sep + 1..]
            .trim()
            .trim_end_matches(',')
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        if value.len() >= 8 && !matches!(value, "true" | "false" | "null") && !value.contains(' ') {
            return true;
        }
    }
    false
}

/// Why this file must stay out of the backup, if it must.
fn denied(path: &Path) -> Option<&'static str> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if is_denied_name(name) {
        return Some("secret file name");
    }
    let small = std::fs::metadata(path)
        .map(|m| m.len() <= SCAN_MAX_BYTES)
        .unwrap_or(false);
    let texty = matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase()
            .as_str(),
        "toml" | "json" | "txt" | "md" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "env" | ""
    );
    if small && texty {
        if let Ok(text) = std::fs::read_to_string(path) {
            if contains_secret(&text) {
                return Some("looks like an API key or token");
            }
        }
    }
    None
}

// ------------------------------------------------------------------ staging

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StageReport {
    pub copied: usize,
    /// Paths (relative to the snapshot) that were left out, with the reason.
    pub excluded: Vec<String>,
}

fn copy_tree(src: &Path, dst: &Path, rel: &Path, report: &mut StageReport) -> Result<()> {
    for entry in std::fs::read_dir(src).with_context(|| format!("read {}", src.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        let (from, rel) = (entry.path(), rel.join(&name));
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            // A link could point at anything (also at secrets.toml): never followed.
            report.excluded.push(format!("{} (link)", rel.display()));
        } else if kind.is_dir() {
            if name == ".git" {
                continue;
            }
            if let Some(why) = denied_dir(&name.to_string_lossy()) {
                report
                    .excluded
                    .push(format!("{}/ ({why}; not backed up)", rel.display()));
                continue;
            }
            copy_tree(&from, &dst.join(&name), &rel, report)?;
        } else if kind.is_file() {
            let name_s = name.to_string_lossy();
            // Our own settings name the backup target and are device-specific; temp files are noise.
            if rel == Path::new("state/backup.toml") || name_s.ends_with(".tmp") {
                continue;
            }
            if let Some(reason) = denied(&from) {
                report
                    .excluded
                    .push(format!("{} ({reason})", rel.display()));
                continue;
            }
            std::fs::create_dir_all(dst)?;
            std::fs::copy(&from, dst.join(&name))
                .with_context(|| format!("copy {}", from.display()))?;
            report.copied += 1;
        }
    }
    Ok(())
}

/// Empty the snapshot folder but keep its `.git` (the history of earlier backups).
fn clear_stage(stage: &Path) -> Result<()> {
    if !stage.exists() {
        return Ok(());
    }
    for entry in std::fs::read_dir(stage)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// Build a fresh snapshot in `stage` from the data dir and `config.toml`.
pub fn stage(data_dir: &Path, config_dir: &Path, stage: &Path) -> Result<StageReport> {
    clear_stage(stage)?;
    std::fs::create_dir_all(stage)?;
    let mut report = StageReport::default();
    for (src, dst) in DIRS {
        let from = data_dir.join(src);
        if from.is_dir() {
            copy_tree(&from, &stage.join(dst), Path::new(dst), &mut report)?;
        }
    }
    for (from, name) in [
        (data_dir.join("favorites.json"), "favorites.json"),
        (config_dir.join("config.toml"), "config.toml"),
    ] {
        if !from.is_file() {
            continue;
        }
        match denied(&from) {
            Some(reason) => report.excluded.push(format!("{name} ({reason})")),
            None => {
                std::fs::copy(&from, stage.join(name))
                    .with_context(|| format!("copy {}", from.display()))?;
                report.copied += 1;
            }
        }
    }
    // A second net for Git: even a file put here by hand is not committed.
    std::fs::write(
        stage.join(".gitignore"),
        "secrets.toml\n.env\n.env.*\n*.pem\n*.key\n*secret*\n*token*\n*credential*\n",
    )?;
    Ok(report)
}

/// The hard check before anything leaves the device: walk the whole snapshot again and fail on
/// the first secret file, key shape or link.
pub fn verify_stage(stage: &Path) -> Result<()> {
    fn walk(dir: &Path, root: &Path) -> Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .display()
                .to_string();
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                anyhow::bail!("Backup stopped: {rel} is a link");
            }
            if kind.is_dir() {
                if let Some(why) = denied_dir(&entry.file_name().to_string_lossy()) {
                    anyhow::bail!("Backup stopped: folder {rel} must not be backed up ({why})");
                }
                if entry.file_name() != ".git" {
                    walk(&path, root)?;
                }
            } else if entry.file_name() != ".gitignore" {
                if let Some(reason) = denied(&path) {
                    anyhow::bail!("Backup stopped: {rel} must not be backed up ({reason})");
                }
            }
        }
        Ok(())
    }
    walk(stage, stage)
}

// ------------------------------------------------------------------ transport

async fn run(program: &str, args: &[&str], dir: &Path) -> Result<String> {
    let out = tokio::process::Command::new(program)
        .args(args)
        .current_dir(dir)
        // Never wait for a password prompt: the backup runs with nobody watching.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -o BatchMode=yes -o ConnectTimeout=20",
        )
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .with_context(|| format!("{program} is not installed"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !out.status.success() {
        let last = text
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("failed")
            .trim()
            .to_owned();
        anyhow::bail!("{program} {}: {last}", args.first().copied().unwrap_or(""));
    }
    Ok(text)
}

async fn push_git(stage: &Path, remote: &str) -> Result<String> {
    if !stage.join(".git").exists() {
        run("git", &["init", "-q", "-b", "main"], stage).await?;
    }
    if run("git", &["remote", "set-url", "origin", remote], stage)
        .await
        .is_err()
    {
        run("git", &["remote", "add", "origin", remote], stage).await?;
    }
    run("git", &["add", "-A"], stage).await?;
    let dirty = !run("git", &["status", "--porcelain"], stage)
        .await?
        .trim()
        .is_empty();
    if dirty {
        let msg = format!("Homepot backup {}", Local::now().format("%Y-%m-%d %H:%M"));
        run(
            "git",
            &[
                "-c",
                "user.name=Homepot",
                "-c",
                "user.email=homepot@localhost",
                "commit",
                "-q",
                "-m",
                &msg,
            ],
            stage,
        )
        .await?;
    }
    run("git", &["push", "-q", "-u", "origin", "HEAD:main"], stage).await?;
    Ok(if dirty {
        "Committed and pushed".into()
    } else {
        "No changes; pushed".into()
    })
}

async fn push_rsync(stage: &Path, remote: &str) -> Result<String> {
    let src = format!("{}/", stage.display());
    let ssh = "ssh -o BatchMode=yes -o ConnectTimeout=20";
    match run(
        "rsync",
        &[
            "-az",
            "--delete",
            "--exclude",
            ".git",
            "-e",
            ssh,
            "--",
            &src,
            remote,
        ],
        stage,
    )
    .await
    {
        Ok(_) => Ok("Synced with rsync".into()),
        // No rsync on one side: plain scp still gets the files across.
        Err(e)
            if e.to_string().contains("not installed")
                || e.to_string().contains("command not found") =>
        {
            let dot = format!("{}/.", stage.display());
            run(
                "scp",
                &[
                    "-r",
                    "-q",
                    "-o",
                    "BatchMode=yes",
                    "-o",
                    "ConnectTimeout=20",
                    "--",
                    &dot,
                    remote,
                ],
                stage,
            )
            .await?;
            Ok("Copied with scp".into())
        }
        Err(e) => Err(e),
    }
}

// ------------------------------------------------------------------ service

pub struct BackupService {
    path: PathBuf,
    data_dir: PathBuf,
    config: Mutex<BackupConfig>,
    limits: Mutex<BackupLimits>,
    running: AtomicBool,
}

impl BackupService {
    pub fn new_in(data_dir: &Path) -> Self {
        let path = data_dir.join("state").join("backup.toml");
        let config = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            data_dir: data_dir.to_owned(),
            config: Mutex::new(config),
            limits: Mutex::new(BackupLimits::default()),
            running: AtomicBool::new(false),
        }
    }

    fn persist(&self, cfg: &BackupConfig) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string(cfg)?)?;
        std::fs::rename(tmp, &self.path)?;
        Ok(())
    }

    pub fn config(&self) -> BackupConfig {
        self.config.lock().unwrap().clone()
    }

    pub fn limits(&self) -> BackupLimits {
        self.limits.lock().unwrap().clone()
    }

    /// The `[backup]` section of config.toml.
    pub fn set_limits(&self, limits: BackupLimits) {
        *self.limits.lock().unwrap() = limits;
    }

    pub fn usage(&self) -> Usage {
        usage(&self.data_dir, &self.limits())
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Change enabled / time / mode / remote. Everything is checked before anything is saved.
    pub fn set_config(
        &self,
        enabled: Option<bool>,
        time: Option<&str>,
        mode: Option<&str>,
        remote: Option<&str>,
    ) -> Result<BackupConfig> {
        let mut cfg = self.config.lock().unwrap();
        let mut next = cfg.clone();
        if let Some(t) = time {
            let (h, m) = parse_time(t).context("Use HH:MM for the backup time")?;
            next.time = format!("{h:02}:{m:02}");
        }
        if let Some(m) = mode {
            anyhow::ensure!(
                matches!(m, "git" | "tailscale_rsync" | "local"),
                "Unknown backup mode '{m}' (git, tailscale_rsync or local)"
            );
            next.mode = m.to_owned();
        }
        if let Some(r) = remote {
            next.remote = r.trim().to_owned();
        }
        if let Some(e) = enabled {
            next.enabled = e;
        }
        if !next.remote.is_empty() || next.enabled {
            check_remote(&next.mode, &next.remote)?;
        }
        self.persist(&next)?;
        *cfg = next.clone();
        Ok(next)
    }

    fn finish(&self, ok: bool, status: &str) {
        let mut cfg = self.config.lock().unwrap();
        cfg.last_run = Local::now().to_rfc3339();
        cfg.last_ok = ok;
        cfg.last_status = status.chars().take(300).collect();
        if let Err(e) = self.persist(&cfg) {
            tracing::warn!("backup: status not saved: {e:#}");
        }
    }

    /// Is the nightly run due at `now`? (Enabled, the set minute, and not yet run today.)
    pub fn due(&self, now: DateTime<Local>) -> bool {
        let cfg = self.config.lock().unwrap();
        let Some((h, m)) = parse_time(&cfg.time) else {
            return false;
        };
        let ran_today = DateTime::parse_from_rfc3339(&cfg.last_run)
            .is_ok_and(|t| t.with_timezone(&Local).date_naive() == now.date_naive());
        cfg.enabled && now.hour() == h && now.minute() == m && !ran_today
    }

    /// Stage, check, then commit+push or copy. The result is saved as the last status.
    pub async fn run_now(&self, config_dir: &Path) -> Result<String> {
        if self.running.swap(true, Ordering::SeqCst) {
            anyhow::bail!("A backup is already running");
        }
        let result = tokio::time::timeout(RUN_TIMEOUT, self.run_inner(config_dir))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Backup timed out")));
        self.running.store(false, Ordering::SeqCst);
        match &result {
            Ok(status) => self.finish(true, status),
            Err(e) => {
                self.finish(false, &format!("Failed: {e:#}"));
                crate::services::health::report(
                    "backup",
                    "backup",
                    &format!("Backup failed: {e:#}"),
                );
            }
        }
        result
    }

    async fn run_inner(&self, config_dir: &Path) -> Result<String> {
        let cfg = self.config();
        check_remote(&cfg.mode, &cfg.remote)?;
        let stage_dir = self.data_dir.join(STAGE_DIR);
        let (data_dir, config_dir, stage_in) = (
            self.data_dir.clone(),
            config_dir.to_owned(),
            stage_dir.clone(),
        );
        let report = tokio::task::spawn_blocking(move || -> Result<StageReport> {
            let report = stage(&data_dir, &config_dir, &stage_in)?;
            verify_stage(&stage_in)?;
            Ok(report)
        })
        .await??;
        for left_out in &report.excluded {
            tracing::info!("backup: left out {left_out}");
        }
        let limits = self.limits();
        let mut parts = Vec::new();
        if limits.keep_local || cfg.mode == "local" {
            let (dir, stage_in) = (self.data_dir.join(ARCHIVE_DIR), stage_dir.clone());
            let l = limits.clone();
            let kept = tokio::task::spawn_blocking(move || {
                archive_snapshot(&stage_in, &dir, &l, Local::now().naive_local())
            })
            .await??;
            parts.push(kept);
        }
        match cfg.mode.as_str() {
            "local" => {}
            "git" => parts.push(push_git(&stage_dir, cfg.remote.trim()).await?),
            _ => parts.push(push_rsync(&stage_dir, cfg.remote.trim()).await?),
        }
        let keep_git = cfg.mode == "git";
        let stage_for_cleanup = stage_dir.clone();
        let _ =
            tokio::task::spawn_blocking(move || shrink_stage(&stage_for_cleanup, keep_git)).await;
        let mut status = format!("{}: {} files", parts.join("; "), report.copied);
        if !report.excluded.is_empty() {
            status.push_str(&format!(", {} left out as secrets", report.excluded.len()));
        }
        Ok(status)
    }
}

/// Run a backup in the background and say how it went (screen only; it may be 03:30).
pub fn spawn_run(st: &Arc<ServiceState>) {
    let st = st.clone();
    st.backup.set_limits(st.config.section("backup"));
    st.rt.clone().spawn(async move {
        match st.backup.run_now(&st.config.dir).await {
            Ok(status) => st.bus.emit(Event::Toast(format!("Backup done: {status}"))),
            Err(e) => {
                tracing::warn!("backup failed: {e:#}");
                st.bus.emit(Event::Toast(format!("Backup failed: {e}")));
            }
        }
    });
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    st.backup.set_limits(st.config.section("backup"));
    rt.spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(20));
        loop {
            ticker.tick().await;
            if st.backup.due(Local::now()) && !st.backup.is_running() {
                if let Err(e) = st.backup.run_now(&st.config.dir).await {
                    tracing::warn!("nightly backup failed: {e:#}");
                }
            }
        }
    });
}

// ------------------------------------------------------------------ local archives (space-bounded)

/// How much room the local copies may take, from `[backup]` in config.toml.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct BackupLimits {
    /// Keep compressed archives on this device too (always, with mode "local").
    pub keep_local: bool,
    /// Hard cap for all archives together, in MB. Oldest go first; the newest is never removed.
    pub max_mb: u64,
    /// Newest archive of each of the last N days.
    pub keep_daily: usize,
    /// Newest archive of each of the last N older weeks.
    pub keep_weekly: usize,
}

impl Default for BackupLimits {
    fn default() -> Self {
        Self {
            keep_local: true,
            max_mb: 256,
            keep_daily: 7,
            keep_weekly: 4,
        }
    }
}

pub const ARCHIVE_DIR: &str = "backups";
const ARCHIVE_PREFIX: &str = "homepot-";
const ARCHIVE_SUFFIX: &str = ".tar.gz";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveInfo {
    pub name: String,
    pub when: chrono::NaiveDateTime,
    pub bytes: u64,
    /// 8 hex digits of the content hash of the snapshot (same data = same hash).
    pub hash: String,
}

/// `homepot-20261210-033000-1a2b3c4d.tar.gz` -> (time, hash).
pub fn parse_archive_name(name: &str) -> Option<(chrono::NaiveDateTime, String)> {
    let core = name
        .strip_prefix(ARCHIVE_PREFIX)?
        .strip_suffix(ARCHIVE_SUFFIX)?;
    let (stamp, hash) = core.rsplit_once('-')?;
    let when = chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%d-%H%M%S").ok()?;
    (hash.len() == 8 && hash.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| (when, hash.to_owned()))
}

/// The archives in `dir`, oldest first. Anything that is not one of ours is ignored.
pub fn list_archives(dir: &Path) -> Vec<ArchiveInfo> {
    let mut out: Vec<ArchiveInfo> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let (when, hash) = parse_archive_name(&name)?;
            Some(ArchiveInfo {
                name,
                when,
                bytes: e.metadata().ok()?.len(),
                hash,
            })
        })
        .collect();
    out.sort_by(|a, b| a.when.cmp(&b.when).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Which archives to remove: keep the newest of each of the last `keep_daily` days, the newest of each of the
/// last `keep_weekly` older weeks, then drop the oldest until the total fits `max_mb`. The newest is never removed.
pub fn plan_prune(list: &[ArchiveInfo], limits: &BackupLimits) -> Vec<String> {
    use chrono::Datelike;
    let mut newest_first: Vec<&ArchiveInfo> = list.iter().collect();
    newest_first.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| b.name.cmp(&a.name)));
    let mut keep: Vec<&ArchiveInfo> = Vec::new();
    let mut days = Vec::new();
    for a in &newest_first {
        let day = a.when.date();
        if !days.contains(&day) && days.len() < limits.keep_daily.max(1) {
            days.push(day);
            keep.push(a);
        }
    }
    // Weeks that already have a daily copy do not get a weekly one; the weekly copies reach further back.
    let week_of = |a: &ArchiveInfo| (a.when.iso_week().year(), a.when.iso_week().week());
    let covered: Vec<_> = keep.iter().map(|a| week_of(a)).collect();
    let mut weeks = Vec::new();
    for a in &newest_first {
        let wk = week_of(a);
        if covered.contains(&wk) {
            continue;
        }
        if !weeks.contains(&wk) && weeks.len() < limits.keep_weekly {
            weeks.push(wk);
            keep.push(a);
        }
    }
    keep.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| b.name.cmp(&a.name)));
    let cap = limits.max_mb.saturating_mul(1024 * 1024);
    while keep.len() > 1 && keep.iter().map(|a| a.bytes).sum::<u64>() > cap {
        keep.pop(); // the oldest kept one
    }
    list.iter()
        .filter(|a| !keep.iter().any(|k| k.name == a.name))
        .map(|a| a.name.clone())
        .collect()
}

fn snapshot_files(stage: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let kind = entry.file_type()?;
            if kind.is_dir() {
                if name != ".git" {
                    walk(&entry.path(), root, out)?;
                }
            } else if kind.is_file() && name != ".gitignore" {
                let path = entry.path();
                out.push((path.strip_prefix(root).unwrap_or(&path).to_owned(), path));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(stage, stage, &mut out)?;
    out.sort();
    Ok(out)
}

/// A short fingerprint of the whole snapshot: the same files with the same content give the same text.
pub fn tree_hash(stage: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut all = Sha256::new();
    for (rel, path) in snapshot_files(stage)? {
        let mut f =
            std::fs::File::open(&path).with_context(|| format!("read {}", path.display()))?;
        let mut h = Sha256::new();
        std::io::copy(&mut f, &mut h)?;
        all.update(rel.to_string_lossy().as_bytes());
        all.update([0]);
        all.update(h.finalize());
    }
    Ok(all
        .finalize()
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Pack the snapshot into `<dir>/homepot-<time>-<hash>.tar.gz` (written to a `.tmp` first, so a full disk never
/// leaves a broken archive behind).
pub fn write_archive(
    stage: &Path,
    dir: &Path,
    now: chrono::NaiveDateTime,
    hash: &str,
) -> Result<ArchiveInfo> {
    std::fs::create_dir_all(dir)?;
    let name = format!(
        "{ARCHIVE_PREFIX}{}-{hash}{ARCHIVE_SUFFIX}",
        now.format("%Y%m%d-%H%M%S")
    );
    let tmp = dir.join(format!("{name}.tmp"));
    let result = (|| -> Result<()> {
        let file = std::fs::File::create(&tmp)?;
        let enc = flate2::write::GzEncoder::new(
            std::io::BufWriter::new(file),
            flate2::Compression::new(6),
        );
        let mut tar = tar::Builder::new(enc);
        for (rel, path) in snapshot_files(stage)? {
            tar.append_path_with_name(&path, &rel)?;
        }
        let out = tar.into_inner()?.finish()?;
        out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).context("write backup archive");
    }
    let path = dir.join(&name);
    std::fs::rename(&tmp, &path)?;
    Ok(ArchiveInfo {
        name,
        when: now,
        bytes: std::fs::metadata(&path)?.len(),
        hash: hash.to_owned(),
    })
}

/// Archive the verified snapshot unless nothing changed since the newest archive, then apply the retention rules.
pub fn archive_snapshot(
    stage: &Path,
    dir: &Path,
    limits: &BackupLimits,
    now: chrono::NaiveDateTime,
) -> Result<String> {
    let hash = tree_hash(stage)?;
    let before = list_archives(dir);
    let status = match before.last() {
        Some(last) if last.hash == hash => format!(
            "unchanged since {}, no new archive",
            last.when.format("%d.%m. %H:%M")
        ),
        _ => {
            let info = write_archive(stage, dir, now, &hash)?;
            format!("archive {} ({})", info.name, fmt_bytes(info.bytes))
        }
    };
    // Only after the new archive is safely on disk does anything old go.
    for name in plan_prune(&list_archives(dir), limits) {
        if let Err(e) = std::fs::remove_file(dir.join(&name)) {
            tracing::warn!("backup: could not remove old archive {name}: {e}");
        }
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Ok(status)
}

pub fn fmt_bytes(b: u64) -> String {
    match b {
        0..=1023 => format!("{b} B"),
        1024..=1_048_575 => format!("{:.0} KB", b as f64 / 1024.0),
        _ => format!("{:.1} MB", b as f64 / 1_048_576.0),
    }
}

fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// Space the backup uses on this device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub archives: usize,
    pub archive_bytes: u64,
    /// The working copy (`backup_stage`); it is emptied again after every backup.
    pub stage_bytes: u64,
    pub cap_bytes: u64,
    pub newest: String,
    pub text: String,
}

pub fn usage(data_dir: &Path, limits: &BackupLimits) -> Usage {
    let list = list_archives(&data_dir.join(ARCHIVE_DIR));
    let archive_bytes: u64 = list.iter().map(|a| a.bytes).sum();
    let stage_bytes = dir_size(&data_dir.join(STAGE_DIR));
    let cap_bytes = limits.max_mb * 1024 * 1024;
    let newest = list
        .last()
        .map(|a| a.when.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default();
    let text = if list.is_empty() && stage_bytes == 0 {
        format!("No local copies. Limit {} MB.", limits.max_mb)
    } else {
        format!(
            "{} copies, {} of {} MB limit (working copy {})",
            list.len(),
            fmt_bytes(archive_bytes),
            limits.max_mb,
            fmt_bytes(stage_bytes)
        )
    };
    Usage {
        archives: list.len(),
        archive_bytes,
        stage_bytes,
        cap_bytes,
        newest,
        text,
    }
}

/// After a successful run the uncompressed working copy is not needed any more: the Git history (which
/// compresses and only stores changes) or the remote folder holds the data.
fn shrink_stage(stage: &Path, keep_git: bool) {
    let Ok(entries) = std::fs::read_dir(stage) else {
        return;
    };
    for e in entries.flatten() {
        if keep_git && e.file_name() == ".git" {
            continue;
        }
        let _ = if e.file_type().is_ok_and(|t| t.is_dir()) {
            std::fs::remove_dir_all(e.path())
        } else {
            std::fs::remove_file(e.path())
        };
    }
}

// ------------------------------------------------------------------ restore

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RestoreReport {
    pub files: usize,
    /// Entries that were not restored, with the reason.
    pub skipped: Vec<String>,
}

/// Unpack an archive into an EMPTY (or new) folder. Only plain files with safe relative paths are restored;
/// links, `..`, absolute paths and anything the secret denylist knows are skipped.
pub fn restore_archive(archive: &Path, to: &Path) -> Result<RestoreReport> {
    if to.exists() {
        anyhow::ensure!(to.is_dir(), "{} is not a folder", to.display());
        anyhow::ensure!(
            std::fs::read_dir(to)?.next().is_none(),
            "{} is not empty: restore into an empty folder",
            to.display()
        );
    }
    let file =
        std::fs::File::open(archive).with_context(|| format!("open {}", archive.display()))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(file)));
    std::fs::create_dir_all(to)?;
    let mut report = RestoreReport::default();
    for entry in tar
        .entries()
        .context("this is not a Homepot backup archive")?
    {
        let mut entry = entry.context("this is not a Homepot backup archive")?;
        let rel = entry.path()?.into_owned();
        let shown = rel.display().to_string();
        let safe = rel.components().all(|c| {
            matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        });
        let kind = entry.header().entry_type();
        if !safe {
            report.skipped.push(format!("{shown} (unsafe path)"));
        } else if kind.is_dir() {
            continue;
        } else if !kind.is_file() {
            report.skipped.push(format!("{shown} (not a plain file)"));
        } else if rel
            .components()
            .any(|c| denied_dir(&c.as_os_str().to_string_lossy()).is_some())
            || rel
                .file_name()
                .is_some_and(|n| is_denied_name(&n.to_string_lossy()))
        {
            report
                .skipped
                .push(format!("{shown} (secret or excluded name)"));
        } else {
            let dest = to.join(&rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            entry
                .unpack(&dest)
                .with_context(|| format!("restore {shown}"))?;
            report.files += 1;
        }
    }
    Ok(report)
}

/// `homepot --restore-backup <archive> --to <dir>`.
pub fn restore_cli() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let after = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let (Some(archive), Some(to)) = (after("--restore-backup"), after("--to")) else {
        anyhow::bail!("Usage: homepot --restore-backup <archive.tar.gz> --to <empty folder>");
    };
    let report = restore_archive(Path::new(&archive), Path::new(&to))?;
    println!("Restored {} files into {to}", report.files);
    for s in &report.skipped {
        println!("  skipped: {s}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("homepot-backup-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn all_files(dir: &Path) -> Vec<String> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                if e.path().is_dir() {
                    walk(&e.path(), root, out);
                } else {
                    out.push(e.path().strip_prefix(root).unwrap().display().to_string());
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    #[test]
    fn new_data_is_backed_up_and_the_hard_denylist_holds() {
        let root = temp("denylist");
        let (data, conf, staged) = (
            root.join("data"),
            root.join("conf"),
            root.join("data").join(STAGE_DIR),
        );
        for f in [
            "receipts/1.json",
            "receipts/1.jpg",
            "whereis/items.json",
            "cheatsheets/git.md",
            "notes/audio/dictation-1.wav",
            "notes/a.md",
        ] {
            write(&data.join(f), "x");
        }
        for f in [
            "later.json",
            "tunnels.json",
            "travel_mode.json",
            "pricewatch.json",
            "whereis.json",
            "radar_toggles.json",
            "birthdays.json",
        ] {
            write(&data.join("state").join(f), "{}");
        }
        // Must never be copied.
        write(
            &data.join("state/lock.json"),
            r#"{"pin":{"salt":"aa","hash":"bb"}}"#,
        );
        write(&data.join("state/matrix.json"), r#"{"x":1}"#);
        write(&data.join("state/hotspot.txt"), "pw");
        write(&data.join("state/wifi_qr.png"), "png");
        write(
            &data.join("ssh/id_ed25519"),
            "-----BEGIN OPENSSH PRIVATE KEY-----",
        );
        write(&data.join("ssh/known_hosts"), "host key");
        write(&data.join("notes/models/big.gguf"), "x");
        write(&data.join("notes/wiki/pack.zim"), "x");
        write(&data.join("notes/music/a.mp3"), "x");
        write(&data.join("notes/Movies/m.mkv"), "x");
        write(&data.join("notes/Series/s.mkv"), "x");
        write(&data.join("models/m.bin"), "x");
        write(&data.join("music/a.mp3"), "x");
        write(&conf.join("config.toml"), "[music]\nbudget_gb = 5\n");
        let report = stage(&data, &conf, &staged).unwrap();
        verify_stage(&staged).unwrap();
        let files = all_files(&staged);
        for want in [
            "receipts/1.json",
            "receipts/1.jpg",
            "whereis/items.json",
            "cheatsheets/git.md",
            "notes/audio/dictation-1.wav",
            "state/later.json",
            "state/tunnels.json",
            "state/travel_mode.json",
            "state/pricewatch.json",
            "state/whereis.json",
            "state/radar_toggles.json",
            "state/birthdays.json",
            "config.toml",
        ] {
            assert!(
                files.iter().any(|f| f == want),
                "{want} missing from {files:?}"
            );
        }
        for never in [
            "lock.json",
            "matrix.json",
            "hotspot.txt",
            "wifi_qr.png",
            "ssh",
            "id_ed25519",
            "known_hosts",
            "models",
            "wiki",
            "music",
            "Movies",
            "Series",
            ".gguf",
            ".zim",
            ".mkv",
            ".mp3",
        ] {
            assert!(
                !files.iter().any(|f| f.contains(never)),
                "{never} leaked into {files:?}"
            );
        }
        assert!(report
            .excluded
            .iter()
            .any(|e| e.starts_with("state/lock.json")));
        assert!(report
            .excluded
            .iter()
            .any(|e| e.starts_with("notes/models/") && e.contains("too large")));
        // The second net: a folder or file that got in some other way stops the backup.
        write(&staged.join("state/lock.json"), "{}");
        assert!(verify_stage(&staged)
            .unwrap_err()
            .to_string()
            .contains("lock.json"));
        std::fs::remove_file(staged.join("state/lock.json")).unwrap();
        write(&staged.join("notes/ssh/key"), "k");
        assert!(verify_stage(&staged)
            .unwrap_err()
            .to_string()
            .contains("private keys"));
        assert_eq!(denied_dir("SSH"), Some("private keys"));
        assert_eq!(denied_dir("notes"), None);
        assert!(
            is_denied_name("lock.json")
                && is_denied_name("Lock.JSON")
                && !is_denied_name("tunnels.json")
                && !is_denied_name("later.json")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn secrets_never_reach_the_snapshot() {
        let root = temp("stage");
        let (data, conf, staged) = (
            root.join("data"),
            root.join("conf"),
            root.join("data").join(STAGE_DIR),
        );
        write(&data.join("state/packages.json"), r#"{"items":[]}"#);
        write(
            &data.join("state/backup.toml"),
            "remote = \"git@example.com:me/backup.git\"\n",
        );
        write(
            &data.join("state/telegram.toml"),
            "bot_token = \"123456:ABCDEFGHIJKLMNOP\"\n",
        );
        write(&data.join("notes/idea.md"), "# Idea\nBuy more filament.\n");
        write(
            &data.join("notes/secrets.toml"),
            "ANTHROPIC_API_KEY = \"sk-ant-api03-abcdefgh\"\n",
        );
        write(
            &data.join("notes/pasted.txt"),
            "my key is sk-ant-api03-abcdefghijkl\n",
        );
        write(
            &data.join("meetings/m-1/summary.json"),
            r#"{"title":"Weekly","key_points":["token budget was discussed"]}"#,
        );
        write(&data.join("scans/scan-1.md"), "Receipt\n");
        write(
            &data.join("study/decks/spanish.json"),
            r#"{"title":"Spanish"}"#,
        );
        write(&data.join("vision/faces/ana.jpg"), "jpeg");
        write(&data.join("vision/snapshot.jpg"), "not part of the backup");
        write(&data.join("favorites.json"), "[]");
        write(&data.join("timers.json"), "{}");
        write(
            &conf.join("config.toml"),
            "[email]\nhost = \"imap.example.com\"\n",
        );
        write(
            &conf.join("secrets.toml"),
            "IMAP_PASSWORD = \"hunter2hunter2\"\n",
        );
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            conf.join("secrets.toml"),
            data.join("notes/link-to-secrets.md"),
        )
        .unwrap();

        let report = stage(&data, &conf, &staged).unwrap();
        verify_stage(&staged).unwrap();
        let files = all_files(&staged);
        assert_eq!(
            files,
            vec![
                ".gitignore",
                "config.toml",
                "faces/ana.jpg",
                "favorites.json",
                "meetings/m-1/summary.json",
                "notes/idea.md",
                "scans/scan-1.md",
                "state/packages.json",
                "study/decks/spanish.json",
            ]
        );
        assert_eq!(report.copied, 8);
        assert!(
            report
                .excluded
                .iter()
                .any(|e| e.starts_with("notes/secrets.toml")),
            "{:?}",
            report.excluded
        );
        assert!(report
            .excluded
            .iter()
            .any(|e| e.starts_with("notes/pasted.txt")));
        assert!(report
            .excluded
            .iter()
            .any(|e| e.starts_with("state/telegram.toml")));
        // Nothing in the snapshot carries a secret value.
        for f in &files {
            let text = std::fs::read_to_string(staged.join(f)).unwrap_or_default();
            assert!(
                !text.contains("sk-ant-")
                    && !text.contains("hunter2")
                    && !text.contains("ABCDEFGHIJKLMNOP"),
                "{f}"
            );
        }

        // A config.toml that holds a key is left out as a whole.
        write(
            &conf.join("config.toml"),
            "[voice]\napi_key = \"abcdefgh12345678\"\n",
        );
        let report = stage(&data, &conf, &staged).unwrap();
        assert!(!staged.join("config.toml").exists());
        assert!(report.excluded.iter().any(|e| e.starts_with("config.toml")));

        // The hard check: a secret that got into the snapshot some other way stops the backup.
        write(&staged.join("state/secrets.toml"), "X = 1\n");
        assert!(verify_stage(&staged)
            .unwrap_err()
            .to_string()
            .contains("secrets.toml"));
        std::fs::remove_file(staged.join("state/secrets.toml")).unwrap();
        write(
            &staged.join("notes/harmless-name.txt"),
            "ELEVENLABS_API_KEY=abcdef0123456789\n",
        );
        assert!(verify_stage(&staged).is_err());
        std::fs::remove_file(staged.join("notes/harmless-name.txt")).unwrap();
        verify_stage(&staged).unwrap();

        // The next snapshot starts clean but keeps the Git history.
        write(&staged.join(".git/HEAD"), "ref: refs/heads/main\n");
        write(&staged.join("notes/stale.md"), "old");
        stage(&data, &conf, &staged).unwrap();
        assert!(staged.join(".git/HEAD").exists());
        assert!(!staged.join("notes/stale.md").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn denylist_knows_names_and_key_shapes() {
        for name in [
            "secrets.toml",
            "SECRETS.TOML",
            ".env",
            ".env.local",
            "id_ed25519",
            "server.pem",
            "tls.key",
            "api_token.json",
            "my-credentials.json",
        ] {
            assert!(is_denied_name(name), "{name}");
        }
        for name in [
            "config.toml",
            "packages.json",
            "summary.md",
            "keyboard.json",
            "monkey.jpg",
        ] {
            assert!(!is_denied_name(name), "{name}");
        }
        assert!(contains_secret("TELEGRAM_BOT_TOKEN = \"123456:abcdefgh\""));
        assert!(contains_secret("{\"api_key\": \"abcdefgh12345678\"}"));
        assert!(contains_secret("-----BEGIN OPENSSH PRIVATE KEY-----"));
        assert!(!contains_secret(
            "claude_model = \"claude-sonnet-5-5\"\nvoice_id = \"abc\""
        ));
        assert!(!contains_secret(
            "We talked about the token budget: it is fine."
        ));
        assert!(!contains_secret("password = \"\"\nuse_token = true"));
    }

    #[test]
    fn config_is_checked_saved_and_scheduled() {
        let dir = temp("cfg");
        let svc = BackupService::new_in(&dir);
        assert_eq!(svc.config().time, "03:30");
        assert!(
            svc.set_config(Some(true), None, None, None).is_err(),
            "enabling needs a target"
        );
        assert!(svc.set_config(None, Some("25:00"), None, None).is_err());
        assert!(svc.set_config(None, None, Some("ftp"), None).is_err());
        assert!(svc
            .set_config(None, None, None, Some("--upload-pack=evil"))
            .is_err());
        assert!(svc
            .set_config(
                None,
                None,
                None,
                Some("https://me:ghp_token@github.com/me/b.git")
            )
            .is_err());
        assert!(svc
            .set_config(None, None, Some("tailscale_rsync"), Some("no-path-here"))
            .is_err());
        assert_eq!(
            svc.config(),
            BackupConfig::default(),
            "a refused change saves nothing"
        );

        let cfg = svc
            .set_config(
                Some(true),
                Some("4:05"),
                Some("tailscale_rsync"),
                Some("daniel@desk-pc:/home/daniel/homepot-backup/"),
            )
            .unwrap();
        assert_eq!((cfg.time.as_str(), cfg.enabled), ("04:05", true));
        assert!(check_remote("git", "git@github.com:me/homepot-backup.git").is_ok());

        let at = |h, m| {
            Local
                .with_ymd_and_hms(2026, 12, 9, h, m, 0)
                .earliest()
                .unwrap()
        };
        assert!(svc.due(at(4, 5)));
        assert!(!svc.due(at(4, 6)));
        svc.config.lock().unwrap().last_run = at(4, 5).to_rfc3339();
        assert!(!svc.due(at(4, 5)), "only once a night");

        // Saved in state/backup.toml and read back.
        let again = BackupService::new_in(&dir);
        assert_eq!(
            again.config().remote,
            "daniel@desk-pc:/home/daniel/homepot-backup/"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn git_backup_commits_and_pushes_to_a_local_remote() {
        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let root = temp("git");
        let (data, conf, remote) = (
            root.join("data"),
            root.join("conf"),
            root.join("remote.git"),
        );
        write(&data.join("notes/idea.md"), "first\n");
        write(
            &conf.join("secrets.toml"),
            "IMAP_PASSWORD = \"hunter2hunter2\"\n",
        );
        write(&conf.join("config.toml"), "[voice]\nvoice_id = \"x\"\n");
        assert!(std::process::Command::new("git")
            .args(["init", "-q", "--bare", "-b", "main"])
            .arg(&remote)
            .status()
            .unwrap()
            .success());

        let svc = BackupService::new_in(&data);
        svc.set_config(None, None, Some("git"), Some(remote.to_str().unwrap()))
            .unwrap();
        let status = svc.run_now(&conf).await.unwrap();
        assert!(status.contains("Committed and pushed"), "{status}");
        assert_eq!(
            list_archives(&data.join(ARCHIVE_DIR)).len(),
            1,
            "a compressed local copy was made too"
        );
        assert!(
            !data.join(STAGE_DIR).join("notes").exists(),
            "the uncompressed working copy is removed after the push"
        );
        assert!(svc.config().last_ok);

        let tree = std::process::Command::new("git")
            .arg("--git-dir")
            .arg(&remote)
            .args(["ls-tree", "-r", "--name-only", "main"])
            .output()
            .unwrap();
        let tree = String::from_utf8_lossy(&tree.stdout).to_string();
        assert!(
            tree.contains("notes/idea.md") && tree.contains("config.toml"),
            "{tree}"
        );
        assert!(!tree.contains("secrets"), "{tree}");

        assert!(svc.run_now(&conf).await.unwrap().contains("No changes"));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn at(d: u32, h: u32) -> chrono::NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 11, d)
            .unwrap()
            .and_hms_opt(h, 0, 0)
            .unwrap()
    }

    fn info(when: chrono::NaiveDateTime, bytes: u64) -> ArchiveInfo {
        let name = format!("homepot-{}-0000abcd.tar.gz", when.format("%Y%m%d-%H%M%S"));
        ArchiveInfo {
            name,
            when,
            bytes,
            hash: "0000abcd".into(),
        }
    }

    #[test]
    fn retention_keeps_daily_and_weekly_and_the_newest() {
        let limits = BackupLimits {
            keep_local: true,
            max_mb: 1000,
            keep_daily: 7,
            keep_weekly: 4,
        };
        // 30 days of one archive each, plus a second one on the last day.
        let mut list: Vec<ArchiveInfo> = (1..=30).map(|d| info(at(d, 3), 10)).collect();
        list.push(info(at(30, 9), 10));
        let gone = plan_prune(&list, &limits);
        let kept: Vec<&ArchiveInfo> = list.iter().filter(|a| !gone.contains(&a.name)).collect();
        assert!(kept.iter().any(|a| a.when == at(30, 9)), "newest kept");
        assert!(
            !kept.iter().any(|a| a.when == at(30, 3)),
            "older archive of the same day goes"
        );
        assert_eq!(kept.len(), 7 + 4, "7 daily + 4 weekly");
        // The cap: tiny cap removes oldest first but never the newest.
        let tight = BackupLimits {
            max_mb: 0,
            ..limits
        };
        let gone = plan_prune(&list, &tight);
        assert_eq!(list.len() - gone.len(), 1);
        assert!(!gone.contains(&info(at(30, 9), 10).name));
    }

    #[test]
    fn archive_round_trip_is_identical_and_secrets_stay_out() {
        let root = temp("roundtrip");
        let (data, conf) = (root.join("data"), root.join("conf"));
        write(&data.join("state/alarms.json"), "[1,2,3]");
        write(&data.join("notes/a/b.md"), "hello\n");
        std::fs::write(data.join("scans_bin.dat"), [0u8; 4]).unwrap();
        write(&data.join("scans/x.bin"), &"x".repeat(5000));
        write(
            &data.join("state/matrix.json"),
            "{\"access_token\":\"abcdefgh12345678\"}",
        );
        write(&conf.join("secrets.toml"), "KEY = \"supersecretvalue1\"\n");
        write(&conf.join("config.toml"), "[voice]\nvoice_id = \"x\"\n");
        let stage_dir = root.join("stage");
        stage(&data, &conf, &stage_dir).unwrap();
        verify_stage(&stage_dir).unwrap();
        let arch_dir = root.join("backups");
        let limits = BackupLimits::default();
        let first = archive_snapshot(&stage_dir, &arch_dir, &limits, at(1, 3)).unwrap();
        assert!(first.starts_with("archive "), "{first}");
        // Nothing changed: no second archive.
        let again = archive_snapshot(&stage_dir, &arch_dir, &limits, at(2, 3)).unwrap();
        assert!(again.contains("unchanged"), "{again}");
        assert_eq!(list_archives(&arch_dir).len(), 1);
        let bytes = list_archives(&arch_dir)[0].bytes;
        assert!(bytes < 5000, "compressed: {bytes}");

        let restored = root.join("restored");
        let rep =
            restore_archive(&arch_dir.join(&list_archives(&arch_dir)[0].name), &restored).unwrap();
        assert!(rep.skipped.is_empty(), "{:?}", rep.skipped);
        let mut a = all_files(&stage_dir);
        a.retain(|f| f != ".gitignore");
        let mut b = all_files(&restored);
        a.sort();
        b.sort();
        assert_eq!(a, b);
        for f in &a {
            assert_eq!(
                std::fs::read(stage_dir.join(f)).unwrap(),
                std::fs::read(restored.join(f)).unwrap(),
                "{f}"
            );
        }
        assert!(
            !b.iter()
                .any(|f| f.contains("secrets") || f.contains("matrix")),
            "{b:?}"
        );
        // A non-empty target is refused.
        assert!(
            restore_archive(&arch_dir.join(&list_archives(&arch_dir)[0].name), &restored).is_err()
        );
        // The usage numbers.
        let u = usage(&root, &limits);
        assert_eq!(u.archives, 1);
        assert!(
            u.text.contains("1 copies") || u.text.contains("copies"),
            "{}",
            u.text
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_skips_unsafe_and_secret_entries() {
        let root = temp("evil");
        let path = root.join("evil.tar.gz");
        {
            let enc = flate2::write::GzEncoder::new(
                std::fs::File::create(&path).unwrap(),
                flate2::Compression::fast(),
            );
            let mut tar = tar::Builder::new(enc);
            let mut add = |name: &str, body: &[u8]| {
                let mut h = tar::Header::new_gnu();
                h.set_size(body.len() as u64);
                h.set_mode(0o644);
                h.set_cksum();
                tar.append_data(&mut h, name, body).unwrap();
            };
            add("state/ok.json", b"{}");
            add("secrets.toml", b"x");
            add("ssh/id", b"x");
            let mut h = tar::Header::new_gnu();
            h.set_size(1);
            h.set_mode(0o644);
            let raw = h.as_old_mut();
            raw.name[..9].copy_from_slice(b"../escape");
            h.set_cksum();
            tar.append(&h, &b"x"[..]).unwrap();
            tar.into_inner().unwrap().finish().unwrap();
        }
        let to = root.join("out");
        let rep = restore_archive(&path, &to).unwrap();
        assert_eq!(rep.files, 1);
        assert_eq!(rep.skipped.len(), 3, "{:?}", rep.skipped);
        assert!(!root.join("escape").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
