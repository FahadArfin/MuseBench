//! One encrypted checkpoint for the active editor. Only explicit actions restore or dismiss.
use super::*;
use musebench_platform::ordinary_profile::WorkRichRecovery;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::TryLockError;

type Ticket = Option<Arc<Mutex<WorkRichRecovery>>>;
const UNAVAILABLE: &str = "Recovery is unavailable. Save the block before closing.";
const READY: &str = "Local recovery is ready. Save to create a document revision.";
const PENDING: &str = "Changes pending local recovery…";
const DEFERRED: &str = "Recovery was deferred. Finish editing and refresh the recovery copy, or save the block.";
const STORE_BUSY: &str = "Local recovery is unavailable. Close other recovery sessions and try again.";
const CHECKPOINT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(650);
const MAX_BUSY_RETRIES: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice { Check, Restore, Dismiss, Leave, Offline, Retry, Discard }

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Phase {
    #[default]
    Checking,
    Failed,
    Matching,
    Other,
    Editing,
}

#[derive(Default)]
pub(super) struct Recovery {
    phase: Phase,
    pub(super) status: &'static str,
    ticket: Ticket,
    timer: Option<Task<()>>,
    sequence: Arc<AtomicU64>,
    dirty: bool,
    paused: bool,
}

impl Recovery {
    pub(super) fn editing(&self) -> bool { self.phase == Phase::Editing }

    fn defer(&mut self) { self.status = DEFERRED; }

    fn retry_available(&self) -> bool { self.status != PENDING && self.status != READY }

    pub(super) fn stop(&mut self) -> Ticket {
        self.timer = None;
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.dirty = false;
        self.ticket.clone()
    }
}

impl Drop for Recovery {
    fn drop(&mut self) { self.stop(); }
}

// Do not wait for a checkpoint ticket while holding the library owner.
fn recovery_lock<T>(lock: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, &'static str> {
    lock.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => STORE_BUSY,
        TryLockError::Poisoned(_) => UNAVAILABLE,
    })
}

pub(super) fn clear(ticket: &Ticket, library: &OrdinaryWorkLibrary) -> Result<(), &'static str> {
    if let Some(session) = ticket {
        recovery_lock(session)?.clear(library)?;
    }
    Ok(())
}

impl TextEditor {
    pub(super) fn schedule_recovery(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let Some(ticket) = self.recovery.ticket.clone() else { return };
        if !self.recovery.editing() || self.recovery.paused { return; }
        self.recovery.dirty = true;
        // The first edit starts a fixed checkpoint interval. Subsequent edits
        // cannot push that deadline out, and a captured edit never supersedes
        // changes arriving while its durable write is in progress.
        if self.recovery.timer.is_some() { return; }
        let seq = self.recovery.sequence.clone();
        let version = seq.load(Ordering::SeqCst);
        let field = self.text.entity_id();
        self.recovery.status = PENDING;
        self.recovery.timer = Some(cx.spawn_in(window, async move |view, cx| {
            let mut busy_retries = 0;
            loop {
                cx.background_executor().timer(CHECKPOINT_INTERVAL).await;
                let Ok(Some(capture)) = view.update_in(cx, |v, window, cx| {
                    if seq.load(Ordering::SeqCst) != version { return None; }
                    let Some(Editor::Text(editor)) = v.work.objects.as_mut()?.rich.as_mut() else { return None };
                    if editor.text.entity_id() != field { return None; }
                    if v.work.fenced {
                        return Some(Err(UNAVAILABLE));
                    }
                    if v.work.busy || editor.composing(window, cx) || editor.sync(cx).is_err() {
                        return Some(Err(STORE_BUSY));
                    }
                    editor.recovery.dirty = false;
                    Some(Ok((v.work.owner.clone(), editor.draft.clone(),
                        editor.label.read(cx).value().to_string(), editor.url.read(cx).value().to_string())))
                }) else { return };
                let result = match capture {
                    Ok((owner, draft, label, url)) => {
                        let live = seq.clone();
                        let ticket = ticket.clone();
                        cx.background_executor().spawn(async move {
                            // Take the same owner lock as save/discard before
                            // checking the epoch. A late worker cannot recreate
                            // a cleared checkpoint. Contention gets a new
                            // snapshot instead of writing obsolete draft data.
                            let owner = owner.try_lock().map_err(|error| match error {
                                TryLockError::WouldBlock => STORE_BUSY,
                                TryLockError::Poisoned(_) => UNAVAILABLE,
                            })?;
                            if live.load(Ordering::SeqCst) != version { return Err(UNAVAILABLE); }
                            let library = owner.as_ref().ok_or(UNAVAILABLE)?;
                            let mut session = recovery_lock(&ticket)?;
                            session.checkpoint(library, &draft, &label, &url)
                        }).await
                    }
                    Err(message) => Err(message),
                };
                if result == Err(STORE_BUSY) {
                    busy_retries += 1;
                } else {
                    busy_retries = 0;
                }
                let Ok(again) = view.update_in(cx, |v, _, cx| {
                    let Some(Editor::Text(editor)) = v.work.objects.as_mut().and_then(|p| p.rich.as_mut()) else { return false };
                    if editor.text.entity_id() != field || seq.load(Ordering::SeqCst) != version { return false; }
                    let recovery = &mut editor.recovery;
                    let again = match result {
                        Ok(written) => {
                            recovery.status = if recovery.dirty { PENDING } else if written {
                                "Encrypted recovery copy updated. Save to create a revision."
                            } else { READY };
                            recovery.dirty
                        }
                        Err(STORE_BUSY) => {
                            recovery.dirty = true;
                            if busy_retries < MAX_BUSY_RETRIES {
                                recovery.status = PENDING;
                                true
                            } else {
                                recovery.defer();
                                false
                            }
                        }
                        Err(message) => {
                            recovery.status = message;
                            recovery.dirty = true;
                            // A changed, unverifiable or uncertain saved copy
                            // requires explicit review. Never replace the
                            // reviewed ticket automatically after such an error.
                            recovery.paused = matches!(message,
                                "The saved document or recovery copy changed. Reopen the original block."
                                | "The local recovery copy could not be verified. It has been left untouched."
                                | "Recovery could not be confirmed. Save your draft before closing."
                                | UNAVAILABLE);
                            false
                        }
                    };
                    if !again { recovery.timer = None; }
                    cx.notify();
                    again
                }) else { return };
                if !again { return; }
            }
        }));
    }

