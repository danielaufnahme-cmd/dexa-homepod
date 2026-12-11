//! Assistant tools: everything Claude can DO. The voice agent's assistant loop sends `specs()` to the
//! Claude API and calls `call()` for each tool_use block.
//! The assistant loop only uses `Tool`, `ToolCtx`, `specs()` and `call()`.

mod daily;
mod device;
mod media;
mod media2;
mod net;
mod productivity;
mod school;
mod selfcheck;
mod toolbox;
mod utility;

use std::sync::Arc;

use async_trait_shim::BoxFuture;
use chrono::Local;
use serde_json::Value;

use crate::bus::Bus;
use crate::config::Config;
use crate::services;

/// Shared handles a tool may use.
#[derive(Clone)]
pub struct ToolCtx {
    pub bus: Bus,
    pub config: Arc<Config>,
}

pub trait Tool: Send + Sync {
    /// Claude tool definition: {"name", "description", "input_schema"}.
    fn spec(&self) -> Value;
    /// Run it. The returned text goes back to Claude as the tool_result.
    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>>;
}

/// All tools. The services agent fills this list.
pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(media::PlayMusicTool),
        Arc::new(media::MusicControlTool),
        Arc::new(media::SleepSoundsTool),
        Arc::new(media::AudioEqTool),
        Arc::new(productivity::TimerAlarmReminderTool),
        Arc::new(productivity::MorningBriefingTool),
        Arc::new(productivity::MemoryTool),
        Arc::new(productivity::CalendarReadTool),
        Arc::new(productivity::CalendarWriteTool),
        Arc::new(productivity::ShoppingListTool),
        Arc::new(productivity::VoiceNotesTool),
        Arc::new(productivity::MeetingsSearchTool),
        Arc::new(productivity::MeetingsLatestTool),
        Arc::new(utility::PackageTrackTool),
        Arc::new(utility::PackageListTool),
        Arc::new(utility::TravelTrackTool),
        Arc::new(utility::TravelStatusTool),
        Arc::new(utility::StudyMakeFlashcardsTool),
        Arc::new(utility::StudyListDecksTool),
        Arc::new(utility::StudyQuizStartTool),
        Arc::new(utility::StudyAnswerTool),
        Arc::new(device::TranslatorModeTool),
        Arc::new(device::SoundGuardTool),
        Arc::new(device::RecipeControlTool),
        Arc::new(device::ConvertUnitsTool),
        Arc::new(device::BluetoothControlTool),
        Arc::new(device::DexaPcLinkTool),
        Arc::new(device::DeviceSettingsTool),
        Arc::new(device::ShowCaptionTool),
        Arc::new(device::SystemStatusTool),
        Arc::new(net::FindPhoneTool),
        Arc::new(daily::QrClipboardTool),
        Arc::new(daily::IdeaNoteTool),
        Arc::new(daily::ReceiptsTool),
        Arc::new(daily::GuestWifiTool),
        Arc::new(daily::BirthdaysTool),
        Arc::new(daily::CallSignTool),
        Arc::new(daily::WhereIsTool),
        Arc::new(daily::QuickCalcTool),
        Arc::new(daily::NewsDigestTool),
        Arc::new(daily::AlarmWakeTool),
        Arc::new(media2::MusicLibraryTool),
        Arc::new(media2::SummaryLanguageTool),
        Arc::new(media2::OfflineAiTool),
        Arc::new(media2::LookAtPcScreenTool),
        Arc::new(media2::PrivacyLockTool),
        // Tools tab
        Arc::new(toolbox::SshTunnelsTool),
        Arc::new(toolbox::CinemaTool),
        Arc::new(toolbox::UsbEjectTool),
        Arc::new(toolbox::MixerTool),
        Arc::new(toolbox::HotspotTool),
        Arc::new(selfcheck::HardwareHealthTool),
        // Study Hub (voice, at home)
        Arc::new(school::StudyHubOpenTool),
        Arc::new(school::AskMyClassesTool),
        Arc::new(school::StudyDrillTool),
        Arc::new(school::StudyBalanceTool),
    ]
}

/// Extra text for the system prompt (facts from memory, current mode such as the translator, time, place).
/// The services agent fills this.
pub async fn system_context(ctx: &ToolCtx) -> String {
    let state = services::state_or_init(ctx);
    let now = Local::now();
    let settings = state.settings.snapshot();
    let ui = settings.ui;

    let mut sections = Vec::new();
    sections.push(format!(
        "Local date/time: {} ({}). Location: {} ({:.2}, {:.2}). Units: {}, clock: {}.",
        now.format("%Y-%m-%d %H:%M"),
        now.format("%A"),
        ui.city,
        ui.lat,
        ui.lon,
        if ui.fahrenheit {
            "Fahrenheit"
        } else {
            "Celsius"
        },
        if ui.use_24h { "24-hour" } else { "12-hour" },
    ));

    let facts = state.memory.format_for_prompt();
    if !facts.is_empty() {
        sections.push(facts);
    }

    let mode_instr = state.modes.system_instructions();
    if !mode_instr.is_empty() {
        sections.push(mode_instr);
    }

    if let Some(active) = state.recipe.current() {
        let step_text = active
            .recipe
            .steps
            .get(active.step)
            .map(|s| s.text.as_str())
            .unwrap_or("");
        let ingredients_str = if active.recipe.ingredients.is_empty() {
            String::from("(none)")
        } else {
            active.recipe.ingredients.join(", ")
        };
        sections.push(format!(
            "Active recipe: '{}' (servings: {}, step {} of {}): {}\nIngredients: {}",
            active.recipe.title,
            if active.recipe.servings.is_empty() {
                "?"
            } else {
                &active.recipe.servings
            },
            active.step + 1,
            active.recipe.steps.len(),
            step_text,
            ingredients_str
        ));
    }

    let track = state.music.current_track();
    if let Some(t) = track {
        sections.push(format!("Currently playing: '{}' by {}.", t.title, t.artist));
    }

    sections.join("\n\n")
}

pub mod async_trait_shim {
    pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;
}

#[cfg(test)]
mod tests;
