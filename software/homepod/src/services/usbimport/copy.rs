//! Copying one file safely: source checks, a free destination name, free-space check and the temp-name copy.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Context, Result};

use super::*;

/// The file `rel` of the drive mounted at `mount`, checked: `mount` is one of `allowed_mounts` (the listed USB drives),
/// `rel` is a plain relative path, the file is a regular file (not a symlink) and, with every link resolved, it is
/// still inside the mount. Returns the resolved path.
pub fn resolve_source(allowed_mounts: &[PathBuf], mount: &Path, rel: &Path) -> Result<PathBuf> {
    if !allowed_mounts.iter().any(|m| m == mount) {
        bail!("That drive is not in the list of USB drives");
    }
    if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        bail!("Not a file on the drive");
    }
    let path = mount.join(rel);
    let meta = std::fs::symlink_metadata(&path).context("The file is gone from the drive")?;
    if !meta.file_type().is_file() {
        bail!("Not a regular file on the drive");
    }
    let real = path
        .canonicalize()
        .context("The file is gone from the drive")?;
    let real_mount = mount.canonicalize().context("The drive is gone")?;
    if !real.starts_with(&real_mount) || real == real_mount {
        bail!("That file is outside the USB drive");
    }
    Ok(real)
}

/// `name` in `dir`, or "name (2).ext", "name (3).ext", … when it is taken.
pub fn unique_dest(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if std::fs::symlink_metadata(&first).is_err() {
        return first;
    }
    let p = Path::new(name);
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..10_000)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|c| std::fs::symlink_metadata(c).is_err())
        .unwrap_or(first)
}

/// Do `movies` + `series` bytes fit, with [`SAFETY_MARGIN`] left on each disk? (`same_disk`: both folders share one.)
pub fn check_space(
    movies: u64,
    series: u64,
    free_movies: u64,
    free_series: u64,
    same_disk: bool,
) -> Result<(), String> {
    let short = |need: u64, free: u64| need.saturating_add(SAFETY_MARGIN).saturating_sub(free);
    let missing = if same_disk {
        if movies + series == 0 {
            0
        } else {
            short(movies + series, free_movies)
        }
    } else {
        let m = if movies > 0 {
            short(movies, free_movies)
        } else {
            0
        };
        let s = if series > 0 {
            short(series, free_series)
        } else {
            0
        };
        m.max(s)
    };
    if missing == 0 {
        Ok(())
    } else {
        Err(format!(
            "Not enough space: free up {} or pick fewer files",
            crate::services::offline_ai::size_text(missing, true)
        ))
    }
}

/// Copy `src` to a temp file next to `dest` and rename it to a free name at the end (`dest`, or `dest (2)` when it was
/// taken meanwhile). `progress(bytes)` after every chunk; `cancel` stops it. A stopped or failed copy leaves no file.
/// Returns the final path.
pub fn copy_to_library(
    src: &Path,
    dest: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<PathBuf> {
    let dir = dest.parent().context("no destination folder")?;
    let name = dest
        .file_name()
        .context("no file name")?
        .to_string_lossy()
        .into_owned();
    let tmp = dir.join(format!(".{name}{TEMP_SUFFIX}"));
    let mut run = || -> Result<()> {
        let mut input = std::fs::File::open(src).context("open the file on the drive")?;
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .context("create the copy")?;
        let mut buf = vec![0u8; CHUNK];
        let mut done = 0u64;
        loop {
            if cancel.load(Ordering::SeqCst) {
                bail!("cancelled");
            }
            let n = input.read(&mut buf).context("read the drive")?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).context("write the copy")?;
            done += n as u64;
            progress(done);
        }
        out.sync_all().context("write the copy")?;
        Ok(())
    };
    if let Err(e) = run() {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let fin = unique_dest(dir, &name);
    if let Err(e) = std::fs::rename(&tmp, &fin) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).context("finish the copy");
    }
    Ok(fin)
}

/// Free bytes on the disk of `dir` (its nearest existing parent), and that disk's id.
pub(super) fn disk_free(dir: &Path) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let mut p = dir.to_path_buf();
    while !p.exists() {
        match p.parent() {
            Some(x) => p = x.to_path_buf(),
            None => break,
        }
    }
    let dev = std::fs::metadata(&p).map(|m| m.dev()).unwrap_or(0);
    (crate::services::offline_ai::free_bytes(&p), dev)
}
