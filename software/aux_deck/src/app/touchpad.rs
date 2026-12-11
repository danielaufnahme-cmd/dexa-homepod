//! Touchpad and mouse buttons: Slint pointer events plus raw winit multi-touch points (see touch.rs).

use crate::ctl::Controller;
use crate::gesture::{Out, Pad, Surface};
use crate::keys::{BTN_LEFT, BTN_RIGHT};
use crate::touch::{PadCall, Phase, Router};
use crate::MainWindow;
use slint::winit_030::WinitWindowAccessor;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

/// Connects the touchpad bar, the full-screen pad, the mouse buttons and scroll mode to the two gesture pads.
pub(super) fn wire_touchpad(
    ui: &MainWindow,
    ctl: &Rc<RefCell<Controller>>,
    pads: &Rc<RefCell<[Pad; 2]>>,
    now: impl Fn() -> u64 + Copy + 'static,
) {
    let router = Rc::new(RefCell::new(Router::new()));
    let (ctl_b, pads_s) = (ctl.clone(), pads.clone());
    let (ctl_p, pads_p, router_p, weak) = (ctl.clone(), pads.clone(), router.clone(), ui.as_weak());
    let apply = Rc::new(move |calls: Vec<PadCall>, ui: Option<&MainWindow>| {
        let mut pads = pads_p.borrow_mut();
        let t = now();
        let mut outs: Vec<Out> = Vec::new();
        for call in calls {
            match call {
                PadCall::Down { source, id, x, y } => {
                    let pad = &mut pads[source.min(1)];
                    if source == 1 {
                        if let Some(ui) = ui {
                            pad.set_surface(Surface::Full {
                                width: ui.window().size().width as f32 / ui.window().scale_factor(),
                            });
                        }
                    }
                    pad.down(id, x, y, t);
                }
                PadCall::Move { source, id, x, y } => {
                    outs.extend(pads[source.min(1)].moved(id, x, y, t))
                }
                PadCall::Up { source, id, x } => outs.extend(pads[source.min(1)].up(id, x, t)),
            }
        }
        ctl_p.borrow_mut().pad(&outs);
    });
    let apply_ev = apply.clone();
    ui.on_pad_event(move |kind, source, x, y| {
        let ui = weak.upgrade();
        let calls = router_p
            .borrow_mut()
            .pointer(kind, (source as usize).min(1), x, y);
        apply_ev(calls, ui.as_ref());
    });
    // Raw touch points. The hook only observes (Propagate): Slint still handles the buttons and keys itself.
    // UNVERIFIED on hardware: that the Pi's touch controller reports several winit `Touch` ids under MangoWC.
    let weak = ui.as_weak();
    ui.window().on_winit_window_event(move |window, ev| {
        use slint::winit_030::{
            winit::event::{TouchPhase, WindowEvent},
            EventResult,
        };
        let scale = window.scale_factor().max(0.1);
        let calls = match ev {
            WindowEvent::Touch(t) => {
                let phase = match t.phase {
                    TouchPhase::Started => Phase::Start,
                    TouchPhase::Moved => Phase::Move,
                    TouchPhase::Ended | TouchPhase::Cancelled => Phase::End,
                };
                router.borrow_mut().raw(
                    phase,
                    t.id,
                    t.location.x as f32 / scale,
                    t.location.y as f32 / scale,
                )
            }
            WindowEvent::Focused(false) => router.borrow_mut().reset(),
            _ => Vec::new(),
        };
        if !calls.is_empty() {
            let ui = weak.upgrade();
            apply(calls, ui.as_ref());
        }
        EventResult::Propagate
    });
    ui.on_mouse_button(move |which, down| {
        ctl_b
            .borrow_mut()
            .button(if which == 0 { BTN_LEFT } else { BTN_RIGHT }, down)
    });
    ui.on_scroll_mode_changed(move |on| pads_s.borrow_mut()[0].set_scroll_mode(on));
}
