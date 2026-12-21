use super::*;

fn try_child_saved<T>(saved: &std::sync::Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, &'static str> {
    saved.try_lock().map_err(|error| match error {
        std::sync::TryLockError::WouldBlock => "The saved chat is busy. Review the child request and try again.",
        std::sync::TryLockError::Poisoned(_) => "Could not open the saved chat.",
    })
}

#[::core::prelude::v1::test]
fn child_request_does_not_wait_for_busy_saved_owner() {
    let saved = std::sync::Mutex::new(());
    let held = saved.lock().unwrap();
    assert!(try_child_saved(&saved).is_err());
    drop(held);
    assert!(try_child_saved(&saved).is_ok());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReceiptFailure {
    Deferred,
    Unconfirmed,
}

impl Owners {
    fn record_reply(&self, reply: &InteractiveReadResult, until: Instant) -> Result<bool, ReceiptFailure> {
        let mut saved = self.saved_until(until).map_err(|error| match error {
            musebench_platform::ordinary_profile::ColdComposerError::Stale => ReceiptFailure::Deferred,
            _ => ReceiptFailure::Unconfirmed,
        })?;
        saved.record_child_event(reply, until).map_err(|_| ReceiptFailure::Unconfirmed)
    }

    fn request_action(
        &self,
        item: &str,
        rev: u64,
        action: ChildControlInput,
    ) -> Result<InteractiveReadStatus, &'static str> {
        let deadline = || Instant::now() + Duration::from_secs(8);
        let mut saved = try_child_saved(&self.saved)?;
        if saved.child_receipt_capacity_blocked(deadline()).unwrap_or(false) {
            return Err("The child request history is full. Protected and unconfirmed receipts cannot be removed safely. Review recorded child requests before taking further action.");
        }
        saved
            .retained_child_submission(&self.peer, item, rev, action, deadline())
            .and_then(|grant| grant.submit(deadline()))
            .map_err(|_| "The child request could not be confirmed. Review recorded child requests before taking further action.")
    }
}

fn same_child_owners<P, S>(peer: &Arc<P>, saved: &Arc<S>, current_peer: &Arc<P>, current_saved: &Arc<S>) -> bool {
    Arc::ptr_eq(peer, current_peer) && Arc::ptr_eq(saved, current_saved)
}

#[::core::prelude::v1::test]
fn child_result_owner_must_match_both_retained_handles() {
    let peer = Arc::new(());
    let saved = Arc::new(());
    assert!(same_child_owners(&peer, &saved, &peer.clone(), &saved.clone()));
    assert!(!same_child_owners(&peer, &saved, &Arc::new(()), &saved));
    assert!(!same_child_owners(&peer, &saved, &peer, &Arc::new(())));
}

fn clear_child_receipts(live: &mut Live) {
    live.receipts = None;
    live.receipt_page = 0;
    live.receipt_body = None;
}

#[::core::prelude::v1::test]
fn child_receipt_refresh_discards_cached_rows_and_expansion() {
    let mut live = Live::default();
    live.receipts = Some(Vec::new());
    live.receipt_page = 2;
    live.receipt_body = Some("old-command".into());
    clear_child_receipts(&mut live);
    assert!(live.receipts.is_none());
    assert_eq!(live.receipt_page, 0);
    assert!(live.receipt_body.is_none());
}

fn result_message(status: &InteractiveReadStatus) -> &'static str {
    match status {
        InteractiveReadStatus::Accepted => "Muse accepted the child request. Completion is not yet confirmed.",
        InteractiveReadStatus::Rejected => "Muse declined the child request.",
        InteractiveReadStatus::Unconfirmed => {
            "The child request has an unconfirmed outcome. Review recorded child requests before taking further action."
        }
    }
}

#[::core::prelude::v1::test]
fn child_request_feedback_distinguishes_admission_and_unknown() {
    let accepted = result_message(&InteractiveReadStatus::Accepted);
    assert!(accepted.contains("accepted"));
    assert!(accepted.contains("Completion is not yet confirmed"));
    let unknown = result_message(&InteractiveReadStatus::Unconfirmed);
    assert!(unknown.contains("unconfirmed outcome"));
    assert!(unknown.contains("Review recorded child requests"));
    assert!(result_message(&InteractiveReadStatus::Rejected).contains("declined"));
}

