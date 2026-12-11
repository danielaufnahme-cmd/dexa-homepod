//! Tests of the device hand-over: strategy, request file, helper result and the hand-over driver.

use super::super::handover::{
    self, Backend, Handoff, MovieRequest, ResultStatus, Strategy, StrategyInput,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::*;

pub(super) fn req() -> MovieRequest {
    MovieRequest {
        token: "17123".into(),
        issued: 1_700_000_000,
        file: "/var/lib/homepod/Movies/A Movie (2020).mkv".into(),
        start_s: 61.26,
        max_seconds: 600,
        audio_device: String::new(),
        alang: "de".into(),
        slang: String::new(),
    }
}

#[test]
fn strategy_follows_the_machine() {
    let base = StrategyInput {
        device_build: true,
        has_display_session: false,
        custom_hooks: false,
        helper_installed: true,
        device_data_dir: true,
        desktop_lock_open: true,
    };
    assert_eq!(handover::choose(base), Strategy::DesktopSession);
    assert_eq!(
        handover::choose(StrategyInput {
            device_build: false,
            ..base
        }),
        Strategy::Direct,
        "dev PC"
    );
    assert_eq!(
        handover::choose(StrategyInput {
            has_display_session: true,
            ..base
        }),
        Strategy::Direct,
        "already in a Wayland/X session"
    );
    assert_eq!(
        handover::choose(StrategyInput {
            custom_hooks: true,
            ..base
        }),
        Strategy::Direct,
        "the user's own pre_play hand-over"
    );
    assert!(matches!(
        handover::choose(StrategyInput {
            helper_installed: false,
            ..base
        }),
        Strategy::Refused(_)
    ));
    assert!(matches!(
        handover::choose(StrategyInput {
            device_data_dir: false,
            ..base
        }),
        Strategy::Refused(_)
    ));
    assert!(
        matches!(handover::choose(StrategyInput { desktop_lock_open: false, ..base }), Strategy::Refused(t) if t.contains("lock"))
    );
}

#[test]
fn the_request_text_is_exact_and_refuses_unsafe_values() {
    assert_eq!(
        req().render().unwrap(),
        "token=17123\nissued=1700000000\nfile=/var/lib/homepod/Movies/A Movie (2020).mkv\nstart=61.3\nmax_seconds=600\naudio_device=\nalang=de\nslang=\n"
    );
    for bad in [
        MovieRequest {
            file: "relative.mkv".into(),
            ..req()
        },
        MovieRequest {
            file: "/x/a.mkv\nfile=/etc/passwd".into(),
            ..req()
        },
        MovieRequest {
            file: "/x/a.sh".into(),
            ..req()
        },
        MovieRequest {
            token: "a b".into(),
            ..req()
        },
        MovieRequest {
            alang: "de;rm".into(),
            ..req()
        },
        MovieRequest {
            slang: "--x".into(),
            ..req()
        },
        MovieRequest {
            max_seconds: 5,
            ..req()
        },
    ] {
        assert!(bad.render().is_err(), "{bad:?}");
    }
}

#[test]
fn result_files_parse_and_decide_what_the_app_does() {
    let r = handover::parse_result("token=17123\nstatus=ok\nexit=0\nelapsed=300\n").unwrap();
    assert_eq!((r.status, r.elapsed_s), (ResultStatus::Ok, 300));
    assert_eq!(handover::outcome(60.0, &r).position_s, Some(360.0));
    assert!(handover::outcome(60.0, &r).toast.is_none());
    let crashed = handover::parse_result("token=1\nstatus=crashed\nexit=139\nelapsed=4\n").unwrap();
    let o = handover::outcome(0.0, &crashed);
    assert_eq!(
        o.position_s, None,
        "a crash after 4 s is not a watched position"
    );
    assert!(o.toast.unwrap().contains("139"));
    let timeout =
        handover::parse_result("token=1\nstatus=timeout\nexit=124\nelapsed=600\n").unwrap();
    assert_eq!(handover::outcome(0.0, &timeout).position_s, Some(600.0));
    assert!(handover::outcome(0.0, &timeout)
        .toast
        .unwrap()
        .contains("time limit"));
    let failed =
        handover::parse_result("token=unknown\nstatus=failed\nexit=0\nelapsed=0\n").unwrap();
    assert!(handover::outcome(0.0, &failed).toast.is_some());
    for bad in [
        "",
        "status=ok\n",
        "token=1\nstatus=weird\n",
        "token=\nstatus=ok\n",
    ] {
        assert!(handover::parse_result(bad).is_none(), "{bad:?}");
    }
}

#[derive(Default)]
pub(super) struct Fake {
    fail_write: bool,
    fail_launch: bool,
    takes_over_after_polls: Option<usize>,
    polls: AtomicUsize,
    present: AtomicBool,
    launched: AtomicBool,
}
impl Backend for Fake {
    fn write_request(&self, text: &str) -> std::io::Result<()> {
        assert!(text.contains("token=17123"));
        if self.fail_write {
            return Err(std::io::Error::other("disk full"));
        }
        self.present.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn remove_request(&self) {
        self.present.store(false, Ordering::SeqCst);
    }
    fn launch_helper(&self) -> std::io::Result<()> {
        assert!(
            self.present.load(Ordering::SeqCst),
            "the request is on disk before the helper starts"
        );
        self.launched.store(true, Ordering::SeqCst);
        if self.fail_launch {
            Err(std::io::Error::other("sudo: a password is required"))
        } else {
            Ok(())
        }
    }
    fn helper_took_over(&self) -> bool {
        let n = self.polls.fetch_add(1, Ordering::SeqCst) + 1;
        self.takes_over_after_polls.is_some_and(|k| n >= k)
    }
}
pub(super) const WAIT: Duration = Duration::from_millis(120);
pub(super) const POLL: Duration = Duration::from_millis(10);

#[tokio::test]
async fn hand_over_succeeds_when_the_helper_takes_the_screen() {
    let f = Fake {
        takes_over_after_polls: Some(3),
        ..Default::default()
    };
    assert_eq!(
        handover::hand_over(&f, &req(), WAIT, POLL).await,
        Handoff::TookOver
    );
    assert!(f.launched.load(Ordering::SeqCst));
    assert!(
        f.present.load(Ordering::SeqCst),
        "the helper reads and deletes it, not the app"
    );
}

#[tokio::test]
async fn every_failed_hand_over_leaves_the_speaker_ui_in_charge_and_no_request_behind() {
    for f in [
        Fake {
            fail_write: true,
            ..Default::default()
        },
        Fake {
            fail_launch: true,
            ..Default::default()
        },
        Fake::default(),
    ] {
        let h = handover::hand_over(&f, &req(), WAIT, POLL).await;
        assert!(
            matches!(h, Handoff::NotTaken(ref why) if !why.is_empty()),
            "{h:?}"
        );
        assert!(
            !f.present.load(Ordering::SeqCst),
            "a stale request would start a movie later"
        );
    }
    // The helper that never takes over says why.
    let h = handover::hand_over(&Fake::default(), &req(), WAIT, POLL).await;
    assert!(matches!(h, Handoff::NotTaken(why) if why.contains("sudo rule")));
    // A bad request never reaches the disk or the helper.
    let f = Fake::default();
    let bad = MovieRequest {
        file: "x.sh".into(),
        ..req()
    };
    assert!(matches!(
        handover::hand_over(&f, &bad, WAIT, POLL).await,
        Handoff::NotTaken(_)
    ));
    assert!(!f.launched.load(Ordering::SeqCst));
}
