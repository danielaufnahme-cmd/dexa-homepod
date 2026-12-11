//! Sample rows for the screenshot set and the web panel when there is no device.

use super::model::{blank_items, summary, Item, SelfTestView, Status};

/// Rows for the screenshot set and the web panel when there is no device: a made-up mix of every state.
pub fn demo_view() -> SelfTestView {
    let mut items = blank_items();
    let set = |items: &mut Vec<Item>, id: &str, s: Status, d: &str| {
        if let Some(i) = items.iter_mut().find(|i| i.id == id) {
            i.status = s;
            i.detail = d.into();
        }
    };
    set(&mut items, "touch", Status::Ok, "6 taps registered");
    set(&mut items, "btn_power", Status::Ok, "press detected");
    set(&mut items, "btn_mute", Status::Ok, "press detected");
    set(&mut items, "btn_mode", Status::Waiting, "press it");
    set(&mut items, "btn_action", Status::Waiting, "press it");
    set(&mut items, "knob_turn", Status::Ok, "turn detected");
    set(
        &mut items,
        "knob_press",
        Status::Timeout,
        "not operated within 60 s",
    );
    set(&mut items, "mic", Status::Ok, "level -38 dBFS");
    set(&mut items, "speaker", Status::NotTested, "");
    set(
        &mut items,
        "radar",
        Status::Failed,
        "no data from the radar serial port",
    );
    set(
        &mut items,
        "camera",
        Status::Ok,
        "frame received (1640x1232)",
    );
    set(&mut items, "battery", Status::Ok, "12.31 V, -0.42 A, 78 %");
    set(
        &mut items,
        "thermal",
        Status::Ok,
        "52 \u{b0}C, fan 2400 rpm",
    );
    set(
        &mut items,
        "storage",
        Status::Ok,
        "NVMe mounted, 212 GB free",
    );
    set(
        &mut items,
        "network",
        Status::Ok,
        "Ethernet down, Wi-Fi up, Tailscale up",
    );
    SelfTestView {
        summary: summary(&items),
        items,
        running: false,
        mic_db: Some(-38.0),
    }
}
