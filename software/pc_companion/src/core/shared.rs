//! State shared by the background tasks, and the handle the window uses to send commands.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use dexa_link::ToHomepod;
use tokio::sync::{mpsc, watch};

use super::ui::{LinkState, UiCommand, UiEvent, UiSink};
use crate::config::Config;
use crate::transport;

/// State shared by all background tasks.
pub struct Shared {
    pub(super) cfg: RwLock<Arc<Config>>,
    pub(super) config_path: PathBuf,
    pub(super) http: reqwest::Client,
    pub(super) stream_http: reqwest::Client,
    pub(super) state: watch::Sender<LinkState>,
    pub(super) ui: UiSink,
    pub(super) night: crate::monitor::NightLight,
}

impl Shared {
    /// Current config snapshot.
    pub fn cfg(&self) -> Arc<Config> {
        self.cfg.read().expect("config lock").clone()
    }
    /// True while a link is up.
    pub fn is_connected(&self) -> bool {
        self.state.borrow().kind.is_some()
    }
    /// Send an event to the window.
    pub fn emit(&self, e: UiEvent) {
        (self.ui)(e);
    }
    /// Write a line to the tracing log and the window's activity log.
    pub(super) fn log(&self, s: impl Into<String>) {
        let s = s.into();
        tracing::info!("{s}");
        self.emit(UiEvent::Log(s));
    }
    /// `POST` a message over the current link.
    pub async fn post(&self, msg: ToHomepod) -> Result<(), String> {
        let base = {
            let st = self.state.borrow();
            if st.kind.is_none() {
                return Err("HomePod not connected".into());
            }
            st.base.clone()
        };
        let cfg = self.cfg();
        transport::post_event(&self.http, &base, cfg.token.expose(), &msg).await
    }
}

/// Handle to send commands into the engine.
#[derive(Clone)]
pub struct CoreHandle {
    pub(super) tx: mpsc::UnboundedSender<UiCommand>,
}

impl CoreHandle {
    /// Queue a command.
    pub fn send(&self, c: UiCommand) {
        let _ = self.tx.send(c);
    }
}
