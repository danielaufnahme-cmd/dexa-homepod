//! Safe-eject picker for USB drives (Tools tab).
//!
//! Lists mounted partitions of USB disks only (`lsblk -J -o NAME,LABEL,SIZE,MOUNTPOINT,TRAN,RM,TYPE`, parsed by
//! `parse_lsblk`): never the NVMe or the SD card, and only mount points under `/media`, `/run/media` or `/mnt`.
//! `Command::UsbEject { device }` ejects exactly ONE listed partition (`sync`, `udisksctl unmount -b`, then
//! `udisksctl power-off -b <disk>` when nothing else on that disk is mounted). A device that is not in the freshly read
//! list is refused. There is no "eject all".
//!
//! Events: `UsbDrives(Vec<UsbDriveView>)`, `UsbEjectResult { device, ok, message }`.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::bus::{Command, Event};
use crate::services::tooltypes::UsbDriveView;
use crate::services::ServiceState;

const OK_MOUNT_ROOTS: &[&str] = &["/media/", "/run/media/", "/mnt/"];

fn str_field(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_owned()
}

fn first_mount(v: &Value) -> String {
    let m = str_field(v, "mountpoint");
    if !m.is_empty() {
        return m;
    }
    v.get("mountpoints")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().filter_map(Value::as_str).next())
        .unwrap_or("")
        .to_owned()
}

fn mount_ok(m: &str) -> bool {
    OK_MOUNT_ROOTS.iter().any(|r| m.starts_with(r))
        && !m.contains("..")
        && !m.chars().any(char::is_control)
}

pub fn valid_device(d: &str) -> bool {
    d.strip_prefix("/dev/").is_some_and(|n| {
        !n.is_empty() && n.len() < 20 && n.chars().all(|c| c.is_ascii_alphanumeric())
    })
}

/// Mounted partitions of USB disks out of `lsblk -J` text. Garbage gives an empty list.
pub fn parse_lsblk(text: &str) -> Vec<UsbDriveView> {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for disk in v
        .get("blockdevices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let is_usb = str_field(disk, "tran") == "usb" && str_field(disk, "type") == "disk";
        let disk_name = str_field(disk, "name");
        if !is_usb || !valid_device(&format!("/dev/{disk_name}")) {
            continue;
        }
        let disk_dev = format!("/dev/{disk_name}");
        let mut parts: Vec<&Value> = disk
            .get("children")
            .and_then(Value::as_array)
            .map(|c| {
                c.iter()
                    .filter(|p| str_field(p, "type") == "part")
                    .collect()
            })
            .unwrap_or_default();
        if parts.is_empty() {
            parts.push(disk); // a drive formatted without a partition table
        }
        for p in parts {
            let mount = first_mount(p);
            let name = str_field(p, "name");
            let device = format!("/dev/{name}");
            if mount_ok(&mount) && valid_device(&device) {
                out.push(UsbDriveView {
                    device,
                    label: str_field(p, "label"),
                    size: str_field(p, "size"),
                    mountpoint: mount,
                    disk: disk_dev.clone(),
                });
            }
        }
    }
    out
}

/// May `device` be ejected, given the list just read?
pub fn is_listed(list: &[UsbDriveView], device: &str) -> Option<UsbDriveView> {
    valid_device(device)
        .then(|| list.iter().find(|d| d.device == device).cloned())
        .flatten()
}

/// The current ejectable drives (None = `lsblk` is not available).
pub async fn list() -> Option<Vec<UsbDriveView>> {
    read_list().await
}

async fn read_list() -> Option<Vec<UsbDriveView>> {
    let out = tokio::time::timeout(
        Duration::from_secs(8),
        tokio::process::Command::new("lsblk")
            .args(["-J", "-o", "NAME,LABEL,SIZE,MOUNTPOINT,TRAN,RM,TYPE"])
            .stdin(std::process::Stdio::null())
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    out.status
        .success()
        .then(|| parse_lsblk(&String::from_utf8_lossy(&out.stdout)))
}

async fn run(prog: &str, args: &[&str]) -> Result<(), String> {
    let out = tokio::time::timeout(
        Duration::from_secs(30),
        tokio::process::Command::new(prog)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output(),
    )
    .await
    .map_err(|_| format!("{prog} took too long"))?
    .map_err(|_| format!("{prog} is not available on this machine"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr)
            .lines()
            .last()
            .unwrap_or("failed")
            .chars()
            .filter(|c| !c.is_control())
            .take(120)
            .collect())
    }
}

/// Eject one listed partition. Returns a human message.
pub async fn eject(device: &str) -> Result<String, String> {
    let list = read_list()
        .await
        .ok_or("lsblk is not available on this machine")?;
    let Some(d) = is_listed(&list, device) else {
        return Err("That drive is not in the list of USB drives".into());
    };
    run("sync", &[]).await?;
    run("udisksctl", &["unmount", "-b", &d.device]).await?;
    let rest = read_list().await.unwrap_or_default();
    if rest.iter().any(|x| x.disk == d.disk) {
        return Ok(format!("{} unmounted. Other partitions of this drive are still in use, so the drive stays powered.", d.label_or_device()));
    }
    run("udisksctl", &["power-off", "-b", &d.disk]).await?;
    Ok(format!("{} can be unplugged now.", d.label_or_device()))
}

