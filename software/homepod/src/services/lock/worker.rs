//! The lock's background task: follows faces, touches and commands, and ticks the idle timer.

use super::service::{now_ms, LockConfig, LockService, PinResult, GLOBAL};
use crate::bus::{Command, Event};
use crate::services::ServiceState;
use std::sync::Arc;
use std::time::Duration;

/// Start the lock: restores state, then follows faces, touches and its commands.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let cfg: LockConfig = st.config.section("lock");
    let svc = Arc::new(LockService::new_in(st.bus.clone(), &st.data_dir, &cfg));
    let _ = GLOBAL.set(svc.clone());
    let svc = GLOBAL.get().cloned().unwrap_or(svc);
    svc.emit();
    let mut events = st.bus.subscribe();
    let mut cmds = st.bus.subscribe_commands();
    rt.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                _ = tick.tick() => svc.tick(now_ms()),
                ev = events.recv() => match ev {
                    Ok(Event::FaceRecognized { name, known }) => svc.on_face(&name, known, now_ms()),
                    Ok(Event::Heard { partial: false, .. }) => svc.touch(now_ms()),
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                },
                c = cmds.recv() => match c {
                    Ok(Command::LockNow) => {
                        if let Err(e) = svc.lock_now(now_ms()) {
                            st.bus.emit(Event::Toast(e.to_string()));
                        }
                    }
                    Ok(Command::UnlockPin(pin)) => {
                        let msg = match svc.unlock_pin(pin.as_str(), now_ms()) {
                            PinResult::Ok => None,
                            PinResult::Wrong { tries_left } => Some(format!("Wrong PIN ({tries_left} tries left)")),
                            PinResult::LockedOut { secs } => Some(format!("Too many tries. Wait {secs} s")),
                            PinResult::BadFormat => Some("A PIN is 4 digits".to_owned()),
                            PinResult::NoPin => None,
                        };
                        if let Some(m) = msg {
                            st.bus.emit(Event::Toast(m));
                        }
                    }
                    Ok(Command::SetGuestMode(on)) => svc.set_guest(on, now_ms()),
                    Ok(Command::Touched) | Ok(Command::Button(..)) => svc.touch(now_ms()),
                    Ok(Command::UiReady) => svc.emit(),
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                },
            }
        }
    });
}
