//! The "Tools tab" services in one place: `ServiceState::tools`.
//!
//! Terminal, SSH tunnels, QR scan, cinema, wiki packs, special characters, USB eject, hotspot dashboard, network tester,
//! dB meter and mixer. Each lives in its own module; this file owns the shared handle, the start-up and the small hotspot
//! dashboard (it reuses `netsetup`). Everything idles without its hardware or program: one info log, no errors.

use std::path::Path;
use std::sync::Arc;

use crate::bus::{Bus, Command, Event};
use crate::config::Config;
use crate::services::tooltypes::{HotspotClient, HotspotView};
use crate::services::{
    chars, cinema, dbmeter, mixer, netsetup, nettest, qrscan, term, tunnels, usbdrives, wiki,
    ServiceState,
};

pub struct ToolHub {
    pub term: term::TermService,
    pub tunnels: tunnels::TunnelService,
    pub qr: qrscan::QrScanService,
    pub cinema: Arc<cinema::CinemaService>,
    pub wiki: Arc<wiki::WikiService>,
    pub chars: chars::CharsService,
    pub net: nettest::NetTestService,
    pub db: Arc<dbmeter::DbService>,
    pub mixer: mixer::MixerService,
}

impl ToolHub {
    pub fn new_in(bus: Bus, config: &Config, data_dir: &Path, rt: tokio::runtime::Handle) -> Self {
        Self {
            term: term::TermService::new(bus.clone(), config),
            tunnels: tunnels::TunnelService::new_in(bus.clone(), config, data_dir, rt.clone()),
            qr: qrscan::QrScanService::default(),
            cinema: Arc::new(cinema::CinemaService::new_in(
                bus.clone(),
                config,
                data_dir,
                rt,
            )),
            wiki: Arc::new(wiki::WikiService::new_in(bus.clone(), config, data_dir)),
            chars: chars::CharsService::default(),
            net: nettest::NetTestService::new(bus.clone(), config),
            db: Arc::new(dbmeter::DbService::new_in(bus.clone(), config, data_dir)),
            mixer: mixer::MixerService::new(bus, config),
        }
    }
}

/// Is `name` an executable file somewhere in `PATH`?
pub fn binary_exists(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    if name.is_empty() || name.contains('/') {
        return false;
    }
    std::env::var_os("PATH").is_some_and(|p| {
        std::env::split_paths(&p).any(|d| {
            std::fs::metadata(d.join(name))
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    })
}

fn client_list(clients: &[netsetup::Client]) -> Vec<HotspotClient> {
    clients
        .iter()
        .map(|c| HotspotClient {
            ip: c.ip.clone().unwrap_or_default(),
            mac: c.mac.clone(),
            name: c.name.clone(),
        })
        .collect()
}

/// The combined hotspot state: on, name, clients, ad-block, exit node.
pub async fn hotspot_view(st: &ServiceState) -> HotspotView {
    let (ssid, _) = netsetup::hotspot_credentials(&st.config, &st.data_dir);
    if !netsetup::hotspot_available() {
        return HotspotView {
            available: false,
            ssid,
            error: "The hotspot is not available on this machine".into(),
            ..Default::default()
        };
    }
    match netsetup::hotspot_status().await {
        Ok(s) => HotspotView {
            available: true,
            on: s.on,
            ssid,
            clients: s.clients.len() as u32,
            client_list: client_list(&s.clients),
            adblock: s.adblock,
            exit_node: s.exit_node,
            error: String::new(),
        },
        Err(e) => HotspotView {
            available: true,
            ssid,
            error: e.to_string().chars().take(100).collect(),
            ..Default::default()
        },
    }
}

/// Re-send the state the Tools tab shows when the UI (re)connects. Slow things (network, mixer, wiki) wait for their command.
pub fn emit_state(st: &ServiceState) {
    st.tools.chars.emit_state(st);
    st.tools.tunnels.emit();
    st.tools.qr.emit_state(st);
    st.tools.cinema.emit_library();
    st.tools.cinema.emit_playback();
    st.tools.wiki.emit();
    st.tools.term.emit_state();
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    term::spawn(st.clone(), rt);
    tunnels::spawn(st.clone(), rt);
    qrscan::spawn(st.clone(), rt);
    cinema::spawn(st.clone(), rt);
    wiki::spawn(st.clone(), rt);
    chars::spawn(st.clone(), rt);
    usbdrives::spawn(st.clone(), rt);
    nettest::spawn(st.clone(), rt);
    dbmeter::spawn(st.clone(), rt);
    mixer::spawn(st.clone(), rt);
    // Hotspot dashboard.
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Command::HotspotRefresh) => {
                    st.bus.emit(Event::HotspotState(hotspot_view(&st).await))
                }
                Ok(Command::HotspotOff) => {
                    if let Err(e) =
                        netsetup::hotspot_toggle(&st.net, &st.config, &st.data_dir, false).await
                    {
                        st.bus.emit(Event::Toast(format!("Hotspot: {e}")));
                    }
                    st.bus.emit(Event::HotspotState(hotspot_view(&st).await));
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_programs_on_the_path() {
        assert!(binary_exists("sh"));
        assert!(!binary_exists("definitely-not-a-program-xyz"));
        assert!(!binary_exists("/bin/sh"));
        assert!(!binary_exists(""));
    }
}
