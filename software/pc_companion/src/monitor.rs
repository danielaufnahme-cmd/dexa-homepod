//! Monitor bridge: brightness through `ddcutil`, night light through `gammastep`.

use std::time::Duration;

use tokio::process::{Child, Command};

use crate::config::{Config, DdcTarget};

/// `ddcutil [--display N | --bus N] setvcp 10 <percent>`; None if the output has no number.
pub fn ddcutil_argv(target: &DdcTarget, percent: u8) -> Option<Vec<String>> {
    let mut v = vec!["ddcutil".to_string()];
    match (target.display, target.bus) {
        (Some(d), _) => v.extend(["--display".into(), d.to_string()]),
        (None, Some(b)) => v.extend(["--bus".into(), b.to_string()]),
        (None, None) => return None,
    }
    v.extend(["setvcp".into(), "10".into(), percent.min(100).to_string()]);
    Some(v)
}

/// Lowest and highest colour temperature gammastep accepts.
pub const TEMP_RANGE: (u32, u32) = (1000, 25000);

/// `gammastep -m wayland -O <kelvin>` (one-shot mode; stays running until killed).
pub fn gammastep_argv(kelvin: u32) -> Vec<String> {
    let k = kelvin.clamp(TEMP_RANGE.0, TEMP_RANGE.1);
    ["gammastep", "-m", "wayland", "-O"]
        .iter()
        .map(|s| s.to_string())
        .chain([k.to_string()])
        .collect()
}

/// Set brightness of a named output.
pub async fn set_brightness(cfg: &Config, output: &str, percent: u8) -> Result<String, String> {
    let target = cfg
        .monitor
        .outputs
        .get(output)
        .ok_or_else(|| format!("output {output} is not in the config"))?;
    let argv = ddcutil_argv(target, percent)
        .ok_or_else(|| format!("output {output} has no ddcutil display/bus number yet"))?;
    let out = crate::proc::run(&argv, Duration::from_secs(15), &[]).await?;
    if out.code == 0 {
        Ok(format!("{output} brightness {}%", percent.min(100)))
    } else {
        Err(crate::proc::short(&out.stderr, 120))
    }
}

/// Owner of the running gammastep child.
#[derive(Default)]
pub struct NightLight {
    child: tokio::sync::Mutex<Option<Child>>,
}

impl NightLight {
    /// Switch on (start/restart gammastep) or off (stop it).
    pub async fn set(&self, on: bool, kelvin: u32) -> Result<String, String> {
        let mut guard = self.child.lock().await;
        if let Some(mut old) = guard.take() {
            let _ = old.kill().await;
        }
        if !on {
            return Ok("night light off".into());
        }
        let argv = gammastep_argv(kelvin);
        let child = Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("cannot start gammastep: {e}"))?;
        *guard = Some(child);
        Ok(format!(
            "night light on, {} K",
            kelvin.clamp(TEMP_RANGE.0, TEMP_RANGE.1)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ddcutil_argv_by_display_and_bus() {
        let d = DdcTarget {
            display: Some(2),
            bus: None,
        };
        assert_eq!(
            ddcutil_argv(&d, 40).unwrap(),
            ["ddcutil", "--display", "2", "setvcp", "10", "40"]
        );
        let b = DdcTarget {
            display: None,
            bus: Some(7),
        };
        assert_eq!(
            ddcutil_argv(&b, 200).unwrap(),
            ["ddcutil", "--bus", "7", "setvcp", "10", "100"]
        );
        assert!(ddcutil_argv(&DdcTarget::default(), 10).is_none());
    }

    #[test]
    fn gammastep_argv_clamps() {
        assert_eq!(
            gammastep_argv(4500),
            ["gammastep", "-m", "wayland", "-O", "4500"]
        );
        assert_eq!(gammastep_argv(10).last().unwrap(), "1000");
        assert_eq!(gammastep_argv(99999).last().unwrap(), "25000");
    }

    #[tokio::test]
    async fn unknown_or_unnumbered_output_is_refused_without_running_anything() {
        let cfg = Config::default();
        assert!(set_brightness(&cfg, "eDP-9", 50)
            .await
            .unwrap_err()
            .contains("not in the config"));
        assert!(set_brightness(&cfg, "DP-4", 50)
            .await
            .unwrap_err()
            .contains("no ddcutil"));
    }

    #[tokio::test]
    async fn night_light_off_without_child_is_fine() {
        assert_eq!(
            NightLight::default().set(false, 4500).await.unwrap(),
            "night light off"
        );
    }
}
