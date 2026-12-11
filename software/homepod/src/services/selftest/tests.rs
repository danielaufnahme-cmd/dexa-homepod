//! Tests of `selftest`.

use super::live_input::take_seen;
use super::*;
use crate::bus::Button;
use crate::services::ServiceState;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Answers whatever the test sets; `slow` blocks longer than any timeout.
struct Fake {
    mode: &'static str,
}

impl Fake {
    fn r<T>(&self, ok: T) -> Probe<T> {
        match self.mode {
            "ok" => Ok(ok),
            "unavailable" => Err(ProbeError::Unavailable("x".into())),
            "slow" => {
                std::thread::sleep(Duration::from_millis(600));
                Ok(ok)
            }
            _ => Err(ProbeError::Failed("broken".into())),
        }
    }
}

impl Probes for Fake {
    fn mic_db(&self) -> Probe<Option<f32>> {
        self.r(Some(-40.0))
    }
    fn radar(&self) -> Probe<RadarReading> {
        self.r(RadarReading {
            data: true,
            present: true,
        })
    }
    fn camera_frame(&self) -> Probe<(u32, u32)> {
        self.r((640, 480))
    }
    fn battery(&self) -> Probe<Battery> {
        self.r(Battery {
            volts: 12.3,
            amps: -0.4,
            percent: 80.0,
        })
    }
    fn thermal(&self) -> Probe<Thermal> {
        self.r(Thermal {
            temp_c: Some(50.0),
            fan_rpm: Some(2000),
            fan_found: true,
        })
    }
    fn storage(&self) -> Probe<Storage> {
        self.r(Storage {
            nvme_mounted: true,
            free_mb: Some(100_000),
        })
    }
    fn network(&self) -> Probe<Vec<(String, bool)>> {
        self.r(vec![("Ethernet".into(), true)])
    }
}

#[tokio::test]
async fn each_check_can_be_ok_failed_unavailable_or_timeout() {
    for (mode, want) in [
        ("ok", Status::Ok),
        ("fail", Status::Failed),
        ("unavailable", Status::Unavailable),
    ] {
        let r = run_auto(Arc::new(Fake { mode }), Duration::from_secs(2)).await;
        assert_eq!(r.len(), 7);
        assert!(
            r.iter().all(|(_, s, d)| *s == want && !d.is_empty()),
            "{mode}: {r:?}"
        );
    }
    let r = run_auto(Arc::new(Fake { mode: "slow" }), Duration::from_millis(100)).await;
    assert!(
        r.iter()
            .all(|(_, s, d)| *s == Status::Timeout && d.contains("no answer")),
        "{r:?}"
    );
}

#[test]
fn readings_are_judged() {
    struct P(Thermal, Storage);
    impl Probes for P {
        fn mic_db(&self) -> Probe<Option<f32>> {
            Ok(None)
        }
        fn radar(&self) -> Probe<RadarReading> {
            Ok(RadarReading {
                data: false,
                present: false,
            })
        }
        fn camera_frame(&self) -> Probe<(u32, u32)> {
            Err(ProbeError::Failed("no picture".into()))
        }
        fn battery(&self) -> Probe<Battery> {
            Ok(Battery {
                volts: 0.0,
                amps: 0.0,
                percent: 0.0,
            })
        }
        fn thermal(&self) -> Probe<Thermal> {
            Ok(self.0.clone())
        }
        fn storage(&self) -> Probe<Storage> {
            Ok(self.1.clone())
        }
        fn network(&self) -> Probe<Vec<(String, bool)>> {
            Ok(vec![("Ethernet".into(), false), ("Wi-Fi".into(), false)])
        }
    }
    let p = P(
        Thermal {
            temp_c: Some(90.0),
            fan_rpm: None,
            fan_found: true,
        },
        Storage {
            nvme_mounted: false,
            free_mb: None,
        },
    );
    assert_eq!(check("mic", &p).0, Status::Failed);
    assert_eq!(check("radar", &p).0, Status::Failed);
    assert_eq!(check("camera", &p), (Status::Failed, "no picture".into()));
    assert_eq!(check("battery", &p).0, Status::Failed);
    assert!(check("thermal", &p).1.contains("too hot"));
    assert!(check("storage", &p).1.contains("not mounted"));
    let net = check("network", &p);
    assert_eq!(net.0, Status::Failed);
    assert!(net.1.contains("keeps working"));
    let low = P(
        Thermal {
            temp_c: Some(50.0),
            fan_rpm: None,
            fan_found: false,
        },
        Storage {
            nvme_mounted: true,
            free_mb: Some(100),
        },
    );
    assert!(check("thermal", &low).1.contains("fan was not found"));
    assert!(check("storage", &low).1.contains("only 100 MB"));
}

