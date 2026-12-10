//! System tray icon (StatusNotifierItem via `ksni`). If it cannot start, the
//! app continues without it.

use std::sync::Arc;

use ksni::TrayMethods;

/// Callback run from the tray's thread.
pub type Action = Arc<dyn Fn() + Send + Sync>;

/// The tray icon and its menu.
pub struct DexaTray {
    toggle: Action,
    quit: Action,
}

impl ksni::Tray for DexaTray {
    fn id(&self) -> String {
        "dexa-companion".into()
    }
    fn title(&self) -> String {
        "Dexa companion".into()
    }
    fn icon_name(&self) -> String {
        "audio-speakers".into()
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        (self.toggle)();
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        vec![
            StandardItem {
                label: "Show / hide window".into(),
                activate: Box::new(|t: &mut Self| (t.toggle)()),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|t: &mut Self| (t.quit)()),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Start the tray; the returned handle must be kept alive.
pub async fn start(toggle: Action, quit: Action) -> Result<ksni::Handle<DexaTray>, String> {
    DexaTray { toggle, quit }
        .spawn()
        .await
        .map_err(|e| e.to_string())
}