impl UsbDriveView {
    pub fn label_or_device(&self) -> String {
        if self.label.is_empty() {
            self.device.clone()
        } else {
            self.label.clone()
        }
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    if !crate::services::toolhub::binary_exists("lsblk") {
        tracing::info!("usb drives: lsblk is not available on this machine");
        return;
    }
    let st2 = st.clone();
    rt.spawn(async move {
        let mut last: Option<Vec<UsbDriveView>> = None;
        loop {
            if let Some(list) = read_list().await {
                if last.as_ref() != Some(&list) {
                    st2.bus.emit(Event::UsbDrives(list.clone()));
                    last = Some(list);
                }
            }
            tokio::time::sleep(Duration::from_secs(8)).await;
        }
    });
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Command::UsbRefresh | Command::UsbEject { .. })
                    if !crate::services::lock::allowed(crate::services::lock::Area::Usb) =>
                {
                    st.bus
                        .emit(Event::Toast("Locked: use Face ID or your PIN".into()));
                }
                Ok(Command::UsbRefresh) => {
                    if let Some(l) = read_list().await {
                        st.bus.emit(Event::UsbDrives(l));
                    }
                }
                Ok(Command::UsbEject { device }) => {
                    let st = st.clone();
                    tokio::spawn(async move {
                        let (ok, message) = match eject(&device).await {
                            Ok(m) => (true, m),
                            Err(e) => (false, e),
                        };
                        st.bus.emit(Event::UsbEjectResult {
                            device,
                            ok,
                            message,
                        });
                        if let Some(l) = read_list().await {
                            st.bus.emit(Event::UsbDrives(l));
                        }
                    });
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"blockdevices":[
      {"name":"nvme0n1","label":null,"size":"476.9G","mountpoint":null,"tran":"nvme","rm":false,"type":"disk","children":[
        {"name":"nvme0n1p1","label":"bootfs","size":"512M","mountpoint":"/boot/firmware","tran":null,"rm":false,"type":"part"},
        {"name":"nvme0n1p2","label":"rootfs","size":"476G","mountpoint":"/","tran":null,"rm":false,"type":"part"}]},
      {"name":"sda","label":null,"size":"58G","mountpoint":null,"tran":"usb","rm":true,"type":"disk","children":[
        {"name":"sda1","label":"STICK","size":"29G","mountpoint":"/run/media/pi/STICK","tran":null,"rm":true,"type":"part"},
        {"name":"sda2","label":"DATA","size":"29G","mountpoint":null,"tran":null,"rm":true,"type":"part"}]},
      {"name":"sdb","label":"BACKUP","size":"1.8T","mountpoint":"/media/pi/BACKUP","tran":"usb","rm":"1","type":"disk"},
      {"name":"sdc","label":"EVIL","size":"1G","mountpoint":"/","tran":"usb","rm":true,"type":"disk"},
      {"name":"mmcblk0","size":"32G","mountpoint":null,"tran":null,"rm":false,"type":"disk","children":[
        {"name":"mmcblk0p1","label":"x","size":"32G","mountpoint":"/mnt/card","tran":null,"rm":false,"type":"part"}]}
    ]}"#;

    #[test]
    fn only_mounted_usb_partitions_are_listed() {
        let l = parse_lsblk(SAMPLE);
        let devs: Vec<&str> = l.iter().map(|d| d.device.as_str()).collect();
        assert_eq!(devs, ["/dev/sda1", "/dev/sdb"]);
        assert_eq!(l[0].disk, "/dev/sda");
        assert_eq!(l[0].label, "STICK");
        assert_eq!(l[1].disk, "/dev/sdb");
        assert_eq!(l[1].mountpoint, "/media/pi/BACKUP");
        assert!(parse_lsblk("nope").is_empty());
        assert!(parse_lsblk(r#"{"blockdevices":[{"name":"sdz","tran":"usb","type":"disk","mountpoints":["/mnt/z"]}]}"#).len() == 1);
    }

    #[test]
    fn ejecting_is_limited_to_the_listed_drives() {
        let l = parse_lsblk(SAMPLE);
        assert!(is_listed(&l, "/dev/sda1").is_some());
        for bad in [
            "/dev/sda2",
            "/dev/nvme0n1p2",
            "/dev/sda",
            "sda1",
            "/dev/sda1 /dev/sdb",
            "/dev/../etc/passwd",
            "-b",
            "",
            "/dev/mmcblk0p1",
        ] {
            assert!(is_listed(&l, bad).is_none(), "{bad}");
        }
        assert!(
            !valid_device("/dev/sda1;rm")
                && valid_device("/dev/sda1")
                && valid_device("/dev/nvme0n1p1")
        );
    }
}
