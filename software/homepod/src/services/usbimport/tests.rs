//! Tests of `usbimport`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::copy::*;
use super::import::run_import;
use super::*;
use crate::bus::Bus;
use crate::services::tooltypes::{UsbDriveView, UsbImportEntry, UsbImportList};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("homepod-import-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write(p: &Path, bytes: usize) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, vec![7u8; bytes]).unwrap();
}

#[test]
fn only_files_of_the_listed_mounts_are_read() {
    let base = tmp("safety");
    let usb = base.join("media/STICK");
    let other = base.join("media/OTHER");
    let outside = base.join("home/secret.mkv");
    write(&usb.join("Film.mkv"), 10);
    write(&other.join("Else.mkv"), 10);
    write(&outside, 10);
    let allowed = vec![usb.clone()];

    assert!(resolve_source(&allowed, &usb, Path::new("Film.mkv")).is_ok());
    // A drive that is not listed, a path that climbs out, an absolute path, nothing at all.
    assert!(resolve_source(&allowed, &other, Path::new("Else.mkv")).is_err());
    assert!(resolve_source(&allowed, &usb, Path::new("../OTHER/Else.mkv")).is_err());
    assert!(resolve_source(&allowed, &usb, Path::new("../../home/secret.mkv")).is_err());
    assert!(resolve_source(&allowed, &usb, &outside).is_err());
    assert!(resolve_source(&allowed, &usb, Path::new("")).is_err());
    assert!(resolve_source(&allowed, &usb, Path::new("Missing.mkv")).is_err());

    // A symlinked file and a symlinked folder that point out of the mount are refused.
    std::os::unix::fs::symlink(&outside, usb.join("Link.mkv")).unwrap();
    std::os::unix::fs::symlink(base.join("home"), usb.join("Home")).unwrap();
    assert!(resolve_source(&allowed, &usb, Path::new("Link.mkv")).is_err());
    assert!(resolve_source(&allowed, &usb, Path::new("Home/secret.mkv")).is_err());
    // ... and the scan does not list them at all.
    let found: Vec<PathBuf> = scan_mount(&usb).into_iter().map(|(p, _)| p).collect();
    assert_eq!(found, vec![PathBuf::from("Film.mkv")]);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn the_scan_lists_videos_with_their_size_and_where_they_go() {
    let usb = tmp("scan");
    write(&usb.join("Big Film (2001).mp4"), 300);
    write(&usb.join("notes.txt"), 5);
    write(&usb.join(".hidden.mkv"), 5);
    write(
        &usb.join("TV/Space Show/Season 2/Space Show S02E03.mkv"),
        40,
    );
    write(&usb.join("Shows/Other.Show.S01E01.720p.webm"), 20);
    write(&usb.join("System Volume Information/x.mkv"), 5);
    let drive = UsbDriveView {
        device: "/dev/sda1".into(),
        label: "STICK".into(),
        size: "8G".into(),
        mountpoint: usb.to_string_lossy().into(),
        disk: "/dev/sda".into(),
    };
    let lib = tmp("scan-lib");
    let list = build_list(&[drive], &lib.join("Movies"), &lib.join("Series"));
    let rows: Vec<(&str, bool, &str, u64)> = list
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.series, e.target.as_str(), e.size_bytes))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("Big Film (2001).mp4", false, "Movies", 300),
            (
                "Other.Show.S01E01.720p.webm",
                true,
                "Series › Other Show",
                20
            ),
            (
                "Space Show S02E03.mkv",
                true,
                "Series › Space Show › Season 2",
                40
            ),
        ]
    );
    assert_eq!(list.entries[0].id, "/dev/sda1:Big Film (2001).mp4");
    assert_eq!(list.entries[0].drive, "STICK");
    assert!(list.same_disk && list.margin == SAFETY_MARGIN);
    let _ = std::fs::remove_dir_all(&usb);
    let _ = std::fs::remove_dir_all(&lib);
}

#[test]
fn series_folders_keep_the_layout_the_cinema_parser_reads() {
    let (s, p) = plan_dest(Path::new("TV/Show/Season 1/01 - Pilot.mkv"));
    assert!(s);
    assert_eq!(p, PathBuf::from("Show/Season 1/01 - Pilot.mkv"));
    let item = crate::services::cinema::parse_episode(&p).unwrap();
    assert_eq!(
        (item.show.as_str(), item.season, item.episode),
        ("Show", 1, 1)
    );
    let (s, p) = plan_dest(Path::new("Season 3/Show.S03E04.mkv"));
    assert!(s);
    assert_eq!(p, PathBuf::from("Show/Season 3/Show.S03E04.mkv"));
    let (s, p) = plan_dest(Path::new("Films/Heat.1995.mkv"));
    assert!(!s);
    assert_eq!(p, PathBuf::from("Heat.1995.mkv"));
}

