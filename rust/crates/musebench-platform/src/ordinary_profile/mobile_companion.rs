//! Per-listener Code access. No GPUI references, plaintext bearer tokens or
//! filesystem commands leave the TLS worker. Each request is tied to one
//! enable interval and grants access only to its own reply.
use super::*;
use serde_json::json;
use std::collections::VecDeque;
use std::sync::{Weak, mpsc};

#[path = "mobile_snapshot_recovery.rs"]
mod recovery;

const BACKLOG: usize = 16;
const MAX_RESPONSE: usize = 512 * 1024;
type Reply = (u16, Value);

fn error(code: u16, message: &str) -> Reply {
    (code, json!({"error":message}))
}

pub(super) fn code_disabled() -> Reply {
    (503, json!({"error":"Turn on Code access in desktop Mobile settings.","errorCode":"code-disabled"}))
}

#[derive(Default)]
pub(super) struct Bridge {
    // Each odd value denotes a new, explicitly enabled period.
    generation: AtomicU64,
    requests: Mutex<VecDeque<MobileCodeRequest>>,
    pending: Mutex<Vec<PendingCommand>>,
    revision: AtomicU64,
    recovery: Mutex<recovery::Recovery>,
}

struct PendingCommand {
    device: String,
    request_id: String,
    until: Instant,
    outcome: mpsc::Receiver<(&'static str, Option<&'static str>)>,
}
impl Bridge {
    fn active(&self, epoch: u64) -> bool {
        epoch % 2 == 1 && self.generation.load(Ordering::Acquire) == epoch
    }
    fn push(&self, request: MobileCodeRequest) -> bool {
        let Ok(mut q) = self.requests.lock() else {
            return false;
        };
        if q.len() >= BACKLOG || !request.live() {
            return false;
        }
        q.push_back(request);
        true
    }
    pub(super) fn flush(&self, profile: &Arc<OrdinaryProfile>, shared: &Shared, closing: bool) {
        if closing {
            if let Ok(mut q) = self.requests.lock() {
                q.clear();
            }
        }
        let Ok(mut pending) = self.pending.lock() else {
            shared.stopping.store(true, Ordering::Release);
            return;
        };
        if pending.is_empty() {
            return;
        }
        pending.retain(|p| {
            let (status, error) = match p.outcome.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) if !closing && Instant::now() < p.until => {
                    return true;
                }
                _ => ("unknown", Some("Check the desktop before trying again.")),
            };
            if receipts::complete(profile, shared, &p.device, &p.request_id, status, error).is_err()
            {
                shared.stopping.store(true, Ordering::Release);
            }
            self.revision.fetch_add(1, Ordering::Release);
            false
        });
    }
}

struct Permit {
    shared: Weak<Shared>,
    profile: Arc<OrdinaryProfile>,
    epoch: u64,
    hash: [u8; 32],
    device: String,
    until: Instant,
}
impl Permit {
    fn live(&self) -> bool {
        Instant::now() < self.until
            && self
                .shared
                .upgrade()
                .is_some_and(|s| !s.stopping.load(Ordering::Acquire) && s.code.active(self.epoch))
    }
    fn authorized(&self) -> bool {
        let Some(shared) = self.shared.upgrade() else {
            return false;
        };
        self.live()
            && matches!(device_record(&self.profile,&shared,&self.hash),Ok(Some((id,_))) if id==self.device)
            && self.live()
    }
}

pub struct MobileCompanionRead {
    permit: Permit,
    send: mpsc::SyncSender<(Value, Option<String>)>,
}
impl MobileCompanionRead {
    pub fn reply(self, data: Value) {
        self.reply_with_activity(data, None);
    }
    // Activity is desktop-only and never serialized into the HTTP response.
    pub fn reply_with_activity(self, data: Value, activity: Option<String>) {
        if self.permit.live() {
            let _ = self.send.try_send((data, activity));
        }
    }
}

struct ActionBinding {
    snapshot_until: Instant,
    activity: String,
    kind: String,
    project: String,
    task: String,
    text: Option<[u8; 32]>,
}
struct Completion {
    action: std::sync::OnceLock<ActionBinding>,
    permit: Permit,
    sender: mpsc::SyncSender<(&'static str, Option<&'static str>)>,
    resolved: AtomicBool,
}

