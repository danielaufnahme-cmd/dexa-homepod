//! Lecture notes on disk: subject folders, note list, note text and the "Confused Here" marker.

use super::*;

impl LectureService {
    /// Subject folders of the study folder.
    pub fn subjects(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.study_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.'))
            .collect();
        v.sort();
        v
    }

    pub(super) fn known_subjects(&self) -> Vec<String> {
        let mut v = self.subjects();
        for s in &self.slots {
            if !v.iter().any(|k| k.eq_ignore_ascii_case(&s.subject)) {
                v.push(s.subject.clone());
            }
        }
        v
    }

    pub(super) fn read_cornell(&self, rel: &str) -> Option<Cornell> {
        let (dir, file) = safe_rel(rel)?;
        let json = self
            .study_dir
            .join(&dir)
            .join(file.trim_end_matches(".md"))
            .with_extension("json");
        serde_json::from_slice(&std::fs::read(json).ok()?).ok()
    }

    /// Every saved Cornell note, newest first.
    pub fn notes(&self) -> Vec<NoteBrief> {
        let mut out = Vec::new();
        for dir in self.subjects() {
            for e in std::fs::read_dir(self.study_dir.join(&dir))
                .into_iter()
                .flatten()
                .flatten()
            {
                let file = e.file_name().to_string_lossy().into_owned();
                if !file.ends_with(".md") || file.starts_with("cheatsheet_") {
                    continue;
                }
                let rel = format!("{dir}/{file}");
                let c = self.read_cornell(&rel);
                let date = c
                    .as_ref()
                    .map(|c| c.date.clone())
                    .filter(|d| !d.is_empty())
                    .unwrap_or_else(|| file.chars().take(10).collect());
                out.push(NoteBrief {
                    topic: c
                        .as_ref()
                        .map(|c| c.topic.clone())
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| file.trim_end_matches(".md").to_owned()),
                    exam_hints: c.as_ref().map_or(0, |c| c.exam_hints.len() as u32),
                    subject: dir.clone(),
                    date,
                    path: rel,
                });
            }
        }
        out.sort_by(|a, b| b.date.cmp(&a.date).then(b.path.cmp(&a.path)));
        out
    }

    /// Markdown of a note by its path below the study folder (`Physics/2026-12-09_kirchhoff.md`); `None` for unsafe paths.
    pub fn note_markdown(&self, rel_path: &str) -> Option<String> {
        let (dir, file) = safe_rel(rel_path)?;
        std::fs::read_to_string(self.study_dir.join(dir).join(file)).ok()
    }

    // ---- live state

    /// Drop a "Confused Here" marker. `None` (and nothing saved) when no class is being recorded.
    pub fn add_marker(&self) -> Option<u64> {
        let mut live = self.live.lock().unwrap();
        let l = live.as_mut()?;
        let t = l.started.elapsed().as_secs();
        l.markers.push(t);
        if let Some(mut m) = self.meta(&l.id) {
            m.markers = l.markers.clone();
            let _ = self.save_meta(&m);
        }
        Some(t)
    }
}
