//! Small system tools: USB, hotspot, mixer.

use super::*;

/// What the Carry switch asks for: with Carry off, the default profile ("school" unless Settings says "carry"); with
/// any profile on, "off".
pub fn carry_switch_target(mode: &str, default_profile: &str) -> &'static str {
    match mode {
        "school" | "carry" => "off",
        _ if default_profile == "carry" => "carry",
        _ => "school",
    }
}

impl ToolsUi {
    /// Eject exactly the drive of the tapped row (its partition device), and only if it is listed.
    pub fn usb_eject(&mut self, w: &MainWindow, device: &str) -> Out {
        let t = w.global::<Tools>();
        if !t.get_usb_drives().iter().any(|d| d.device == device) {
            return Out::default();
        }
        t.set_usb_result("".into());
        Out::cmd(Command::UsbEject {
            device: device.to_string(),
        })
    }

    pub(super) fn apply_hotspot(&mut self, w: &MainWindow, h: &HotspotView) {
        let t = w.global::<Tools>();
        t.set_hs_available(h.available);
        t.set_hs_on(h.on);
        t.set_hs_ssid(ss(&h.ssid));
        t.set_hs_clients(h.clients as i32);
        t.set_hs_client_list(model(
            h.client_list
                .iter()
                .map(|c| HsClientUi {
                    ip: ss(&c.ip),
                    mac: ss(&c.mac),
                    name: ss(&c.name),
                })
                .collect(),
        ));
        let tri = |o: Option<bool>| match o {
            Some(true) => 1,
            Some(false) => 0,
            None => -1,
        };
        t.set_hs_adblock(tri(h.adblock));
        t.set_hs_exit(tri(h.exit_node));
        t.set_hs_error(ss(&h.error));
    }

    pub(super) fn apply_mixer(&mut self, w: &MainWindow, m: &MixerView) {
        let t = w.global::<Tools>();
        t.set_mix_pipewire(m.pipewire_available);
        t.set_mix_streams(model(
            m.streams
                .iter()
                .map(|s| MixStreamUi {
                    id: s.id as i32,
                    name: ss(&s.name),
                    volume: s.volume_pct.min(150) as i32,
                    muted: s.muted,
                })
                .collect(),
        ));
        t.set_mix_monitor(m.monitor_available && m.monitor_brightness.is_some());
        t.set_mix_brightness(m.monitor_brightness.unwrap_or(0) as i32);
        t.set_mix_night_available(m.night_light_available);
        t.set_mix_night(m.night_light_on);
        t.set_mix_temp(m.night_light_temp as i32);
        t.set_mix_pc(m.pc_connected);
        t.set_mix_pc_outputs(model(
            m.pc_outputs
                .iter()
                .map(|o| PcOutUi {
                    name: ss(&o.name),
                    percent: o.percent as i32,
                })
                .collect(),
        ));
        t.set_mix_pc_night(m.pc_night_light_on);
        t.set_mix_pc_temp(m.pc_night_light_temp as i32);
    }
}
