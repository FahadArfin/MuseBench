//! Private finite golden fixture coordination. No Deserialize page capability,
//! arbitrary script/selector, filesystem destination or provider authority.
use serde_json::Value;

pub(crate) const SUPPORTED_CORPUS: &str =
    "288421ecd95417e0627ebc40cff3f411505dd4d6f3f785b2a3b37fb8cee69504";
pub(crate) const ITEM_IDS: &[(&str, &str)] = &[
    ("design", "909d0943-9339-4694-8332-f2f69f82aaaa"),
    ("image", "978ea38c-c369-4a39-8055-3cb86731e1b3"),
    ("slides", "eec9b965-320f-4625-8e5a-aed02d5e54e9"),
    ("document", "8376e721-6f65-4a61-8079-533bad8cf79e"),
    ("video", "eb3ac3e9-9531-49f6-8c9f-44e1eef5f620"),
    ("motion", "5a64b920-c7fa-4903-837f-e8fa64e7d210"),
];
const EDIT_ACTIONS: &[&str] = &[
    "open",
    "edit",
    "undo",
    "redo",
    "save",
    "route-away",
    "route-return",
    "editor-close",
    "editor-reopen",
    "sub-debounce-edit",
    "sub-debounce-close",
    "sub-debounce-reopen",
    "final-read",
    "request-normal-close",
];
const OFFICE_ACTIONS: &[&str] = &["open", "office-export", "request-normal-close"];
const CREATE_ACTIONS: &[&str] = &[
    "create",
    "open-created",
    "read-created",
    "editor-close",
    "request-normal-close",
];
const READ_ACTIONS: &[&str] = &["fresh-open", "fresh-read", "request-normal-close"];
fn hash(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.as_bytes()[14] == b'4'
        && b"89ab".contains(&value.as_bytes()[19])
        && value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}
