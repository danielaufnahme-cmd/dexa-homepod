//! Assistant tools: everything Claude can DO. The voice agent's assistant loop sends `specs()` to the
//! Claude API and calls `call()` for each tool_use block.
//!
//! OWNERSHIP: the services agent owns this folder (music, timers, alarms, reminders, memory, email,
//! calendar, bluetooth, presence, recipes, telegram, dexa link, translator/tutor modes, settings).
//! The voice agent only uses `Tool`, `ToolCtx`, `specs()` and `call()`.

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
        Arc::new(media::SongLyricsTool),
        Arc::new(media::AudioEqTool),
        Arc::new(productivity::TimerAlarmReminderTool),
        Arc::new(productivity::MorningBriefingTool),
        Arc::new(productivity::MemoryTool),
        Arc::new(productivity::CalendarReadTool),
        Arc::new(productivity::CalendarWriteTool),
        Arc::new(productivity::EmailReadTool),
        Arc::new(productivity::ShoppingListTool),
        Arc::new(productivity::VoiceNotesTool),
        Arc::new(productivity::MeetingsSearchTool),
        Arc::new(productivity::MeetingsLatestTool),
        Arc::new(productivity::InboxTriageTool),
        Arc::new(utility::PackageTrackTool),
        Arc::new(utility::PackageListTool),
        Arc::new(utility::TravelTrackTool),
        Arc::new(utility::TravelStatusTool),
        Arc::new(utility::StudyMakeFlashcardsTool),
        Arc::new(utility::StudyListDecksTool),
        Arc::new(utility::StudyQuizStartTool),
        Arc::new(utility::StudyAnswerTool),
        Arc::new(device::TranslatorTutorModeTool),
        Arc::new(device::SoundGuardTool),
        Arc::new(device::RecipeControlTool),
        Arc::new(device::ConvertUnitsTool),
        Arc::new(device::BluetoothControlTool),
        Arc::new(device::DexaPcLinkTool),
        Arc::new(device::DeviceSettingsTool),
        Arc::new(device::ShowCaptionTool),
        Arc::new(device::SystemStatusTool),
        Arc::new(net::FindPhoneTool),
        Arc::new(daily::LoginCodeTool),
        Arc::new(daily::QrClipboardTool),
        Arc::new(daily::IdeaNoteTool),
        Arc::new(daily::PriceWatchTool),
        Arc::new(daily::ReceiptsTool),
        Arc::new(daily::GuestWifiTool),
        Arc::new(daily::BirthdaysTool),
        Arc::new(daily::CallSignTool),
        Arc::new(daily::WhereIsTool),
        Arc::new(daily::QuickCalcTool),
        Arc::new(daily::NewsDigestTool),
        Arc::new(daily::AlarmWakeTool),
        Arc::new(media2::MusicLibraryTool),
        Arc::new(media2::AlarmSongTool),
        Arc::new(media2::PlaybackSpeedTool),
        Arc::new(media2::SummaryLanguageTool),
        Arc::new(media2::OfflineAiTool),
        Arc::new(media2::LookAtPcScreenTool),
        Arc::new(media2::PrivacyLockTool),
        Arc::new(media2::SplitRoutingTool),
        // Tools tab
        Arc::new(toolbox::WikiLookupTool),
        Arc::new(toolbox::SshTunnelsTool),
        Arc::new(toolbox::QrScanTool),
        Arc::new(toolbox::CinemaTool),
        Arc::new(toolbox::UsbEjectTool),
        Arc::new(toolbox::NetworkTestTool),
        Arc::new(toolbox::NoiseMeterTool),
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

/// Extra text for the system prompt (facts from memory, current mode such as translator/tutor, time, place).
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

    let (track, _) = state.music.current_track_and_lyrics();
    if let Some(t) = track {
        sections.push(format!("Currently playing: '{}' by {}.", t.title, t.artist));
    }

    sections.join("\n\n")
}

