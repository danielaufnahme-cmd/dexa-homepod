//! Tunnels, SSH, SSH quick commands and ScreenSleep.

use super::fixture::Fixture;
use super::*;

/// One stretch of the Tools wiring test, run in order by `tools_lock_and_settings_behave`.
pub(super) fn tunnels_ssh_and_sleep(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let t = win.global::<Tools>();
    let ev = |e: Event| state.borrow_mut().handle_event(win, e);
    let rx = &mut fx.rx;
    // ---- tunnels: validation and save
    assert!(build_spec(
        &TunnelSpec::default(),
        "n",
        "h",
        "",
        "22",
        "local",
        "8080",
        ""
    )
    .is_err());
    assert!(build_spec(
        &TunnelSpec::default(),
        "n",
        "h",
        "",
        "99999",
        "dynamic",
        "1080",
        ""
    )
    .is_err());
    let ok = build_spec(
        &TunnelSpec::default(),
        "n",
        "h",
        "u",
        "",
        "dynamic",
        "1080",
        "",
    )
    .unwrap();
    assert_eq!((ok.port, ok.forwards[0].kind.as_str()), (22, "dynamic"));

    // ---- SSH: no forward makes a plain server; tapping one opens the terminal with ssh; back returns to the list
    let plain = build_spec(
        &TunnelSpec::default(),
        "Pi",
        "pi.lan",
        "pi",
        "22",
        "local",
        "",
        "",
    )
    .unwrap();
    assert!(plain.forwards.is_empty(), "the port forward is optional");
    let mut with_fwd = plain.clone();
    with_fwd.forwards = ok.forwards.clone();
    assert!(
        build_spec(&with_fwd, "Pi", "pi.lan", "pi", "22", "local", "", "")
            .unwrap()
            .forwards
            .is_empty(),
        "emptying BIND and TARGET removes the forward of an edit"
    );
    ev(Event::LockState {
        locked: false,
        areas: Vec::new(),
        lockout_until: 0,
        guest: false,
    });
    t.invoke_open_tool("tunnels".into());
    ev(Event::Tunnels(demo::tunnels()));
    drain(rx);
    t.invoke_tn_connect("4".into());
    assert_eq!(t.get_tool(), "terminal");
    assert!(
        matches!(drain(rx).as_slice(), [Command::SshConnect { id: 4, cols, rows }] if *cols >= 20 && *rows >= 5)
    );
    t.invoke_back();
    assert!(
        t.get_open() && t.get_tool() == "tunnels",
        "back: the server list"
    );
    assert_eq!(drain(rx), vec![Command::TermClose, Command::TunnelsRefresh]);
    t.invoke_tn_connect("999".into());
    assert!(drain(rx).is_empty(), "an unknown server does nothing");
    // The Terminal behind the PIN: the pad first, ssh after the unlock.
    ev(Event::LockState {
        locked: true,
        areas: vec!["terminal".into()],
        lockout_until: 0,
        guest: false,
    });
    t.invoke_tn_connect("4".into());
    assert!(t.get_pin_open() && t.get_tool() == "tunnels");
    assert!(drain(rx).is_empty(), "nothing leaves while locked");
    ev(Event::LockState {
        locked: false,
        areas: vec!["terminal".into()],
        lockout_until: 0,
        guest: false,
    });
    assert_eq!(t.get_tool(), "terminal");
    assert!(matches!(
        drain(rx).as_slice(),
        [Command::SshConnect { id: 4, .. }]
    ));
    t.invoke_back();
    t.invoke_back();
    assert!(!t.get_open());
    drain(rx);

    // ---- SSH quick commands: ids only leave the UI; docker shows only where it works
    t.invoke_open_tool("tunnels".into());
    ev(Event::Tunnels(demo::tunnels()));
    drain(rx);
    t.invoke_tn_quick("4".into());
    assert_eq!(t.get_qc_server(), "4");
    assert_eq!(drain(rx), vec![Command::SshQuickProbe { id: 4 }]);
    let ids = |t: &Tools| {
        t.get_qc_cmds()
            .iter()
            .map(|c| c.id.to_string())
            .collect::<Vec<_>>()
    };
    assert!(
        !ids(&t).contains(&"b:docker".to_string()),
        "docker hidden until it works"
    );
    assert!(
        ids(&t).contains(&"u:1".to_string()),
        "saved commands listed"
    );
    ev(Event::SshDocker { id: 4, ok: true });
    assert!(ids(&t).contains(&"b:docker".to_string()));
    t.invoke_qc_run("b:disk".into());
    assert!(t.get_qc_running());
    assert_eq!(
        drain(rx),
        vec![Command::SshQuickRun {
            id: 4,
            cmd: "b:disk".into()
        }]
    );
    t.invoke_qc_run("b:memory".into());
    assert!(drain(rx).is_empty(), "one command at a time");
    ev(Event::SshQuick(QuickResult {
        server: 4,
        cmd: "b:disk".into(),
        title: "Disk space".into(),
        output: "Filesystem  Size\n".into(),
        exit_code: Some(0),
        duration_ms: 1500,
        ..QuickResult::default()
    }));
    assert!(!t.get_qc_running());
    assert_eq!(t.get_qc_meta(), "exit 0  ·  1.5 s");
    assert!(!t.get_qc_failed());
    t.invoke_qc_rerun();
    assert_eq!(
        drain(rx),
        vec![Command::SshQuickRun {
            id: 4,
            cmd: "b:disk".into()
        }]
    );
    ev(Event::SshQuick(QuickResult {
        server: 4,
        cmd: "b:disk".into(),
        error: "timed out after 20 s".into(),
        ..QuickResult::default()
    }));
    assert!(t.get_qc_failed());
    assert_eq!(t.get_qc_meta(), "timed out after 20 s");
    // Add a command: the form checks it, then one save command with the text.
    t.invoke_qc_new();
    assert!(t.get_qc_form());
    t.invoke_qc_save();
    assert!(
        t.get_qc_form() && t.get_qc_error() != "",
        "a name is needed"
    );
    for k in ["L", "s"] {
        t.invoke_kb_key(k.into());
    }
    t.invoke_kb_key("enter".into());
    assert_eq!(t.get_kb_target(), "qc-cmd");
    for k in ["l", "s", " ", "-", "l"] {
        t.invoke_kb_key(k.into());
    }
    t.invoke_qc_save();
    assert!(!t.get_qc_form());
    assert_eq!(
        drain(rx),
        vec![Command::SshCommandSave {
            id: 4,
            command: SavedCommand {
                id: 0,
                name: "Ls".into(),
                command: "ls -l".into()
            }
        }]
    );
    // Delete asks first.
    t.invoke_qc_edit_cmd("u:2".into());
    t.invoke_qc_delete();
    assert!(drain(rx).is_empty() && t.get_qc_confirm());
    t.invoke_qc_delete();
    assert_eq!(drain(rx), vec![Command::SshCommandDelete { id: 4, cmd: 2 }]);
    // Back: quick commands -> server list -> launcher.
    t.invoke_back();
    assert!(t.get_qc_server().is_empty() && t.get_tool() == "tunnels");
    t.invoke_back();
    t.invoke_back();
    drain(rx);

    // ---- ScreenSleep: sleeps when eligible, ignored while ringing, a touch wakes it
    win.set_ringing_active(true);
    ev(Event::ScreenSleep);
    assert!(!win.get_screen_off());
    win.set_ringing_active(false);
    ev(Event::ScreenSleep);
    assert!(win.get_screen_off());
    ev(Event::WakeScreen);
    assert!(!win.get_screen_off());
}
