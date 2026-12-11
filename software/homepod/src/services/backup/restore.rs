//! Restoring an archive into a folder (`--restore-backup <archive> --to <dir>`).

use super::*;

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
        .context("this is not a HomePod backup archive")?
    {
        let mut entry = entry.context("this is not a HomePod backup archive")?;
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

/// `homepod --restore-backup <archive> --to <dir>`.
pub fn restore_cli() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let after = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let (Some(archive), Some(to)) = (after("--restore-backup"), after("--to")) else {
        anyhow::bail!("Usage: homepod --restore-backup <archive.tar.gz> --to <empty folder>");
    };
    let report = restore_archive(Path::new(&archive), Path::new(&to))?;
    println!("Restored {} files into {to}", report.files);
    for s in &report.skipped {
        println!("  skipped: {s}");
    }
    Ok(())
}
