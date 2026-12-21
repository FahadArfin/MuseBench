use super::pending::PendingChannel;
use super::*;
#[path = "interactive_msp_fork_exchange.rs"]
pub(super) mod fork_exchange;
use serde_json::Value;
use std::time::{Duration, Instant};

#[path="interactive_msp_primary_exchange.rs"]
mod primary_exchange;
#[path="interactive_msp_payer.rs"]
mod payer;

// Lifecycle guards only protect state transitions. Bound even admission to
// those short critical sections by the caller's existing I/O deadline.
fn lifecycle_before<T>(state: &std::sync::Mutex<T>, deadline: Instant)
    -> Result<std::sync::MutexGuard<'_, T>, ProcessError>
{
    loop {
        if Instant::now() >= deadline { return Err(ProcessError::CleanupUnknown); }
        match state.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(ProcessError::CleanupUnknown),
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(deadline.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(1)));
            }
        }
    }
}

#[cfg(test)]
#[test]
fn lifecycle_admission_respects_expired_deadline() {
    let state = std::sync::Mutex::new(());
    let _held = state.lock().unwrap();
    assert!(lifecycle_before(&state, Instant::now()).is_err());
}

fn reject<T>(_: T) -> ProcessError {
    ProcessError::Rejected
}

// sessionMcp permits attaching servers. Only the reply to this separate
// optional query can establish whether the host implements inventory.
fn inventory_reply(
    outcome: Result<ReadResult, ProcessError>,
    valid: bool,
) -> Result<Option<Inventory>, ProcessError> {
    match outcome? {
        ReadResult::Inventory(Ok(page)) if valid => Ok(Some(page)),
        ReadResult::Inventory(Err(error)) if valid && error.code == -32601 => Ok(None),
        _ => Err(ProcessError::Rejected),
    }
}

fn roster_reply(outcome: Result<ReadResult, ProcessError>, valid: bool) -> Result<Option<Roster>, ProcessError> {
    match outcome? {
        ReadResult::Roster(Ok(page)) if valid => Ok(Some(page)),
        ReadResult::Roster(Err(error)) if valid && error.code == -32601 => Ok(None),
        _ => Err(ProcessError::Rejected),
    }
}

#[cfg(test)]
#[test]
fn roster_method_absence_requires_current_peer_and_exact_error_code() {
    use musebench_core::msp_handshake::QueryError;
    let refusal=|code| Ok(ReadResult::Roster(Err(QueryError {code,kind:"methodNotFound".into()})));
    assert!(matches!(roster_reply(refusal(-32601),true),Ok(None)));
    assert!(roster_reply(refusal(-32601),false).is_err());
    assert!(roster_reply(refusal(-32000),true).is_err());
    assert!(matches!(roster_reply(Err(ProcessError::Disconnected),true),Err(ProcessError::Disconnected)));
}

#[cfg(test)]
#[test]
fn session_mcp_method_absence_requires_current_peer_and_exact_error_code() {
    use musebench_core::msp_handshake::QueryError;
    let refusal = |code| Ok(ReadResult::Inventory(Err(QueryError {
        code,
        kind: "methodNotFound".into(),
    })));
    assert!(matches!(inventory_reply(refusal(-32601), true), Ok(None)));
    assert!(inventory_reply(refusal(-32601), false).is_err());
    assert!(inventory_reply(refusal(-32000), true).is_err());
    assert!(matches!(
        inventory_reply(Err(ProcessError::Disconnected), true),
        Err(ProcessError::Disconnected)
    ));
    let empty = || Ok(ReadResult::Inventory(Ok(Inventory { servers: vec![], omitted: 0 })));
    assert!(matches!(inventory_reply(empty(), true), Ok(Some(_))));
    assert!(inventory_reply(empty(), false).is_err());
}

