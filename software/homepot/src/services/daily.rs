//! Daily helpers: the bundle of small services (login codes, QR drop, voice notes, price watch, receipts, birthdays,
//! call sign, "where is it", news) that hangs off `ServiceState::daily`, the shared alert helper and the guest Wi-Fi card.
//! Each feature lives in its own file; `spawn` starts their loops and `emit_state` re-sends their screen state on `UiReady`.

use std::path::Path;
use std::sync::Arc;

use serde::Deserialize;

use crate::bus::{Bus, Command, Event};
use crate::services::{
    birthdays, callsign, clipdrop, codes, news, pricewatch, receipts, voicenotes, whereis,
    ServiceState,
};

pub struct Daily {
    pub codes: codes::CodeCatcher,
    pub drops: clipdrop::DropStore,
    pub notes: voicenotes::VoiceNotes,
    pub prices: pricewatch::PriceWatch,
    pub receipts: receipts::Receipts,
    pub birthdays: birthdays::Birthdays,
    pub call: callsign::CallSign,
    pub places: whereis::Places,
    pub news: news::News,
}

impl Daily {
    pub fn new_in(bus: Bus, data_dir: &Path) -> Self {
        Self {
            codes: codes::CodeCatcher::new(bus.clone()),
            drops: clipdrop::DropStore::new_in(bus.clone(), data_dir),
            notes: voicenotes::VoiceNotes::new_in(data_dir),
            prices: pricewatch::PriceWatch::new_in(data_dir),
            receipts: receipts::Receipts::new_in(data_dir),
            birthdays: birthdays::Birthdays::new_in(data_dir),
            call: callsign::CallSign::new(bus),
            places: whereis::Places::new_in(data_dir),
            news: news::News::new(),
        }
    }

    pub fn emit_state(&self) {
        self.codes.emit_state();
        self.drops.emit_state();
        self.call.emit_state();
    }
}

/// Tell the owner something that matters: the notification feed (with a toast), ntfy and Matrix.
/// Each of those does nothing when it is not set up. Never use this for login codes.
pub fn alert_owner(st: &ServiceState, kind: &str, title: &str, text: &str) {
    st.bus.emit(Event::Notification {
        kind: kind.to_owned(),
        title: title.to_owned(),
        text: text.to_owned(),
    });
    st.bus.emit(Event::Toast(
        format!("{title}: {text}").chars().take(120).collect(),
    ));
    crate::services::ntfy::send_bg(
        title,
        text,
        crate::services::ntfy::PRIORITY_DEFAULT,
        &["bell"],
    );
    crate::services::matrix::send_owner(&format!("{title}: {text}"));
}

// ------------------------------------------------------------------ guest Wi-Fi

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct GuestWifiConfig {
    pub ssid: String,
    pub password: String,
    /// "WPA" (default), "WEP" or "nopass" (open network).
    pub security: String,
}

impl Default for GuestWifiConfig {
    fn default() -> Self {
        Self {
            ssid: String::new(),
            password: String::new(),
            security: "WPA".into(),
        }
    }
}

/// Text of the join QR code for `security` = WPA | WEP | nopass (built on the hotspot's escaping).
pub fn guest_payload(ssid: &str, password: &str, security: &str) -> String {
    let base = crate::services::netsetup::wifi_qr_payload(
        ssid,
        if security.eq_ignore_ascii_case("nopass") {
            ""
        } else {
            password
        },
    );
    match security.trim().to_ascii_lowercase().as_str() {
        "nopass" | "none" | "open" => base
            .replacen("T:WPA;", "T:nopass;", 1)
            .replacen(";P:;;", ";;", 1),
        "wep" => base.replacen("T:WPA;", "T:WEP;", 1),
        _ => base,
    }
}

/// The card for the screen and the panel; None when `[guest_wifi]` has no name.
pub fn guest_card(st: &ServiceState) -> Option<(GuestWifiConfig, String)> {
    let cfg: GuestWifiConfig = st.config.section("guest_wifi");
    (!cfg.ssid.trim().is_empty()).then(|| {
        let payload = guest_payload(cfg.ssid.trim(), &cfg.password, &cfg.security);
        (cfg, payload)
    })
}

/// Show the guest Wi-Fi card on the screen. Returns what to tell the user.
pub fn show_guest_wifi(st: &ServiceState) -> String {
    let Some((cfg, payload)) = guest_card(st) else {
        let msg =
            "Guest Wi-Fi is not set up. Add [guest_wifi] with ssid and password to the config."
                .to_owned();
        st.bus.emit(Event::Toast(msg.clone()));
        return msg;
    };
    let path = st.data_dir.join("state").join("qr").join("guest-wifi.png");
    let qr = clipdrop::write_qr(&payload, &path).unwrap_or_default();
    st.bus.emit(Event::WakeScreen);
    let open = cfg.security.eq_ignore_ascii_case("nopass");
    st.bus.emit(Event::GuestWifi {
        ssid: cfg.ssid.trim().to_owned(),
        password: if open {
            String::new()
        } else {
            cfg.password.clone()
        },
        qr_png_path: qr,
    });
    format!(
        "The guest Wi-Fi card is on the screen. The network is {}.",
        cfg.ssid.trim()
    )
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    codes::spawn(st.clone(), rt);
    clipdrop::spawn(st.clone(), rt);
    voicenotes::spawn(st.clone(), rt);
    pricewatch::spawn(st.clone(), rt);
    receipts::spawn(st.clone(), rt);
    birthdays::spawn(st.clone(), rt);
    callsign::spawn(st.clone(), rt);
    // The softer night voice follows the clock and the dark room.
    let st_voice = st.clone();
    rt.spawn(async move {
        use chrono::Timelike;
        loop {
            let cfg: crate::voice::tts::NightVoiceConfig = st_voice.config.section("voice_night");
            crate::voice::tts::set_voice_profile(crate::voice::tts::select_profile(
                &cfg,
                chrono::Local::now().hour() as u8,
                crate::voice::tts::dark_room(),
            ));
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        }
    });
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        while let Ok(cmd) = rx.recv().await {
            if cmd == Command::ShowGuestWifi {
                show_guest_wifi(&st);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_payloads_follow_the_wifi_qr_format() {
        assert_eq!(
            guest_payload("Guests", "pass;word", "WPA"),
            "WIFI:T:WPA;S:Guests;P:pass\\;word;;"
        );
        assert_eq!(
            guest_payload("Guests", "abc", "wep"),
            "WIFI:T:WEP;S:Guests;P:abc;;"
        );
        assert_eq!(
            guest_payload("Cafe", "ignored", "nopass"),
            "WIFI:T:nopass;S:Cafe;;"
        );
        assert_eq!(guest_payload("G", "p", "anything"), "WIFI:T:WPA;S:G;P:p;;");
    }

    #[tokio::test]
    async fn the_guest_card_is_shown_only_when_set_up() {
        let dir = std::env::temp_dir().join(format!("homepot-guest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let st = ServiceState::new_for_test(bus, Arc::new(crate::config::Config::default()), dir);
        while rx.try_recv().is_ok() {} // whatever the services said while starting
        assert!(show_guest_wifi(&st).contains("not set up"));
        assert!(matches!(rx.try_recv(), Ok(Event::Toast(t)) if t.contains("not set up")));
    }
}
