//! Start-up check of config.toml: every problem becomes one plain sentence naming the section, the key and what is wrong.

use super::keys::{apply_renames, retired, SCRIPT_KEYS};
use super::load::Config;
use super::rules::{clock_ok, rule_problem, RULES};
use super::schema::{registry, Reader};
use super::suggest::{did_you_mean, tidy};

/// Check `table` against the settings structs. Returns one sentence per problem; the offending keys are removed from
/// `table`, so the default applies to them and everything else in the file still counts.
pub fn validate(table: &mut toml::Table) -> Vec<String> {
    apply_renames(table);
    let readers = registry();
    let mut problems = Vec::new();
    let known_sections: Vec<&str> = {
        let mut v: Vec<&str> = readers.iter().map(|r| r.section).collect();
        v.dedup();
        v
    };

    let names: Vec<String> = table.keys().cloned().collect();
    for name in names {
        if retired(&name, "") {
            table.remove(&name);
            continue;
        }
        if !known_sections.contains(&name.as_str()) {
            problems.push(format!(
                "[{name}]: unknown section, ignored.{}",
                did_you_mean(&name, known_sections.iter().copied())
            ));
            table.remove(&name);
            continue;
        }
        let Some(toml::Value::Table(section)) = table.get_mut(&name) else {
            problems.push(format!(
                "[{name}]: must be a section (write [{name}] on its own line), ignored."
            ));
            table.remove(&name);
            continue;
        };
        let these: Vec<&Reader> = readers.iter().filter(|r| r.section == name).collect();
        let known_keys: Vec<&str> = these
            .iter()
            .flat_map(|r| r.fields.iter().copied())
            .collect();
        let keys: Vec<String> = section.keys().cloned().collect();
        for key in keys {
            let value = section[&key].clone();
            let fail = |what: String| format!("[{name}] {key}: {what}. The default is used.");
            // 1. a name the code does not read
            let readers_of_key: Vec<&&Reader> = these
                .iter()
                .filter(|r| r.fields.contains(&key.as_str()))
                .collect();
            if readers_of_key.is_empty() && SCRIPT_KEYS.contains(&(name.as_str(), key.as_str())) {
                continue; // read by a script, not by this program
            }
            if readers_of_key.is_empty() && retired(&name, &key) {
                section.remove(&key);
                continue; // a removed feature: dropped quietly
            }
            if readers_of_key.is_empty() {
                problems.push(format!(
                    "[{name}] {key}: unknown setting, ignored.{}",
                    did_you_mean(&key, known_keys.iter().copied())
                ));
                section.remove(&key);
                continue;
            }
            // 2. the right kind of value (each key alone, so one mistake does not hide another)
            let mut single = toml::Table::new();
            single.insert(key.clone(), value.clone());
            let wrong = readers_of_key.iter().find_map(|r| (r.check)(&single).err());
            if let Some(msg) = wrong.filter(|m| !m.starts_with("missing field")) {
                problems.push(fail(tidy(&msg)));
                section.remove(&key);
                continue;
            }
            // 3. a value the hardware or the network can use
            let rule = RULES
                .iter()
                .find(|(s, k, _)| *s == name && *k == key)
                .map(|r| r.2);
            if let Some(msg) = rule.and_then(|r| rule_problem(r, &value)) {
                problems.push(fail(msg));
                section.remove(&key);
                continue;
            }
            // 4. entries inside the list/table
            if let Some(msg) = nested_problems(&name, &key, &value) {
                problems.extend(msg.0.into_iter().map(|m| format!("[{name}] {key}: {m}.")));
                if msg.1 {
                    section.remove(&key);
                }
            }
        }
    }
    problems
}

/// Problems inside the structured values: the watchdog server list and the school timetable. `true` = drop the whole key.
fn nested_problems(section: &str, key: &str, value: &toml::Value) -> Option<(Vec<String>, bool)> {
    match (section, key) {
        ("watchdog", "servers") => {
            let list: Vec<crate::services::watchdog::ServerCfg> = value.clone().try_into().ok()?;
            let mut out = Vec::new();
            for (i, s) in list.iter().enumerate() {
                if let Err(e) = crate::services::watchdog::validate_server(s) {
                    out.push(format!(
                        "server {} ({}): {e}; this entry is skipped",
                        i + 1,
                        if s.name.trim().is_empty() {
                            "no name"
                        } else {
                            s.name.trim()
                        }
                    ));
                }
            }
            // The watchdog drops invalid entries itself; the others stay.
            (!out.is_empty()).then_some((out, false))
        }
        ("school", "timetable") => {
            let toml::Value::Table(days) = value else {
                return None;
            };
            let mut out = Vec::new();
            for (day, entries) in days {
                if !["mon", "tue", "wed", "thu", "fri", "sat", "sun"].contains(&day.as_str()) {
                    out.push(format!(
                        "day `{day}` is not mon, tue, wed, thu, fri, sat or sun"
                    ));
                    continue;
                }
                for e in entries
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.as_str())
                {
                    let (range, subject) = e.split_once(' ').unwrap_or((e, ""));
                    let ok = range
                        .split_once('-')
                        .is_some_and(|(a, b)| clock_ok(a) && clock_ok(b))
                        && !subject.trim().is_empty();
                    if !ok {
                        out.push(format!(
                            "{day}: \"{e}\" must look like \"08:00-08:45 Math\""
                        ));
                    }
                }
            }
            (!out.is_empty()).then_some((out, false))
        }
        _ => None,
    }
}

/// Tell the owner: the log now, the screen (a toast and a notification card) once the UI is listening, and the web panel
/// (`/api/status` lists `config_problems`). Nothing to do when the file is fine.
pub fn announce_problems(config: &Config, bus: &crate::bus::Bus, rt: &tokio::runtime::Handle) {
    if config.problems.is_empty() {
        return;
    }
    for p in &config.problems {
        tracing::warn!("config: {p}");
    }
    let (bus, problems) = (bus.clone(), config.problems.clone());
    rt.spawn(async move {
        // The screen subscribes a moment after start; events sent before that are lost.
        tokio::time::sleep(std::time::Duration::from_secs(12)).await;
        let n = problems.len();
        bus.emit(crate::bus::Event::Toast(format!(
            "Config: {n} problem{} in config.toml, defaults used",
            if n == 1 { "" } else { "s" }
        )));
        bus.emit(crate::bus::Event::Notification {
            kind: "alert".into(),
            title: "config.toml has problems".into(),
            text: problems.join("\n"),
        });
    });
}