fn write(
    io: &mut CatalogIo<'_>,
    shared: &Shared,
    method: &str,
    frame: &[u8],
) -> Result<(), ProcessError> {
    // Eight thousand UTF-16 units can occupy 48K as JSON control escapes.
    let maximum = match method {
        "turn/start" => musebench_core::msp_handshake::FRAME_BYTES,
        "turn/steer" => 512 * 1024,
        "subagent/sendMessage" | "subagent/followupTask" => 65536,
        _ => 32768,
    };
    if frame.len() > maximum || !frame.ends_with(b"\n") {
        return Err(ProcessError::Rejected);
    }
    let mut v: Value = serde_json::from_slice(frame).map_err(reject)?;
    let sent = if v["jsonrpc"] != "2.0"
        || v["method"] != method
        || v.get("error").is_some()
        || v.get("result").is_some()
        || !matches!(
            method,
            "initialize"
                | "initialized"
                | "permissionProfile/list"
                | "session/fork"
                | "session/leave"
                | "session/start"
                | "session/resume"
                | "session/read"
                | "session/setModel"
                | "model/list"
                | "mcpServer/list"
                | "subagent/list"
                | "subagent/readResult"
                | "subagent/interrupt"
                | "subagent/stop"
                | "subagent/close"
                | "subagent/sendMessage"
                | "subagent/followupTask"
                | "subagent/reopen"
                | "workflow/childControl"
                | "turn/start"
                | "turn/steer"
                | "session/compact"
                | "approval/decide"
                | "userInput/engaged"
                | "userInput/answer"
                | "userInput/cancel"
        )
    {
        Err(ProcessError::Rejected)
    } else {
        io.write_while_current(&v, || !shared.stopping.load(Ordering::Acquire))
    };
    if matches!(method, "session/start" | "session/resume") {
        for key in [
            "/params/config/mcpServers/musebench_browser/env/MUSEBENCH_BROWSER_TOKEN",
            "/params/config/mcpServers/musebench_desktop/env/MUSEBENCH_DESKTOP_TOKEN",
            "/params/config/mcpServers/musebench_discovery/env/MUSEBENCH_DISCOVERY_TOKEN",
            "/params/config/mcpServers/musebench_workspace/env/MUSEBENCH_WORKSPACE_TOKEN",
        ] {
            if let Some(Value::String(token)) = v.pointer_mut(key) {
                zeroize::Zeroize::zeroize(token);
            }
        }
    }
    sent
}
fn next(io: &mut CatalogIo<'_>) -> Result<Option<Vec<u8>>, ProcessError> {
    let (eof, _) = io.pipes.poll()?;
    if let Some(pos) = io.pipes.out.iter().position(|b| *b == b'\n') {
        if pos > 1024 * 1024 {
            if io.pipes.limit != musebench_core::msp_handshake::FRAME_BYTES || pos > io.pipes.limit
            {
                return Err(ProcessError::Rejected);
            }
            let envelope: Value = serde_json::from_slice(&io.pipes.out[..pos]).map_err(reject)?;
            if envelope.get("id").is_none() || envelope.get("method").is_some() {
                return Err(ProcessError::Rejected);
            }
        }
        let frame: Vec<_> = io.pipes.out.drain(..=pos).collect();
        if io.buffered_before_request > 0 {
            let v: Value = serde_json::from_slice(&frame).map_err(reject)?;
            if v.get("id").is_some() && v.get("method").is_none()
                || v["method"] == "session/leaveCompleted"
            {
                return Err(ProcessError::Rejected);
            }
        }
        io.buffered_before_request = io.buffered_before_request.saturating_sub(frame.len());
        return Ok(Some(frame));
    }
    if eof {
        return Err(ProcessError::Disconnected);
    }
    if io.pipes.out.len()
        > if io.pipes.limit == musebench_core::msp_handshake::FRAME_BYTES {
            io.pipes.limit
        } else {
            1024 * 1024
        }
    {
        return Err(ProcessError::Rejected);
    }
    Ok(None)
}
fn receive(io: &mut CatalogIo<'_>, shared: &Shared) -> Result<Vec<u8>, ProcessError> {
    loop {
        if shared.stopping.load(Ordering::Acquire) {
            return Err(ProcessError::Disconnected);
        }
        if let Some(line) = next(io)? {
            return Ok(line);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn reply(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    shared: &Shared,
    pending: &mut PendingChannel<'_>,
) -> Result<ReadResult, ProcessError> {
    loop {
        let frame = receive(io, shared)?;
        if pending.ingest(io, peer, shared, &frame)?.is_some() {
            return Err(ProcessError::Rejected);
        }
        if let Some(result) = peer.take_read_result() {
            // A coalesced notification can supersede a review or change the
            // permission gate. Consume ready bytes before considering publication.
            while let Some(update) = next(io)? {
                pending.ingest(io, peer, shared, &update)?;
                if peer.take_read_result().is_some() {
                    return Err(ProcessError::Rejected);
                }
            }
            return Ok(result);
        }
    }
}
fn open(
    io: &mut CatalogIo<'_>,
    b: &Binding<'_>,
    shared: &Shared,
    pending: &mut PendingChannel<'_>,
    selected: &dyn Fn(Option<&str>, Instant) -> bool,
) -> Result<(Handshake, InteractiveMspOpened), ProcessError> {
    let mut peer = io.handshake()?;
    write(
        io,
        shared,
        "initialize",
        &peer.initialize_restricted_runtime().map_err(reject)?,
    )?;
    loop {
        let line = receive(io, shared)?;
        if let Some(ready) = peer.receive(&line).map_err(reject)? {
            let msg: Value = serde_json::from_slice(&line).map_err(reject)?;
            if msg["result"]["platformFamily"] != "windows"
                || msg["result"]["platformOs"] != "windows"
            {
                return Err(ProcessError::Rejected);
            }
            write(io, shared, "initialized", ready)?;
            break;
        }
    }
    write(
        io,
        shared,
        "permissionProfile/list",
        &peer.list_permission_profiles().map_err(reject)?,
    )?;
    if !matches!(
        reply(io, &mut peer, shared, pending)?,
        ReadResult::Permission(Ok(true))
    ) || !selected(b.retained, io.pipes.deadline)
    {
        return Err(ProcessError::Rejected);
    }
    let cfg = AppSessionConfig::for_app(b.helper).map_err(reject)?;
    let capability = shared.images.get().map(|gate| gate.take_capability()).transpose()?;
    let cfg = match &capability {
        Some((port, token)) => cfg.with_chat_images(*port, token.as_str()).map_err(reject)?,
        None => cfg,
    };
    let desktop = shared.desktop.get().map(|gate| gate.take_capability()).transpose()?;
    let cfg = match &desktop {
        Some((port, token)) => cfg.with_desktop_read(*port, token.as_str()).map_err(reject)?,
        None => cfg,
    };
    let cfg = if let Some(gate) = shared.discovery.get() {
        if b.retained.is_some() { return Err(ProcessError::Rejected); }
        let (port, token) = gate.take_capability()?;
        cfg.with_discovery(port, token.as_str()).map_err(reject)?
    } else {
        cfg
    };
    let cfg = if let Some(gate) = shared.workspace_gate.get() {
        if b.retained.is_some() { return Err(ProcessError::Rejected); }
        let (port, token) = gate.take_capability()?;
        cfg.with_workspace(port, token.as_str(), gate.workspace_toolset()?).map_err(reject)?
    } else {
        cfg
    };
    let (method, request) = match b.retained {
        Some(id) => (
            "session/resume",
            peer.resume_app_session(b.cwd, id, b.command, cfg)
                .map_err(reject)?,
        ),
        None => (
            "session/start",
            peer.start_app_session(b.cwd, b.command, cfg)
                .map_err(reject)?,
        ),
    };
    let request = zeroize::Zeroizing::new(request);
    drop(capability);
    drop(desktop);
    {
        let mut life = lifecycle_before(&shared.life, io.pipes.deadline)?;
        if life.opening_cancelled || shared.stopping.load(Ordering::Acquire) {
            return Err(ProcessError::Rejected);
        }
        life.admission = InteractiveOpenAdmission::Unconfirmed;
    }
    pending.arm();
    write(io, shared, method, &request)?;
    drop(request);
    let opened = match reply(io, &mut peer, shared, pending)? {
        ReadResult::Started(Ok(info)) if valid_id(&info.session_id) => info,
        ReadResult::Started(Err(e)) if e.code == -32030 => {
            lifecycle_before(&shared.life, io.pipes.deadline)?.admission = InteractiveOpenAdmission::Rejected;
            return Err(ProcessError::Rejected);
        }
        _ => return Err(ProcessError::Rejected),
    };
    lifecycle_before(&shared.life, io.pipes.deadline)?.admission = InteractiveOpenAdmission::Acknowledged {
        session_id: opened.session_id.clone(),
    };
    write(
        io,
        shared,
        "session/read",
        &peer.read_opened_policy().map_err(reject)?,
    )?;
    let ReadResult::OpenedPolicy(Ok(policy)) = reply(io, &mut peer, shared, pending)? else {
        return Err(ProcessError::Rejected);
    };
    if !policy.matches_restricted_policy || !selected(b.retained, io.pipes.deadline) {
        return Err(ProcessError::Rejected);
    }
    let restored = opened.restored.as_ref();
    pending.usage.bind(shared,&opened.session_id,&opened.view_cursor,restored.and_then(|s|s.context_usage.as_ref()))?;
    pending.primary.restore(restored);
    if let Some(snapshot)=restored {
        pending.primary.restored_active(snapshot,shared,b.project,b.task,&opened.session_id,b.command,pending.events)?;
    }
    let active = restored.and_then(|s| s.active_turn.as_deref());
    let pointers = restored.map_or(&[][..], |s| s.pending_requests.as_slice());
    pending.activate(&opened.session_id, active, pointers)?;
    let children = peer.opened_child_reviews().map_err(reject)?;
    let status = if opened
        .restored
        .as_ref()
        .is_some_and(|s| s.active_turn.is_some())
    {
        "running"
    } else {
        "idle"
    };
    let reviewer = policy.reviewer_attached.ok_or(ProcessError::Rejected)?;
    let stamp = Arc::new((
        b.project.into(),
        b.task.into(),
        opened.session_id.clone(),
        b.command.into(),
        b.retained.is_some(),
        b.seeded,
        status.into(),
        reviewer,
        active.map(str::to_owned),
        !pointers.is_empty(),
    ));
    let info = InteractiveMspOpened {
        project: b.project.into(),
        task: b.task.into(),
        command_id: b.command.into(),
        session_id: opened.session_id,
        resumed: b.retained.is_some(),
        seeded: b.seeded,
        status: status.into(),
        reviewer_attached: reviewer,
        children,
        resume_summary: restored.map(|s| s.summary.clone()).unwrap_or_default(),
        host_version: Some(peer.host_version()),
        stamp,
    };
    Ok((peer, info))
}
fn reject_operation(op: Operation, why: ProcessError) {
    match op {
        Operation::Fork(fork) => fork.reject(why),
        Operation::ReviewStart{reply,..}=>{let _=reply.try_send(Err(why));}
        Operation::StartTurn{reply,..}=>{let _=reply.try_send(Err(why));}
        Operation::Compact { reply, .. } => {
            let _ = reply.try_send(Err(why));
        }
        Operation::Steer { reply, .. } => {
            let _ = reply.try_send(Err(why));
        }
        Operation::ConfirmAccess(reply) | Operation::Engage { reply, .. } => {
            let _ = reply.try_send(Err(why));
        }
        Operation::Pending(reply) => {
            let _ = reply.try_send(Err(why));
        }
        Operation::Respond { reply, .. } => {
            let _ = reply.try_send(Err(why));
        }
        Operation::Review { reply, .. } => {
            let _ = reply.try_send(Err(why));
        }
        Operation::Models {reply:tx,..} => {
            let _ = tx.try_send(Err(why));
        }
        Operation::Inventory(tx) => {
            let _ = tx.try_send(Err(why));
        }
        Operation::Roster(tx) => {
            let _ = tx.try_send(Err(why));
        }
        Operation::Inspect { reply, .. } => {
            let _ = reply.try_send(Err(why));
        }
        Operation::Read { reply, .. } => {
            let _ = reply.try_send(Err(why));
        }
    }
}
fn models_idle(peer:&Handshake,pending:&PendingChannel<'_>,config:&dyn Fn()->bool)->bool{
    pending.fork_idle() && !pending.fork_busy() && !peer.compaction_pending() && config()
        && peer.current_children_idle().unwrap_or(false)
}
fn operate(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    pending: &mut PendingChannel<'_>,
    issued: Issued,
    configuration_current: &dyn Fn() -> bool,
    session: &str,
    shared: &Shared,
    events: &EventSender,
    selected: &dyn Fn(Option<&str>, Instant) -> bool,
) -> Result<(), ProcessError> {
    let Issued {
        operation,
        deadline,
        dispatch,
    } = issued;
    if bounded(deadline).is_err()
        || !selected(Some(session), deadline)
        || shared.stopping.load(Ordering::Acquire)
    {
        reject_operation(operation, ProcessError::Rejected);
        return Ok(());
    }
    // The legacy handshake must remain untouched: do not construct or send a
    // request unless the retained peer itself negotiated the current version.
    if matches!(operation, Operation::Roster(_)) && !roster_supported(Some(peer.host_version())) {
        reject_operation(operation, ProcessError::Rejected);
        return Ok(());
    }
    io.pipes.deadline = deadline;
    match operation {
        Operation::ReviewStart { model, reasoning, reply } => return primary_exchange::review(io,peer,pending,shared,selected,configuration_current,session,model.as_deref(),&reasoning,reply),
        Operation::StartTurn { token, receipt, reply } => return primary_exchange::start(io,peer,pending,shared,events,selected,configuration_current,session,&dispatch,token,receipt,reply),
        _ => (),
    }
    if matches!(operation, Operation::ConfirmAccess(_) | Operation::Models {idle:true,..})
        && !models_idle(peer, pending, configuration_current)
    {
        reject_operation(operation,ProcessError::Rejected);
        return Ok(());
    }
    if let Operation::Fork(fork) = operation {
        if peer.compaction_pending() {
            fork.reject(ProcessError::Rejected);
            return Ok(());
        }
        return fork_exchange::operate(
            io,
            peer,
            pending,
            shared,
            events,
            fork,
            &dispatch,
            deadline,
            selected,
            configuration_current,
        );
    }
    let conflicts_with_fork = match &operation {
        Operation::Steer { .. } | Operation::Respond { .. } | Operation::Engage { .. } => true,
        Operation::Read { receipt, .. } => !matches!(
            receipt.action,
            InteractiveChildAction::Interrupt | InteractiveChildAction::Stop | InteractiveChildAction::Close
        ),
        _ => false,
    };
    if pending.fork_busy() && conflicts_with_fork {
        reject_operation(operation, ProcessError::Rejected);
        return Ok(());
    }
    if let Operation::Pending(reply) = operation {
        let _ = reply.try_send(pending.view(shared));
        return Ok(());
    }
    if let Operation::Review {
        item,
        revision,
        reply,
    } = operation
    {
        let opened = match lifecycle_before(&shared.life, deadline) {
            Ok(life) => life.opened.clone(),
            Err(error) => {
                let _ = reply.try_send(Err(error));
                return Ok(());
            }
        }.ok_or(ProcessError::Disconnected)?;
        let result = peer
            .reviewed_child(&item, revision)
            .map(|target| ReviewedInteractiveChild {
                actor: shared.actor.clone(),
                project: opened.project,
                task: opened.task,
                target,
            })
            .map_err(reject);
        let _ = reply.try_send(result);
        return Ok(());
    }
    if peer.compaction_pending()
        && matches!(
            operation,
            Operation::Steer { .. }
                | Operation::Compact { .. }
                | Operation::Read { .. }
                | Operation::Engage { .. }
                | Operation::Respond { .. }
        )
    {
        reject_operation(operation, ProcessError::Rejected);
        return Ok(());
    }
    let mut operation = operation;
    let lease = if let Operation::Read { token, .. }
    | Operation::Respond { token, .. }
    | Operation::Compact { token, .. }
    | Operation::Steer { token, .. } = &mut operation
    {
        match token.take() {
            Some(token) => match token.acquire(deadline) {
                Ok(lease) => Some(lease),
                Err(_) => {
                    reject_operation(operation, ProcessError::Rejected);
                    return Ok(());
                }
            },
            None if cfg!(test) => None,
            None => {
                reject_operation(operation, ProcessError::Rejected);
                return Ok(());
            }
        }
    } else {
        None
    };
    // Revision notices may have arrived during the source/SQLite check. Apply
    // bytes already available before selecting a native target for this write.
    if matches!(
        operation,
        Operation::Read { .. }
            | Operation::Engage { .. }
            | Operation::Respond { .. }
            | Operation::Steer { .. }
            | Operation::Compact { .. }
    ) {
        let mut caught_up = false;
        for _ in 0..16 {
            let Some(notice) = next(io)? else {
                caught_up = io.pipes.out.is_empty();
                break;
            };
            if pending.ingest(io, peer, shared, &notice)?.is_some()
                || peer.take_read_result().is_some()
            {
                return Err(ProcessError::Rejected);
            }
        }
        if !caught_up {
            reject_operation(operation, ProcessError::Rejected);
            return Ok(());
        }
    }
    if let Operation::Engage { target, reply } = operation {
        // Focus is a notification. Never await a native response or advance
        // any answer/approval state, even when the reviewed question is stale.
        let frame = pending
            .synchronize(peer)
            .and_then(|()| pending.engagement_frame(shared, &target));
        let Ok(frame) = frame else {
            let _ = reply.try_send(Err(ProcessError::Rejected));
            return Ok(());
        };
        if target.session_id() != session
            || peer.compaction_pending()
            || !configuration_current()
            || !selected(Some(session), deadline)
            || shared.stopping.load(Ordering::Acquire)
            || bounded(deadline).is_err()
            || dispatch
                .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            let _ = reply.try_send(Err(ProcessError::Rejected));
            return Ok(());
        }
        let sent = write(io, shared, "userInput/engaged", &frame);
        let _ = reply.try_send(sent);
        return sent;
    }
    let needs_configuration = match &operation {
        Operation::Respond { .. } | Operation::Steer { .. } | Operation::Compact { .. } => true,
        Operation::Read { receipt, .. } => matches!(
            receipt.action,
            InteractiveChildAction::SendMessage
                | InteractiveChildAction::FollowupTask
                | InteractiveChildAction::Reopen
                | InteractiveChildAction::Retry
                | InteractiveChildAction::Skip
        ),
        _ => false,
    };
    // Stop/close/read-only controls still work after a payer signs out.
    if needs_configuration && !matches!(&operation,Operation::Respond{receipt,..} if matches!(receipt.action,PendingResponseAction::DenyAndClose|PendingResponseAction::CancelInput)) {
        if let Err(error)=payer::prove(io,peer,pending,shared,||configuration_current()&&selected(Some(session),deadline)&&dispatch.load(Ordering::Acquire)==0).and_then(|()|primary_exchange::drain(io,peer,pending,shared)) {
            reject_operation(operation,error);return Err(error);
        }
    }
    if needs_configuration && !configuration_current() {
        reject_operation(operation, ProcessError::Rejected);
        return Err(ProcessError::Rejected);
    }
    pending.synchronize(peer)?;
    let mut issued_response = None;
    let request = match &operation {
        Operation::Compact {
            session,
            turn,
            command,
            ..
        } => pending
            .compact(peer, session, turn, command)
            .map(|f| ("session/compact", f)),
        Operation::Steer { receipt, .. } => pending.steer(peer, receipt).map(|f| ("turn/steer", f)),
        Operation::Respond { receipt, .. } => {
            let Ok(s) = pending.prepare(receipt) else {
                reject_operation(operation, ProcessError::Rejected);
                return Ok(());
            };
            let method = s.method();
            issued_response = Some(s.clone());
            peer.submit_pending_response(s).map(|f| (method, f))
        }
        Operation::StartTurn{..} | Operation::ReviewStart{..} | Operation::Review { .. } | Operation::Pending(_) | Operation::Engage { .. } | Operation::Fork(_) => unreachable!(),
        Operation::ConfirmAccess(_) => peer.read_current_access().map(|frame| ("session/read", frame)),
        Operation::Models{..} => peer.read_opened_models().map(|f| ("model/list", f)),
        Operation::Inventory(_) => peer.read_opened_inventory().map(|f| ("mcpServer/list", f)),
        Operation::Roster(_) => peer.read_opened_roster().map(|f| ("subagent/list", f)),
        Operation::Inspect { item, revision, .. } => peer
            .inspect_observed_child(item, *revision)
            .map(|f| ("session/read", f)),
        Operation::Read { receipt, .. } => {
            let input = &receipt.issued.4;
            if input.requires_owned_turn()
                && (receipt.owned_turn.is_none()
                    || receipt.owned_turn.as_deref() != pending.active_turn())
            {
                reject_operation(operation, ProcessError::Rejected);
                return Ok(());
            }
            peer.submit_observed_child(
                &receipt.item_id,
                receipt.revision,
                &receipt.command_id,
                input,
                receipt.owned_turn.as_deref(),
            )
            .map(|f| (receipt.action.method(), f))
        }
    };
    let (method, frame) = match request {
        Ok(v) => v,
        Err(_) => {
            reject_operation(operation, ProcessError::Rejected);
            return Ok(());
        }
    };
    if dispatch
        .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        reject_operation(operation, ProcessError::Rejected);
        // No bytes crossed the pipe. Retire the local protocol with its unsent request.
        return Err(ProcessError::Disconnected);
    }
    let written = write(io, shared, method, &frame);
    drop(lease);
    let outcome = written.and_then(|_| reply(io, peer, shared, pending));
    let valid =
        outcome.is_ok() && selected(Some(session), deadline) && peer.opened_child_reviews().is_ok();
    let fault = outcome.as_ref().err().copied();
    match operation {
        Operation::Compact { reply, .. } => {
            let result = if valid && matches!(outcome, Ok(ReadResult::Compact)) {
                Ok(InteractiveCompaction::observed(
                    shared,
                    session,
                    peer.compaction_view(),
                ))
            } else {
                Err(ProcessError::Disconnected)
            };
            let _ = reply.try_send(result);
        }
        Operation::Steer {
            mut receipt, reply, ..
        } => {
            use musebench_core::msp_handshake::SteeringOutcome;
            let status = match outcome {
                Ok(ReadResult::Steering(SteeringOutcome::Accepted)) if valid => {
                    InteractiveReadStatus::Accepted
                }
                Ok(ReadResult::Steering(SteeringOutcome::Rejected)) => {
                    InteractiveReadStatus::Rejected
                }
                _ => InteractiveReadStatus::Unconfirmed,
            };
            let uncertain = status == InteractiveReadStatus::Unconfirmed;
            receipt.observed(status);
            let _ = reply.try_send(Ok(receipt.clone()));
            events
                .try_send(InteractiveMspEvent::Steering(receipt))
                .map_err(|_| ProcessError::Disconnected)?;
            if uncertain {
                return Err(ProcessError::Disconnected);
            }
        }
        Operation::Respond {
            mut receipt, reply, ..
        } => {
            let status = match outcome {
                Ok(ReadResult::PendingResponse(s)) if valid => s,
                _ => "unknown",
            };
            pending.finish(
                &mut receipt,
                status,
                &issued_response.ok_or(ProcessError::Rejected)?,
            );
            let stop = receipt.status() == "unknown"
                || matches!(receipt.action, PendingResponseAction::DenyAndClose);
            let _ = reply.try_send(Ok(receipt.clone()));
            events
                .try_send(InteractiveMspEvent::PendingResponse(receipt))
                .map_err(|_| ProcessError::Disconnected)?;
            if stop {
                shared.stopping.store(true, Ordering::Release);
            }
        }
        Operation::StartTurn{..} | Operation::ReviewStart{..} | Operation::Review { .. } | Operation::Pending(_) | Operation::Engage { .. } | Operation::Fork(_) => unreachable!(),
        Operation::ConfirmAccess(tx) => {
            let verified = matches!(&outcome, Ok(ReadResult::Session(Ok(policy))) if policy.matches_restricted_policy);
            let idle = matches!(&outcome, Ok(ReadResult::Session(Ok(policy))) if policy.idle);
            let usable = verified && valid && idle && !shared.stopping.load(Ordering::Acquire)
                && models_idle(peer,pending,configuration_current);
            let _ = tx.try_send(if usable { Ok(()) } else { Err(ProcessError::Rejected) });
            if !verified {
                return Err(ProcessError::Rejected);
            }
        }
        Operation::Models{idle,reply:tx} => {
            let result = match outcome {
                Ok(ReadResult::Models(Ok(models))) if valid && (!idle || models_idle(peer,pending,configuration_current)) => Ok(models),
                _ => Err(fault.unwrap_or(ProcessError::Rejected)),
            };
            let _ = tx.try_send(result);
        }
        Operation::Inventory(tx) => {
            let _ = tx.try_send(inventory_reply(outcome, valid));
        }
        Operation::Roster(tx) => {
            let _ = tx.try_send(roster_reply(outcome, valid));
        }
        Operation::Inspect {
            item,
            revision,
            reply,
        } => {
            let result = match outcome {
                Ok(ReadResult::ChildInspection(ChildReadReply::Verified(read)))
                    if valid
                        && peer.reviewed_child(&item, revision).as_ref() == Ok(&read.target) =>
                {
                    Ok(read)
                }
                _ => Err(fault.unwrap_or(ProcessError::Rejected)),
            };
            let _ = reply.try_send(result);
        }
        Operation::Read {
            mut receipt, reply, ..
        } => {
            receipt.status = match outcome {
                Ok(ReadResult::ChildResult(ChildReadReply::Verified(ack)))
                    if valid
                        && ack.command_id == receipt.command_id
                        && ack.action == receipt.action
                        && ack.target.item_id == receipt.item_id
                        && ack.target.revision == receipt.revision
                        && ack.target.parent_session == session =>
                {
                    InteractiveReadStatus::Accepted
                }
                Ok(ReadResult::ChildResult(ChildReadReply::Refused(e))) if e.code == -32030 => {
                    InteractiveReadStatus::Rejected
                }
                _ => InteractiveReadStatus::Unconfirmed,
            };
            receipt.observed = receipt.status.clone();
            let uncertain = receipt.status == InteractiveReadStatus::Unconfirmed;
            let _ = reply.try_send(Ok(receipt.clone()));
            events
                .try_send(InteractiveMspEvent::ReadResult(receipt))
                .map_err(|_| ProcessError::Disconnected)?;
            if uncertain {
                return Err(ProcessError::Disconnected);
            }
        }
    }
    if let Some(e) = fault {
        return Err(e);
    }
    Ok(())
}
pub(super) fn serve(
    io: &mut CatalogIo<'_>,
    binding: Binding<'_>,
    deadline: Instant,
    shared: &Shared,
    commands: &Receiver<Issued>,
    events: &EventSender,
    selected: &dyn Fn(Option<&str>, Instant) -> bool,
) -> Result<Handshake, ProcessError> {
    io.pipes.deadline = deadline;
    let mut pending = PendingChannel::new(binding.project, binding.task, binding.retained, events);
    let (mut peer, info) = open(io, &binding, shared, &mut pending, selected)?;
    let mut published_queue: Arc<[QueueRow]> = peer.queue_progress().into();
    *shared.restored_queue.lock().map_err(reject)? = published_queue.clone();
    let mut last_compaction = None;
    let mut pending_generation = if pending.generation() == 0 && info.active_turn_id().is_none() {
        Some(0)
    } else {
        None
    };
    let mut children = info.children.clone();
    let session = info.session_id.clone();
    {
        let mut life = shared.life.lock().unwrap();
        if life.opening_cancelled {
            return Err(ProcessError::Disconnected);
        }
        life.opened = Some(info);
        shared.wake.notify_all();
    }
    loop {
        if shared.stopping.load(Ordering::Acquire) {
            peer.begin_close().map_err(reject)?;
            return Ok(peer);
        }
        io.pipes.deadline = Instant::now() + Duration::from_secs(5);
        // Fixed per-frame and per-batch bounds. No background provider command;
        // the actor only consumes notifications until the caller requests a read.
        for _ in 0..16 {
            let Some(frame) = next(io)? else {
                break;
            };
            pending.ingest(io, &mut peer, shared, &frame)?;
            if peer.take_read_result().is_some() {
                return Err(ProcessError::Rejected);
            }
        }
        if pending.usage.dirty() && selected(Some(&session),Instant::now()+Duration::from_secs(2)) {
            pending.usage.flush(events)?;
        }
        pending.sync_resumed_pause();
        if pending.primary.dirty() {
            if selected(Some(&session),Instant::now()+Duration::from_secs(2)) {
                pending.primary.flush()?;
            } else if !pending.primary.waiting_for_restore_confirmation() {
                return Err(ProcessError::Rejected);
            }
            // An existing stream can already contain items before its opening receipt
            // transfers from the startup transaction to the confirmed workspace owner.
        }
        pending.synchronize(&mut peer)?;
        let current = peer.opened_child_reviews().map_err(reject)?;
        let context = peer.compaction_view();
        if (context.terminal_turn.is_some() || !context.history.is_empty())
            && last_compaction.as_ref() != Some(&context)
            && selected(Some(&session), Instant::now() + Duration::from_secs(2))
        {
            events
                .try_send(InteractiveMspEvent::Compaction(
                    InteractiveCompaction::observed(shared, &session, context.clone()),
                ))
                .map_err(|_| ProcessError::Disconnected)?;
            last_compaction = Some(context);
        }
        if current != children {
            if selected(Some(&session), Instant::now() + Duration::from_secs(2)) {
                events
                    .try_send(InteractiveMspEvent::Children(current.clone()))
                    .map_err(|_| ProcessError::Disconnected)?;
                children = current;
            }
        }
        if pending_generation != Some(pending.generation())
            && selected(Some(&session), Instant::now() + Duration::from_secs(2))
        {
            events
                .try_send(InteractiveMspEvent::Pending(pending.view(shared)?))
                .map_err(|_| ProcessError::Disconnected)?;
            pending_generation = Some(pending.generation());
        }
        peer.finish_retained_batch().map_err(reject)?;
        if peer.queue_progress() != published_queue.as_ref()
            && selected(Some(&session), Instant::now() + Duration::from_secs(2))
        {
            published_queue = peer.queue_progress().into();
            pending.primary.queue_held = published_queue.iter().any(|row| row.pending());
            *shared.restored_queue.lock().map_err(reject)? = published_queue.clone();
        }
        pending.refresh_tool_turn(shared);
        match commands.try_recv() {
            Ok(op) => operate(
                io,
                &mut peer,
                &mut pending,
                op,
                binding.configuration_current,
                &session,
                shared,
                events,
                selected,
            )?,
            Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(20)),
            Err(TryRecvError::Disconnected) => {
                peer.begin_close().map_err(reject)?;
                return Ok(peer);
            }
        }
    }
}
