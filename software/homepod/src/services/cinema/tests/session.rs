//! Tests of a playing session: result after restart, crashing player, delete.

use super::support::{service, tmp};
use crate::services::cinema::handover::Backend;

use super::*;

#[tokio::test]
async fn after_the_restart_the_result_updates_the_resume_mark_and_clears_the_request() {
    let dir = tmp("reconcile");
    std::fs::create_dir_all(dir.join("state")).unwrap();
    let (svc, mut rx) = service(&dir);
    let backend = handover::SystemBackend::new(&dir);
    backend.write_request("token=1\n").unwrap();
    svc.stored.lock().unwrap().pending = Some(Pending {
        token: "99".into(),
        id: "movie:a".into(),
        start_s: 100.0,
    });
    let result = dir.join("result");
    std::fs::write(&result, "token=99\nstatus=crashed\nexit=139\nelapsed=200\n").unwrap();
    svc.reconcile(&result);
    assert!(svc.stored.lock().unwrap().pending.is_none());
    assert!(!backend.request_path.exists(), "no stale request");
    assert_eq!(
        svc.stored.lock().unwrap().marks["movie:a"].position_s,
        300.0
    );
    let mut toast = String::new();
    while let Ok(e) = rx.try_recv() {
        if let Event::Toast(t) = e {
            toast = t;
        }
    }
    assert!(toast.contains("stopped unexpectedly"), "{toast}");
    // A result for another movie (old token) changes nothing.
    svc.stored.lock().unwrap().pending = Some(Pending {
        token: "100".into(),
        id: "movie:b".into(),
        start_s: 0.0,
    });
    svc.reconcile(&result);
    assert!(!svc.stored.lock().unwrap().marks.contains_key("movie:b"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Direct path, player dies at once: the display still comes back (post hook, DisplayHandover false, state stopped).
#[tokio::test]
async fn a_crashing_player_still_hands_the_display_back() {
    let dir = tmp("crash");
    std::fs::create_dir_all(dir.join("Movies")).unwrap();
    std::fs::write(dir.join("Movies/Crash Test (2020).mkv"), b"x").unwrap();
    let fake = dir.join("fake-mpv");
    std::fs::write(&fake, "#!/bin/sh\nexit 3\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::env::set_var("HOMEPOD_MPV", &fake);
    let (svc, mut rx) = service(&dir);
    svc.scan();
    let id = svc.library_view().movies[0].id.clone();
    svc.play(&id).unwrap();
    let mut seen = Vec::new();
    let ended = tokio::time::timeout(Duration::from_secs(20), async {
        while let Ok(e) = rx.recv().await {
            if let Event::DisplayHandover { to_player } = e {
                seen.push(to_player);
                if !to_player {
                    break;
                }
            }
        }
    })
    .await;
    std::env::remove_var("HOMEPOD_MPV");
    assert!(ended.is_ok(), "the display never came back: {seen:?}");
    assert_eq!(seen, vec![true, false]);
    assert_eq!(svc.playback().state, "stopped");
    assert!(svc.playing.lock().unwrap().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn delete_removes_only_library_files_and_their_resume_marks() {
    let dir = tmp("delete");
    let movies = dir.join("Movies");
    let series = dir.join("Series");
    let usb = dir.join("media/STICK");
    for p in [
        movies.join("Heat.1995.mkv"),
        movies.join("Other.mkv"),
        series.join("Show/Season 1/Show S01E01.mkv"),
        series.join("Show/Season 1/Show S01E02.mkv"),
        usb.join("Heat.1995.mkv"),
    ] {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"x").unwrap();
    }
    let (svc, _rx) = service(&dir);
    svc.scan();
    let heat = svc.library_view().movies[0].id.clone();
    svc.stored.lock().unwrap().marks.insert(
        heat.clone(),
        Mark {
            position_s: 600.0,
            ..Default::default()
        },
    );
    assert_eq!(svc.delete(&heat).unwrap(), "Heat 1995");
    assert!(!movies.join("Heat.1995.mkv").exists());
    assert!(movies.join("Other.mkv").exists() && movies.is_dir());
    assert!(
        usb.join("Heat.1995.mkv").exists(),
        "the copy on the drive stays"
    );
    assert!(!svc.stored.lock().unwrap().marks.contains_key(&heat));
    assert!(svc.delete(&heat).is_err(), "gone from the library");

    // A whole series: its files and the empty folders under the series root; the root stays.
    assert_eq!(svc.delete("show:Show").unwrap(), "Show");
    assert!(!series.join("Show").exists() && series.is_dir());
    assert!(svc.delete("show:Nope").is_err());

    // Only files inside the library folders can be removed.
    let roots = [movies.as_path(), series.as_path()];
    assert!(library_file(&roots, &movies.join("Other.mkv")).is_ok());
    assert!(library_file(&roots, &usb.join("Heat.1995.mkv")).is_err());
    assert!(library_file(&roots, &movies.join("../media/STICK/Heat.1995.mkv")).is_err());
    assert!(library_file(&roots, &movies).is_err(), "not a folder");
    std::os::unix::fs::symlink(&usb, movies.join("Usb")).unwrap();
    assert!(
        library_file(&roots, &movies.join("Usb/Heat.1995.mkv")).is_err(),
        "a linked folder that leads out of the library"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
