//! Reopen the reviewed project leaf, or ask Windows for a fresh document selection.
use super::*;
use crate::platform_runtime::chosen::{Choice, Chooser, PreviewFile};

// A result belongs only to the still-live viewer that started the operation.
fn preview_current(closing: bool, live: bool, current: Option<u64>, serial: u64) -> bool {
    !closing && live && current == Some(serial)
}

// A late operation may clear its own busy flags, but must never clear a newer
// viewer's flags or publish into a cancelled viewer.
fn finish_preview_activity(
    closing: bool,
    live: bool,
    current: Option<u64>,
    serial: u64,
    pending: &mut bool,
    refreshing: &mut bool,
) -> bool {
    if current != Some(serial) {
        return false;
    }
    *pending = false;
    *refreshing = false;
    preview_current(closing, live, current, serial)
}

// Waiting for the project owner happens on the background executor. A
// cancelled or expired preview must not remain queued behind another job.
fn lock_preview_owner<'a, T>(
    owner: &'a std::sync::Mutex<T>,
    budget: &Deadline,
) -> Result<std::sync::MutexGuard<'a, T>, &'static str> {
    loop {
        budget.check()?;
        match owner.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(project::STALE),
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(10).min(budget.until.saturating_duration_since(Instant::now())));
            }
        }
    }
}

