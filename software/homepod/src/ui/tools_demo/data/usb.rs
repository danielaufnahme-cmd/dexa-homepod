//! Demo USB drives, import list and import progress.

use super::*;

pub fn usb_drives() -> Vec<UsbDriveView> {
    vec![
        UsbDriveView {
            device: "/dev/sda1".into(),
            label: "BACKUP_2026".into(),
            size: "238 GB".into(),
            mountpoint: "/run/media/daniel/BACKUP_2026".into(),
            disk: "/dev/sda".into(),
        },
        UsbDriveView {
            device: "/dev/sdb1".into(),
            label: "".into(),
            size: "14.9 GB".into(),
            mountpoint: "/run/media/daniel/6A3F-91C2".into(),
            disk: "/dev/sdb".into(),
        },
    ]
}

/// The demo USB drive's videos (the BACKUP_2026 stick of `usb_drives`) and `free_gb` free in the library.
pub fn usb_import_list(free_gb: f64) -> UsbImportList {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let e = |rel: &str, gb: f64, series: bool, target: &str| {
        let p = std::path::Path::new(rel);
        UsbImportEntry {
            id: format!("/dev/sda1:{rel}"),
            device: "/dev/sda1".into(),
            drive: "BACKUP_2026".into(),
            name: p.file_name().unwrap().to_string_lossy().into_owned(),
            folder: p
                .parent()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default(),
            series,
            target: target.into(),
            size_bytes: (gb * GB) as u64,
        }
    };
    let free = (free_gb * GB) as u64;
    UsbImportList {
        scanning: false,
        entries: vec![
            e("Movies/Arrival.2016.1080p.BluRay.mkv", 4.1, false, "Movies"),
            e("Movies/The Martian (2015).mp4", 2.6, false, "Movies"),
            e("Spirited Away.mkv", 1.9, false, "Movies"),
            e(
                "TV/Severance/Season 1/Severance S01E01.mkv",
                1.2,
                true,
                "Series › Severance › Season 1",
            ),
            e(
                "TV/Severance/Season 1/Severance S01E02.mkv",
                1.1,
                true,
                "Series › Severance › Season 1",
            ),
        ],
        free_movies: free,
        free_series: free,
        same_disk: true,
        margin: crate::services::usbimport::SAFETY_MARGIN,
        error: String::new(),
    }
}

/// An import of three files, half way through the second.
pub fn usb_import_running() -> UsbImportProgress {
    const GB: u64 = 1024 * 1024 * 1024;
    UsbImportProgress {
        running: true,
        file: "The Martian (2015).mp4".into(),
        index: 2,
        count: 3,
        file_frac: 0.46,
        total_frac: 0.62,
        done_bytes: 53 * GB / 10,
        total_bytes: 86 * GB / 10,
        message: String::new(),
        ok: false,
    }
}

/// The "USB drive found" notice of the demo stick.
pub fn usb_notice_event() -> Event {
    Event::UsbVideosFound {
        device: "/dev/sda1".into(),
        label: "BACKUP_2026".into(),
        count: 5,
    }
}