fn identity(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GoldenOperation {
    Create,
    OfficeExport,
    Open,
    Edit,
    Undo,
    Redo,
    Save,
    RouteAway,
    RouteReturn,
    EditorClose,
    EditorReopen,
    SubDebounceEdit,
    SubDebounceClose,
    SubDebounceReopen,
    FinalRead,
    RequestNormalClose,
    FreshOpen,
    FreshRead,
}
impl GoldenOperation {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "create" => Self::Create,
            "office-export" => Self::OfficeExport,
            "open-created" => Self::Open,
            "read-created" => Self::FinalRead,
            "open" => Self::Open,
            "edit" => Self::Edit,
            "undo" => Self::Undo,
            "redo" => Self::Redo,
            "save" => Self::Save,
            "route-away" => Self::RouteAway,
            "route-return" => Self::RouteReturn,
            "editor-close" => Self::EditorClose,
            "editor-reopen" => Self::EditorReopen,
            "sub-debounce-edit" => Self::SubDebounceEdit,
            "sub-debounce-close" => Self::SubDebounceClose,
            "sub-debounce-reopen" => Self::SubDebounceReopen,
            "final-read" => Self::FinalRead,
            "request-normal-close" => Self::RequestNormalClose,
            "fresh-open" => Self::FreshOpen,
            "fresh-read" => Self::FreshRead,
            _ => return None,
        })
    }
}
#[derive(Clone)]
pub(crate) struct GoldenPlan {
    pub session_id: String,
    pub kind: String,
    pub item_id: String,
    pub phase: String,
    pub actions: Vec<GoldenOperation>,
    pub raw: Value,
}
impl GoldenPlan {
    pub fn parse(value: &Value) -> Result<Self, &'static str> {
        if value["schemaVersion"] == 2 {
            return Self::parse_create(value);
        }
        let fields = [
            "schemaVersion",
            "scope",
            "providers",
            "inputAuthority",
            "sessionId",
            "kind",
            "phase",
            "itemId",
            "candidateManifestSha256",
            "preparationSha256",
            "corpusSha256",
            "actions",
        ];
        let fresh = ["priorPid", "priorGeneration", "expectedDocumentSha256"];
        let object = value.as_object().ok_or("Golden plan must be an object")?;
        let phase = value["phase"].as_str().ok_or("Golden phase missing")?;
        if serde_json::to_vec(value)
            .map_err(|_| "Golden plan serialization")?
            .len()
            > 16384
            || fields.iter().any(|field| !object.contains_key(*field))
            || object.keys().any(|field| {
                !fields.contains(&field.as_str())
                    && !(phase == "fresh-readback" && fresh.contains(&field.as_str()))
            })
        {
            return Err("Exact bounded golden plan fields required");
        }
        if value["schemaVersion"] != 1
            || value["scope"] != "native-work-golden"
            || value["providers"] != false
            || value["inputAuthority"] != "native-owned-synthetic-callbacks"
            || value["corpusSha256"] != SUPPORTED_CORPUS
            || !hash(&value["candidateManifestSha256"])
            || !hash(&value["preparationSha256"])
        {
            return Err("Golden scope/hash/provider binding rejected");
        }
        let session = value["sessionId"]
            .as_str()
            .ok_or("Golden session missing")?;
        if session.len() != 36
            || session.as_bytes()[14] != b'4'
            || !b"89ab".contains(&session.as_bytes()[19])
            || session.bytes().enumerate().any(|(i, b)| {
                if [8, 13, 18, 23].contains(&i) {
                    b != b'-'
                } else {
                    !b.is_ascii_digit() && !(b'a'..=b'f').contains(&b)
                }
            })
        {
            return Err("Invalid golden session identity");
        }
        let kind = value["kind"].as_str().ok_or("Golden kind missing")?;
        let item = value["itemId"].as_str().ok_or("Golden item missing")?;
        if !ITEM_IDS.contains(&(kind, item)) {
            return Err("Golden family/item differs from frozen corpus");
        }
        let expected = match phase {
            "edit" => EDIT_ACTIONS,
            "office-export" if matches!(kind, "document" | "slides") => OFFICE_ACTIONS,
            "fresh-readback" => READ_ACTIONS,
            _ => return Err("Unknown golden phase"),
        };
        let actions = value["actions"]
            .as_array()
            .ok_or("Golden actions missing")?;
        if actions.len() != expected.len()
            || actions
                .iter()
                .zip(expected)
                .any(|(actual, expected)| actual.as_str() != Some(*expected))
        {
            return Err("Golden action order changed");
        }
        if phase == "fresh-readback"
            && (value["priorPid"]
                .as_u64()
                .is_none_or(|pid| pid == 0 || pid > u32::MAX as u64)
                || !value["priorGeneration"].as_str().is_some_and(identity)
                || !hash(&value["expectedDocumentSha256"]))
        {
            return Err("Fresh native readback binding missing");
        }
        Ok(Self {
            session_id: session.into(),
            kind: kind.into(),
            item_id: item.into(),
            phase: phase.into(),
            actions: expected
                .iter()
                .map(|action| GoldenOperation::parse(action).expect("literal action"))
                .collect(),
            raw: value.clone(),
        })
    }
    fn is_create(&self) -> bool {
        self.raw["schemaVersion"] == 2
    }
    fn parse_create(value: &Value) -> Result<Self, &'static str> {
        let base = [
            "schemaVersion",
            "scope",
            "providers",
            "inputAuthority",
            "sessionId",
            "kind",
            "phase",
            "candidateManifestSha256",
            "preparationSha256",
            "corpusSha256",
            "actions",
        ];
        let extra = [
            "itemId",
            "priorPid",
            "priorGeneration",
            "expectedDocumentSha256",
            "creationCheckpointSha256",
        ];
        let object = value.as_object().ok_or("Create plan must be an object")?;
        let phase = value["phase"].as_str().ok_or("Create phase missing")?;
        let fresh = phase == "native-create-fresh-readback";
        if serde_json::to_vec(value)
            .map_err(|_| "Create plan serialization")?
            .len()
            > 16384
            || base.iter().any(|key| !object.contains_key(*key))
            || object.keys().any(|key| {
                !base.contains(&key.as_str()) && !(fresh && extra.contains(&key.as_str()))
            })
            || fresh && extra.iter().any(|key| !object.contains_key(*key))
            || value["scope"] != "native-work-golden-create"
            || value["providers"] != false
            || value["inputAuthority"] != "native-owned-synthetic-callbacks"
            || value["corpusSha256"] != SUPPORTED_CORPUS
            || !hash(&value["candidateManifestSha256"])
            || !hash(&value["preparationSha256"])
        {
            return Err("Exact finite Create plan fields and sealed bindings required");
        }
        let session = value["sessionId"]
            .as_str()
            .ok_or("Create session missing")?;
        let kind = value["kind"].as_str().ok_or("Create kind missing")?;
        if !uuid(session) || !ITEM_IDS.iter().any(|(known, _)| *known == kind) {
            return Err("Create session/family invalid");
        }
        let expected = match phase {
            "native-create" => CREATE_ACTIONS,
            "native-create-fresh-readback" => READ_ACTIONS,
            _ => return Err("Unknown Create phase"),
        };
        let actions = value["actions"]
            .as_array()
            .ok_or("Create actions missing")?;
        if actions.len() != expected.len()
            || actions
                .iter()
                .zip(expected)
                .any(|(actual, expected)| actual.as_str() != Some(*expected))
        {
            return Err("Finite Create action order changed");
        }
        let item_id = if fresh {
            let id = value["itemId"].as_str().ok_or("Created item missing")?;
            if !uuid(id)
                || value["priorPid"]
                    .as_u64()
                    .is_none_or(|pid| pid == 0 || pid > u32::MAX as u64)
                || value["priorGeneration"]
                    .as_str()
                    .is_none_or(|g| !identity(g))
                || !hash(&value["expectedDocumentSha256"])
                || !hash(&value["creationCheckpointSha256"])
            {
                return Err("Fresh Create original owner/receipt binding missing");
            }
            id.into()
        } else {
            String::new()
        };
        Ok(Self {
            session_id: session.into(),
            kind: kind.into(),
            item_id,
            phase: phase.into(),
            actions: expected
                .iter()
                .map(|name| GoldenOperation::parse(name).expect("literal Create operation"))
                .collect(),
            raw: value.clone(),
        })
    }
}
fn created_receipt(
    receipt: &Value,
    inventory: &Value,
    kind: &str,
    generation: &str,
) -> Result<String, &'static str> {
    let fields = ["generation", "requestId", "itemId", "kind", "revision"];
    let id = receipt["itemId"].as_str().ok_or("Created ID absent")?;
    let inventory_fields = ["revision", "items", "complete"];
    let revision = inventory["revision"]
        .as_str()
        .ok_or("Empty inventory revision absent")?;
    if receipt.as_object().is_none_or(|object| {
        object.len() != 5 || fields.iter().any(|key| !object.contains_key(*key))
    }) || receipt["generation"] != generation
        || receipt["kind"] != kind
        || receipt["revision"] != 0
        || !uuid(id)
        || receipt["requestId"]
            .as_u64()
            .is_none_or(|id| id == 0 || id > 9_007_199_254_740_991)
        || inventory.as_object().is_none_or(|object| {
            object.len() != 3
                || inventory_fields
                    .iter()
                    .any(|key| !object.contains_key(*key))
        })
        || revision.parse::<u64>().is_err()
        || revision
            .parse::<u64>()
            .ok()
            .is_none_or(|r| r.to_string() != revision)
        || inventory["items"] != 0
        || inventory["complete"] != true
    {
        return Err("Exact generated creation ticket and complete empty inventory required");
    }
    Ok(id.into())
}
fn validate_creation_origin(origin: &Value, plan: &GoldenPlan) -> Result<(), String> {
    if !plan.is_create() || plan.phase != "native-create-fresh-readback" {
        return Err("Original creation proof is only for fresh Create readback".into());
    }
    for key in [
        "sessionId",
        "kind",
        "candidateManifestSha256",
        "preparationSha256",
        "corpusSha256",
    ] {
        if origin[key] != plan.raw[key] {
            return Err("Original creation provenance changed".into());
        }
    }
    let generation = plan.raw["priorGeneration"]
        .as_str()
        .ok_or("Prior Create generation absent")?;
    let id = created_receipt(
        &origin["receipt"],
        &origin["emptyInventory"],
        &plan.kind,
        generation,
    )
    .map_err(str::to_owned)?;
    if origin["schemaVersion"] != 2
        || origin["scope"] != "native-work-create-checkpoint"
        || origin["nativeAcceptance"] != false
        || origin["phase"] != "native-create"
        || origin["sequence"] != 1
        || origin["action"] != "create"
        || id != plan.item_id
        || origin["process"]["pid"] != plan.raw["priorPid"]
        || origin["process"]["startedAt"]
            .as_str()
            .is_none_or(|s| s.is_empty() || s.len() > 80)
        || origin["native"]["generation"] != generation
        || origin["native"]["route"] != "work"
        || origin["input"]["method"] != "native-owned-synthetic-callbacks"
        || origin["input"]["physical"] != false
        || origin["callback"]["id"] != "golden-1"
        || origin["callback"]["settled"] != true
        || origin["callback"]["replayed"] != false
        || origin.get("document").is_some()
        || origin.get("lifecycle").is_some()
        || origin["native"].get("viewId").is_some()
    {
        return Err("Original native creation receipt/owner binding rejected".into());
    }
    Ok(())
}
/// Constructed only from actual native-owned source facts, never page JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ViewBinding {
    pub generation: String,
    pub view_id: String,
    pub epoch: u64,
    pub item_id: String,
}
impl ViewBinding {
    pub fn valid(&self, item: &str) -> bool {
        identity(&self.generation)
            && identity(&self.view_id)
            && self.epoch > 0
            && self.epoch <= 9_007_199_254_740_991
            && self.item_id == item
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lifecycle {
    pub saved_revision: u64,
    pub edit_sequence: u64,
    pub retained_sequence: Option<u64>,
    pub dirty: bool,
    pub pending_mutations: u64,
    pub pending_transfers: u64,
    pub pending_drafts: u64,
    pub outcome_unknown: bool,
}
impl Lifecycle {
    fn from_value(value: &Value) -> Result<Self, String> {
        Ok(Self {
            saved_revision: value["savedRevision"]
                .as_u64()
                .ok_or("Saved revision absent")?,
            edit_sequence: value["editSequence"]
                .as_u64()
                .ok_or("Edit sequence absent")?,
            retained_sequence: value["retainedSequence"].as_u64(),
            dirty: value["dirty"].as_bool().ok_or("Dirty state absent")?,
            pending_mutations: value["pendingMutations"]
                .as_u64()
                .ok_or("Mutation count absent")?,
            pending_transfers: value["pendingTransfers"]
                .as_u64()
                .ok_or("Transfer count absent")?,
            pending_drafts: value["pendingDrafts"]
                .as_u64()
                .ok_or("Draft count absent")?,
            outcome_unknown: value["outcomeUnknown"]
                .as_bool()
                .ok_or("Outcome state absent")?,
        })
    }
    pub fn validate_bracket(
        &self,
        after: &Self,
        document_revision: u64,
    ) -> Result<(), &'static str> {
        if self != after
            || self.saved_revision != document_revision
            || self.saved_revision > 9_007_199_254_740_991
            || self.pending_mutations != 0
            || self.pending_transfers != 0
            || self.pending_drafts != 0
            || self.outcome_unknown
            || self.dirty
                && (self.edit_sequence == 0 || self.retained_sequence != Some(self.edit_sequence))
        {
            return Err("Editor source observation raced or lacks exact retained authority");
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GoldenTicket {
    pub id: u64,
    pub sequence: usize,
    pub operation: GoldenOperation,
}
struct Pending {
    ticket: GoldenTicket,
    binding: Option<ViewBinding>,
    admitted: bool,
    deadline: u64,
    checkpoint: Option<Value>,
}
/// This ledger never invokes UI operations or claims persistence on its own.
/// Native adapters begin one ordinary callback per ticket, observe through the
/// existing source channels, persist off UI, then acknowledge that exact ticket.
pub(crate) struct GoldenLedger {
    pub plan: GoldenPlan,
    position: usize,
    next: u64,
    pending: Option<Pending>,
    unknown: bool,
    creation_hash: Option<String>,
    last_persisted: Option<String>,
}
impl GoldenLedger {
    pub fn new(plan: GoldenPlan) -> Self {
        Self {
            plan,
            position: 0,
            next: 0,
            pending: None,
            unknown: false,
            creation_hash: None,
            last_persisted: None,
        }
    }
    pub fn begin(&mut self, now: u64) -> Result<GoldenTicket, &'static str> {
        if self.unknown || self.pending.is_some() {
            return Err("Golden action pending or unknown; never replay");
        }
        let operation = *self
            .plan
            .actions
            .get(self.position)
            .ok_or("Golden sequence complete")?;
        self.next = self
            .next
            .checked_add(1)
            .ok_or("Golden ticket identity exhausted")?;
        let ticket = GoldenTicket {
            id: self.next,
            sequence: self.position + 1,
            operation,
        };
        self.pending = Some(Pending {
            ticket: ticket.clone(),
            binding: None,
            admitted: false,
            deadline: now.checked_add(30_000).ok_or("Golden deadline overflow")?,
            checkpoint: None,
        });
        Ok(ticket)
    }
    #[cfg(test)]
    pub fn not_admitted(&mut self, ticket: &GoldenTicket) -> Result<(), &'static str> {
        if self.unknown
            || self
                .pending
                .as_ref()
                .is_none_or(|pending| pending.ticket != *ticket || pending.admitted)
        {
            return Err("Cannot release admitted or foreign golden action");
        }
        self.pending = None;
        Ok(())
    }
    pub fn admitted(
        &mut self,
        ticket: &GoldenTicket,
        binding: Option<ViewBinding>,
        now: u64,
    ) -> Result<(), &'static str> {
        if self.unknown {
            return Err("Golden outcome unknown");
        }
        if self.pending.as_ref().is_none_or(|pending| {
            pending.ticket != *ticket || pending.admitted || now >= pending.deadline
        }) || binding
            .as_ref()
            .is_some_and(|binding| !binding.valid(&self.plan.item_id))
        {
            self.unknown = true;
            return Err("Golden admission is stale or foreign");
        }
        let pending = self.pending.as_mut().expect("validated admission");
        pending.binding = binding;
        pending.admitted = true;
        Ok(())
    }
    pub fn expire(&mut self, now: u64) -> bool {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.admitted && now >= pending.deadline)
        {
            self.unknown = true;
        }
        self.unknown
    }
    pub fn observe(
        &mut self,
        ticket: &GoldenTicket,
        binding: &ViewBinding,
        checkpoint: Value,
        now: u64,
    ) -> Result<(), &'static str> {
        if self.expire(now) {
            return Err("Golden callback outcome unknown");
        }
        let valid = self.pending.as_ref().is_some_and(|pending| {
            pending.ticket == *ticket
                && pending.admitted
                && pending.checkpoint.is_none()
                && binding.valid(&self.plan.item_id)
                && pending
                    .binding
                    .as_ref()
                    .is_none_or(|expected| expected == binding)
        });
        if !valid {
            self.unknown = true;
            return Err("Foreign or replayed golden callback observation");
        }
        if serde_json::to_vec(&checkpoint)
            .map_err(|_| "Golden checkpoint serialization")?
            .len()
            > 256 * 1024
        {
            self.unknown = true;
            return Err("Golden checkpoint exceeds bound");
        }
        let pending = self.pending.as_mut().expect("validated pending");
        pending.binding = Some(binding.clone());
        pending.checkpoint = Some(checkpoint);
        Ok(())
    }
    fn observe_office(&mut self, ticket: &GoldenTicket, checkpoint: Value, now: u64) -> Result<(), &'static str> {
        let valid = !self.expire(now) && self.plan.phase == "office-export"
            && self.pending.as_ref().is_some_and(|p| p.ticket == *ticket && p.admitted && p.binding.is_none() && p.checkpoint.is_none())
            && matches!(ticket.operation, GoldenOperation::Open | GoldenOperation::OfficeExport | GoldenOperation::RequestNormalClose)
            && serde_json::to_vec(&checkpoint).is_ok_and(|bytes| bytes.len() <= 256 * 1024);
        if !valid { self.unknown = true; return Err("Foreign, repeated or unknown Office observation"); }
        self.pending.as_mut().expect("validated Office pending").checkpoint = Some(checkpoint);
        Ok(())
    }
    fn observe_created(
        &mut self,
        ticket: &GoldenTicket,
        generation: &str,
        checkpoint: Value,
        now: u64,
    ) -> Result<(), &'static str> {
        let valid = !self.expire(now)
            && self.plan.is_create()
            && self.plan.phase == "native-create"
            && self.position == 0
            && self.plan.item_id.is_empty()
            && self.pending.as_ref().is_some_and(|p| {
                p.ticket == *ticket
                    && p.admitted
                    && p.checkpoint.is_none()
                    && p.ticket.operation == GoldenOperation::Create
            })
            && created_receipt(
                &checkpoint["receipt"],
                &checkpoint["emptyInventory"],
                &self.plan.kind,
                generation,
            )
            .is_ok()
            && checkpoint["schemaVersion"] == 2
            && checkpoint["scope"] == "native-work-create-checkpoint"
            && checkpoint["action"] == "create"
            && checkpoint["sequence"] == ticket.sequence
            && checkpoint["native"]["generation"] == generation
            && checkpoint["native"]["route"] == "work"
            && checkpoint["callback"]["id"] == format!("golden-{}", ticket.id)
            && checkpoint["callback"]["settled"] == true
            && checkpoint["callback"]["replayed"] == false
            && serde_json::to_vec(&checkpoint).is_ok_and(|bytes| bytes.len() <= 256 * 1024);
        if !valid {
            self.unknown = true;
            return Err("Foreign, repeated or unknown native Create receipt");
        }
        self.creation_hash =
            Some(document_hash(&checkpoint).map_err(|_| "Create checkpoint hash failed")?);
        self.plan.item_id = checkpoint["receipt"]["itemId"]
            .as_str()
            .ok_or("Created ID missing")?
            .into();
        self.pending
            .as_mut()
            .expect("validated Create pending")
            .checkpoint = Some(checkpoint);
        Ok(())
    }
    fn observe_close_intent(
        &mut self,
        ticket: &GoldenTicket,
        previous: &Value,
        checkpoint: Value,
        now: u64,
    ) -> Result<(), &'static str> {
        let valid = !self.expire(now)
            && self.plan.is_create()
            && self.plan.phase == "native-create"
            && self.position == 4
            && self.pending.as_ref().is_some_and(|p| {
                p.ticket == *ticket
                    && p.admitted
                    && p.checkpoint.is_none()
                    && p.ticket.operation == GoldenOperation::RequestNormalClose
            })
            && previous["action"] == "editor-close"
            && previous["itemId"] == self.plan.item_id
            && previous["native"]["nativeVisible"] == false
            && document_hash(previous).is_ok_and(|h| {
                self.last_persisted.as_ref() == Some(&h)
                    && checkpoint["closeIntent"]["afterCheckpointSha256"] == h
            })
            && self
                .creation_hash
                .as_ref()
                .is_some_and(|h| checkpoint["creationCheckpointSha256"] == *h)
            && checkpoint["schemaVersion"] == 2
            && checkpoint["scope"] == "native-work-create-checkpoint"
            && checkpoint["action"] == "request-normal-close"
            && checkpoint["sequence"] == ticket.sequence
            && checkpoint["itemId"] == self.plan.item_id
            && checkpoint["native"]["generation"] == previous["native"]["generation"]
            && checkpoint["native"]["route"] == "workDestination"
            && checkpoint["closeIntent"]["method"] == "normal-window-close"
            && checkpoint["closeIntent"]["requested"] == true
            && checkpoint.get("document").is_none()
            && checkpoint.get("lifecycle").is_none()
            && checkpoint.get("callback").is_none()
            && serde_json::to_vec(&checkpoint).is_ok_and(|bytes| bytes.len() <= 256 * 1024);
        if !valid {
            self.unknown = true;
            return Err("Native close intent lacks its persisted actual editor-close proof");
        }
        self.pending
            .as_mut()
            .expect("validated close intent")
            .checkpoint = Some(checkpoint);
        Ok(())
    }
    pub fn checkpoint(&self, ticket: &GoldenTicket) -> Result<&Value, &'static str> {
        self.pending
            .as_ref()
            .filter(|pending| pending.ticket == *ticket)
            .and_then(|pending| pending.checkpoint.as_ref())
            .ok_or("Golden checkpoint not observed")
    }
    pub fn persisted(&mut self, ticket: &GoldenTicket) -> Result<(), &'static str> {
        if self.unknown
            || self
                .pending
                .as_ref()
                .is_none_or(|pending| pending.ticket != *ticket || pending.checkpoint.is_none())
        {
            return Err("Golden persistence receipt is stale or absent");
        }
        if self.plan.is_create() {
            self.last_persisted = Some(
                document_hash(
                    self.pending
                        .as_ref()
                        .and_then(|p| p.checkpoint.as_ref())
                        .ok_or("Persisted checkpoint absent")?,
                )
                .map_err(|_| "Persisted checkpoint hash failed")?,
            );
        }
        self.pending = None;
        self.position += 1;
        Ok(())
    }
    pub fn unknown(&self) -> bool {
        self.unknown
    }
    pub fn can_close(&self) -> bool {
        !self.unknown && self.pending.is_none()
    }
    pub fn complete(&self) -> bool {
        self.can_close() && self.position == self.plan.actions.len()
    }
}

