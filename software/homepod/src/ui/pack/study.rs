//! The flashcard quiz card.

use crate::bus::StudyCardView;
use crate::ui::{MainWindow, Pack};
use slint::ComponentHandle;

/// Flashcard quiz overlay: `None` closes it.
pub fn apply_study(w: &MainWindow, card: Option<&StudyCardView>) {
    let pack = w.global::<Pack>();
    match card {
        Some(c) => {
            pack.set_study_deck(c.deck.clone().into());
            pack.set_study_question(c.question.clone().into());
            pack.set_study_answer(c.answer.clone().into());
            pack.set_study_revealed(c.revealed);
            pack.set_study_feedback(c.feedback.clone().into());
            pack.set_study_grade(c.grade.clone().into());
            pack.set_study_position(
                if c.total > 0 {
                    format!("{} / {}", c.position, c.total)
                } else {
                    String::new()
                }
                .into(),
            );
            pack.set_study_open(true);
        }
        None => {
            pack.set_study_open(false);
            pack.set_study_deck("".into());
            pack.set_study_question("".into());
            pack.set_study_answer("".into());
            pack.set_study_revealed(false);
            pack.set_study_feedback("".into());
            pack.set_study_grade("".into());
            pack.set_study_position("".into());
        }
    }
}