    pub(super) fn recovery_action(
        view: &mut OrdinaryStartupView, choice: Choice, window: &mut Window, cx: &mut Context<OrdinaryStartupView>,
    ) {
        let work = &mut view.work;
        let Some(panel) = work.objects.as_mut() else { return };
        let Some(Editor::Text(editor)) = panel.rich.as_mut() else { return };
        let phase = editor.recovery.phase;
        match choice {
            Choice::Leave if matches!(phase, Phase::Matching | Phase::Other | Phase::Failed) => {
                panel.rich = None;
                cx.notify();
                return;
            }
            Choice::Offline if matches!(phase, Phase::Other | Phase::Failed) => {
                editor.recovery.ticket = None;
                editor.recovery.phase = Phase::Editing;
                editor.recovery.status = "Editing without recovery. Save before closing.";
                editor.text.update(cx, |f, cx| f.focus(window, cx));
                cx.notify();
                return;
            }
            Choice::Retry if phase == Phase::Editing && !work.fenced => {
                editor.recovery.paused = false;
                editor.schedule_recovery(window, cx);
                cx.notify();
                return;
            }
            Choice::Check if matches!(phase, Phase::Checking | Phase::Failed) => (),
            Choice::Restore if phase == Phase::Matching => (),
            Choice::Dismiss if matches!(phase, Phase::Matching | Phase::Other) => (),
            Choice::Discard if phase == Phase::Editing => (),
            _ => return,
        }
        if work.fenced && choice != Choice::Discard { return; }
        let ticket = editor.recovery.stop();
        let field = editor.text.entity_id();
        let item = editor.item.clone();
        let revision = editor.revision;
        let block = editor.draft.id().to_owned();
        let owner = work.owner.clone();
        let generation = work.generation;
        work.busy = true;
        let job = cx.background_executor().spawn(async move {
            let slot = recovery_lock(&owner)?;
            let library = slot.as_ref().ok_or(UNAVAILABLE)?;
            let mut ticket = ticket;
            let mut restored = None;
            let mut phase = Phase::Editing;
            match choice {
                Choice::Check => {
                    let session = library.review_rich_recovery(&item, revision, &block)?;
                    if session.occupied() {
                        phase = if session.other_source() { Phase::Other } else { Phase::Matching };
                    }
                    ticket = Some(Arc::new(Mutex::new(session)));
                }
                Choice::Restore => {
                    let session = ticket.as_ref().ok_or(UNAVAILABLE)?.try_lock().map_err(|error| match error { TryLockError::WouldBlock => STORE_BUSY, TryLockError::Poisoned(_) => UNAVAILABLE })?;
                    restored = Some(session.restore(library)?);
                }
                Choice::Discard | Choice::Dismiss => clear(&ticket, library)?,
                _ => return Err(UNAVAILABLE),
            }
            Ok((ticket, phase, restored))
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |v, window, cx| {
                let work = &mut v.work;
                if work.generation != generation { return; }
                work.busy = false;
                cx.notify();
                let Some(panel) = work.objects.as_mut() else { return };
                let Some(Editor::Text(editor)) = panel.rich.as_mut() else { return };
                if editor.text.entity_id() != field { return; }
                match result {
                    Err(_) if choice == Choice::Discard => {
                        work.notice = Some("The editor closed, but the encrypted recovery copy could not be cleared. Review it when you next edit text.".into());
                        panel.rich = None;
                    }
                    Err(message) => {
                        editor.recovery.status = message;
                        if choice == Choice::Check { editor.recovery.phase = Phase::Failed; }
                    }
                    Ok(_) if choice == Choice::Discard => panel.rich = None,
                    Ok((ticket, phase, restored)) => {
                        let mut status = READY;
                        if let Some((draft, label, url)) = restored {
                            let text = draft.text();
                            let fields = [(&editor.text, text.as_str()), (&editor.label, label.as_str()), (&editor.url, url.as_str())];
                            for (input, value) in fields {
                                input.update(cx, |f, cx| f.set_value(value.to_owned(), window, cx));
                            }
                            if fields.iter().any(|(input, value)| input.read(cx).value().as_ref() != *value) {
                                let (old_label, old_url) = editor.draft.source();
                                editor.text.update(cx, |f, cx| f.set_value(editor.draft.text(), window, cx));
                                editor.label.update(cx, |f, cx| f.set_value(old_label.to_owned(), window, cx));
                                editor.url.update(cx, |f, cx| f.set_value(old_url.to_owned(), window, cx));
                                editor.recovery.status = "The editor could not preserve this text. The encrypted copy remains available.";
                                return;
                            }
                            editor.draft = draft;
                            editor.history.clear();
                            status = "Recovery copy restored for review. Save to create a revision.";
                        }
                        editor.recovery.ticket = ticket;
                        editor.recovery.phase = phase;
                        editor.recovery.status = if phase == Phase::Editing { status } else { "" };
                        if phase == Phase::Editing {
                            editor.text.update(cx, |f, cx| {
                                f.focus(window, cx);
                                f.set_selected_range(0..0, cx);
                            });
                        }
                    }
                }
            });
        }).detach();
    }

    pub(super) fn recovery_controls(&self, busy: bool, fenced: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut body = div().flex().flex_col().gap_2().min_w_0();
        let mut row = div().flex().flex_wrap().gap_2();
        let mut button = |id: &'static str, label: &'static str, choice| {
            self.button(id, label, Command::Recovery(choice), busy || fenced && choice != Choice::Leave, cx)
        };
        match self.recovery.phase {
            Phase::Checking => return body.child("Checking for a local recovery copy…"),
            Phase::Matching => {
                body = body.child("An encrypted draft matches this block and saved revision. Restore it for review or permanently dismiss it.");
                row = row.child(button("work.rich.restore", "Restore draft", Choice::Restore))
                    .child(button("work.rich.dismiss", "Dismiss recovery copy", Choice::Dismiss));
            }
            Phase::Other => {
                body = body.child("The recovery copy belongs to a different block or revision. Reopen the original saved block to restore it. For an earlier revision, leave this editor and open Project versions to review and copy retained text. Older-format copies require the original revision to still be available. Deleting the other recovery copy permanently removes it.");
                row = row.child(button("work.rich.offline.other", "Keep it and edit without recovery", Choice::Offline))
                    .child(button("work.rich.dismiss.other", "Delete other recovery copy", Choice::Dismiss));
            }
            Phase::Failed => {
                row = row.child(button("work.rich.check", "Check again", Choice::Check))
                    .child(button("work.rich.offline", "Edit without recovery", Choice::Offline));
            }
            Phase::Editing => {
                if self.recovery.ticket.is_some() && self.recovery.retry_available() {
                    row = row.child(button("work.rich.retry", "Refresh recovery copy", Choice::Retry));
                }
            }
        }
        if !self.recovery.editing() {
            row = row.child(button("work.rich.leave", "Close without changes", Choice::Leave));
        }
        if !self.recovery.status.is_empty() {
            body = body.child(div().id("work.rich.recovery.status").role(Role::Status).child(self.recovery.status));
        }
        body.child(row)
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn work_rich_recovery_deferred_checkpoint_can_be_retried() {
    let mut recovery = Recovery::default();
    recovery.phase = Phase::Editing;
    recovery.status = PENDING;
    assert!(!recovery.retry_available());
    recovery.defer();
    assert!(recovery.editing());
    assert!(recovery.retry_available());
    assert_eq!(recovery.status, DEFERRED);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn rich_recovery_lock_reports_contention_without_waiting() {
    let lock = Mutex::new(7);
    let held = recovery_lock(&lock).unwrap();
    assert_eq!(recovery_lock(&lock).unwrap_err(), STORE_BUSY);
    drop(held);
    assert_eq!(*recovery_lock(&lock).unwrap(), 7);
}