pub mod async_trait_shim {
    pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_tool_schemas_are_valid_and_unique() {
        let tools = all();
        assert_eq!(tools.len(), 68); // +4 school (study_hub_open ... study_balance), +12 daily helpers (login_code ... alarm_wake), +8 media2 (music_library ... split_routing), +9 toolbox (wiki_lookup ... hotspot), +1 selfcheck (hardware_health)
        let mut names = HashSet::new();
        for tool in tools {
            let spec = tool.spec();
            let name = spec.get("name").and_then(Value::as_str).expect("tool name");
            assert!(!name.is_empty());
            assert!(names.insert(name.to_string()), "duplicate tool name {name}");

            let desc = spec
                .get("description")
                .and_then(Value::as_str)
                .expect("tool description");
            assert!(!desc.is_empty(), "empty description for {name}");

            let schema = spec.get("input_schema").expect("input_schema");
            assert_eq!(
                schema.get("type").and_then(Value::as_str),
                Some("object"),
                "{name} schema type"
            );
            assert!(
                schema.get("properties").is_some_and(Value::is_object),
                "{name} properties"
            );
            assert!(
                schema.get("required").is_some_and(Value::is_array),
                "{name} required"
            );
        }
    }

    #[tokio::test]
    async fn tools_end_to_end_and_system_context() {
        let dir = std::env::temp_dir().join(format!("homepot-tools-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("HOMEPOT_DATA", &dir);

        let bus = Bus::new();
        let cfg = Arc::new(Config::default());
        let ctx = ToolCtx { bus, config: cfg };
        let tools = all();
        let find = |name: &str| {
            tools
                .iter()
                .find(|t| t.spec()["name"] == name)
                .unwrap_or_else(|| panic!("missing tool {name}"))
                .clone()
        };

        // Memory tool
        let mem = find("memory");
        let res = mem
            .call(
                ctx.clone(),
                serde_json::json!({"action": "remember", "text": "Gate code is 4812"}),
            )
            .await
            .unwrap();
        assert!(res.contains("Gate code is 4812"));

        // Timer tool
        let timer = find("timer_alarm_reminder");
        let res = timer
            .call(ctx.clone(), serde_json::json!({"action": "set_timer", "duration_seconds": 120, "label": "Pasta"}))
            .await
            .unwrap();
        assert!(res.contains("120s"));

        // Translator mode + caption
        let mode = find("translator_tutor_mode");
        let res = mode
            .call(ctx.clone(), serde_json::json!({"mode": "translator", "source_lang": "Czech", "target_lang": "English"}))
            .await
            .unwrap();
        assert!(res.contains("Live translator enabled"));

        let cap = find("show_caption");
        let res = cap
            .call(
                ctx.clone(),
                serde_json::json!({"original": "Ahoj", "translated": "Hello"}),
            )
            .await
            .unwrap();
        assert!(res.contains("Caption displayed"));

        // Shopping list & voice notes
        let shop = find("shopping_list");
        let res = shop
            .call(
                ctx.clone(),
                serde_json::json!({"action": "add", "item": "Oat milk"}),
            )
            .await
            .unwrap();
        assert!(res.contains("Oat milk"));

        let notes = find("voice_notes");
        let res = notes
            .call(
                ctx.clone(),
                serde_json::json!({"action": "add", "text": "Buy coffee beans"}),
            )
            .await
            .unwrap();
        assert!(res.contains("Buy coffee beans"));

        // Unit conversion tool
        let conv = find("convert_units");
        let res = conv
            .call(
                ctx.clone(),
                serde_json::json!({"value": 100.0, "from": "c", "to": "f"}),
            )
            .await
            .unwrap();
        assert!(res.contains("212.00 °F"));

        // System status tool
        let sys_stat = find("system_status");
        let res = sys_stat
            .call(ctx.clone(), serde_json::json!({}))
            .await
            .unwrap();
        assert!(!res.is_empty());

        // System context includes memory fact, active translator mode, and recipe ingredients
        services::state_or_init(&ctx)
            .recipe
            .open_recipe(crate::bus::Recipe {
                title: "Pancakes".into(),
                source: "test".into(),
                image_url: String::new(),
                servings: "4".into(),
                total_time: "15m".into(),
                ingredients: vec!["200g flour".into(), "2 eggs".into()],
                steps: vec![crate::bus::RecipeStep {
                    text: "Mix batter".into(),
                    timer_s: None,
                }],
            });
        let sys = system_context(&ctx).await;
        assert!(sys.contains("Gate code is 4812"));
        assert!(sys.contains("LIVE TRANSLATOR"));
        assert!(sys.contains("200g flour"));
        assert!(sys.contains("2 eggs"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
