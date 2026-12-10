//! PC health numbers: CPU/GPU temperature, RAM, load. Parsers are pure.

use std::path::Path;
use std::time::Duration;

use dexa_link::ToHomepod;

/// One `/sys/class/hwmon/hwmonN` chip.
#[derive(Debug, Clone, PartialEq)]
pub struct HwmonChip {
    /// Contents of `name`.
    pub name: String,
    /// `(label, degrees C)` per `tempN_input` (label empty if there is none).
    pub temps: Vec<(String, f32)>,
}

/// Argv for the NVIDIA query.
pub fn nvidia_smi_argv() -> Vec<String> {
    [
        "nvidia-smi",
        "--query-gpu=temperature.gpu,memory.used,memory.total",
        "--format=csv,noheader,nounits",
    ]
    .map(String::from)
    .to_vec()
}

/// `45000` (millidegrees) -> 45.0.
pub fn parse_millidegrees(text: &str) -> Option<f32> {
    let v: f32 = text.trim().parse().ok()?;
    Some(v / 1000.0)
}

/// CPU temperature from k10temp (Tctl/Tdie) or coretemp (Package id 0).
pub fn pick_cpu_temp(chips: &[HwmonChip]) -> Option<f32> {
    for chip in chips {
        let wanted: &[&str] = match chip.name.as_str() {
            "k10temp" => &["Tctl", "Tdie"],
            "coretemp" => &["Package id 0"],
            _ => continue,
        };
        for w in wanted {
            if let Some((_, t)) = chip.temps.iter().find(|(l, _)| l == w) {
                return Some(*t);
            }
        }
        if let Some((_, t)) = chip.temps.first() {
            return Some(*t);
        }
    }
    None
}

/// GPU temperature from the amdgpu hwmon chip (`edge`, else the first sensor).
pub fn pick_gpu_temp_hwmon(chips: &[HwmonChip]) -> Option<f32> {
    let chip = chips.iter().find(|c| c.name == "amdgpu")?;
    chip.temps
        .iter()
        .find(|(l, _)| l == "edge")
        .or_else(|| chip.temps.first())
        .map(|(_, t)| *t)
}

/// Temperature from the first line of the `nvidia-smi` query (`54, 4096, 16384`).
pub fn parse_nvidia_smi(out: &str) -> Option<f32> {
    out.lines().next()?.split(',').next()?.trim().parse().ok()
}

/// GPU memory (used MiB, total MiB) from the first line of the `nvidia-smi` query.
pub fn parse_nvidia_vram(out: &str) -> Option<(u64, u64)> {
    let mut f = out
        .lines()
        .next()?
        .split(',')
        .skip(1)
        .map(|v| v.trim().parse::<u64>().ok());
    let (used, total) = (f.next()??, f.next()??);
    (total > 0).then_some((used, total))
}

/// GPU memory (used MiB, total MiB) of the first amdgpu card under `/sys/class/drm`.
pub fn read_amd_vram(drm: &Path) -> Option<(u64, u64)> {
    let mut cards: Vec<_> = std::fs::read_dir(drm)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    cards.sort();
    cards.iter().find_map(|c| {
        let bytes = |name: &str| -> Option<u64> {
            std::fs::read_to_string(c.join("device").join(name))
                .ok()?
                .trim()
                .parse()
                .ok()
        };
        let (used, total) = (bytes("mem_info_vram_used")?, bytes("mem_info_vram_total")?);
        (total > 0).then_some((used >> 20, total >> 20))
    })
}

/// `/proc/meminfo` -> (used MiB, total MiB), used = MemTotal - MemAvailable.
pub fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| -> Option<u64> {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|r| r.split_whitespace().next())
            .and_then(|n| n.parse::<u64>().ok())
    };
    let total = field("MemTotal")?;
    let avail = field("MemAvailable")?;
    Some((total.saturating_sub(avail) / 1024, total / 1024))
}

/// `/proc/loadavg` -> 1/5/15 minute load.
pub fn parse_loadavg(text: &str) -> Option<[f32; 3]> {
    let mut it = text.split_whitespace();
    Some([
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    ])
}

/// Read all hwmon chips below `root` (normally `/sys/class/hwmon`).
pub fn read_hwmon(root: &Path) -> Vec<HwmonChip> {
    let mut chips = Vec::new();
    let Ok(dir) = std::fs::read_dir(root) else {
        return chips;
    };
    let mut dirs: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for d in dirs {
        let Ok(name) = std::fs::read_to_string(d.join("name")) else {
            continue;
        };
        let mut temps = Vec::new();
        for n in 1..=16 {
            let Ok(raw) = std::fs::read_to_string(d.join(format!("temp{n}_input"))) else {
                continue;
            };
            let Some(t) = parse_millidegrees(&raw) else {
                continue;
            };
            let label = std::fs::read_to_string(d.join(format!("temp{n}_label")))
                .map(|l| l.trim().to_string())
                .unwrap_or_default();
            temps.push((label, t));
        }
        chips.push(HwmonChip {
            name: name.trim().to_string(),
            temps,
        });
    }
    chips
}

