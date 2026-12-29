//! Pure supplied-contract ledger. No clock, input, source, cleanup or runtime authority.
use crate::continuation_measurement_contract::{
    digest, valid_hash, valid_text, MeasurementAction, MeasurementError, MeasurementOperation,
    MeasurementOwner, PhaseSource, ValidatedMeasurementPlan,
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhaseOwner {
    pub id: String,
    pub generation: String,
    pub phase_id: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptBinding {
    pub session_id: String,
    pub target: String,
    pub plan_sha256: String,
    pub owner: PhaseOwner,
}
#[derive(Clone, Debug)]
pub struct Observation {
    pub binding: ReceiptBinding,
    pub observation_id: String,
    pub sequence: u64,
    pub unknown: bool,
    pub receipt_sha256: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewIdentity {
    pub id: String,
    pub epoch: u64,
}
#[derive(Clone, Debug)]
pub struct ReadyReceipt {
    pub observation: Observation,
    pub view: ViewIdentity,
    pub trusted: bool,
    pub committed: bool,
    pub visible: bool,
    pub focused: bool,
    pub editable: bool,
}
#[derive(Clone, Debug)]
pub enum PhaseAdmission {
    PreparedLocal,
    GuardedCodeActive {
        active_sha256: String,
        first_payloads: u8,
    },
    Unknown,
}
#[derive(Clone, Debug)]
pub struct StartReceipt {
    pub observation: Observation,
    pub admission: PhaseAdmission,
}
#[derive(Clone, Debug)]
pub struct ActionReceipt {
    pub observation: Observation,
    pub action_id: String,
    pub operation: MeasurementOperation,
    pub owner: MeasurementOwner,
    pub view: ViewIdentity,
    pub source_id: String,
    pub baseline_revision: u64,
    pub revision: u64,
    pub layout_epoch: u64,
}
#[derive(Clone, Debug)]
pub struct InputRequest {
    pub action_id: String,
    pub view: ViewIdentity,
    pub source_id: String,
    pub baseline_revision: u64,
    pub input_serial: u64,
    pub layout_epoch: u64,
}
#[derive(Clone, Debug)]
pub struct InputReceipt {
    pub observation: Observation,
    pub action_id: String,
    pub view: ViewIdentity,
    pub source_id: String,
    pub revision: u64,
    pub input_serial: u64,
    pub content_sha256: String,
    pub layout_epoch: u64,
    pub handler_observed: bool,
    pub visible: bool,
    pub focused: bool,
    pub editable: bool,
}
#[derive(Clone, Debug)]
pub struct ActivityReceipt {
    pub observation: Observation,
    pub bucket_index: usize,
    pub progress: u64,
    pub owner: MeasurementOwner,
    pub view: ViewIdentity,
    pub layout_epoch: u64,
}
#[derive(Clone, Debug)]
pub struct FocusReceipt {
    pub observation: Observation,
    pub action_id: String,
    pub view: ViewIdentity,
}
#[derive(Debug, PartialEq, Eq)]
pub struct PhaseStart {
    pub origin_ms: u64,
    guarded_receipt: Option<Vec<u8>>,
}
impl PhaseStart {
    // Consumes the exact result of the successful transition; no re-query exists.
    pub fn into_guarded_receipt(self) -> Option<Vec<u8>> {
        self.guarded_receipt
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FinishState {
    Pending,
    Complete {
        active_window_duration_ms: u64,
        end_observation_elapsed_ms: u64,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LedgerStatus {
    Waiting,
    Running,
    Complete,
    Failed,
}
#[derive(Clone, Debug)]
pub struct LedgerSnapshot {
    pub status: LedgerStatus,
    pub failure: Option<String>,
    pub phase_origin_ms: Option<u64>,
    pub active_window_duration_ms: u64,
    pub end_observation_elapsed_ms: Option<u64>,
    pub actions_completed: usize,
    pub buckets_completed: usize,
    pub focus_retries: usize,
    pub event_count: usize,
    pub event_budget: usize,
    pub runtime_acceptance: bool,
    pub presentation_verified: bool,
    pub continuous_activity_verified: bool,
}

use std::collections::{BTreeMap, BTreeSet};
type Result<T> = std::result::Result<T, MeasurementError>;
#[derive(Clone, Debug)]
struct Event {
    _kind: &'static str,
    _at_ms: u64,
    _observation: Option<Observation>,
}
#[derive(Clone, Debug)]
struct PendingInput {
    request: InputRequest,
    observed: Option<InputReceipt>,
}

// Supplied Code-specific facts, not authenticated source/transport receipts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeDraftSubject {
    pub generation: String,
    pub project_id: String,
    pub task_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodeSaveOutcome {
    Applied,
    Rejected,
    Unknown,
}
#[derive(Clone, Debug)]
pub struct CodeSaveRequest {
    pub action_id: String,
    pub source_id: String,
    pub view: ViewIdentity,
    pub subject: CodeDraftSubject,
    pub operation_id: String,
    pub baseline_revision: u64,
    pub text_sha256: String,
    pub payload_sha256: String,
    pub layout_epoch: u64,
}
#[derive(Clone, Debug)]
pub struct CodeSaveCompletion {
    pub operation_id: String,
    pub subject: CodeDraftSubject,
    pub method: String,
    pub outcome: CodeSaveOutcome,
    pub applied_payload_sha256: String,
    pub applied_receipt_sha256: String,
    pub readback_operation_id: String,
    pub readback_subject: CodeDraftSubject,
    pub readback_method: String,
    pub readback_parent_receipt_sha256: String,
    pub readback_revision: u64,
    pub readback_payload_sha256: String,
    pub readback_receipt_sha256: String,
}

#[derive(Clone, Debug)]
struct CodeDraftStamp {
    cycle: u8,
    source_id: String,
    view: ViewIdentity,
    revision: u64,
    text_sha256: String,
}
fn code_identifier(s: &str) -> bool {
    !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control)
}
fn code_subject(s: &CodeDraftSubject) -> bool {
    valid_text(&s.generation)
        && code_identifier(&s.project_id)
        && s.task_id.as_deref().is_none_or(code_identifier)
}
fn subject_bytes(s: &CodeDraftSubject) -> usize {
    s.generation.len() + s.project_id.len() + s.task_id.as_ref().map_or(0, String::len)
}
fn save_request_bytes(q: &CodeSaveRequest) -> usize {
    q.action_id.len()
        + q.source_id.len()
        + q.view.id.len()
        + subject_bytes(&q.subject)
        + q.operation_id.len()
        + q.text_sha256.len()
        + q.payload_sha256.len()
}
fn save_completion_bytes(c: &CodeSaveCompletion) -> usize {
    c.operation_id.len()
        + subject_bytes(&c.subject)
        + c.method.len()
        + c.applied_payload_sha256.len()
        + c.applied_receipt_sha256.len()
        + c.readback_operation_id.len()
        + subject_bytes(&c.readback_subject)
        + c.readback_method.len()
        + c.readback_parent_receipt_sha256.len()
        + c.readback_payload_sha256.len()
        + c.readback_receipt_sha256.len()
}

struct EditorOpenState {
    item_id: String,
    view: ViewIdentity,
    source_id: String,
    serial: u64,
    saved_revision: u64,
    edit_sequence: u64,
    title: String,
    content_sha256: String,
    cycle: u8,
    cycle_revision: u64,
    last_title: String,
    last_content: String,
    callback_serial: u64,
    target_title: Option<String>,
    target_content: Option<String>,
}
struct PendingEditor {
    action: MeasurementAction,
    facts: crate::continuation_measurement_editor_proof::EditorMutationFacts,
}

pub struct MeasurementLedger {
    plan: ValidatedMeasurementPlan,
    binding: ReceiptBinding,
    created_at: u64,
    last_clock: u64,
    origin: Option<u64>,
    guarded_start_digest: Option<String>,
    status: LedgerStatus,
    failure: Option<String>,
    ready: bool,
    completed: usize,
    buckets: usize,
    progress: u64,
    sequence: u64,
    focus_retries: usize,
    end_observation_elapsed_ms: Option<u64>,
    events: Vec<Event>,
    owned_receipts: Vec<Vec<u8>>,
    seen: BTreeSet<String>,
    epochs: BTreeMap<String, u64>,
    revisions: BTreeMap<String, u64>,
    layouts: BTreeMap<String, u64>,
    input_serials: BTreeMap<String, u64>,
    pending_input: Option<PendingInput>,
    pending_code_save: Option<CodeSaveRequest>,
    last_code_draft: Option<CodeDraftStamp>,
    last_activity_action: Option<(u64, ActionReceipt)>,
    consumed_save_ids: Vec<String>,
    consumed_readback_ids: Vec<String>,
    code_save_limit: usize,
    editor_open: Option<EditorOpenState>,
    pending_editor: Option<PendingEditor>,
}
// Closed internal evidence shapes. Owner call sites construct these only after
// their existing checked callback/paint or single-use source proof succeeds.
pub(crate) struct PersonalOwnerFacts {
    pub action_id: String, pub callback_id: String, pub callback_serial: u64,
    pub generation: String, pub input_serial: u64, pub navigation_epoch: u64,
    pub origin: String, pub paint_serial: u64, pub source_sha256: String,
    pub view_id: String, pub account_generation: u64, pub content_sha256: Option<String>,
    pub input_lineage: Option<(String, u64)>,
}
pub(crate) struct ActivityOwnerFacts {
    pub action_id: String, pub action_observation: Observation,
    pub bucket: usize, pub progress: u64, pub view: ViewIdentity,
    pub source_id: String, pub paint_serial: u64,
}
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PersonalReadyDocument {
    pub destination: String, pub view_id: String, pub generation: String,
    pub account_generation: u64, pub navigation_epoch: u64, pub origin: String,
    pub source_sha256: String, pub source_action_id: String, pub callback_serial: u64,
}
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PersonalReadyWitness { pub partition_sha256: String, pub documents: [PersonalReadyDocument; 3] }
// Move-only editor witness comes from the actual current Work source observer.
pub(crate) struct MixedStartWitness {
    pub editor: crate::continuation_measurement_editor_proof::PreparedEditorWitness,
    pub personal: PersonalReadyWitness,
}
impl MixedStartWitness {
    pub(crate) fn valid(&self) -> bool {
        let e = self.editor.facts();
        if ![&e.action_id, &e.item_id, &e.kind, &e.generation, &e.view.id].iter().all(|s| valid_text(s))
            || !valid_hash(&e.document_sha256) || e.view.epoch == 0 || e.paint_serial == 0 || e.observer_serial == 0
            || !valid_hash(&self.personal.partition_sha256) { return false; }
        let mut views = BTreeSet::new();
        self.personal.documents.iter().zip(["bot", "chat", "ideas"]).all(|(d, expected)| {
            let origin = if expected == "chat" { "https://www.meta.ai" } else { "https://muse.ai" };
            d.destination == expected && d.origin == origin && valid_text(&d.view_id) && valid_text(&d.generation)
                && d.generation == self.personal.documents[0].generation
                && d.account_generation == self.personal.documents[0].account_generation
                && valid_text(&d.source_action_id) && d.navigation_epoch > 0 && d.callback_serial > 0
                && valid_hash(&d.source_sha256) && views.insert(d.view_id.as_str())
        })
    }
}
pub(crate) enum OwnerRecord<'a> {
    PreparedWorkspaceStart {
        preparation: &'a str,
        work: &'a (ViewIdentity, String, u64),
        finance: &'a (ViewIdentity, String, u64),
    },
    WorkInput(&'a crate::continuation_measurement_work::WorkInputFacts),
    WorkAction(&'a crate::continuation_measurement_work::WorkActionEvidence),
    FinanceInput(&'a crate::finance::FinanceNativeInput),
    FinanceAction(&'a crate::continuation_measurement_finance::FinanceEvidence),
    PreparedLocalStart(&'a MixedStartWitness),
    IdleStart(&'a crate::host_service::IdleSourceObservation),
    Startup(&'a crate::continuation_measurement_code::CodeStartupProof),
    Activity(&'a ActivityOwnerFacts),
    CodeSelect(&'a crate::continuation_measurement_code::CodeSelectFacts),
    CodeHistory(&'a crate::continuation_measurement_code::CodeHistoryFacts),
    CodeInput(&'a crate::continuation_measurement_code::CodeInputEvidence),
    CodeDraft(&'a crate::continuation_measurement_code::CodeDraftFacts),
    CodeSaveCompletion(&'a crate::continuation_measurement_code::CodeSavePersistenceFacts),
    EditorOpen(&'a crate::continuation_measurement_editor_proof::EditorOpenFacts),
    EditorInput(&'a crate::continuation_measurement_editor_proof::EditorInputEvidence),
    EditorCompletion(&'a crate::continuation_measurement_editor_proof::EditorMutationFacts),
    PersonalAction(&'a PersonalOwnerFacts),
    PersonalInput(&'a PersonalOwnerFacts),
    PersonalCompletion(&'a PersonalOwnerFacts),
}
pub(crate) struct PreparedOwnerRecord { observation: Observation, bytes: Vec<u8> }
impl PreparedOwnerRecord { pub(crate) fn observation(&self) -> Observation { self.observation.clone() } }
struct CappedOwnerBytes(Vec<u8>);
impl std::io::Write for CappedOwnerBytes {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len().checked_add(bytes.len()).is_none_or(|len| len > 16 * 1024) { return Err(std::io::Error::other("owner evidence limit")); }
        self.0.extend_from_slice(bytes); Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}
fn bounded_owner_strings(strings: &[&str]) -> std::result::Result<(), String> {
    let total = strings.iter().try_fold(0usize, |sum, value| sum.checked_add(value.len())).ok_or("owner evidence overflow")?;
    if total > 16 * 1024 { return Err("owner evidence too large".into()); }
    Ok(())
}
fn editor_owner_fields(p: &crate::continuation_measurement_editor_proof::EditorOpenFacts) -> std::result::Result<serde_json::Map<String, serde_json::Value>, String> {
    bounded_owner_strings(&[&p.action_id,&p.content_sha256,&p.document_sha256,&p.flush_state,&p.item_id,&p.view.id,&p.snapshot_source,&p.source_id,&p.title])?;
    Ok(serde_json::json!({"actionId":p.action_id,"contentSha256":p.content_sha256,"dirty":p.dirty,"documentSha256":p.document_sha256,"editSequence":p.edit_sequence,"flushState":p.flush_state,"itemId":p.item_id,"navigationEpoch":p.view.epoch,"observerSerial":p.observer_serial,"outcomeUnknown":p.outcome_unknown,"paintSerial":p.paint_serial,"pendingAssetStreams":p.pending_asset_streams,"pendingDrafts":p.pending_drafts,"pendingMutations":p.pending_mutations,"pendingTransfers":p.pending_transfers,"savedRevision":p.saved_revision,"savedSequence":p.saved_sequence,"snapshotSource":p.snapshot_source,"sourceId":p.source_id,"titleSha256":digest(p.title.as_bytes()),"viewId":p.view.id}).as_object().expect("fixed object").clone())
}
fn code_input_owner_fields(p:&crate::continuation_measurement_code::CodeInputEvidence)->std::result::Result<serde_json::Map<String,serde_json::Value>,String>{
    bounded_owner_strings(&[&p.action_id,&p.owner.id,&p.owner.generation,&p.owner.view.id,&p.owner.source_id,&p.text_sha256])?;
    if !valid_hash(&p.text_sha256) || p.handler_elapsed_ms>p.update_elapsed_ms || p.input_serial==0 || p.event_serial==0 || p.layout_epoch==0 || p.visible_bounds.iter().any(|v|!v.is_finite()) || p.visible_bounds[2]<=0. || p.visible_bounds[3]<=0. {return Err("invalid Code input evidence".into());}
    Ok(serde_json::json!({"actionId":p.action_id,"ownerId":p.owner.id,"generation":p.owner.generation,"viewId":p.owner.view.id,"viewEpoch":p.owner.view.epoch,"sourceId":p.owner.source_id,"selectionEpoch":p.owner.selection_epoch,"baselineRevision":p.baseline_revision,"inputSerial":p.input_serial,"eventSerial":p.event_serial,"contentSha256":p.text_sha256,"handlerElapsedMs":p.handler_elapsed_ms,"updateElapsedMs":p.update_elapsed_ms,"layoutEpoch":p.layout_epoch,"visibleBounds":p.visible_bounds}).as_object().expect("fixed object").clone())
}
fn code_save_admission_owner_fields(p:&crate::continuation_measurement_code::CodeSaveAdmissionFacts)->std::result::Result<serde_json::Map<String,serde_json::Value>,String>{
    bounded_owner_strings(&[&p.action_id,&p.owner.id,&p.owner.generation,&p.owner.source_id,&p.owner.view.id,&p.ticket.id])?;
    let request=serde_json::to_vec(&p.request).map_err(|_|"Code save request serialization")?;
    if request.len()>16*1024 {return Err("Code save request too large".into());}
    Ok(serde_json::json!({"actionId":p.action_id,"ownerId":p.owner.id,"generation":p.owner.generation,"viewId":p.owner.view.id,"viewEpoch":p.owner.view.epoch,"sourceId":p.owner.source_id,"selectionEpoch":p.owner.selection_epoch,"ticketId":p.ticket.id,"requestSha256":digest(&request),"baselineRevision":p.baseline_revision,"layoutFloor":p.layout_floor,"deadlineMs":p.deadline_ms}).as_object().expect("fixed object").clone())
}
fn code_save_owner_fields(p:&crate::continuation_measurement_code::CodeSavePersistenceFacts)->std::result::Result<serde_json::Map<String,serde_json::Value>,String>{
    let mut fields=code_save_admission_owner_fields(&p.admission)?;
    bounded_owner_strings(&[&p.applied_typed_sha256,&p.read_ticket.id,&p.read_parent_ticket_id,&p.read_parent_typed_sha256,&p.shelf_typed_sha256])?;
    if !valid_hash(&p.applied_typed_sha256) || !valid_hash(&p.shelf_typed_sha256) || p.read_parent_ticket_id!=p.admission.ticket.id || p.read_parent_typed_sha256!=p.applied_typed_sha256 || p.read_serial==0 || p.layout_epoch<=p.admission.layout_floor {return Err("invalid Code save persistence".into());}
    fields.insert("appliedSha256".into(),serde_json::json!(p.applied_typed_sha256));fields.insert("readTicketId".into(),serde_json::json!(p.read_ticket.id));fields.insert("readSerial".into(),serde_json::json!(p.read_serial));fields.insert("shelfSha256".into(),serde_json::json!(p.shelf_typed_sha256));fields.insert("readbackRevision".into(),serde_json::json!(p.shelf.draft_revision.0));fields.insert("layoutEpoch".into(),serde_json::json!(p.layout_epoch));Ok(fields)
}
impl OwnerRecord<'_> {
    fn kind(&self) -> &'static str { match self { Self::PreparedWorkspaceStart {..} => "prepared-work-finance-start", Self::WorkInput(_) => "work-input", Self::WorkAction(_) => "work-action", Self::FinanceInput(_) => "finance-input", Self::FinanceAction(_) => "finance-action", Self::IdleStart(_) => "prepared-idle-start", Self::PreparedLocalStart(_) => "prepared-local-start", Self::Activity(_) => "mixed-activity", Self::CodeSelect(_) => "code-select", Self::CodeHistory(_) => "code-history", Self::CodeInput(_) => "code-input", Self::CodeDraft(_) => "code-draft", Self::CodeSaveCompletion(_) => "code-save-completion", Self::Startup(_) => "startup-ready", Self::EditorOpen(_) => "editor-open", Self::EditorInput(_) => "editor-input", Self::EditorCompletion(_) => "editor-completion", Self::PersonalAction(_) => "personal-action", Self::PersonalInput(_) => "personal-input", Self::PersonalCompletion(_) => "personal-input-completion" } }
    fn bounded_fields(&self) -> std::result::Result<serde_json::Map<String, serde_json::Value>, String> {
        use crate::continuation_measurement_editor_proof::EditorMutationJoin;
        match self {
            Self::PreparedWorkspaceStart {preparation,work,finance} => {
                bounded_owner_strings(&[&work.0.id,&work.1,&finance.0.id,&finance.1])?;
                if !valid_hash(preparation) || work.0.id==finance.0.id || work.0.epoch==0 ||
                    finance.0.epoch==0 || work.2==0 || finance.2==0 {
                    return Err("prepared pane layout or source identity missing".into());
                }
                Ok(serde_json::json!({
                    "preparationSha256":preparation,
                    "work":{"viewId":work.0.id,"viewEpoch":work.0.epoch,"sourceId":work.1,"layoutEpoch":work.2},
                    "finance":{"viewId":finance.0.id,"viewEpoch":finance.0.epoch,"sourceId":finance.1,"layoutEpoch":finance.2}
                }).as_object().expect("workspace fields").clone())
            }
            Self::WorkInput(p) => {
                let e=&p.event;
                bounded_owner_strings(&[&e.action_id,&e.view.id,&e.source_id,&e.text])?;
                if ![&e.action_id,&e.view.id,&e.source_id].iter().all(|v|valid_text(v))
                    || e.view.epoch==0 || e.input_serial==0 || !e.handler_observed || !e.focused || !e.visible || !e.editable
                    || p.handler_layout_epoch==0 || p.layout_epoch<=p.handler_layout_epoch {
                    return Err("Work matching input paint absent".into());
                }
                Ok(serde_json::json!({"actionId":e.action_id,"viewId":e.view.id,"viewEpoch":e.view.epoch,
                    "sourceId":e.source_id,"revision":e.revision,"queryScope":e.query_scope,"inputSerial":e.input_serial,
                    "contentSha256":digest(e.text.as_bytes()),"handlerLayoutEpoch":p.handler_layout_epoch,"layoutEpoch":p.layout_epoch,
                    "scope":"native-handler-to-matching-input-paint-not-presentation"}).as_object().expect("fixed Work input fields").clone())
            }
            Self::WorkAction(p) => {
                bounded_owner_strings(&[&p.action_id,&p.view.id,&p.source_id,p.target_id.as_deref().unwrap_or(""),
                    p.selected_item_id.as_deref().unwrap_or(""),p.content_sha256.as_deref().unwrap_or("")])?;
                if ![&p.action_id,&p.view.id,&p.source_id].iter().all(|v|valid_text(v)) || p.view.epoch==0
                    || p.layout_epoch==0 || p.revision<p.baseline_revision || p.input_serial==Some(0)
                    || p.target_id.as_ref().is_some_and(|v|!valid_text(v))
                    || p.selected_item_id.as_ref().is_some_and(|v|!valid_text(v))
                    || p.content_sha256.as_ref().is_some_and(|v|!valid_hash(v)) {
                    return Err("invalid Work source/layout evidence".into());
                }
                Ok(serde_json::json!({"actionId":p.action_id,"viewId":p.view.id,"viewEpoch":p.view.epoch,"sourceId":p.source_id,
                    "baselineRevision":p.baseline_revision,"revision":p.revision,"queryScope":p.query_scope,
                    "targetId":p.target_id,"selectedItemId":p.selected_item_id,"layoutEpoch":p.layout_epoch,
                    "inputSerial":p.input_serial,"contentSha256":p.content_sha256}).as_object().expect("fixed Work action fields").clone())
            }
            Self::FinanceInput(p) => {
                bounded_owner_strings(&[&p.request.action_id,&p.request.view.id,&p.request.source_id,&p.content_sha256])?;
                if !p.update_painted || !p.handler_observed || !p.visible || !p.focused || !p.editable
                    || !valid_hash(&p.content_sha256) || p.layout_epoch<=p.request.layout_epoch
                    || p.revision!=p.request.baseline_revision {return Err("Finance matching input paint absent".into());}
                Ok(serde_json::json!({"actionId":p.request.action_id,"viewId":p.request.view.id,"viewEpoch":p.request.view.epoch,
                    "sourceId":p.request.source_id,"inputSerial":p.request.input_serial,"baselineRevision":p.request.baseline_revision,
                    "revision":p.revision,"layoutEpoch":p.layout_epoch,"contentSha256":p.content_sha256,
                    "scope":"native-handler-to-matching-input-paint-not-presentation"}).as_object().expect("fixed Finance input fields").clone())
            }
            Self::FinanceAction(p) => {
                bounded_owner_strings(&[&p.action_id,&p.view.id,&p.source_id,&p.evidence_sha256])?;
                if p.owner!=MeasurementOwner::Finance || p.operation.owner()!=MeasurementOwner::Finance
                    || !valid_hash(&p.evidence_sha256) || p.layout_epoch==0 || p.revision<p.baseline_revision {
                    return Err("invalid Finance source/layout evidence".into());
                }
                Ok(serde_json::json!({"actionId":p.action_id,"viewId":p.view.id,"viewEpoch":p.view.epoch,
                    "sourceId":p.source_id,"baselineRevision":p.baseline_revision,"revision":p.revision,
                    "layoutEpoch":p.layout_epoch,"sourceEvidenceSha256":p.evidence_sha256}).as_object().expect("fixed Finance action fields").clone())
            }
            Self::IdleStart(observation) => {
                Ok(serde_json::json!({"sourceSerial":observation.serial(),"sourceReceipt":observation.receipt()}).as_object().expect("fixed idle owner fields").clone())
            }
            Self::PreparedLocalStart(witness) => {
                if !witness.valid() { return Err("invalid current mixed startup witness".into()); }
                let e = witness.editor.facts();
                Ok(serde_json::json!({"editorActionId": e.action_id, "editorItemId": e.item_id, "editorKind": e.kind,
                    "editorSavedRevision": e.saved_revision, "editorDocumentSha256": e.document_sha256,
                    "editorGeneration": e.generation, "editorViewId": e.view.id,
                    "editorNavigationEpoch": e.view.epoch, "editorPaintSerial": e.paint_serial,
                    "editorObserverSerial": e.observer_serial, "personal": witness.personal
                }).as_object().expect("fixed witness").clone())
            }
            Self::Startup(proof) => {
                let p = proof.evidence();
                bounded_owner_strings(&[&p.action_id, &p.owner.id, &p.owner.generation, &p.owner.view.id, &p.owner.source_id, &p.text_sha256])?;
                if p.action_id != "startup" || p.text_sha256 != digest(crate::continuation_measurement_code::STARTUP_INPUT.as_bytes())
                    || p.visible_bounds.iter().any(|v| !v.is_finite()) || p.visible_bounds[2] <= 0. || p.visible_bounds[3] <= 0. {
                    return Err("invalid startup proof".into());
                }
                Ok(serde_json::json!({"actionId":p.action_id,"inputOwnerId":p.owner.id,"generation":p.owner.generation,
                    "viewId":p.owner.view.id,"navigationEpoch":p.owner.view.epoch,"selectionEpoch":p.owner.selection_epoch,
                    "sourceId":p.owner.source_id,"baselineRevision":p.baseline_revision,"inputSerial":p.input_serial,
                    "eventSerial":p.event_serial,"contentSha256":p.text_sha256,"handlerElapsedMs":p.handler_elapsed_ms,
                    "updateElapsedMs":p.update_elapsed_ms,"layoutEpoch":p.layout_epoch,"visibleBounds":p.visible_bounds
                }).as_object().expect("fixed object").clone())
            }
            Self::Activity(p) => {
                bounded_owner_strings(&[&p.action_id, &p.action_observation.observation_id, &p.action_observation.receipt_sha256, &p.view.id, &p.source_id])?;
                Ok(serde_json::json!({"actionId":p.action_id,"actionObservationId":p.action_observation.observation_id,"actionObservationSequence":p.action_observation.sequence,"actionReceiptSha256":p.action_observation.receipt_sha256,"bucket":p.bucket,"progress":p.progress,"viewId":p.view.id,"navigationEpoch":p.view.epoch,"sourceId":p.source_id,"paintSerial":p.paint_serial}).as_object().expect("fixed object").clone())
            }
            Self::CodeInput(p) => code_input_owner_fields(p),
            Self::CodeSelect(p) => {
                bounded_owner_strings(&[&p.action_id,&p.owner.id,&p.owner.generation,&p.owner.source_id,&p.owner.view.id,&p.selection_ticket.id,&p.snapshot_ticket.id,&p.applied_typed_sha256,&p.snapshot_typed_sha256])?;
                if !valid_hash(&p.applied_typed_sha256) || !valid_hash(&p.snapshot_typed_sha256) || p.paint.serial==0 || !p.paint.visible || !p.paint.active || p.snapshot_parent_ticket_id!=p.selection_ticket.id || p.snapshot_parent_typed_sha256!=p.applied_typed_sha256 {return Err("invalid Code select evidence".into());}
                Ok(serde_json::json!({"actionId":p.action_id,"ownerId":p.owner.id,"generation":p.owner.generation,"viewId":p.owner.view.id,"viewEpoch":p.owner.view.epoch,"sourceId":p.owner.source_id,"selectionEpoch":p.owner.selection_epoch,"baselineRevision":p.baseline_revision,"selectionTicketId":p.selection_ticket.id,"appliedSha256":p.applied_typed_sha256,"snapshotTicketId":p.snapshot_ticket.id,"snapshotSha256":p.snapshot_typed_sha256,"paintSerial":p.paint.serial,"renderGeneration":p.paint.render_generation,"paintElapsedMs":p.paint.elapsed_ms}).as_object().expect("fixed object").clone())
            }
            Self::CodeHistory(p) => {
                bounded_owner_strings(&[&p.action_id,&p.owner.id,&p.owner.generation,&p.owner.source_id,&p.owner.view.id,&p.ticket.id,&p.before_first,&p.after_first,&p.removed_sha256,&p.added_sha256,&p.anchor_id])?;
                if p.before_first==p.after_first || p.removed_count!=100 || p.added_count!=100 || p.loaded_count!=600 || p.total!=10000 || !valid_hash(&p.removed_sha256) || !valid_hash(&p.added_sha256) || p.layout_epoch==0 {return Err("invalid Code history evidence".into());}
                Ok(serde_json::json!({"actionId":p.action_id,"ownerId":p.owner.id,"generation":p.owner.generation,"viewId":p.owner.view.id,"viewEpoch":p.owner.view.epoch,"sourceId":p.owner.source_id,"selectionEpoch":p.owner.selection_epoch,"ticketId":p.ticket.id,"baselineRevision":p.baseline_revision,"revision":p.revision,"beforeFirstSha256":digest(p.before_first.as_bytes()),"afterFirstSha256":digest(p.after_first.as_bytes()),"removedSha256":p.removed_sha256,"addedSha256":p.added_sha256,"anchorSha256":digest(p.anchor_id.as_bytes()),"anchorOffsetMilliPx":p.anchor_offset_milli_px,"layoutEpoch":p.layout_epoch,"removedCount":p.removed_count,"addedCount":p.added_count,"loadedCount":p.loaded_count,"total":p.total}).as_object().expect("fixed object").clone())
            }
            Self::CodeDraft(p) => {
                let mut fields=code_input_owner_fields(&p.input)?;
                let persistence=code_save_owner_fields(&p.persistence)?;
                fields.insert("persistence".into(),serde_json::Value::Object(persistence));Ok(fields)
            }
            Self::CodeSaveCompletion(p) => code_save_owner_fields(p),
            Self::EditorOpen(p) => editor_owner_fields(p),
            Self::EditorInput(p) => {
                bounded_owner_strings(&[&p.action_id,&p.content_sha256,&p.view.id,&p.source_id])?;
                Ok(serde_json::json!({"actionId":p.action_id,"contentSha256":p.content_sha256,"inputSerial":p.input_serial,"layoutEpoch":p.layout_epoch,"navigationEpoch":p.view.epoch,"revision":p.revision,"sourceId":p.source_id,"viewId":p.view.id}).as_object().expect("fixed object").clone())
            }
            Self::EditorCompletion(f) => {
                let mut fields = editor_owner_fields(&f.snapshot)?;
                match &f.join {
                    EditorMutationJoin::Input { input_serial, observation_id, observation_sequence } => {
                        bounded_owner_strings(&[observation_id])?;
                        fields.insert("joinKind".into(), serde_json::json!("input")); fields.insert("inputSerial".into(), serde_json::json!(input_serial)); fields.insert("joinObservationId".into(), serde_json::json!(observation_id)); fields.insert("joinObservationSequence".into(), serde_json::json!(observation_sequence));
                    }
                    EditorMutationJoin::Command { operation: _, callback_sequence } => { fields.insert("joinKind".into(), serde_json::json!("source-command")); fields.insert("callbackSequence".into(), serde_json::json!(callback_sequence)); }
                    EditorMutationJoin::Baseline => return Err("editor completion baseline denied".into()),
                }
                if let Some(hash) = &f.non_title_sha256 { bounded_owner_strings(&[hash])?; }
                fields.insert("retainedSequence".into(), serde_json::json!(f.retained_sequence)); fields.insert("nonTitleSha256".into(), serde_json::json!(f.non_title_sha256)); Ok(fields)
            }
            Self::PersonalAction(p) | Self::PersonalInput(p) | Self::PersonalCompletion(p) => {
                bounded_owner_strings(&[&p.action_id,&p.callback_id,&p.generation,&p.origin,&p.source_sha256,&p.view_id,p.content_sha256.as_deref().unwrap_or(""),p.input_lineage.as_ref().map_or("", |v| v.0.as_str())])?;
                let mut fields = serde_json::json!({"accountGeneration":p.account_generation,"actionId":p.action_id,"callbackId":p.callback_id,"callbackSerial":p.callback_serial,"generation":p.generation,"inputSerial":p.input_serial,"navigationEpoch":p.navigation_epoch,"origin":p.origin,"paintSerial":p.paint_serial,"sourceSha256":p.source_sha256,"viewId":p.view_id}).as_object().expect("fixed object").clone();
                if let Some(hash) = &p.content_sha256 { fields.insert("contentSha256".into(), serde_json::json!(hash)); }
                if let Some((id, sequence)) = &p.input_lineage { fields.insert("inputObservationId".into(), serde_json::json!(id)); fields.insert("inputObservationSequence".into(), serde_json::json!(sequence)); }
                Ok(fields)
            }
        }
    }
}
pub(crate) fn code_save_request_from_facts(p:&crate::continuation_measurement_code::CodeSaveAdmissionFacts)->std::result::Result<CodeSaveRequest,String>{
    code_save_admission_owner_fields(p)?;
    let payload=serde_json::to_vec(&p.request).map_err(|_|"Code save request serialization")?;
    Ok(CodeSaveRequest{action_id:p.action_id.clone(),source_id:p.owner.source_id.clone(),view:p.owner.view.clone(),subject:CodeDraftSubject{generation:p.owner.generation.clone(),project_id:p.request.owner.project_id.clone(),task_id:p.request.owner.task_id.clone()},operation_id:p.ticket.id.clone(),baseline_revision:p.baseline_revision,text_sha256:digest(p.request.text.as_bytes()),payload_sha256:digest(&payload),layout_epoch:p.layout_floor})
}
pub(crate) fn code_save_completion_from_facts(p:&crate::continuation_measurement_code::CodeSavePersistenceFacts)->std::result::Result<CodeSaveCompletion,String>{
    code_save_owner_fields(p)?;
    let request=code_save_request_from_facts(&p.admission)?;
    Ok(CodeSaveCompletion{operation_id:request.operation_id,subject:request.subject.clone(),method:"code.draft.save".into(),outcome:CodeSaveOutcome::Applied,applied_payload_sha256:request.payload_sha256.clone(),applied_receipt_sha256:p.applied_typed_sha256.clone(),readback_operation_id:p.read_ticket.id.clone(),readback_subject:request.subject,readback_method:"code.prompts.read".into(),readback_parent_receipt_sha256:p.read_parent_typed_sha256.clone(),readback_revision:p.shelf.draft_revision.0,readback_payload_sha256:request.payload_sha256,readback_receipt_sha256:p.shelf_typed_sha256.clone()})
}
impl MeasurementLedger {
    pub fn new(plan: ValidatedMeasurementPlan, owner: PhaseOwner, now_ms: u64) -> Result<Self> {
        if ![&owner.id, &owner.generation, &owner.phase_id]
            .iter()
            .all(|s| valid_text(s))
        {
            return Err(MeasurementError("invalid fixed phase owner"));
        }
        let binding = ReceiptBinding {
            session_id: plan.binding.session_id.clone(),
            target: plan.binding.target.clone(),
            plan_sha256: plan.plan_sha256().into(),
            owner,
        };
        let code_save_limit = plan
            .actions()
            .iter()
            .filter(|a| a.operation == MeasurementOperation::CodeSave)
            .count();
        Ok(Self {
            plan,
            binding,
            created_at: now_ms,
            last_clock: now_ms,
            origin: None,
            guarded_start_digest: None,
            status: LedgerStatus::Waiting,
            failure: None,
            ready: false,
            completed: 0,
            buckets: 0,
            progress: 0,
            sequence: 0,
            focus_retries: 0,
            end_observation_elapsed_ms: None,
            events: Vec::new(),
            owned_receipts: Vec::new(),
            seen: BTreeSet::new(),
            epochs: BTreeMap::new(),
            revisions: BTreeMap::new(),
            layouts: BTreeMap::new(),
            input_serials: BTreeMap::new(),
            pending_input: None,
            pending_code_save: None,
            last_code_draft: None,
            last_activity_action: None,
            consumed_save_ids: Vec::new(),
            consumed_readback_ids: Vec::new(),
            code_save_limit,
            editor_open: None,
            pending_editor: None,
        })
    }
    // Controlled finalization setup: no runtime activity or input proof.
    #[cfg(test)]
    pub(crate) fn test_seed_local_finish(&mut self) {
        assert!(self.mixed_prepared_local() && self.status == LedgerStatus::Running);
        self.completed = self.plan.actions().len();
        self.buckets = self.plan.bucket_count();
        self.pending_input = None;
        self.pending_editor = None;
        self.pending_code_save = None;
    }
    pub(crate) fn mixed_preparation_sha256(&self) -> Option<&str> {
        self.mixed_prepared_local().then(|| self.plan.preparation_sha256())
    }
    pub(crate) fn measurement_mixed_startup_plan(&self) -> Option<ValidatedMeasurementPlan> {
        (self.status == LedgerStatus::Waiting && self.mixed_prepared_local()).then(|| self.plan.clone())
    }
    pub(crate) fn prepared_work_finance_plan(&self) -> Option<&ValidatedMeasurementPlan> {
        (self.plan.profile_id()=="work-finance-active120" && self.plan.phase_source()==PhaseSource::PreparedLocal)
            .then_some(&self.plan)
    }
    pub(crate) fn mixed_prepared_local(&self) -> bool {
        self.plan.profile_id() == "mixed-edit-personal120"
            && matches!(self.plan.phase_source(), PhaseSource::PreparedLocal)
    }
    #[cfg(test)]
    pub(crate) fn latest_observation_fixture(&self) -> Option<Observation> {
        self.events.iter().rev().find_map(|event| event._observation.clone())
    }
    #[cfg(test)]
    pub(crate) fn latest_owned_receipt_bytes_fixture(&self) -> Option<Vec<u8>> { self.owned_receipts.last().cloned() }
    pub(crate) fn prepare_owner_record(&mut self, facts: OwnerRecord<'_>) -> std::result::Result<PreparedOwnerRecord, String> {
        let result = (|| {
            let sequence = self.sequence.checked_add(1).ok_or("observation sequence exhausted")?;
            if self.owned_receipts.len() >= self.plan.event_budget() || self.events.len() >= 511 { return Err("owner evidence budget exhausted".into()); }
            let mut fields = facts.bounded_fields()?;
            for (key, value) in [
                ("domain", serde_json::json!("musebench.measurement.owner-observation.v1")),
                ("kind", serde_json::json!(facts.kind())),
                ("sequence", serde_json::json!(sequence)),
                ("sessionId", serde_json::json!(self.binding.session_id)),
                ("target", serde_json::json!(self.binding.target)),
                ("planSha256", serde_json::json!(self.binding.plan_sha256)),
                ("ownerId", serde_json::json!(self.binding.owner.id)),
                ("ownerGeneration", serde_json::json!(self.binding.owner.generation)),
                ("phaseId", serde_json::json!(self.binding.owner.phase_id)),
            ] { fields.insert(key.into(), value); }
            // Sort the complete envelope even when serde_json preserve_order is enabled.
            fields.sort_keys();
            let mut sink = CappedOwnerBytes(Vec::new());
            serde_json::to_writer(&mut sink, &fields).map_err(|_| "owner evidence too large")?;
            let bytes = sink.0;
            let observation = Observation { binding: self.binding(), observation_id: format!("owner-observation-{sequence}"), sequence, unknown: false, receipt_sha256: digest(&bytes) };
            Ok(PreparedOwnerRecord { observation, bytes })
        })();
        if result.is_err() { let _ = self.fail("owner evidence preparation failed"); }
        result
    }
    pub(crate) fn commit_owner_record(&mut self, prepared: PreparedOwnerRecord) -> std::result::Result<(), String> {
        let observation = &prepared.observation;
        let recorded = self.events.last().and_then(|event| event._observation.as_ref());
        if recorded.is_none_or(|actual| actual.observation_id != observation.observation_id || actual.sequence != observation.sequence || actual.receipt_sha256 != observation.receipt_sha256) || digest(&prepared.bytes) != observation.receipt_sha256 { let _ = self.fail("owner evidence commit mismatch"); return Err("owner evidence commit mismatch".into()); }
        self.owned_receipts.push(prepared.bytes);
        Ok(())
    }
    pub(crate) fn input_observation_lineage(&self) -> Option<(String, u64)> {
        self.pending_input.as_ref()?.observed.as_ref().map(|receipt| (receipt.observation.observation_id.clone(), receipt.observation.sequence))
    }
    pub fn binding(&self) -> ReceiptBinding {
        self.binding.clone()
    }
    pub fn snapshot(&self) -> LedgerSnapshot {
        LedgerSnapshot {
            status: self.status.clone(),
            failure: self.failure.clone(),
            phase_origin_ms: self.origin,
            active_window_duration_ms: self.plan.duration_ms(),
            end_observation_elapsed_ms: self.end_observation_elapsed_ms,
            actions_completed: self.completed,
            buckets_completed: self.buckets,
            focus_retries: self.focus_retries,
            event_count: self.events.len(),
            event_budget: self.plan.event_budget(),
            runtime_acceptance: false,
            presentation_verified: false,
            continuous_activity_verified: false,
        }
    }
    fn reject<T>(&mut self, why: &'static str) -> Result<T> {
        if !matches!(self.status, LedgerStatus::Complete | LedgerStatus::Failed) {
            self.status = LedgerStatus::Failed;
            self.failure = Some(why.into());
            if self.events.len() < self.plan.event_budget() && self.events.len() < 512 {
                self.events.push(Event {
                    _kind: "failed",
                    _at_ms: self.last_clock,
                    _observation: None,
                });
            }
        }
        Err(MeasurementError(why))
    }
    fn need(&mut self, ok: bool, why: &'static str) -> Result<()> {
        if ok {
            Ok(())
        } else {
            self.reject(why)
        }
    }
    fn clock(&mut self, now: u64) -> Result<()> {
        if self.status == LedgerStatus::Failed {
            return Err(MeasurementError("terminal phase failure"));
        }
        if self.status == LedgerStatus::Complete {
            return Err(MeasurementError("terminal phase complete"));
        }
        self.need(
            now >= self.last_clock && now >= self.created_at,
            "monotonic clock regressed",
        )?;
        self.last_clock = now;
        if let Some(origin) = self.origin {
            let elapsed = now - origin;
            self.need(
                elapsed <= self.plan.duration_ms() + 5000,
                "phase end observation deadline exceeded",
            )?;
            if let Some(deadline) = self
                .plan
                .actions()
                .get(self.completed)
                .map(|a| a.deadline_ms)
            {
                self.need(elapsed <= deadline, "fixed action deadline missed")?;
            }
            if self.buckets < self.plan.bucket_count() {
                self.need(
                    elapsed < (self.buckets as u64 + 1) * 10000,
                    "activity bucket missed",
                )?;
            }
        } else {
            self.need(
                now - self.created_at <= 60000,
                "readiness deadline exceeded",
            )?;
        }
        Ok(())
    }
    fn common(&mut self, o: &Observation) -> Result<()> {
        self.need(
            o.binding == self.binding,
            "phase/owner/plan/session binding mismatch",
        )?;
        self.need(!o.unknown, "source outcome unknown")?;
        self.need(
            valid_text(&o.observation_id) && !self.seen.contains(&o.observation_id),
            "invalid or replayed observation identity",
        )?;
        self.need(
            self.sequence.checked_add(1) == Some(o.sequence),
            "observation sequence mismatch",
        )?;
        self.need(
            valid_hash(&o.receipt_sha256),
            "invalid observation receipt digest",
        )?;
        Ok(())
    }
    fn view(&mut self, v: &ViewIdentity) -> Result<()> {
        self.need(
            valid_text(&v.id) && v.epoch > 0,
            "invalid view identity/epoch",
        )?;
        self.need(
            v.epoch >= *self.epochs.get(&v.id).unwrap_or(&0),
            "view epoch regressed",
        )
    }
    fn layout(&mut self, v: &ViewIdentity, n: u64) -> Result<()> {
        self.need(
            n > 0 && n > *self.layouts.get(&v.id).unwrap_or(&0),
            "application layout epoch not fresh",
        )
    }
    fn source(&mut self, id: &str, baseline: u64, revision: u64, mutation: bool) -> Result<()> {
        self.need(
            valid_text(id)
                && baseline >= *self.revisions.get(id).unwrap_or(&0)
                && revision >= baseline
                && (!mutation || revision > baseline),
            "source identity/revision stale",
        )
    }
    fn record(&mut self, kind: &'static str, o: Option<Observation>) -> Result<()> {
        self.need(
            self.events.len() < self.plan.event_budget().saturating_sub(1)
                && self.events.len() < 511,
            "leaf event budget exhausted",
        )?;
        if let Some(o) = &o {
            self.sequence = o.sequence;
            self.seen.insert(o.observation_id.clone());
        }
        self.events.push(Event {
            _kind: kind,
            _at_ms: self.last_clock,
            _observation: o,
        });
        Ok(())
    }
    fn current(&mut self, now: u64) -> Result<MeasurementAction> {
        self.clock(now)?;
        let origin = match self.origin {
            Some(v) => v,
            None => return self.reject("phase not started"),
        };
        let a = match self.plan.actions().get(self.completed) {
            Some(a) => a.clone(),
            None => return self.reject("no current fixed action"),
        };
        self.need(now - origin >= a.at_ms, "fixed action not due")?;
        Ok(a)
    }
    pub fn admit_ready(&mut self, now: u64, r: ReadyReceipt) -> Result<()> {
        self.clock(now)?;
        self.common(&r.observation)?;
        self.need(
            !self.ready && self.origin.is_none(),
            "readiness already admitted",
        )?;
        self.view(&r.view)?;
        self.need(
            r.trusted && r.committed && r.visible && r.focused && r.editable,
            "focused committed editable startup input required",
        )?;
        self.record("ready", Some(r.observation))?;
        self.epochs.insert(r.view.id, r.view.epoch);
        self.ready = true;
        Ok(())
    }
    pub fn start_phase(&mut self, now: u64, r: StartReceipt) -> Result<PhaseStart> {
        self.clock(now)?;
        self.common(&r.observation)?;
        self.need(
            self.origin.is_none() && self.ready,
            "phase already started or readiness absent",
        )?;
        let active = match (self.plan.phase_source(), &r.admission) {
            (PhaseSource::PreparedLocal, PhaseAdmission::PreparedLocal) => None,
            (
                PhaseSource::GuardedCode { .. },
                PhaseAdmission::GuardedCodeActive {
                    active_sha256,
                    first_payloads,
                },
            ) if valid_hash(active_sha256) && *first_payloads == 4 => Some(active_sha256.as_str()),
            _ => return self.reject("closed profile source admission mismatch"),
        };
        // Fixed positional JSON array with an explicit domain/version; all fields
        // are taken from this accepted ledger transition, not a caller-supplied receipt digest.
        let guarded_receipt = match active {
            Some(hash) => Some(
                serde_json::to_vec(&(
                    "musebench.measurement.phase-start.v1",
                    &self.binding.session_id,
                    &self.binding.target,
                    &self.binding.plan_sha256,
                    self.plan.profile_id(),
                    &self.binding.owner.id,
                    &self.binding.owner.generation,
                    &self.binding.owner.phase_id,
                    r.observation.sequence,
                    now,
                    hash,
                ))
                .map_err(|_| MeasurementError("phase start receipt serialization"))?,
            ),
            None => None,
        };
        self.record("phase-start", Some(r.observation))?;
        self.guarded_start_digest = guarded_receipt.as_deref().map(digest);
        self.origin = Some(now);
        self.status = LedgerStatus::Running;
        Ok(PhaseStart {
            origin_ms: now,
            guarded_receipt,
        })
    }
    pub(crate) fn accepted_workspace_last_action(&self) -> Option<(&str, u64, &Observation)> {
        if self.plan.profile_id() != "work-finance-active120"
            || self.status != LedgerStatus::Running
            || self.completed != self.plan.actions().len()
        {
            return None;
        }
        let event = self.events.iter().rfind(|event| event._kind == "action-complete")?;
        Some((self.plan.actions().last()?.id.as_str(), event._at_ms, event._observation.as_ref()?))
    }
    pub fn due_action(&mut self, now: u64) -> Result<Option<MeasurementAction>> {
        self.clock(now)?;
        Ok(self.origin.and_then(|o| {
            self.plan
                .actions()
                .get(self.completed)
                .filter(|a| now - o >= a.at_ms)
                .cloned()
        }))
    }
    pub fn arm_input(&mut self, now: u64, r: InputRequest) -> Result<()> {
        let a = self.current(now)?;
        self.need(
            a.id == r.action_id
                && a.operation.input_text().is_some()
                && self.pending_input.is_none(),
            "input arm not for unique current input action",
        )?;
        if matches!(&a.operation, MeasurementOperation::EditorTitle(_)) {
            let matches = self.pending_editor.as_ref().is_some_and(|p| {
                p.action.id == a.id
                    && p.facts.snapshot.view == r.view
                    && p.facts.snapshot.source_id == r.source_id
                    && p.facts.snapshot.saved_revision == r.baseline_revision
            });
            self.need(matches, "editor input lacks owner arm")?;
        }
        self.view(&r.view)?;
        self.need(
            valid_text(&r.source_id)
                && r.baseline_revision >= *self.revisions.get(&r.source_id).unwrap_or(&0),
            "input source baseline stale",
        )?;
        self.need(
            r.input_serial > 0
                && r.input_serial > *self.input_serials.get(&r.view.id).unwrap_or(&0),
            "input serial reused",
        )?;
        self.need(
            r.layout_epoch > 0 && r.layout_epoch >= *self.layouts.get(&r.view.id).unwrap_or(&0),
            "input arm layout stale",
        )?;
        self.record("input-armed", None)?;
        self.input_serials.insert(r.view.id.clone(), r.input_serial);
        self.pending_input = Some(PendingInput {
            request: r,
            observed: None,
        });
        Ok(())
    }
    pub fn admit_input(&mut self, now: u64, r: InputReceipt) -> Result<()> {
        self.admit_input_common(now, r, false)
    }
    fn admit_input_common(&mut self, now: u64, r: InputReceipt, editor: bool) -> Result<()> {
        let a = self.current(now)?;
        self.need(
            editor == matches!(&a.operation, MeasurementOperation::EditorTitle(_)),
            "editor input requires causal admission",
        )?;
        self.common(&r.observation)?;
        let pending = match self.pending_input.clone() {
            Some(p) => p,
            None => return self.reject("input handler has no current arm"),
        };
        let q = pending.request;
        self.need(
            pending.observed.is_none()
                && r.action_id == a.id
                && r.action_id == q.action_id
                && r.view == q.view
                && r.source_id == q.source_id
                && r.input_serial == q.input_serial,
            "input handler action/view/source/serial mismatch",
        )?;
        self.view(&r.view)?;
        self.source(
            &r.source_id,
            q.baseline_revision,
            r.revision,
            a.operation.source_mutation() && !editor,
        )?;
        let expected = match a.operation.input_text() {
            Some(t) => digest(t.as_bytes()),
            None => return self.reject("noninput action handler"),
        };
        self.need(
            r.content_sha256 == expected
                && r.handler_observed
                && r.visible
                && r.focused
                && r.editable,
            "matching focused native input handler absent",
        )?;
        self.need(
            r.layout_epoch > q.layout_epoch,
            "input update layout not after arm",
        )?;
        self.layout(&r.view, r.layout_epoch)?;
        self.record("input-handler-update", Some(r.observation.clone()))?;
        self.epochs.insert(r.view.id.clone(), r.view.epoch);
        self.layouts.insert(r.view.id.clone(), r.layout_epoch);
        self.pending_input.as_mut().unwrap().observed = Some(r);
        Ok(())
    }
    pub fn admit_action(&mut self, now: u64, r: ActionReceipt) -> Result<()> {
        let a = self.current(now)?;
        self.need(
            !matches!(
                &a.operation,
                MeasurementOperation::CodeSave
                    | MeasurementOperation::EditorOpen
                    | MeasurementOperation::EditorTitle(_)
                    | MeasurementOperation::EditorUndo
                    | MeasurementOperation::EditorRedo
                    | MeasurementOperation::EditorSave
            ),
            "CodeSave requires armed applied receipt and causal readback",
        )?;
        self.common(&r.observation)?;
        self.need(
            r.action_id == a.id && r.operation == a.operation && r.owner == a.operation.owner(),
            "current fixed action/operation/owner mismatch",
        )?;
        self.view(&r.view)?;
        self.layout(&r.view, r.layout_epoch)?;
        self.source(
            &r.source_id,
            r.baseline_revision,
            r.revision,
            a.operation.source_mutation(),
        )?;
        if a.operation.input_text().is_some() {
            let p = match self.pending_input.clone() {
                Some(p) => p,
                None => return self.reject("input action missing fresh handler"),
            };
            let input = match p.observed {
                Some(o) => o,
                None => return self.reject("input action handler pending"),
            };
            self.need(
                r.view == p.request.view
                    && r.source_id == p.request.source_id
                    && r.baseline_revision == p.request.baseline_revision
                    && r.revision >= input.revision
                    && r.layout_epoch > input.layout_epoch,
                "input completion identity/revision/layout mismatch",
            )?;
        } else {
            self.need(self.pending_input.is_none(), "unrelated pending input")?;
        }
        self.record_action(&r)?;
        if let MeasurementOperation::CodeDraft(text) = &a.operation {
            self.last_code_draft = Some(CodeDraftStamp {
                cycle: a.cycle,
                source_id: r.source_id.clone(),
                view: r.view.clone(),
                revision: r.revision,
                text_sha256: digest(text.as_bytes()),
            });
        }
        self.epochs.insert(r.view.id.clone(), r.view.epoch);
        self.layouts.insert(r.view.id, r.layout_epoch);
        self.revisions.insert(r.source_id, r.revision);
        self.pending_input = None;
        self.completed += 1;
        Ok(())
    }
    pub(crate) fn admit_editor_open(
        &mut self,
        now: u64,
        r: ActionReceipt,
        proof: crate::continuation_measurement_editor_proof::EditorOpenProof,
    ) -> Result<()> {
        let a = self.current(now)?;
        self.common(&r.observation)?;
        let p = proof.into_facts();
        self.need(
            a.operation == MeasurementOperation::EditorOpen
                && r.action_id == a.id
                && r.operation == a.operation
                && r.owner == MeasurementOwner::Editor,
            "current editor open action mismatch",
        )?;
        self.need(
            p.phase == self.binding
                && p.action_id == a.id
                && p.view == r.view
                && p.source_id == r.source_id
                && valid_text(&p.item_id)
                && valid_text(&p.title)
                && valid_hash(&p.document_sha256)
                && valid_hash(&p.content_sha256),
            "editor open source binding mismatch",
        )?;
        self.view(&r.view)?;
        self.layout(&r.view, r.layout_epoch)?;
        self.need(
            self.pending_input.is_none()
                && self.pending_code_save.is_none()
                && p.observer_serial > 0
                && p.paint_serial == r.layout_epoch
                && p.snapshot_source == "source-saved-document"
                && !p.dirty
                && !p.outcome_unknown
                && p.pending_mutations == 0
                && p.pending_transfers == 0
                && p.pending_drafts == 0
                && p.pending_asset_streams == 0
                && p.flush_state == "idle"
                && p.saved_sequence == p.edit_sequence
                && r.baseline_revision == p.saved_revision
                && r.revision == p.saved_revision,
            "editor open requires clean saved owner observation",
        )?;
        self.source(&p.source_id, p.saved_revision, p.saved_revision, false)?;
        if let Some(old) = &self.editor_open {
            let same = old.item_id == p.item_id
                && old.view == p.view
                && old.source_id == p.source_id
                && p.observer_serial > old.serial
                && p.saved_revision >= old.saved_revision
                && p.edit_sequence == old.edit_sequence
                && p.title == old.last_title
                && p.content_sha256 == old.last_content
                && a.cycle > old.cycle;
            self.need(same, "editor open owner or observation replay")?;
        }
        self.record_action(&r)?;
        self.epochs.insert(r.view.id.clone(), r.view.epoch);
        self.layouts.insert(r.view.id.clone(), r.layout_epoch);
        self.revisions.insert(p.source_id.clone(), p.saved_revision);
        let previous_callback = self.editor_open.as_ref().map_or(0, |s| s.callback_serial);
        self.editor_open = Some(EditorOpenState {
            item_id: p.item_id,
            view: p.view,
            source_id: p.source_id,
            serial: p.observer_serial,
            saved_revision: p.saved_revision,
            edit_sequence: p.edit_sequence,
            cycle_revision: p.saved_revision,
            last_title: p.title.clone(),
            last_content: p.content_sha256.clone(),
            callback_serial: previous_callback,
            target_title: None,
            target_content: None,
            title: p.title,
            content_sha256: p.content_sha256,
            cycle: a.cycle,
        });
        self.completed += 1;
        Ok(())
    }
    fn record_action(&mut self, receipt: &ActionReceipt) -> Result<()> {
        self.record("action-complete", Some(receipt.observation.clone()))?;
        self.last_activity_action = match receipt.owner {
            MeasurementOwner::Code | MeasurementOwner::Editor | MeasurementOwner::Personal => {
                Some((self.last_clock, receipt.clone()))
            }
            _ => None,
        };
        Ok(())
    }
    // The caller must join an action accepted in this bucket to a fresh
    // visible paint from the same owner. Work/Finance has its own evidence.
    pub(crate) fn measurement_activity_candidate(&self, now: u64) -> Option<(usize, u64, MeasurementOwner, String, ViewIdentity, String, Observation)> {
        let origin = self.origin?;
        let (accepted_at, action) = self.last_activity_action.as_ref()?;
        if self.status != LedgerStatus::Running
            || self.buckets >= self.plan.bucket_count()
            || action.owner != self.plan.activity_owner(self.buckets)
            || now < self.last_clock
            || now.checked_sub(origin)? / 10_000 != self.buckets as u64
            || accepted_at.checked_sub(origin)? / 10_000 != self.buckets as u64
            || self.completed as u64 <= self.progress
        {
            return None;
        }
        Some((
            self.buckets,
            self.completed as u64,
            action.owner,
            action.action_id.clone(),
            action.view.clone(),
            action.source_id.clone(),
            action.observation.clone(),
        ))
    }
    // An unchanged paint is pending, not a failed admission.
    pub(crate) fn measurement_activity_paint_is_fresh(&self, view: &ViewIdentity, paint: u64) -> bool {
        self.epochs.get(&view.id).is_none_or(|epoch| *epoch == view.epoch)
            && paint > self.layouts.get(&view.id).copied().unwrap_or(0)
    }
    pub fn admit_activity(&mut self, now: u64, r: ActivityReceipt) -> Result<()> {
        self.clock(now)?;
        self.common(&r.observation)?;
        let origin = match self.origin {
            Some(o) => o,
            None => return self.reject("phase not started"),
        };
        let at = now - origin;
        self.need(
            self.buckets < self.plan.bucket_count()
                && r.bucket_index == self.buckets
                && at >= self.buckets as u64 * 10000
                && at < (self.buckets as u64 + 1) * 10000,
            "wrong or repeated activity bucket",
        )?;
        self.need(
            r.progress > self.progress && r.owner == self.plan.activity_owner(self.buckets),
            "activity progress/owner mismatch",
        )?;
        self.view(&r.view)?;
        self.layout(&r.view, r.layout_epoch)?;
        self.record("activity", Some(r.observation))?;
        self.epochs.insert(r.view.id.clone(), r.view.epoch);
        self.layouts.insert(r.view.id, r.layout_epoch);
        self.progress = r.progress;
        self.buckets += 1;
        Ok(())
    }
    pub fn admit_focus_retry(&mut self, now: u64, r: FocusReceipt) -> Result<()> {
        self.clock(now)?;
        self.common(&r.observation)?;
        self.view(&r.view)?;
        let expected = if self.origin.is_none() {
            Some("startup")
        } else {
            self.plan
                .actions()
                .get(self.completed)
                .map(|a| a.id.as_str())
        };
        let matches = expected == Some(r.action_id.as_str());
        self.need(matches, "focus not for current fixed action")?;
        self.need(self.focus_retries < 40, "focus retry budget exhausted")?;
        self.record("focus-retry", Some(r.observation))?;
        self.epochs.insert(r.view.id, r.view.epoch);
        self.focus_retries += 1;
        Ok(())
    }
    // Only the actual first guarded completion can return these owned bytes.
    // The ordinary idempotent request_finish path cannot mint them afterwards.
    pub fn finish_guarded_once(&mut self, now: u64) -> Result<Option<Vec<u8>>> {
        if !matches!(self.plan.phase_source(), PhaseSource::GuardedCode { .. }) {
            return Err(MeasurementError("guarded end requires guarded plan"));
        }
        if self.status == LedgerStatus::Complete {
            return Err(MeasurementError("phase already complete"));
        }
        self.clock(now)?;
        let origin = match self.origin {
            Some(value) => value,
            None => return self.reject("phase not started"),
        };
        let elapsed = now - origin;
        if elapsed < self.plan.duration_ms() {
            return Ok(None);
        }
        self.need(
            self.completed == self.plan.actions().len()
                && self.buckets == self.plan.bucket_count()
                && self.pending_input.is_none()
                && self.pending_code_save.is_none()
                && self.pending_editor.is_none(),
            "phase actions/activity/input incomplete",
        )?;
        let start = self
            .guarded_start_digest
            .as_ref()
            .ok_or(MeasurementError("guarded start receipt missing"))?;
        // Construct before recording: no receipt or Complete status can escape if
        // serialization or the bounded ledger record fails.
        let receipt = serde_json::to_vec(&(
            "musebench.measurement.phase-end.v1",
            &self.binding.session_id,
            &self.binding.target,
            &self.binding.plan_sha256,
            self.plan.profile_id(),
            &self.binding.owner.id,
            &self.binding.owner.generation,
            &self.binding.owner.phase_id,
            origin,
            self.plan.duration_ms(),
            elapsed,
            self.completed,
            self.buckets,
            start,
        ))
        .map_err(|_| MeasurementError("phase end receipt serialization"))?;
        self.record("phase-complete", None)?;
        self.end_observation_elapsed_ms = Some(elapsed);
        self.status = LedgerStatus::Complete;
        Ok(Some(receipt))
    }
    pub fn request_finish(&mut self, now: u64) -> Result<FinishState> {
        if self.status == LedgerStatus::Complete {
            return Ok(FinishState::Complete {
                active_window_duration_ms: self.plan.duration_ms(),
                end_observation_elapsed_ms: self.end_observation_elapsed_ms.unwrap(),
            });
        }
        self.clock(now)?;
        let origin = match self.origin {
            Some(o) => o,
            None => return self.reject("phase not started"),
        };
        let elapsed = now - origin;
        if elapsed < self.plan.duration_ms() {
            return Ok(FinishState::Pending);
        }
        self.need(
            self.completed == self.plan.actions().len()
                && self.buckets == self.plan.bucket_count()
                && self.pending_input.is_none()
                && self.pending_code_save.is_none()
                && self.pending_editor.is_none(),
            "phase actions/activity/input incomplete",
        )?;
        self.record("phase-complete", None)?;
        self.end_observation_elapsed_ms = Some(elapsed);
        self.status = LedgerStatus::Complete;
        Ok(FinishState::Complete {
            active_window_duration_ms: self.plan.duration_ms(),
            end_observation_elapsed_ms: elapsed,
        })
    }
    pub fn fail(&mut self, reason: &str) -> Result<()> {
        if self.status == LedgerStatus::Failed {
            return Err(MeasurementError("terminal phase failure"));
        }
        if self.status == LedgerStatus::Complete {
            return Err(MeasurementError("terminal phase complete"));
        }
        let text = if valid_text(reason) {
            reason.to_owned()
        } else {
            "unknown phase failure".into()
        };
        self.status = LedgerStatus::Failed;
        self.failure = Some(text);
        if self.events.len() < self.plan.event_budget() && self.events.len() < 512 {
            self.events.push(Event {
                _kind: "failed",
                _at_ms: self.last_clock,
                _observation: None,
            });
        }
        Err(MeasurementError("phase failed"))
    }
}

impl MeasurementLedger {
    pub fn arm_code_save(&mut self, now_ms: u64, q: CodeSaveRequest) -> Result<()> {
        let a = self.current(now_ms)?;
        self.need(
            a.operation == MeasurementOperation::CodeSave && q.action_id == a.id,
            "save arm is not current canonical CodeSave",
        )?;
        self.need(
            self.pending_code_save.is_none() && self.pending_input.is_none(),
            "save/input already pending",
        )?;
        self.need(
            code_subject(&q.subject)
                && code_identifier(&q.operation_id)
                && valid_hash(&q.text_sha256)
                && valid_hash(&q.payload_sha256)
                && save_request_bytes(&q) <= 4096,
            "invalid bounded save request facts",
        )?;
        self.need(
            self.consumed_save_ids.len() < self.code_save_limit
                && self.consumed_readback_ids.len() < self.code_save_limit
                && !self.consumed_save_ids.contains(&q.operation_id)
                && !self.consumed_readback_ids.contains(&q.operation_id),
            "save ticket reused or planned count exhausted",
        )?;
        self.view(&q.view)?;
        self.source(
            &q.source_id,
            q.baseline_revision,
            q.baseline_revision,
            false,
        )?;
        self.need(
            q.layout_epoch > 0 && q.layout_epoch >= *self.layouts.get(&q.view.id).unwrap_or(&0),
            "save arm layout stale",
        )?;
        let draft = match self.last_code_draft.clone() {
            Some(d) => d,
            None => return self.reject("save lacks preceding admitted CodeDraft"),
        };
        self.need(
            draft.cycle == a.cycle
                && draft.source_id == q.source_id
                && draft.view == q.view
                && q.baseline_revision >= draft.revision
                && draft.text_sha256 == q.text_sha256,
            "save arm does not bind preceding draft source/view/text/revision",
        )?;
        self.record("code-save-armed", None)?;
        self.pending_code_save = Some(q);
        Ok(())
    }
    pub fn admit_code_save(
        &mut self,
        now_ms: u64,
        r: ActionReceipt,
        c: CodeSaveCompletion,
    ) -> Result<()> {
        let a = self.current(now_ms)?;
        self.common(&r.observation)?;
        self.need(
            a.operation == MeasurementOperation::CodeSave
                && r.action_id == a.id
                && r.operation == a.operation
                && r.owner == MeasurementOwner::Code,
            "save completion is not current canonical Code action",
        )?;
        let q = match self.pending_code_save.clone() {
            Some(q) => q,
            None => return self.reject("save completion has no arm"),
        };
        self.need(
            code_subject(&c.subject)
                && code_subject(&c.readback_subject)
                && code_identifier(&c.operation_id)
                && code_identifier(&c.readback_operation_id)
                && save_completion_bytes(&c) <= 4096,
            "invalid bounded save completion facts",
        )?;
        self.need(
            c.operation_id == q.operation_id
                && c.subject == q.subject
                && c.method == "code.draft.save"
                && c.outcome == CodeSaveOutcome::Applied,
            "save ticket/subject/method not applied",
        )?;
        self.need(
            valid_hash(&c.applied_payload_sha256)
                && valid_hash(&c.applied_receipt_sha256)
                && c.applied_payload_sha256 == q.payload_sha256,
            "applied save payload/digest mismatch",
        )?;
        self.need(
            c.readback_operation_id != q.operation_id
                && !self.consumed_save_ids.contains(&c.readback_operation_id)
                && !self
                    .consumed_readback_ids
                    .contains(&c.readback_operation_id)
                && c.readback_subject == q.subject
                && c.readback_method == "code.prompts.read",
            "readback ticket/subject/method stale or foreign",
        )?;
        self.need(
            valid_hash(&c.readback_parent_receipt_sha256)
                && valid_hash(&c.readback_payload_sha256)
                && valid_hash(&c.readback_receipt_sha256)
                && c.readback_parent_receipt_sha256 == c.applied_receipt_sha256
                && c.readback_payload_sha256 == q.payload_sha256,
            "readback not caused by exact applied payload",
        )?;
        self.need(
            r.view == q.view
                && r.source_id == q.source_id
                && r.baseline_revision == q.baseline_revision
                && r.revision == c.readback_revision
                && r.revision >= q.baseline_revision
                && r.layout_epoch > q.layout_epoch
                && self.pending_input.is_none(),
            "save readback action/view/source/revision/layout mismatch",
        )?;
        self.view(&r.view)?;
        self.layout(&r.view, r.layout_epoch)?;
        self.source(&r.source_id, r.baseline_revision, r.revision, false)?;
        self.need(
            self.consumed_save_ids.len() < self.code_save_limit
                && self.consumed_readback_ids.len() < self.code_save_limit,
            "planned save identity count exhausted",
        )?;
        self.record_action(&r)?;
        self.consumed_save_ids.push(q.operation_id);
        self.consumed_readback_ids.push(c.readback_operation_id);
        self.epochs.insert(r.view.id.clone(), r.view.epoch);
        self.layouts.insert(r.view.id, r.layout_epoch);
        self.revisions.insert(r.source_id, r.revision);
        self.pending_code_save = None;
        self.completed += 1;
        Ok(())
    }
}

impl MeasurementLedger {
    fn editor_facts_valid(
        &mut self,
        f: &crate::continuation_measurement_editor_proof::EditorMutationFacts,
        a: &MeasurementAction,
    ) -> Result<()> {
        let p = &f.snapshot;
        let identity = self.editor_open.as_ref().is_some_and(|s| {
            p.phase == self.binding
                && p.item_id == s.item_id
                && p.view == s.view
                && p.source_id == s.source_id
                && p.action_id == a.id
                && p.observer_serial > s.serial
                && p.saved_revision >= s.saved_revision
        });
        self.need(
            identity
                && valid_hash(&p.document_sha256)
                && valid_hash(&p.content_sha256)
                && valid_text(&p.title)
                && !p.outcome_unknown
                && p.pending_mutations == 0
                && p.pending_transfers == 0
                && p.pending_drafts == 0
                && p.pending_asset_streams == 0
                && p.flush_state == "idle",
            "editor observation owner or lifecycle mismatch",
        )?;
        self.need(
            (p.snapshot_source == "source-saved-document"
                && !p.dirty
                && p.saved_sequence == p.edit_sequence)
                || (p.snapshot_source == "host-retained-draft"
                    && p.dirty
                    && f.retained_sequence == Some(p.edit_sequence)),
            "editor source snapshot mismatch",
        )
    }
    pub(crate) fn arm_editor(
        &mut self,
        now: u64,
        action_id: &str,
        baseline: crate::continuation_measurement_editor_proof::EditorMutationProof,
    ) -> Result<()> {
        use crate::continuation_measurement_editor_proof::EditorMutationJoin;
        let a = self.current(now)?;
        self.need(
            a.id == action_id
                && matches!(
                    &a.operation,
                    MeasurementOperation::EditorTitle(_)
                        | MeasurementOperation::EditorUndo
                        | MeasurementOperation::EditorRedo
                        | MeasurementOperation::EditorSave
                )
                && self.pending_editor.is_none()
                && self.pending_input.is_none()
                && self.pending_code_save.is_none(),
            "editor arm is not current",
        )?;
        let f = baseline.facts;
        self.editor_facts_valid(&f, &a)?;
        let same = self.editor_open.as_ref().is_some_and(|s| {
            f.snapshot.edit_sequence == s.edit_sequence
                && f.snapshot.title == s.last_title
                && f.snapshot.content_sha256 == s.last_content
        });
        self.need(
            matches!(&f.join, EditorMutationJoin::Baseline) && same,
            "editor baseline differs from admitted state",
        )?;
        self.revisions
            .insert(f.snapshot.source_id.clone(), f.snapshot.saved_revision);
        self.editor_open.as_mut().unwrap().serial = f.snapshot.observer_serial;
        self.pending_editor = Some(PendingEditor {
            action: a,
            facts: f,
        });
        Ok(())
    }
    pub(crate) fn admit_editor_input(
        &mut self,
        now: u64,
        receipt: InputReceipt,
    ) -> Result<crate::continuation_measurement_editor_proof::EditorInputPermit> {
        let permit = crate::continuation_measurement_editor_proof::EditorInputPermit {
            action_id: receipt.action_id.clone(),
            input_serial: receipt.input_serial,
            observation_id: receipt.observation.observation_id.clone(),
            observation_sequence: receipt.observation.sequence,
            layout_epoch: receipt.layout_epoch,
        };
        self.admit_input_common(now, receipt, true)?;
        Ok(permit)
    }
    pub(crate) fn admit_editor(
        &mut self,
        now: u64,
        r: ActionReceipt,
        completion: crate::continuation_measurement_editor_proof::EditorCompletionProof,
    ) -> Result<()> {
        use crate::continuation_measurement_editor_proof::EditorMutationJoin;
        let a = self.current(now)?;
        self.common(&r.observation)?;
        let pending = match self.pending_editor.take() {
            Some(p) => p,
            None => return self.reject("editor completion lacks arm"),
        };
        self.need(
            pending.action.id == a.id
                && r.action_id == a.id
                && r.operation == a.operation
                && r.owner == MeasurementOwner::Editor,
            "editor action mismatch",
        )?;
        let f = completion.observation.facts;
        self.editor_facts_valid(&f, &a)?;
        let b = &pending.facts.snapshot;
        let p = &f.snapshot;
        self.source(&p.source_id, b.saved_revision, p.saved_revision, false)?;
        if matches!(&a.operation, MeasurementOperation::EditorTitle(_)) {
            let baseline = pending.facts.non_title_sha256.as_deref();
            let observed = f.non_title_sha256.as_deref();
            self.need(
                baseline.is_some_and(valid_hash) && baseline == observed,
                "editor title changed non-title content",
            )?;
        }
        self.need(
            r.view == p.view
                && r.source_id == p.source_id
                && r.baseline_revision == b.saved_revision
                && r.revision == p.saved_revision
                && r.layout_epoch == p.paint_serial,
            "editor receipt differs from source",
        )?;
        self.view(&r.view)?;
        self.layout(&r.view, r.layout_epoch)?;
        let state = self.editor_open.as_ref().unwrap();
        let (expected_title, expected_content, expected_sequence) = match &a.operation {
            MeasurementOperation::EditorTitle(title) => {
                (title.clone(), None, b.edit_sequence.checked_add(1))
            }
            MeasurementOperation::EditorUndo => (
                state.title.clone(),
                Some(state.content_sha256.clone()),
                b.edit_sequence.checked_add(1),
            ),
            MeasurementOperation::EditorRedo => (
                state.target_title.clone().unwrap_or_default(),
                state.target_content.clone(),
                b.edit_sequence.checked_add(1),
            ),
            MeasurementOperation::EditorSave => (
                state.target_title.clone().unwrap_or_default(),
                state.target_content.clone(),
                Some(b.edit_sequence),
            ),
            _ => return self.reject("not editor mutation"),
        };
        self.need(
            expected_sequence == Some(p.edit_sequence)
                && p.title == expected_title
                && expected_content
                    .as_ref()
                    .is_none_or(|h| h == &p.content_sha256),
            "editor content or edit sequence mismatch",
        )?;
        match (&a.operation, &f.join, completion.input, completion.command) {
            (
                MeasurementOperation::EditorTitle(_),
                EditorMutationJoin::Input {
                    input_serial,
                    observation_id,
                    observation_sequence,
                },
                Some(permit),
                None,
            ) => {
                let input = self
                    .pending_input
                    .as_ref()
                    .and_then(|x| x.observed.as_ref());
                let matched = input.is_some_and(|x| {
                    permit.action_id == a.id
                        && permit.input_serial == *input_serial
                        && permit.observation_id == *observation_id
                        && permit.observation_sequence == *observation_sequence
                        && x.input_serial == *input_serial
                        && x.observation.observation_id == *observation_id
                        && x.observation.sequence == *observation_sequence
                        && r.layout_epoch > x.layout_epoch
                        && r.revision >= x.revision
                });
                self.need(matched, "editor input/observer join mismatch")?;
            }
            (
                MeasurementOperation::EditorUndo
                | MeasurementOperation::EditorRedo
                | MeasurementOperation::EditorSave,
                EditorMutationJoin::Command {
                    operation,
                    callback_sequence,
                },
                None,
                Some(command),
            ) => {
                let last = self.editor_open.as_ref().unwrap().callback_serial;
                self.need(
                    command.action_id == a.id
                        && command.callback_sequence == *callback_sequence
                        && *operation == a.operation
                        && *callback_sequence > last
                        && self.pending_input.is_none(),
                    "editor command/observer join mismatch",
                )?;
            }
            _ => return self.reject("editor causal join missing"),
        }
        if a.operation == MeasurementOperation::EditorSave {
            self.need(
                p.snapshot_source == "source-saved-document"
                    && p.saved_revision > self.editor_open.as_ref().unwrap().cycle_revision,
                "editor save lacks clean persisted revision",
            )?;
        }
        self.record_action(&r)?;
        let state = self.editor_open.as_mut().unwrap();
        state.serial = p.observer_serial;
        state.saved_revision = p.saved_revision;
        state.edit_sequence = p.edit_sequence;
        state.last_title = p.title.clone();
        state.last_content = p.content_sha256.clone();
        if matches!(&a.operation, MeasurementOperation::EditorTitle(_)) {
            state.target_title = Some(p.title.clone());
            state.target_content = Some(p.content_sha256.clone());
        }
        if let EditorMutationJoin::Command {
            callback_sequence, ..
        } = f.join
        {
            state.callback_serial = callback_sequence;
        }
        self.epochs.insert(r.view.id.clone(), r.view.epoch);
        self.layouts.insert(r.view.id, r.layout_epoch);
        self.revisions.insert(p.source_id.clone(), p.saved_revision);
        self.pending_input = None;
        self.completed += 1;
        Ok(())
    }
}
// Controlled ledger setup for isolated admission tests only. This does not
// produce an owner proof or run any source/observer operation.
#[cfg(test)]
impl MeasurementLedger {
    pub(crate) fn test_seed_prior_editor_actions(
        &mut self,
        completed: usize,
        saved_revision: u64,
        edit_sequence: u64,
    ) {
        assert!(self.origin.is_some() && (2..=5).contains(&completed));
        self.completed = completed;
        let source_id = self.editor_open.as_ref().unwrap().source_id.clone();
        self.revisions.insert(source_id, saved_revision);
        let state = self.editor_open.as_mut().unwrap();
        state.saved_revision = saved_revision;
        state.edit_sequence = edit_sequence;
        state.target_title = Some("Measurement design 0".into());
        state.target_content = Some("c".repeat(64));
        state.last_title = if completed == 3 {
            "Original"
        } else {
            "Measurement design 0"
        }
        .into();
        state.last_content = if completed == 3 { "b" } else { "c" }.repeat(64);
    }
}

#[cfg(test)]
mod prepared_work_owner_record_tests {
    use super::*;
    use crate::continuation_measurement_work::{WorkInputEvidence,WorkInputFacts,WorkActionEvidence};
    fn input() -> WorkInputFacts {
        WorkInputFacts {event:WorkInputEvidence {action_id:"work-finance-active120-1".into(),
            view:ViewIdentity{id:"retained-work".into(),epoch:1},source_id:"source".into(),revision:3,
            query_scope:1,input_serial:1,text:"Synthetic library 00".into(),handler_observed:true,
            focused:true,visible:true,editable:true},handler_layout_epoch:3,layout_epoch:4}
    }
    #[test]
    fn work_input_owner_record_requires_later_paint_and_retains_only_text_hash() {
        let mut facts=input();
        let fields=OwnerRecord::WorkInput(&facts).bounded_fields().unwrap();
        assert_eq!(fields["contentSha256"],digest(facts.event.text.as_bytes()));
        assert!(!fields.contains_key("text"));
        facts.layout_epoch=3;
        assert!(OwnerRecord::WorkInput(&facts).bounded_fields().is_err());
        facts.layout_epoch=4;
        facts.event.focused=false;
        assert!(OwnerRecord::WorkInput(&facts).bounded_fields().is_err());
    }
    #[test]
    fn work_action_owner_record_rejects_invalid_optional_source_facts() {
        let mut facts=WorkActionEvidence {action_id:"work-finance-active120-2".into(),view:ViewIdentity{id:"retained-work".into(),epoch:1},
            source_id:"source".into(),baseline_revision:3,revision:3,query_scope:1,target_id:Some("item".into()),
            selected_item_id:None,layout_epoch:5,input_serial:None,content_sha256:None};
        assert!(OwnerRecord::WorkAction(&facts).bounded_fields().is_ok());
        facts.content_sha256=Some("not-a-hash".into());
        assert!(OwnerRecord::WorkAction(&facts).bounded_fields().is_err());
        facts.content_sha256=None;
        facts.target_id=Some("".into());
        assert!(OwnerRecord::WorkAction(&facts).bounded_fields().is_err());
    }
}
