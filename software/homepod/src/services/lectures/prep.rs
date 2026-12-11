//! Class prep pack and the master cheat sheet merged from all lecture notes.

use super::*;

/// Prep pack of an exam as Markdown (linked notes, 🔥 hints, formulas, mistake journal entries). Opening it clears the "due" flag.
pub async fn prep_pack(st: &Arc<ServiceState>, uid: &str) -> Result<String> {
    let svc = &st.lectures;
    let mat = svc
        .bundle_material(uid)
        .context("That exam is not on the calendar any more")?;
    let mistakes = st.hub.mistakes_for(&mat.bundle.subject);
    let md = ex::prep_pack_markdown(
        &mat.bundle.title,
        &mat.bundle.subject,
        &mat.bundle.date,
        mat.bundle.days_left,
        mat.bundle.prep_stage,
        &mat.notes,
        &mat.exam_hints,
        &mat.formulas,
        &mistakes,
    );
    {
        let mut s = svc.state.lock().unwrap();
        if s.stage_due.remove(uid).is_some() {
            svc.save_state(&s);
        }
    }
    svc.emit_all(st);
    Ok(md)
}

/// One-page master cheat sheet of an exam: written, pinned to the cheat-sheet slide and synced to the PC.
pub async fn master_cheat_sheet(st: &Arc<ServiceState>, uid: &str) -> Result<String> {
    let svc = &st.lectures;
    let mat = svc
        .bundle_material(uid)
        .context("That exam is not on the calendar any more")?;
    anyhow::ensure!(
        !mat.notes.is_empty(),
        "No classes are linked to this exam yet"
    );
    let b = &mat.bundle;
    let summaries: Vec<String> = mat
        .notes
        .iter()
        .filter_map(|(n, _)| svc.read_cornell(&n.path))
        .map(|c| format!("{}: {}", c.topic, c.summary))
        .collect();
    let prompt = ex::cheat_prompt(
        &b.title,
        &b.subject,
        &summaries,
        &mat.exam_hints,
        &mat.formulas,
    );
    let md = match ask_llm(st, ex::CHEAT_SYSTEM, &prompt, 1800).await {
        Ok(a) if !a.offline && !a.text.trim().is_empty() => nt::sanitize_text(a.text.trim()),
        _ => ex::cheat_fallback(&b.title, &b.subject, &mat.exam_hints, &mat.formulas),
    };
    let slug = nt::slugify(&b.title, 40);
    let dir = svc.study_dir.join(&b.subject);
    write_atomic(&dir.join(format!("cheatsheet_{slug}.md")), md.as_bytes())?;
    // The bedside slide lists the files of its own folder.
    match crate::services::slides::save_cheatsheet(
        &st.slides.cheat_dir(),
        &format!("{}-cheatsheet-{slug}.md", b.subject),
        md.as_bytes(),
    ) {
        Ok(_) => st.slides.emit_cheatsheets(),
        Err(e) => tracing::warn!("lectures: cheat sheet not pinned: {e:#}"),
    }
    sync_to_pc(&md);
    st.bus
        .emit(Event::Toast(format!("Cheat sheet ready: {}", b.title)));
    Ok(md)
}

/// Send a note to the Linux PC when the link is up (best effort).
pub(super) fn sync_to_pc(markdown: &str) {
    if let Some(h) = crate::services::link::hub().filter(|h| h.enabled() && h.connected()) {
        if let Err(e) = h.send_voice_note(markdown) {
            tracing::info!("lectures: not synced to the PC: {e}");
        }
    }
}
