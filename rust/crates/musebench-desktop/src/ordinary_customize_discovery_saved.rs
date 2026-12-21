//! A local sign-in is never inspected while listing sources. Each explicit
//! operation gets a private foreground review and a new settings owner.
use super::*;
use musebench_platform::ordinary_profile::DiscoveryGrant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Save(usize),
    Restore(usize),
    Erase,
}

impl Operation {
    fn index(self) -> Option<usize> {
        match self {
            Self::Save(i) | Self::Restore(i) => Some(i),
            Self::Erase => None,
        }
    }
}

pub(super) struct Review {
    id: u64,
    operation: Operation,
    hwnd: isize,
    profile: std::sync::Weak<OrdinaryProfile>,
    guard: PreviewGuard,
    _activation: Subscription,
}

enum Outcome {
    Saved,
    Restored(DiscoveryGrant),
    Erased,
}

fn occupied(grant: Option<&DiscoveryGrant>) -> bool {
    grant.is_some_and(|g| g.active() || g.can_refresh())
}

impl OrdinaryStartupView {
    fn saved_action_available(&self, scope: &Scope, operation: Operation) -> bool {
        let pane = &self.customize.discovery;
        if pane.scope.as_ref() != Some(scope) { return false; }
        let Some(index) = operation.index() else { return true };
        let Some(row) = pane.report.as_ref().and_then(|r| r.rows.get(index)) else { return false };
        if pane.expanded != Some(index) || !pane.filter.includes(row) || !Filter::Remote.includes(row)
            || scope.selection.as_ref().is_none_or(|s| s.task_id.is_none()) {
            return false;
        }
        match operation {
            Operation::Save(_) => self.discovery_grant.as_ref().is_some_and(|g| g.can_save() && g.matches_row(row)),
            Operation::Restore(_) => !occupied(self.discovery_grant.as_ref()),
            Operation::Erase => true,
        }
    }

