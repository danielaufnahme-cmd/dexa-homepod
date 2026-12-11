//! Tests of validation and the exact argument lists.

use super::super::validate::{is_loopback_addr, parse_bind, valid_key_path};
use super::*;

#[test]
fn builds_the_exact_argv() {
    let argv = build_argv(&spec(), &TunnelConfig::default(), &roots()).unwrap();
    let want: Vec<&str> = vec![
        "-N",
        "-T",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "BatchMode=yes",
        "-o",
        "ServerAliveInterval=30",
        "-o",
        "ServerAliveCountMax=3",
        "-p",
        "2222",
        "-i",
        "/home/u/.ssh/id_ed25519",
        "-o",
        "IdentitiesOnly=yes",
        "-L",
        "127.0.0.1:8080:localhost:80",
        "-D",
        "127.0.0.1:1080",
        "-R",
        "127.0.0.1:9000:10.0.0.5:22",
        "--",
        "daniel@nas.example.org",
    ];
    assert_eq!(argv, want);
    let cfg = TunnelConfig {
        accept_new_host_keys: true,
    };
    assert!(build_argv(&spec(), &cfg, &roots())
        .unwrap()
        .join(" ")
        .contains("StrictHostKeyChecking=accept-new"));
}

#[test]
fn rejects_option_injection_and_odd_characters() {
    for bad in [
        "-oProxyCommand=x",
        "host name",
        "host\n",
        "ho;st",
        "a$b",
        "",
        ".hidden",
    ] {
        let mut s = spec();
        s.host = bad.into();
        assert!(validate(&s, &roots()).is_err(), "host {bad:?}");
    }
    let mut s = spec();
    s.user = "-l root".into();
    assert!(validate(&s, &roots()).is_err());
    s = spec();
    s.forwards[0].target = "-oFoo:80".into();
    assert!(validate(&s, &roots()).is_err());
    s = spec();
    s.forwards[0].target = "host:80 -R x".into();
    assert!(validate(&s, &roots()).is_err());
    s = spec();
    s.forwards[0].bind = "8080 -x".into();
    assert!(validate(&s, &roots()).is_err());
    s = spec();
    s.forwards[1].target = "x:1".into();
    assert!(validate(&s, &roots()).is_err(), "dynamic with a target");
    s = spec();
    s.forwards[0].kind = "bogus".into();
    assert!(validate(&s, &roots()).is_err());
    s = spec();
    s.forwards = vec![s.forwards[0].clone(); MAX_FORWARDS + 1];
    assert!(validate(&s, &roots()).is_err(), "too many forwards");
    // No forward at all is a plain server for the terminal: valid, but there is nothing to run in the background.
    s = spec();
    s.forwards.clear();
    assert!(validate(&s, &roots()).is_ok());
    assert!(build_argv(&s, &TunnelConfig::default(), &roots()).is_err());
    s = spec();
    s.name = "bad\u{7}".into();
    assert!(validate(&s, &roots()).is_err());
}

#[test]
fn key_paths_are_confined() {
    let r = roots();
    assert!(valid_key_path("", &r));
    assert!(valid_key_path("/home/u/.ssh/id", &r));
    assert!(valid_key_path("/data/ssh/k", &r));
    for bad in [
        "/etc/shadow",
        "relative/key",
        "/home/u/.ssh/../../etc/passwd",
        "-i/home/u/.ssh/x",
        "/home/u/.ssh/a b",
        "/home/u/.sshx/k",
    ] {
        assert!(!valid_key_path(bad, &r), "{bad}");
    }
}

#[test]
fn non_loopback_listening_needs_expose() {
    let mut s = spec();
    s.forwards[0].bind = "0.0.0.0:8080".into();
    assert!(validate(&s, &roots()).is_err());
    s.expose = true;
    let argv = build_argv(&s, &TunnelConfig::default(), &roots()).unwrap();
    assert!(argv.contains(&"0.0.0.0:8080:localhost:80".to_string()));
    assert_eq!(parse_bind("9").unwrap(), ("127.0.0.1".into(), 9));
    assert_eq!(parse_bind("localhost:5").unwrap(), ("localhost".into(), 5));
    assert!(parse_bind("0").is_err());
    assert!(parse_bind("70000").is_err());
    assert!(parse_bind("evil.com:80").is_err());
    assert!(
        is_loopback_addr("127.0.0.2")
            && is_loopback_addr("[::1]")
            && !is_loopback_addr("192.168.1.1")
    );
}

#[test]
fn error_text_is_one_clean_line() {
    assert_eq!(
        clean_error("warning x\n\nPermission denied (publickey).\n"),
        "Permission denied (publickey)."
    );
    assert_eq!(clean_error("a\u{1b}[31mb"), "a[31mb");
    assert!(clean_error(&"x".repeat(500)).len() <= 160);
}

#[test]
fn the_terminal_session_argv_is_key_only_and_injection_safe() {
    let mut s = spec();
    s.forwards.clear();
    s.key_path = "/home/u/.ssh/id_ed25519".into();
    let argv = session_argv(&s, &TunnelConfig::default(), &roots()).unwrap();
    assert_eq!(
        argv,
        [
            "-t",
            "-o",
            "BatchMode=yes",
            "-o",
            "PreferredAuthentications=publickey",
            "-o",
            "PasswordAuthentication=no",
            "-o",
            "KbdInteractiveAuthentication=no",
            "-o",
            "ServerAliveInterval=30",
            "-p",
            "2222",
            "-i",
            "/home/u/.ssh/id_ed25519",
            "-o",
            "IdentitiesOnly=yes",
            "--",
            "daniel@nas.example.org",
        ]
    );
    // An entry with forwards opens the same plain session: no -L/-R/-D in the terminal.
    let argv = session_argv(&spec(), &TunnelConfig::default(), &roots()).unwrap();
    assert!(!argv
        .iter()
        .any(|a| a == "-L" || a == "-R" || a == "-D" || a == "-N"));
    let cfg = TunnelConfig {
        accept_new_host_keys: true,
    };
    let argv = session_argv(&spec(), &cfg, &roots()).unwrap();
    assert!(argv.contains(&"StrictHostKeyChecking=accept-new".to_string()));
    assert_eq!(
        argv[argv.len() - 2],
        "--",
        "the destination always comes after --"
    );

    // A saved host or user can never become an option or a shell command.
    for bad in [
        "-oProxyCommand=sh -c reboot",
        "-oProxyCommand=x",
        "a;rm -rf ~",
        "$(reboot)",
        "`id`",
        "host|nc",
        "host name",
        "host\n-oX",
    ] {
        let mut s = spec();
        s.host = bad.into();
        assert!(
            session_argv(&s, &TunnelConfig::default(), &roots()).is_err(),
            "host {bad:?}"
        );
    }
    for bad in ["-l root", "root;id", "-oX"] {
        let mut s = spec();
        s.user = bad.into();
        assert!(
            session_argv(&s, &TunnelConfig::default(), &roots()).is_err(),
            "user {bad:?}"
        );
    }
    let mut s = spec();
    s.key_path = "/tmp/key".into();
    assert!(
        session_argv(&s, &TunnelConfig::default(), &roots()).is_err(),
        "key outside ~/.ssh"
    );
}
