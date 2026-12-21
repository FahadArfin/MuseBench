use super::*;
include!("interactive_msp_model_switch.rs");

pub(super) fn drain(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    pending: &mut PendingChannel<'_>,
    shared: &Shared,
) -> Result<(), ProcessError> {
    for _ in 0..16 {
        let Some(line) = next(io)? else {
            return if io.pipes.out.is_empty() {
                Ok(())
            } else {
                Err(ProcessError::Rejected)
            };
        };
        if pending.ingest(io, peer, shared, &line)?.is_some() || peer.take_read_result().is_some() {
            return Err(ProcessError::Rejected);
        }
    }
    Err(ProcessError::Rejected)
}
fn model(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    pending: &mut PendingChannel<'_>,
    shared: &Shared,
    selected: &dyn Fn(Option<&str>, Instant) -> bool,
    config: &dyn Fn() -> bool,
    session: &str,
    requested: Option<&str>,
    effort: &str,
) -> Result<ReviewedModel, ProcessError> {
    let denied = ProcessError::Rejected;
    if !models_idle(peer, pending, config)
        || !pending.primary.idle()
        || !selected(Some(session), io.pipes.deadline)
    {
        return Err(denied);
    }
    write(
        io,
        shared,
        "model/list",
        &peer.read_opened_models().map_err(reject)?,
    )?;
    let ReadResult::Models(Ok(catalog)) = reply(io, peer, shared, pending)? else {
        return Err(denied);
    };
    let public = catalog.code_projection().map_err(reject)?;
    let rows = public["models"].as_array().ok_or(denied)?;
    let row = rows
        .iter()
        .find(|m| requested.map_or(m["isDefault"] == true, |id| m["id"] == id))
        .ok_or(denied)?;
    let supported = row["efforts"]
        .as_array()
        .is_some_and(|v| v.iter().any(|e| e == effort));
    if !supported {
        return Err(denied);
    }
    write(
        io,
        shared,
        "session/read",
        &peer.read_current_access().map_err(reject)?,
    )?;
    let ReadResult::Session(Ok(read)) = reply(io, peer, shared, pending)? else {
        return Err(denied);
    };
    let id = row["id"].as_str().ok_or(denied)?;
    if !read.idle
        || !read.matches_restricted_policy
        || !models_idle(peer, pending, config)
        || !pending.primary.idle()
        || !selected(Some(session), io.pipes.deadline)
    {
        return Err(denied);
    }
    Ok(ReviewedModel{id:id.into(),profile:catalog.profile_id,selected:read.provider_id.as_deref()==Some("meta") && read.model_id.as_deref()==Some(id)})
}
#[allow(clippy::too_many_arguments)]
pub(super) fn review(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    pending: &mut PendingChannel<'_>,
    shared: &Shared,
    selected: &dyn Fn(Option<&str>, Instant) -> bool,
    config: &dyn Fn() -> bool,
    session: &str,
    requested: Option<&str>,
    effort: &str,
    tx: SyncSender<Result<String, ProcessError>>,
) -> Result<(), ProcessError> {
    let value = model(
        io, peer, pending, shared, selected, config, session, requested, effort,
    );
    let fault = value
        .as_ref()
        .err()
        .copied()
        .filter(|e| *e != ProcessError::Rejected);
    let _ = tx.try_send(value.map(|m|m.id));
    fault.map_or(Ok(()), Err)
}
#[allow(clippy::too_many_arguments)]
pub(super) fn start(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    pending: &mut PendingChannel<'_>,
    shared: &Shared,
    events: &EventSender,
    selected: &dyn Fn(Option<&str>, Instant) -> bool,
    config: &dyn Fn() -> bool,
    session: &str,
    dispatch: &AtomicU8,
    token: ChildDispatchToken,
    mut receipt: InteractiveTurnReceipt,
    tx: SyncSender<Result<InteractiveTurnReceipt, ProcessError>>,
) -> Result<(), ProcessError> {
    let deadline = io.pipes.deadline;
    let before = (|| {
        let choice=model(
            io,
            peer,
            pending,
            shared,
            selected,
            config,
            session,
            receipt.model(),
            receipt.reasoning(),
        )?;
        let lease = token.acquire(deadline).map_err(reject)?;
        drain(io, peer, pending, shared)?;
        if !models_idle(peer, pending, config)
            || !pending.primary.idle()
            || !selected(Some(session), deadline)
            || shared.stopping.load(Ordering::Acquire)
        {
            return Err(ProcessError::Rejected);
        }
        lease.authorize_mobile_dispatch().map_err(reject)?;
        let phase=apply_model(io,peer,pending,shared,selected,config,session,dispatch,&choice,receipt.model_command_id())?;
        payer::prove(io,peer,pending,shared,||config()&&selected(Some(session),deadline)&&dispatch.load(Ordering::Acquire)==phase)?;
        drain(io,peer,pending,shared)?;
        if !models_idle(peer,pending,config)||!pending.primary.idle()||!selected(Some(session),deadline){return Err(ProcessError::Rejected);}
        // The held source was checked before the model/payer operations.
        // Recheck before reserving a new primary command in the handshake.
        lease.authorize_mobile_dispatch().map_err(reject)?;
        let frame = pending.start_frame(
            peer,
            session,
            receipt.command_id(),
            receipt.text(),
            receipt.reasoning(),
            receipt.pictures(),
        )?;
        // The handshake now owns an issued-once frame. If its mobile grant
        // expired while preparing it, close the peer instead of leaving an
        // unsent command registered in a reusable connection.
        lease.authorize_mobile_dispatch().map_err(|_| ProcessError::Disconnected)?;
        if dispatch
            .compare_exchange(phase, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(ProcessError::Disconnected);
        }
        Ok((frame, lease))
    })();
    let (frame, lease) = match before {
        Ok(data) => data,
        Err(e) => {
            let _ = tx.try_send(Err(e));
            return if e == ProcessError::Rejected && dispatch.load(Ordering::Acquire)!=3 {
                Ok(())
            } else {
                Err(e)
            };
        }
    };
    pending.primary.issuing(receipt.clone(), events);
    let sent = write(io, shared, "turn/start", &frame);
    drop(lease);
    let outcome = sent.and_then(|_| reply(io, peer, shared, pending));
    let live =
        selected(Some(session), deadline) && config() && !shared.stopping.load(Ordering::Acquire);
    if let Ok(ReadResult::Primary(musebench_core::msp_handshake::PrimaryAck::Accepted(turn))) =
        outcome
    {
        if live {
            receipt.accepted(turn);
            let established = (|| {
                let held = pending.bind_started(receipt.clone())?;
                for line in held {
                    pending.ingest(io, peer, shared, &line)?;
                }
                peer.opened_child_reviews().map_err(reject)?;
                if !selected(Some(session), deadline) || !config() {
                    return Err(ProcessError::Rejected);
                }
                pending.primary.announce_accepted()?;
                pending.primary.flush()
            })();
            if established.is_ok() {
                let _ = tx.try_send(Ok(receipt));
                return Ok(());
            }
        }
    }
    pending.primary.uncertain();
    let mut unknown = receipt;
    unknown.unconfirmed();
    let _ = tx.try_send(Ok(unknown));
    Err(ProcessError::Disconnected)
}