use gpui_kit::{App, Window};
use musebench_platform::profile::{ObservationFile, PilotProfile};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    io::Read,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
    time::{Duration, Instant},
};

/// Internal adapter response. Every document and lifecycle comes from the source
/// observer, or the verified final close receipt plus a managed saved read.
#[derive(Clone)]
pub(crate) struct GoldenObservation {
    pub binding: ViewBinding,
    pub visible: bool,
    pub document: Value,
    pub lifecycle: Value,
    pub snapshot_source: &'static str,
    pub export: Option<Value>,
}
pub(crate) struct GoldenOfficeObservation {
    pub generation: String,
    pub owner_id: String,
    pub document: Value,
    pub export: Option<Value>,
}
pub(crate) enum GoldenAdapterObservation {
    Office(GoldenOfficeObservation),
    Editor(GoldenObservation),
    Created {
        receipt: Value,
        empty_inventory: Value,
    },
    OpenRequested,
}
pub(crate) type Adapter = Rc<
    dyn Fn(
        &GoldenTicket,
        &mut Window,
        &mut App,
    ) -> Result<Option<GoldenAdapterObservation>, String>,
>;
pub(crate) struct Tick {
    pub route: Option<&'static str>,
    pub close: bool,
}
struct Journal {
    request: SyncSender<Vec<Value>>,
    reply: Receiver<Result<(), String>>,
}
struct Session {
    ledger: GoldenLedger,
    generation: String,
    adapters: std::collections::BTreeMap<&'static str, Adapter>,
    controller: Receiver<Result<Value, String>>,
    process: Option<Value>,
    journal: Journal,
    frames: Vec<Value>,
    writing: Option<GoldenTicket>,
    started: Instant,
    error: Option<String>,
    close_requested: bool,
    creation: Option<Value>,
    creation_open_requested: bool,
}
thread_local! {
    static SESSION:RefCell<Option<Session>>=const{RefCell::new(None)};
    static FINISHED:RefCell<Option<Result<(),String>>>=const{RefCell::new(None)};
}
pub(crate) fn enabled() -> bool {
    SESSION.with(|session| session.borrow().is_some())
}
pub(crate) fn register(owner: &'static str, adapter: Adapter) {
    SESSION.with(|session| {
        if let Some(session) = session.borrow_mut().as_mut() {
            session.adapters.insert(owner, adapter);
        }
    });
}
pub(crate) fn remove() {
    SESSION.with(|session| {
        if let Some(session) = session.borrow_mut().take() {
            let result = if let Some(error) = session.error {
                Err(error)
            } else if !session.ledger.complete()
                || !session.close_requested
                || session.writing.is_some()
            {
                Err(
                    "Golden native owner closed before its complete persisted finite sequence"
                        .into(),
                )
            } else {
                Ok(())
            };
            FINISHED.with(|finished| *finished.borrow_mut() = Some(result));
        }
    });
}
pub(crate) fn finish(cleanup_confirmed: bool) -> Result<(), String> {
    remove();
    FINISHED.with(|finished| match finished.borrow_mut().take() {
        Some(result) => {
            if !cleanup_confirmed {
                Err("Golden source host cleanup is unconfirmed".into())
            } else {
                result
            }
        }
        None => Ok(()),
    })
}