    pub(super) fn discovery_saved_action(
        &mut self, scope: Scope, operation: Operation, confirm: bool,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(hwnd) = foreground_window(w) else { return };
        if !self.saved_action_available(&scope, operation) { return; }
        self.app_control.suspend_document_frame();
        let pane = &mut self.customize.discovery;
        if !confirm {
            if !matches!(pane.preview.get_mut(),
                Preview::Empty | Preview::Verified { review: None, .. } | Preview::Listed { .. }) {
                return;
            }
            let cancelled = Arc::new(AtomicBool::new(false));
            let stop = cancelled.clone();
            let activation = cx.observe_window_activation(w, move |view, w, cx| {
                if w.is_window_active() && w.is_visible() && foreground_window(w) == Some(hwnd) { return; }
                let pane = &mut view.customize.discovery;
                if !matches!(pane.preview.get_mut(), Preview::Saved(r) if Arc::ptr_eq(&r.guard.0, &stop)) { return; }
                stop.store(true, Ordering::Release);
                if !view.customize.pending {
                    *pane.preview.get_mut() = Preview::Empty;
                    pane.stamp = Arc::new(());
                    pane.notice = "Saved sign-in review closed when this window lost focus.";
                }
                cx.notify();
            });
            static NEXT: AtomicU64 = AtomicU64::new(1);
            *pane.preview.get_mut() = Preview::Saved(Review {
                id: NEXT.fetch_add(1, Ordering::Relaxed),
                operation, hwnd, profile: Arc::downgrade(&self.saved.profile),
                guard: PreviewGuard(cancelled), _activation: activation,
            });
            pane.stamp = Arc::new(());
            pane.notice = "";
            cx.notify();
            return;
        }

        let Preview::Saved(review) = pane.preview.get_mut() else { return };
        if review.operation != operation || review.hwnd != hwnd
            || !review.profile.ptr_eq(&Arc::downgrade(&self.saved.profile))
            || review.guard.0.load(Ordering::Acquire) { return; }
        let cancelled = review.guard.0.clone();
        let stop = cancelled.clone();
        let row = operation.index().and_then(|i| pane.report.as_ref()?.rows.get(i)).cloned();
        let selection = scope.selection.clone();
        let prior = match operation {
            Operation::Save(_) => self.discovery_grant.clone(),
            _ => None,
        };
        let ticket = Arc::new(());
        pane.stamp = ticket.clone();
        self.customize.pending = true;
        let profile = self.saved.profile.clone();
        let until = Instant::now() + Duration::from_secs(20);
        let job = cx.background_executor().spawn(async move {
            let active = || {
                if Instant::now() >= until || !sign_in::foreground(hwnd) {
                    stop.store(true, Ordering::Release);
                }
                !stop.load(Ordering::Acquire)
            };
            if !active() { return Err(ColdComposerError::Stale); }
            if operation == Operation::Erase {
                let owner = SavedCustomize::profile_only(profile, until)?;
                if !active() { return Err(ColdComposerError::Stale); }
                owner.erase_discovery_login(until, &active)?;
                return Ok(Outcome::Erased);
            }
            let selected = selection.ok_or(ColdComposerError::Stale)?;
            let target = row.ok_or(ColdComposerError::Stale)?;
            let owner = SavedCustomize::open(profile, &selected.project_id, selected.task_id.as_deref(), until)?;
            if !active() { return Err(ColdComposerError::Stale); }
            match operation {
                Operation::Save(_) => {
                    let grant = prior.ok_or(ColdComposerError::Stale)?;
                    owner.save_discovery_login(&target, &grant, until, &active)?;
                    Ok(Outcome::Saved)
                }
                Operation::Restore(_) => owner.restore_discovery_login(&target, until, &active).map(Outcome::Restored),
                Operation::Erase => Err(ColdComposerError::Stale),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                let current = Scope::current(view).as_ref() == Some(&scope);
                let pane = &mut view.customize.discovery;
                if !Arc::ptr_eq(&ticket, &pane.stamp) {
                    if let Ok(Outcome::Restored(grant)) = result { grant.revoke(); }
                    return;
                }
                view.customize.pending = false;
                let valid = current && pane.scope.as_ref() == Some(&scope)
                    && sign_in::foreground(hwnd) && !cancelled.load(Ordering::Acquire)
                    && matches!(pane.preview.get_mut(), Preview::Saved(r) if r.operation == operation
                        && r.profile.ptr_eq(&Arc::downgrade(&view.saved.profile))
                        && Arc::ptr_eq(&cancelled, &r.guard.0));
                *pane.preview.get_mut() = Preview::Empty;
                pane.stamp = Arc::new(());
                // A completed local change remains authoritative even if a
                // cancellation arrived too late. Never attach a late grant.
                pane.notice = match result {
                    Ok(Outcome::Saved) => {
                        if let Some(old) = view.discovery_grant.take() { old.revoke(); }
                        "Saved and closed this session sign-in. Restore it from this source in the same chat before the original one-hour limit."
                    }
                    Ok(Outcome::Erased) => "The profile’s saved sign-in is cleared. Session and legacy sign-ins are unchanged.",
                    Ok(Outcome::Restored(grant)) => {
                        let matched = operation.index().and_then(|i| pane.report.as_ref()?.rows.get(i))
                            .is_some_and(|row| grant.matches_row(row));
                        if valid && matched && !occupied(view.discovery_grant.as_ref()) {
                            if let Some(old) = view.discovery_grant.take() { old.revoke(); }
                            let notice = if grant.active() {
                                "Restored this chat’s sign-in and cleared the saved copy. The original one-hour limit still applies."
                            } else { "The saved copy was consumed. Review a manual refresh to continue using this sign-in." };
                            view.discovery_grant = Some(grant);
                            notice
                        } else {
                            grant.revoke();
                            "The saved copy was consumed but this review was canceled or changed. No restored sign-in was kept."
                        }
                    }
                    Err(_) if matches!(operation, Operation::Save(_)) && !occupied(view.discovery_grant.as_ref()) => {
                        if let Some(old) = view.discovery_grant.take() { old.revoke(); }
                        "This session sign-in closed. Saving could not be confirmed. Try restoring it in this chat or sign in again."
                    }
                    Err(_) if !valid => "The local change was canceled or could not be confirmed. It may already have completed.",
                    Err(_) => match operation {
                        Operation::Save(_) => "Could not confirm the save. Check the active session. An existing saved sign-in cannot be overwritten.",
                        Operation::Restore(_) => "Could not restore a matching sign-in. Check the original Windows account, profile, source and chat. The sign-in may be absent or expired.",
                        Operation::Erase => "Could not confirm erasure. The saved sign-in may still be present.",
                    },
                };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn discovery_saved_controls(
        &self, review: &Review, scope: &Scope, busy: bool, cx: &mut Context<Self>,
    ) -> Div {
        let pane = &self.customize.discovery;
        let operation = review.operation;
        let pending = self.customize.pending;
        let stopping = review.guard.0.load(Ordering::Acquire);
        let ticket = pane.stamp.clone();
        let key = |part: &str| SharedString::from(format!("settings.customize.discovery.saved.{}.{part}", review.id));
        let cancel = Button::new(key("cancel"))
            .label(if pending { "Request cancellation" } else { "Cancel" })
            .on_activate(stopping, cx.listener(move |view, _, _, cx| {
                let pane = &mut view.customize.discovery;
                if !Arc::ptr_eq(&ticket, &pane.stamp) { return; }
                let Preview::Saved(current) = pane.preview.get_mut() else { return };
                current.guard.0.store(true, Ordering::Release);
                if !view.customize.pending {
                    *pane.preview.get_mut() = Preview::Empty;
                    pane.stamp = Arc::new(());
                }
                cx.notify();
            }));
        let (title, label, description) = match operation {
            Operation::Save(_) => ("Save and close session sign-in", "Save & close",
                "Windows protects the access token and any retained refresh token with DPAPI for this Windows account. The profile holds one saved sign-in. An existing copy cannot be overwritten. The session closes before the protected copy is written, so an interrupted save may require signing in again."),
            Operation::Restore(_) => ("Restore a saved sign-in", "Restore sign-in",
                "Check for a sign-in saved by this Windows account for the same profile, HTTPS source, project and chat. Restore returns it to memory without replacing a current session. Canceling after restore starts may still consume the saved copy."),
            Operation::Erase => ("Erase the profile’s saved sign-in", "Erase saved sign-in",
                "Erase the single protected sign-in in this profile, whichever source or chat saved it. This cannot be undone. It leaves any current session and provider account unchanged."),
        };
        let mut panel = div().flex().flex_col().min_w_0().gap_2()
            .child(div().id("settings.customize.discovery.savedHeading").role(Role::Heading).child(title));
        if let Some(row) = operation.index().and_then(|i| pane.report.as_ref()?.rows.get(i)) {
            panel = panel.child(format!("HTTPS source · {}", row.name));
        }
        if pending {
            return panel.child(div().id("settings.customize.discovery.savedStatus").role(Role::Status)
                .child(if stopping { "Requesting cancellation…" } else { "Updating the protected sign-in…" }))
                .child("Cancellation cannot undo a completed local change.").child(cancel);
        }
        if !self.saved_action_available(scope, operation) {
            return panel.child("This review is no longer current. Close it and check the active chat and source.").child(cancel);
        }
        panel = panel.child(description);
        if operation != Operation::Erase {
            panel = panel.child("Only this source, project and chat can restore the sign-in. Restore removes the saved copy. The original one-hour limit continues across restarts.");
        }
        let stamp = pane.stamp.clone();
        let shown = scope.clone();
        panel.child("This action is local. It makes no network request and leaves legacy sign-ins unchanged.")
            .child(div().flex().flex_wrap().gap_2().child(cancel)
                .child(Button::new(key("confirm")).label(label)
                    .on_activate(busy, cx.listener(move |view, _, w, cx| {
                        view.discovery_action(&stamp, Some(&shown), Action::ConfirmSaved(operation), w, cx);
                    }))))
    }
}
