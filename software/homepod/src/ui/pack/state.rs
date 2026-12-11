//! `PackState`: the state of the pack screens. It has no bus or tokio dependency, so the real UI, the simulator and the tests share it.

use slint::ComponentHandle;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use slint::{ModelRc, VecModel};

use crate::bus::UiPrefs;
use crate::ui::{MainWindow, MeetingAction, Pack, TouchMark};

use super::meetings::MEETING_BANNER_TIME;
use super::prefs::{apply_prefs, pref_with};

pub(super) const MIRROR_POLL: Duration = Duration::from_millis(100);

/// No touch for this long on the plain home screen starts the photo frame.
pub const SLIDESHOW_IDLE: Duration = Duration::from_secs(60);

thread_local! {
    static PACK_REF: RefCell<Option<Rc<RefCell<PackState>>>> = const { RefCell::new(None) };
}

pub(super) fn with_pack(f: impl FnOnce(&mut PackState)) {
    PACK_REF.with(|cell| {
        if let Some(rc) = cell.borrow().as_ref() {
            if let Ok(mut st) = rc.try_borrow_mut() {
                f(&mut st);
            }
        }
    });
}

pub struct PackState {
    pub prefs: UiPrefs,
    /// Physical screen size: slideshow photos and mirror frames are decoded to exactly this.
    pub screen_px: (u32, u32),
    pub idle_after: Duration,

    pub(super) photos: Vec<String>,
    pub(super) last_activity: Instant,
    pub(super) slide_idx: usize,
    pub(super) slide_gen: u64,
    pub(super) slide_loading: bool,
    pub(super) slide_changed: Instant,

    pub(super) mirror_on: bool,
    pub(super) mirror_path: String,
    pub(super) mirror_stamp: Option<(Option<SystemTime>, u64)>,
    pub(super) mirror_busy: Arc<AtomicBool>,
    pub(super) mirror_gen: u64,
    pub(super) mirror_timer: slint::Timer,

    pub(super) touch_marks: Rc<VecModel<TouchMark>>,
    pub(super) touch_step: usize,

    /// How long the "Summary Ready" banner stays (shortened by the tests).
    pub meeting_banner_time: Duration,
    pub(super) meeting_banner_id: String,
    pub(super) meeting_banner_timer: slint::Timer,
    /// The meeting shown in the summary overlay, and its action item rows.
    pub(super) meeting_id: String,
    pub(super) meeting_actions: Rc<VecModel<MeetingAction>>,
    /// (meeting id, action index) of every reminder added since start, so a reopened summary
    /// still shows "Added".
    pub(super) meeting_added: HashSet<(String, usize)>,
    /// The "Ask" tab: questions and answers per meeting id (this session only), shown for the open one.
    pub(super) meeting_qa: std::collections::HashMap<String, Vec<super::ask::QaEntry>>,
    pub(super) meeting_qa_model: Rc<VecModel<crate::ui::MeetingQaUi>>,
}

impl PackState {
    pub fn new(screen_px: (u32, u32)) -> Rc<RefCell<Self>> {
        let now = Instant::now();
        Rc::new(RefCell::new(Self {
            prefs: UiPrefs::default(),
            screen_px,
            idle_after: SLIDESHOW_IDLE,
            photos: Vec::new(),
            last_activity: now,
            slide_idx: 0,
            slide_gen: 0,
            slide_loading: false,
            slide_changed: now,
            mirror_on: false,
            mirror_path: String::new(),
            mirror_stamp: None,
            mirror_busy: Arc::new(AtomicBool::new(false)),
            mirror_gen: 0,
            mirror_timer: slint::Timer::default(),
            touch_marks: Rc::new(VecModel::default()),
            touch_step: 0,
            meeting_banner_time: MEETING_BANNER_TIME,
            meeting_banner_id: String::new(),
            meeting_banner_timer: slint::Timer::default(),
            meeting_id: String::new(),
            meeting_actions: Rc::new(VecModel::default()),
            meeting_added: HashSet::new(),
            meeting_qa: Default::default(),
            meeting_qa_model: Rc::new(VecModel::default()),
        }))
    }

    /// Make this state reachable from timers and decoder threads of the current (UI) thread, and
    /// hand its models to the window.
    pub fn install(rc: &Rc<RefCell<Self>>, w: &MainWindow) {
        PACK_REF.with(|cell| *cell.borrow_mut() = Some(rc.clone()));
        let st = rc.borrow();
        let pack = w.global::<Pack>();
        pack.set_touch_marks(ModelRc::from(st.touch_marks.clone()));
        apply_prefs(w, &st.prefs);
    }

    pub fn uninstall() {
        PACK_REF.with(|cell| *cell.borrow_mut() = None);
    }

    // ---- preferences ----

    pub fn set_prefs(&mut self, w: &MainWindow, prefs: UiPrefs) {
        apply_prefs(w, &prefs);
        self.prefs = prefs;
    }

    /// Apply one preference right away (the service confirms it with `Event::UiPrefs`).
    pub fn set_pref_local(&mut self, w: &MainWindow, key: &str, value: &str) -> bool {
        match pref_with(&self.prefs, key, value) {
            Some(p) => {
                self.set_prefs(w, p);
                true
            }
            None => false,
        }
    }

    /// A touch on the home screen: the photo frame waits a full idle period again.
    pub fn note_activity(&mut self, now: Instant) {
        self.last_activity = now;
    }
}
