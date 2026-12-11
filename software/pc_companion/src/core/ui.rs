//! Types that cross the boundary between the engine and the window.

use std::sync::Arc;

use dexa_link::HomepodStatus;

use crate::config::Config;
use crate::transport::LinkKind;

/// Link state shown in the UI.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkState {
    /// Chosen link, `None` when the HomePod is not reachable.
    pub kind: Option<LinkKind>,
    /// Base URL of the chosen link.
    pub base: String,
    /// Last status answer.
    pub status: Option<HomepodStatus>,
    /// Why there is no link.
    pub error: Option<String>,
}

/// Events for the window.
#[derive(Debug, Clone)]
pub enum UiEvent {
    /// Link or status changed.
    Link(LinkState),
    /// A chat line (`mine` = typed on the PC).
    Chat { mine: bool, text: String },
    /// One line in the activity log.
    Log(String),
    /// Knob / volume information from the HomePod.
    Knob(String),
}

/// Commands from the window.
#[derive(Debug, Clone)]
pub enum UiCommand {
    /// Send a chat message.
    Chat(String),
    /// Send the drop box content.
    Drop(String),
    /// Save new settings.
    Save(Box<Config>),
}

/// Callback delivering events to the window (or to the log when headless).
pub type UiSink = Arc<dyn Fn(UiEvent) + Send + Sync>;
