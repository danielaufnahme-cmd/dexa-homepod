//! The command listener of the SSH tile: `Tunnel*` and `Ssh*` commands.

use std::sync::Arc;

use crate::bus::{Command, Event};
use crate::services::ServiceState;

use super::*;

/// Start the listener for the SSH tile's commands (does nothing without an `ssh` program).
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    if !crate::services::toolhub::binary_exists("ssh") {
        tracing::info!("tunnels: {NOT_AVAILABLE}");
    }
    // The list follows the lock: hidden when it closes, back when it opens.
    let mut ev = st.bus.subscribe();
    let st_ev = st.clone();
    rt.spawn(async move {
        loop {
            match ev.recv().await {
                Ok(Event::LockState { .. }) => st_ev.tools.tunnels.emit(),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(
                    Command::TunnelSave(_)
                    | Command::TunnelStart { .. }
                    | Command::TunnelDelete { .. }
                    | Command::SshQuickRun { .. }
                    | Command::SshQuickProbe { .. }
                    | Command::SshCommandSave { .. }
                    | Command::SshCommandDelete { .. },
                ) if !crate::services::lock::allowed(crate::services::lock::Area::Tunnels) => {
                    st.bus.emit(Event::Toast("Unlock the HomePod first".into()));
                }
                Ok(Command::TunnelSave(spec)) => {
                    if let Err(e) = st.tools.tunnels.save(spec) {
                        st.bus.emit(Event::Toast(format!("Tunnel: {e}")));
                    }
                }
                Ok(Command::TunnelStart { id }) => {
                    if let Err(e) = st.tools.tunnels.start(id) {
                        st.bus.emit(Event::Toast(format!("Tunnel: {e}")));
                    }
                }
                Ok(Command::TunnelStop { id }) => st.tools.tunnels.stop(id),
                Ok(Command::TunnelDelete { id }) => {
                    let _ = st.tools.tunnels.delete(id);
                }
                Ok(Command::TunnelsRefresh) => st.tools.tunnels.emit(),
                Ok(Command::SshQuickRun { id, cmd }) => {
                    if let Err(e) = st.tools.tunnels.run_quick(id, &cmd) {
                        st.bus.emit(Event::Toast(format!("SSH: {e}")));
                    }
                }
                Ok(Command::SshQuickProbe { id }) => {
                    let _ = st.tools.tunnels.probe_docker(id);
                }
                Ok(Command::SshCommandSave { id, command }) => {
                    if let Err(e) = st.tools.tunnels.save_command(id, command) {
                        st.bus.emit(Event::Toast(format!("SSH: {e}")));
                    }
                }
                Ok(Command::SshCommandDelete { id, cmd }) => {
                    let _ = st.tools.tunnels.delete_command(id, cmd);
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}