#[derive(Clone)]
pub struct MobileCommandReceipt(Arc<Completion>);
impl MobileCommandReceipt {
    // Freshness authorizes a new action only. The longer permit lifetime
    // allows the outcome of an already dispatched action to be settled.
    fn admission_live(&self) -> bool {
        self.live() && self.0.action.get().is_some_and(|scope| Instant::now() < scope.snapshot_until)
    }
    pub fn snapshot_matches(&self, activity: &str) -> bool {
        self.admission_live() && self.0.action.get().is_some_and(|scope| {
            scope.activity == activity
        })
    }
    pub fn permits(&self, kind: &str, project: &str, task: &str, text: Option<&str>) -> bool {
        self.admission_live()
            && self.0.action.get().is_some_and(|scope| {
                scope.kind == kind
                    && scope.task == task
                    && scope.project == project
                    && scope.text == text.map(|s| Sha256::digest(s.as_bytes()).into())
            })
    }
    pub fn owns_profile(&self, profile: &Arc<OrdinaryProfile>) -> bool {
        Arc::ptr_eq(profile, &self.0.permit.profile)
    }
    pub fn live(&self) -> bool {
        !self.0.resolved.load(Ordering::Acquire) && self.0.permit.live()
    }
    pub fn authorized(&self) -> bool {
        // The protected device read can take time; check the original
        // snapshot deadline on both sides of it before any new dispatch.
        self.admission_live() && self.0.permit.authorized() && self.admission_live()
    }
    fn finish(&self, status: &'static str, error: Option<&'static str>) {
        if !self.0.resolved.swap(true, Ordering::AcqRel) {
            let _ = self.0.sender.try_send((status, error));
        }
    }
    pub fn completed(&self) {
        self.finish("completed", None);
    }
    pub fn failed(&self, reason: &'static str) {
        self.finish("failed", Some(reason));
    }
    pub fn unknown(&self) {
        self.finish("unknown", Some("Check the desktop before trying again."));
    }
}

pub enum MobileCodeRequest {
    State {
        inventory: Value,
        reply: MobileCompanionRead,
    },
    Chat {
        page: Value,
        reply: MobileCompanionRead,
    },
    Command {
        kind: String,
        task: String,
        project: String,
        updated: String,
        text: Option<String>,
        receipt: MobileCommandReceipt,
    },
}
impl MobileCodeRequest {
    fn live(&self) -> bool {
        match self {
            Self::State { reply, .. } | Self::Chat { reply, .. } => reply.permit.live(),
            Self::Command { receipt, .. } => receipt.admission_live(),
        }
    }
}

impl MobilePairingHost {
    pub fn sharing_code(&self) -> bool {
        self.is_running() && self.shared.code.generation.load(Ordering::Acquire) % 2 == 1
    }
    pub fn set_code_sharing(&self, enable: bool) {
        if !self.is_running() {
            return;
        }
        let bridge = &self.shared.code;
        let Ok(mut q) = bridge.requests.lock() else {
            return;
        };
        if self.sharing_code() != enable {
            bridge.generation.fetch_add(1, Ordering::AcqRel);
            if let Ok(mut recovery) = bridge.recovery.lock() {
                *recovery = recovery::Recovery::default();
            }
            q.clear();
        }
    }
    pub fn receipt_revision(&self) -> u64 {
        self.shared.code.revision.load(Ordering::Acquire)
    }
    pub fn next_code_request(&self) -> Option<MobileCodeRequest> {
        let mut q = self.shared.code.requests.lock().ok()?;
        while let Some(req) = q.pop_front() {
            if req.live() {
                return Some(req);
            }
            if let MobileCodeRequest::Command { receipt, .. } = req {
                // This request never left the desktop queue. It has a known
                // non-dispatch outcome even if receipt delivery is delayed.
                receipt.failed(recovery::REFRESH);
            }
        }
        None
    }
}

