//! Local compressed archives, space limits and pruning of old ones.

use super::*;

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
pub(super) const ARCHIVE_PREFIX: &str = "homepod-";
pub(super) const ARCHIVE_SUFFIX: &str = ".tar.gz";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveInfo {
    pub name: String,
    pub when: chrono::NaiveDateTime,
    pub bytes: u64,
    /// 8 hex digits of the content hash of the snapshot (same data = same hash).
    pub hash: String,
}

/// `homepod-20261210-033000-1a2b3c4d.tar.gz` -> (time, hash).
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

pub(super) fn snapshot_files(stage: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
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

/// Pack the snapshot into `<dir>/homepod-<time>-<hash>.tar.gz` (written to a `.tmp` first, so a full disk never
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

pub(super) fn dir_size(dir: &Path) -> u64 {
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
pub(super) fn shrink_stage(stage: &Path, keep_git: bool) {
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
