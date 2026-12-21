//! Private, read-only acquisition for the explicitly admitted native golden fixture.
//! The registered runtime alone polls. Editor authority never becomes receipt data.
use crate::editor_service::{
    CallbackSource, EditorEvent, EditorOperation, EditorServiceHandle, EditorTicket,
};
use musebench_core::editor::{EditorRequest, EditorSource, EDITOR_DOCUMENT_URL};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

mod mailbox {
    include!("native_work_golden_mailbox.rs");
}
use mailbox::ReceiptMailbox;
pub(crate) use mailbox::Scope as ObserverScope;
/// Private UI-thread receipt slot, never a page or wire capability.
pub(crate) struct GoldenObserverPump {
    replies: ReceiptMailbox<EditorEvent>,
}
impl GoldenObserverPump {
    pub(crate) fn route(
        &self,
        event: EditorEvent,
        current: Option<ObserverScope>,
    ) -> Result<Option<EditorEvent>, String> {
        let EditorEvent::Completed { ticket, .. } = &event;
        let generation = ticket.generation.clone();
        let id = ticket.id;
        self.replies
            .route(current.as_ref(), &generation, id, event)
            .map_err(str::to_owned)
    }
    pub(crate) fn owner_closed(&self) {
        self.replies.owner_closed();
    }
    pub(crate) fn pending(&self) -> bool {
        self.replies.pending()
    }
    pub(crate) fn settled(&self) -> bool {
        self.replies.settled()
    }
    pub(crate) fn unknown(&self) -> bool {
        self.replies.unknown()
    }
}

const MAX_SNAPSHOT_BYTES: usize = 8 * 1024 * 1024;
const CHUNK_BYTES: usize = 64 * 1024;
const MAX_SAFE: u64 = 9_007_199_254_740_991;
const MAX_READ_RACES: u8 = 3;

