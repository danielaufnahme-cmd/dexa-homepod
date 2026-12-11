//! Panel routes for the display, clock, night mode and audio settings (`/api/settings`).

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::net::TcpStream;

use super::http::{bad_request, ok, respond_json, Request};
use crate::bus::{Bus, Command, DisplayMode};
use crate::services::ServiceState;

#[derive(Debug, Serialize, Deserialize)]
struct SettingsPatch {
    use_24h: Option<bool>,
    fahrenheit: Option<bool>,
    city: Option<String>,
    brightness: Option<f32>,
    wallpaper_dim: Option<f32>,
    night_mode: Option<bool>,
    auto_night_mode: Option<bool>,
    night_start_hour: Option<u8>,
    night_end_hour: Option<u8>,
    display_mode: Option<String>,
    sound_guard: Option<bool>,
    eq_preset: Option<String>,
    volume: Option<f32>,
}

/// Exact names only. Anything else is an error, never a silent fallback to another mode.
pub(super) fn parse_display_mode(raw: &str) -> Option<DisplayMode> {
    match raw {
        "TouchWake" => Some(DisplayMode::TouchWake),
        "AlwaysOn" => Some(DisplayMode::AlwaysOn),
        "Off" => Some(DisplayMode::Off),
        _ => None,
    }
}

/// Answer `GET/POST /api/settings`; `false` when the request is not a settings route.
pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    bus: &Bus,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/settings") => {
            let s = st.settings.snapshot();
            let payload = json!({
                "use_24h": s.ui.use_24h,
                "fahrenheit": s.ui.fahrenheit,
                "city": s.ui.city,
                "brightness": s.ui.brightness,
                "wallpaper_dim": s.ui.wallpaper_dim,
                "night_mode": s.night_mode,
                "auto_night_mode": s.auto_night_mode,
                "night_start_hour": s.night_start_hour,
                "night_end_hour": s.night_end_hour,
                "display_mode": format!("{:?}", s.display_mode),
                "sound_guard": s.sound_guard,
                "eq_preset": s.eq_preset,
                "volume": st.music.current_volume(),
            });
            respond_json(stream, "200 OK", &payload).await?;
        }
        ("POST", "/api/settings") => {
            let Ok(patch) = serde_json::from_slice::<SettingsPatch>(&req.body) else {
                return bad_request(stream, "invalid json").await.map(|()| true);
            };
            // Check the screen mode before anything is applied: an unknown value is refused,
            // it never turns into some other mode.
            let display_mode = match patch.display_mode.as_deref() {
                None => None,
                Some(raw) => match parse_display_mode(raw) {
                    Some(mode) => Some(mode),
                    None => {
                        return bad_request(stream, "unknown display_mode")
                            .await
                            .map(|()| true)
                    }
                },
            };
            let current = st.settings.snapshot();
            let city_opt = patch
                .city
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty() && *c != current.ui.city);
            if patch.use_24h.is_some()
                || patch.fahrenheit.is_some()
                || city_opt.is_some()
                || patch.brightness.is_some()
                || patch.wallpaper_dim.is_some()
            {
                let _ = st
                    .settings
                    .update_ui(
                        patch.use_24h,
                        patch.fahrenheit,
                        city_opt,
                        patch.brightness,
                        patch.wallpaper_dim,
                    )
                    .await;
            }
            // Only real changes are applied, so saving one setting never re-sends the others.
            if let Some(v) = patch.night_mode.filter(|v| *v != current.night_mode) {
                bus.send(Command::SetNightMode(v));
            }
            if patch.auto_night_mode.is_some()
                || patch.night_start_hour.is_some()
                || patch.night_end_hour.is_some()
            {
                let _ = st.settings.set_auto_night_mode(
                    patch.auto_night_mode,
                    patch.night_start_hour.or(Some(current.night_start_hour)),
                    patch.night_end_hour.or(Some(current.night_end_hour)),
                );
            }
            if let Some(v) = patch.sound_guard.filter(|v| *v != current.sound_guard) {
                let _ = st.settings.set_sound_guard(v);
            }
            if let Some(eq) = patch.eq_preset.filter(|eq| *eq != current.eq_preset) {
                let _ = st.settings.set_eq_preset(&eq);
            }
            if let Some(mode) = display_mode.filter(|m| *m != current.display_mode) {
                bus.send(Command::SetDisplayMode(mode));
            }
            if let Some(vol) = patch.volume {
                bus.send(Command::SetVolume(vol.clamp(0.0, 1.0)));
            }
            ok(stream).await?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
