use super::super::fork::{ForkOperation, ReviewedInteractiveFork};
use super::*;
use musebench_core::msp_fork::{ForkReply, ForkSource};

#[derive(Default)]
pub(in crate::process) struct ForkTrack {
    attempted: bool,
    verified: Option<Arc<()>>,
    leaving: Option<(String, String)>,
    settled: Option<String>,
}
impl ForkTrack {
    pub(in crate::process) fn busy(&self) -> bool {
        self.attempted
    }
    pub(in crate::process) fn notice(&mut self, p: &Value) -> Result<(), ProcessError> {
        let Some((child, command)) = &self.leaving else {
            return Ok(());
        };
        if p["sessionId"] != *child || p["commandId"] != *command {
            return Ok(());
        }
        if self.settled.is_some() || p["outcome"] != "released" {
            return Err(ProcessError::Rejected);
        }
        let cursor = p["viewCursor"]
            .as_str()
            .filter(|s| s.len() <= 32768)
            .ok_or(ProcessError::Rejected)?;
        self.settled = Some(cursor.into());
        Ok(())
    }
}
fn fresh_source(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    pending: &mut PendingChannel<'_>,
    shared: &Shared,
) -> Result<ForkSource, ProcessError> {
    if !pending.fork_idle() {
        return Err(ProcessError::Rejected);
    }
    write(
        io,
        shared,
        "session/read",
        &peer.review_fork_source().map_err(reject)?,
    )?;
    let ReadResult::Fork(Ok(ForkReply::Source(observed))) = reply(io, peer, shared, pending)?
    else {
        return Err(ProcessError::Rejected);
    };
    peer.finish_retained_batch().map_err(reject)?;
    Ok(observed)
}
fn catch_up(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    pending: &mut PendingChannel<'_>,
    shared: &Shared,
) -> Result<(), ProcessError> {
    for _ in 0..16 {
        let Some(frame) = next(io)? else {
            if !io.pipes.out.is_empty() || !pending.fork_idle() || peer.compaction_pending() {
                return Err(ProcessError::Rejected);
            }
            let rows = peer.opened_child_reviews().map_err(reject)?;
            if rows.iter().any(|c| {
                !matches!(
                    c.status.as_str(),
                    "completed" | "failed" | "cancelled" | "closed"
                )
            }) {
                return Err(ProcessError::Rejected);
            }
            return Ok(());
        };
        if pending.ingest(io, peer, shared, &frame)?.is_some() || peer.take_read_result().is_some()
        {
            return Err(ProcessError::Rejected);
        }
    }
    Err(ProcessError::Rejected)
}
fn dispatch_write(
    io: &mut CatalogIo<'_>,
    shared: &Shared,
    flag: &AtomicU8,
    method: &str,
    frame: &[u8],
) -> Result<(), ProcessError> {
    flag.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
        .map_err(reject)?;
    write(io, shared, method, frame)
}
// A fork request may be rejected while lifecycle state is being updated.
// Waiting here would make its deadline and cancellation ineffective.
fn try_fork_state<T>(state: &std::sync::Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ProcessError> {
    state.try_lock().map_err(|error| match error {
        std::sync::TryLockError::WouldBlock => ProcessError::Rejected,
        std::sync::TryLockError::Poisoned(_) => ProcessError::Disconnected,
    })
}

pub(super) fn operate(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    pending: &mut PendingChannel<'_>,
    shared: &Shared,
    events: &EventSender,
    operation: ForkOperation,
    dispatch: &AtomicU8,
    deadline: Instant,
    selected: &dyn Fn(Option<&str>, Instant) -> bool,
    config: &dyn Fn() -> bool,
) -> Result<(), ProcessError> {
    // Full fork snapshots may contain up to four million UTF-16 units. Only a
    // matching response can use the negotiated SDK frame limit; notifications
    // retain the smaller normal streaming bound.
    let old = io.pipes.limit;
    io.pipes.limit = musebench_core::msp_handshake::FRAME_BYTES;
    let result = operate_inner(
        io, peer, pending, shared, events, operation, dispatch, deadline, selected, config,
    );
    io.pipes.limit = old;
    result
}
fn operate_inner(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    pending: &mut PendingChannel<'_>,
    shared: &Shared,
    events: &EventSender,
    operation: ForkOperation,
    dispatch: &AtomicU8,
    deadline: Instant,
    selected: &dyn Fn(Option<&str>, Instant) -> bool,
    config: &dyn Fn() -> bool,
) -> Result<(), ProcessError> {
    let current = try_fork_state(&shared.life)?
        .opened
        .clone()
        .ok_or(ProcessError::Disconnected)?;
    let admissible = |until| {
        selected(Some(&current.session_id), until)
            && config()
            && !shared.stopping.load(Ordering::Acquire)
    };
    match operation {
        ForkOperation::Review(tx) => {
            let out = if pending.fork.attempted {
                Err(ProcessError::Rejected)
            } else {
                fresh_source(io, peer, pending, shared).and_then(|source| {
                    catch_up(io, peer, pending, shared)?;
                    if !admissible(deadline) {
                        return Err(ProcessError::Rejected);
                    }
                    Ok(ReviewedInteractiveFork {
                        actor: shared.actor.clone(),
                        project: current.project,
                        task: current.task,
                        opening: current.command_id,
                        source: Arc::new(source),
                    })
                })
            };
            let _ = tx.try_send(out);
        }
        ForkOperation::Create {
            token,
            mut receipt,
            reply: tx,
        } => {
            if pending.fork.attempted
                || fresh_source(io, peer, pending, shared).as_ref()
                    != Ok(receipt.review.source.as_ref())
                || !admissible(deadline)
            {
                let _ = tx.try_send(Err(ProcessError::Rejected));
                return Ok(());
            }
            let lease = token.acquire(deadline).map_err(reject)?;
            catch_up(io, peer, pending, shared)?;
            if !config() {
                return Err(ProcessError::Rejected);
            }
            let frame = peer
                .create_reviewed_fork(
                    &receipt.review.source,
                    receipt.cut.as_deref(),
                    &receipt.command,
                )
                .map_err(reject)?;
            let written = dispatch_write(io, shared, dispatch, "session/fork", &frame);
            drop(lease);
            if dispatch.load(Ordering::Acquire) != 1 {
                let _ = tx.try_send(Err(ProcessError::Rejected));
                return Err(ProcessError::Disconnected);
            }
            pending.fork.attempted = true;
            // A reply just after the user-facing deadline may still identify a
            // real created session. Preserve it as unknown and issue no follow-up.
            io.pipes.deadline = deadline + Duration::from_secs(2);
            let outcome = written.and_then(|_| reply(io, peer, shared, pending));
            let fault = outcome.as_ref().err().copied();
            match outcome {
                Ok(ReadResult::Fork(Ok(ForkReply::Created {
                    reported_child,
                    verified,
                }))) => {
                    receipt.reported = reported_child;
                    if Instant::now() < deadline
                        && admissible(deadline)
                        && catch_up(io, peer, pending, shared).is_ok()
                    {
                        if let Some(child) = verified {
                            receipt.child = Some(child);
                            receipt.status = "verified";
                            pending.fork.verified = Some(receipt.seal.clone());
                        }
                    }
                }
                Ok(ReadResult::Fork(Err(e))) if musebench_core::msp_fork::rejected(&e) => {
                    receipt.status = "rejected";
                    pending.fork.attempted = false;
                }
                _ => {}
            }
            let _ = tx.try_send(Ok(receipt.clone()));
            events
                .try_send(InteractiveMspEvent::ForkCreated(receipt))
                .map_err(|_| ProcessError::Disconnected)?;
            if let Some(fault) = fault {
                return Err(fault);
            }
        }
        ForkOperation::Leave {
            token,
            mut receipt,
            reply: tx,
        } => {
            let created = &receipt.created;
            let Some(child) = created.child.as_ref() else {
                return Err(ProcessError::Rejected);
            };
            if !pending
                .fork
                .verified
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, &created.seal))
                || pending.fork.leaving.is_some()
            {
                let _ = tx.try_send(Err(ProcessError::Rejected));
                return Ok(());
            }
            let checked = peer
                .verify_fork_child(
                    &created.review.source,
                    created.cut.as_deref(),
                    &created.command,
                    child,
                )
                .map_err(reject)?;
            write(io, shared, "session/read", &checked)?;
            if !matches!(
                reply(io, peer, shared, pending)?,
                ReadResult::Fork(Ok(ForkReply::ChildRead(true)))
            ) || !admissible(deadline)
            {
                let _ = tx.try_send(Err(ProcessError::Rejected));
                return Ok(());
            }
            peer.finish_retained_batch().map_err(reject)?;
            let lease = token.acquire(deadline).map_err(reject)?;
            catch_up(io, peer, pending, shared)?;
            if !config() {
                return Err(ProcessError::Rejected);
            }
            let frame = peer
                .leave_fork_child(&created.review.source, child, &receipt.command)
                .map_err(reject)?;
            pending.fork.leaving = Some((child.session().into(), receipt.command.clone()));
            let written = dispatch_write(io, shared, dispatch, "session/leave", &frame);
            drop(lease);
            if dispatch.load(Ordering::Acquire) != 1 {
                let _ = tx.try_send(Err(ProcessError::Rejected));
                return Err(ProcessError::Disconnected);
            }
            pending.fork.verified = None;
            let outcome = written.and_then(|_| {
                if !matches!(
                    reply(io, peer, shared, pending)?,
                    ReadResult::Fork(Ok(ForkReply::LeaveAck(true)))
                ) {
                    return Err(ProcessError::Rejected);
                }
                while pending.fork.settled.is_none() {
                    let line = receive(io, shared)?;
                    if pending.ingest(io, peer, shared, &line)?.is_some()
                        || peer.take_read_result().is_some()
                    {
                        return Err(ProcessError::Rejected);
                    }
                }
                catch_up(io, peer, pending, shared)?;
                if !admissible(deadline) {
                    return Err(ProcessError::Rejected);
                }
                Ok(())
            });
            if outcome.is_ok() {
                receipt.cursor = pending.fork.settled.take();
                pending.fork = ForkTrack::default();
            }
            let _ = tx.try_send(Ok(receipt.clone()));
            events
                .try_send(InteractiveMspEvent::ForkReleased(receipt))
                .map_err(|_| ProcessError::Disconnected)?;
            outcome?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn fork_state_lock_rejects_contention_and_poison() {
    let state = std::sync::Mutex::new(1);
    let held = state.lock().unwrap();
    assert!(matches!(try_fork_state(&state), Err(ProcessError::Rejected)));
    drop(held);
    let _ = std::panic::catch_unwind(|| {
        let _guard = state.lock().unwrap();
        panic!("synthetic poison");
    });
    assert!(matches!(try_fork_state(&state), Err(ProcessError::Disconnected)));
}
