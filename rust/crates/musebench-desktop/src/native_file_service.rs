//! Host-private leaf mailbox for held-file product consumers. Calls block only
//! their dedicated file worker, never GPUI or the host actor.
use crate::{
    native_file_io::{ExportMetadata, FileIoError, ImportMetadata, PrivateFileHost},
    shared_budget::{Reservation, SharedBudget},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex, Weak,
    },
    time::Duration,
};

static NEXT: AtomicU64 = AtomicU64::new(1);
const FRAME_BYTES: usize = 60 * 1024;
pub const FILE_TIMEOUT: Duration = Duration::from_secs(8);
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTicket {
    pub id: u64,
}
pub struct FileCommand {
    pub ticket: FileTicket,
    pub wire_id: String,
    pub method: String,
    pub envelope: Value,
}
struct Reply {
    result: Result<Value, FileIoError>,
    _reservation: Reservation,
}
struct Pending {
    reply: mpsc::SyncSender<Reply>,
    reservation: Reservation,
}
struct State {
    generation: String,
    namespace: u64,
    next: u64,
    budget: Arc<SharedBudget>,
    commands: VecDeque<FileCommand>,
    pending: BTreeMap<u64, Pending>,
    closed: bool,
    consumers: Weak<()>,
}
#[derive(Clone)]
pub struct NativeFileHandle {
    state: Arc<Mutex<State>>,
    _consumer: Arc<()>,
    unknown: Arc<AtomicBool>,
}
pub struct NativeFileEndpoint {
    state: Arc<Mutex<State>>,
    unknown: Arc<AtomicBool>,
}

