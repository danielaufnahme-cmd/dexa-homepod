//! Demo hotspot, mixer, library, offline AI and alarms panels.

use super::*;

pub fn hotspot(on: bool) -> HotspotView {
    HotspotView {
        available: true,
        on,
        ssid: if on {
            "HomePod-Hotspot".into()
        } else {
            String::new()
        },
        clients: if on { 3 } else { 0 },
        client_list: if on {
            vec![
                HotspotClient {
                    ip: "192.168.4.12".into(),
                    mac: "aa:bb:cc:00:11:22".into(),
                    name: "pixel-7".into(),
                },
                HotspotClient {
                    ip: "192.168.4.20".into(),
                    mac: "de:ad:be:ef:00:01".into(),
                    name: String::new(),
                },
                HotspotClient {
                    ip: "192.168.4.31".into(),
                    mac: "00:11:22:33:44:55".into(),
                    name: "laptop".into(),
                },
            ]
        } else {
            Vec::new()
        },
        adblock: if on { Some(true) } else { None },
        exit_node: if on { Some(false) } else { None },
        error: String::new(),
    }
}

pub fn mixer(pc: bool) -> MixerView {
    MixerView {
        streams: vec![
            MixerStream {
                id: 41,
                name: "Music (HomePod)".into(),
                volume_pct: 64,
                muted: false,
            },
            MixerStream {
                id: 52,
                name: "Firefox".into(),
                volume_pct: 35,
                muted: false,
            },
            MixerStream {
                id: 58,
                name: "Voice assistant".into(),
                volume_pct: 80,
                muted: true,
            },
        ],
        pipewire_available: true,
        monitor_brightness: Some(60),
        monitor_available: true,
        night_light_available: true,
        night_light_on: true,
        night_light_temp: 4500,
        pc_connected: pc,
        pc_outputs: if pc {
            vec![
                MixerOutput {
                    name: "DELL U2723QE".into(),
                    percent: 55,
                },
                MixerOutput {
                    name: "LG 27GL850".into(),
                    percent: 80,
                },
            ]
        } else {
            Vec::new()
        },
        pc_night_light_on: false,
        pc_night_light_temp: 5200,
    }
}

pub fn library() -> LibraryInfo {
    LibraryInfo {
        tracks: 128,
        pinned: 12,
        bytes: 3_435_973_836,
        budget_bytes: 8_589_934_592,
        free_bytes: 90_000_000_000,
        queued: 4,
        downloading: "Midnight City".into(),
        failed: 2,
        progress: 0.55,
        server: "idle".into(),
        server_kind: "navidrome".into(),
        last_sync: "09:12".into(),
        dir: String::new(),
    }
}

pub fn offline_ai(mode: &str, downloaded: bool, downloading: bool, llama: bool) -> OfflineAiInfo {
    OfflineAiInfo {
        mode: mode.into(),
        model: if mode == "3b" {
            "gemma-3b-q4".into()
        } else {
            "gemma-2b-q4".into()
        },
        downloaded,
        size_bytes: if mode == "3b" {
            2_100_000_000
        } else {
            1_600_000_000
        },
        size_exact: downloaded,
        size_text: if mode == "3b" {
            "about 2.1 GB".into()
        } else {
            "about 1.6 GB".into()
        },
        downloading,
        progress: if downloading { 0.37 } else { 0.0 },
        error: String::new(),
        loaded: downloaded && llama,
        ram_mb: if downloaded && llama { 2300 } else { 0 },
        free_bytes: 40_000_000_000,
        llama_server_found: llama,
    }
}

/// The state every Tools screen starts from.
/// Two saved alarms: a daily one that is on and a one-shot one that already rang (off).
pub fn demo_alarms() -> Vec<AlarmView> {
    vec![
        AlarmView {
            id: 11,
            hour: 6,
            minute: 45,
            label: "Work".into(),
            repeat_daily: true,
            enabled: true,
        },
        AlarmView {
            id: 12,
            hour: 9,
            minute: 30,
            label: String::new(),
            repeat_daily: false,
            enabled: false,
        },
    ]
}