impl Bridge {
    pub(super) fn epoch(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
}

fn chat_query(path: &str) -> Option<(String, Option<String>)> {
    let mut task = None;
    let mut before = None;
    let query = path.strip_prefix("/v1/chat?")?;
    for (key, id) in url::form_urlencoded::parse(query.as_bytes()) {
        if !companion_id(&id) {
            return None;
        }
        match key.as_ref() {
            "taskId" if task.is_none() => task = Some(id.into_owned()),
            "before" if before.is_none() => before = Some(id.into_owned()),
            _ => return None,
        }
    }
    Some((task?, before))
}

fn receipt_query(path: &str) -> Option<&str> {
    // Request IDs contain only ASCII hexadecimal digits and hyphens. The
    // exact one-parameter form avoids ambiguities and duplicate query keys.
    let id = path.strip_prefix("/v1/receipt?requestId=")?;
    receipts::valid_request_id(id).then_some(id)
}

/// A successful response is owned by the same device and Code enable period
/// that authorized the request. It has no command or replay authority.
pub(super) struct DeliveryOwner {
    device: String,
    hash: [u8;32],
    epoch: u64,
}

impl DeliveryOwner {
    fn record(&self, profile: &Arc<OrdinaryProfile>, shared: &Shared) -> Result<Value, Reply> {
        // Re-read the protected record at the response boundary. Revocation,
        // listener replacement or disabling Code cannot admit another owner.
        let record = match device_record(profile, shared, &self.hash) {
            Ok(Some((id, record))) if id == self.device => record,
            Ok(_) => return Err(error(401, "Pair this device again.")),
            Err(_) => return Err(error(503, "The desktop could not confirm this request.")),
        };
        if shared.stopping.load(Ordering::Acquire) || !shared.endpoint.current() {
            return Err(error(503, "The desktop could not confirm this request."));
        }
        if !shared.code.active(self.epoch) {
            return Err(code_disabled());
        }
        Ok(record)
    }
    pub(super) fn authorize(&self, profile: &Arc<OrdinaryProfile>, shared: &Shared) -> Result<(), Reply> {
        self.record(profile, shared).map(|_| ())
    }
}

pub(super) struct ReceiptDelivery {
    owner: DeliveryOwner,
    request_id: String,
}
impl ReceiptDelivery {
    pub(super) fn authorize(&self, profile: &Arc<OrdinaryProfile>, shared: &Shared) -> Result<(), Reply> {
        self.owner.authorize(profile, shared)
    }
    pub(super) fn response(&self, profile: &Arc<OrdinaryProfile>, shared: &Shared) -> Reply {
        let record = match self.owner.record(profile, shared) {
            Ok(record) => record,
            Err(reply) => return reply,
        };
        match receipts::lookup(&record, &self.owner.device, &self.request_id) {
            Ok(value) => (200, value),
            Err(_) => error(503, "The desktop could not confirm this request."),
        }
    }
}

pub(super) fn lookup_receipt(
    profile: &Arc<OrdinaryProfile>, shared: &Shared, hash: [u8;32], path: &str, epoch: u64,
    delivery: &mut Option<ReceiptDelivery>,
) -> Reply {
    let Some(request_id) = receipt_query(path) else { return error(400, "Invalid receipt request."); };
    let (device, _) = match device_record(profile, shared, &hash) {
        Ok(Some(pair)) => pair,
        Ok(None) => return error(401, "Pair this device again."),
        Err(_) => return error(503, "The desktop could not confirm this request."),
    };
    if !shared.code.active(epoch) {
        return code_disabled();
    }
    // Settle only existing outcomes. A lookup has no command admission or
    // UI work and cannot consume, replace, or refresh the device snapshot.
    shared.code.flush(profile, shared, false);
    let guard = ReceiptDelivery { owner: DeliveryOwner { device, hash, epoch }, request_id: request_id.to_owned() };
    let reply = guard.response(profile, shared);
    if reply.0 == 200 { *delivery = Some(guard); }
    reply
}

pub(super) fn handle(
    profile: &Arc<OrdinaryProfile>,
    shared: &Arc<Shared>,
    hash: [u8; 32],
    path: &str,
    body: Option<&[u8]>,
    epoch: u64,
    snapshot_v1: bool,
    read: &mut Option<(String, Option<String>)>,
    delivery: &mut Option<DeliveryOwner>,
) -> Reply {
    let inactive = code_disabled;
    let unavailable = || error(503, "The desktop could not confirm this request.");
    let denied = || error(401, "Pair this device again.");
    let (device, _) = match device_record(profile, shared, &hash) {
        Ok(Some(pair)) => pair,
        Ok(None) => return denied(),
        Err(_) => return unavailable(),
    };
    if !shared.code.active(epoch) {
        return inactive();
    }
    *delivery = Some(DeliveryOwner { device: device.clone(), hash, epoch });
    let new_permit = |until| Permit {
        shared: Arc::downgrade(shared),
        profile: profile.clone(),
        epoch,
        hash,
        device: device.clone(),
        until,
    };
    let ends = Instant::now() + Duration::from_secs(7);
    if let Some(bytes) = body {
        let (reply, cmd) = match receipts::accept(profile, shared, &hash, &device, bytes) {
            Ok(ok) => ok,
            Err(err) => return err,
        };
        let Some(cmd) = cmd else {
            return (202, reply);
        };
        shared.code.revision.fetch_add(1, Ordering::Release);
        let until = Instant::now() + Duration::from_secs(600);
        let (sender, outcome) = mpsc::sync_channel(1);
        let receipt = MobileCommandReceipt(Arc::new(Completion {
            action: std::sync::OnceLock::new(),
            permit: new_permit(until),
            sender,
            resolved: AtomicBool::new(false),
        }));
        let tracked = if let Ok(mut pending) = shared.code.pending.lock() {
            if pending.len() < BACKLOG {
                pending.push(PendingCommand {
                    device: device.clone(),
                    request_id: cmd.request_id.clone(),
                    until,
                    outcome,
                });
                true
            } else {
                false
            }
        } else {
            false
        };
        if !tracked {
            let message = "Finish the current companion requests first.";
            if receipts::complete(
                profile,
                shared,
                &device,
                &cmd.request_id,
                "failed",
                Some(message),
            )
            .is_err()
            {
                return unavailable();
            }
            return (
                202,
                json!({"requestId":cmd.request_id,"status":"failed","error":message}),
            );
        }
        // Replays return their original receipt above without spending another snapshot.
        let Some(snapshot) = shared.code.recovery.lock().ok()
            .and_then(|mut r| r.claim(&device, cmd.snapshot_id.as_deref()))
        else {
            receipt.failed(recovery::REFRESH);
            return (202, reply);
        };
        let inventory = OrdinaryProfile::mobile_code_inventory(profile.clone(), ends);
        let Ok(inventory) = inventory else {
            receipt.failed("Open the saved Code workspace on the desktop first.");
            return (202, reply);
        };
        let Some(row) = inventory["chats"]
            .as_array()
            .and_then(|a| a.iter().find(|r| r["id"] == cmd.task_id))
        else {
            receipt.failed("Chat is unavailable.");
            return (202, reply);
        };
        let (Some(project), Some(updated)) = (row["projectId"].as_str(), row["updatedAt"].as_str())
        else {
            receipt.failed("The saved chat changed.");
            return (202, reply);
        };
        let Some((snapshot_until, activity)) = snapshot.bind(
            &cmd.kind, &cmd.task_id, project, updated, &inventory, Instant::now()
        ) else {
            receipt.failed(recovery::REFRESH);
            return (202, reply);
        };
        let scope = ActionBinding {
            snapshot_until,
            activity,
            kind: cmd.kind.clone(),
            project: project.into(),
            task: cmd.task_id.clone(),
            text: cmd
                .text
                .as_deref()
                .map(|s| Sha256::digest(s.as_bytes()).into()),
        };
        if receipt.0.action.set(scope).is_err() {
            receipt.failed("This companion request expired.");
            return (202, reply);
        }
        if !shared.code.push(MobileCodeRequest::Command {
            kind: cmd.kind,
            task: cmd.task_id,
            project: project.into(),
            updated: updated.into(),
            text: cmd.text,
            receipt: receipt.clone(),
        }) {
            receipt.failed("Code access is off or the desktop is busy.");
        }
        return (202, reply);
    }
    let (send, rx) = mpsc::sync_channel(1);
    let reply = MobileCompanionRead {
        permit: new_permit(ends),
        send,
    };
    *read = Some((device.clone(), None));
    let request = if path == "/v1/state" {
        let Ok(inventory) = OrdinaryProfile::mobile_code_inventory(profile.clone(), ends) else {
            return unavailable();
        };
        MobileCodeRequest::State { inventory, reply }
    } else {
        let Some((task, before)) = chat_query(path) else {
            return error(400, "Invalid chat.");
        };
        let Ok(page) = chat::read(profile.clone(), &task, before.as_deref(), ends) else {
            return error(404, "Chat is unavailable.");
        };
        MobileCodeRequest::Chat { page, reply }
    };
    if !shared.code.push(request) {
        return unavailable();
    }
    let (mut data, activity) = loop {
        if shared.stopping.load(Ordering::Acquire) {
            return unavailable();
        }
        if !shared.code.active(epoch) {
            return inactive();
        }
        if Instant::now() >= ends {
            return unavailable();
        }
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(data) => break data,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => return unavailable(),
        }
    };
    if !data.is_object() {
        return unavailable();
    }
    shared.code.flush(profile, shared, false);
    let record = match device_record(profile, shared, &hash) {
        Ok(Some((id, record))) if id == device => record,
        Ok(_) => return denied(),
        Err(_) => return unavailable(),
    };
    if path == "/v1/state" {
        let Some(activity) = activity else { return unavailable() };
        *read = Some((device.clone(), Some(activity)));
        data["name"] = json!(shared.hostname);
        data["receipts"] = receipts::list(&record, &device);
        data["receiptLookup"] = json!(1);
        if snapshot_v1 {
            // A correlation ID, never a credential. Distinct even when successive
            // inventories are identical or the listener has just restarted.
            let mut bytes = [0u8; 16];
            if getrandom::fill(&mut bytes).is_err() {
                return unavailable();
            }
            data["snapshotId"] = json!(format!("v1:{}", hex(&bytes)));
        }
    }
    if !shared.code.active(epoch) {
        return inactive();
    }
    if !serde_json::to_vec(&data).is_ok_and(|bytes| bytes.len() <= MAX_RESPONSE) {
        return error(500, "Response exceeds companion limit.");
    }
    (200, data)
}
