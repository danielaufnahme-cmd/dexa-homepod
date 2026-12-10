//! Bluetooth control via `bluetoothctl` CLI wrapper (connect/disconnect/devices/A2DP sink mode).

use anyhow::{Context, Result};
use tokio::process::Command;

use crate::bus::{Bus, Event};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BluetoothDevice {
    pub mac: String,
    pub name: String,
    pub connected: bool,
}

async fn run_bt(args: &[&str]) -> Result<String> {
    let out = Command::new("bluetoothctl")
        .args(args)
        .output()
        .await
        .context("Failed to execute bluetoothctl (is bluez installed?)")?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if !out.status.success() {
        let msg = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        anyhow::bail!("bluetoothctl {} failed: {msg}", args.join(" "));
    }
    Ok(stdout)
}

pub fn parse_devices_output(raw: &str, connected_macs: &[String]) -> Vec<BluetoothDevice> {
    let mut list = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("Device ") else {
            continue;
        };
        let mut parts = rest.splitn(2, ' ');
        let Some(mac) = parts.next() else { continue };
        let name = parts.next().unwrap_or(mac).trim().to_string();
        let connected = connected_macs.iter().any(|m| m.eq_ignore_ascii_case(mac));
        list.push(BluetoothDevice {
            mac: mac.to_string(),
            name,
            connected,
        });
    }
    list
}

pub async fn devices() -> Result<Vec<BluetoothDevice>> {
    let all_raw = run_bt(&["devices"]).await?;
    let conn_raw = run_bt(&["devices", "Connected"]).await.unwrap_or_default();
    let connected_macs: Vec<String> = conn_raw
        .lines()
        .filter_map(|l| l.trim().strip_prefix("Device "))
        .filter_map(|r| r.split_whitespace().next())
        .map(str::to_string)
        .collect();
    Ok(parse_devices_output(&all_raw, &connected_macs))
}

async fn resolve_target(target: &str) -> Result<(String, String)> {
    let q = target.trim();
    if q.len() == 17 && q.chars().filter(|&c| c == ':').count() == 5 {
        return Ok((q.to_string(), q.to_string()));
    }
    let devs = devices().await?;
    let q_low = q.to_lowercase();
    if let Some(d) = devs
        .iter()
        .find(|d| d.name.to_lowercase().contains(&q_low) || d.mac.eq_ignore_ascii_case(q))
    {
        return Ok((d.mac.clone(), d.name.clone()));
    }
    anyhow::bail!("Bluetooth device '{target}' not found in paired devices.")
}

pub async fn connect(bus: &Bus, target: &str) -> Result<String> {
    let (mac, name) = resolve_target(target).await?;
    let _ = run_bt(&["power", "on"]).await;
    run_bt(&["connect", &mac]).await?;
    bus.emit(Event::Bluetooth {
        connected: Some(name.clone()),
    });
    bus.emit(Event::Toast(format!("Connected to {name}")));
    Ok(format!("Connected to {name} ({mac})."))
}

pub async fn disconnect(bus: &Bus, target: Option<&str>) -> Result<String> {
    if let Some(t) = target.map(str::trim).filter(|s| !s.is_empty()) {
        let (mac, name) = resolve_target(t).await?;
        run_bt(&["disconnect", &mac]).await?;
        bus.emit(Event::Bluetooth { connected: None });
        bus.emit(Event::Toast(format!("Disconnected {name}")));
        return Ok(format!("Disconnected from {name}."));
    }
    let devs = devices().await?;
    let mut disconnected = Vec::new();
    for d in devs.into_iter().filter(|d| d.connected) {
        if run_bt(&["disconnect", &d.mac]).await.is_ok() {
            disconnected.push(d.name);
        }
    }
    bus.emit(Event::Bluetooth { connected: None });
    bus.emit(Event::Toast("Bluetooth disconnected".into()));
    if disconnected.is_empty() {
        Ok("No Bluetooth devices were connected.".into())
    } else {
        Ok(format!("Disconnected: {}.", disconnected.join(", ")))
    }
}

pub async fn sink_mode(bus: &Bus, on: bool) -> Result<String> {
    run_bt(&["power", "on"]).await?;
    if on {
        let _ = run_bt(&["agent", "NoInputNoOutput"]).await;
        let _ = run_bt(&["default-agent"]).await;
        run_bt(&["pairable", "on"]).await?;
        run_bt(&["discoverable", "on"]).await?;
        bus.emit(Event::Toast("Bluetooth speaker mode on".into()));
        Ok("Bluetooth speaker (A2DP sink) mode enabled: Dexa HomePod is now discoverable and pairable.".into())
    } else {
        run_bt(&["discoverable", "off"]).await?;
        run_bt(&["pairable", "off"]).await?;
        bus.emit(Event::Toast("Bluetooth speaker mode off".into()));
        Ok("Bluetooth speaker mode disabled.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bluetoothctl_devices() {
        let raw = "Device AA:BB:CC:DD:EE:FF AirPods Pro\nDevice 11:22:33:44:55:66 JBL Flip 6\n";
        let devs = parse_devices_output(raw, &["AA:BB:CC:DD:EE:FF".into()]);
        assert_eq!(devs.len(), 2);
        assert!(devs[0].connected);
        assert_eq!(devs[0].name, "AirPods Pro");
        assert!(!devs[1].connected);
    }
}
