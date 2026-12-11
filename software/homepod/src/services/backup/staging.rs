//! Staging: copies the allowed data into a temporary folder and verifies it.

use super::*;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StageReport {
    pub copied: usize,
    /// Paths (relative to the snapshot) that were left out, with the reason.
    pub excluded: Vec<String>,
}

pub(super) fn copy_tree(
    src: &Path,
    dst: &Path,
    rel: &Path,
    report: &mut StageReport,
) -> Result<()> {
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
pub(super) fn clear_stage(stage: &Path) -> Result<()> {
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
