//! Tests of `health`.

use super::problems::MESSAGE_MAX;
use super::*;
use std::time::Duration;

#[test]
fn parses_pi_proc_and_sys_metrics() {
    assert!((parse_thermal_temp_c("48234\n").unwrap() - 48.234).abs() < 0.01);

    let status = "Name:\thomepod\nVmSize:\t180000 kB\nVmRSS:\t42500 kB\n";
    assert!((parse_proc_rss_mb(status).unwrap() - 41.5039).abs() < 0.01);

    let wireless = "\
Inter-| sta-|   Quality        |   Discarded packets               | Missed | WE
 face | tus | link level noise |  nwid  crypt   frag  retry   misc | beacon | 22
 wlan0: 0000   56.  -54.  -256        0      0      0      0      0        0
";
    let (iface, pct, dbm) = parse_proc_net_wireless(wireless).unwrap();
    assert_eq!(iface, "wlan0");
    assert_eq!(pct, 80);
    assert_eq!(dbm, -54);

    let df_out = "\
Filesystem     1K-blocks      Used Available Use% Mounted on
/dev/mmcblk0p2  29812340   4123456  24150000  15% /
";
    let (free, total) = parse_df_k_mb(df_out).unwrap();
    assert_eq!(free, 24150000 / 1024);
    assert_eq!(total, 29812340 / 1024);
}

// ---------------------------------------------------------------- problem log

#[test]
fn sanitize_hides_secrets_addresses_and_tokens() {
    assert!(sanitize("login failed, password = hunter2hunter2").contains("hidden"));
    assert!(sanitize("key sk-ant-abcdef123456").contains("hidden"));
    let s = sanitize("Mail from bob@example.com failed: https://x.org/cb?code=abc123 token 0123456789abcdef0123456789abcdef0123");
    assert!(
        !s.contains("bob@") && !s.contains("code=abc123") && !s.contains("0123456789abcdef"),
        "{s}"
    );
    assert!(
        s.contains("<address>") && s.contains("https://x.org/cb"),
        "{s}"
    );
    assert!(sanitize(&"x ".repeat(300)).chars().count() <= MESSAGE_MAX + 3);
    assert!(!sanitize("a\nb\r\nc").contains('\n'));
}

#[test]
fn ring_is_bounded_counts_repeats_and_the_file_rotates() {
    let dir = std::env::temp_dir().join(format!("homepod-health-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let log = ProblemLog::new(Some(&dir), 2000);
    for i in 0..300 {
        log.report_at(
            1_000 + i * 100,
            "service",
            "watchdog",
            &format!("problem number {i} with some words to fill the file"),
        );
    }
    assert_eq!(log.recent(1000).len(), RING_MAX);
    assert!(log.recent(1)[0].message.contains("299"), "newest first");
    // Same text within a minute: one entry, counted.
    log.report_at(100_000, "network", "x", "down");
    log.report_at(100_010, "network", "x", "down");
    assert_eq!((log.recent(1)[0].count, log.recent(2).len()), (2, 2));
    // Two files of at most file_max (+ one line) each.
    let size = |n: &str| std::fs::metadata(dir.join(n)).map(|m| m.len()).unwrap_or(0);
    assert!(
        size("health.log") <= 2000 + 300 && size("health.log.1") <= 2000 + 300,
        "{} {}",
        size("health.log"),
        size("health.log.1")
    );
    assert!(size("health.log.1") > 0);
    // A new log reads the old entries back.
    let again = ProblemLog::new(Some(&dir), 2000);
    assert!(!again.recent(5).is_empty());
    // No secret reached the file.
    log.report_at(
        200_000,
        "backup",
        "backup",
        "push failed token = abcdefgh12345678",
    );
    let text = std::fs::read_to_string(dir.join("health.log")).unwrap();
    assert!(!text.contains("abcdefgh12345678"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn view_counts_problems_but_not_restarts() {
    let p = |kind: &str| Problem {
        at: 1_000_000,
        kind: kind.into(),
        source: "s".into(),
        message: "m".into(),
        count: 1,
    };
    let v = build_view(
        &[p("restart"), p("service")],
        &HealthNumbers::default(),
        1_000_000,
    );
    assert_eq!(v.summary, "1 problem recorded");
    assert_eq!(v.problems.len(), 2);
    assert_eq!(v.numbers.len(), 4);
    assert!(v.numbers.iter().all(|(_, d)| d == "not available"));
    assert_eq!(
        parse_meminfo_mb("MemTotal: 8192000 kB\nMemAvailable: 4096000 kB\n"),
        Some((4000, 8000))
    );
}

// ---------------------------------------------------------------- works without internet

#[tokio::test]
async fn connectivity_check_with_a_closed_port_says_offline_fast() {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    drop(l); // closed port: connection refused
    let started = std::time::Instant::now();
    assert!(!check_online_at(&[addr], Duration::from_secs(2)).await);
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn offline_the_clock_timers_backup_selftest_and_health_still_work() {
    use crate::bus::{Bus, Event};
    use crate::services::{backup, selftest, ServiceState};
    let dir = std::env::temp_dir().join(format!("homepod-offline-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("state")).unwrap();
    std::fs::write(dir.join("state/alarms.json"), "[]").unwrap();
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let st = ServiceState::new_for_test(
        bus.clone(),
        std::sync::Arc::new(crate::config::Config::default()),
        dir.clone(),
    );
    bus.emit(Event::Offline(true));

    // Timers and alarms are local.
    assert!(st.timers.add_timer(60, "tea").is_ok());
    assert_eq!(st.timers.list_all().0.len(), 1);

    // The nightly backup in "local" mode needs no network: it makes a compressed copy and says so.
    st.backup
        .set_config(None, None, Some("local"), None)
        .unwrap();
    let conf = dir.join("conf");
    std::fs::create_dir_all(&conf).unwrap();
    let status = tokio::time::timeout(Duration::from_secs(20), st.backup.run_now(&conf))
        .await
        .expect("no hang")
        .unwrap();
    assert!(status.contains("archive"), "{status}");
    assert_eq!(
        backup::list_archives(&dir.join(backup::ARCHIVE_DIR)).len(),
        1
    );

    // The self-test never hangs and, without hardware, reports "not available" for every hardware part.
    let probes: std::sync::Arc<dyn selftest::Probes> =
        std::sync::Arc::new(selftest::RealProbes::with_hardware(st.clone(), false));
    let started = std::time::Instant::now();
    let results = selftest::run_auto(probes, Duration::from_secs(5)).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    for (id, status, detail) in &results {
        if id != "network" {
            assert_eq!(*status, selftest::Status::Unavailable, "{id}");
            assert_eq!(detail, "not available on this machine");
        }
    }

    // The Health page is built from local data.
    report("network", "connectivity", "No internet connection");
    assert!(!current_view(&dir, 10).problems.is_empty());

    // Going offline raised no error toast.
    let mut toasts = 0;
    while let Ok(e) = rx.try_recv() {
        if matches!(e, Event::Toast(_)) {
            toasts += 1;
        }
    }
    assert_eq!(toasts, 0, "no error toast");
    let _ = std::fs::remove_dir_all(&dir);
}