/// Collect one telemetry sample from the running system.
pub async fn collect() -> ToHomepod {
    let chips = read_hwmon(Path::new("/sys/class/hwmon"));
    let cpu = pick_cpu_temp(&chips);
    let smi = match crate::proc::run(&nvidia_smi_argv(), Duration::from_secs(3), &[]).await {
        Ok(o) if o.code == 0 => Some(String::from_utf8_lossy(&o.stdout).into_owned()),
        _ => None,
    };
    let gpu = smi
        .as_deref()
        .and_then(parse_nvidia_smi)
        .or_else(|| pick_gpu_temp_hwmon(&chips));
    let (vram_used_mb, vram_total_mb) = smi
        .as_deref()
        .and_then(parse_nvidia_vram)
        .or_else(|| read_amd_vram(Path::new("/sys/class/drm")))
        .unwrap_or((0, 0));
    let (used, total) = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|t| parse_meminfo(&t))
        .unwrap_or((0, 0));
    let load = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|t| parse_loadavg(&t))
        .unwrap_or([0.0; 3]);
    ToHomepod::Telemetry {
        cpu_temp_c: cpu,
        gpu_temp_c: gpu,
        ram_used_mb: used,
        ram_total_mb: total,
        load,
        vram_used_mb,
        vram_total_mb,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chip(name: &str, t: &[(&str, f32)]) -> HwmonChip {
        HwmonChip {
            name: name.into(),
            temps: t.iter().map(|(l, v)| (l.to_string(), *v)).collect(),
        }
    }

    #[test]
    fn cpu_temp_prefers_tctl_and_package() {
        let chips = vec![
            chip("nvme", &[("Composite", 40.0)]),
            chip("k10temp", &[("Tccd1", 50.0), ("Tctl", 61.5)]),
        ];
        assert_eq!(pick_cpu_temp(&chips), Some(61.5));
        let chips = vec![chip(
            "coretemp",
            &[("Core 0", 50.0), ("Package id 0", 55.0)],
        )];
        assert_eq!(pick_cpu_temp(&chips), Some(55.0));
        let chips = vec![chip("coretemp", &[("Core 0", 48.0)])];
        assert_eq!(pick_cpu_temp(&chips), Some(48.0));
        assert_eq!(pick_cpu_temp(&[chip("nvme", &[("x", 1.0)])]), None);
    }

    #[test]
    fn gpu_temp_from_amdgpu() {
        let chips = vec![chip("amdgpu", &[("junction", 80.0), ("edge", 70.0)])];
        assert_eq!(pick_gpu_temp_hwmon(&chips), Some(70.0));
        assert_eq!(
            pick_gpu_temp_hwmon(&[chip("k10temp", &[("Tctl", 1.0)])]),
            None
        );
    }

    #[test]
    fn nvidia_and_millidegrees() {
        assert_eq!(parse_nvidia_smi("54\n"), Some(54.0));
        assert_eq!(parse_nvidia_smi("54, 4096, 16384\n"), Some(54.0));
        assert_eq!(parse_nvidia_vram("54, 4096, 16384\n"), Some((4096, 16384)));
        assert_eq!(parse_nvidia_vram("54\n"), None);
        assert_eq!(parse_nvidia_vram("54, [N/A], [N/A]\n"), None);
        assert_eq!(read_amd_vram(Path::new("/nonexistent-drm")), None);
        assert_eq!(parse_nvidia_smi("N/A\n"), None);
        assert_eq!(parse_nvidia_smi(""), None);
        assert_eq!(parse_millidegrees("45500\n"), Some(45.5));
        assert_eq!(parse_millidegrees("x"), None);
        assert_eq!(nvidia_smi_argv()[0], "nvidia-smi");
    }

    #[test]
    fn meminfo_and_loadavg() {
        let m = "MemTotal:       32768000 kB\nMemFree:         1000000 kB\nMemAvailable:   24576000 kB\nBuffers: 5 kB\n";
        assert_eq!(parse_meminfo(m), Some((8000, 32000)));
        assert_eq!(parse_meminfo("MemTotal: 5 kB\n"), None);
        assert_eq!(
            parse_loadavg("0.52 0.40 0.31 1/800 12345\n"),
            Some([0.52, 0.40, 0.31])
        );
        assert_eq!(parse_loadavg(""), None);
    }

    #[test]
    fn hwmon_reader_on_a_fake_tree() {
        let root = std::env::temp_dir().join(format!("dexa-hwmon-test-{}", std::process::id()));
        let d = root.join("hwmon3");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("name"), "k10temp\n").unwrap();
        std::fs::write(d.join("temp1_input"), "62000\n").unwrap();
        std::fs::write(d.join("temp1_label"), "Tctl\n").unwrap();
        let chips = read_hwmon(&root);
        assert_eq!(chips, vec![chip("k10temp", &[("Tctl", 62.0)])]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
