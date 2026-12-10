//! Macro deck. The HomePod sends only an id; the command line always comes
//! from the PC's own config (or a built-in default) and runs without a shell.

use std::time::Duration;

use crate::config::Config;

/// Ids that exist without any config entry.
#[cfg(test)]
pub const BUILTIN_IDS: [&str; 4] = ["screenshot_to_qr", "lock", "audio_switch", "restart"];

/// What to run for a macro id.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// Run this argv directly.
    Argv(Vec<String>),
    /// Cycle the default audio sink (pactl).
    AudioSwitch,
    /// Select a screen region and decode a QR code in it (slurp, grim, zbarimg).
    ScreenshotToQr,
}

/// Why an id was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum MacroError {
    /// Not in the config and not a built-in.
    Unknown(String),
    /// Restart requested but `[restart] enabled` is false.
    RestartDisabled,
    /// The config entry has an empty command.
    EmptyCommand(String),
}

impl std::fmt::Display for MacroError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MacroError::Unknown(id) => write!(f, "unknown macro '{}'", crate::proc::short(id, 40)),
            MacroError::RestartDisabled => write!(f, "restart is disabled in the PC config"),
            MacroError::EmptyCommand(id) => write!(f, "macro '{id}' has an empty command"),
        }
    }
}

/// Look up an id: config entries first (exact match), then the built-ins.
/// `restart` always requires `[restart] enabled = true`, also when the config
/// overrides its command.
pub fn resolve(cfg: &Config, id: &str) -> Result<Plan, MacroError> {
    if id == "restart" && !cfg.restart.enabled {
        return Err(MacroError::RestartDisabled);
    }
    if let Some(m) = cfg.macros.iter().find(|m| m.id == id) {
        if m.command.is_empty() || m.command[0].trim().is_empty() {
            return Err(MacroError::EmptyCommand(id.to_string()));
        }
        return Ok(Plan::Argv(m.command.clone()));
    }
    match id {
        "lock" => Ok(Plan::Argv(vec!["loginctl".into(), "lock-session".into()])),
        "restart" => Ok(Plan::Argv(vec!["systemctl".into(), "reboot".into()])),
        "audio_switch" => Ok(Plan::AudioSwitch),
        "screenshot_to_qr" => Ok(Plan::ScreenshotToQr),
        other => Err(MacroError::Unknown(other.to_string())),
    }
}

/// Sink names from `pactl list short sinks` (second column).
pub fn parse_short_sinks(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.split('\t').nth(1))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// The sink after `current` (wrapping); the first one if `current` is unknown.
pub fn next_sink(sinks: &[String], current: &str) -> Option<String> {
    if sinks.is_empty() {
        return None;
    }
    let idx = sinks
        .iter()
        .position(|s| s == current)
        .map(|i| (i + 1) % sinks.len())
        .unwrap_or(0);
    Some(sinks[idx].clone())
}

/// `pactl set-default-sink <name>`
pub fn set_sink_argv(name: &str) -> Vec<String> {
    vec!["pactl".into(), "set-default-sink".into(), name.into()]
}

/// A `slurp` region such as `100,200 300x400`.
pub fn valid_region(s: &str) -> bool {
    let s = s.trim();
    let Some((pos, size)) = s.split_once(' ') else {
        return false;
    };
    let Some((x, y)) = pos.split_once(',') else {
        return false;
    };
    let Some((w, h)) = size.split_once('x') else {
        return false;
    };
    [x, y, w, h].iter().all(|p| {
        !p.is_empty()
            && p.trim_start_matches('-')
                .chars()
                .all(|c| c.is_ascii_digit())
    })
}

/// `grim -g <region> <file>`
pub fn grim_region_argv(region: &str, file: &str) -> Vec<String> {
    ["grim", "-g", region, file].map(String::from).to_vec()
}

/// `zbarimg --quiet --raw <file>`
pub fn zbarimg_argv(file: &str) -> Vec<String> {
    ["zbarimg", "--quiet", "--raw", file]
        .map(String::from)
        .to_vec()
}

const T: Duration = Duration::from_secs(30);

async fn run_ok(argv: &[String], timeout: Duration) -> Result<String, String> {
    let out = crate::proc::run(argv, timeout, &[]).await?;
    if out.code == 0 {
        Ok(crate::proc::short(
            &String::from_utf8_lossy(&out.stdout),
            300,
        ))
    } else {
        Err(format!(
            "{} exited with {}: {}",
            argv[0],
            out.code,
            crate::proc::short(&out.stderr, 120)
        ))
    }
}