// Do not retry a failed receipt automatically: its persistence may be uncertain.
// Return later, unattempted receipts so that one failure cannot discard the batch.
fn reconcile_batch<T, S>(mut batch: std::collections::VecDeque<T>, mut record: impl FnMut(&T) -> Result<Option<S>, ReceiptFailure>)
    -> (Option<S>, bool, std::collections::VecDeque<T>) {
    let mut last = None;
    while let Some(reply) = batch.pop_front() {
        match record(&reply) {
            Ok(Some(status)) => last = Some(status),
            Ok(None) => {},
            Err(ReceiptFailure::Deferred) => {
                batch.push_front(reply);
                return (last, true, batch);
            }
            Err(ReceiptFailure::Unconfirmed) => return (last, true, batch),
        }
    }
    (last, false, batch)
}

#[::core::prelude::v1::test]
fn child_receipt_failure_keeps_unattempted_tail_in_order() {
    let batch = std::collections::VecDeque::from([1, 2, 3, 4]);
    let mut attempted = Vec::new();
    let (last, failed, remaining) = reconcile_batch(batch, |value| {
        attempted.push(*value);
        if *value == 2 { Err(ReceiptFailure::Unconfirmed) } else { Ok(Some(*value)) }
    });
    assert_eq!(attempted, [1, 2]);
    assert_eq!(last, Some(1));
    assert!(failed);
    assert_eq!(remaining, std::collections::VecDeque::from([3, 4]));
}

#[::core::prelude::v1::test]
fn child_receipt_timeout_preserves_unattempted_head() {
    let batch = std::collections::VecDeque::from([1, 2, 3]);
    let (last, failed, remaining) = reconcile_batch(batch, |value| {
        if *value == 2 { Err(ReceiptFailure::Deferred) } else { Ok(Some(*value)) }
    });
    assert_eq!(last, Some(1));
    assert!(failed);
    assert_eq!(remaining, std::collections::VecDeque::from([2, 3]));
}

impl OrdinaryStartupView {
    pub(super) fn request_child_result(&mut self, cx: &mut Context<Self>) {
        if self.local_cli.running {
            return;
        }
        let Some((item, rev, action)) = self.local_cli.live.read_review.take() else {
            return;
        };
        let Some(owner) = self.local_cli.live.owners.clone() else {
            return;
        };
        let attempt = self.local_cli.attempt;
        let expected_peer = owner.peer.clone();
        let expected_saved = owner.saved.clone();
        self.local_cli.running = true;
        self.local_cli.notice = format!(
            "Submitting {} for the selected child…",
            action.action().as_str()
        );
        let job = cx
            .background_executor()
            .spawn(async move { owner.request_action(&item, rev, action) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return; };
                if !cli.live.owners.as_ref().is_some_and(|current|
                    same_child_owners(&expected_peer, &expected_saved, &current.peer, &current.saved)) {
                    return;
                }
                cli.running = false;
                clear_child_receipts(&mut cli.live);
                cli.notice = match result {
                    Ok(status) => result_message(&status),
                    Err(message) => message,
                }
                .into();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn reconcile_child_replies(&mut self, attempt:u64, cx: &mut Context<Self>) {
        let Some(cli)=self.connection_runtime_mut(attempt) else {return;};
        let Some(owner) = cli.live.owners.clone() else {
            return;
        };
        let batch = std::mem::take(&mut cli.live.replies);
        let expected_peer = owner.peer.clone();
        let expected_saved = owner.saved.clone();
        cli.running = true;
        let job = cx.background_executor().spawn(async move {
            reconcile_batch(batch, |reply| {
                owner.record_reply(reply, Instant::now() + Duration::from_secs(5))
                    .map(|recorded| recorded.then_some(reply.status.clone()))
            })
        });
        cx.spawn(async move |this, cx| {
            let value = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli)=this.connection_runtime_mut(attempt) else{return;};
                if !cli.live.owners.as_ref().is_some_and(|current|
                    same_child_owners(&expected_peer, &expected_saved, &current.peer, &current.saved)) {
                    return;
                }
                cli.running = false;
                // A batch may have changed saved receipts even if a later row failed.
                clear_child_receipts(&mut cli.live);
                let (last, failed, mut unattempted) = value;
                unattempted.append(&mut cli.live.replies);
                cli.live.replies = unattempted;
                if failed {
                    cli.notice = "Child receipt recording was delayed or unconfirmed. Review saved receipts; unattempted results remain queued.".into();
                } else if let Some(status) = last {
                    cli.notice = result_message(&status).into();
                }
                cx.notify();
            });
        })
        .detach();
    }
}
