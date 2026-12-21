use super::*;

// This proof belongs to this owned connection and one imminent operation.
// Never cache accountLogin across turns or treat an API key as subscription.
pub(super) fn prove(
    io: &mut CatalogIo<'_>,
    peer: &mut Handshake,
    pending: &mut PendingChannel<'_>,
    shared: &Shared,
    current: impl Fn() -> bool,
) -> Result<(), ProcessError> {
    if !io.account_payer {
        return Ok(());
    }
    let original_deadline = io.pipes.deadline;
    io.pipes.deadline = original_deadline.min(Instant::now() + Duration::from_secs(3));
    let result = (|| {
        if !current() || shared.stopping.load(Ordering::Acquire) {
            return Err(ProcessError::Rejected);
        }
        for count in 0..=64 {
            let Some(frame) = next(io)? else {
                break;
            };
            if count == 64
                || pending.ingest(io, peer, shared, &frame)?.is_some()
                || peer.take_read_result().is_some()
            {
                return Err(ProcessError::Rejected);
            }
        }
        if !io.pipes.out.is_empty() {
            return Err(ProcessError::Rejected);
        }
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(reject)?;
        let id = format!(
            "native-payer-{}",
            nonce.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        let request =
            serde_json::json!({"jsonrpc":"2.0","id":id,"method":"account/read","params":{}});
        io.write_while_current(&request, || {
            current() && !shared.stopping.load(Ordering::Acquire)
        })?;
        for _ in 0..64 {
            if !current() {
                return Err(ProcessError::Rejected);
            }
            let frame = receive(io, shared)?;
            if frame.len() > 32768 {
                return Err(ProcessError::Rejected);
            }
            let value: Value = serde_json::from_slice(&frame).map_err(reject)?;
            if value
                .get("id")
                .is_some_and(|v| v.as_str() == Some(id.as_str()))
            {
                if value["jsonrpc"] != "2.0"
                    || value.get("method").is_some()
                    || value.get("error").is_some()
                    || value["result"]["state"] != "accountLogin"
                {
                    return Err(ProcessError::Rejected);
                }
                return if current() {
                    Ok(())
                } else {
                    Err(ProcessError::Rejected)
                };
            }
            if pending.ingest(io, peer, shared, &frame)?.is_some()
                || peer.take_read_result().is_some()
            {
                return Err(ProcessError::Rejected);
            }
        }
        Err(ProcessError::Rejected)
    })();
    io.pipes.deadline = original_deadline;
    if result.is_err() {
        shared.stopping.store(true, Ordering::Release);
    }
    result
}