#[test]
fn a_copy_goes_through_a_temp_file_and_is_renamed_at_the_end() {
    let base = tmp("copy");
    let src = base.join("usb/Film.mkv");
    write(&src, 3 * CHUNK + 17);
    let dest_dir = base.join("Movies");
    std::fs::create_dir_all(&dest_dir).unwrap();
    let dest = dest_dir.join("Film.mkv");
    let cancel = AtomicBool::new(false);
    let mut seen = Vec::new();
    let fin = copy_to_library(&src, &dest, &cancel, |done| {
        // While copying only the hidden temp file exists.
        assert!(!dest.exists());
        assert!(dest_dir.join(format!(".Film.mkv{TEMP_SUFFIX}")).exists());
        seen.push(done);
    })
    .unwrap();
    assert_eq!(fin, dest);
    assert_eq!(std::fs::read(&dest).unwrap(), std::fs::read(&src).unwrap());
    assert_eq!(*seen.last().unwrap(), (3 * CHUNK + 17) as u64);
    assert!(!dest_dir.join(format!(".Film.mkv{TEMP_SUFFIX}")).exists());
    assert!(src.exists(), "the original stays on the drive");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_cancelled_or_failed_copy_leaves_nothing_behind() {
    let base = tmp("cancel");
    let src = base.join("usb/Film.mkv");
    write(&src, 4 * CHUNK);
    let dest_dir = base.join("Movies");
    std::fs::create_dir_all(&dest_dir).unwrap();
    let dest = dest_dir.join("Film.mkv");
    let cancel = AtomicBool::new(false);
    let r = copy_to_library(&src, &dest, &cancel, |done| {
        if done >= CHUNK as u64 {
            cancel.store(true, Ordering::SeqCst);
        }
    });
    assert!(r.is_err());
    assert_eq!(
        std::fs::read_dir(&dest_dir).unwrap().count(),
        0,
        "no part file left"
    );
    // A source that is gone: no file either.
    let cancel = AtomicBool::new(false);
    assert!(copy_to_library(&base.join("usb/Missing.mkv"), &dest, &cancel, |_| {}).is_err());
    assert_eq!(std::fs::read_dir(&dest_dir).unwrap().count(), 0);
    assert!(src.exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_taken_name_gets_a_number() {
    let base = tmp("clash");
    std::fs::write(base.join("Film.mkv"), b"old").unwrap();
    assert_eq!(unique_dest(&base, "Film.mkv"), base.join("Film (2).mkv"));
    std::fs::write(base.join("Film (2).mkv"), b"old").unwrap();
    assert_eq!(unique_dest(&base, "Film.mkv"), base.join("Film (3).mkv"));
    assert_eq!(unique_dest(&base, "Other.mkv"), base.join("Other.mkv"));
    // A copy onto a taken name keeps the old file and lands next to it.
    let src = base.join("src.mkv");
    std::fs::write(&src, b"new").unwrap();
    let fin = copy_to_library(
        &src,
        &base.join("Film.mkv"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(fin, base.join("Film (3).mkv"));
    assert_eq!(std::fs::read(base.join("Film.mkv")).unwrap(), b"old");
    assert_eq!(std::fs::read(&fin).unwrap(), b"new");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_selection_must_fit_with_the_margin() {
    let gb = 1024 * 1024 * 1024u64;
    assert!(check_space(2 * gb, 0, 4 * gb, 4 * gb, true).is_ok());
    assert!(
        check_space(2 * gb, 1, 3 * gb, 3 * gb, true).is_err(),
        "the margin counts"
    );
    assert!(
        check_space(2 * gb, 2 * gb, 4 * gb, 4 * gb, true).is_err(),
        "one disk: both add up"
    );
    assert!(
        check_space(2 * gb, 2 * gb, 4 * gb, 4 * gb, false).is_ok(),
        "two disks: each on its own"
    );
    assert!(check_space(0, 0, 0, 0, true).is_ok());
    let e = check_space(5 * gb, 0, 4 * gb, 0, false).unwrap_err();
    assert!(e.starts_with("Not enough space"), "{e}");
    let list = UsbImportList {
        entries: vec![
            UsbImportEntry {
                id: "a".into(),
                size_bytes: 5,
                ..Default::default()
            },
            UsbImportEntry {
                id: "b".into(),
                series: true,
                size_bytes: 7,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let ids: BTreeSet<String> = ["a".to_string(), "b".to_string()].into();
    assert_eq!(selection_bytes(&list, &ids), (5, 7));
}

#[test]
fn an_import_copies_the_chosen_files_and_keeps_the_originals() {
    let base = tmp("run");
    let usb = base.join("media/STICK");
    write(&usb.join("Film.mkv"), 1000);
    write(&usb.join("TV/Show/Season 1/Show S01E01.mkv"), 500);
    write(&usb.join("Skip.mkv"), 10);
    let drive = UsbDriveView {
        device: "/dev/sda1".into(),
        label: "STICK".into(),
        mountpoint: usb.to_string_lossy().into(),
        ..Default::default()
    };
    let movies = base.join("Movies");
    let series = base.join("Series");
    let bus = Bus::new();
    let ids = vec![
        "/dev/sda1:Film.mkv".to_string(),
        "/dev/sda1:TV/Show/Season 1/Show S01E01.mkv".to_string(),
        // Not a listed file / climbing out: never read.
        "/dev/sda1:../../etc/passwd".to_string(),
    ];
    let done = run_import(&bus, &[drive], &movies, &series, &ids);
    assert!(done.ok, "{}", done.message);
    assert_eq!((done.count, done.total_bytes), (2, 1500));
    assert_eq!(std::fs::read(movies.join("Film.mkv")).unwrap().len(), 1000);
    assert!(series.join("Show/Season 1/Show S01E01.mkv").is_file());
    assert!(!movies.join("Skip.mkv").exists());
    assert!(
        usb.join("Film.mkv").is_file() && usb.join("TV/Show/Season 1/Show S01E01.mkv").is_file()
    );
    let _ = std::fs::remove_dir_all(&base);
}
