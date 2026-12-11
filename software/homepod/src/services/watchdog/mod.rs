//! Server watchdog: checks a list of servers every `interval_secs` and tells the owner when one goes
//! down and when it is back (with how long it was down).
//!
//! ```toml
//! [watchdog]
//! interval_secs = 60
//! failures_to_down = 2          # consecutive failed checks before "down"
//! [[watchdog.servers]]
//! name = "Calendar"
//! kind = "http"                 # http | tcp | tls | ping
//! target = "https://cloud.example.com"
//! ```
//!
//! * `http`  GET, up when the status is below 500
//! * `tcp`   connect to `host:port`
//! * `tls`   TLS handshake (certificate checked against the web roots) and days until it expires; warns below 14 days
//! * `ping`  one ICMP echo through the `ping` binary (argv only). Target `gateway` = the default gateway, auto-detected
//!
//! Down and recovery go to ntfy, Matrix, the notification feed and a toast. The servers can be edited in the
//! web panel (`GET/POST /api/watchdog`); edits are kept in `<data_dir>/state/watchdog.json`.

mod cert;
mod checks;
mod service;
mod tracker;
mod validate;

use serde::{Deserialize, Serialize};

/// A certificate is reported when it expires within this many days.
pub const CERT_WARN_DAYS: i64 = 14;
const MIN_INTERVAL_S: u64 = 10;
const MAX_SERVERS: usize = 30;

/// One watched server.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct ServerCfg {
    pub name: String,
    /// "http" | "tcp" | "tls" | "ping"
    pub kind: String,
    pub target: String,
    pub enabled: bool,
}

impl Default for ServerCfg {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: "http".into(),
            target: String::new(),
            enabled: true,
        }
    }
}

/// `[watchdog]` config: interval, failures before "down" and the servers.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct WatchdogConfig {
    pub enabled: bool,
    pub interval_secs: u64,
    pub failures_to_down: u32,
    pub timeout_secs: u64,
    pub servers: Vec<ServerCfg>,
}

impl Default for WatchdogConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_secs: 60,
            failures_to_down: 2,
            timeout_secs: 8,
            servers: default_servers(),
        }
    }
}

fn server(name: &str, kind: &str, target: &str, enabled: bool) -> ServerCfg {
    ServerCfg {
        name: name.into(),
        kind: kind.into(),
        target: target.into(),
        enabled,
    }
}

/// Used when `[[watchdog.servers]]` is not in the config: only two generic checks, no personal server. Add your own
/// servers in the config or in the web panel.
pub fn default_servers() -> Vec<ServerCfg> {
    vec![
        server("Internet", "ping", "1.1.1.1", true),
        server("Gateway", "ping", "gateway", true),
    ]
}

pub use cert::cert_not_after;
pub use checks::{run_check, CheckResult};
pub use service::{instance, spawn};
pub use tracker::{cert_warning, days_until, fmt_downtime, Tracker, Transition};
pub use validate::validate_server;

#[cfg(test)]
mod tests;
