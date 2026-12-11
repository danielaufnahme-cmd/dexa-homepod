//! Tests of `access`.

use super::*;

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

#[test]
fn address_table() {
    let allowed = [
        "127.0.0.1",
        "127.255.255.255",
        "::1",
        "100.64.0.0",
        "100.64.0.1",
        "100.100.1.2",
        "100.127.255.255",
        "::ffff:100.64.0.1",
        "::ffff:127.0.0.1",
        "fd7a:115c:a1e0::1",
        "fd7a:115c:a1e0:ffff:ffff:ffff:ffff:ffff",
    ];
    let denied = [
        "100.63.255.255",
        "100.128.0.0",
        "192.168.1.10",
        "10.0.0.1",
        "8.8.8.8",
        "0.0.0.0",
        "::",
        "::2",
        "fd7a:115c:a1e1::1",
        "fd7a:115c:a1df::1",
        "fe80::1",
        "::ffff:192.168.1.10",
        "::ffff:100.63.255.255",
        "::ffff:100.128.0.0",
        "2001:db8::1",
        // IPv4-compatible (not mapped) is not the IPv4 address
        "::100.64.0.1",
    ];
    for a in allowed {
        assert!(address_allowed(ip(a), &[]), "{a} should be allowed");
    }
    for a in denied {
        assert!(!address_allowed(ip(a), &[]), "{a} should be denied");
    }
}

#[test]
fn extra_networks_are_added() {
    let extra = [
        parse_cidr("192.168.1.0/24").unwrap(),
        parse_cidr("fd00:1::/64").unwrap(),
    ];
    assert!(address_allowed(ip("192.168.1.77"), &extra));
    assert!(address_allowed(ip("::ffff:192.168.1.77"), &extra));
    assert!(!address_allowed(ip("192.168.2.1"), &extra));
    assert!(address_allowed(ip("fd00:1::5"), &extra));
    assert!(!address_allowed(ip("fd00:2::5"), &extra));
    assert!(address_allowed(ip("100.64.0.9"), &extra));
}

#[test]
fn cidr_parsing() {
    assert_eq!(
        parse_cidr("192.168.1.77/24").unwrap(),
        parse_cidr("192.168.1.0/24").unwrap()
    );
    assert!(parse_cidr("10.1.2.3").unwrap().contains(ip("10.1.2.3")));
    assert!(!parse_cidr("10.1.2.3").unwrap().contains(ip("10.1.2.4")));
    for bad in [
        "",
        "banana",
        "192.168.1.0/33",
        "192.168.1.0/x",
        "192.168.1.0/",
        "fd00::/129",
        "0.0.0.0/0",
        "::/0",
        "::ffff:10.0.0.0/104",
        "300.1.1.1/8",
        "10.0.0.0/-1",
    ] {
        assert!(parse_cidr(bad).is_err(), "{bad:?} should be refused");
    }
    assert!(parse_cidr("0.0.0.0/0")
        .unwrap_err()
        .contains("every address"));
}

#[test]
fn setup_pages_are_exactly_the_portal() {
    for (m, p) in [
        ("GET", "/"),
        ("GET", "/setup"),
        ("GET", "/api/wifi/scan"),
        ("POST", "/api/wifi/connect"),
        ("GET", "/generate_204"),
        ("GET", "/hotspot-detect.html"),
    ] {
        assert!(setup_request(m, p), "{m} {p}");
    }
    for (m, p) in [
        ("GET", "/api/settings"),
        ("GET", "/api/status"),
        ("POST", "/api/settings"),
        ("GET", "/api/faces/photo"),
        ("GET", "/api/camera/snapshot"),
        ("POST", "/api/wifi/scan"),
        ("GET", "/api/wifi/connect"),
        ("DELETE", "/api/faces"),
        ("POST", "/"),
        ("GET", "/fonts/PublicSans.ttf"),
        ("POST", "/setup"),
    ] {
        assert!(!setup_request(m, p), "{m} {p}");
    }
}

#[test]
fn refusals_are_logged_once_a_minute_per_address() {
    let a = for_test(&[]);
    let t0 = Instant::now();
    assert!(a.should_log(ip("8.8.8.8"), t0));
    assert!(!a.should_log(ip("8.8.8.8"), t0 + Duration::from_secs(5)));
    assert!(
        !a.should_log(ip("::ffff:8.8.8.8"), t0 + Duration::from_secs(59)),
        "mapped form is the same address"
    );
    assert!(
        a.should_log(ip("8.8.4.4"), t0 + Duration::from_secs(5)),
        "another address logs on its own"
    );
    assert!(a.should_log(ip("8.8.8.8"), t0 + Duration::from_secs(61)));
}

#[test]
fn the_log_table_stays_bounded() {
    let a = for_test(&[]);
    let t0 = Instant::now();
    for i in 0..LOG_TABLE_MAX as u32 {
        assert!(a.should_log(IpAddr::V4(Ipv4Addr::from(0x0800_0000 + i)), t0));
    }
    assert!(
        !a.should_log(ip("9.9.9.9"), t0),
        "table full of fresh entries: quiet"
    );
    assert!(
        a.should_log(ip("9.9.9.9"), t0 + Duration::from_secs(61)),
        "old entries are dropped"
    );
    assert!(a.logged.lock().unwrap().len() <= LOG_TABLE_MAX);
}
