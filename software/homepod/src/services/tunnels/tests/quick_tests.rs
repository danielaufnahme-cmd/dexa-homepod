//! Tests of the quick commands: argument list, built-ins, output cleaning, time-out and output cap.

use super::*;

#[test]
fn quick_command_argv_is_key_only_with_the_remote_command_as_one_argument() {
    let mut s = spec();
    s.forwards.clear();
    let argv = quick::quick_argv(&s, &TunnelConfig::default(), &roots(), "df -h").unwrap();
    assert_eq!(
        argv,
        [
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "PreferredAuthentications=publickey",
            "-o",
            "PasswordAuthentication=no",
            "-o",
            "KbdInteractiveAuthentication=no",
            "-o",
            "ConnectTimeout=10",
            "-p",
            "2222",
            "-i",
            "/home/u/.ssh/id_ed25519",
            "-o",
            "IdentitiesOnly=yes",
            "--",
            "daniel@nas.example.org",
            "df -h",
        ]
    );
    assert!(
        !argv.iter().any(|a| a == "-t" || a == "-L" || a == "-N"),
        "no tty, no forwards"
    );
    // The owner's command line stays ONE argument after the destination, whatever it contains.
    let line = "docker ps --format 'table {{.Names}}' | head -5; echo \"$HOME\"";
    let argv = quick::quick_argv(&s, &TunnelConfig::default(), &roots(), line).unwrap();
    assert_eq!(
        &argv[argv.len() - 3..],
        ["--", "daniel@nas.example.org", line]
    );
    assert_eq!(argv.iter().filter(|a| a.as_str() == "--").count(), 1);

    // Hostile host / user names are refused before anything runs.
    for bad in ["-oProxyCommand=x", "a;reboot", "$(id)", "host name"] {
        let mut h = s.clone();
        h.host = bad.into();
        assert!(
            quick::quick_argv(&h, &TunnelConfig::default(), &roots(), "uptime").is_err(),
            "{bad:?}"
        );
    }
    let mut u = s.clone();
    u.user = "-oX".into();
    assert!(quick::quick_argv(&u, &TunnelConfig::default(), &roots(), "uptime").is_err());
    // Empty, multi-line, control characters, too long.
    for bad in [
        "",
        "   ",
        "uptime\nreboot",
        "a\u{7}b",
        &"x".repeat(quick::MAX_COMMAND_LEN + 1),
    ] {
        assert!(
            quick::quick_argv(&s, &TunnelConfig::default(), &roots(), bad).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn quick_commands_resolve_builtins_and_saved_ones() {
    let mut s = spec();
    s.commands = vec![SavedCommand {
        id: 3,
        name: "Restart app".into(),
        command: "systemctl --user restart app".into(),
    }];
    assert_eq!(
        quick::resolve(&s, "b:disk"),
        Some(("Disk space".into(), "df -h".into()))
    );
    assert_eq!(quick::resolve(&s, "b:memory").unwrap().1, "free -h");
    assert_eq!(
        quick::resolve(&s, "b:failed").unwrap().1,
        "systemctl --failed --no-pager"
    );
    assert_eq!(
        quick::resolve(&s, "b:logs").unwrap().1,
        "journalctl -n 50 --no-pager"
    );
    assert!(quick::resolve(&s, "b:docker")
        .unwrap()
        .1
        .starts_with("docker ps --format"));
    assert_eq!(
        quick::resolve(&s, "u:3"),
        Some(("Restart app".into(), "systemctl --user restart app".into()))
    );
    assert_eq!(quick::resolve(&s, "u:4"), None);
    assert_eq!(
        quick::resolve(&s, "rm -rf /"),
        None,
        "only ids, never command text"
    );
    assert!(quick::validate_command(&SavedCommand {
        id: 0,
        name: "".into(),
        command: "ls".into()
    })
    .is_err());
    assert!(quick::validate_command(&SavedCommand {
        id: 0,
        name: "Ls".into(),
        command: "ls\n".into()
    })
    .is_ok());
    assert!(quick::validate_command(&SavedCommand {
        id: 0,
        name: "Ls".into(),
        command: "ls\nid".into()
    })
    .is_err());
}

#[test]
fn quick_output_is_cleaned() {
    assert_eq!(
        quick::clean_output(b"\x1b[1;32mok\x1b[0m\tx\r\n\x07y"),
        "ok\tx\ny"
    );
}

#[tokio::test]
async fn quick_runs_time_out_and_cap_their_output() {
    // No ssh and no network: harmless local programs stand in for it.
    let big = quick::run_capped(
        "head",
        &["-c".into(), "300000".into(), "/dev/zero".into()],
        std::time::Duration::from_secs(10),
        1000,
    )
    .await;
    assert!(big.truncated);
    assert!(big.output.len() <= 1000);
    assert!(!big.timed_out);

    let slow = quick::run_capped(
        "sleep",
        &["5".into()],
        std::time::Duration::from_millis(200),
        1000,
    )
    .await;
    assert!(slow.timed_out);
    assert_eq!(slow.exit_code, None);
    assert!(slow.duration_ms < 3000, "killed, not waited for");
    let r = quick::to_result(1, "b:uptime", "Uptime", slow);
    assert_eq!(r.error, "timed out after 20 s");

    let ok = quick::run_capped(
        "echo",
        &["up 3 days".into()],
        std::time::Duration::from_secs(5),
        1000,
    )
    .await;
    assert_eq!(ok.output, "up 3 days\n");
    assert_eq!(ok.exit_code, Some(0));
    assert!(!ok.truncated);

    let missing = quick::run_capped(
        "/nonexistent/ssh",
        &[],
        std::time::Duration::from_secs(1),
        10,
    )
    .await;
    assert_eq!(
        quick::to_result(1, "b:uptime", "Uptime", missing).error,
        NOT_AVAILABLE
    );
}