fn canonical(value: &Value) -> Value {
    match value {
        Value::Array(values) => Value::Array(values.iter().map(canonical).collect()),
        Value::Object(values) => Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), canonical(value)))
                .collect::<std::collections::BTreeMap<_, _>>()
                .into_iter()
                .collect(),
        ),
        Value::Number(number) => number
            .as_f64()
            .filter(|n| n.is_finite() && n.fract() == 0. && n.abs() <= 9_007_199_254_740_991.)
            .map_or_else(|| value.clone(), |n| json!(n as i64)),
        _ => value.clone(),
    }
}
pub(crate) fn document_hash(value: &Value) -> Result<String, String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&canonical(value)).map_err(|error| error.to_string())?)
    ))
}
fn content_hash(value: &Value) -> Result<String, String> {
    document_hash(
        &json!({"id":value["id"],"kind":value["kind"],"title":value["title"],"data":value["data"],"assets":value["assets"]}),
    )
}
fn bounded_profile_json(
    profile: &PilotProfile,
    relative: &str,
    limit: usize,
) -> Result<(Value, String), String> {
    profile
        .revalidate_owned_paths()
        .map_err(|error| error.to_string())?;
    let before = profile
        .hash_continuation_file(relative)
        .map_err(|error| error.to_string())?;
    let path = profile.data_dir.join(relative);
    let mut input = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    input
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    let actual = format!("{:x}", Sha256::digest(&bytes));
    if bytes.is_empty()
        || bytes.len() > limit
        || actual != before
        || profile
            .hash_continuation_file(relative)
            .map_err(|error| error.to_string())?
            != before
    {
        return Err("Golden prepared file changed or exceeded bound".into());
    }
    Ok((
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?,
        actual,
    ))
}
/// Called by root main only after ordinary fixture/profile and exact package
/// verification, before GPUI starts. It has no installed-profile fallback.
pub(crate) fn install(
    profile: Arc<PilotProfile>,
    plan_path: &Path,
    expected_manifest: &str,
    generation: &str,
) -> Result<(), String> {
    if enabled() || !identity(generation) {
        return Err("Golden session already installed or generation invalid".into());
    }
    let canonical_plan = std::fs::canonicalize(plan_path).map_err(|error| error.to_string())?;
    let relative = canonical_plan
        .strip_prefix(&profile.data_dir)
        .map_err(|_| "Golden plan is outside owned profile")?;
    let relative = relative.to_str().ok_or("Golden plan path is not UTF-8")?;
    let (raw, plan_hash) = bounded_profile_json(&profile, relative, 16384)?;
    let plan = GoldenPlan::parse(&raw).map_err(str::to_owned)?;
    let expected = PathBuf::from(format!("native-golden-{}", plan.phase)).join("plan.json");
    if Path::new(relative) != expected || raw["candidateManifestSha256"] != expected_manifest {
        return Err("Golden candidate/phase plan binding differs".into());
    }
    let (preparation, preparation_hash) =
        bounded_profile_json(&profile, "native-golden-preparation.json", 1024 * 1024)?;
    let prepared_profile = preparation["profile"]
        .as_str()
        .ok_or("Golden prepared profile absent")?;
    let preparation_shape = if plan.is_create() {
        preparation["schemaVersion"] == 2
            && preparation["classification"] == "source-backed-empty-native-create-preparation-only"
            && preparation["targetCount"] == 0
            && preparation["rows"]
                .as_array()
                .is_some_and(|rows| rows.is_empty())
            && preparation["ownerReceipts"]
                .as_array()
                .is_some_and(|owners| {
                    owners.len() == 1
                        && owners[0]["name"] == "work"
                        && owners[0]["status"] == "closed"
                })
    } else {
        preparation["classification"] == "source-backed-prelaunch-preparation-only"
            && preparation["ownerReceipts"]
                .as_array()
                .is_some_and(|owners| {
                    owners.len() == 2 && owners.iter().all(|owner| owner["status"] == "closed")
                })
            && preparation["rows"].as_array().is_some_and(|rows| {
                rows.len() == 6
                    && ITEM_IDS.iter().all(|(kind, id)| {
                        rows.iter().any(|row| {
                            row["kind"] == *kind
                                && row["itemId"] == *id
                                && row["exactReadback"] == true
                        })
                    })
            })
    };
    if raw["preparationSha256"] != preparation_hash
        || !preparation_shape
        || preparation["nativeAcceptance"] != false
        || preparation["corpusSha256"] != SUPPORTED_CORPUS
        || preparation["providerRequests"] != 0
        || preparation["closed"] != true
        || std::fs::canonicalize(prepared_profile).map_err(|error| error.to_string())?
            != profile.data_dir
    {
        return Err("Golden real preparation/closed-owner binding rejected".into());
    }
    let origin_creation = if plan.phase == "native-create-fresh-readback" {
        let (origin, origin_hash) = bounded_profile_json(
            &profile,
            "native-golden-native-create/creation.json",
            256 * 1024,
        )?;
        if raw["creationCheckpointSha256"] != origin_hash || document_hash(&origin)? != origin_hash
        {
            return Err("Original native creation bytes changed".into());
        }
        validate_creation_origin(&origin, &plan)?;
        Some(origin)
    } else {
        None
    };
    if matches!(
        plan.phase.as_str(),
        "fresh-readback" | "native-create-fresh-readback"
    ) && (raw["priorPid"].as_u64() == Some(std::process::id() as u64)
        || raw["priorGeneration"] == generation)
    {
        return Err("Fresh golden owner was reused".into());
    }
    let (controller_tx, controller) = mpsc::sync_channel(1);
    let controller_profile = profile.clone();
    let controller_relative = format!("native-golden-{}/controller.json", plan.phase);
    let session_id = plan.session_id.clone();
    std::thread::Builder::new()
        .name("native-golden-controller".into())
        .spawn(move || {
            let started = Instant::now();
            let value = loop {
                match bounded_profile_json(&controller_profile, &controller_relative, 16384) {
                    Ok((value, _)) => {
                        let valid = value.as_object().is_some_and(|object| object.len() == 4)
                            && value["schemaVersion"] == 1
                            && value["sessionId"] == session_id
                            && value["planSha256"] == plan_hash
                            && value["process"]
                                .as_object()
                                .is_some_and(|object| object.len() == 2)
                            && value["process"]["pid"].as_u64() == Some(std::process::id() as u64)
                            && value["process"]["startedAt"]
                                .as_str()
                                .is_some_and(|s| !s.is_empty() && s.len() <= 80);
                        break if valid {
                            Ok(value["process"].clone())
                        } else {
                            Err("Golden controller identity differs".into())
                        };
                    }
                    Err(error) => {
                        if controller_profile
                            .data_dir
                            .join(&controller_relative)
                            .exists()
                            || started.elapsed() > Duration::from_secs(15)
                        {
                            break Err(error);
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            let _ = controller_tx.try_send(value);
        })
        .map_err(|error| error.to_string())?;
    let (request, receiver) = mpsc::sync_channel::<Vec<Value>>(1);
    let (reply_tx, reply) = mpsc::sync_channel(1);
    let journal_session = plan.session_id.clone();
    let journal_phase = plan.phase.clone();
    std::thread::Builder::new().name("native-golden-journal".into()).spawn(move||{
        while let Ok(frames)=receiver.recv(){
            let result=(||{let bytes=serde_json::to_vec(&json!({"schemaVersion":1,"scope":"native-work-golden-journal","sessionId":journal_session,"phase":journal_phase,"nativeAcceptance":false,"checkpoints":frames})).map_err(|error|error.to_string())?;profile.write_observation(ObservationFile::BenchmarkReceipt,&bytes).map_err(|error|error.to_string())})();
            if reply_tx.send(result).is_err(){break;}
        }
    }).map_err(|error|error.to_string())?;
    SESSION.with(|session| {
        *session.borrow_mut() = Some(Session {
            ledger: GoldenLedger::new(plan),
            generation: generation.into(),
            adapters: Default::default(),
            controller,
            process: None,
            journal: Journal { request, reply },
            frames: Vec::new(),
            writing: None,
            started: Instant::now(),
            error: None,
            close_requested: false,
            creation: origin_creation,
            creation_open_requested: false,
        })
    });
    Ok(())
}
/// Native runtime provides all four source identity fields. Page requests cannot
/// call this registry or choose a script, value, selector, method, or target.
pub(crate) fn callback_binding(
    request_id: u64,
    operation: &str,
    generation: &str,
    view_id: &str,
    epoch: u64,
    item_id: &str,
) -> Result<Value, String> {
    SESSION.with(|cell|{let borrowed=cell.borrow();let session=borrowed.as_ref().ok_or("Golden fixture not enabled")?;
        let pending=session.ledger.pending.as_ref().ok_or("Golden action not admitted")?;
        let expected=match pending.ticket.operation{GoldenOperation::Edit=>"edit",GoldenOperation::Undo=>"undo",GoldenOperation::Redo=>"redo",GoldenOperation::Save=>"save",GoldenOperation::SubDebounceEdit=>"sub-debounce-edit",_=>"observe"};
        let binding=ViewBinding{generation:generation.into(),view_id:view_id.into(),epoch,item_id:item_id.into()};
        if session.error.is_some()||session.generation!=generation||session.ledger.plan.item_id!=item_id||pending.ticket.id!=request_id||expected!=operation||!binding.valid(item_id)||pending.binding.as_ref().is_some_and(|current|current!=&binding){return Err("Golden callback source/ticket/operation differs".into());}
        let mut value=json!({"sessionId":session.ledger.plan.session_id,"kind":session.ledger.plan.kind,"itemId":item_id,"viewId":view_id,"epoch":epoch,"actionId":format!("golden-{request_id}"),"operation":operation});
        if session.ledger.plan.is_create(){if operation!="observe" {return Err("Native Create permits read-only editor probes".into());}value["case"]=json!("native-create");}Ok(value)
    })
}
pub(crate) fn creation_case() -> bool {
    SESSION.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|s| s.ledger.plan.is_create())
    })
}
pub(crate) fn creation_kind() -> Option<String> {
    SESSION.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|s| s.ledger.plan.is_create() && s.ledger.plan.phase == "native-create")
            .map(|s| s.ledger.plan.kind.clone())
    })
}
pub(crate) fn office_case() -> bool {
    SESSION.with(|session| session.borrow().as_ref().is_some_and(|session| session.ledger.plan.phase == "office-export"))
}
pub(crate) fn terminal_failure() -> bool {
    SESSION.with(|cell| cell.borrow().as_ref().is_some_and(|run| run.error.is_some()))
}
pub(crate) fn planned_kind() -> Option<String> {
    SESSION.with(|session| session.borrow().as_ref().map(|session| session.ledger.plan.kind.clone()))
}
pub(crate) fn planned_item() -> Option<String> {
    SESSION.with(|session| {
        session.borrow().as_ref().and_then(|session| {
            (!session.ledger.plan.item_id.is_empty()).then(|| session.ledger.plan.item_id.clone())
        })
    })
}

