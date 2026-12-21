//! Synchronous bounded bridge, intended to run on a service worker, never GPUI's UI thread.
pub mod code_client;
pub use musebench_core::{msp_handshake, msp_inventory, msp_models, msp_open, msp_restore};
use musebench_core::protocol::*;
use musebench_platform::process::{CleanupReceipt, OwnedHost, ProcessError};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

/// One owned raw body and its parsed JSON value.
pub type RawFrame = (Zeroizing<Vec<u8>>, Value);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    Rejected,
    Conflict,
    Stale,
    Disconnected,
    UnknownOutcome,
}
impl HostError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Rejected => "rejected",
            Self::Conflict => "conflict",
            Self::Stale => "stale",
            Self::Disconnected => "disconnected",
            Self::UnknownOutcome => "unknown",
        }
    }
}
impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for HostError {}

pub fn encode_frame(value: &impl Serialize) -> Result<Vec<u8>, HostError> {
    // Serialize into our own guard so a serializer error also wipes a partial body.
    let mut body = SensitiveBytes(Vec::new());
    serde_json::to_writer(&mut body, value).map_err(|_| HostError::Rejected)?;
    if body.0.is_empty() || body.0.len() > MAX_FRAME_BYTES {
        return Err(HostError::Rejected);
    }
    let mut frame = Vec::with_capacity(body.0.len() + 4);
    frame.extend_from_slice(&(body.0.len() as u32).to_le_bytes());
    frame.extend_from_slice(&body.0);
    // The returned frame remains live for its caller; only the body copy ends here.
    Ok(frame)
}

fn wipe_slice(bytes: &mut [u8]) {
    bytes.zeroize();
    #[cfg(test)]
    sensitive_transport_tests::observe_wipe(bytes);
}
fn wipe_vec(bytes: &mut Vec<u8>) {
    wipe_slice(bytes.as_mut_slice());
    // Also wipe spare capacity before releasing/reusing the allocation.
    bytes.zeroize();
}
struct SensitiveBytes(Vec<u8>);
// Bound serialization while it is happening, not after an arbitrarily large
// serializer has already allocated its output. Partial writes let write_all
// report an error at the limit while retaining the wipe-on-drop guarantee.
impl std::io::Write for SensitiveBytes {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let remaining = MAX_FRAME_BYTES.saturating_sub(self.0.len());
        if remaining == 0 && !bytes.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large"));
        }
        let count = bytes.len().min(remaining);
        self.0.extend_from_slice(&bytes[..count]);
        Ok(count)
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}
impl SensitiveBytes {
    fn into_inner(mut self) -> Vec<u8> {
        std::mem::take(&mut self.0)
    }
}
impl Drop for SensitiveBytes {
    fn drop(&mut self) {
        wipe_vec(&mut self.0);
    }
}

