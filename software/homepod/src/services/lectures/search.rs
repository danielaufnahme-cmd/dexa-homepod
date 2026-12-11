//! Search over saved notes, the view models for the Tools page and the change events.

use super::*;

impl LectureService {
    /// "Ask My Classes": keyword search over every saved note.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let tokens = nt::query_tokens(query);
        if tokens.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut hits: Vec<SearchHit> = self
            .notes()
            .into_iter()
            .filter_map(|n| {
                let md = self.note_markdown(&n.path)?;
                let score = nt::score_note(
                    &tokens,
                    &md.to_lowercase(),
                    &format!("{} {}", n.topic, n.subject).to_lowercase(),
                );
                (score > 0).then(|| SearchHit {
                    snippet: nt::snippet_for(&md, &tokens),
                    note: n,
                    score,
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.cmp(&a.score).then(b.note.date.cmp(&a.note.date)));
        hits.truncate(limit);
        hits
    }

    pub fn view(&self) -> LectureView {
        let live = self.live.lock().unwrap();
        let (total, done) = (
            self.total_chunks.load(Ordering::Relaxed),
            self.done_chunks.load(Ordering::Relaxed),
        );
        match live.as_ref() {
            Some(l) => LectureView {
                recording: true,
                processing: self.processing.load(Ordering::Relaxed),
                elapsed_s: l.started.elapsed().as_secs(),
                subject: l.subject.clone(),
                markers: l.markers.len() as u32,
                chunks_done: done,
                chunks_total: total,
            },
            None => LectureView {
                processing: self.processing.load(Ordering::Relaxed),
                chunks_done: done,
                chunks_total: total,
                ..Default::default()
            },
        }
    }

    pub fn overview(&self) -> StudyOverview {
        let st = self.state.lock().unwrap();
        let notes = self.notes();
        StudyOverview {
            bundles: ex::build_bundles(
                &st.exams,
                &notes,
                &st.stage_due,
                chrono::Local::now().date_naive(),
            ),
            notes: notes.into_iter().take(30).collect(),
            proposals: st.proposals.clone(),
            subjects: self.subjects(),
            balance: self.balance.lock().unwrap().clone(),
        }
    }

    pub fn emit(&self) {
        self.bus.emit(Event::Lecture(self.view()));
        self.bus.emit(Event::StudyOverview(self.overview()));
    }

    /// Fresh minutes per subject from the Study Hub, then [`emit`](Self::emit).
    pub(super) fn emit_all(&self, st: &ServiceState) {
        *self.balance.lock().unwrap() = st.hub.balance_minutes();
        self.emit();
    }
}