/// One timer tick may poll an admitted adapter. Only adapters own finite ordinary
/// callbacks; no callback is replayed merely because a timer fired again.
pub(crate) fn tick(route: &str, window: &mut Window, cx: &mut App) -> Result<Option<Tick>, String> {
    // Do not retain a RefCell borrow while invoking native adapters: their finite
    // callback admission consults the same private registry.
    let next = SESSION.with(|cell| -> Result<Option<(GoldenTicket, Adapter)>, String> {
        let mut borrowed = cell.borrow_mut();
        let Some(session) = borrowed.as_mut() else {
            return Ok(None);
        };
        if let Some(error) = &session.error {
            return Err(error.clone());
        }
        if session.started.elapsed() > Duration::from_secs(180) {
            session.error = Some("Golden native phase timed out; admitted outcome unknown".into());
            return Err(session.error.clone().unwrap());
        }
        if session.process.is_none() {
            match session.controller.try_recv() {
                Ok(Ok(process)) => session.process = Some(process),
                Ok(Err(error)) => {
                    session.error = Some(error.clone());
                    return Err(error);
                }
                Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(_) => return Err("Golden controller owner lost".into()),
            }
        }
        if let Some(ticket) = session.writing.clone() {
            match session.journal.reply.try_recv() {
                Ok(Ok(())) => {
                    session.ledger.persisted(&ticket).map_err(str::to_owned)?;
                    session.writing = None;
                }
                Ok(Err(error)) => {
                    session.error = Some(error.clone());
                    return Err(error);
                }
                Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(_) => return Err("Golden journal owner lost".into()),
            }
        }
        if session.ledger.complete() {
            return Ok(None);
        }
        let now = session.started.elapsed().as_millis() as u64;
        session.ledger.expire(now);
        if session.ledger.unknown() {
            return Err("Golden admitted action outcome unknown".into());
        }
        let ticket = if let Some(pending) = &session.ledger.pending {
            pending.ticket.clone()
        } else {
            let ticket = session.ledger.begin(now).map_err(str::to_owned)?;
            if session.ledger.plan.phase == "office-export" { eprintln!("native-office-phase ticket-{:?} route-{route}", ticket.operation); }
            session
                .ledger
                .admitted(&ticket, None, now)
                .map_err(str::to_owned)?;
            ticket
        };
        if session.ledger.plan.is_create() && session.ledger.plan.phase=="native-create" && ticket.operation==GoldenOperation::RequestNormalClose {
            let previous=session.frames.last().cloned().ok_or("Actual editor-close checkpoint missing")?;
            let creation=session.creation.as_ref().ok_or("Actual Create checkpoint missing")?;
            let mut checkpoint=json!({"schemaVersion":2,"scope":"native-work-create-checkpoint","nativeAcceptance":false,"sequence":ticket.sequence,"action":"request-normal-close","process":session.process,"native":{"generation":session.generation,"route":"workDestination"},"input":{"method":"native-owned-synthetic-callbacks","physical":false},"itemId":session.ledger.plan.item_id,"creationCheckpointSha256":document_hash(creation)?,"closeIntent":{"method":"normal-window-close","requested":true,"afterCheckpointSha256":document_hash(&previous)?}});
            for key in ["sessionId","phase","kind","candidateManifestSha256","preparationSha256","corpusSha256"] {checkpoint[key]=session.ledger.plan.raw[key].clone();}
            session.ledger.observe_close_intent(&ticket,&previous,checkpoint,now).map_err(str::to_owned)?;
            session.frames.push(session.ledger.checkpoint(&ticket).map_err(str::to_owned)?.clone());
            session.journal.request.try_send(session.frames.clone()).map_err(|_|"Golden journal admission unknown")?;session.writing=Some(ticket);return Ok(None);
        }
        let opening=matches!(ticket.operation,GoldenOperation::Open|GoldenOperation::FreshOpen);
        if session.ledger.plan.is_create() && opening && session.creation_open_requested && route!="workDestination" {return Ok(None);}
        let owner = if ticket.operation==GoldenOperation::Create || opening && (if session.ledger.plan.is_create(){!session.creation_open_requested}else{!session.adapters.contains_key("editor")})
        {
            "library"
        } else {
            "editor"
        };
        Ok(session
            .adapters
            .get(owner)
            .cloned()
            .map(|adapter| (ticket, adapter)))
    })?;
    let Some((ticket, adapter)) = next else {
        return SESSION.with(|cell| {
            let mut borrowed = cell.borrow_mut();
            Ok(borrowed.as_mut().and_then(|session| {
                if session.ledger.complete() && !session.close_requested {
                    session.close_requested = true;
                    Some(Tick {
                        route: None,
                        close: true,
                    })
                } else {
                    None
                }
            }))
        });
    };
    let requested = match ticket.operation {
        GoldenOperation::Create => Some("work"),
        GoldenOperation::RouteAway => Some("code"),
        GoldenOperation::RouteReturn => Some("workDestination"),
        GoldenOperation::Open | GoldenOperation::FreshOpen => Some(if route == "work" {
            "work"
        } else {
            "workDestination"
        }),
        _ => None,
    };
    if requested.is_some_and(|requested| requested != route) {
        return Ok(Some(Tick {
            route: requested,
            close: false,
        }));
    }
    let observed = match adapter(&ticket, window, cx) {
        Ok(value) => value,
        Err(error) => {
            // One bounded, non-sensitive stage label identifies fixture failures
            // that otherwise appear only in a hidden native status surface.
            if office_case() {
                let stage = match error.as_str() {
                    "Export source invalidated" => "export-source-invalidated",
                    "Export source kind invalid" => "export-source-kind-invalid",
                    "Export source revision invalid" => "export-source-revision-invalid",
                    "Export source identity invalid" => "export-source-identity-invalid",
                    "Export source read failed" => "export-source-read-failed",
                    "Golden Office format unavailable" => "export-format-unavailable",
                    "Export preflight was not admitted" => "export-preflight-unavailable",
                    "Export owner unavailable" => "export-owner-unavailable",
                    "Jobs owner unavailable" | "Jobs initial read unavailable" => "jobs-owner-unavailable",
                    _ => "adapter-unavailable",
                };
                eprintln!("native-office-phase failure-{stage}");
            }
            SESSION.with(|cell| {
                if let Some(session) = cell.borrow_mut().as_mut() {
                    session.error = Some(error.clone());
                    session.ledger.unknown = true;
                }
            });
            return Err(error);
        }
    };
    if let Some(observed) = observed {
        SESSION.with(|cell|->Result<(),String>{
            let mut borrowed=cell.borrow_mut();let session=borrowed.as_mut().ok_or("Golden owner disappeared")?;
            let now=session.started.elapsed().as_millis() as u64;
            match observed {
                GoldenAdapterObservation::OpenRequested => {
                    if !session.ledger.plan.is_create() || session.creation_open_requested || !matches!(ticket.operation,GoldenOperation::Open|GoldenOperation::FreshOpen) {return Err("Foreign or repeated native Create open request".into());}
                    session.creation_open_requested=true;return Ok(());
                }
                GoldenAdapterObservation::Created { receipt, empty_inventory } => {
                    let mut checkpoint=json!({"schemaVersion":2,"scope":"native-work-create-checkpoint","nativeAcceptance":false,"sequence":ticket.sequence,"action":"create","process":session.process,"native":{"generation":session.generation,"route":"work"},"input":{"method":"native-owned-synthetic-callbacks","physical":false},"callback":{"id":format!("golden-{}",ticket.id),"settled":true,"replayed":false},"receipt":receipt,"emptyInventory":empty_inventory});
                    for key in ["sessionId","phase","kind","candidateManifestSha256","preparationSha256","corpusSha256"] {checkpoint[key]=session.ledger.plan.raw[key].clone();}
                    session.ledger.observe_created(&ticket,&session.generation,checkpoint.clone(),now).map_err(str::to_owned)?;
                    session.creation=Some(checkpoint);
                }
                GoldenAdapterObservation::Office(observed) => {
                    if session.ledger.plan.phase != "office-export" || observed.generation != session.generation || observed.owner_id.is_empty() || observed.document["id"] != session.ledger.plan.item_id || observed.document["kind"] != session.ledger.plan.kind || observed.document["revision"].as_u64().is_none() { return Err("Office source receipt outside admitted identity".into()); }
                    if let Some(previous) = session.frames.first() { if previous["native"]["ownerId"] != observed.owner_id || previous["documentSha256"] != document_hash(&observed.document)? { return Err("Office Work owner or saved source changed".into()); } }
                    let mut checkpoint=json!({"schemaVersion":3,"scope":"native-work-office-checkpoint","nativeAcceptance":false,"sequence":ticket.sequence,"action":session.ledger.plan.raw["actions"][ticket.sequence-1],"process":session.process,"native":{"generation":observed.generation,"ownerId":observed.owner_id,"route":"workDestination"},"input":{"method":"native-owned-synthetic-callbacks","physical":false},"source":{"method":"work.document.read","itemId":session.ledger.plan.item_id,"revision":observed.document["revision"]},"documentSha256":document_hash(&observed.document)?,"contentSha256":content_hash(&observed.document)?,"document":observed.document});
                    for key in ["sessionId","phase","kind","itemId","candidateManifestSha256","preparationSha256","corpusSha256"] {checkpoint[key]=session.ledger.plan.raw[key].clone();}
                    if ticket.operation == GoldenOperation::OfficeExport {
                        let export=observed.export.ok_or("Office export receipt missing")?;
                        if export["itemId"]!=session.ledger.plan.item_id || export["revision"]!=checkpoint["document"]["revision"] || export["format"]!=if session.ledger.plan.kind=="document" {"docx"} else {"pptx"} || export["state"]!="completed" || !hash(&export["sha256"]) || export["bytes"].as_u64().is_none_or(|n|n==0) {return Err("Office export receipt differs from saved golden source".into());}
                        checkpoint["export"]=export;
                    } else if observed.export.is_some() {return Err("Unexpected Office export receipt".into());}
                    session.ledger.observe_office(&ticket,checkpoint,now).map_err(str::to_owned)?;
                }
                GoldenAdapterObservation::Editor(observed) => {
                    if observed.binding.generation!=session.generation||observed.document["id"]!=session.ledger.plan.item_id||observed.document["kind"]!=session.ledger.plan.kind{return Err("Golden source receipt outside admitted identity".into());}
                    let lifecycle=Lifecycle::from_value(&observed.lifecycle)?;lifecycle.validate_bracket(&lifecycle,observed.document["revision"].as_u64().ok_or("Observed document revision absent")?).map_err(str::to_owned)?;
                    let mut checkpoint=json!({"schemaVersion":1,"scope":"native-work-golden-checkpoint","nativeAcceptance":false,"sequence":ticket.sequence,"action":session.ledger.plan.raw["actions"][ticket.sequence-1],"process":session.process,"native":{"generation":observed.binding.generation,"viewId":observed.binding.view_id,"navigationEpoch":observed.binding.epoch,"nativeVisible":observed.visible},"input":{"method":"native-owned-synthetic-callbacks","physical":false},"callback":{"id":format!("golden-{}",ticket.id),"settled":true,"replayed":false},"documentSha256":document_hash(&observed.document)?,"contentSha256":content_hash(&observed.document)?,"document":observed.document,"lifecycle":observed.lifecycle,"snapshotSource":observed.snapshot_source});
                    for key in ["sessionId","phase","kind","itemId","candidateManifestSha256","preparationSha256","corpusSha256"] {checkpoint[key]=session.ledger.plan.raw[key].clone();}
                    if ticket.operation == GoldenOperation::OfficeExport {
                        let export=observed.export.ok_or("Office export receipt missing")?;
                        if export["itemId"]!=session.ledger.plan.item_id || export["revision"]!=checkpoint["document"]["revision"] || export["format"]!=if session.ledger.plan.kind=="document" {"docx"} else {"pptx"} || export["state"]!="completed" || !hash(&export["sha256"]) || export["bytes"].as_u64().is_none_or(|n|n==0) {return Err("Office export receipt differs from saved golden source".into());}
                        checkpoint["export"]=export;
                    } else if observed.export.is_some() {return Err("Unexpected golden export receipt".into());}
                    if session.ledger.plan.is_create() {
                        checkpoint["schemaVersion"]=json!(2);checkpoint["scope"]=json!("native-work-create-checkpoint");checkpoint["itemId"]=json!(session.ledger.plan.item_id);
                        checkpoint["creationCheckpointSha256"]=json!(document_hash(session.creation.as_ref().ok_or("Actual Create receipt missing")?)?);
                    }
                    session.ledger.observe(&ticket,&observed.binding,checkpoint,now).map_err(str::to_owned)?;
                }
            }
            session.frames.push(session.ledger.checkpoint(&ticket).map_err(str::to_owned)?.clone());session.journal.request.try_send(session.frames.clone()).map_err(|_|"Golden journal admission unknown")?;session.writing=Some(ticket.clone());Ok(())
        })?;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn plan() -> Value {
        json!({"schemaVersion":1,"scope":"native-work-golden","providers":false,"inputAuthority":"native-owned-synthetic-callbacks","sessionId":"20261109-0000-4000-8000-000000000001","kind":"design","phase":"edit","itemId":"909d0943-9339-4694-8332-f2f69f82aaaa","candidateManifestSha256":"a".repeat(64),"preparationSha256":"b".repeat(64),"corpusSha256":SUPPORTED_CORPUS,"actions":["open","edit","undo","redo","save","route-away","route-return","editor-close","editor-reopen","sub-debounce-edit","sub-debounce-close","sub-debounce-reopen","final-read","request-normal-close"]})
    }
    fn scope(view: &str, epoch: u64) -> ViewBinding {
        ViewBinding {
            generation: "real-generation".into(),
            view_id: view.into(),
            epoch,
            item_id: ITEM_IDS[0].1.into(),
        }
    }
    #[::core::prelude::v1::test]
    fn native_golden_rejects_script_or_provider_or_reordered_plan() {
        assert!(GoldenPlan::parse(&plan()).is_ok());
        let mut script = plan();
        script["script"] = json!("arbitrary");
        assert!(GoldenPlan::parse(&script).is_err());
        let mut providers = plan();
        providers["providers"] = json!(true);
        assert!(GoldenPlan::parse(&providers).is_err());
        let mut reorder = plan();
        reorder["actions"][0] = json!("save");
        assert!(GoldenPlan::parse(&reorder).is_err());
        let mut item = plan();
        item["itemId"] = json!("foreign");
        assert!(GoldenPlan::parse(&item).is_err());
    }
    #[::core::prelude::v1::test]
    fn native_golden_admission_is_once_and_poll_never_replays_a_ui_mutation() {
        let mut ledger = GoldenLedger::new(GoldenPlan::parse(&plan()).unwrap());
        let ticket = ledger.begin(10).unwrap();
        assert_eq!(ticket.operation, GoldenOperation::Open);
        assert!(ledger.begin(11).is_err());
        ledger
            .admitted(&ticket, Some(scope("actual-view", 1)), 12)
            .unwrap();
        assert!(ledger.begin(13).is_err());
        assert!(!ledger.can_close());
        assert!(ledger
            .admitted(&ticket, Some(scope("actual-view", 1)), 14)
            .is_err());
    }
    #[::core::prelude::v1::test]
    fn native_golden_known_nonadmission_releases_only_an_unadmitted_ticket() {
        let mut ledger = GoldenLedger::new(GoldenPlan::parse(&plan()).unwrap());
        let first = ledger.begin(1).unwrap();
        ledger.not_admitted(&first).unwrap();
        let second = ledger.begin(2).unwrap();
        assert_ne!(first.id, second.id);
        ledger.admitted(&second, Some(scope("view", 1)), 3).unwrap();
        assert!(ledger.not_admitted(&second).is_err());
    }
    #[::core::prelude::v1::test]
    fn native_golden_timeout_and_foreign_completion_are_sticky_unknown() {
        let mut ledger = GoldenLedger::new(GoldenPlan::parse(&plan()).unwrap());
        let ticket = ledger.begin(1).unwrap();
        ledger.admitted(&ticket, Some(scope("view", 1)), 2).unwrap();
        assert!(ledger.expire(30_002));
        assert!(!ledger.can_close());
        assert!(ledger.begin(30_003).is_err());
        assert!(ledger
            .observe(&ticket, &scope("view", 1), json!({}), 30_004)
            .is_err());
        let mut other = GoldenLedger::new(GoldenPlan::parse(&plan()).unwrap());
        let ticket = other.begin(1).unwrap();
        other.admitted(&ticket, Some(scope("view", 1)), 2).unwrap();
        assert!(other
            .observe(&ticket, &scope("foreign", 1), json!({}), 3)
            .is_err());
        assert!(other.unknown());
    }
    #[::core::prelude::v1::test]
    fn native_golden_does_not_advance_until_checkpoint_persistence_is_confirmed() {
        let mut ledger = GoldenLedger::new(GoldenPlan::parse(&plan()).unwrap());
        let ticket = ledger.begin(1).unwrap();
        let view = scope("view", 1);
        ledger.admitted(&ticket, Some(view.clone()), 2).unwrap();
        let checkpoint = json!({"source":"actual-source-observer","documentSha256":"c".repeat(64)});
        ledger.observe(&ticket, &view, checkpoint, 3).unwrap();
        assert!(ledger.begin(4).is_err());
        ledger.persisted(&ticket).unwrap();
        let edit = ledger.begin(5).unwrap();
        assert_eq!(edit.operation, GoldenOperation::Edit);
    }
    #[::core::prelude::v1::test]
    fn native_golden_before_after_lifecycle_must_match_exact_retained_sequence() {
        let before = Lifecycle {
            saved_revision: 7,
            edit_sequence: 2,
            retained_sequence: Some(2),
            dirty: true,
            pending_mutations: 0,
            pending_transfers: 0,
            pending_drafts: 0,
            outcome_unknown: false,
        };
        assert!(before.validate_bracket(&before, 7).is_ok());
        let mut changed = before.clone();
        changed.edit_sequence = 3;
        assert!(before.validate_bracket(&changed, 7).is_err());
        let mut stale = before.clone();
        stale.retained_sequence = Some(1);
        assert!(stale.validate_bracket(&stale, 7).is_err());
        let mut pending = before.clone();
        pending.pending_mutations = 1;
        assert!(pending.validate_bracket(&pending, 7).is_err());
        let mut unknown = before.clone();
        unknown.outcome_unknown = true;
        assert!(unknown.validate_bracket(&unknown, 7).is_err());
    }
    #[::core::prelude::v1::test]
    fn native_golden_plan_requires_v4_session_and_fresh_owner_fields() {
        let mut wrong = plan();
        wrong["sessionId"] = json!("20261109-0000-1000-8000-000000000001");
        assert!(GoldenPlan::parse(&wrong).is_err());
        let mut fresh = plan();
        fresh["phase"] = json!("fresh-readback");
        fresh["actions"] = json!(["fresh-open", "fresh-read", "request-normal-close"]);
        assert!(GoldenPlan::parse(&fresh).is_err());
        fresh["priorPid"] = json!(321);
        fresh["priorGeneration"] = json!("prior-native-generation");
        fresh["expectedDocumentSha256"] = json!("e".repeat(64));
        assert!(GoldenPlan::parse(&fresh).is_ok());
    }
    // Exact bytes captured from the actual JS continuationDocument(0) producer.
    #[::core::prelude::v1::test]
    fn native_golden_prepared_document_matches_source_js_hash() {
        let bytes = include_bytes!("../tests/fixtures/continuation-prepared-document-captured.json");
        let expected = "0603ddce2392dd973f47fbadfa7f371b00686d71a3a1177d552cc650670b5b00";
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected);
        let document: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(document_hash(&document).unwrap(), expected);
    }    #[::core::prelude::v1::test]
    fn native_golden_hash_matches_independent_js_canonical_bytes() {
        assert_eq!(
            document_hash(&json!({"z":1.0,"a":[{"y":2.0,"x":"café"}]})).unwrap(),
            "a95425cddcb15f4e43cdd33c28831740b15c58e4b4fc25b597a913cfeb0fb014"
        );
    }
    #[::core::prelude::v1::test]
    fn native_golden_private_callback_cannot_choose_source_ticket_or_operation() {
        let mut ledger = GoldenLedger::new(GoldenPlan::parse(&plan()).unwrap());
        ledger.position = 1;
        let ticket = ledger.begin(0).unwrap();
        let binding = scope("actual-native-view", 4);
        ledger.admitted(&ticket, Some(binding.clone()), 1).unwrap();
        let (_, controller) = mpsc::sync_channel(1);
        let (request, _) = mpsc::sync_channel(1);
        let (_, reply) = mpsc::sync_channel(1);
        SESSION.with(|cell| {
            *cell.borrow_mut() = Some(Session {
                ledger,
                generation: binding.generation.clone(),
                adapters: Default::default(),
                controller,
                process: None,
                journal: Journal { request, reply },
                frames: Vec::new(),
                writing: None,
                started: Instant::now(),
                error: None,
                close_requested: false,
                creation: None,
                creation_open_requested: false,
            })
        });
        let valid = callback_binding(
            ticket.id,
            "edit",
            &binding.generation,
            &binding.view_id,
            4,
            &binding.item_id,
        )
        .unwrap();
        assert_eq!(valid["operation"], "edit");
        assert!(valid.get("token").is_none());
        for (id, operation, generation, view, epoch, item) in [
            (
                ticket.id,
                "save",
                binding.generation.as_str(),
                binding.view_id.as_str(),
                4,
                binding.item_id.as_str(),
            ),
            (
                ticket.id + 1,
                "edit",
                binding.generation.as_str(),
                binding.view_id.as_str(),
                4,
                binding.item_id.as_str(),
            ),
            (
                ticket.id,
                "edit",
                "foreign",
                binding.view_id.as_str(),
                4,
                binding.item_id.as_str(),
            ),
            (
                ticket.id,
                "edit",
                binding.generation.as_str(),
                "foreign",
                4,
                binding.item_id.as_str(),
            ),
            (
                ticket.id,
                "edit",
                binding.generation.as_str(),
                binding.view_id.as_str(),
                5,
                binding.item_id.as_str(),
            ),
            (
                ticket.id,
                "edit",
                binding.generation.as_str(),
                binding.view_id.as_str(),
                4,
                "foreign",
            ),
        ] {
            assert!(callback_binding(id, operation, generation, view, epoch, item).is_err());
        }
        remove();
        assert!(!enabled());
    }
    fn native_create_case_plan(phase: &str) -> Value {
        let mut value = json!({"schemaVersion":2,"scope":"native-work-golden-create","providers":false,"inputAuthority":"native-owned-synthetic-callbacks","sessionId":"20261109-0000-4000-8000-000000000001","kind":"design","phase":phase,"candidateManifestSha256":"a".repeat(64),"preparationSha256":"b".repeat(64),"corpusSha256":SUPPORTED_CORPUS,"actions":["create","open-created","read-created","editor-close","request-normal-close"]});
        if phase == "native-create-fresh-readback" {
            value["actions"] = json!(["fresh-open", "fresh-read", "request-normal-close"]);
            value["itemId"] = json!("12345678-1234-4234-8234-123456789abc");
            value["priorPid"] = json!(1234);
            value["priorGeneration"] = json!("prior-owned-generation");
            value["expectedDocumentSha256"] = json!("c".repeat(64));
            value["creationCheckpointSha256"] = json!("d".repeat(64));
        }
        value
    }
    #[::core::prelude::v1::test]
    fn native_create_phase_accepts_no_preselected_target_and_preserves_old_fourteen_actions() {
        let parsed = GoldenPlan::parse(&native_create_case_plan("native-create")).unwrap();
        assert!(
            parsed.item_id.is_empty(),
            "Create must not start with a supplied target ID"
        );
        assert_eq!(parsed.actions.len(), 5);
        assert_eq!(EDIT_ACTIONS.len(), 14);
        assert_eq!(
            READ_ACTIONS,
            &["fresh-open", "fresh-read", "request-normal-close"]
        );
    }
    #[::core::prelude::v1::test]
    fn native_create_phase_rejects_precreated_target_and_arbitrary_action_fields() {
        for (field, value) in [
            ("itemId", json!("prepared")),
            ("script", json!("x")),
            ("providers", json!(true)),
            ("actions", json!(["open"])),
        ] {
            let mut raw = native_create_case_plan("native-create");
            raw[field] = value;
            assert!(GoldenPlan::parse(&raw).is_err(), "must reject {field}");
        }
    }
    #[::core::prelude::v1::test]
    fn native_create_phase_fresh_target_requires_prior_actual_creation_hash_and_owner() {
        let raw = native_create_case_plan("native-create-fresh-readback");
        assert_eq!(
            GoldenPlan::parse(&raw).unwrap().item_id,
            "12345678-1234-4234-8234-123456789abc"
        );
        let mut malformed = raw.clone();
        malformed["itemId"] = json!("actual-source-generated-id");
        assert!(GoldenPlan::parse(&malformed).is_err());
        for field in [
            "creationCheckpointSha256",
            "priorPid",
            "priorGeneration",
            "expectedDocumentSha256",
        ] {
            let mut bad = raw.clone();
            bad.as_object_mut().unwrap().remove(field);
            assert!(GoldenPlan::parse(&bad).is_err(), "must require {field}");
        }
    }

    fn native_create_ledger_checkpoint(ticket: &GoldenTicket) -> Value {
        json!({"schemaVersion":2,"scope":"native-work-create-checkpoint","sequence":ticket.sequence,"action":"create","native":{"generation":"actual-generation","route":"work"},"callback":{"id":format!("golden-{}",ticket.id),"settled":true,"replayed":false},"receipt":{"generation":"actual-generation","requestId":17,"itemId":"12345678-1234-4234-8234-123456789abc","kind":"design","revision":0},"emptyInventory":{"revision":"0","items":0,"complete":true}})
    }
    #[::core::prelude::v1::test]
    fn native_create_phase_binds_actual_id_once_and_never_replays_after_observation() {
        let mut ledger = GoldenLedger::new(
            GoldenPlan::parse(&native_create_case_plan("native-create")).unwrap(),
        );
        let ticket = ledger.begin(0).unwrap();
        ledger.admitted(&ticket, None, 0).unwrap();
        assert!(ledger.plan.item_id.is_empty());
        ledger
            .observe_created(
                &ticket,
                "actual-generation",
                native_create_ledger_checkpoint(&ticket),
                1,
            )
            .unwrap();
        assert_eq!(ledger.plan.item_id, "12345678-1234-4234-8234-123456789abc");
        ledger.persisted(&ticket).unwrap();
        assert!(ledger
            .observe_created(
                &ticket,
                "actual-generation",
                native_create_ledger_checkpoint(&ticket),
                2
            )
            .is_err());
        assert!(ledger.unknown());
        assert!(ledger.begin(3).is_err());
    }
    #[::core::prelude::v1::test]
    fn native_create_phase_foreign_nonempty_expired_receipts_do_not_bind_an_id() {
        for case in ["generation", "nonempty", "expired", "callback"] {
            let mut ledger = GoldenLedger::new(
                GoldenPlan::parse(&native_create_case_plan("native-create")).unwrap(),
            );
            let ticket = ledger.begin(0).unwrap();
            ledger.admitted(&ticket, None, 0).unwrap();
            let mut frame = native_create_ledger_checkpoint(&ticket);
            match case {
                "generation" => frame["receipt"]["generation"] = json!("foreign"),
                "nonempty" => frame["emptyInventory"]["items"] = json!(1),
                "callback" => frame["callback"]["replayed"] = json!(true),
                _ => {}
            }
            assert!(ledger
                .observe_created(
                    &ticket,
                    "actual-generation",
                    frame,
                    if case == "expired" { 30000 } else { 1 }
                )
                .is_err());
            assert!(ledger.plan.item_id.is_empty());
            assert!(ledger.unknown());
        }
    }

    #[::core::prelude::v1::test]
    fn native_create_phase_close_intent_requires_exact_persisted_editor_close() {
        for corrupt in [false, true] {
            let mut ledger = GoldenLedger::new(
                GoldenPlan::parse(&native_create_case_plan("native-create")).unwrap(),
            );
            let ticket = ledger.begin(0).unwrap();
            ledger.admitted(&ticket, None, 0).unwrap();
            let created = native_create_ledger_checkpoint(&ticket);
            ledger
                .observe_created(&ticket, "actual-generation", created.clone(), 1)
                .unwrap();
            ledger.persisted(&ticket).unwrap();
            let binding = ViewBinding {
                generation: "actual-generation".into(),
                view_id: "actual-view".into(),
                epoch: 1,
                item_id: ledger.plan.item_id.clone(),
            };
            let mut previous = Value::Null;
            for action in ["open-created", "read-created", "editor-close"] {
                let t = ledger.begin(2).unwrap();
                ledger.admitted(&t, None, 2).unwrap();
                previous = json!({"action":action,"itemId":ledger.plan.item_id,"native":{"generation":"actual-generation","nativeVisible":action!="editor-close"}});
                ledger.observe(&t, &binding, previous.clone(), 3).unwrap();
                ledger.persisted(&t).unwrap();
            }
            let t = ledger.begin(4).unwrap();
            ledger.admitted(&t, None, 4).unwrap();
            if corrupt {
                previous["extra"] = json!("not the persisted checkpoint");
            }
            let intent = json!({"schemaVersion":2,"scope":"native-work-create-checkpoint","sequence":t.sequence,"action":"request-normal-close","itemId":ledger.plan.item_id,"native":{"generation":"actual-generation","route":"workDestination"},"creationCheckpointSha256":document_hash(&created).unwrap(),"closeIntent":{"method":"normal-window-close","requested":true,"afterCheckpointSha256":document_hash(&previous).unwrap()}});
            let result = ledger.observe_close_intent(&t, &previous, intent, 5);
            assert_eq!(result.is_ok(), !corrupt);
            if !corrupt {
                ledger.persisted(&t).unwrap();
                assert!(ledger.complete());
            } else {
                assert!(ledger.unknown());
            }
        }
    }
}
