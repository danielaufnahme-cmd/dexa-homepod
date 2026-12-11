//! SSH servers and their port forwards (the SSH tile of Tools / Info).
//!
//! Saved entries live in `<data_dir>/state/tunnels.json`. Tapping a server opens the terminal running `ssh` to it
//! (`session_argv`, used by `Command::SshConnect`); an entry with port forwards can also run them as `ssh -N …` in the
//! background. Both argument lists are built here and never go through a shell. No passwords: key files or the agent
//! only (`BatchMode=yes`, public-key authentication only). Every field is validated first: values may not start with
//! `-`, contain whitespace or control characters, the host comes after `--`, and a forward may only listen on a
//! non-loopback address when the entry has `expose: true`.
//!
//! `Command::TunnelSave(spec)` / `TunnelStart{id}` / `TunnelStop{id}` / `TunnelDelete{id}` / `TunnelsRefresh`,
//! `Event::Tunnels(Vec<TunnelView>)`.
//!
//! Quick commands (see [`quick`]): `Command::SshQuickRun{id, cmd}` runs one command on a server
//! (`Event::SshQuick`), `SshQuickProbe{id}` checks whether docker works there (`Event::SshDocker`),
//! `SshCommandSave` / `SshCommandDelete` change the owner's saved commands of a server (stored with it).

pub mod quick;

mod argv;
mod commands;
mod listener;
mod service;
mod validate;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::bus::{Bus, Event};
use crate::services::tooltypes::{TunnelSpec, TunnelView};

/// Most saved SSH servers.
pub const MAX_TUNNELS: usize = 30;
/// Most port forwards per server.
pub const MAX_FORWARDS: usize = 8;
const NOT_AVAILABLE: &str = "ssh is not available on this machine";

/// `[tunnels]` config.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct TunnelConfig {
    /// Add `StrictHostKeyChecking=accept-new` (trust a host on first contact). Off: the host must be in known_hosts.
    pub accept_new_host_keys: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    next_id: u64,
    tunnels: Vec<TunnelSpec>,
}

struct Running {
    pid: Option<u32>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

/// The saved SSH servers, their running forwards and their quick commands.
pub struct TunnelService {
    bus: Bus,
    path: PathBuf,
    cfg: TunnelConfig,
    roots: Vec<PathBuf>,
    stored: Mutex<Stored>,
    running: Arc<Mutex<HashMap<u64, Running>>>,
    errors: Arc<Mutex<HashMap<u64, String>>>,
    rt: tokio::runtime::Handle,
    /// Servers with a quick command running now (one at a time per server).
    quick_busy: Arc<Mutex<std::collections::HashSet<u64>>>,
    /// Whether `docker ps` works per server (asked once per session, forgotten when the entry changes).
    docker: Arc<Mutex<HashMap<u64, bool>>>,
}

impl TunnelService {
    /// Load (or create) the store in `data_dir`.
    pub fn new_in(
        bus: Bus,
        config: &crate::config::Config,
        data_dir: &Path,
        rt: tokio::runtime::Handle,
    ) -> Self {
        let path = data_dir.join("state").join("tunnels.json");
        let stored: Stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut roots = vec![data_dir.join("ssh")];
        if let Some(h) = dirs::home_dir() {
            roots.push(h.join(".ssh"));
        }
        Self {
            bus,
            path,
            cfg: config.section("tunnels"),
            roots,
            stored: Mutex::new(stored),
            running: Default::default(),
            errors: Default::default(),
            rt,
            quick_busy: Default::default(),
            docker: Default::default(),
        }
    }

    fn persist(&self, s: &Stored) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(s) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    /// The servers as the screen shows them, with their running state.
    pub fn list(&self) -> Vec<TunnelView> {
        let run = self.running.lock().unwrap();
        let errs = self.errors.lock().unwrap();
        self.stored
            .lock()
            .unwrap()
            .tunnels
            .iter()
            .map(|t| TunnelView {
                spec: t.clone(),
                running: run.contains_key(&t.id),
                pid: run.get(&t.id).and_then(|r| r.pid),
                last_error: errs.get(&t.id).cloned().unwrap_or_default(),
            })
            .collect()
    }

    /// Publish the list. While the privacy lock is closed the list goes out empty (hosts, users and key paths stay hidden).
    pub fn emit(&self) {
        let list = if crate::services::lock::allowed(crate::services::lock::Area::Tunnels) {
            self.list()
        } else {
            Vec::new()
        };
        self.bus.emit(Event::Tunnels(list));
    }
}

pub use argv::{build_argv, clean_error, session_argv};
pub use listener::spawn;
pub use validate::{forward_args, validate};

#[cfg(test)]
mod tests;
