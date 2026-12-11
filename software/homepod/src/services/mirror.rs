//! The camera mirror switch: whether it is on, and turning it on or off.

use std::sync::Arc;

use super::*;

pub(super) static MIRROR_ON: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Is the camera mirror on right now?
pub fn mirror_on() -> bool {
    MIRROR_ON.load(std::sync::atomic::Ordering::Relaxed)
}

/// #12 Mirror: ask the camera for 10 fps frames while it is on and tell the UI where they are.
pub fn set_mirror(st: &Arc<ServiceState>, on: bool, rt: &tokio::runtime::Handle) {
    use std::sync::atomic::Ordering;
    let was = MIRROR_ON.swap(on, Ordering::Relaxed);
    st.bus.emit(crate::bus::Event::Mirror {
        on,
        frame_path: st.vision.live_frame_path().to_string_lossy().into_owned(),
    });
    if on {
        st.bus.emit(crate::bus::Event::WakeScreen);
    }
    if on && !was {
        // The request file only counts while it is fresh: keep touching it.
        let st = st.clone();
        rt.spawn(async move {
            while MIRROR_ON.load(Ordering::Relaxed) {
                st.vision.request("live");
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
        });
    }
}
