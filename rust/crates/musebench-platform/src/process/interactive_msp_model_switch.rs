struct ReviewedModel {
    id: String,
    profile: Option<String>,
    selected: bool,
}

#[allow(clippy::too_many_arguments)]
fn apply_model(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    pending: &mut PendingChannel<'_>,
    shared: &Shared,
    selected: &dyn Fn(Option<&str>, Instant) -> bool,
    config: &dyn Fn() -> bool,
    session: &str,
    dispatch: &AtomicU8,
    model: &ReviewedModel,
    command: &str,
) -> Result<u8, ProcessError> {
    if model.selected {
        return Ok(0);
    }
    if !models_idle(peer, pending, config)
        || !pending.primary.idle()
        || !selected(Some(session), io.pipes.deadline)
        || shared.stopping.load(Ordering::Acquire)
    {
        return Err(ProcessError::Rejected);
    }
    let frame = pending.model_frame(peer, session, command, &model.id, model.profile.as_deref())?;
    // Phase three reserves the one model adjustment. A timeout can still prevent the user turn.
    dispatch
        .compare_exchange(0, 3, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| ProcessError::Disconnected)?;
    let established = (|| {
        write(io, shared, "session/setModel", &frame)?;
        if !matches!(
            reply(io, peer, shared, pending)?,
            ReadResult::SetModel(true)
        ) {
            return Err(ProcessError::Disconnected);
        }
        write(
            io,
            shared,
            "session/read",
            &peer.read_current_access().map_err(reject)?,
        )?;
        let ReadResult::Session(Ok(read)) = reply(io, peer, shared, pending)? else {
            return Err(ProcessError::Disconnected);
        };
        if !read.idle
            || !read.matches_restricted_policy
            || read.provider_id.as_deref() != Some("meta")
            || read.model_id.as_deref() != Some(model.id.as_str())
            || !models_idle(peer, pending, config)
            || !pending.primary.idle()
            || !selected(Some(session), io.pipes.deadline)
            || shared.stopping.load(Ordering::Acquire)
        {
            return Err(ProcessError::Disconnected);
        }
        Ok(3)
    })();
    // After a possible configuration write, discard the peer on every ambiguous readback.
    established.map_err(|_| ProcessError::Disconnected)
}
