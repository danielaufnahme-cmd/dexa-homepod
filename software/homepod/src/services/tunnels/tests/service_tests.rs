//! Tests of the saved servers: persistence, running a child process, saved commands in old files.

use super::*;

#[tokio::test]
async fn saves_persists_and_runs_a_harmless_child() {
    let dir = std::env::temp_dir().join(format!("homepod-tunnels-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let svc = TunnelService::new_in(
        bus.clone(),
        &crate::config::Config::default(),
        &dir,
        tokio::runtime::Handle::current(),
    );
    let mut s = spec();
    s.key_path = String::new();
    let saved = svc.save(s).unwrap();
    assert_eq!(saved.id, 1);
    assert_eq!(
        svc.save(TunnelSpec {
            id: 99,
            ..saved.clone()
        })
        .unwrap_err()
        .to_string(),
        "no such tunnel"
    );
    let again = TunnelService::new_in(
        bus.clone(),
        &crate::config::Config::default(),
        &dir,
        tokio::runtime::Handle::current(),
    );
    assert_eq!(again.list().len(), 1);

    // Not ssh: a harmless long sleep stands in for the child process.
    svc.launch(1, "/bin/sleep", vec!["30".into()]).unwrap();
    assert!(svc.list()[0].running && svc.list()[0].pid.is_some());
    assert!(svc.launch(1, "/bin/sleep", vec!["30".into()]).is_err());
    assert!(svc.save(saved.clone()).is_err(), "no edit while running");
    svc.stop(1);
    for _ in 0..100 {
        if !svc.list()[0].running {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(!svc.list()[0].running);
    assert_eq!(svc.list()[0].last_error, "");

    // A child that exits on its own reports why.
    svc.launch(
        1,
        "/bin/sh",
        vec![
            "-c".into(),
            "echo 'Permission denied (publickey).' >&2; exit 255".into(),
        ],
    )
    .unwrap();
    for _ in 0..100 {
        if !svc.list()[0].running {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(svc.list()[0].last_error, "Permission denied (publickey).");
    assert!(svc.launch(1, "/nonexistent/ssh", vec![]).is_err());
    assert_eq!(svc.list()[0].last_error, NOT_AVAILABLE);
    assert!(svc.delete(1).unwrap());
    assert!(svc.list().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn saved_commands_persist_and_old_files_still_load() {
    let dir = std::env::temp_dir().join(format!("homepod-tunnels-cmds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("state")).unwrap();
    // A tunnels.json written before quick commands existed: no "commands" anywhere.
    std::fs::write(
        dir.join("state").join("tunnels.json"),
        r#"{"next_id": 2, "tunnels": [{"id": 1, "name": "NAS", "host": "nas.lan", "user": "pi", "port": 22,
            "forwards": [], "key_path": "", "expose": false}]}"#,
    )
    .unwrap();
    let bus = Bus::new();
    let open = || {
        TunnelService::new_in(
            bus.clone(),
            &crate::config::Config::default(),
            &dir,
            tokio::runtime::Handle::current(),
        )
    };
    let svc = open();
    assert_eq!(svc.list().len(), 1);
    assert!(svc.list()[0].spec.commands.is_empty());

    let c = svc
        .save_command(
            1,
            SavedCommand {
                id: 0,
                name: " Logs ".into(),
                command: "tail -n 20 /var/log/app.log".into(),
            },
        )
        .unwrap();
    assert_eq!((c.id, c.name.as_str()), (1, "Logs"));
    let c2 = svc
        .save_command(
            1,
            SavedCommand {
                id: 0,
                name: "Temp".into(),
                command: "vcgencmd measure_temp".into(),
            },
        )
        .unwrap();
    assert_eq!(c2.id, 2);
    svc.save_command(
        1,
        SavedCommand {
            id: 2,
            name: "CPU temp".into(),
            command: "vcgencmd measure_temp".into(),
        },
    )
    .unwrap();
    assert!(svc
        .save_command(
            1,
            SavedCommand {
                id: 0,
                name: "Bad".into(),
                command: "a\nb".into()
            }
        )
        .is_err());
    assert!(svc
        .save_command(
            9,
            SavedCommand {
                id: 0,
                name: "X".into(),
                command: "x".into()
            }
        )
        .is_err());

    // An edit of the server (as from the web panel, without commands) keeps them.
    let mut edited = svc.list()[0].spec.clone();
    edited.commands.clear();
    edited.name = "NAS 2".into();
    svc.save(edited).unwrap();

    let again = open();
    let cmds = &again.list()[0].spec.commands;
    assert_eq!(cmds.len(), 2);
    assert_eq!(cmds[1].name, "CPU temp");
    assert_eq!(again.list()[0].spec.name, "NAS 2");
    assert!(again.delete_command(1, 1).unwrap());
    assert!(!again.delete_command(1, 1).unwrap());
    assert_eq!(open().list()[0].spec.commands.len(), 1);
    // Unknown command ids are refused (nothing runs).
    assert!(again.run_quick(1, "u:1").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
