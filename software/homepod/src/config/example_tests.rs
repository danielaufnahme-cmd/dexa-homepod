//! Tests of `config` (example tests).

//! `deploy/config.example.toml` against the real settings structs: every key in the example must be read by the
//! code, and every key the code reads must be in the example (active or as a commented default).

use std::collections::{BTreeMap, BTreeSet};

/// Section name -> the field names of the struct(s) that read it (a section can have several readers).
fn readers() -> BTreeMap<&'static str, Vec<&'static str>> {
    let mut m: BTreeMap<&'static str, Vec<&'static str>> = BTreeMap::new();
    for r in super::schema::registry() {
        m.entry(r.section)
            .or_default()
            .extend(r.fields.iter().copied());
    }
    m
}

/// Remove the comment marker of lines that are commented-out TOML (`# [section]`, `# key = value`);
/// prose comments stay comments.
fn uncomment(text: &str) -> String {
    let is_toml = |l: &str| {
        let t = l.trim();
        let table = t.starts_with('[')
            && t.ends_with(']')
            && t.len() > 2
            && t[1..t.len() - 1]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '[' | ']'));
        let kv = t.split_once('=').is_some_and(|(k, v)| {
            let k = k.trim().trim_matches('"');
            !k.is_empty()
                && k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' '))
                && !k.contains(' ')
                && {
                    let v = v.trim();
                    v.starts_with([
                        '"', '[', '{', '-', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9',
                    ]) || v == "true"
                        || v == "false"
                        || v.starts_with("true ")
                        || v.starts_with("false ")
                }
        });
        table || kv
    };
    // The secrets template at the end is names for secrets.toml, not config keys.
    let mut in_secrets = false;
    text.lines()
        .map(|l| {
            in_secrets |= l.contains("Template for secrets.toml");
            match l.strip_prefix('#') {
                Some(rest) if !in_secrets && is_toml(rest) && !l.starts_with("##") => {
                    rest.trim_start().to_owned()
                }
                _ => l.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn example() -> String {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../deploy/config.example.toml"
    ))
    .expect("deploy/config.example.toml")
}

#[test]
fn the_uncommented_example_parses_into_the_real_config() {
    let cfg = super::Config::from_toml_str(&example()).unwrap();
    // The active sections read back with their documented values.
    let v: crate::voice::VoiceConfig = cfg.section("voice");
    assert_eq!(v.claude_model, "claude-sonnet-5-5");
    let b: crate::buttons::ButtonsConfig = cfg.section("buttons");
    assert_eq!((b.power, b.mute, b.mode, b.action), (17, 27, 22, 6));
    let p: crate::services::power::PowerConfig = cfg.section("power");
    assert_eq!((p.address, p.cells), (0x40, 3));
}

#[test]
fn every_key_in_the_example_is_read_and_every_key_that_is_read_is_in_the_example() {
    let text = uncomment(&example());
    let table: toml::Table = text
        .parse()
        .unwrap_or_else(|e| panic!("example with comments removed does not parse: {e}"));
    let readers = readers();
    let mut missing_in_example = Vec::new();
    for (section, fields) in &readers {
        let fields: BTreeSet<&str> = fields.iter().copied().collect();
        let Some(toml::Value::Table(t)) = table.get(*section) else {
            missing_in_example.push(format!("[{section}] (whole section)"));
            continue;
        };
        for k in t.keys() {
            assert!(
                fields.contains(k.as_str())
                    || super::keys::SCRIPT_KEYS.contains(&(*section, k.as_str()))
                    || super::keys::retired(section, k),
                "[{section}] {k} is in deploy/config.example.toml but the code does not read it (it reads: {fields:?})"
            );
        }
        for f in &fields {
            if !t.contains_key(*f) {
                missing_in_example.push(format!("[{section}] {f}"));
            }
        }
    }
    assert!(
        missing_in_example.is_empty(),
        "read by the code but not in deploy/config.example.toml: {missing_in_example:?}"
    );
    // No section that nothing reads (bluetooth, ...), apart from the ones owned by another reader below.
    let known: BTreeSet<&str> = readers.keys().copied().collect();
    for name in table.keys() {
        assert!(
            known.contains(name.as_str()) || super::keys::retired(name, ""),
            "[{name}] is in deploy/config.example.toml but no settings struct reads it"
        );
    }
}

#[test]
fn every_section_the_code_asks_for_has_a_row_in_the_table_above() {
    // Guards the table itself: all `section("name")` calls in the sources name a section that readers() knows.
    let mut asked = BTreeSet::new();
    fn walk(dir: &std::path::Path, out: &mut BTreeSet<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let t = std::fs::read_to_string(&p).unwrap_or_default();
                // Only the code before the test module counts.
                let code = t.split("#[cfg(test)]").next().unwrap_or("");
                for part in code.split("section").skip(1) {
                    let rest = part.trim_start_matches(|c: char| c != '(' && c != '\n');
                    if let Some(r) = rest.strip_prefix("(\"") {
                        if let Some(name) = r.split('"').next() {
                            if name.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                                && !name.is_empty()
                            {
                                out.insert(name.to_owned());
                            }
                        }
                    }
                }
            }
        }
    }
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut asked,
    );
    let known: BTreeSet<String> = readers().keys().map(|k| (*k).to_owned()).collect();
    for a in &asked {
        assert!(known.contains(a) || a == "name", "the code reads [{a}] but config's example test (config/example_tests.rs) does not know that section; add it to readers() and to deploy/config.example.toml");
    }
}

