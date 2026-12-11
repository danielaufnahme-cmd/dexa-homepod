//! Unit tests for config parsing, validation and saving.

use super::*;

#[test]
fn template_parses_and_has_safe_defaults() {
    let c = parse(TEMPLATE).unwrap();
    assert!(!c.restart.enabled);
    assert!(c.macros.is_empty());
    assert!(c.repos.is_empty());
    assert_eq!(c.usb_url, "http://10.55.0.1:8080");
    assert!(c.monitor.outputs.contains_key("DP-4"));
    assert!(c.monitor.outputs.contains_key("HDMI-A-2"));
    assert!(c.open_url.enabled && c.mic_watch.enabled && c.clipboard.receive);
}

#[test]
fn new_switches_can_be_turned_off() {
    let c = parse(
        "[open_url]\nenabled=false\n[mic_watch]\nenabled=false\n[clipboard]\nreceive=false\n",
    )
    .unwrap();
    assert!(
        !c.open_url.enabled && !c.mic_watch.enabled && !c.clipboard.receive && c.clipboard.sync
    );
}

#[test]
fn empty_file_gives_defaults() {
    assert_eq!(parse("").unwrap(), Config::default());
}

#[test]
fn macros_and_repos_parse() {
    let c = parse(
        r#"
[[macro]]
id = "pause"
label = "Pause"
command = ["playerctl", "pause"]
[[repo]]
path = "~/x"
auto_pull = true
"#,
    )
    .unwrap();
    assert_eq!(c.macros[0].command, vec!["playerctl", "pause"]);
    assert!(c.repos[0].auto_pull && !c.repos[0].auto_push);
}

#[test]
fn save_roundtrips() {
    let mut c = Config::default();
    c.token = Secret::new("t");
    c.macros.push(MacroDef {
        id: "a".into(),
        label: "A".into(),
        command: vec!["true".into()],
    });
    c.repos.push(RepoCfg {
        path: "/r".into(),
        auto_pull: false,
        auto_push: true,
    });
    let text = toml::to_string_pretty(&c).unwrap();
    assert_eq!(parse(&text).unwrap(), c);
}

#[test]
fn token_never_in_debug_output() {
    let c = Config {
        token: Secret::new("hunter2-secret"),
        ..Config::default()
    };
    assert!(!format!("{c:?}").contains("hunter2"));
}

#[test]
fn private_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("dexa-cfg-test-{}", std::process::id()));
    let p = dir.join("c.toml");
    write_private(&p, "token = \"x\"").unwrap();
    assert_eq!(
        std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(permission_warning(&p).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