pub fn channel_with_budget(
    generation: String,
    budget: Arc<SharedBudget>,
) -> (NativeFileHandle, NativeFileEndpoint) {
    let namespace = NEXT.fetch_add(1, Ordering::Relaxed);
    assert!(namespace < (1 << 53));
    let consumer = Arc::new(());
    let unknown = Arc::new(AtomicBool::new(false));
    let state = Arc::new(Mutex::new(State {
        generation,
        namespace,
        next: 1,
        budget,
        commands: VecDeque::new(),
        pending: BTreeMap::new(),
        closed: false,
        consumers: Arc::downgrade(&consumer),
    }));
    (
        NativeFileHandle {
            state: state.clone(),
            _consumer: consumer,
            unknown: unknown.clone(),
        },
        NativeFileEndpoint { state, unknown },
    )
}
fn known(method: &str) -> bool {
    matches!(
        method,
        "register"
            | "projectDirectory"
            | "revoke"
            | "begin"
            | "chunk"
            | "finish"
            | "cancel"
            | "beginExport"
            | "exportChunk"
            | "finishExport"
            | "workImport"
            | "workRevision"
    )
}
fn valid_result(method: &str, value: &Value) -> bool {
    let exact = |keys: &[&str]| {
        value
            .as_object()
            .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
    };
    let id = |key: &str| {
        value[key].as_str().is_some_and(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
    };
    let hash = || {
        value["sha256"].as_str().is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    };
    let bytes = |key: &str| {
        value[key]
            .as_u64()
            .is_some_and(|n| n > 0 && n <= crate::native_file_io::EXPORT_BYTES)
    };
    match method {
        "workRevision" => {
            exact(&["revision"]) && value["revision"].as_u64().is_some_and(|n| n < (1 << 53))
        }
        "projectDirectory" => exact(&["capability"]) && id("capability"),
        "register" => value == &json!({"registered": true}),
        "revoke" => value == &json!({"revoked": true, "cleanup": "confirmed"}),
        "begin" => exact(&["transferId"]) && id("transferId"),
        "chunk" => exact(&["offset"]) && bytes("offset"),
        "finish" => exact(&["grant", "bytes", "sha256"]) && id("grant") && bytes("bytes") && hash(),
        "cancel" => value == &json!({"cancelled": true, "cleanup": "confirmed"}),
        "beginExport" => {
            exact(&["transferId", "totalBytes", "sha256"])
                && id("transferId")
                && bytes("totalBytes")
                && hash()
        }
        "exportChunk" => {
            exact(&["offset", "data"])
                && bytes("offset")
                && value["data"].as_str().is_some_and(|s| {
                    !s.is_empty()
                        && s.len() <= 43692
                        && STANDARD.decode(s).is_ok_and(|b| {
                            !b.is_empty()
                                && b.len() <= crate::native_file_io::CHUNK_BYTES
                                && STANDARD.encode(&b) == s
                        })
                })
        }
        "finishExport" => value == &json!({"cleanup": "confirmed"}),
        // Existing Work adapter applies source schema and projection; the host
        // actor still validates envelope/method/owner and bounded framing.
        "workImport" => value.is_object(),
        _ => false,
    }
}
impl NativeFileHandle {
    pub fn unknown(&self) -> bool {
        self.unknown.load(Ordering::Acquire)
    }
    /// Called only off UI. Source registration receives only native-owned state.
    pub fn call(&self, method: &str, params: Value) -> Result<Value, FileIoError> {
        self.call_timeout(method, params, FILE_TIMEOUT)
    }
    fn call_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, FileIoError> {
        if !known(method) || !params.is_object() {
            return Err(FileIoError::Rejected);
        }
        // Bound caller-supplied JSON before acquiring the host mailbox lock.
        // The host may need that lock to deliver a receipt or shut down.
        if serde_json::to_vec(&params).map_err(|_| FileIoError::Rejected)?.len() > FRAME_BYTES {
            return Err(FileIoError::Rejected);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        {
            let mut s = self.state.lock().map_err(|_| FileIoError::Unknown)?;
            if s.closed || (self.unknown() && method != "revoke") {
                return Err(FileIoError::Unknown);
            }
            if !s.pending.is_empty() {
                return Err(FileIoError::Unavailable);
            }
            let id = s.next;
            s.next = s.next.checked_add(1).ok_or(FileIoError::Rejected)?;
            let wire_id = format!("file-{}-{id}", s.namespace);
            let envelope = json!({"protocol":2,"generation":s.generation,"kind":"file.native.request","domain":"file","requestId":wire_id,"method":method,"params":params});
            let bytes = serde_json::to_vec(&envelope)
                .map_err(|_| FileIoError::Rejected)?
                .len()
                + 4;
            if bytes > FRAME_BYTES {
                return Err(FileIoError::Rejected);
            }
            let reservation = s
                .budget
                .try_reserve(bytes)
                .map_err(|_| FileIoError::Unavailable)?;
            s.pending.insert(
                id,
                Pending {
                    reply: tx,
                    reservation,
                },
            );
            s.commands.push_back(FileCommand {
                ticket: FileTicket { id },
                wire_id,
                method: method.into(),
                envelope,
            });
        }
        match rx.recv_timeout(timeout) {
            Ok(reply) => match reply.result {
                Ok(value) if !valid_result(method, &value) => {
                    self.unknown.store(true, Ordering::Release);
                    Err(FileIoError::Unknown)
                }
                result => result,
            },
            Err(_) => {
                self.unknown.store(true, Ordering::Release);
                Err(FileIoError::Unknown)
            }
        }
    }
    pub fn register(&self, binding: Value) -> Result<(), FileIoError> {
        let result = self.call("register", binding)?;
        if result == json!({"registered":true}) {
            Ok(())
        } else {
            self.unknown.store(true, Ordering::Release);
            Err(FileIoError::Unknown)
        }
    }
    pub fn revoke(&self) -> Result<(), FileIoError> {
        let result = self.call("revoke", json!({}))?;
        if result == json!({"revoked":true,"cleanup":"confirmed"}) {
            Ok(())
        } else {
            self.unknown.store(true, Ordering::Release);
            Err(FileIoError::Unknown)
        }
    }
    pub fn work_import(&self, grant: String, command: Value) -> Result<Value, FileIoError> {
        self.call("workImport", json!({"grant":grant,"command":command}))
    }
}
impl NativeFileEndpoint {
    pub fn try_recv(&self) -> Option<FileCommand> {
        self.state.try_lock().ok()?.commands.pop_front()
    }
    pub fn complete(
        &self,
        ticket: &FileTicket,
        result: Result<Value, FileIoError>,
        framed_bytes: usize,
    ) -> Result<(), FileIoError> {
        let mut s = self.state.lock().map_err(|_| FileIoError::Unknown)?;
        let mut p = s.pending.remove(&ticket.id).ok_or(FileIoError::Rejected)?;
        if framed_bytes > 64 * 1024 || p.reservation.resize(framed_bytes).is_err() {
            self.unknown.store(true, Ordering::Release);
            let _ = p.reply.try_send(Reply {
                result: Err(FileIoError::Unknown),
                _reservation: p.reservation,
            });
            return Err(FileIoError::Unknown);
        }
        if matches!(result, Err(FileIoError::Unknown)) {
            self.unknown.store(true, Ordering::Release);
        }
        // Queued result owns capacity until worker consumes it, or a timed-out
        // receiver has been dropped and this callback discards it explicitly.
        let _ = p.reply.try_send(Reply {
            result,
            _reservation: p.reservation,
        });
        Ok(())
    }
    pub fn close(&self) {
        // Fence worker admission before waiting for the mailbox. Its critical
        // sections contain bounded framing, atomic budget operations and
        // nonblocking sends only. No worker receive or external I/O holds it.
        self.unknown.store(true, Ordering::Release);
        if let Ok(mut s) = self.state.lock() {
            s.closed = true;
            s.commands.clear();
            for (_, p) in std::mem::take(&mut s.pending) {
                let _ = p.reply.try_send(Reply {
                    result: Err(FileIoError::Unknown),
                    _reservation: p.reservation,
                });
            }
        }
    }
    pub fn is_retired(&self) -> bool {
        self.state.try_lock().is_ok_and(|s| {
            s.consumers.strong_count() == 0 && s.pending.is_empty() && s.commands.is_empty()
        })
    }
}
fn text(value: &Value, key: &str) -> Result<String, FileIoError> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .map(str::to_owned)
        .ok_or(FileIoError::Unknown)
}
impl PrivateFileHost for NativeFileHandle {
    fn begin_import(&self, m: ImportMetadata) -> Result<String, FileIoError> {
        text(&self.call("begin",json!({"purpose":m.purpose,"name":m.name,"totalBytes":m.total_bytes,"sha256":m.sha256}))?,"transferId")
    }
    fn import_chunk(&self, id: &str, offset: u64, bytes: &[u8]) -> Result<u64, FileIoError> {
        if bytes.len() > crate::native_file_io::CHUNK_BYTES {
            return Err(FileIoError::Rejected);
        }
        self.call(
            "chunk",
            json!({"transferId":id,"offset":offset,"data":STANDARD.encode(bytes)}),
        )?["offset"]
            .as_u64()
            .ok_or(FileIoError::Unknown)
    }
    fn finish_import(&self, id: &str) -> Result<String, FileIoError> {
        text(&self.call("finish", json!({"transferId":id}))?, "grant")
    }
    fn cancel(&self, id: &str) -> Result<(), FileIoError> {
        let v = self.call("cancel", json!({"transferId":id}))?;
        if v == json!({"cancelled":true,"cleanup":"confirmed"}) {
            Ok(())
        } else {
            Err(FileIoError::Unknown)
        }
    }
    fn begin_export(&self, job: &str) -> Result<ExportMetadata, FileIoError> {
        let v = self.call("beginExport", json!({"jobId":job}))?;
        Ok(ExportMetadata {
            transfer_id: text(&v, "transferId")?,
            total_bytes: v["totalBytes"].as_u64().ok_or(FileIoError::Unknown)?,
            sha256: text(&v, "sha256")?,
        })
    }
    fn export_chunk(&self, id: &str, offset: u64) -> Result<Vec<u8>, FileIoError> {
        let v = self.call("exportChunk", json!({"transferId":id,"offset":offset}))?;
        let data = v["data"]
            .as_str()
            .filter(|s| s.len() <= 43692)
            .ok_or(FileIoError::Unknown)?;
        let bytes = STANDARD.decode(data).map_err(|_| FileIoError::Unknown)?;
        if bytes.is_empty()
            || bytes.len() > crate::native_file_io::CHUNK_BYTES
            || STANDARD.encode(&bytes) != data
            || v["offset"].as_u64() != Some(offset + bytes.len() as u64)
        {
            return Err(FileIoError::Unknown);
        }
        Ok(bytes)
    }
    fn finish_export(&self, id: &str) -> Result<(), FileIoError> {
        let v = self.call("finishExport", json!({"transferId":id}))?;
        if v == json!({"cleanup":"confirmed"}) {
            Ok(())
        } else {
            Err(FileIoError::Unknown)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    #[test]
    fn host_poll_and_retirement_defer_while_mailbox_is_locked() {
        let (handle, endpoint) = channel_with_budget("generation".into(), SharedBudget::new());
        drop(handle);
        let guard = endpoint.state.lock().unwrap();
        assert!(endpoint.try_recv().is_none());
        assert!(!endpoint.is_retired());
        drop(guard);
        assert!(endpoint.is_retired());
    }
    #[test]
    fn oversized_request_is_rejected_without_waiting_for_mailbox() {
        let (handle, endpoint) = channel_with_budget("generation".into(), SharedBudget::new());
        let _held = endpoint.state.lock().unwrap();
        assert_eq!(handle.call("begin", json!({"name": "x".repeat(FRAME_BYTES)})), Err(FileIoError::Rejected));
    }

    #[::core::prelude::v1::test]
    fn closing_releases_a_dispatched_worker_without_waiting_for_reply() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("generation".into(), budget.clone());
        let worker_handle = handle.clone();
        let worker = thread::spawn(move || worker_handle.call("begin", json!({})));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let command = loop {
            if let Some(command) = endpoint.try_recv() { break command; }
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        };
        endpoint.close();
        assert_eq!(worker.join().unwrap(), Err(FileIoError::Unknown));
        assert!(handle.unknown());
        assert_eq!(budget.snapshot(), (0, 0));
        assert_eq!(endpoint.complete(&command.ticket, Err(FileIoError::Unknown), 0), Err(FileIoError::Rejected));
    }

    #[::core::prelude::v1::test]
    fn malformed_success_receipt_is_sticky_unknown_without_replay() {
        let (handle, endpoint) = channel_with_budget("generation".into(), SharedBudget::new());
        let worker_handle = handle.clone();
        let worker = thread::spawn(move || worker_handle.finish_import("transfer"));
        let command = loop {
            if let Some(c) = endpoint.try_recv() {
                break c;
            }
            thread::sleep(Duration::from_millis(1));
        };
        endpoint
            .complete(
                &command.ticket,
                Ok(json!({"grant": "late", "bytes": -1})),
                512,
            )
            .unwrap();
        assert_eq!(worker.join().unwrap(), Err(FileIoError::Unknown));
        assert!(handle.unknown());
        assert_eq!(handle.call("begin", json!({})), Err(FileIoError::Unknown));
    }
    #[test]
    fn private_request_holds_shared_capacity_through_callback() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("generation".into(), budget.clone());
        let worker = thread::spawn(move || {
            handle.register(json!({"domain":"finance","sourceChannel":1,"windowId":"window","documentEpoch":1,"sourceRevision":0,"itemId":null}))
        });
        let command = loop {
            if let Some(c) = endpoint.try_recv() {
                break c;
            }
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(command.envelope["kind"], "file.native.request");
        assert_eq!(budget.snapshot().0, 1);
        endpoint
            .complete(&command.ticket, Ok(json!({"registered":true})), 512)
            .unwrap();
        assert!(worker.join().unwrap().is_ok());
        assert_eq!(budget.snapshot(), (0, 0));
        assert!(endpoint.is_retired());
    }
    #[test]
    fn postdispatch_timeout_retains_callback_reservation_and_fences_replay() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("generation".into(), budget.clone());
        let worker_handle = handle.clone();
        let worker = thread::spawn(move || {
            worker_handle.call_timeout(
                "finish",
                json!({"transferId":"transfer"}),
                Duration::from_millis(15),
            )
        });
        let command = loop {
            if let Some(c) = endpoint.try_recv() {
                break c;
            }
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(worker.join().unwrap(), Err(FileIoError::Unknown));
        assert_eq!(budget.snapshot().0, 1);
        assert!(handle.unknown());
        assert_eq!(handle.call("begin", json!({})), Err(FileIoError::Unknown));
        endpoint
            .complete(&command.ticket, Ok(json!({"grant":"late"})), 256)
            .unwrap();
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn shares_global_32_slot_limit_and_rejects_arbitrary_methods() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("generation".into(), budget.clone());
        let held = (0..32)
            .map(|_| budget.try_reserve(100).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            handle.call("begin", json!({})),
            Err(FileIoError::Unavailable)
        );
        assert!(endpoint.try_recv().is_none());
        assert_eq!(
            handle.call("readPath", json!({"path":"C:/private"})),
            Err(FileIoError::Rejected)
        );
        drop(held);
        assert_eq!(budget.snapshot(), (0, 0));
    }
}