/// Run a resolved plan. Returns a short message.
pub async fn execute(plan: &Plan) -> Result<String, String> {
    match plan {
        Plan::Argv(argv) => run_ok(argv, T)
            .await
            .map(|s| if s.is_empty() { "done".into() } else { s }),
        Plan::AudioSwitch => {
            let out = crate::proc::run(
                &[
                    "pactl".into(),
                    "list".into(),
                    "short".into(),
                    "sinks".into(),
                ],
                T,
                &[],
            )
            .await?;
            let sinks = parse_short_sinks(&String::from_utf8_lossy(&out.stdout));
            let cur = run_ok(&["pactl".into(), "get-default-sink".into()], T)
                .await
                .unwrap_or_default();
            let next = next_sink(&sinks, &cur).ok_or("no audio sinks found")?;
            run_ok(&set_sink_argv(&next), T).await?;
            Ok(format!("audio output: {next}"))
        }
        Plan::ScreenshotToQr => {
            let region = run_ok(&["slurp".into()], Duration::from_secs(60)).await?;
            if !valid_region(&region) {
                return Err("no region selected".into());
            }
            let dir = std::env::var_os("XDG_RUNTIME_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            let file = dir.join(format!("dexa-qr-{}.png", std::process::id()));
            let file_s = file.to_string_lossy().to_string();
            let result = async {
                run_ok(&grim_region_argv(&region, &file_s), T).await?;
                run_ok(&zbarimg_argv(&file_s), T).await
            }
            .await;
            let _ = tokio::fs::remove_file(&file).await;
            result.and_then(|s| {
                if s.is_empty() {
                    Err("no QR code found".into())
                } else {
                    Ok(s)
                }
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MacroDef;

    fn cfg_with(id: &str, cmd: &[&str]) -> Config {
        let mut c = Config::default();
        c.macros.push(MacroDef {
            id: id.into(),
            label: id.into(),
            command: cmd.iter().map(|s| s.to_string()).collect(),
        });
        c
    }

    #[test]
    fn unknown_id_is_refused() {
        let c = Config::default();
        assert_eq!(
            resolve(&c, "rm_everything"),
            Err(MacroError::Unknown("rm_everything".into()))
        );
        assert!(resolve(&c, "").is_err());
    }

    #[test]
    fn restart_needs_explicit_enable() {
        let mut c = Config::default();
        assert_eq!(resolve(&c, "restart"), Err(MacroError::RestartDisabled));
        c.restart.enabled = true;
        assert_eq!(
            resolve(&c, "restart"),
            Ok(Plan::Argv(vec!["systemctl".into(), "reboot".into()]))
        );
        // A config override of "restart" is gated too.
        let mut c2 = cfg_with("restart", &["true"]);
        assert_eq!(resolve(&c2, "restart"), Err(MacroError::RestartDisabled));
        c2.restart.enabled = true;
        assert_eq!(resolve(&c2, "restart"), Ok(Plan::Argv(vec!["true".into()])));
    }

    #[test]
    fn builtins_exist_with_safe_defaults() {
        let c = Config::default();
        assert_eq!(
            resolve(&c, "lock"),
            Ok(Plan::Argv(vec!["loginctl".into(), "lock-session".into()]))
        );
        assert_eq!(resolve(&c, "audio_switch"), Ok(Plan::AudioSwitch));
        assert_eq!(resolve(&c, "screenshot_to_qr"), Ok(Plan::ScreenshotToQr));
        for id in BUILTIN_IDS.iter().filter(|i| **i != "restart") {
            assert!(resolve(&c, id).is_ok());
        }
    }

    #[test]
    fn config_macro_overrides_builtin_and_is_exact_match() {
        let c = cfg_with("lock", &["swaylock", "-f"]);
        assert_eq!(
            resolve(&c, "lock"),
            Ok(Plan::Argv(vec!["swaylock".into(), "-f".into()]))
        );
        assert!(resolve(&c, "lock ").is_err());
        assert!(resolve(&c, "LOCK").is_err());
        assert!(resolve(&cfg_with("e", &[]), "e").is_err());
    }

    #[tokio::test]
    async fn received_text_never_reaches_a_shell() {
        // An attacker-chosen id is only compared, never executed or interpolated.
        let c = cfg_with("echo_it", &["echo", "fixed"]);
        let evil = "echo_it; touch /tmp/dexa-pwned $(id)";
        assert_eq!(resolve(&c, evil), Err(MacroError::Unknown(evil.into())));
        // The configured argv runs exactly as written.
        let plan = resolve(&c, "echo_it").unwrap();
        assert_eq!(plan, Plan::Argv(vec!["echo".into(), "fixed".into()]));
        assert_eq!(execute(&plan).await.unwrap(), "fixed");
        assert!(!std::path::Path::new("/tmp/dexa-pwned").exists());
    }

    #[test]
    fn audio_switch_helpers() {
        let list = "50\talsa_output.a\tPipeWire\ts32le 2ch 48000Hz\tSUSPENDED\n51\talsa_output.b\tPipeWire\ts32le 2ch 48000Hz\tRUNNING\n";
        let sinks = parse_short_sinks(list);
        assert_eq!(sinks, vec!["alsa_output.a", "alsa_output.b"]);
        assert_eq!(
            next_sink(&sinks, "alsa_output.a").as_deref(),
            Some("alsa_output.b")
        );
        assert_eq!(
            next_sink(&sinks, "alsa_output.b").as_deref(),
            Some("alsa_output.a")
        );
        assert_eq!(next_sink(&sinks, "other").as_deref(), Some("alsa_output.a"));
        assert_eq!(next_sink(&[], "x"), None);
        assert_eq!(set_sink_argv("s"), ["pactl", "set-default-sink", "s"]);
    }

    #[test]
    fn qr_helpers() {
        assert!(valid_region("10,20 300x400"));
        assert!(!valid_region("10,20 300x400; rm"));
        assert!(!valid_region(""));
        assert_eq!(
            grim_region_argv("1,2 3x4", "/f.png"),
            ["grim", "-g", "1,2 3x4", "/f.png"]
        );
        assert_eq!(
            zbarimg_argv("/f.png"),
            ["zbarimg", "--quiet", "--raw", "/f.png"]
        );
    }
}
