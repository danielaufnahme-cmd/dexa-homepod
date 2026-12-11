//! The pretend backend of the suite: what the services would answer to each command.

use super::*;

use super::content::{ask_answer, carry_view, hub_screen, study_overview, trip_card};

/// The pretend backend of the suite: what the services would answer to one command.
#[derive(Default)]
pub struct SchoolDemo {
    school: SchoolView,
    carry: Option<CarryView>,
    lecture: LectureView,
    overview: Option<StudyOverview>,
    tool: String,
}

impl SchoolDemo {
    fn muted(&self) -> bool {
        (self.school.school_mode || self.lecture.recording) && !self.school.allow_sound
    }

    fn school_event(&mut self) -> Event {
        self.school.audio_muted = self.muted();
        Event::School(self.school.clone())
    }

    pub fn reply(&mut self, cmd: &Command) -> Vec<Event> {
        match cmd {
            Command::SetSchoolMode(on) => {
                self.school.school_mode = *on;
                self.school.manual = *on;
                vec![self.school_event()]
            }
            Command::SetAllowSchoolSound(on) => {
                self.school.allow_sound = *on;
                vec![self.school_event()]
            }
            Command::SetCarryMode(mode) => {
                let view = carry_view(mode);
                self.carry = Some(view.clone());
                vec![Event::Carry(view)]
            }
            Command::CarryAction { action, value } => {
                let c = self.carry.get_or_insert_with(|| carry_view("off"));
                let flip = |b: &mut bool| *b = if value.is_empty() { !*b } else { value == "on" };
                match action.as_str() {
                    "pretrip" => {
                        flip(&mut c.pretrip_charge);
                        c.charge_limit_pct = if c.pretrip_charge { 100 } else { 80 };
                    }
                    "usb" => flip(&mut c.usb_on),
                    "sun_boost" => flip(&mut c.sun_boost),
                    "offline_first" => flip(&mut c.offline_first),
                    "screen_off_audio" => flip(&mut c.screen_off_audio),
                    "hotel_router" => flip(&mut c.hotel_router),
                    "privacy_lock" => flip(&mut c.privacy_lock),
                    "keep_wifi" => flip(&mut c.keep_wifi),
                    "captive" => {
                        c.captive_url = if c.captive_url.is_empty() {
                            "http://login.hotel.example/".into()
                        } else {
                            String::new()
                        }
                    }
                    "monitor" => {
                        c.monitor_choice = value.clone();
                        c.hdmi_connected = true;
                        return vec![Event::MonitorPicker(false), Event::Carry(c.clone())];
                    }
                    "trip_card" => return vec![Event::TripCard(trip_card())],
                    _ => return Vec::new(),
                }
                vec![Event::Carry(c.clone())]
            }
            Command::LectureToggle { subject } => {
                let on = !self.lecture.recording;
                self.lecture = LectureView {
                    recording: on,
                    subject: if subject.is_empty() {
                        "Physics".into()
                    } else {
                        subject.clone()
                    },
                    elapsed_s: if on { 754 } else { 0 },
                    ..Default::default()
                };
                let mut out = vec![Event::Lecture(self.lecture.clone()), self.school_event()];
                if !on {
                    out.push(Event::StudyOverview(
                        self.overview.get_or_insert_with(study_overview).clone(),
                    ));
                }
                out
            }
            Command::LectureConfused => {
                if !self.lecture.recording {
                    return Vec::new();
                }
                self.lecture.markers += 1;
                vec![Event::Lecture(self.lecture.clone())]
            }
            Command::LectureCalendar { id, .. } => {
                let o = self.overview.get_or_insert_with(study_overview);
                o.proposals.retain(|p| &p.id != id);
                vec![Event::StudyOverview(o.clone())]
            }
            Command::HubOpen { tool, .. } => {
                self.tool = tool.clone();
                vec![Event::StudyHub(hub_screen(tool))]
            }
            Command::AskDexa(q) => {
                self.tool = "ask".into();
                vec![Event::StudyHub(ask_answer(q))]
            }
            Command::HubInput(text) => {
                if self.tool == "ask" {
                    return vec![Event::StudyHub(ask_answer(text))];
                }
                let mut screen = hub_screen(&self.tool);
                screen
                    .blocks
                    .push(HubBlock::new("good", format!("You typed: {text}")));
                vec![Event::StudyHub(screen)]
            }
            Command::HubChip(id) => {
                let mut screen = hub_screen(&self.tool);
                screen
                    .blocks
                    .push(HubBlock::new("callout", format!("Chip: {id}")));
                vec![Event::StudyHub(screen)]
            }
            Command::HubClose => vec![Event::StudyHub(HubScreen::default())],
            _ => Vec::new(),
        }
    }
}

thread_local! {
    static SCHOOL_DEMO: RefCell<SchoolDemo> = RefCell::new(SchoolDemo::default());
}

/// One command for the simulator's suite backend.
pub fn school_reply(cmd: &Command) -> Vec<Event> {
    SCHOOL_DEMO.with(|d| d.borrow_mut().reply(cmd))
}

/// The simulator's sender of `school::wire`: every command is answered at once.
pub fn school_sender() -> crate::ui::school::Sender {
    Rc::new(|w, cmd| {
        for ev in school_reply(&cmd) {
            crate::ui::school::apply(w, ev);
        }
    })
}

/// What the services send when the UI starts.
pub fn school_start(w: &MainWindow) {
    for ev in [
        Event::School(SchoolView::default()),
        Event::Carry(carry_view("off")),
        Event::StudyOverview(study_overview()),
    ] {
        crate::ui::school::apply(w, ev);
    }
}

pub(in crate::ui::tools_demo) fn school_reset(w: &MainWindow) {
    reset(w);
    let s = w.global::<crate::ui::School>();
    s.set_hub_open(false);
    s.set_screen_open(false);
    s.set_ask_open(false);
    s.set_kb_open(false);
    s.set_entry_text("".into());
    s.set_carry_open(false);
    s.set_trip_open(false);
    s.set_monitor_picker(false);
    s.set_deep_off_confirm(false);
    s.set_rec_panel(false);
    for ev in [
        Event::School(SchoolView::default()),
        Event::Carry(carry_view("off")),
        Event::Lecture(LectureView::default()),
        Event::PowerCountdown(None),
        Event::StudyOverview(study_overview()),
    ] {
        crate::ui::school::apply(w, ev);
    }
}
