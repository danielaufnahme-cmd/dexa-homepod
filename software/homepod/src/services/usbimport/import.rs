//! One import run: copy the chosen files one at a time and report progress.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

use crate::bus::{Bus, Event};
use crate::services::tooltypes::{UsbDriveView, UsbImportEntry, UsbImportProgress};

use super::*;

pub(super) fn emit_progress(bus: &Bus, p: &UsbImportProgress) {
    bus.emit(Event::UsbImportProgress(p.clone()));
}

/// One import: copy `ids` (entries of a fresh list) into the library. Blocking; the caller holds [`BusyGuard`].
pub(super) fn run_import(
    bus: &Bus,
    drives: &[UsbDriveView],
    movies_root: &Path,
    series_root: &Path,
    ids: &[String],
) -> UsbImportProgress {
    let list = build_list(drives, movies_root, series_root);
    let wanted: BTreeSet<String> = ids.iter().cloned().collect();
    let chosen: Vec<&UsbImportEntry> = list
        .entries
        .iter()
        .filter(|e| wanted.contains(&e.id))
        .collect();
    let mut p = UsbImportProgress {
        running: true,
        count: chosen.len() as u32,
        ..Default::default()
    };
    if chosen.is_empty() {
        p.running = false;
        p.message = "Nothing to import: the files are no longer on the drive".into();
        return p;
    }
    let (m, s) = selection_bytes(&list, &wanted);
    if let Err(e) = check_space(m, s, list.free_movies, list.free_series, list.same_disk) {
        p.running = false;
        p.message = e;
        return p;
    }
    let mounts: Vec<PathBuf> = drives
        .iter()
        .map(|d| PathBuf::from(&d.mountpoint))
        .collect();
    p.total_bytes = m + s;
    let mut created: Vec<PathBuf> = Vec::new();
    let mut copied = 0u32;
    let mut failed: Option<String> = None;
    let mut last_emit = Instant::now() - PROGRESS_EVERY;
    for (i, e) in chosen.iter().enumerate() {
        if CANCEL.load(Ordering::SeqCst) {
            break;
        }
        let Some(d) = drives.iter().find(|d| d.device == e.device) else {
            failed = Some("The USB drive is gone".into());
            break;
        };
        let rel = Path::new(e.id.split_once(':').map_or("", |(_, r)| r)).to_path_buf();
        let src = match resolve_source(&mounts, Path::new(&d.mountpoint), &rel) {
            Ok(s) => s,
            Err(err) => {
                failed = Some(format!("{}: {err}", e.name));
                break;
            }
        };
        let (series, dest_rel) = plan_dest(&rel);
        let root = if series { series_root } else { movies_root };
        let dest = root.join(&dest_rel);
        let Some(dir) = dest.parent() else { continue };
        // Remember the folders this import makes, so a cancel can take the empty ones away again.
        let mut missing: Vec<PathBuf> = dir
            .ancestors()
            .take_while(|a| !a.exists() && a.starts_with(root))
            .map(Path::to_path_buf)
            .collect();
        if let Err(err) = std::fs::create_dir_all(dir) {
            failed = Some(format!("Could not make the folder: {err}"));
            break;
        }
        created.append(&mut missing);
        p.index = i as u32 + 1;
        p.file = e.name.clone();
        p.file_frac = 0.0;
        let before = p.done_bytes;
        let size = e.size_bytes.max(1);
        emit_progress(bus, &p);
        let res = copy_to_library(&src, &dest, &CANCEL, |done| {
            if last_emit.elapsed() >= PROGRESS_EVERY {
                last_emit = Instant::now();
                let mut q = p.clone();
                q.file_frac = (done as f64 / size as f64).min(1.0) as f32;
                q.done_bytes = before + done;
                q.total_frac = (q.done_bytes as f64 / p.total_bytes.max(1) as f64).min(1.0) as f32;
                emit_progress(bus, &q);
            }
        });
        match res {
            Ok(_) => {
                copied += 1;
                p.done_bytes = before + e.size_bytes;
                p.file_frac = 1.0;
                p.total_frac = (p.done_bytes as f64 / p.total_bytes.max(1) as f64).min(1.0) as f32;
            }
            Err(err) => {
                if !CANCEL.load(Ordering::SeqCst) {
                    failed = Some(format!("{}: {err:#}", e.name));
                }
                break;
            }
        }
    }
    // Empty folders this import made (a cancel or failure before their file arrived) go again; deepest first.
    created.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in created {
        let _ = std::fs::remove_dir(d); // only succeeds when empty
    }
    let n = p.count;
    p.running = false;
    p.file.clear();
    p.ok = failed.is_none() && copied == n;
    p.message = if let Some(f) = failed {
        format!("Import stopped after {copied} of {n}: {f}")
    } else if CANCEL.load(Ordering::SeqCst) {
        format!("Import cancelled: {copied} of {n} copied")
    } else if n == 1 {
        "1 file imported. The original stays on the drive.".into()
    } else {
        format!("{n} files imported. The originals stay on the drive.")
    };
    p
}
