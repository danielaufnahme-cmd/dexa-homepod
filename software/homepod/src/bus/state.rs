//! Small enums describing the assistant, the display and the physical buttons.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VoiceState {
    #[default]
    Idle,
    Listening,
    Thinking,
    Speaking,
    Error,
}

/// MODE button cycles these: Off → TouchWake → AlwaysOn → Off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DisplayMode {
    Off,
    #[default]
    TouchWake,
    AlwaysOn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Button {
    Power,
    Mute,
    Mode,
    /// The 4th button (was AUX_MODE): does what Settings > Action button says.
    #[serde(alias = "AuxMode")]
    Action,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Press {
    Short,
    Long,
}
