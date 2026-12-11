//! Tests of what a backup stages: new data, the hard denylist and secrets.

use super::support::{all_files, temp, write};

use super::*;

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
