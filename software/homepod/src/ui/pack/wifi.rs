//! The Wi-Fi setup card.

use crate::bus::WifiSetupInfo;
use crate::ui::{MainWindow, Pack};
use slint::ComponentHandle;

use super::images::load_image_file;

pub fn apply_wifi(w: &MainWindow, info: &WifiSetupInfo) {
    let pack = w.global::<Pack>();
    pack.set_wifi_ssid(info.ssid.clone().into());
    pack.set_wifi_password(info.password.clone().into());
    pack.set_wifi_url(info.url.clone().into());
    if info.active {
        match load_image_file(&info.qr_path) {
            Some(img) => {
                pack.set_wifi_qr(img);
                pack.set_wifi_has_qr(true);
            }
            None => {
                if !info.qr_path.is_empty() {
                    tracing::warn!("Wi-Fi QR picture {} could not be loaded", info.qr_path);
                }
                pack.set_wifi_has_qr(false);
            }
        }
    }
    pack.set_wifi_active(info.active);
}
