//! Tests of archive retention, the archive round trip and restore safety.

use super::support::{all_files, temp, write};

use super::*;

pub(super) fn at(d: u32, h: u32) -> chrono::NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(2026, 11, d)
        .unwrap()
        .and_hms_opt(h, 0, 0)
        .unwrap()
}

pub(super) fn info(when: chrono::NaiveDateTime, bytes: u64) -> ArchiveInfo {
    let name = format!("homepod-{}-0000abcd.tar.gz", when.format("%Y%m%d-%H%M%S"));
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
    assert!(restore_archive(&arch_dir.join(&list_archives(&arch_dir)[0].name), &restored).is_err());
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
