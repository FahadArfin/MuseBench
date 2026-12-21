use super::*;
use musebench_platform::ordinary_profile::{WorkImagePromptDraft, WorkImagePromptRecovery};
use sha2::{Digest, Sha256};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Fingerprint {
    prompt: [u8; 32],
    size: &'static str,
    reference: Option<(String, String)>,
}

impl Fingerprint {
    pub(super) fn prompt(text: &str) -> [u8; 32] { Sha256::digest(text.as_bytes()).into() }

    pub(super) fn new(prompt: [u8; 32], size: &'static str, reference: Option<&Reference>) -> Self {
        Self { prompt, size, reference: reference.map(|r| (r.id.clone(), r.hash.clone())) }
    }
}

struct Draft {
    prompt: String,
    size: &'static str,
    reference: Option<Reference>,
}

impl Draft {
    fn fingerprint(&self) -> Fingerprint {
        Fingerprint::new(Fingerprint::prompt(&self.prompt), self.size, self.reference.as_ref())
    }

    fn target(&self) -> Option<(&str, &str)> {
        self.reference.as_ref().map(|r| (r.id.as_str(), r.hash.as_str()))
    }
}

#[derive(Default)]
pub(super) struct State {
    ticket: Option<WorkImagePromptRecovery>,
    reviewed: Option<Draft>,
    pub(super) saved: Option<Fingerprint>,
    pub(super) reviewing: bool,
    confirm_clear: bool,
    unavailable_review: bool,
    prompt_only: Option<(String, &'static str, String, String)>,
    earlier_copy_available: bool,
    message: Option<String>,
}

#[derive(Clone, Copy)]
enum Step { Review, Save, Replace, Restore, RestorePromptOnly, CopyCurrent, CopyEarlier, Clear }

enum Done {
    Reviewed(Option<Draft>, bool, bool, Option<(String, &'static str, String, String)>),
    Saved(Draft),
    Restored(Draft),
    Copy(String),
    Cleared,
}

fn read_draft(
    library: &mut OrdinaryWorkLibrary,
    ticket: &WorkImagePromptRecovery,
    item: &str,
    revision: u64,
) -> Result<Draft, &'static str> {
    let WorkImagePromptDraft { prompt, size, reference } = ticket.restore(library)?;
    let size = SIZES.into_iter().find(|value| *value == size)
        .ok_or("The protected image draft has an unavailable output size.")?;
    let reference = if let Some((id, hash)) = reference {
        let rows = library.list_managed_assets(item, revision)
            .map_err(|_| "The protected reference image could not be verified.")?;
        let mut matching = rows.into_iter().filter(|row| row.id == id && row.hash == hash
            && !row.missing && row.media_type == "image/png" && row.bytes <= 20 * 1024 * 1024);
        let row = matching.next().filter(|_| matching.next().is_none())
            .ok_or("The protected reference image changed. Copy the prompt or review the asset again.")?;
        Some(Reference { id: row.id, hash: row.hash, name: row.name, bytes: row.bytes })
    } else { None };
    Ok(Draft { prompt, size, reference })
}

// Keep the original reference identity in the review token, even though the
// restored editor will explicitly discard it. The ticket checks protected data.
fn read_prompt_only(library: &mut OrdinaryWorkLibrary, ticket: &WorkImagePromptRecovery) -> Option<(String, &'static str, String, String)> {
    let WorkImagePromptDraft { prompt, size, reference } = ticket.restore_without_reference_check(library).ok()?;
    let size = SIZES.into_iter().find(|value| *value == size)?;
    let (id, hash) = reference?;
    Some((prompt, size, id, hash))
}

fn unavailable_review_message(prompt_only_available: bool) -> &'static str {
    if prompt_only_available {
        "The reference could not be verified. Review the prompt below to restore it without the reference, or copy it."
    } else {
        "The saved source or reference could not be verified. Try copying the protected prompt or reopen the original source and review again."
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn unavailable_reference_guidance_matches_available_recovery() {
    assert!(unavailable_review_message(true).contains("restore it without the reference"));
    assert!(!unavailable_review_message(false).contains("restore it without the reference"));
    assert!(unavailable_review_message(false).contains("reopen the original source"));
}

fn prompt_only_matches(expected: Option<&(String, &'static str, String, String)>, actual: &(String, &'static str, String, String)) -> bool {
    expected == Some(actual)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn prompt_only_recovery_rejects_changed_protected_fields() {
    let original = ("prompt".to_owned(), SIZES[0], "asset".to_owned(), "hash".to_owned());
    assert!(prompt_only_matches(Some(&original), &original));
    assert!(!prompt_only_matches(None, &original));
    let mut changed = original.clone();
    changed.0.push('!');
    assert!(!prompt_only_matches(Some(&original), &changed));
    changed = original.clone();
    changed.1 = SIZES[1];
    assert!(!prompt_only_matches(Some(&original), &changed));
    changed = original.clone();
    changed.2.push('!');
    assert!(!prompt_only_matches(Some(&original), &changed));
    changed = original.clone();
    changed.3.push('!');
    assert!(!prompt_only_matches(Some(&original), &changed));
}

fn perform(v: &mut OrdinaryStartupView, token: &Arc<()>, step: Step, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
    if !allowed(v, w) { return; }
    if !v.work.image_job.as_ref().is_some_and(|p| p.matches(&v.work) && Arc::ptr_eq(token, &p.token)) { return; }
    let Some(panel) = v.work.image_job.as_mut() else { return };
    if panel.discard_review || panel.prompt.update(cx, |p, cx| p.marked_text_range(w, cx).is_some()) { return; }
    let draft = Draft {
        prompt: panel.prompt.read(cx).value().to_string(),
        size: panel.size,
        reference: panel.reference.clone(),
    };
    panel.prompt_digest = Fingerprint::prompt(&draft.prompt);
    panel.prompt_dirty = !draft.prompt.is_empty();
    if matches!(step, Step::Save | Step::Replace) && !panel.has_local_draft() { return; }
    let state = &mut panel.recovery;
    match step {
        Step::Save | Step::Replace if panel.sent && panel.confirmed_saved => return,
        Step::Replace if !state.reviewing || state.reviewed.is_none() => return,
        Step::Restore if !state.reviewing || state.reviewed.is_none()
            || panel.sent || panel.prompt_dirty || panel.reference.is_some() || panel.size != SIZES[0] => return,
        Step::RestorePromptOnly if !state.reviewing || state.prompt_only.is_none()
            || panel.sent || panel.prompt_dirty || panel.reference.is_some() || panel.size != SIZES[0] => return,
        Step::CopyEarlier if !state.reviewing || !state.earlier_copy_available || !state.ticket.as_ref().is_some_and(WorkImagePromptRecovery::other_source) => return,
        Step::CopyCurrent if !state.reviewing || !state.ticket.as_ref().is_some_and(|t| t.occupied() && !t.other_source()) => return,
        Step::Clear if !state.reviewing || !state.confirm_clear
            || !state.ticket.as_ref().is_some_and(WorkImagePromptRecovery::occupied) => return,
        _ => {}
    }
    // Recovery never preserves an approved provider request. A restored prompt
    // must be reviewed and confirmed separately before any provider operation.
    panel.review = None;
    panel.token = Arc::new(());
    let identity = panel.token.clone();
    let generation = v.work.generation;
    let owner = v.work.owner.clone();
    let item = panel.item.clone();
    let revision = panel.revision;
    let mut ticket = state.ticket.take();
    let expected = state.reviewed.as_ref().map(Draft::fingerprint);
    let expected_prompt_only = state.prompt_only.clone();
    state.message = Some("Checking the protected local image draft…".into());
    state.confirm_clear = false;
    v.work.busy = true;
    let worker = cx.background_executor().spawn(async move {
        let outcome = (|| {
            let mut guard = owner.try_lock().map_err(|error| match error {
                std::sync::TryLockError::WouldBlock => "The local Work library is busy. Review the draft again.",
                std::sync::TryLockError::Poisoned(_) => "The local Work library is unavailable.",
            })?;
            let library = guard.as_mut().ok_or("Reopen the same saved Work revision.")?;
            match step {
                Step::Review => {
                    ticket = Some(library.review_image_prompt_recovery(&item, revision)?);
                }
                Step::Save if ticket.is_none() => {
                    ticket = Some(library.review_image_prompt_recovery(&item, revision)?);
                }
                _ => {}
            }
            let current = ticket.as_mut().ok_or("Review the protected draft first.")?;
            match step {
                Step::Review => {
                    let reviewed = if current.occupied() && !current.other_source() {
                        match read_draft(library, current, &item, revision) {
                            Ok(draft) => Some(draft),
                            Err(_) => return Ok(Done::Reviewed(None, true, false, read_prompt_only(library, current))),
                        }
                    } else { None };
                    let earlier = current.other_source() && current.earlier_copy_available(library);
                    Ok(Done::Reviewed(reviewed, false, earlier, None))
                }
                Step::Save if current.occupied() => {
                    // A save from an unreviewed editor may not silently replace
                    // another checkpoint, even if its source revision matches.
                    if current.other_source() { return Ok(Done::Reviewed(None, false, current.earlier_copy_available(library), None)); }
                    match read_draft(library, current, &item, revision) {
                        Ok(saved) if saved.fingerprint() == draft.fingerprint() => Ok(Done::Saved(saved)),
                        Ok(saved) => Ok(Done::Reviewed(Some(saved), false, false, None)),
                        Err(_) => Ok(Done::Reviewed(None, true, false, read_prompt_only(library, current))),
                    }
                }
                Step::Save | Step::Replace => {
                    if matches!(step, Step::Replace) && (current.other_source()
                        || Some(read_draft(library, current, &item, revision)?.fingerprint()) != expected)
                    {
                        return Err("The saved draft changed. Inspect it again before replacing it.");
                    }
                    current.checkpoint(library, &draft.prompt, draft.size, draft.target())?;
                    let saved = read_draft(library, current, &item, revision)?;
                    if saved.fingerprint() != draft.fingerprint() {
                        return Err("The saved draft could not be confirmed. Keep or copy your local prompt.");
                    }
                    Ok(Done::Saved(saved))
                }
                Step::Restore => {
                    let restored = read_draft(library, current, &item, revision)?;
                    if Some(restored.fingerprint()) != expected {
                        return Err("The saved draft changed. Review it again before restoring.");
                    }
                    Ok(Done::Restored(restored))
                }
                Step::RestorePromptOnly => {
                    let (prompt, size, id, hash) = read_prompt_only(library, current)
                        .ok_or("The protected draft changed. Review it again before restoring.")?;
                    let actual = (prompt, size, id, hash);
                    if !prompt_only_matches(expected_prompt_only.as_ref(), &actual) {
                        return Err("The protected draft changed. Review it again before restoring.");
                    }
                    Ok(Done::Restored(Draft { prompt: actual.0, size: actual.1, reference: None }))
                }
                Step::CopyCurrent => Ok(Done::Copy(current.prompt_for_copy(library)?)),
                Step::CopyEarlier => Ok(Done::Copy(current.earlier_text_for_copy(library)?)),
                Step::Clear => {
                    if current.other_source() { current.discard_other(library)?; }
                    else {
                        if current.occupied() && expected.is_some()
                            && Some(read_draft(library, current, &item, revision)?.fingerprint()) != expected
                        {
                            return Err("The protected draft changed. Review it again before clearing.");
                        }
                        current.clear(library)?;
                    }
                    Ok(Done::Cleared)
                }
            }
        })();
        (ticket, outcome)
    });
    cx.spawn_in(w, async move |view, cx| {
        let (ticket, outcome) = worker.await;
        let _ = view.update_in(cx, |v, w, cx| {
            if v.work.generation != generation { return; }
            v.work.busy = false;
            if !v.work.image_job.as_ref().is_some_and(|p| p.matches(&v.work) && Arc::ptr_eq(&identity, &p.token)) {
                cx.notify();
                return;
            }
            let Some(panel) = v.work.image_job.as_mut() else { return };
            let state = &mut panel.recovery;
            state.ticket = ticket;
            state.message = match outcome {
                Ok(Done::Reviewed(draft, unavailable, earlier, prompt_only)) => {
                    state.prompt_only = prompt_only;
                    state.saved = draft.as_ref().map(Draft::fingerprint);
                    state.reviewed = draft;
                    state.reviewing = true;
                    state.unavailable_review = unavailable;
                    state.earlier_copy_available = earlier;
                    Some(if unavailable {
                        unavailable_review_message(state.prompt_only.is_some())
                    } else if state.ticket.as_ref().is_some_and(WorkImagePromptRecovery::other_source) {
                        if earlier { "An earlier protected prompt from this item is available for copy only." }
                        else { "A protected draft belongs to another saved source. Copy is unavailable here; reopen its original source or review again." }
                    } else if state.reviewed.is_some() {
                        "Review the stored local draft. It carries no provider authorization."
                    } else { "No protected image draft was found." }.into())
                }
                Ok(Done::Saved(saved)) => {
                    state.saved = Some(saved.fingerprint());
                    state.reviewed = None;
                    state.reviewing = false;
                    Some("Protected image draft saved and verified. You can leave Work and review it later.".into())
                }
                Ok(Done::Restored(restored)) => {
                    // Prompt-only recovery differs from the still-protected original.
                    state.saved = if matches!(step, Step::RestorePromptOnly) { None } else { Some(restored.fingerprint()) };
                    state.prompt_only = None;
                    state.reviewed = None;
                    state.reviewing = false;
                    panel.prompt_digest = Fingerprint::prompt(&restored.prompt);
                    panel.prompt_dirty = !restored.prompt.is_empty();
                    panel.size = restored.size;
                    panel.reference = restored.reference;
                    panel.prompt.update(cx, |input, cx| input.set_value(restored.prompt, w, cx));
                    Some("Restored the protected draft into the local editor. No provider request was sent.".into())
                }
                Ok(Done::Copy(text)) => {
                    if w.is_visible() && w.is_window_active() && !crate::ordinary_startup_view::native_composition() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        Some(if matches!(step, Step::CopyEarlier) {
                            "Earlier protected prompt copied. Its reference and provider state were not restored."
                        } else {
                            "Protected prompt copied. Its reference and provider state were not restored."
                        }.into())
                    } else {
                        Some("Window focus changed. Copy the protected prompt again when you return.".into())
                    }
                }
                Ok(Done::Cleared) => {
                    state.saved = None;
                    state.reviewed = None;
                    state.reviewing = false;
                    Some("Protected copy cleared. Current local editor content and the provider journal remain unaffected.".into())
                }
                Err(message) => {
                    // A failed compare-and-swap tells us nothing about current
                    // durable state. Protect the local editor until reverified.
                    state.saved = None;
                    state.ticket = None;
                    state.reviewed = None;
                    state.reviewing = false;
                    Some(message.into())
                }
            };
            cx.notify();
        });
    }).detach();
    cx.notify();
}

pub(super) fn controls(panel: &Panel, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Stateful<Div> {
    let state = &panel.recovery;
    let mut group = div().id("work.image.draft.recovery").role(Role::Group)
        .aria_label("Protected image draft").flex().flex_col().gap_1();
    if let Some(message) = &state.message {
        group = group.child(div().id("work.image.draft.status").role(Role::Status).child(message.clone()));
    }
    let action = |id: &'static str, text: &'static str, step: Step, disabled: bool, cx: &mut Context<OrdinaryStartupView>| {
        let token = panel.token.clone();
        Button::new(id).label(text).on_activate(busy || disabled,
            cx.listener(move |v, _, w, cx| perform(v, &token, step, w, cx)))
    };
    if state.reviewing {
        let token = panel.token.clone();
        group = group.child("Saved image prompt · local protected storage");
        if let Some(draft) = &state.reviewed {
            group = group.child(div().id("work.image.draft.reviewed.prompt").role(Role::Group)
                    .aria_label("Protected prompt").max_h(px(140.)).overflow_y_scroll().child(draft.prompt.clone()))
                .child(format!("Output {} · 1 PNG", draft.size))
                .children(draft.reference.as_ref().map(|r| format!("Reference: {} · {} bytes", r.name, r.bytes)));
            if !state.confirm_clear && panel.has_local_draft() {
                group = group.child(div().id("work.image.draft.replacement.prompt").role(Role::Group)
                    .aria_label("Current local prompt proposed for replacement").max_h(px(120.)).overflow_y_scroll()
                    .child(panel.prompt.read(cx).value().to_string()))
                    .child(format!("Current output {} · 1 PNG", panel.size))
                    .children(panel.reference.as_ref().map(|r| format!("Current reference: {} · {} bytes", r.name, r.bytes)));
            }
            if !state.confirm_clear {
                group = group.child(action("work.image.draft.copy-current", "Copy protected prompt", Step::CopyCurrent,
                    draft.prompt.is_empty(), cx))
                    .child(action("work.image.draft.restore", "Restore protected draft", Step::Restore,
                    panel.sent || panel.prompt_dirty || panel.reference.is_some() || panel.size != SIZES[0], cx))
                    .child(action("work.image.draft.replace", "Replace protected draft with current prompt", Step::Replace,
                        !panel.has_local_draft(), cx));
            }
        } else if state.unavailable_review {
            group = group.child(unavailable_review_message(state.prompt_only.is_some()));
            if let Some((prompt, size, _, _)) = &state.prompt_only {
                group = group.child(div().id("work.image.draft.prompt-only.review").role(Role::Group)
                    .aria_label("Protected prompt without reference").max_h(px(140.)).overflow_y_scroll().child(prompt.clone()))
                    .child(format!("Output {} - original reference will be removed from the editor", size))
                    .child(action("work.image.draft.restore-prompt-only", "Restore prompt and remove reference", Step::RestorePromptOnly,
                        state.confirm_clear || panel.sent || panel.prompt_dirty || panel.reference.is_some() || panel.size != SIZES[0], cx));
            }
            group = group
                .child(action("work.image.draft.copy-current", "Copy protected prompt", Step::CopyCurrent, state.confirm_clear, cx));
        } else if state.ticket.as_ref().is_some_and(WorkImagePromptRecovery::other_source) && state.earlier_copy_available {
            group = group.child("This copy belongs to another saved source. Only its prompt can be copied.")
                .child(action("work.image.draft.copy-earlier", "Copy earlier protected prompt", Step::CopyEarlier, state.confirm_clear, cx));
        } else if state.ticket.as_ref().is_some_and(WorkImagePromptRecovery::other_source) {
            group = group.child("Copy is unavailable for this source. Reopen the original saved source or review again.");
        } else {
            group = group.child("No protected image draft.");
        }
        if state.ticket.as_ref().is_some_and(WorkImagePromptRecovery::occupied) {
            if state.confirm_clear {
                group = group.child("Clear this reviewed protected copy? Current editor text and submitted provider jobs remain unchanged.")
                    .child(action("work.image.draft.confirm-clear", "Confirm clear protected draft", Step::Clear, false, cx));
            } else {
                let clear_token = token.clone();
                group = group.child(Button::new("work.image.draft.clear").label("Review clearing protected draft")
                    .on_activate(busy, cx.listener(move |v, _, _, cx| {
                        if v.work.busy { return; }
                        if let Some(p) = v.work.image_job.as_mut().filter(|p| Arc::ptr_eq(&p.token, &clear_token) && p.recovery.reviewing) {
                            p.recovery.confirm_clear = true;
                            p.token = Arc::new(());
                            cx.notify();
                        }
                    })));
            }
        }
        return group.child(Button::new("work.image.draft.close-review").label("Return to image editor")
            .on_activate(busy, cx.listener(move |v, _, _, cx| {
                if v.work.busy { return; }
                if let Some(p) = v.work.image_job.as_mut().filter(|p| Arc::ptr_eq(&p.token, &token) && p.recovery.reviewing) {
                    p.recovery.reviewing = false;
                    p.recovery.reviewed = None;
                    p.recovery.confirm_clear = false;
                    p.token = Arc::new(());
                    cx.notify();
                }
            })));
    }
    if panel.has_local_draft() && !panel.has_unsent_draft() {
        group = group.child("Current draft matches the verified protected copy.");
    }
    group.child(action("work.image.draft.save", "Save protected draft", Step::Save,
        !panel.has_local_draft(), cx))
        .child(action("work.image.draft.review", "Review protected draft", Step::Review, false, cx))
}
