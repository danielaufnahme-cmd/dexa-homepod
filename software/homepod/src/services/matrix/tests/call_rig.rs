//! Fakes and helpers for the call tests: fake media, fake brain and a rig that wires them to a bot.

use super::{mock_server, FakeHost};

use super::*;

pub(super) type MediaEnds = (
    tokio::sync::mpsc::UnboundedReceiver<MediaCtl>,
    tokio::sync::mpsc::UnboundedSender<MediaEvent>,
);

#[derive(Default)]
pub(super) struct FakeMedia {
    pub(super) ends: Mutex<Vec<MediaEnds>>,
    pub(super) started: AtomicUsize,
}

impl MediaFactory for FakeMedia {
    fn start(&self, p: MediaParams) -> Fut<Result<MediaLink>> {
        self.started.fetch_add(1, Ordering::SeqCst);
        let (ctl, ctl_rx) = tokio::sync::mpsc::unbounded_channel();
        let (ev_tx, events) = tokio::sync::mpsc::unbounded_channel();
        self.ends.lock().unwrap().push((ctl_rx, ev_tx));
        assert!(p.offer_sdp.contains("m=audio"));
        Box::pin(async move {
            Ok(MediaLink {
                answer_sdp: "ANSWER-SDP".into(),
                local_candidates: vec![
                    "candidate:1 1 udp 2122260223 127.0.0.1 5000 typ host".into()
                ],
                ctl,
                events,
            })
        })
    }
}

#[derive(Default)]
pub(super) struct FakeBrain {
    pub(super) heard: Mutex<VecDeque<String>>,
    pub(super) replies: AtomicUsize,
}

impl CallBrain for FakeBrain {
    fn transcribe(&self, _pcm: Vec<i16>) -> Fut<Result<String>> {
        let t = self.heard.lock().unwrap().pop_front().unwrap_or_default();
        Box::pin(async move { Ok(t) })
    }
    fn reply(&self, text: String, sentences: tokio::sync::mpsc::Sender<String>) -> Fut<Result<()>> {
        self.replies.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let _ = sentences.send(format!("You said {text}.")).await;
            Ok(())
        })
    }
    fn synth(&self, text: String) -> Fut<Result<(u32, Vec<i16>)>> {
        Box::pin(async move { Ok((24_000, vec![1000; text.len() * 10])) })
    }
}

pub(super) struct CallRig {
    pub(super) m: Arc<Matrix>,
    pub(super) log: Arc<Mutex<Vec<(String, String)>>>,
    pub(super) media: Arc<FakeMedia>,
    pub(super) brain: Arc<FakeBrain>,
    pub(super) bus_rx: tokio::sync::broadcast::Receiver<Event>,
    pub(super) dir: PathBuf,
}

pub(super) async fn call_rig(name: &str, limits: CallLimits) -> CallRig {
    let (base, log) = mock_server().await;
    let dir = std::env::temp_dir().join(format!("homepod-matrix-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let media = Arc::new(FakeMedia::default());
    let brain = Arc::new(FakeBrain::default());
    let b2 = brain.clone();
    let deps = CallDeps {
        media: media.clone(),
        brain: Box::new(move || b2.clone() as Arc<dyn CallBrain>),
        limits,
        host_ips: None,
        vad_threshold: 450.0,
    };
    let cfg = MatrixConfig {
        owner: "@me:x".into(),
        user_id: "@dexa:x".into(),
        ..MatrixConfig::default()
    };
    let bus = Bus::new();
    let bus_rx = bus.subscribe();
    let host = Arc::new(FakeHost {
        asked: AtomicUsize::new(0),
        restarts: AtomicUsize::new(0),
    });
    let m = Matrix::new(
        cfg,
        "tok_secret".into(),
        None,
        host,
        Arc::new(LaterQueue::new_in(&dir)),
        bus,
        &dir.join("state"),
        base,
        Some(deps),
    );
    CallRig {
        m: Arc::new(m),
        log,
        media,
        brain,
        bus_rx,
        dir,
    }
}

pub(super) fn long_limits() -> CallLimits {
    CallLimits {
        answer: Duration::from_secs(5),
        connect: Duration::from_secs(20),
        no_media: Duration::from_secs(30),
        max_call: Duration::from_secs(600),
        listen_cap: Duration::from_secs(600),
    }
}

pub(super) async fn until(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for: {what}");
}

pub(super) fn sent(log: &Arc<Mutex<Vec<(String, String)>>>, kind: &str) -> Vec<Value> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|(l, _)| l.contains(&format!("/send/{kind}/")))
        .filter_map(|(_, b)| serde_json::from_str(b).ok())
        .collect()
}

pub(super) fn signal(call_id: &str, kind: CallSignalKind) -> CallSignal {
    CallSignal {
        room: "!r:x".into(),
        sender: "@me:x".into(),
        call_id: call_id.into(),
        party_id: Some("PHONE1".into()),
        kind,
    }
}

pub(super) fn drain_bus(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> Vec<Event> {
    let mut v = Vec::new();
    while let Ok(e) = rx.try_recv() {
        v.push(e);
    }
    v
}