#[test]
fn operated_parts_are_ticked_off_and_time_out() {
    let mut items = blank_items();
    for i in items.iter_mut().filter(|i| i.kind == "operate") {
        i.status = Status::Waiting;
    }
    assert!(mark_operated(&mut items, &["btn_mute", "knob_turn", "mic"]));
    fn st(items: &[Item], id: &str) -> Status {
        items.iter().find(|i| i.id == id).unwrap().status
    }
    assert_eq!(
        (
            st(&items, "btn_mute"),
            st(&items, "knob_turn"),
            st(&items, "btn_mode"),
            st(&items, "mic")
        ),
        (Status::Ok, Status::Ok, Status::Waiting, Status::NotTested)
    );
    assert!(!mark_operated(&mut items, &["btn_mute"]), "already ticked");
    assert!(!expire_waiting(
        &mut items,
        Duration::from_secs(10),
        OPERATE_TIMEOUT
    ));
    assert!(expire_waiting(&mut items, OPERATE_TIMEOUT, OPERATE_TIMEOUT));
    assert_eq!(
        (st(&items, "btn_mode"), st(&items, "btn_mute")),
        (Status::Timeout, Status::Ok)
    );
    assert_eq!(touch_result(5).0, Status::Ok);
    assert_eq!(touch_result(1).0, Status::NotTested);
    assert!(summary(&items).contains("failed"));
}

#[test]
fn capture_swallows_input_only_while_the_screen_is_open() {
    // One test owns the global capture state.
    set_capturing(false);
    assert!(!capture_button(Button::Power) && !capture_knob_press() && !capture_power(true));
    set_capturing(true);
    assert!(
        capture_button(Button::Mode)
            && capture_knob_turn(1)
            && capture_knob_press()
            && capture_power(true)
    );
    let mut seen = take_seen();
    seen.sort();
    assert_eq!(
        seen,
        vec!["btn_mode", "btn_power", "knob_press", "knob_turn"]
    );
    set_capturing(false);
    assert!(take_seen().is_empty());
}

#[test]
fn network_and_mount_parsers() {
    let root = std::env::temp_dir().join(format!("homepod-net-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (n, s) in [
        ("eth0", "down"),
        ("wlan0", "up"),
        ("tailscale0", "unknown"),
        ("lo", "unknown"),
    ] {
        std::fs::create_dir_all(root.join(n)).unwrap();
        std::fs::write(root.join(n).join("operstate"), format!("{s}\n")).unwrap();
    }
    assert_eq!(
        net_states(&root),
        vec![
            ("Ethernet".into(), false),
            ("Wi-Fi".into(), true),
            ("Tailscale".into(), true)
        ]
    );
    assert!(nvme_mounted("/dev/nvme0n1p2 / ext4 rw 0 0\n"));
    assert!(!nvme_mounted("/dev/mmcblk0p2 / ext4 rw 0 0\n"));
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn without_hardware_every_hardware_item_is_not_available_and_nothing_hangs() {
    use crate::bus::Bus;
    let dir = std::env::temp_dir().join(format!("homepod-selftest-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let st = ServiceState::new_for_test(
        Bus::new(),
        Arc::new(crate::config::Config::default()),
        dir.clone(),
    );
    let probes = Arc::new(RealProbes::with_hardware(st.clone(), false));
    let t = SelfTest::new(st, probes, false);
    let started = Instant::now();
    t.open().await;
    assert!(started.elapsed() < Duration::from_secs(5));
    let v = t.view();
    assert!(!v.running);
    for i in &v.items {
        if i.id != "network" {
            assert_eq!(
                (i.status, i.detail.as_str()),
                (Status::Unavailable, "not available on this machine"),
                "{}",
                i.id
            );
        }
    }
    assert!(!capturing());
    t.action("touch"); // no hardware: does nothing, does not open an overlay
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn demo_view_covers_every_state() {
    let v = demo_view();
    for s in [
        Status::Ok,
        Status::Failed,
        Status::Waiting,
        Status::NotTested,
        Status::Timeout,
    ] {
        assert!(v.items.iter().any(|i| i.status == s), "{s:?}");
    }
    assert_eq!(v.items.len(), ITEMS.len());
}
