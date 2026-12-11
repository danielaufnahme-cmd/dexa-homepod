//! Demo tunnels list and quick-connect output.

use super::*;

pub fn tunnels() -> Vec<TunnelView> {
    let spec =
        |id: u64, name: &str, host: &str, user: &str, kind: &str, bind: &str, target: &str| {
            TunnelSpec {
                id,
                name: name.into(),
                host: host.into(),
                user: user.into(),
                port: 22,
                forwards: vec![ForwardSpec {
                    kind: kind.into(),
                    bind: bind.into(),
                    target: target.into(),
                }],
                key_path: String::new(),
                expose: false,
                commands: Vec::new(),
            }
        };
    vec![
        TunnelView {
            spec: spec(
                1,
                "Home database",
                "nas.lan",
                "daniel",
                "local",
                "5433",
                "db.internal:5432",
            ),
            running: true,
            pid: Some(2211),
            last_error: String::new(),
        },
        TunnelView {
            spec: spec(
                2,
                "Dev web server",
                "dev.example.org",
                "deploy",
                "local",
                "8080",
                "localhost:3000",
            ),
            running: false,
            pid: None,
            last_error: "Connection refused (port 22)".into(),
        },
        TunnelView {
            spec: spec(
                3,
                "SOCKS via office",
                "gateway.example.org",
                "",
                "dynamic",
                "1080",
                "",
            ),
            running: false,
            pid: None,
            last_error: String::new(),
        },
        TunnelView {
            spec: TunnelSpec {
                id: 4,
                name: "Raspberry Pi 5".into(),
                host: "pi5.lan".into(),
                user: "daniel".into(),
                port: 22,
                forwards: Vec::new(),
                key_path: String::new(),
                expose: false,
                commands: vec![
                    SavedCommand {
                        id: 1,
                        name: "CPU temperature".into(),
                        command: "vcgencmd measure_temp".into(),
                    },
                    SavedCommand {
                        id: 2,
                        name: "Dexa service".into(),
                        command: "systemctl --user status homepod --no-pager".into(),
                    },
                ],
            },
            running: false,
            pid: None,
            last_error: String::new(),
        },
    ]
}

/// Canned output of a quick command in the simulator and the screenshots: (output, exit code).
pub fn quick_output(cmd: &str) -> (String, i32) {
    let text = match cmd {
        "b:uptime" => " 14:32:07 up 23 days,  4:11,  1 user,  load average: 0.08, 0.12, 0.09",
        "b:disk" => "Filesystem      Size  Used Avail Use% Mounted on\n/dev/nvme0n1p2  234G   61G  162G  28% /\ntmpfs           4.0G  1.2M  4.0G   1% /dev/shm\n/dev/nvme0n1p1  510M   76M  435M  15% /boot/firmware\n/dev/sda1       1.8T  1.1T  690G  62% /mnt/media",
        "b:memory" => "               total        used        free      shared  buff/cache   available\nMem:           7.9Gi       2.1Gi       3.4Gi        58Mi       2.6Gi       5.8Gi\nSwap:          2.0Gi          0B       2.0Gi",
        "b:docker" => "NAMES          STATUS                  IMAGE\nnavidrome      Up 6 days               deluan/navidrome:latest\nnextcloud      Up 6 days (healthy)     nextcloud:30-apache\npostgres       Up 6 days               postgres:16-alpine\ncaddy          Up 2 hours              caddy:2",
        "b:failed" => "  UNIT              LOAD   ACTIVE SUB    DESCRIPTION\n● backup-nas.service loaded failed failed Nightly NAS backup\n\n1 loaded units listed.",
        "b:logs" => "Dec 10 14:20:01 pi5 CRON[4410]: (root) CMD (run-parts /etc/cron.hourly)\nDec 10 14:25:13 pi5 systemd[1]: Started backup-nas.service - Nightly NAS backup.\nDec 10 14:25:19 pi5 rsync[4502]: rsync: connection unexpectedly closed\nDec 10 14:25:19 pi5 systemd[1]: backup-nas.service: Failed with result 'exit-code'.\nDec 10 14:30:00 pi5 systemd[1]: Starting sysstat-collect.service...",
        "u:1" => "temp=48.3'C",
        "u:2" => "● homepod.service - Dexa HomePod\n     Loaded: loaded (/home/daniel/.config/systemd/user/homepod.service; enabled)\n     Active: active (running) since Mon 2026-12-07 09:12:44 CET; 3 days ago\n   Main PID: 812 (homepod)\n     Memory: 212.4M",
        _ => "done",
    };
    let code = if cmd == "b:failed" { 1 } else { 0 };
    (text.to_owned(), code)
}