#[test]
fn secret_names_in_the_template_cover_what_the_code_asks_for() {
    let t = example();
    for name in [
        "ANTHROPIC_API_KEY",
        "ELEVENLABS_API_KEY",
        "ELEVENLABS_VOICE_ID",
        "DEEPGRAM_API_KEY",
        "IMAP_PASSWORD",
        "CALENDAR_PASSWORD",
        "DEXA_LINK_TOKEN",
        "MATRIX_ACCESS_TOKEN",
        "NTFY_TOKEN",
        "MATRIX_CMD_PASSWORD_HASH",
        "MUSIC_SERVER_PASSWORD",
        "DHL_API_KEY",
        "AVIATIONSTACK_API_KEY",
    ] {
        assert!(t.contains(name), "{name} missing from the secrets template");
    }
}

// ------------------------------------------------------------------ start-up check

#[test]
fn the_example_config_has_no_problems() {
    let cfg = super::Config::from_toml_str_checked(&example());
    assert_eq!(cfg.problems, Vec::<String>::new());
    // ... and the commented defaults, once switched on, have none either.
    let cfg = super::Config::from_toml_str_checked(&uncomment(&example()));
    assert_eq!(cfg.problems, Vec::<String>::new());
}

#[test]
fn several_mistakes_give_exactly_these_messages() {
    let cfg = super::Config::from_toml_str_checked(
        r#"
        [buttons]
        power = 99
        mute = "twenty"
        mode = 22
        pwoer = 4
        [email]
        port = 70000
        host = "imap.example.org"
        [web]
        allowed_networks = ["192.168.1.0/24", "10.0.0.0/33", "banana"]
        [school]
        mon_fri_start = "8am"
        [school.timetable]
        mon = ["08:00-08:45 Math", "lunch"]
        funday = ["09:00-09:45 Art"]
        [calendar]
        url = "ftp://cloud.example.com"
        [leds]
        brightness = 40
        [usb_guard]
        mode = "explode"
        [presence]
        phone_mac = "aa:bb:cc"
        [watchdog]
        enabled = "yes"
        [[watchdog.servers]]
        name = "Web"
        kind = "http"
        target = "not a url"
        [buttns]
        power = 1
        "#,
    );
    let expected = [
        "[buttns]: unknown section, ignored. Did you mean `buttons`?",
        "[buttons] mute: invalid type: string \"twenty\", expected u32. The default is used.",
        "[buttons] power: 99 is not a header pin of the Raspberry Pi (use a GPIO number from 0 to 27). The default is used.",
        "[buttons] pwoer: unknown setting, ignored. Did you mean `power`?",
        "[calendar] url: \"ftp://cloud.example.com\" is not an http:// or https:// address. The default is used.",
        "[email] port: invalid value: integer `70000`, expected u16. The default is used.",
        "[leds] brightness: 40 is out of range, it must be a brightness from 1 to 31. The default is used.",
        "[presence] phone_mac: \"aa:bb:cc\" is not a MAC address like aa:bb:cc:dd:ee:ff. The default is used.",
        "[school] mon_fri_start: \"8am\" is not a time like 08:00 (24-hour HH:MM). The default is used.",
        "[school] timetable: mon: \"lunch\" must look like \"08:00-08:45 Math\".",
        "[school] timetable: day `funday` is not mon, tue, wed, thu, fri, sat or sun.",
        "[usb_guard] mode: \"explode\" is not one of \"cut\", \"warn\". The default is used.",
        "[watchdog] enabled: invalid type: string \"yes\", expected a boolean. The default is used.",
        "[watchdog] servers: server 1 (Web): 'not a url' is not a valid http target; this entry is skipped.",
        "[web] allowed_networks: \"10.0.0.0/33\": the prefix must be 0 to 32. The default is used.",
    ];
    let mut got = cfg.problems.clone();
    got.sort();
    let mut want: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(got, want, "\nactual:\n{}", cfg.problems.join("\n"));
}

#[test]
fn bad_keys_fall_back_to_their_defaults_and_good_keys_stay() {
    let cfg = super::Config::from_toml_str_checked("[buttons]\npower = 99\nmute = 5\n[web]\nallowed_networks = [\"nope\"]\n[calendar]\nurl = \"x\"\n");
    let b: crate::buttons::ButtonsConfig = cfg.section("buttons");
    let d = crate::buttons::ButtonsConfig::default();
    assert_eq!((b.power, b.mute), (d.power, 5));
    let w: crate::services::web_panel::access::WebConfig = cfg.section("web");
    assert!(w.allowed_networks.is_empty());
    let c: crate::services::calendar::CalendarConfig = cfg.section("calendar");
    assert_eq!(c.url, "");
    assert_eq!(cfg.problems.len(), 3);
}

#[test]
fn a_file_that_does_not_parse_still_starts_with_defaults() {
    let dir = std::env::temp_dir().join(format!("homepod-cfg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(&path, "[buttons\npower = 1\n").unwrap();
    let _guard = ENV.lock().unwrap();
    std::env::set_var("HOMEPOD_CONFIG", &path);
    let cfg = super::Config::load().unwrap();
    std::env::remove_var("HOMEPOD_CONFIG");
    assert_eq!(cfg.problems.len(), 1);
    assert!(
        cfg.problems[0].contains("config.toml") && cfg.problems[0].contains("defaults are used"),
        "{:?}",
        cfg.problems
    );
    let _ = std::fs::remove_dir_all(&dir);
}

static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());
