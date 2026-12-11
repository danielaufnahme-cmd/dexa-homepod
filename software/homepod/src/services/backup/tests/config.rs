//! Tests of the backup config: checks, saving and the schedule.

use super::support::temp;
use chrono::TimeZone;

use super::*;

#[test]
fn config_is_checked_saved_and_scheduled() {
    let dir = temp("cfg");
    let svc = BackupService::new_in(&dir);
    assert_eq!(svc.config().time, "03:30");
    assert!(
        svc.set_config(Some(true), None, None, None).is_err(),
        "enabling needs a target"
    );
    assert!(svc.set_config(None, Some("25:00"), None, None).is_err());
    assert!(svc.set_config(None, None, Some("ftp"), None).is_err());
    assert!(svc
        .set_config(None, None, None, Some("--upload-pack=evil"))
        .is_err());
    assert!(svc
        .set_config(
            None,
            None,
            None,
            Some("https://me:ghp_token@github.com/me/b.git")
        )
        .is_err());
    assert!(svc
        .set_config(None, None, Some("tailscale_rsync"), Some("no-path-here"))
        .is_err());
    assert_eq!(
        svc.config(),
        BackupConfig::default(),
        "a refused change saves nothing"
    );

    let cfg = svc
        .set_config(
            Some(true),
            Some("4:05"),
            Some("tailscale_rsync"),
            Some("daniel@desk-pc:/home/daniel/homepod-backup/"),
        )
        .unwrap();
    assert_eq!((cfg.time.as_str(), cfg.enabled), ("04:05", true));
    assert!(check_remote("git", "git@github.com:me/homepod-backup.git").is_ok());

    let at = |h, m| {
        Local
            .with_ymd_and_hms(2026, 12, 9, h, m, 0)
            .earliest()
            .unwrap()
    };
    assert!(svc.due(at(4, 5)));
    assert!(!svc.due(at(4, 6)));
    svc.config.lock().unwrap().last_run = at(4, 5).to_rfc3339();
    assert!(!svc.due(at(4, 5)), "only once a night");

    // Saved in state/backup.toml and read back.
    let again = BackupService::new_in(&dir);
    assert_eq!(
        again.config().remote,
        "daniel@desk-pc:/home/daniel/homepod-backup/"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