pub(crate) struct GoldenSnapshot {
    pub generation: String,
    pub view_id: String,
    pub navigation_epoch: u64,
    pub item_id: String,
    pub lifecycle: Value,
    pub document: Value,
    pub document_sha256: String,
    pub content_sha256: String,
    pub snapshot_source: &'static str,
}
impl GoldenSnapshot {
    pub fn to_value(&self) -> Value {
        json!({"generation":self.generation,"viewId":self.view_id,"navigationEpoch":self.navigation_epoch,"itemId":self.item_id,"lifecycle":self.lifecycle,"document":self.document,"documentSha256":self.document_sha256,"contentSha256":self.content_sha256,"snapshotSource":self.snapshot_source})
    }
}
struct Stream {
    id: String,
    total: usize,
    hash: String,
    text: String,
    draft: bool,
}
enum Phase {
    Idle,
    Before,
    DraftList,
    SavedRead,
    Chunk(Stream),
    After(Value),
    RaceCheck,
    Terminal,
}
pub(crate) struct NativeGoldenObserver {
    service: EditorServiceHandle,
    replies: ReceiptMailbox<EditorEvent>,
    source: EditorSource,
    item_id: String,
    kind: String,
    token: String,
    pending: Option<EditorTicket>,
    phase: Phase,
    before: Value,
    next_request: u64,
    observer_id: u64,
    races: u8,
    failure: Option<String>,
}
impl NativeGoldenObserver {
    /// Submission uses the registered editor handle; its runtime alone polls.
    /// Exact observer receipts are routed into a private bounded slot.
    pub(crate) fn new(
        service: EditorServiceHandle,
        source: EditorSource,
        item_id: String,
        kind: String,
        token: String,
    ) -> Result<Self, String> {
        if service.generation() != source.generation
            || source.url != EDITOR_DOCUMENT_URL
            || !source.top_frame
            || source.navigation_epoch == 0
            || source.navigation_epoch > MAX_SAFE
            || !matches!(
                kind.as_str(),
                "design" | "image" | "slides" | "document" | "video" | "motion"
            )
            || item_id.is_empty()
            || token.is_empty()
        {
            return Err("Golden observer authority is unavailable.".into());
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let observer_id = NEXT
            .fetch_update(
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
                |value| value.checked_add(1),
            )
            .map_err(|_| "Golden observer identity exhausted.")?;
        let replies = ReceiptMailbox::new(ObserverScope {
            generation: source.generation.clone(),
            view_id: source.view_id.clone(),
            epoch: source.navigation_epoch,
        })
        .map_err(str::to_owned)?;
        Ok(Self {
            service,
            replies,
            source,
            item_id,
            kind,
            token,
            pending: None,
            phase: Phase::Idle,
            before: Value::Null,
            next_request: 0,
            observer_id,
            races: 0,
            failure: None,
        })
    }
    pub(crate) fn pump(&self) -> GoldenObserverPump {
        GoldenObserverPump {
            replies: self.replies.clone(),
        }
    }
    #[cfg(test)]
    fn scope(&self) -> ObserverScope {
        ObserverScope {
            generation: self.source.generation.clone(),
            view_id: self.source.view_id.clone(),
            epoch: self.source.navigation_epoch,
        }
    }
    // Retire only the already-admitted read. Never issue the next source read
    // and never return the discarded response as observation proof.
    pub(crate) fn drain_after_failure(&mut self) -> Result<bool, String> {
        if self.failure.is_some() {
            return Err("observer outcome unknown or retired".into());
        }
        let Some(EditorEvent::Completed { ticket, result }) =
            self.replies.take().map_err(str::to_owned)?
        else {
            if self.pending.is_some() {
                return Ok(false);
            }
            if !self.replies.settled() {
                return Err("observer outcome unknown".into());
            }
            self.phase = Phase::Terminal;
            self.failure = Some("observer retired after measurement failure".into());
            return Ok(true);
        };
        if self.pending.take().as_ref() != Some(&ticket)
            || ticket.generation != self.source.generation
        {
            self.replies.fail();
            self.failure = Some("observer failure-drain identity changed".into());
            return Err("observer failure-drain identity changed".into());
        }
        if let Err(error) = result {
            self.replies.fail();
            self.phase = Phase::Terminal;
            let message = format!(
                "observer failure-drain source read failed ({}); outcome retained",
                error.code()
            );
            self.failure = Some(message.clone());
            return Err(message);
        }
        self.phase = Phase::Terminal;
        self.failure = Some("observer retired after measurement failure".into());
        Ok(true)
    }
    pub fn start(&mut self) -> Result<(), String> {
        if !matches!(self.phase, Phase::Idle) {
            return Err("Golden observation was already admitted; never replay.".into());
        }
        self.lifecycle(Phase::Before)
    }
    pub fn poll(&mut self) -> Result<Option<GoldenSnapshot>, String> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = self.poll_inner();
        if let Err(error) = &result {
            self.replies.fail();
            self.failure = Some(error.clone());
            self.phase = Phase::Terminal;
        }
        result
    }
    fn poll_inner(&mut self) -> Result<Option<GoldenSnapshot>, String> {
        let Some(EditorEvent::Completed { ticket, result }) =
            self.replies.take().map_err(str::to_owned)?
        else {
            return Ok(None);
        };
        if self.pending.take().as_ref() != Some(&ticket)
            || ticket.generation != self.source.generation
        {
            return Err("Golden observer receipt identity changed.".into());
        }
        let value = result.map_err(|error| {
            format!(
                "Golden source read failed ({}); no operation was replayed.",
                error.code()
            )
        })?;
        match std::mem::replace(&mut self.phase, Phase::Terminal) {
            Phase::Before => {
                validate_lifecycle_at(&value, "before")?;
                self.before = value;
                if self.before["dirty"] == true {
                    self.dispatch(
                        "editor.draft.list",
                        json!({"kind":self.kind}),
                        Phase::DraftList,
                    )?;
                } else {
                    self.dispatch(
                        "work.document.read",
                        json!({"itemId":self.item_id,"inlineBudget":CHUNK_BYTES}),
                        Phase::SavedRead,
                    )?;
                }
            }
            Phase::DraftList => {
                let rows = value["reply"]
                    .as_array()
                    .filter(|rows| rows.len() <= 8)
                    .ok_or("Golden draft list is not a bounded source array.")?;
                let candidates: Vec<_> = rows
                    .iter()
                    .filter(|row| {
                        row["recoverable"] == true
                            && row["kind"] == self.kind
                            && row["baseRevision"] == self.before["savedRevision"]
                            && row["editSequence"] == self.before["editSequence"]
                    })
                    .collect();
                if candidates.len() != 1 {
                    self.lifecycle(Phase::RaceCheck)?;
                    return Ok(None);
                }
                let row = candidates[0];
                let stream = stream(row, "draftId", true)?;
                self.read_chunk(stream)?;
            }
            Phase::SavedRead => {
                let reply = value
                    .get("reply")
                    .ok_or("Golden saved read lacks the original source reply.")?;
                if reply["revision"] != self.before["savedRevision"] {
                    self.lifecycle(Phase::RaceCheck)?;
                    return Ok(None);
                }
                if reply.get("handle").is_some() {
                    self.read_chunk(stream(reply, "handle", false)?)?;
                } else {
                    let document = reply
                        .get("document")
                        .ok_or("Golden saved read lacks its document.")?
                        .clone();
                    self.lifecycle(Phase::After(document))?;
                }
            }
            Phase::Chunk(mut stream) => {
                let reply = value
                    .get("reply")
                    .ok_or("Golden chunk lacks its source reply.")?;
                if !stream.draft && reply["revision"] != self.before["savedRevision"] {
                    return Err("Golden saved chunk revision changed.".into());
                }
                let text = reply["text"]
                    .as_str()
                    .ok_or("Golden source chunk is not text.")?;
                let end = stream
                    .text
                    .len()
                    .checked_add(text.len())
                    .ok_or("Golden snapshot size overflow.")?;
                if text.is_empty() || text.len() > CHUNK_BYTES || end > stream.total {
                    return Err("Golden source chunk exceeds its declared bound.".into());
                }
                let next = reply
                    .get("nextCursor")
                    .ok_or("Golden source chunk lacks its cursor.")?;
                if (end == stream.total && !next.is_null())
                    || (end < stream.total && next.as_u64() != Some(end as u64))
                {
                    return Err("Golden source chunk cursor is not byte-exact.".into());
                }
                stream.text.push_str(text);
                if end < stream.total {
                    self.read_chunk(stream)?;
                } else {
                    if digest(stream.text.as_bytes()) != stream.hash {
                        return Err("Golden source snapshot digest mismatch.".into());
                    }
                    let document = serde_json::from_str(&stream.text)
                        .map_err(|_| "Golden source snapshot is invalid JSON.")?;
                    self.lifecycle(Phase::After(document))?;
                }
            }
            Phase::After(document) => {
                validate_lifecycle_at(&value, "after")?;
                if value != self.before {
                    self.retry_read()?;
                    return Ok(None);
                }
                if document["id"] != self.item_id
                    || document["kind"] != self.kind
                    || document["revision"] != value["savedRevision"]
                    || !document.is_object()
                {
                    return Err("Golden source document identity or revision changed.".into());
                }
                let text = canonical_json(&document)?;
                if text.len() > MAX_SNAPSHOT_BYTES {
                    return Err("Golden source document exceeds its observation bound.".into());
                }
                return Ok(Some(GoldenSnapshot {
                    generation: self.source.generation.clone(),
                    view_id: self.source.view_id.clone(),
                    navigation_epoch: self.source.navigation_epoch,
                    item_id: self.item_id.clone(),
                    snapshot_source: if value["dirty"] == true {
                        "host-retained-draft"
                    } else {
                        "source-saved-document"
                    },
                    lifecycle: value,
                    document_sha256: digest(text.as_bytes()),
                    content_sha256: content_digest(&document)?,
                    document,
                }));
            }
            Phase::RaceCheck => {
                validate_lifecycle_at(&value, "race-check")?;
                if value == self.before {
                    return Err(
                        "Golden source snapshot does not match its unchanged lifecycle.".into(),
                    );
                }
                self.retry_read()?;
            }
            _ => return Err("Golden observer received an unexpected receipt.".into()),
        }
        Ok(None)
    }
    fn retry_read(&mut self) -> Result<(), String> {
        self.races += 1;
        if self.races > MAX_READ_RACES {
            return Err("Golden snapshot kept racing; no UI action was replayed.".into());
        }
        self.lifecycle(Phase::Before)
    }
    fn lifecycle(&mut self, phase: Phase) -> Result<(), String> {
        let operation = EditorOperation::Lifecycle {
            source: CallbackSource::from(&self.source),
        };
        self.submit(operation, phase)
    }
    fn dispatch(&mut self, method: &str, params: Value, phase: Phase) -> Result<(), String> {
        if !matches!(
            method,
            "editor.draft.list"
                | "editor.draft.readChunk"
                | "work.document.read"
                | "work.document.readChunk"
        ) {
            return Err("Golden observer is read-only.".into());
        }
        self.next_request = self
            .next_request
            .checked_add(1)
            .ok_or("Golden read identity exhausted.")?;
        let request = EditorRequest {
            generation: self.source.generation.clone(),
            view_id: self.source.view_id.clone(),
            navigation_epoch: self.source.navigation_epoch,
            item_id: self.item_id.clone(),
            token: self.token.clone(),
            request_id: format!("golden-read-{}-{}", self.observer_id, self.next_request),
            method: method.into(),
            params,
        };
        self.submit(
            EditorOperation::Dispatch {
                source: CallbackSource::from(&self.source),
                request: Box::new(request),
            },
            phase,
        )
    }
    fn submit(&mut self, operation: EditorOperation, phase: Phase) -> Result<(), String> {
        if self.pending.is_some() || !self.replies.can_admit() {
            return Err("Golden source read is already pending.".into());
        }
        let ticket = self
            .service
            .submit(operation)
            .map_err(|_| "Golden source read was not admitted.".to_string())?;
        self.replies
            .admit(&ticket.generation, ticket.id)
            .map_err(str::to_owned)?;
        self.pending = Some(ticket);
        self.phase = phase;
        Ok(())
    }
    fn read_chunk(&mut self, stream: Stream) -> Result<(), String> {
        let method = if stream.draft {
            "editor.draft.readChunk"
        } else {
            "work.document.readChunk"
        };
        let params = if stream.draft {
            json!({"draftId":stream.id,"cursor":stream.text.len()})
        } else {
            json!({"handle":stream.id,"cursor":stream.text.len()})
        };
        self.dispatch(method, params, Phase::Chunk(stream))
    }
}
fn stream(value: &Value, id_key: &str, draft: bool) -> Result<Stream, String> {
    let id = value[id_key]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .ok_or("Golden source snapshot has no bounded identity.")?;
    let total = value["totalBytes"]
        .as_u64()
        .filter(|n| *n > 0 && *n <= MAX_SNAPSHOT_BYTES as u64)
        .ok_or("Golden source snapshot exceeds its declared capacity.")? as usize;
    let hash = value["sha256"]
        .as_str()
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or("Golden source snapshot digest is invalid.")?;
    Ok(Stream {
        id: id.into(),
        total,
        hash: hash.into(),
        text: String::with_capacity(total),
        draft,
    })
}
/// Diagnostics use only fixed field names and bounded scalar/type summaries.
/// The acceptance predicate below is unchanged; no unsettled receipt is retried.
fn validate_lifecycle_at(value: &Value, phase: &'static str) -> Result<(), String> {
    validate_lifecycle(value).map_err(|reason| {
        let fields = [
            "savedRevision",
            "savedSequence",
            "editSequence",
            "dirty",
            "outcomeUnknown",
            "pendingMutations",
            "pendingTransfers",
            "pendingDrafts",
            "flushState",
            "pendingAssetStreams",
            "retainedSequence",
        ];
        let summary = fields
            .iter()
            .map(|key| {
                let scalar = match value.get(*key) {
                    None => "missing".to_string(),
                    Some(Value::Null) => "null".to_string(),
                    Some(Value::Bool(value)) => value.to_string(),
                    Some(Value::Number(value)) => value
                        .as_u64()
                        .filter(|n| *n <= MAX_SAFE)
                        .map_or_else(|| "invalid-number".to_string(), |n| n.to_string()),
                    Some(Value::String(value))
                        if matches!(value.as_str(), "idle" | "pending" | "unknown") =>
                    {
                        value.clone()
                    }
                    Some(Value::String(_)) => "invalid-string".to_string(),
                    Some(Value::Array(_)) => "array".to_string(),
                    Some(Value::Object(_)) => "object".to_string(),
                };
                format!("{key}={scalar}")
            })
            .collect::<Vec<_>>()
            .join(",");
        format!("{reason} phase={phase}; {summary}")
    })
}
fn validate_lifecycle(value: &Value) -> Result<(), String> {
    let natural = |key: &str| value[key].as_u64().is_some_and(|n| n <= MAX_SAFE);
    if !natural("savedRevision")
        || !natural("editSequence")
        || !natural("savedSequence")
        || value["dirty"].as_bool().is_none()
        || value["outcomeUnknown"] != false
        || value["pendingMutations"] != 0
        || value["pendingTransfers"] != 0
        || value["pendingDrafts"] != 0
        || value["flushState"] != "idle"
        || value["pendingAssetStreams"].as_u64().is_none()
    {
        return Err("Golden editor lifecycle is unsettled or unknown.".into());
    }
    if value["dirty"] == true {
        if value["editSequence"] == 0
            || value["retainedSequence"] != value["editSequence"]
            || value["savedSequence"].as_u64() > value["editSequence"].as_u64()
        {
            return Err("Golden retained draft sequence is not current.".into());
        }
    } else if value["savedSequence"] != value["editSequence"] {
        return Err("Golden clean lifecycle lacks its exact saved sequence.".into());
    }
    Ok(())
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn content_digest(document: &Value) -> Result<String, String> {
    Ok(digest(canonical_json(&json!({"id":document["id"],"kind":document["kind"],"title":document["title"],"data":document["data"],"assets":document["assets"]}))?.as_bytes()))
}
fn canonical_json(value: &Value) -> Result<String, String> {
    fn normalized(value: &Value) -> Result<Value, String> {
        Ok(match value {
            Value::Array(values) => {
                Value::Array(values.iter().map(normalized).collect::<Result<_, _>>()?)
            }
            Value::Object(object) => {
                let mut keys: Vec<_> = object.keys().collect();
                keys.sort();
                let mut result = serde_json::Map::new();
                for key in keys {
                    result.insert(key.clone(), normalized(&object[key])?);
                }
                Value::Object(result)
            }
            Value::Number(n) if n.is_f64() => {
                let f = n.as_f64().ok_or("Golden number is invalid.")?;
                if f.fract() == 0.0 && f.abs() <= MAX_SAFE as f64 {
                    json!(f as i64)
                } else {
                    value.clone()
                }
            }
            _ => value.clone(),
        })
    }
    serde_json::to_string(&normalized(value)?)
        .map_err(|_| "Golden document cannot be serialized.".into())
}
impl Drop for NativeGoldenObserver {
    fn drop(&mut self) {
        self.replies.close();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_service::{channel_with_budget, EditorServiceEndpoint, EditorServiceError};
    use crate::shared_budget::SharedBudget;

    fn owner_poll(observer: &mut NativeGoldenObserver) -> Result<Option<GoldenSnapshot>, String> {
        let pump = observer.pump();
        for event in observer.service.poll() {
            assert!(pump.route(event, Some(observer.scope())).unwrap().is_none());
        }
        observer.poll()
    }
    #[test]
    fn mixed_observer_failed_drain_waits_for_actual_pending_receipt_without_new_read() {
        let (mut observer, endpoint) = fixture();
        observer.start().unwrap();
        let _admitted = endpoint.try_recv().unwrap();
        assert!(!observer
            .drain_after_failure()
            .expect("pending remains owned"));
        assert!(!observer.pump().settled());
        assert!(
            endpoint.try_recv().is_none(),
            "failure drain must not dispatch a follow-up"
        );
    }
    #[test]
    fn mixed_observer_failed_drain_consumes_exact_receipt_without_followup_or_proof() {
        let (mut observer, endpoint) = fixture();
        observer.start().unwrap();
        let admitted = endpoint.try_recv().unwrap();
        endpoint
            .complete_framed(admitted.ticket, Ok(lifecycle(false, 4, 0)), None)
            .unwrap();
        let pump = observer.pump();
        for event in observer.service.poll() {
            assert!(pump.route(event, Some(observer.scope())).unwrap().is_none());
        }
        assert!(observer
            .drain_after_failure()
            .expect("exact admitted receipt retires"));
        assert!(pump.settled());
        assert!(
            endpoint.try_recv().is_none(),
            "no next lifecycle/document read may issue"
        );
        assert!(
            observer.poll().is_err(),
            "failure drain cannot yield a source proof"
        );
        assert!(observer.start().is_err(), "retired observer cannot restart");
    }
    #[test]
    fn mixed_observer_failed_drain_rejects_actual_unknown_response() {
        failed_drain_rejects_error(EditorServiceError::Unknown);
    }
    #[test]
    fn mixed_observer_failed_drain_rejects_actual_stale_response() {
        failed_drain_rejects_error(EditorServiceError::Stale);
    }
    fn failed_drain_rejects_error(error: EditorServiceError) {
        let (mut observer, endpoint) = fixture();
        observer.start().unwrap();
        let admitted = endpoint.try_recv().unwrap();
        endpoint
            .complete_framed(admitted.ticket, Err(error), None)
            .unwrap();
        let pump = observer.pump();
        for event in observer.service.poll() {
            assert!(pump.route(event, Some(observer.scope())).unwrap().is_none());
        }
        assert!(
            observer.drain_after_failure().is_err(),
            "error completion must not retire as known clean"
        );
        assert!(!pump.settled(), "error completion retains unknown outcome");
        assert!(
            endpoint.try_recv().is_none(),
            "failure drain issues no next read"
        );
        assert!(
            observer.poll().is_err(),
            "error cannot become a source proof"
        );
    }
    #[test]
    fn mixed_observer_failed_drain_never_clears_unknown_outcome() {
        let (mut observer, endpoint) = fixture();
        observer.start().unwrap();
        let _admitted = endpoint.try_recv().unwrap();
        let pump = observer.pump();
        pump.owner_closed();
        assert!(observer.drain_after_failure().is_err());
        assert!(!pump.settled());
        assert!(endpoint.try_recv().is_none());
        assert!(observer.poll().is_err());
    }
    #[test]
    fn owner_routes_only_exact_observer_ticket_and_keeps_ui_reply() {
        let (mut observer, endpoint) = fixture();
        let service = observer.service.clone();
        let ui = service
            .submit(EditorOperation::Lifecycle {
                source: CallbackSource::from(&observer.source),
            })
            .unwrap();
        observer.start().unwrap();
        let ui_command = endpoint.try_recv().unwrap();
        let read_command = endpoint.try_recv().unwrap();
        assert_eq!(ui_command.ticket, ui);
        assert_eq!(
            ui_command.wire_id.split('-').nth(1),
            read_command.wire_id.split('-').nth(1)
        );
        endpoint
            .complete_framed(ui_command.ticket, Ok(json!({"ui":true})), None)
            .unwrap();
        endpoint
            .complete_framed(read_command.ticket, Ok(lifecycle(false, 4, 0)), None)
            .unwrap();
        let pump = observer.pump();
        let mut ui_replies = 0;
        for event in service.poll() {
            if let Some(EditorEvent::Completed { ticket, result }) =
                pump.route(event, Some(observer.scope())).unwrap()
            {
                assert_eq!(ticket, ui);
                assert_eq!(result.unwrap(), json!({"ui":true}));
                ui_replies += 1;
            }
        }
        assert_eq!(ui_replies, 1);
        assert!(observer.poll().unwrap().is_none());
        assert_eq!(endpoint.try_recv().unwrap().operation.method(), "dispatch");
    }
    #[test]
    fn abandoned_or_stale_observer_blocks_clean_close() {
        let (mut observer, endpoint) = fixture();
        observer.start().unwrap();
        let pump = observer.pump();
        assert!(pump.pending());
        assert!(!pump.settled());
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete_framed(command.ticket, Ok(lifecycle(false, 4, 0)), None)
            .unwrap();
        let event = observer.service.poll().pop().unwrap();
        let mut stale = observer.scope();
        stale.epoch += 1;
        assert!(pump.route(event, Some(stale)).is_err());
        assert!(observer.poll().is_err());
        drop(observer);
        assert!(!pump.settled());
        let (mut observer, _endpoint) = fixture();
        let pump = observer.pump();
        observer.start().unwrap();
        drop(observer);
        assert!(!pump.settled());
    }
    fn fixture() -> (NativeGoldenObserver, EditorServiceEndpoint) {
        let (service, endpoint) =
            channel_with_budget("golden-generation".into(), SharedBudget::new());
        let source = EditorSource {
            generation: "golden-generation".into(),
            view_id: "golden-view".into(),
            navigation_epoch: 1,
            url: musebench_core::editor::EDITOR_DOCUMENT_URL.into(),
            top_frame: true,
        };
        (
            NativeGoldenObserver::new(
                service,
                source,
                "golden-item".into(),
                "design".into(),
                "private-token-never-a-receipt".into(),
            )
            .unwrap(),
            endpoint,
        )
    }
    fn lifecycle(dirty: bool, revision: u64, sequence: u64) -> Value {
        json!({"editSequence":sequence,"dirty":dirty,"savedSequence":if dirty {0} else {sequence},"savedRevision":revision,"pendingMutations":0,"pendingTransfers":0,"pendingDrafts":0,"retainedSequence":if dirty {Some(sequence)} else {None},"pendingAssetStreams":0,"outcomeUnknown":false,"flushState":"idle"})
    }
    fn document(revision: u64) -> Value {
        json!({"schemaVersion":2,"id":"golden-item","kind":"design","title":"Golden café 漢字 🌐","revision":revision,"data":{"layers":[]},"assets":[],"updatedAt":"2026-11-09T00:00:00.000Z"})
    }
    fn reply(endpoint: &EditorServiceEndpoint, expected: &str, value: Value) {
        let command = endpoint.try_recv().expect("original real mailbox command");
        assert_eq!(command.operation.method(), expected);
        if let EditorOperation::Dispatch { request, .. } = &command.operation {
            assert!(matches!(
                request.method.as_str(),
                "editor.draft.list"
                    | "editor.draft.readChunk"
                    | "work.document.read"
                    | "work.document.readChunk"
            ));
        }
        endpoint
            .complete_framed(command.ticket, Ok(value), None)
            .unwrap();
    }
    fn advance(observer: &mut NativeGoldenObserver) {
        assert!(owner_poll(observer).unwrap().is_none());
    }
    #[test]
    fn clean_snapshot_uses_actual_mailbox_saved_read_and_brackets_revision_without_token() {
        let (mut observer, endpoint) = fixture();
        let state = lifecycle(false, 4, 0);
        observer.start().unwrap();
        reply(&endpoint, "lifecycle", state.clone());
        advance(&mut observer);
        reply(
            &endpoint,
            "dispatch",
            json!({"reply":{"revision":4,"document":document(4)}}),
        );
        advance(&mut observer);
        reply(&endpoint, "lifecycle", state.clone());
        let snapshot = owner_poll(&mut observer).unwrap().unwrap();
        assert_eq!(snapshot.snapshot_source, "source-saved-document");
        assert_eq!(snapshot.document, document(4));
        assert_eq!(snapshot.lifecycle, state);
        let receipt = snapshot.to_value().to_string();
        assert!(!receipt.contains("private-token"));
        assert!(!receipt.contains("topFrame"));
        assert_eq!(snapshot.document_sha256.len(), 64);
        assert!(
            observer.start().is_err(),
            "one observer cannot replay an acquisition"
        );
    }
    #[test]
    fn dirty_snapshot_reads_current_recoverable_draft_with_exact_hash_and_unicode_chunks() {
        let (mut observer, endpoint) = fixture();
        let state = lifecycle(true, 4, 2);
        let doc = document(4);
        let text = doc.to_string();
        observer.start().unwrap();
        reply(&endpoint, "lifecycle", state.clone());
        advance(&mut observer);
        reply(
            &endpoint,
            "dispatch",
            json!({"reply":[{"draftId":"real-draft","kind":"design","baseRevision":4,"editSequence":2,"totalBytes":text.len(),"sha256":digest(text.as_bytes()),"recoverable":true}]}),
        );
        advance(&mut observer);
        reply(
            &endpoint,
            "dispatch",
            json!({"reply":{"text":text,"nextCursor":null}}),
        );
        advance(&mut observer);
        reply(&endpoint, "lifecycle", state);
        let snapshot = owner_poll(&mut observer).unwrap().unwrap();
        assert_eq!(snapshot.snapshot_source, "host-retained-draft");
        assert_eq!(snapshot.document, doc);
    }
    #[test]
    fn saved_chunk_stream_checks_declared_revision_bytes_hash_and_cursor() {
        let (mut observer, endpoint) = fixture();
        let state = lifecycle(false, 4, 0);
        let text = document(4).to_string();
        let split = text.find("Golden").unwrap();
        observer.start().unwrap();
        reply(&endpoint, "lifecycle", state.clone());
        advance(&mut observer);
        reply(
            &endpoint,
            "dispatch",
            json!({"reply":{"revision":4,"handle":"actual-read","totalBytes":text.len(),"sha256":digest(text.as_bytes())}}),
        );
        advance(&mut observer);
        reply(
            &endpoint,
            "dispatch",
            json!({"reply":{"text":&text[..split],"nextCursor":split,"revision":4}}),
        );
        advance(&mut observer);
        reply(
            &endpoint,
            "dispatch",
            json!({"reply":{"text":&text[split..],"nextCursor":null,"revision":4}}),
        );
        advance(&mut observer);
        reply(&endpoint, "lifecycle", state);
        assert_eq!(
            owner_poll(&mut observer).unwrap().unwrap().document,
            document(4)
        );
    }
    #[test]
    fn invalid_draft_ownership_sequence_hash_size_or_cursor_never_proves_snapshot() {
        for failure in ["owner", "sequence", "hash", "size", "cursor"] {
            let (mut observer, endpoint) = fixture();
            let text = document(4).to_string();
            observer.start().unwrap();
            reply(&endpoint, "lifecycle", lifecycle(true, 4, 2));
            advance(&mut observer);
            let mut row = json!({"draftId":"real-draft","kind":"design","baseRevision":4,"editSequence":2,"totalBytes":text.len(),"sha256":digest(text.as_bytes()),"recoverable":true});
            match failure {
                "owner" => row["recoverable"] = json!(false),
                "sequence" => row["editSequence"] = json!(1),
                "hash" => row["sha256"] = json!("0".repeat(64)),
                "size" => row["totalBytes"] = json!(MAX_SNAPSHOT_BYTES + 1),
                _ => {}
            }
            reply(&endpoint, "dispatch", json!({"reply":[row]}));
            if matches!(failure, "hash" | "cursor") {
                advance(&mut observer);
                reply(
                    &endpoint,
                    "dispatch",
                    json!({"reply":{"text":text,"nextCursor":if failure=="cursor" {json!(1)} else {Value::Null}}}),
                );
            }
            if matches!(failure, "owner" | "sequence") {
                advance(&mut observer);
                reply(&endpoint, "lifecycle", lifecycle(true, 4, 2));
            }
            assert!(owner_poll(&mut observer).is_err(), "{failure}");
            assert!(
                owner_poll(&mut observer).is_err(),
                "failure remains terminal"
            );
            assert!(endpoint.try_recv().is_none());
        }
    }
    #[test]
    fn a_known_bracket_race_repeats_only_reads_and_keeps_new_revision() {
        let (mut observer, endpoint) = fixture();
        observer.start().unwrap();
        reply(&endpoint, "lifecycle", lifecycle(false, 4, 0));
        advance(&mut observer);
        reply(
            &endpoint,
            "dispatch",
            json!({"reply":{"revision":4,"document":document(4)}}),
        );
        advance(&mut observer);
        reply(&endpoint, "lifecycle", lifecycle(false, 5, 0));
        advance(&mut observer);
        reply(&endpoint, "lifecycle", lifecycle(false, 5, 0));
        advance(&mut observer);
        reply(
            &endpoint,
            "dispatch",
            json!({"reply":{"revision":5,"document":document(5)}}),
        );
        advance(&mut observer);
        reply(&endpoint, "lifecycle", lifecycle(false, 5, 0));
        assert_eq!(
            owner_poll(&mut observer).unwrap().unwrap().document["revision"],
            5
        );
    }
    #[test]
    fn unknown_pending_or_stale_retention_cannot_start_a_snapshot_read() {
        for key in [
            "outcomeUnknown",
            "pendingMutations",
            "pendingTransfers",
            "pendingDrafts",
            "retainedSequence",
        ] {
            let (mut observer, endpoint) = fixture();
            let mut state = lifecycle(true, 4, 2);
            state[key] = if key == "outcomeUnknown" {
                json!(true)
            } else {
                json!(1)
            };
            observer.start().unwrap();
            reply(&endpoint, "lifecycle", state);
            assert!(owner_poll(&mut observer).is_err(), "{key}");
            assert!(endpoint.try_recv().is_none());
        }
    }
    #[test]
    fn stale_source_error_is_terminal_without_mutation_or_automatic_retry() {
        let (mut observer, endpoint) = fixture();
        observer.start().unwrap();
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete_framed(command.ticket, Err(EditorServiceError::Stale), None)
            .unwrap();
        assert!(owner_poll(&mut observer).is_err());
        assert!(endpoint.try_recv().is_none());
        assert!(observer.start().is_err());
    }
    #[test]
    fn canonical_hash_uses_js_integer_numbers_and_excludes_only_content_metadata() {
        let mut a = document(4);
        a["data"]["rotation"] = json!(15.0);
        let mut b = a.clone();
        b["data"]["rotation"] = json!(15);
        assert_eq!(canonical_json(&a).unwrap(), canonical_json(&b).unwrap());
        b["revision"] = json!(5);
        b["updatedAt"] = json!("later");
        assert_eq!(content_digest(&a).unwrap(), content_digest(&b).unwrap());
        assert_ne!(
            digest(canonical_json(&a).unwrap().as_bytes()),
            digest(canonical_json(&b).unwrap().as_bytes())
        );
    }
    #[test]
    fn runtime_owner_loss_is_terminal_before_pending_or_buffered_read_can_prove_snapshot() {
        for phase in ["idle", "pending", "buffered"] {
            let (mut observer, endpoint) = fixture();
            let pump = observer.pump();
            if phase != "idle" {
                observer.start().unwrap();
            }
            if phase == "buffered" {
                let command = endpoint.try_recv().unwrap();
                endpoint
                    .complete_framed(command.ticket, Ok(lifecycle(false, 4, 0)), None)
                    .unwrap();
                for event in observer.service.poll() {
                    assert!(pump.route(event, Some(observer.scope())).unwrap().is_none());
                }
            }
            pump.owner_closed();
            assert!(observer.poll().is_err(), "{phase}");
            assert!(observer.poll().is_err());
            assert!(!pump.settled());
            assert!(observer.start().is_err());
        }
    }
    #[test]
    fn initial_unacknowledged_read_is_terminal_with_exact_bounded_field_diagnostic() {
        let (mut observer, endpoint) = fixture();
        observer.start().unwrap();
        let mut state = lifecycle(false, 0, 0);
        state["savedRevision"] = Value::Null;
        state["savedSequence"] = Value::Null;
        reply(&endpoint, "lifecycle", state);
        let error = owner_poll(&mut observer)
            .err()
            .expect("uninitialized source must fail closed");
        assert!(error.contains("phase=before"), "{error}");
        assert!(error.contains("savedRevision=null"), "{error}");
        assert!(error.contains("savedSequence=null"), "{error}");
        assert!(!observer.pump().pending());
        assert!(!observer.pump().settled());
        assert!(endpoint.try_recv().is_none());
        assert_eq!(observer.poll().err().unwrap(), error);
    }
    #[test]
    fn unknown_inflight_and_malformed_lifecycle_remain_terminal_without_replayed_read() {
        for (key, value) in [
            ("outcomeUnknown", json!(true)),
            ("pendingMutations", json!(1)),
            ("pendingTransfers", json!(1)),
            ("pendingDrafts", json!(1)),
            ("savedRevision", json!({"private-token":"secret-value"})),
            ("flushState", json!("private-token-secret-value")),
        ] {
            let (mut observer, endpoint) = fixture();
            observer.start().unwrap();
            let mut state = lifecycle(false, 0, 0);
            state[key] = value;
            reply(&endpoint, "lifecycle", state);
            let error = owner_poll(&mut observer)
                .err()
                .expect("unsafe lifecycle must remain terminal");
            assert!(error.contains("phase=before"), "{error}");
            assert!(error.contains(key), "{error}");
            assert!(!error.contains("secret-value"));
            assert!(error.len() < 700);
            assert!(endpoint.try_recv().is_none());
            assert!(!observer.pump().settled());
        }
    }
    #[test]
    fn after_read_diagnostics_identify_phase_without_accepting_changed_lifecycle() {
        let (mut observer, endpoint) = fixture();
        observer.start().unwrap();
        reply(&endpoint, "lifecycle", lifecycle(false, 4, 0));
        advance(&mut observer);
        reply(
            &endpoint,
            "dispatch",
            json!({"reply":{"revision":4,"document":document(4)}}),
        );
        advance(&mut observer);
        let mut state = lifecycle(false, 4, 0);
        state["pendingMutations"] = json!(1);
        reply(&endpoint, "lifecycle", state);
        let error = owner_poll(&mut observer).err().unwrap();
        assert!(error.contains("phase=after"), "{error}");
        assert!(error.contains("pendingMutations=1"), "{error}");
        assert!(endpoint.try_recv().is_none());
    }
}
