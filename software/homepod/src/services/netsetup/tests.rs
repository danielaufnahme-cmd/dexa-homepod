//! Tests of `netsetup`.

use super::*;

#[test]
fn qr_payload_escapes_special_characters() {
    assert_eq!(
        wifi_qr_payload("HomePod-Setup", "abc23456"),
        "WIFI:T:WPA;S:HomePod-Setup;P:abc23456;;"
    );
    assert_eq!(
        wifi_qr_payload("a;b", r"p:w\d"),
        r"WIFI:T:WPA;S:a\;b;P:p\:w\\d;;"
    );
}

#[test]
fn nmcli_list_is_parsed_deduplicated_and_sorted() {
    let text =
        "Cafe\\:Bar:54:WPA2\nHotel Guest:80:\nHotel Guest:91:--\n:40:WPA2\nHomePod-Setup:99:WPA2\n";
    let nets = parse_nmcli_wifi(text);
    assert_eq!(nets.len(), 2);
    assert_eq!(
        nets[0],
        WifiNetwork {
            ssid: "Hotel Guest".into(),
            signal: 91,
            secured: false
        }
    );
    assert_eq!(
        nets[1],
        WifiNetwork {
            ssid: "Cafe:Bar".into(),
            signal: 54,
            secured: true
        }
    );
}

#[test]
fn route_json_is_parsed_and_the_lowest_metric_wins() {
    let text = r#"[{"dst":"default","gateway":"192.168.1.1","dev":"wlan0","protocol":"dhcp","metric":600},
        {"dst":"default","gateway":"192.168.1.1","dev":"eth0","metric":100},
        {"dst":"192.168.1.0/24","dev":"eth0","scope":"link"},{"gateway":"x"}]"#;
    let routes = parse_ip_route_json(text);
    assert_eq!(routes.len(), 3, "the entry without dst and dev is skipped");
    let d = default_route(&routes).unwrap();
    assert_eq!(
        (d.dev.as_str(), d.gateway.as_deref(), d.metric),
        ("eth0", Some("192.168.1.1"), 100)
    );
    assert!(parse_ip_route_json("not json").is_empty());
    assert!(parse_ip_route_json("{}").is_empty());
    assert!(default_route(&parse_ip_route_json("[]")).is_none());
    assert!(default_route(&parse_ip_route_json(
        r#"[{"dst":"10.0.0.0/8","dev":"eth0"}]"#
    ))
    .is_none());
}

#[test]
fn failover_says_which_link_carries_traffic() {
    let routes = parse_ip_route_json(
        r#"[{"dst":"default","gateway":"10.0.0.1","dev":"wlan0","metric":600}]"#,
    );
    let f = failover_state(&routes, false, true);
    assert_eq!(
        (f.active.as_str(), f.dev.as_str(), f.on_backup),
        ("wifi", "wlan0", true)
    );
    assert!(
        !failover_state(&routes, true, true).on_backup
            || failover_state(&routes, true, true).active == "wifi"
    );
    let cable = parse_ip_route_json(
        r#"[{"dst":"default","gateway":"10.0.0.1","dev":"enp3s0","metric":100}]"#,
    );
    let f = failover_state(&cable, true, true);
    assert_eq!((f.active.as_str(), f.on_backup), ("ethernet", false));
    let none = failover_state(&[], false, false);
    assert_eq!((none.active.as_str(), none.dev.as_str()), ("none", ""));
    for (dev, kind) in [
        ("eth0", "ethernet"),
        ("wlan0", "wifi"),
        ("usb0", "usb"),
        ("tailscale0", "vpn"),
        ("docker0", "other"),
    ] {
        assert_eq!(link_kind(dev), kind);
    }
}

#[test]
fn hotspot_status_text_is_parsed() {
    let text = "Hotspot: ON (wlan0)\nClients on wlan0:\n  AA:BB:CC:00:11:22\n  192.168.4.12  aa:bb:cc:00:11:22  pixel-7\n  192.168.4.30  de:ad:be:ef:00:01  -\nAd-block: on (84213 entries)\nTailscale exit node: advertised\n";
    let st = parse_hotspot_status(text);
    assert!(st.on);
    assert_eq!(
        st.clients,
        vec![
            Client {
                mac: "aa:bb:cc:00:11:22".into(),
                ip: Some("192.168.4.12".into()),
                name: "pixel-7".into()
            },
            Client {
                mac: "de:ad:be:ef:00:01".into(),
                ip: Some("192.168.4.30".into()),
                name: String::new()
            }
        ]
    );
    assert_eq!(
        (st.adblock, st.adblock_entries, st.exit_node),
        (Some(true), Some(84213), Some(true))
    );
    let off = parse_hotspot_status(
        "Hotspot: off\nClients on wlan0:\nAd-block: off\nTailscale exit node: not advertised\n",
    );
    assert!(!off.on && off.clients.is_empty());
    assert_eq!((off.adblock, off.exit_node), (Some(false), Some(false)));
    assert_eq!(parse_hotspot_status(""), HotspotStatus::default());
    // A hostile host name is cleaned, and a bare MAC line followed by a full line merges.
    let evil = parse_hotspot_status("Hotspot: ON (wlan0)\nClients on wlan0:\n  192.168.4.9  aa:aa:aa:aa:aa:aa  <b>x;rm -rf</b>\n");
    assert_eq!(evil.clients[0].name, "bxrm");
    assert_eq!(clean_host_name(&"a".repeat(80)).len(), 32);
}

#[test]
fn wifi_qr_payload_handles_every_special_character() {
    assert_eq!(
        wifi_qr_payload("My \"Wi;Fi\"", "a,b:c;d\\e"),
        r#"WIFI:T:WPA;S:My \"Wi\;Fi\";P:a\,b\:c\;d\\e;;"#
    );
    assert_eq!(
        wifi_qr_payload("Dexa-HomePod", "abcd2345"),
        "WIFI:T:WPA;S:Dexa-HomePod;P:abcd2345;;"
    );
}

#[test]
fn git_sync_triggers_once_when_usb_comes_up() {
    let up = UsbLink {
        present: true,
        up: true,
        peer: true,
    };
    assert!(usb_just_came_up(false, &up));
    assert!(!usb_just_came_up(true, &up), "not again while it stays up");
    assert!(
        !usb_just_came_up(
            false,
            &UsbLink {
                present: true,
                up: true,
                peer: false
            }
        ),
        "cable but no PC yet"
    );
    assert!(!usb_just_came_up(false, &UsbLink::default()));
}

#[tokio::test]
async fn fake_hotspot_writes_a_qr_code_and_connecting_closes_it() {
    let dir = std::env::temp_dir().join(format!("homepod-netsetup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut svc = NetSetup::new_in(Bus::new(), dir.clone());
    svc.fake = true;
    svc.start_hotspot().await.unwrap();
    let info = svc.snapshot();
    assert!(info.active);
    assert_eq!(info.password.len(), 8);
    let png = std::fs::read(&info.qr_path).unwrap();
    let img = image::load_from_memory(&png).unwrap();
    assert!(img.width() >= 200 && img.width() == img.height());
    assert_eq!(hotspot_password(&dir), info.password, "password is stable");
    assert_eq!(svc.networks().len(), 2);

    assert!(svc.connect("", "").await.is_err());
    assert!(svc.connect("Room 214", "short").await.is_err());
    assert!(svc.is_active());
    svc.connect("Room 214", "longenough").await.unwrap();
    assert!(!svc.is_active());
    let _ = std::fs::remove_dir_all(&dir);
}