impl OrdinaryStartupView {
    pub(super) fn refresh_preview(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self
            .document_viewer
            .as_mut()
            .filter(|v| v.text_edit.is_none() && !v.pending && !v.saving && !v.comments.capturing && !v.comments.writing && !v.comments.speech_busy() && !v.comments.has_unsaved_voice())
        else {
            return;
        };
        let Some(old) = view.snapshot.clone() else {
            return;
        };
        if view.project.is_none() {
            self.choose_preview_file(w, cx);
            return;
        }
        let Some((owner, source)) = view
            .project
            .as_ref()
            .and_then(|p| p.owner.clone())
            .zip(old.comment_source.clone())
        else {
            return;
        };
        let serial = view.serial;
        let budget = Deadline::new(view.live.clone()).with_profile(self.saved.profile.clone());
        view.refreshing = true;
        view.pending = true;
        view.notice = "Refreshing preview…".into();
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let owner = lock_preview_owner(&owner, &budget)?;
            budget.check()?;
            owner.verify(budget.until).map_err(|_| project::STALE)?;
            let file = owner.reload_preview(&source, budget.until).map_err(|_| {
                if owner.verify(budget.until).is_err() {
                    project::STALE
                } else {
                    "The original project file could not be reopened."
                }
            })?;
            let next = Snapshot::from_held(file, &budget)?;
            owner.verify(budget.until).map_err(|_| project::STALE)?;
            budget.check()?;
            Ok::<_, &'static str>(Some(next))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.preview_read_finished(serial, result, w, cx);
            });
        })
        .detach();
    }

    pub(super) fn choose_preview_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.document_viewer.as_mut() else {
            return;
        };
        let Ok(mut chooser) = Chooser::<PreviewFile>::open(w, cx) else {
            v.notice = "The Windows document chooser could not open.".into();
            v.pending = false;
            cx.notify();
            return;
        };
        let serial = v.serial;
        let profile = self.saved.profile.clone();
        let live = v.live.clone();
        v.pending = true;
        v.refreshing = v.snapshot.is_some();
        v.notice = "Choose a document to preview.".into();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let mut result = Ok(None);
            loop {
                let step = this.update_in(cx, |this, w, cx| {
                    let current = preview_current(
                        this.closing, live.load(Ordering::Acquire),
                        this.document_viewer.as_ref().map(|v| v.serial), serial,
                    );
                    chooser.poll(current, w, cx)
                });
                match step {
                    Ok(Choice::Selected(file, grant)) => {
                        let budget = Deadline::new(live.clone()).with_profile(profile.clone());
                        result = cx
                            .background_executor()
                            .spawn(async move {
                                budget.check()?;
                                if !grant.is_current() {
                                    return Err("The original selection expired.");
                                }
                                let next = Snapshot::from_held(file, &budget)?;
                                if !grant.is_current() {
                                    return Err("The original selection expired.");
                                }
                                budget.check()?;
                                Ok(Some(next))
                            })
                            .await;
                        chooser.finish();
                    }
                    Ok(Choice::Closed) | Err(_) => break,
                    Ok(Choice::Cancelled) if chooser.failed() => {
                        result = Err("The selected file could not be verified.");
                    }
                    Ok(Choice::Pending | Choice::Cancelled) => {}
                }
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
            }
            let _ = this.update_in(cx, |this, w, cx| {
                this.preview_read_finished(serial, result, w, cx);
            });
        })
        .detach();
    }

    fn preview_read_finished(
        &mut self,
        serial: u64,
        result: Result<Option<Snapshot>, &'static str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = self.document_viewer.as_mut().filter(|v| v.serial == serial) else {
            return;
        };
        // A cancelled read still releases its own busy flags. A superseded
        // read cannot touch the replacement viewer or its focus.
        if !finish_preview_activity(
            self.closing,
            v.live.load(Ordering::Acquire),
            Some(v.serial),
            serial,
            &mut v.pending,
            &mut v.refreshing,
        ) {
            cx.notify();
            return;
        }
        v.focus.focus(w, cx);
        match result {
            Ok(Some(next)) => {
                if v.snapshot.is_some() {
                    // The old controller must settle before the new file can
                    // replace its owner. A failed cleanup retains the old view.
                    if !html_view::retire(v,cx) { cx.notify(); return; }
                    // Invalidate work and native surfaces associated with the previous bytes.
                    v.live.store(false, Ordering::Release);
                    v.live = Arc::new(AtomicBool::new(true));
                    v.serial = NEXT_DOCUMENT_VIEW.fetch_add(1, Ordering::Relaxed);
                    v.picture = None;
                    v.comments = comments::Comments::new(w, cx);
                    v.pdf_text = pdf_tools::Tools::new(w, cx);
                }
                v.snapshot = Some(Arc::new(next));
                v.show_source = false;
                v.slide_text = false;
                self.show_document_page(0, 2, cx);
            }
            Ok(None) if v.snapshot.is_none() => self.close_document(w, cx),
            Ok(None) => {
                v.notice.clear();
                cx.notify();
            }
            Err(reason) => {
                if reason == project::STALE {
                    if let Some(browser) = v.project.as_mut() {
                        browser.invalidate();
                    }
                    if !html_view::retire(v,cx) { cx.notify(); return; }
                    v.picture = None;
                    v.raster = None;
                    v.snapshot = None;
                    v.comments = comments::Comments::new(w, cx);
                    v.pdf_text = pdf_tools::Tools::new(w, cx);
                }
                v.notice = reason.into();
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{finish_preview_activity, preview_current};

    #[::core::prelude::v1::test]
    fn preview_owner_wait_honors_cancel_and_deadline() {
        use super::{lock_preview_owner, Deadline};
        use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
        use std::time::Instant;
        let owner = Mutex::new(());
        let _held = owner.lock().unwrap();
        let live = Arc::new(AtomicBool::new(true));
        let mut budget = Deadline::new(live.clone());
        budget.until = Instant::now();
        assert!(lock_preview_owner(&owner, &budget).is_err());
        budget = Deadline::new(live.clone());
        live.store(false, Ordering::Release);
        assert!(lock_preview_owner(&owner, &budget).is_err());
    }


    #[::core::prelude::v1::test]
    fn late_preview_results_are_rejected_after_close_cancel_or_replacement() {
        let serial = 41;
        assert!(preview_current(false, true, Some(serial), serial));
        // An invalidated live token rejects work before the viewer disappears.
        assert!(!preview_current(false, false, Some(serial), serial));
        assert!(!preview_current(true, true, Some(serial), serial));
        assert!(!preview_current(false, true, None, serial));
        // A newly opened viewer cannot receive the previous viewer's result.
        assert!(!preview_current(false, true, Some(serial + 1), serial));
        assert!(!preview_current(false, false, Some(serial + 1), serial));
    }
    #[::core::prelude::v1::test]
    fn cancelled_preview_keeps_snapshot_and_releases_only_its_own_busy_flags() {
        let mut snapshot = Some("original");
        let (mut pending, mut refreshing) = (true, true);
        let may_publish = finish_preview_activity(
            false, false, Some(41), 41, &mut pending, &mut refreshing,
        );
        if may_publish {
            snapshot = Some("late selection");
        }
        assert_eq!(snapshot, Some("original"));
        assert!(!pending && !refreshing);
    }

    #[::core::prelude::v1::test]
    fn superseded_preview_cannot_publish_or_clear_new_selection_activity() {
        let mut snapshot = Some("new selection");
        let (mut pending, mut refreshing) = (true, true);
        let may_publish = finish_preview_activity(
            false, true, Some(42), 41, &mut pending, &mut refreshing,
        );
        if may_publish {
            snapshot = Some("old selection");
        }
        assert_eq!(snapshot, Some("new selection"));
        assert!(pending && refreshing);
        assert!(!finish_preview_activity(
            true, true, Some(42), 42, &mut pending, &mut refreshing,
        ));
        assert!(!pending && !refreshing);
        assert!(finish_preview_activity(
            false, true, Some(42), 42, &mut pending, &mut refreshing,
        ));
    }

}
