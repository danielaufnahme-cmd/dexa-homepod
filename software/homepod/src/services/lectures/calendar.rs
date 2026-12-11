//! Calendar half: announcements found in notes become calendar proposals.

use super::*;

/// Read the calendar, remember the exams, fire the prep packs that came due. Quiet when the calendar is not set up.
pub(super) async fn refresh_calendar(st: &Arc<ServiceState>) {
    let svc = &st.lectures;
    *svc.last_calendar.lock().unwrap() = Some(Instant::now());
    let cal: crate::services::calendar::CalendarConfig = st.config.section("calendar");
    let today = chrono::Local::now().date_naive();
    if !cal.username.is_empty() {
        // The calendar reader gives the coming week; exams further away stay as remembered.
        match crate::services::calendar::fetch_events(
            &st.config,
            crate::services::calendar::CalendarRange::Days(30),
        )
        .await
        {
            Ok(events) => {
                let known = svc.known_subjects();
                let fresh: Vec<ExamRec> = events
                    .iter()
                    .filter(|e| ex::is_exam_event(&e.summary))
                    .filter_map(|e| {
                        let subject = ex::match_subject(&e.summary, &e.description, &known)?;
                        Some(ExamRec {
                            uid: e.uid.clone(),
                            title: e.summary.clone(),
                            subject,
                            date: e.start.date_naive().format("%Y-%m-%d").to_string(),
                        })
                    })
                    .collect();
                let mut s = svc.state.lock().unwrap();
                s.exams = ex::merge_exams(&s.exams, fresh, today);
            }
            Err(e) => tracing::info!("lectures: calendar not read: {e:#}"),
        }
    }
    let fired = {
        let mut s = svc.state.lock().unwrap();
        let State {
            exams,
            stages_done,
            stage_due,
            ..
        } = &mut *s;
        let exams_now = ex::merge_exams(exams, Vec::new(), today);
        *exams = exams_now.clone();
        let fired = ex::advance_stages(&exams_now, stages_done, stage_due, today);
        svc.save_state(&s);
        fired
    };
    for (uid, stage) in fired {
        if let Some(b) = svc.bundles().into_iter().find(|b| b.uid == uid) {
            st.bus.emit(Event::Toast(
                format!(
                    "Prep pack ready: {}",
                    ex::bundle_label(&b.subject, b.days_left, b.lectures).replace(" — ", ", ")
                ) + &format!(" ({stage}-day pack)"),
            ));
        }
    }
    svc.emit_all(st);
}

pub(super) async fn add_to_calendar(st: &Arc<ServiceState>, id: &str, add: bool) {
    let svc = &st.lectures;
    let proposal = {
        let mut s = svc.state.lock().unwrap();
        let p = s
            .proposals
            .iter()
            .position(|p| p.id == id)
            .map(|i| s.proposals.remove(i));
        svc.save_state(&s);
        p
    };
    if let (true, Some(p)) = (add, proposal) {
        if p.date.is_empty() {
            st.bus.emit(Event::Toast(format!(
                "No date was announced for \"{}\"",
                p.title
            )));
        } else {
            let title = if p.title.to_lowercase().contains(&p.subject.to_lowercase()) {
                p.title.clone()
            } else {
                format!("{} {}: {}", p.subject, p.kind, p.title)
            };
            match crate::services::calendar::create_event(
                &st.config,
                &title,
                &p.date,
                None,
                "",
                "Added from class notes",
            )
            .await
            {
                Ok(_) => {
                    st.bus
                        .emit(Event::Toast(format!("Added to the calendar: {title}")));
                    refresh_calendar(st).await;
                }
                Err(e) => {
                    tracing::warn!("lectures: calendar add failed: {e:#}");
                    st.bus
                        .emit(Event::Toast("The calendar could not be reached".into()));
                }
            }
        }
    }
    svc.emit_all(st);
}