fn serialized_len(value: &impl Serialize) -> Result<usize, HostError> {
    let mut bytes = SensitiveBytes(Vec::new());
    serde_json::to_writer(&mut bytes, value).map_err(|_| HostError::Rejected)?;
    Ok(bytes.0.len())
}
#[derive(Default)]
pub struct FrameDecoder {
    header: [u8; 4],
    header_len: usize,
    body: Vec<u8>,
    size: usize,
    failed: bool,
}
impl FrameDecoder {
    fn clear_frame(&mut self) {
        wipe_slice(&mut self.header);
        self.header_len = 0;
        wipe_vec(&mut self.body);
        self.size = 0;
    }
    pub fn push(&mut self, mut bytes: &[u8]) -> Result<Vec<Value>, HostError> {
        if self.failed {
            return Err(HostError::Disconnected);
        }
        let result = (|| {
            let mut messages = Vec::new();
            while !bytes.is_empty() {
                if self.header_len < 4 {
                    let n = (4 - self.header_len).min(bytes.len());
                    self.header[self.header_len..self.header_len + n].copy_from_slice(&bytes[..n]);
                    self.header_len += n;
                    bytes = &bytes[n..];
                    if self.header_len < 4 {
                        continue;
                    }
                    self.size = u32::from_le_bytes(self.header) as usize;
                    if self.size == 0 || self.size > MAX_FRAME_BYTES {
                        return Err(HostError::Rejected);
                    }
                    self.body = Vec::with_capacity(self.size);
                }
                let n = (self.size - self.body.len()).min(bytes.len());
                self.body.extend_from_slice(&bytes[..n]);
                bytes = &bytes[n..];
                if self.body.len() == self.size {
                    let value: Value =
                        serde_json::from_slice(&self.body).map_err(|_| HostError::Rejected)?;
                    if !value.is_object() {
                        return Err(HostError::Rejected);
                    }
                    messages.push(value);
                    self.clear_frame();
                }
            }
            Ok(messages)
        })();
        if result.is_err() {
            self.failed = true;
            self.clear_frame();
        }
        result
    }
    /// Consume at most one frame. The caller owns and must retain the zeroizing
    /// raw JSON body until any raw-domain validation is complete. This does not
    /// change the all-or-error batch semantics of `push` or admit a domain.
    pub fn push_one(&mut self, input: &mut &[u8]) -> Result<Option<RawFrame>, HostError> {
        if self.failed {
            return Err(HostError::Disconnected);
        }
        let mut bytes = *input;
        let result = (|| {
            while !bytes.is_empty() {
                if self.header_len < 4 {
                    let n = (4 - self.header_len).min(bytes.len());
                    self.header[self.header_len..self.header_len + n].copy_from_slice(&bytes[..n]);
                    self.header_len += n;
                    bytes = &bytes[n..];
                    if self.header_len < 4 {
                        continue;
                    }
                    self.size = u32::from_le_bytes(self.header) as usize;
                    if self.size == 0 || self.size > MAX_FRAME_BYTES {
                        return Err(HostError::Rejected);
                    }
                    self.body = Vec::with_capacity(self.size);
                }
                let n = (self.size - self.body.len()).min(bytes.len());
                self.body.extend_from_slice(&bytes[..n]);
                bytes = &bytes[n..];
                if self.body.len() == self.size {
                    let value: Value =
                        serde_json::from_slice(&self.body).map_err(|_| HostError::Rejected)?;
                    if !value.is_object() {
                        return Err(HostError::Rejected);
                    }
                    let raw = Zeroizing::new(std::mem::take(&mut self.body));
                    self.clear_frame();
                    return Ok(Some((raw, value)));
                }
            }
            Ok(None)
        })();
        *input = bytes;
        if result.is_err() {
            self.failed = true;
            self.clear_frame();
        }
        result
    }
    /// Capacity of the currently buffered raw body, for shared actor budgeting.
    pub fn buffered_capacity(&self) -> usize {
        self.body.capacity()
    }
    pub fn finish(&mut self) -> Result<(), HostError> {
        let truncated = self.failed || self.header_len != 0;
        self.clear_frame();
        if truncated {
            self.failed = true;
            Err(HostError::Rejected)
        } else {
            Ok(())
        }
    }
}
impl Drop for FrameDecoder {
    fn drop(&mut self) {
        self.clear_frame();
    }
}
struct Pending {
    request: HostRequest,
    bytes: usize,
}
/// Tracks receipt identity and bounds independently of the transport. Reservations
/// last until completion; responses and text chunks are never coalesced.
pub struct PendingRequests {
    generation: String,
    next_id: u64,
    pending: BTreeMap<String, Pending>,
    bytes: usize,
    complete: BTreeMap<String, Result<HostResponse, HostError>>,
    response_bytes: usize,
    invalidations: VecDeque<Invalidation>,
    last_invalidation: Revision,
    disconnected: bool,
}
impl PendingRequests {
    pub fn new(generation: String) -> Result<Self, HostError> {
        if !valid_identifier(&generation) {
            return Err(HostError::Rejected);
        }
        Ok(Self {
            generation,
            next_id: 0,
            pending: BTreeMap::new(),
            bytes: 0,
            complete: BTreeMap::new(),
            response_bytes: 0,
            invalidations: VecDeque::new(),
            last_invalidation: Revision(0),
            disconnected: false,
        })
    }
    fn reserve_bytes(&mut self, bytes: usize) -> Result<(), HostError> {
        if bytes > MAX_QUEUE_BYTES.saturating_sub(self.bytes) {
            return Err(HostError::Rejected);
        }
        self.bytes += bytes;
        Ok(())
    }
    pub fn enqueue(&mut self, request: HostRequest) -> Result<(String, Vec<u8>), HostError> {
        if self.disconnected {
            return Err(HostError::Disconnected);
        }
        if self.pending.len() + self.complete.len() >= MAX_IN_FLIGHT || !request.validate() {
            return Err(HostError::Rejected);
        }
        self.next_id = self.next_id.checked_add(1).ok_or(HostError::Rejected)?;
        let id = self.next_id.to_string();
        // Explicit fields preserve the JS golden envelope order.
        #[derive(Serialize)]
        struct Envelope<'a> {
            protocol: u8,
            generation: &'a str,
            #[serde(rename = "requestId")]
            request_id: &'a str,
            kind: &'static str,
            #[serde(flatten)]
            request: &'a HostRequest,
        }
        let bytes = SensitiveBytes(encode_frame(&Envelope {
            protocol: PROTOCOL,
            generation: &self.generation,
            request_id: &id,
            kind: "request",
            request: &request,
        })?);
        self.reserve_bytes(bytes.0.len())?;
        self.pending.insert(
            id.clone(),
            Pending {
                request,
                bytes: bytes.0.len(),
            },
        );
        Ok((id, bytes.into_inner()))
    }
    pub fn accept(&mut self, value: Value) -> Result<(), HostError> {
        let object = value.as_object().ok_or(HostError::Rejected)?;
        if value["protocol"] != PROTOCOL || value["generation"] != self.generation {
            return Err(HostError::Rejected);
        }
        match value["kind"].as_str() {
            Some("state.invalidated") => {
                if object.keys().any(|k| {
                    ![
                        "protocol",
                        "generation",
                        "kind",
                        "revision",
                        "changedTaskIds",
                        "resync",
                    ]
                    .contains(&k.as_str())
                }) {
                    return Err(HostError::Rejected);
                }
                let event:Invalidation=serde_json::from_value(json!({"revision":value["revision"],"changedTaskIds":value["changedTaskIds"],"resync":value["resync"]})).map_err(|_|HostError::Rejected)?;
                if event.changed_task_ids.len() > 100
                    || !event.changed_task_ids.iter().all(|s| valid_identifier(s))
                    || event.revision < self.last_invalidation
                {
                    return Err(HostError::Rejected);
                }
                self.last_invalidation = event.revision;
                // Only invalidations are coalescible. Preserve identities when collapsing.
                if let Some(previous) = self.invalidations.pop_back() {
                    let mut latest = event;
                    latest.resync |= previous.resync;
                    for id in previous.changed_task_ids {
                        if !latest.changed_task_ids.contains(&id) {
                            latest.changed_task_ids.push(id);
                        }
                    }
                    if latest.changed_task_ids.len() > 100 {
                        latest.changed_task_ids.truncate(100);
                        latest.resync = true;
                    }
                    self.invalidations.push_back(latest);
                } else {
                    self.invalidations.push_back(event);
                }
                Ok(())
            }
            Some("response") => {
                if object.keys().any(|k| {
                    ![
                        "protocol",
                        "generation",
                        "kind",
                        "requestId",
                        "result",
                        "error",
                    ]
                    .contains(&k.as_str())
                }) || object.contains_key("result") == object.contains_key("error")
                {
                    return Err(HostError::Rejected);
                }
                let id = value["requestId"]
                    .as_str()
                    .filter(|s| valid_identifier(s))
                    .ok_or(HostError::Rejected)?;
                let pending = self.pending.get(id).ok_or(HostError::Rejected)?;
                let result = if let Some(error) = object.get("error") {
                    if error.as_object().is_none_or(|e| e.len() != 2)
                        || !error["message"].is_string()
                    {
                        return Err(HostError::Rejected);
                    }
                    Err(match error["code"].as_str() {
                        Some("rejected") => HostError::Rejected,
                        Some("conflict") => HostError::Conflict,
                        Some("stale") => HostError::Stale,
                        _ => return Err(HostError::Rejected),
                    })
                } else {
                    Ok(decode_response(
                        &pending.request,
                        value["result"].clone(),
                        &self.generation,
                    )?)
                };
                let response_bytes = serialized_len(&value)?;
                if response_bytes > MAX_QUEUE_BYTES.saturating_sub(self.response_bytes) {
                    return Err(HostError::Rejected);
                }
                self.response_bytes += response_bytes;
                let pending = self.pending.remove(id).unwrap();
                self.bytes -= pending.bytes;
                self.complete.insert(id.into(), result);
                Ok(())
            }
            _ => Err(HostError::Rejected),
        }
    }
    pub fn take_response(&mut self, id: &str) -> Option<Result<HostResponse, HostError>> {
        let result = self.complete.remove(id);
        // At most 32 receipts. Reset the conservative aggregate reservation only
        // after all have been consumed, so no receipt is discarded to free space.
        if self.complete.is_empty() {
            self.response_bytes = 0;
        }
        result
    }
    pub fn take_invalidation(&mut self) -> Option<Invalidation> {
        self.invalidations.pop_front()
    }
    pub fn disconnect(&mut self) -> BTreeMap<String, HostError> {
        self.disconnected = true;
        let errors = self
            .pending
            .iter()
            .map(|(id, p)| {
                (
                    id.clone(),
                    if p.request.is_mutation() {
                        HostError::UnknownOutcome
                    } else {
                        HostError::Disconnected
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        for (id, error) in &errors {
            self.complete.insert(id.clone(), Err(error.clone()));
        }
        self.pending.clear();
        self.bytes = 0;
        errors
    }
}
fn decode_response(
    request: &HostRequest,
    value: Value,
    generation: &str,
) -> Result<HostResponse, HostError> {
    macro_rules! decode {
        ($t:ty) => {
            serde_json::from_value::<$t>(value.clone()).map_err(|_| HostError::Rejected)?
        };
    }
    Ok(match request {
        HostRequest::Hello(_) => {
            let h = decode!(HelloReceipt);
            let expected = [
                "hello",
                "snapshot.read",
                "history.read",
                "messageText.read",
                "draft.save",
                "state.ack",
                "shutdown",
            ];
            if h.protocol != PROTOCOL
                || h.generation != generation
                || !h.capabilities.fixture
                || !h.capabilities.history
                || !h.capabilities.drafts
                || h.capabilities.real_providers
                || h.methods.len() != expected.len()
                || !expected.iter().all(|m| h.methods.iter().any(|s| s == m))
            {
                return Err(HostError::Rejected);
            }
            HostResponse::Hello(h)
        }
        HostRequest::SnapshotRead(_) => {
            let s = decode!(Snapshot);
            if s.projects.len() > 1000
                || s.tasks.len() > 1000
                || s.drafts.len() > 2000
                || s.projects.iter().any(|p| !valid_identifier(&p.id))
                || s.tasks
                    .iter()
                    .any(|t| !valid_identifier(&t.id) || !valid_identifier(&t.project_id))
                || s.drafts.iter().any(|d| {
                    d.text.encode_utf16().count() > 16000
                        || !valid_identifier(&d.project_id)
                        || !valid_identifier(&d.draft_revision)
                        || d.task_id.as_ref().is_some_and(|s| !valid_identifier(s))
                })
            {
                return Err(HostError::Rejected);
            }
            HostResponse::Snapshot(s)
        }
        HostRequest::HistoryRead(_) => {
            let page = decode!(HistoryPage);
            if serialized_len(&value)? > 512 * 1024
                || !valid_cursor(&page.next_cursor)
                || page.messages.len() > 100
                || page.messages.iter().any(|m| {
                    m.text_preview.len() > 8192
                        || !valid_identifier(&m.id)
                        || m.body_ref.len() > 4096
                        || m.attachments.len() > 20
                })
            {
                return Err(HostError::Rejected);
            }
            HostResponse::History(page)
        }
        HostRequest::MessageTextRead(_) => {
            let chunk = decode!(TextChunk);
            if chunk.text.len() > 65536
                || chunk.record_revision.len() != 64
                || !valid_cursor(&chunk.next_cursor)
            {
                return Err(HostError::Rejected);
            }
            HostResponse::Text(chunk)
        }
        HostRequest::DraftSave(d) => {
            let receipt = decode!(DraftReceipt);
            if receipt.project_id != d.project_id
                || receipt.task_id != d.task_id
                || !receipt.durable
                || !valid_identifier(&receipt.draft_revision)
            {
                return Err(HostError::Rejected);
            }
            HostResponse::Draft(receipt)
        }
        HostRequest::StateAck(_) => HostResponse::Ack(decode!(AckReceipt)),
        HostRequest::Shutdown(_) => {
            let receipt = decode!(ShutdownReceipt);
            if !receipt.persistence_drained || receipt.termination != "owner-must-confirm" {
                return Err(HostError::Rejected);
            }
            HostResponse::Shutdown(receipt)
        }
    })
}

pub struct HostClient {
    host: OwnedHost,
    pending: PendingRequests,
    decoder: FrameDecoder,
    timeout: Duration,
    closing: bool,
}
impl HostClient {
    fn disconnect(&mut self) {
        // A transport failure also ends any incomplete frame's lifetime.
        let _ = self.decoder.finish();
        self.pending.disconnect();
    }
    pub fn connect(host: OwnedHost, timeout: Duration) -> Result<Self, HostError> {
        if timeout.is_zero() || timeout > Duration::from_secs(60) {
            return Err(HostError::Rejected);
        }
        let pending = PendingRequests::new(host.generation().into())?;
        let mut client = Self {
            host,
            pending,
            decoder: FrameDecoder::default(),
            timeout,
            closing: false,
        };
        client.request(HostRequest::Hello(Hello {
            capabilities: vec!["fixture".into(), "history".into(), "drafts".into()],
        }))?;
        Ok(client)
    }
    pub fn begin_request(&mut self, request: HostRequest) -> Result<String, HostError> {
        if self.closing {
            return Err(HostError::Disconnected);
        }
        let (id, bytes) = self.pending.enqueue(request)?;
        let bytes = SensitiveBytes(bytes);
        if self.host.write_frame(&bytes.0).is_err() {
            self.disconnect();
        }
        Ok(id)
    }
    pub fn request(&mut self, request: HostRequest) -> Result<HostResponse, HostError> {
        let id = self.begin_request(request)?;
        self.receive(&id)
    }
    pub fn receive(&mut self, id: &str) -> Result<HostResponse, HostError> {
        let deadline = Instant::now() + self.timeout;
        loop {
            if let Some(result) = self.pending.take_response(id) {
                return result;
            }
            match self
                .host
                .read_stdout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(Some(bytes)) => {
                    let bytes = SensitiveBytes(bytes);
                    let valid = self.decoder.push(&bytes.0).and_then(|frames| {
                        for frame in frames {
                            self.pending.accept(frame)?;
                        }
                        Ok(())
                    });
                    drop(bytes);
                    if valid.is_err() {
                        self.disconnect();
                        let _ = self.host.stop();
                    }
                }
                _ => {
                    self.disconnect();
                    let _ = self.host.stop();
                }
            }
            if Instant::now() >= deadline {
                self.disconnect();
                let _ = self.host.stop();
            }
            if let Some(result) = self.pending.take_response(id) {
                return result;
            }
            if self.pending.disconnected {
                return Err(HostError::Disconnected);
            }
        }
    }
    pub fn take_invalidation(&mut self) -> Option<Invalidation> {
        self.pending.take_invalidation()
    }
    /// Wait for bounded host output without issuing a request. Service workers
    /// use this for idle invalidations; callers acknowledge only applied state.
    pub fn poll(&mut self, timeout: Duration) -> Result<bool, HostError> {
        match self.host.read_stdout(timeout) {
            Ok(Some(bytes)) => {
                let bytes = SensitiveBytes(bytes);
                let valid = self.decoder.push(&bytes.0).and_then(|frames| {
                    for frame in frames {
                        self.pending.accept(frame)?;
                    }
                    Ok(())
                });
                drop(bytes);
                if valid.is_err() {
                    self.disconnect();
                    let _ = self.host.stop();
                    return Err(HostError::Disconnected);
                }
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(_) => {
                self.disconnect();
                let _ = self.host.stop();
                Err(HostError::Disconnected)
            }
        }
    }
    pub fn cleanup_confirmed(&self) -> bool {
        self.host.cleanup_confirmed()
    }
    pub fn abort_owned(&mut self) -> Result<(), HostError> {
        self.closing = true;
        self.disconnect();
        self.host
            .stop()
            .map(|_| ())
            .map_err(|_| HostError::UnknownOutcome)
    }
    pub fn shutdown(&mut self) -> Result<ShutdownReceipt, HostError> {
        let response = self.request(HostRequest::Shutdown(Shutdown {
            reason: Some("pilot close".into()),
        }));
        self.closing = true;
        // A drained controller response does not make a forced Job stop normal.
        // The platform retains authority when the normal-exit fence fails.
        let cleanup = self.host.confirm_normal_exit(Duration::from_secs(8));
        let result = normal_shutdown_receipt(response, cleanup);
        if result.is_err() {
            self.disconnect();
        }
        result
    }
}

fn normal_shutdown_receipt(
    response: Result<HostResponse, HostError>,
    cleanup: Result<CleanupReceipt, ProcessError>,
) -> Result<ShutdownReceipt, HostError> {
    match (response, cleanup) {
        (Ok(HostResponse::Shutdown(mut receipt)), Ok(cleanup))
            if receipt.persistence_drained
                && receipt.termination == "owner-must-confirm"
                && cleanup.reason == "rootExit"
                && cleanup.root_exit == Some(0)
                && cleanup.helper_exit == 0
                && cleanup.active_processes == 0 =>
        {
            // Local bridge result only; the inherited wire receipt remains the
            // existing owner-must-confirm contract validated before this point.
            receipt.termination = "normal-root-exit".into();
            Ok(receipt)
        }
        _ => Err(HostError::UnknownOutcome),
    }
}

#[cfg(test)]
mod normal_shutdown_tests {
    use super::*;

    fn response(drained: bool) -> Result<HostResponse, HostError> {
        Ok(HostResponse::Shutdown(ShutdownReceipt {
            persistence_drained: drained,
            termination: "owner-must-confirm".into(),
        }))
    }
    fn cleanup() -> CleanupReceipt {
        CleanupReceipt {
            root_exit: Some(0),
            helper_exit: 0,
            active_processes: 0,
            reason: "rootExit".into(),
        }
    }
    #[test]
    fn drained_ack_requires_actual_normal_zero_exit() {
        let receipt = normal_shutdown_receipt(response(true), Ok(cleanup())).unwrap();
        assert!(receipt.persistence_drained);
        assert_eq!(receipt.termination, "normal-root-exit");
        assert_eq!(
            normal_shutdown_receipt(response(false), Ok(cleanup())).unwrap_err(),
            HostError::UnknownOutcome
        );
    }
    #[test]
    fn forced_or_unknown_cleanup_never_promotes_a_drained_ack() {
        for receipt in [
            CleanupReceipt {
                reason: "stopRequested".into(),
                ..cleanup()
            },
            CleanupReceipt {
                root_exit: Some(130),
                ..cleanup()
            },
            CleanupReceipt {
                root_exit: None,
                ..cleanup()
            },
            CleanupReceipt {
                helper_exit: 125,
                ..cleanup()
            },
            CleanupReceipt {
                active_processes: 1,
                ..cleanup()
            },
        ] {
            assert_eq!(
                normal_shutdown_receipt(response(true), Ok(receipt)).unwrap_err(),
                HostError::UnknownOutcome
            );
        }
        assert_eq!(
            normal_shutdown_receipt(response(true), Err(ProcessError::CleanupUnknown)).unwrap_err(),
            HostError::UnknownOutcome
        );
        assert_eq!(
            normal_shutdown_receipt(Err(HostError::UnknownOutcome), Ok(cleanup())).unwrap_err(),
            HostError::UnknownOutcome
        );
        // A wire-supplied local tag cannot replace actual bridge confirmation.
        assert_eq!(
            normal_shutdown_receipt(
                Ok(HostResponse::Shutdown(ShutdownReceipt {
                    persistence_drained: true,
                    termination: "normal-root-exit".into(),
                })),
                Ok(cleanup()),
            )
            .unwrap_err(),
            HostError::UnknownOutcome
        );
    }
}
impl From<ProcessError> for HostError {
    fn from(_: ProcessError) -> Self {
        HostError::Disconnected
    }
}

#[cfg(test)]
mod sensitive_transport_tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static WIPES: RefCell<Vec<(usize, bool)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn observe_wipe(bytes: &[u8]) {
        WIPES.with(|events| {
            events
                .borrow_mut()
                .push((bytes.len(), bytes.iter().all(|b| *b == 0)))
        });
    }

    fn reset() {
        WIPES.with(|events| events.borrow_mut().clear());
    }
    fn assert_wiped_at_least(len: usize) {
        WIPES.with(|events| {
            let events = events.borrow();
            assert!(
                events.iter().any(|(n, zero)| *n >= len && *zero),
                "missing wipe of {len} bytes: {events:?}"
            );
            assert!(events.iter().all(|(_, zero)| *zero));
        });
    }

    #[test]
    fn sensitive_decoder_wipes_after_success_and_keeps_returned_value() {
        let mut decoder = FrameDecoder::default();
        reset();
        let values = decoder.push(b"\x0e\0\0\0{\"key\":\"test\"}").unwrap();
        assert_eq!(values, vec![json!({"key":"test"})]);
        assert_wiped_at_least(14);
        assert_eq!(decoder.header, [0; 4]);
        decoder.finish().unwrap();
    }

    #[test]
    fn sensitive_raw_frame_wipes_owned_body_and_decoder_error_paths() {
        let mut decoder = FrameDecoder::default();
        let mut input = b"\x0e\0\0\0{\"key\":\"test\"}".as_slice();
        let (mut raw, value) = decoder.push_one(&mut input).unwrap().unwrap();
        assert_eq!(value, json!({"key":"test"}));
        assert_eq!(raw.as_slice(), b"{\"key\":\"test\"}");
        assert!(decoder.body.is_empty());
        assert_eq!(decoder.header, [0; 4]);
        raw.zeroize();
        assert!(raw.is_empty());
        reset();
        let mut decoder = FrameDecoder::default();
        let mut bad = b"\x02\0\0\0{x".as_slice();
        assert!(decoder.push_one(&mut bad).is_err());
        assert_wiped_at_least(2);
        reset();
        let mut decoder = FrameDecoder::default();
        let mut partial = b"\x0e\0\0\0{\"key".as_slice();
        assert!(decoder.push_one(&mut partial).unwrap().is_none());
        drop(decoder);
        assert_wiped_at_least(5);
    }
    #[test]
    fn sensitive_decoder_wipes_malformed_truncated_and_drop_paths() {
        for bytes in [
            b"\x0e\0\0\0{\"key\":\"test\"?".as_slice(),
            b"\x0e\0\0\0{\"key\":\"test".as_slice(),
            b"\x0e\0".as_slice(),
        ] {
            reset();
            let mut decoder = FrameDecoder::default();
            let _ = decoder.push(bytes);
            assert!(decoder.finish().is_err());
            assert!(decoder.body.is_empty());
            assert_eq!(decoder.header, [0; 4]);
            assert_wiped_at_least(if bytes.len() > 4 { bytes.len() - 4 } else { 4 });
            assert!(decoder.push(b"x").is_err());
        }
        reset();
        let mut decoder = FrameDecoder::default();
        decoder.push(b"\x0e\0\0\0{\"key\":\"test").unwrap();
        drop(decoder);
        assert_wiped_at_least(12);
    }

    #[test]
    fn sensitive_writer_stops_at_frame_limit() {
        use std::io::Write;
        let mut body = SensitiveBytes(Vec::new());
        let input = vec![b'x'; MAX_FRAME_BYTES + 1];
        assert!(body.write_all(&input).is_err());
        assert_eq!(body.0.len(), MAX_FRAME_BYTES);
    }

    #[test]
    fn sensitive_serialization_wipes_body_on_success_oversize_and_serializer_error() {
        reset();
        let frame = encode_frame(&json!({"key":"test"})).unwrap();
        assert_eq!(frame, b"\x0e\0\0\0{\"key\":\"test\"}");
        assert_wiped_at_least(14);
        reset();
        assert!(encode_frame(&json!({"key":"x".repeat(MAX_FRAME_BYTES)})).is_err());
        assert_wiped_at_least(MAX_FRAME_BYTES);
        struct Partial;
        impl Serialize for Partial {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                use serde::ser::{Error, SerializeSeq};
                let mut sequence = serializer.serialize_seq(Some(2))?;
                sequence.serialize_element("test-secret")?;
                Err(S::Error::custom("fixture serialization rejection"))
            }
        }
        reset();
        assert!(encode_frame(&Partial).is_err());
        assert_wiped_at_least(14);
    }

    #[test]
    fn sensitive_code_accounting_wipes_request_frame_sizing_copy() {
        use crate::code_client::CodeSession;
        use musebench_core::code_protocol::CodeRequest;
        let request: CodeRequest = serde_json::from_value(json!({"protocol":2,"generation":"fixture","kind":"request","requestId":"one","method":"state.ack","params":{"revision":"0"}})).unwrap();
        let mut session = CodeSession::new("fixture".into()).unwrap();
        reset();
        let reservation = session.enqueue(request).unwrap();
        assert_eq!(reservation.encoded_bytes, 123);
        WIPES.with(|events| {
            assert!(
                events.borrow().contains(&(123, true)),
                "sizing frame was not wiped"
            )
        });
    }

    #[test]
    fn sensitive_code_accounting_wipes_response_sizing_copy() {
        use crate::code_client::CodeSession;
        use musebench_core::code_protocol::{CodeRequest, CodeResponse};
        let request: CodeRequest = serde_json::from_value(json!({"protocol":2,"generation":"fixture","kind":"request","requestId":"one","method":"state.ack","params":{"revision":"0"}})).unwrap();
        let response: CodeResponse = serde_json::from_value(json!({"protocol":2,"generation":"fixture","kind":"response","requestId":"one","method":"state.ack","result":{"acknowledgedRevision":"0"}})).unwrap();
        let mut session = CodeSession::new("fixture".into()).unwrap();
        session.enqueue(request).unwrap();
        session.mark_dispatched("one").unwrap();
        reset();
        session.accept(response).unwrap();
        WIPES.with(|events| {
            assert!(
                events.borrow().contains(&(132, true)),
                "sizing response was not wiped"
            )
        });
        assert!(session.take_response("one").unwrap().is_ok());
    }
}
