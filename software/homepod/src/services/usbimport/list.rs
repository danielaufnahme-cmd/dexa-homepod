//! The list of importable files of every drive that the screen shows, and the size of a selection.

use std::collections::BTreeSet;
use std::path::Path;

use crate::services::tooltypes::{UsbDriveView, UsbImportEntry, UsbImportList};

use super::copy::disk_free;
use super::*;

fn entry_id(device: &str, rel: &Path) -> String {
    format!("{device}:{}", rel.to_string_lossy())
}

/// The import list of the given drives (blocking file walk).
pub fn build_list(
    drives: &[UsbDriveView],
    movies_root: &Path,
    series_root: &Path,
) -> UsbImportList {
    let mut entries = Vec::new();
    for d in drives {
        for (rel, size) in scan_mount(Path::new(&d.mountpoint)) {
            let (series, dest) = plan_dest(&rel);
            let name = rel
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let target = if series {
                let shown: Vec<String> = dest
                    .parent()
                    .map(|p| {
                        p.components()
                            .map(|c| c.as_os_str().to_string_lossy().into_owned())
                            .collect()
                    })
                    .unwrap_or_default();
                format!("Series › {}", shown.join(" › "))
            } else {
                "Movies".into()
            };
            entries.push(UsbImportEntry {
                id: entry_id(&d.device, &rel),
                device: d.device.clone(),
                drive: d.label_or_device(),
                name,
                folder: rel
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                series,
                target,
                size_bytes: size,
            });
        }
    }
    let (free_m, dev_m) = disk_free(movies_root);
    let (free_s, dev_s) = disk_free(series_root);
    UsbImportList {
        scanning: false,
        entries,
        free_movies: free_m,
        free_series: free_s,
        same_disk: dev_m == dev_s,
        margin: SAFETY_MARGIN,
        error: String::new(),
    }
}

/// Bytes of the chosen entries: `(movies, series)`.
pub fn selection_bytes(list: &UsbImportList, ids: &BTreeSet<String>) -> (u64, u64) {
    list.entries
        .iter()
        .filter(|e| ids.contains(&e.id))
        .fold((0, 0), |(m, s), e| {
            if e.series {
                (m, s + e.size_bytes)
            } else {
                (m + e.size_bytes, s)
            }
        })
}

/// Count of the video files on one drive (for the notice).
pub(super) fn videos_on(d: &UsbDriveView) -> usize {
    scan_mount(Path::new(&d.mountpoint)).len()
}
