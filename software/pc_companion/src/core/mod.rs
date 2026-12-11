//! The background engine: link manager, HomePod stream, telemetry, clipboard,
//! and the dispatcher that turns HomePod messages into (allow-listed) actions.

mod commands;
mod git;
mod handler;
mod link;
mod shared;
mod stream;
#[cfg(test)]
mod tests;
mod ui;

use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use dexa_link::ToPc;
use tokio::sync::{mpsc, watch};

use crate::config::Config;
use crate::transport;

pub use shared::{CoreHandle, Shared};
pub use ui::{LinkState, UiCommand, UiEvent, UiSink};

/// Start all background tasks on `rt`.
pub fn start(
    rt: &tokio::runtime::Handle,
    cfg: Config,
    config_path: PathBuf,
    ui: UiSink,
) -> CoreHandle {
    let (state, _) = watch::channel(LinkState::default());
    let shared = Arc::new(Shared {
        cfg: RwLock::new(Arc::new(cfg)),
        config_path,
        http: transport::short_client(),
        stream_http: transport::stream_client(),
        state,
        ui,
        night: Default::default(),
    });
    let (tx, rx) = mpsc::unbounded_channel();
    let (in_tx, in_rx) = mpsc::unbounded_channel::<ToPc>();
    rt.spawn(link::link_task(shared.clone()));
    rt.spawn(stream::stream_task(shared.clone(), in_tx));
    rt.spawn(stream::dispatch_task(shared.clone(), in_rx));
    rt.spawn(telemetry_task(shared.clone()));
    rt.spawn(crate::clipboard::run(shared.clone()));
    rt.spawn(crate::mic::run(shared.clone()));
    rt.spawn(commands::command_task(shared, rx));
    CoreHandle { tx }
}

async fn telemetry_task(shared: Arc<Shared>) {
    loop {
        let secs = shared.cfg().telemetry_interval_secs.clamp(1, 600);
        tokio::time::sleep(Duration::from_secs(secs)).await;
        if shared.is_connected() {
            let _ = shared.post(crate::telemetry::collect().await).await;
        }
    }
}
