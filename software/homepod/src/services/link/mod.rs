//! HomePod side of the `dexa_link` protocol (the PC companion talks to this).
//!
//! * `GET  /api/status`       `HomepodStatus`, when the request carries `X-Dexa-Token`
//! * `POST /api/link/event`   one `Frame<ToHomepod>`
//! * `GET  /api/link/stream`  long-lived NDJSON of `Frame<ToPc>`, a ping every 15 s
//!
//! Every one of these needs the pairing token (`DEXA_LINK_TOKEN` in secrets.toml) in the
//! `X-Dexa-Token` header, compared in constant time. No token configured = the link is off and
//! every call answers 403. The PC never listens: anything for the PC is queued to its stream, and
//! dropped with a clear error when no PC is connected.
//!
//! The older request/response client for a PC web service lives in `dexa_link.rs` and is kept.

mod frames;
mod http;
mod hub;
mod later;
mod macros;
mod text;
mod token;
mod wake;

use std::sync::Arc;
use std::time::Duration;

use crate::bus::{Command, Event};
use crate::services::ServiceState;

pub(super) use http::{early, token_authorized};
use hub::HUB;
pub use hub::{hub, LinkHub};
pub use later::flush_later;
pub use macros::macro_needs_unlock;
pub use token::ct_eq;
pub use wake::{wake_pc, LinkConfig};

// Public paths kept from the single-file module; some are only used by tests.
#[allow(unused_imports)]
pub use hub::{DropEntry, Telemetry};
#[allow(unused_imports)]
pub use later::{first_url, plan_later, LaterAction};
#[allow(unused_imports)]
pub use macros::valid_macro_id;
#[allow(unused_imports)]
pub use token::token_ok;
#[allow(unused_imports)]
pub use wake::{magic_packet, parse_mac};

pub(super) const KEEP_ENTRIES: usize = 20;
pub(super) const KEEP_SCREENSHOTS: usize = 20;
pub(super) const PING_EVERY: Duration = Duration::from_secs(15);

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let token = st.config.secret("DEXA_LINK_TOKEN");
    let hub = Arc::new(LinkHub::new(st.bus.clone(), &st.data_dir, token));
    if HUB.set(hub.clone()).is_err() {
        return;
    }
    if !hub.enabled() {
        tracing::info!("link: PC link disabled (DEXA_LINK_TOKEN not set)");
        return;
    }
    tracing::info!("link: PC link enabled (endpoints on the web port, token required)");
    let mut cmds = st.bus.subscribe_commands();
    let bus = st.bus.clone();
    let h = hub.clone();
    rt.spawn(async move {
        let mut was_connected = false;
        let mut poll = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                // The PC just connected: hand over what was queued with #later / #desktop.
                _ = poll.tick() => {
                    let now = h.connected();
                    if now && !was_connected {
                        match flush_later() {
                            Ok((sent, _)) if sent > 0 => bus.emit(Event::Toast(format!("Sent {sent} queued item(s) to your PC"))),
                            Ok(_) | Err(_) => {}
                        }
                    }
                    was_connected = now;
                }
                c = cmds.recv() => match c {
                    // The macro and restart senders check the privacy lock themselves (`send_macro`, `send_restart`).
                    Ok(Command::PcMacro { id }) => if let Err(e) = h.send_macro(&id) { bus.emit(Event::Toast(format!("PC macro not sent: {e}"))) },
                    Ok(Command::PcRestart) => if let Err(e) = h.send_restart() { bus.emit(Event::Toast(format!("PC restart not sent: {e}"))) },
                    Ok(Command::LaterFlush) => match flush_later() {
                        Ok((0, _)) => bus.emit(Event::Toast("Nothing queued for the PC".into())),
                        Ok((n, _)) => bus.emit(Event::Toast(format!("Sent {n} queued item(s) to your PC"))),
                        Err(e) => bus.emit(Event::Toast(format!("Queue not sent: {e}"))),
                    },
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                },
            }
        }
    });
}

#[cfg(test)]
mod tests;
