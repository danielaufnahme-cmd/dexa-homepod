//! The real device probes: sysfs, GPIO and system files.

use std::path::Path;
use std::sync::Arc;

use super::checks::{Battery, Probe, ProbeError, Probes, RadarReading, Storage, Thermal};
use super::model::UNAVAILABLE;
use crate::services::ServiceState;

/// Reads the real parts. `hardware` is false on a machine without the Pi's GPIO: then everything that is
/// hardware answers [`ProbeError::Unavailable`] without being touched.
pub struct RealProbes {
    st: Arc<ServiceState>,
    hardware: bool,
}

impl RealProbes {
    pub fn with_hardware(st: Arc<ServiceState>, hardware: bool) -> Self {
        Self { st, hardware }
    }

    fn need_hw(&self) -> Probe<()> {
        if self.hardware {
            Ok(())
        } else {
            Err(ProbeError::Unavailable(UNAVAILABLE.into()))
        }
    }
}

/// `(name, up)` from `<root>/<iface>/operstate`: Ethernet (eth*, en*), Wi-Fi (wlan*, wl*), Tailscale (tailscale0).
pub fn net_states(root: &Path) -> Vec<(String, bool)> {
    let mut eth = false;
    let mut wifi = false;
    let mut tail = false;
    if let Ok(dir) = std::fs::read_dir(root) {
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let state = std::fs::read_to_string(e.path().join("operstate")).unwrap_or_default();
            let state = state.trim();
            if name == "tailscale0" {
                tail |= matches!(state, "up" | "unknown");
            } else if name.starts_with("wlan") || name.starts_with("wl") {
                wifi |= state == "up";
            } else if name.starts_with("eth") || name.starts_with("en") {
                eth |= state == "up";
            }
        }
    }
    vec![
        ("Ethernet".into(), eth),
        ("Wi-Fi".into(), wifi),
        ("Tailscale".into(), tail),
    ]
}

/// True when `/proc/mounts` text lists an NVMe device.
pub fn nvme_mounted(mounts: &str) -> bool {
    mounts.lines().any(|l| l.starts_with("/dev/nvme"))
}

fn read_fan_rpm(pwm: &Path) -> Option<u32> {
    std::fs::read_to_string(pwm.parent()?.join("fan1_input"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

impl Probes for RealProbes {
    fn mic_db(&self) -> Probe<Option<f32>> {
        self.need_hw()?;
        Ok(crate::services::diag::mic_dbfs())
    }

    fn radar(&self) -> Probe<RadarReading> {
        self.need_hw()?;
        let v = self.st.radar.snapshot_json();
        Ok(RadarReading {
            data: v["uart"].as_bool().unwrap_or(false) || v["online"].as_bool().unwrap_or(false),
            present: v["present"].as_bool().unwrap_or(false),
        })
    }

    fn camera_frame(&self) -> Probe<(u32, u32)> {
        self.need_hw()?;
        let bytes =
            self.st.vision.fresh_camera_frame().ok_or_else(|| {
                ProbeError::Failed("no camera picture in the last seconds".into())
            })?;
        let dims = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok());
        Ok(dims.unwrap_or((0, 0)))
    }

    fn battery(&self) -> Probe<Battery> {
        self.need_hw()?;
        let p = self.st.power.snapshot();
        if !p.available {
            return Err(ProbeError::Failed(
                "no reading from the INA219 (check the I2C wiring)".into(),
            ));
        }
        Ok(Battery {
            volts: p.voltage,
            amps: p.current_a,
            percent: p.percent,
        })
    }

    fn thermal(&self) -> Probe<Thermal> {
        self.need_hw()?;
        let fan = crate::services::guards::find_fan(Path::new("/sys/class/hwmon"));
        Ok(Thermal {
            temp_c: crate::services::guards::read_cpu_temp(Path::new("/sys/class/thermal")),
            fan_rpm: fan.as_ref().and_then(|f| read_fan_rpm(&f.pwm)),
            fan_found: fan.is_some(),
        })
    }

    fn storage(&self) -> Probe<Storage> {
        self.need_hw()?;
        let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
        let free = crate::services::health::read_system_status(&self.st.data_dir).disk_free_mb;
        Ok(Storage {
            nvme_mounted: nvme_mounted(&mounts),
            free_mb: free,
        })
    }

    fn network(&self) -> Probe<Vec<(String, bool)>> {
        // Interface state only: no packets are sent, so this cannot stall.
        Ok(net_states(Path::new("/sys/class/net")))
    }
}
