#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    #[default]
    Code,
    BrowserProbe,
}

/// Portable view state. No window, entity, filesystem or provider handles.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AppModel {
    pub project_id: Option<String>,
    pub task_id: Option<String>,
    pub active_route: Route,
    pub host_generation: Option<String>,
}

use crate::protocol::{
    DraftReceipt, DraftSave, DraftSummary, HistoryPage, Invalidation, MessagePreview, Revision,
    TextChunk,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Range,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

const MAX_LOADED_MESSAGES: usize = 2000;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_CHAT_BODY_BYTES: usize = 8 * 1024 * 1024;
const MAX_CACHED_CHATS: usize = 8;
const MAX_UNDO_ENTRIES: usize = 64;
static COMPOSER_INSTANCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelError {
    Stale,
    NoActiveChat,
    InvalidSelection,
    Capacity,
    DraftTooLong,
    SaveInFlight,
    UnknownMutation,
    NoChanges,
    Conflict,
    Rejected,
}

/// Length-scoped identities remain unique even when task/message IDs contain separators.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MessageKey {
    pub task_id: String,
    pub message_id: String,
}
impl MessageKey {
    pub fn element_id(&self) -> String {
        format!(
            "pilot.chat.message.{}:{}{}:{}",
            self.task_id.len(),
            self.task_id,
            self.message_id.len(),
            self.message_id
        )
    }
}

#[derive(Debug, Clone)]
pub struct BodyText {
    pub text: String,
    pub revision: String,
    pub next_cursor: Option<String>,
    pub capture_truncated: bool,
    pub coverage: String,
}
#[derive(Debug, Clone)]
pub struct MessageModel {
    pub key: MessageKey,
    pub preview: MessagePreview,
    pub body: Option<BodyText>,
}
impl MessageModel {
    pub fn text(&self) -> &str {
        self.body
            .as_ref()
            .map_or(&self.preview.text_preview, |b| &b.text)
    }
}
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum ScrollAnchor {
    #[default]
    Bottom,
    Message {
        key: MessageKey,
        offset_milli_px: i64,
    },
}
#[derive(Debug, Default, Clone)]
pub struct ChatState {
    pub messages: Vec<Arc<MessageModel>>,
    pub next_cursor: Option<String>,
    pub total: u64,
    pub coverage: String,
    pub scroll: ScrollAnchor,
    invalidation_epoch: u64,
    trim_epoch: u64,
    page_serial: u64,
    selection: Option<(MessageKey, Range<usize>)>,
    expanded: BTreeSet<MessageKey>,
    frontiers: Vec<HistoryFrontier>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct HistoryFrontier {
    cursor: String,
    before: MessageKey,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKind {
    Latest,
    Prepend,
}
#[derive(Debug, Clone)]
pub struct PageTicket {
    generation: String,
    task_id: String,
    activation: u64,
    invalidation_epoch: u64,
    trim_epoch: u64,
    kind: PageKind,
    serial: u64,
    frontier: Option<HistoryFrontier>,
}
impl PageTicket {
    pub fn cursor(&self) -> Option<&str> {
        self.frontier.as_ref().map(|f| f.cursor.as_str())
    }
}
#[derive(Debug, Clone)]
pub struct BodyTicket {
    page: PageTicket,
    pub key: MessageKey,
    pub body_ref: String,
    pub cursor: Option<String>,
}

/// Local search covers loaded history; HistoryFindState searches durable history.
/// Tickets fence host generation, task invalidation
/// and local activation; a response cannot mutate a different or reactivated chat.
#[derive(Debug, Clone)]
pub struct ChatCache {
    generation: String,
    revision: Revision,
    activation: u64,
    active_task: Option<String>,
    chats: BTreeMap<String, ChatState>,
    recent: VecDeque<String>,
}

// Complete Code drafts are separate from the P1 text-only composer contract.
// They still use the one source controller and its exact revision strings.
use crate::code_protocol::*;
use crate::code_state::{same_target, CodeTicket};

#[derive(Debug, Clone)]
pub struct HistoryFindTicket {
    generation: String,
    target: Target,
    epoch: u64,
    serial: u64,
    pub params: CodeHistoryFindParams,
}
pub struct HistoryFindState {
    generation: String,
    target: Option<Target>,
    epoch: u64,
    serial: u64,
    query: String,
    pub result: Option<CodeHistoryFind>,
}
impl HistoryFindState {
    pub fn new(generation: String) -> Self {
        Self {
            generation,
            target: None,
            epoch: 0,
            serial: 0,
            query: String::new(),
            result: None,
        }
    }
    pub fn select(&mut self, target: Option<Target>, epoch: u64) {
        if self.epoch != epoch || !same_target(&self.target, &target) {
            self.target = target;
            self.epoch = epoch;
            self.serial += 1;
            self.result = None;
        }
    }
    pub fn set_query(&mut self, query: &str) {
        if self.query != query {
            self.query = query.into();
            self.serial += 1;
            self.result = None;
        }
    }
    pub fn begin(
        &mut self,
        direction: CodeHistoryFindParamsDirection,
    ) -> Result<HistoryFindTicket, ModelError> {
        let target = self.target.clone().ok_or(ModelError::NoActiveChat)?;
        let task_id = target.task_id.clone().ok_or(ModelError::NoActiveChat)?;
        if self.query.is_empty() || self.query.encode_utf16().count() > 200 {
            return Err(ModelError::InvalidSelection);
        }
        self.serial += 1;
        Ok(HistoryFindTicket {
            generation: self.generation.clone(),
            target: target.clone(),
            epoch: self.epoch,
            serial: self.serial,
            params: CodeHistoryFindParams {
                project_id: target.project_id,
                task_id,
                query: self.query.clone(),
                direction,
                cursor: self.result.as_ref().and_then(|r| r.hit.as_ref()).map(|h| {
                    CodeHistoryFindParamsCursor {
                        message_id: h.message_id.clone(),
                        offset: h.offset,
                    }
                }),
            },
        })
    }
    pub fn apply(
        &mut self,
        ticket: &HistoryFindTicket,
        result: CodeHistoryFind,
    ) -> Result<(), ModelError> {
        if ticket.generation != self.generation
            || ticket.epoch != self.epoch
            || ticket.serial != self.serial
            || ticket.params.query != self.query
            || !same_target(&Some(ticket.target.clone()), &self.target)
        {
            return Err(ModelError::Stale);
        }
        self.result = Some(result);
        Ok(())
    }
}

fn payload_identity(draft: &CodeDraftSaveParams) -> serde_json::Value {
    serde_json::json!({"text":draft.text,"mode":draft.mode,"files":draft.files,"images":draft.images,"annotations":draft.annotations})
}
pub fn full_draft_from_shelf(
    owner: Target,
    shelf: &CodeShelf,
) -> Result<CodeDraftSaveParams, ModelError> {
    let mut value = match &shelf.draft {
        Some(draft) => serde_json::to_value(draft).map_err(|_| ModelError::Rejected)?,
        None => {
            serde_json::json!({"text":"","mode":"chat","files":[],"images":[],"annotations":[]})
        }
    };
    // Only the typed CodeDraft output tree is normalized. Its unused optional
    // mark/style/image fields serialize as null, while strict request variants
    // omit them. Non-null fields and unresolved content remain for strict decode.
    fn omit_output_optional_nulls(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(fields) => {
                fields.retain(|_, value| !value.is_null());
                fields.values_mut().for_each(omit_output_optional_nulls);
            }
            serde_json::Value::Array(rows) => rows.iter_mut().for_each(omit_output_optional_nulls),
            _ => {}
        }
    }
    omit_output_optional_nulls(&mut value);
    // Insert the owner only afterwards: project-only taskId:null is required.
    let object = value.as_object_mut().ok_or(ModelError::Rejected)?;
    object.remove("updatedAt");
    if object
        .get("annotations")
        .is_none_or(serde_json::Value::is_null)
    {
        object.insert("annotations".into(), serde_json::json!([]));
    }
    object.insert(
        "owner".into(),
        serde_json::to_value(owner).map_err(|_| ModelError::Rejected)?,
    );
    object.insert(
        "expectedDraftRevision".into(),
        serde_json::json!(shelf.draft_revision),
    );
    serde_json::from_value(value).map_err(|_| ModelError::Rejected)
}
impl CodeShelf {
    pub fn entries_inline(&self) -> &[CodePromptEntry] {
        match &self.entries {
            CodeData::Inline(entries) => entries,
            CodeData::Reference(_) => &[],
        }
    }
}
#[derive(Clone)]
struct ShelfPending {
    id: String,
    method: CodeMethod,
    draft: CodeDraftSaveParams,
    edit: u64,
}
/// A single actual applied save joined to its causally admitted authoritative read.
#[derive(Clone)]
pub struct VerifiedDraftCommit {
    pub generation: String,
    pub operation_id: String,
    pub owner: Target,
    pub revision: Revision,
    pub payload: serde_json::Value,
}
pub struct PromptShelfState {
    pub generation: String,
    pub draft: CodeDraftSaveParams,
    pub shelf: Option<CodeShelf>,
    pub state: DraftSaveState,
    durable: serde_json::Value,
    edit: u64,
    pending: Option<ShelfPending>,
    awaiting_revision: bool,
    applied_save: Option<ShelfPending>,
    verified_commit: Option<VerifiedDraftCommit>,
    composing: bool,
    undo: VecDeque<CodeDraftSaveParams>,
    redo: VecDeque<CodeDraftSaveParams>,
    conflict_read: bool,
}
impl PromptShelfState {
    pub fn new(generation: String, draft: CodeDraftSaveParams) -> Self {
        Self {
            generation,
            durable: payload_identity(&draft),
            draft,
            shelf: None,
            state: DraftSaveState::Saved,
            edit: 0,
            pending: None,
            awaiting_revision: false,
            applied_save: None,
            verified_commit: None,
            composing: false,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            conflict_read: false,
        }
    }
    pub fn take_verified_draft_commit(&mut self) -> Option<VerifiedDraftCommit> {
        self.verified_commit.take()
    }
    pub fn is_dirty(&self) -> bool {
        payload_identity(&self.draft) != self.durable
    }
    pub fn is_pending(&self) -> bool {
        self.pending.is_some() || self.awaiting_revision
    }
    pub fn is_unknown(&self) -> bool {
        self.state == DraftSaveState::Unknown
    }
    pub fn set_composing(&mut self, composing: bool) {
        self.composing = composing;
    }
    pub fn enter(&self) -> EnterBehavior {
        if self.composing {
            EnterBehavior::CompleteComposition
        } else {
            EnterBehavior::InsertNewline
        }
    }
    pub fn edit_text(&mut self, text: &str) -> Result<(), ModelError> {
        let mut draft = self.draft.clone();
        draft.text = text.into();
        self.edit_payload(draft)
    }
    pub fn edit_payload(&mut self, draft: CodeDraftSaveParams) -> Result<(), ModelError> {
        if !same_target(&Some(self.draft.owner.clone()), &Some(draft.owner.clone())) {
            return Err(ModelError::Stale);
        }
        if draft.text.encode_utf16().count() > 16000
            || draft.files.len() > 20
            || draft.images.len() > 4
            || draft.annotations.len() > 20
        {
            return Err(ModelError::DraftTooLong);
        }
        if payload_identity(&draft) == payload_identity(&self.draft) {
            return Ok(());
        }
        self.undo.push_back(self.draft.clone());
        if self.undo.len() > MAX_UNDO_ENTRIES {
            self.undo.pop_front();
        }
        self.draft = draft;
        self.redo.clear();
        self.edit += 1;
        self.update_state();
        Ok(())
    }
    fn update_state(&mut self) {
        if self.pending.is_none()
            && !self.awaiting_revision
            && !matches!(
                self.state,
                DraftSaveState::Unknown | DraftSaveState::Conflict
            )
        {
            self.state = if self.is_dirty() {
                DraftSaveState::Dirty
            } else {
                DraftSaveState::Saved
            };
        }
    }
    pub fn undo(&mut self) -> Result<(), ModelError> {
        let mut draft = self.undo.pop_back().ok_or(ModelError::NoChanges)?;
        draft.expected_draft_revision = self.draft.expected_draft_revision;
        self.redo
            .push_back(std::mem::replace(&mut self.draft, draft));
        self.edit += 1;
        self.update_state();
        Ok(())
    }
    pub fn redo(&mut self) -> Result<(), ModelError> {
        let mut draft = self.redo.pop_back().ok_or(ModelError::NoChanges)?;
        draft.expected_draft_revision = self.draft.expected_draft_revision;
        self.undo
            .push_back(std::mem::replace(&mut self.draft, draft));
        self.edit += 1;
        self.update_state();
        Ok(())
    }
    pub fn expected(&self) -> CodeDraftTransferParamsExpected {
        CodeDraftTransferParamsExpected {
            text: self.draft.text.clone(),
            mode: self.draft.mode.clone(),
            files: self.draft.files.clone(),
            images: Some(self.draft.images.clone()),
            annotations: Some(self.draft.annotations.clone()),
            updated_at: None,
        }
    }
    pub fn can_begin(&self) -> Result<(), ModelError> {
        if self.state == DraftSaveState::Unknown {
            return Err(ModelError::UnknownMutation);
        }
        if self.state == DraftSaveState::Conflict {
            return Err(ModelError::Conflict);
        }
        if self.is_pending() || self.composing {
            return Err(ModelError::SaveInFlight);
        }
        Ok(())
    }
    pub fn begin(&mut self, id: &str, method: CodeMethod) -> Result<(), ModelError> {
        self.can_begin()?;
        self.pending = Some(ShelfPending {
            id: id.into(),
            method,
            draft: self.draft.clone(),
            edit: self.edit,
        });
        self.state = DraftSaveState::Saving;
        Ok(())
    }
    fn valid<T>(&self, receipt: &MutationReceipt<T>) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| p.id == receipt.operation_id && p.method == receipt.method)
            && same_target(&receipt.target, &Some(self.draft.owner.clone()))
    }
    pub fn mark_unknown(&mut self, id: &str) -> Result<(), ModelError> {
        if !self.pending.as_ref().is_some_and(|p| p.id == id) {
            return Err(ModelError::Stale);
        }
        self.state = DraftSaveState::Unknown;
        Ok(())
    }
    pub fn reject(&mut self, id: &str, conflict: bool) -> Result<(), ModelError> {
        if !self.pending.as_ref().is_some_and(|p| p.id == id) {
            return Err(ModelError::Stale);
        }
        self.pending = None;
        self.conflict_read = false;
        self.state = if conflict {
            DraftSaveState::Conflict
        } else {
            DraftSaveState::Rejected
        };
        Ok(())
    }
    pub fn can_review_conflict(&self) -> bool {
        self.state == DraftSaveState::Conflict && self.conflict_read && !self.is_pending()
    }
    pub fn review_conflict(&mut self) -> Result<(), ModelError> {
        if !self.can_review_conflict() {
            return Err(ModelError::Conflict);
        }
        self.conflict_read = false;
        self.state = DraftSaveState::Saved;
        self.update_state();
        Ok(())
    }
    pub fn saved(
        &mut self,
        receipt: MutationReceipt<CodeDraftSaveEvidence>,
    ) -> Result<(), ModelError> {
        if !self.valid(&receipt) {
            return Err(ModelError::Stale);
        }
        match receipt.outcome {
            CodeOutcome::Unknown => self.mark_unknown(&receipt.operation_id),
            CodeOutcome::Rejected => self.reject(
                &receipt.operation_id,
                matches!(
                    receipt.error.map(|e| e.code),
                    Some(CodeErrorCode::Conflict | CodeErrorCode::Stale)
                ),
            ),
            CodeOutcome::Applied => {
                let Some(CodeData::Inline(value)) = receipt.value else {
                    return self.mark_unknown(&receipt.operation_id);
                };
                if !same_target(&Some(value.owner), &Some(self.draft.owner.clone())) {
                    return Err(ModelError::Stale);
                }
                let pending = self.pending.as_ref().ok_or(ModelError::Stale)?;
                let observed: Result<CodeShelf, _> = serde_json::from_value(serde_json::json!({
                    "draft": value.draft.clone(), "entries": [],
                    "draftRevision": pending.draft.expected_draft_revision
                }));
                let evidence = observed.ok().and_then(|shelf|
                    full_draft_from_shelf(pending.draft.owner.clone(), &shelf).ok());
                // Controller writeDraft deletes an entirely empty draft, regardless
                // of mode; a null readback is canonically an empty chat draft.
                let normalized_empty = value.draft.is_none()
                    && pending.draft.text.is_empty() && pending.draft.files.is_empty()
                    && pending.draft.images.is_empty() && pending.draft.annotations.is_empty();
                if receipt.error.is_some() || evidence.as_ref().is_none_or(|draft|
                    !normalized_empty && payload_identity(draft) != payload_identity(&pending.draft)) {
                    return self.mark_unknown(&receipt.operation_id);
                }
                let pending = self.pending.take().ok_or(ModelError::Stale)?;
                if normalized_empty {
                    let canonical = evidence.ok_or(ModelError::Rejected)?;
                    if payload_identity(&self.draft) == payload_identity(&pending.draft) {
                        self.draft.mode = canonical.mode.clone();
                    }
                    self.durable = payload_identity(&canonical);
                    // No exact requested payload survives; no dictation fact.
                    self.applied_save = None;
                } else {
                    self.durable = payload_identity(&pending.draft);
                    self.applied_save = Some(pending);
                }
                self.verified_commit = None;
                self.awaiting_revision = true;
                Ok(())
            }
        }
    }
    pub fn awaiting_authoritative_read(&mut self, id: &str) -> Result<(), ModelError> {
        if !self.pending.as_ref().is_some_and(|p| p.id == id) {
            return Err(ModelError::Stale);
        }
        self.durable = payload_identity(&self.pending.take().ok_or(ModelError::Stale)?.draft);
        self.awaiting_revision = true;
        Ok(())
    }
    pub fn load(&mut self, shelf: CodeShelf) -> Result<(), ModelError> {
        self.load_observed(shelf, None).map(|_| ())
    }
    /// The native owner derives this flag from the full Applied ticket frozen
    /// at real read admission; it never supplies source payload authority.
    /// A true return requests one fresh read after an older observation drains.
    pub fn load_read(
        &mut self,
        shelf: CodeShelf,
        read_preceded_applied: bool,
    ) -> Result<bool, ModelError> {
        self.load_observed(shelf, Some(read_preceded_applied))
    }
    fn load_observed(
        &mut self,
        shelf: CodeShelf,
        read_preceded_applied: Option<bool>,
    ) -> Result<bool, ModelError> {
        let draft = full_draft_from_shelf(self.draft.owner.clone(), &shelf)?;
        // An unknown write is never reconciled/replayed by an unrelated snapshot.
        if self.is_unknown() || self.pending.is_some() {
            self.shelf = Some(shelf);
            return Ok(false);
        }
        if self.awaiting_revision && self.applied_save.is_some() {
            if read_preceded_applied == Some(true) {
                self.shelf = Some(shelf);
                return Ok(true);
            }
            if read_preceded_applied == Some(false) {
                let applied = self.applied_save.as_ref().ok_or(ModelError::Stale)?;
                if shelf.draft_revision < applied.draft.expected_draft_revision {
                    // A regressed read cannot authorize a new CAS baseline.
                    self.shelf = Some(shelf);
                    self.state = DraftSaveState::Conflict;
                    return Err(ModelError::Conflict);
                }
                if payload_identity(&draft) != payload_identity(&applied.draft) {
                    // The causal read is current enough to review, but never
                    // overwrite the retained editor or call the save verified.
                    self.durable = payload_identity(&draft);
                    self.draft.expected_draft_revision = shelf.draft_revision;
                    self.shelf = Some(shelf);
                    self.applied_save = None;
                    self.awaiting_revision = false;
                    self.verified_commit = None;
                    self.state = DraftSaveState::Conflict;
                    self.conflict_read = true;
                    return Err(ModelError::Conflict);
                }
                self.verified_commit = Some(VerifiedDraftCommit {
                    generation: self.generation.clone(), operation_id: applied.id.clone(),
                    owner: applied.draft.owner.clone(), revision: shelf.draft_revision,
                    payload: payload_identity(&applied.draft),
                });
                self.applied_save = None;
            }
        }
        if read_preceded_applied.is_some()
            && self.awaiting_revision
            && shelf.draft_revision <= self.draft.expected_draft_revision
            && payload_identity(&draft) != self.durable
        {
            // Cache the real fully decoded older response without overwriting
            // the known Applied buffer or promoting it to current durability.
            let observed_revision = shelf.draft_revision;
            self.shelf = Some(shelf);
            if read_preceded_applied == Some(true) {
                return Ok(true);
            }
            // A causally admitted equal-revision result is reviewable; a
            // lower revision cannot become a new write baseline.
            if observed_revision == self.draft.expected_draft_revision {
                self.durable = payload_identity(&draft);
                self.awaiting_revision = false;
                self.applied_save = None;
                self.verified_commit = None;
                self.conflict_read = true;
            }
            self.state = DraftSaveState::Conflict;
            return Err(ModelError::Conflict);
        }
        if self.state == DraftSaveState::Conflict {
            self.conflict_read = true;
        }
        let replace = !self.is_dirty() && !self.composing;
        self.durable = payload_identity(&draft);
        self.draft.expected_draft_revision = shelf.draft_revision;
        if replace {
            self.draft = draft;
        }
        self.shelf = Some(shelf);
        self.awaiting_revision = false;
        self.applied_save = None;
        self.update_state();
        Ok(false)
    }
    pub fn apply(&mut self, receipt: MutationReceipt<CodeShelf>) -> Result<(), ModelError> {
        if !self.valid(&receipt) {
            return Err(ModelError::Stale);
        }
        match receipt.outcome {
            CodeOutcome::Unknown => self.mark_unknown(&receipt.operation_id),
            CodeOutcome::Rejected => self.reject(
                &receipt.operation_id,
                matches!(
                    receipt.error.map(|e| e.code),
                    Some(CodeErrorCode::Conflict | CodeErrorCode::Stale)
                ),
            ),
            CodeOutcome::Applied => {
                let Some(CodeData::Inline(shelf)) = receipt.value else {
                    return self.mark_unknown(&receipt.operation_id);
                };
                let draft = full_draft_from_shelf(self.draft.owner.clone(), &shelf)?;
                let pending = self.pending.take().ok_or(ModelError::Stale)?;
                let replace = pending.edit == self.edit
                    && !self.composing
                    && (pending.method != CodeMethod::CodePromptsRemove || !self.is_dirty());
                self.durable = payload_identity(&draft);
                self.draft.expected_draft_revision = shelf.draft_revision;
                if replace {
                    self.draft = draft;
                }
                self.shelf = Some(shelf);
                self.state = DraftSaveState::Saved;
                self.update_state();
                Ok(())
            }
        }
    }
}

pub struct CodeContextState {
    pub generation: String,
    pub target: Option<Target>,
    pub epoch: u64,
    pub session: Option<CodeSessionSection>,
    pub inspection: Option<CodeContext>,
}

/// Sequential bounded assembly of generation-owned content references. It does
/// not fetch or authorize anything; the view sends the exact existing text-read
/// operation. Offsets are JavaScript UTF-16 units, while storage budgets use bytes.
pub struct CodeContentDocument {
    generation: String,
    value: serde_json::Value,
    current: Option<(String, ContentRef, String, Option<String>)>,
}
impl CodeContentDocument {
    pub fn new(generation: String, value: serde_json::Value) -> Result<Self, ModelError> {
        if serde_json::to_vec(&value)
            .map_err(|_| ModelError::Rejected)?
            .len()
            > 8 * 1024 * 1024
        {
            return Err(ModelError::Capacity);
        }
        Ok(Self {
            generation,
            value,
            current: None,
        })
    }
    pub fn value(&self) -> &serde_json::Value {
        &self.value
    }
    pub fn into_value(self) -> serde_json::Value {
        self.value
    }
    pub fn retained_bytes(&self) -> usize {
        serde_json::to_vec(&self.value)
            .map_or(usize::MAX, |v| v.len())
            .saturating_add(
                self.current
                    .as_ref()
                    .map_or(0, |(_, _, buffer, _)| buffer.len()),
            )
    }
    pub fn next_reference(&mut self) -> Option<ContentRef> {
        if let Some((_, reference, _, _)) = &self.current {
            return Some(reference.clone());
        }
        fn find(value: &serde_json::Value, path: String) -> Option<(String, ContentRef)> {
            match value {
                serde_json::Value::Object(fields) => {
                    if fields.get("kind").and_then(serde_json::Value::as_str) == Some("contentRef")
                    {
                        return serde_json::from_value(value.clone())
                            .ok()
                            .map(|r| (path, r));
                    }
                    fields.iter().find_map(|(key, value)| {
                        find(
                            value,
                            format!("{path}/{}", key.replace('~', "~0").replace('/', "~1")),
                        )
                    })
                }
                serde_json::Value::Array(rows) => rows
                    .iter()
                    .enumerate()
                    .find_map(|(ix, value)| find(value, format!("{path}/{ix}"))),
                _ => None,
            }
        }
        let (path, reference) = find(&self.value, String::new())?;
        self.current = Some((path, reference.clone(), String::new(), None));
        Some(reference)
    }
    pub fn cursor(&self) -> Option<String> {
        self.current
            .as_ref()
            .and_then(|(_, _, _, cursor)| cursor.clone())
    }
    pub fn apply(&mut self, generation: &str, chunk: CodeContentChunk) -> Result<(), ModelError> {
        if generation != self.generation {
            return Err(ModelError::Stale);
        }
        let document_bytes = serde_json::to_vec(&self.value)
            .map_err(|_| ModelError::Rejected)?
            .len();
        let (path, reference, buffer, cursor) = self.current.as_mut().ok_or(ModelError::Stale)?;
        if chunk.body_ref != reference.body_ref
            || chunk.hash != reference.hash
            || chunk.offset != buffer.encode_utf16().count() as u64
            || chunk.total_characters != reference.characters
            || std::mem::discriminant(&chunk.encoding)
                != std::mem::discriminant(&reference.encoding)
            || chunk.text.is_empty() && chunk.next_cursor.is_some()
        {
            return Err(ModelError::Stale);
        }
        let incoming = buffer.len().saturating_add(chunk.text.len());
        if incoming > 8 * 1024 * 1024
            || incoming.saturating_add(document_bytes) > 8 * 1024 * 1024
            || incoming as u64 > reference.bytes
            || (buffer.encode_utf16().count() as u64 + chunk.text.encode_utf16().count() as u64)
                > reference.characters
        {
            return Err(ModelError::Capacity);
        }
        buffer.push_str(&chunk.text);
        *cursor = chunk.next_cursor;
        if cursor.is_some() {
            return Ok(());
        }
        if buffer.encode_utf16().count() as u64 != reference.characters
            || buffer.len() as u64 != reference.bytes
        {
            return Err(ModelError::Stale);
        }
        let replacement = match reference.encoding {
            ContentEncoding::Utf8 => serde_json::Value::String(std::mem::take(buffer)),
            ContentEncoding::Json => {
                serde_json::from_str(buffer).map_err(|_| ModelError::Rejected)?
            }
        };
        let old_size = serde_json::to_vec(&self.value)
            .map_err(|_| ModelError::Rejected)?
            .len();
        let new_size = serde_json::to_vec(&replacement)
            .map_err(|_| ModelError::Rejected)?
            .len();
        if old_size.saturating_add(new_size) > 8 * 1024 * 1024 {
            return Err(ModelError::Capacity);
        }
        *self.value.pointer_mut(path).ok_or(ModelError::Stale)? = replacement;
        self.current = None;
        Ok(())
    }
}
impl CodeContextState {
    pub fn new(generation: String) -> Self {
        Self {
            generation,
            target: None,
            epoch: 0,
            session: None,
            inspection: None,
        }
    }
    pub fn select(&mut self, target: Option<Target>, epoch: u64) {
        if self.epoch != epoch || !same_target(&self.target, &target) {
            self.target = target;
            self.epoch = epoch;
            self.session = None;
            self.inspection = None;
        }
    }
    pub fn accepts(&self, ticket: &CodeTicket) -> bool {
        ticket.generation == self.generation
            && ticket.selection_epoch == self.epoch
            && same_target(&ticket.target, &self.target)
    }
    pub fn apply(&mut self, ticket: &CodeTicket, page: CodeSectionPage) -> Result<(), ModelError> {
        if !self.accepts(ticket) || !same_target(&Some(page.target), &self.target) {
            return Err(ModelError::Stale);
        }
        if !matches!(page.section, CodeSection::Session) {
            return Err(ModelError::Rejected);
        }
        for item in page.items {
            match item {
                CodeData::Inline(CodeSectionValue::Session(session)) => {
                    self.session = Some(*session)
                }
                _ => return Err(ModelError::Rejected),
            }
        }
        Ok(())
    }
}
impl ChatCache {
    pub fn new(generation: impl Into<String>) -> Self {
        Self {
            generation: generation.into(),
            revision: Revision(0),
            activation: 0,
            active_task: None,
            chats: BTreeMap::new(),
            recent: VecDeque::new(),
        }
    }
    pub fn reset_generation(&mut self, generation: impl Into<String>) {
        self.generation = generation.into();
        self.revision = Revision(0);
        self.activation += 1;
        self.active_task = None;
        self.chats.clear();
        self.recent.clear();
    }
    pub fn activate(&mut self, task_id: &str) {
        self.activation += 1;
        self.recent.retain(|id| id != task_id);
        self.recent.push_back(task_id.into());
        self.chats.entry(task_id.into()).or_default();
        while self.recent.len() > MAX_CACHED_CHATS {
            if let Some(id) = self.recent.pop_front() {
                self.chats.remove(&id);
            }
        }
        self.active_task = Some(task_id.into());
    }
    pub fn active_task_id(&self) -> Option<&str> {
        self.active_task.as_deref()
    }
    pub fn active(&self) -> Option<&ChatState> {
        self.active_task.as_ref().and_then(|id| self.chats.get(id))
    }
    fn active_mut(&mut self) -> Result<&mut ChatState, ModelError> {
        self.active_task
            .as_ref()
            .and_then(|id| self.chats.get_mut(id))
            .ok_or(ModelError::NoActiveChat)
    }
    /// Explicitly retain the oldest loaded models without changing source data.
    /// An actual trim fences prior page/body reads; a refusal or no-op does not.
    pub fn retain_oldest(
        &mut self,
        task_id: &str,
        keep: usize,
    ) -> Result<Vec<MessageKey>, ModelError> {
        let active = self
            .active_task
            .as_deref()
            .ok_or(ModelError::NoActiveChat)?;
        if active != task_id {
            return Err(ModelError::Stale);
        }
        let chat = self.active_mut()?;
        if keep == 0 || keep > chat.messages.len() {
            return Err(ModelError::Rejected);
        }
        if keep == chat.messages.len() {
            return Ok(Vec::new());
        }
        let trim_epoch = chat.trim_epoch.checked_add(1).ok_or(ModelError::Capacity)?;
        let page_serial = chat
            .page_serial
            .checked_add(1)
            .ok_or(ModelError::Capacity)?;
        let removed = chat.messages[keep..]
            .iter()
            .map(|message| message.key.clone())
            .collect();
        let retained: BTreeSet<_> = chat.messages[..keep]
            .iter()
            .map(|message| message.key.clone())
            .collect();
        chat.messages.truncate(keep);
        chat.frontiers
            .retain(|frontier| retained.contains(&frontier.before));
        chat.next_cursor = chat
            .frontiers
            .first()
            .map(|frontier| frontier.cursor.clone());
        chat.expanded.retain(|key| retained.contains(key));
        if chat
            .selection
            .as_ref()
            .is_some_and(|(key, _)| !retained.contains(key))
        {
            chat.selection = None;
        }
        if matches!(&chat.scroll, ScrollAnchor::Message { key, .. } if !retained.contains(key)) {
            chat.scroll = ScrollAnchor::Bottom;
        }
        chat.trim_epoch = trim_epoch;
        chat.page_serial = page_serial;
        Ok(removed)
    }
    fn page_identity(&self, kind: PageKind) -> Result<PageTicket, ModelError> {
        let chat = self.active().ok_or(ModelError::NoActiveChat)?;
        Ok(PageTicket {
            generation: self.generation.clone(),
            task_id: self.active_task.clone().ok_or(ModelError::NoActiveChat)?,
            activation: self.activation,
            invalidation_epoch: chat.invalidation_epoch,
            trim_epoch: chat.trim_epoch,
            kind,
            serial: chat.page_serial,
            frontier: if kind == PageKind::Prepend {
                chat.frontiers.first().cloned()
            } else {
                None
            },
        })
    }
    pub fn begin_page(&mut self, kind: PageKind) -> Result<PageTicket, ModelError> {
        self.active_mut()?.page_serial += 1;
        self.page_identity(kind)
    }
    fn valid_ticket(&self, ticket: &PageTicket) -> bool {
        ticket.generation == self.generation
            && ticket.activation == self.activation
            && self.active_task.as_ref() == Some(&ticket.task_id)
            && self.active().is_some_and(|chat| {
                chat.invalidation_epoch == ticket.invalidation_epoch
                    && chat.trim_epoch == ticket.trim_epoch
            })
    }
    pub fn apply_invalidation(&mut self, generation: &str, event: &Invalidation) -> bool {
        self.apply_invalidation_inner(generation, event, None)
    }
    /// Preserve only the one task for which the caller has an independently
    /// validated same-owner, same-history causal source observation.
    pub fn apply_invalidation_with_unchanged_task(&mut self, generation: &str, event: &Invalidation, unchanged_task: &str) -> bool {
        self.apply_invalidation_inner(generation, event, Some(unchanged_task))
    }
    fn apply_invalidation_inner(&mut self, generation: &str, event: &Invalidation, unchanged_task: Option<&str>) -> bool {
        if generation != self.generation
            || event.revision < self.revision
            || (event.revision == self.revision && !event.resync)
        {
            return false;
        }
        self.revision = event.revision;
        for (id, chat) in &mut self.chats {
            if unchanged_task != Some(id.as_str()) && (event.resync || event.changed_task_ids.contains(id)) {
                // The ack deadline may repeat a revision with resync=true.
                // A local epoch still fences reads issued before that resync.
                chat.invalidation_epoch += 1;
            }
        }
        true
    }
    pub fn apply_page(
        &mut self,
        task_id: &str,
        ticket: &PageTicket,
        page: HistoryPage,
    ) -> Result<(), ModelError> {
        if task_id != ticket.task_id
            || !self.valid_ticket(ticket)
            || self.active().is_none_or(|c| c.page_serial != ticket.serial)
        {
            return Err(ModelError::Stale);
        }
        let chat = self.active_mut()?;
        let existing: BTreeMap<_, _> = chat
            .messages
            .iter()
            .map(|m| (m.key.message_id.clone(), m.clone()))
            .collect();
        if ticket.kind == PageKind::Prepend && ticket.frontier.as_ref() != chat.frontiers.first() {
            return Err(ModelError::Stale);
        }
        let mut incoming = Vec::new();
        let mut updates = BTreeMap::new();
        for preview in page.messages {
            if updates.contains_key(&preview.id) {
                return Err(ModelError::Stale);
            }
            let model = existing
                .get(&preview.id)
                .filter(|m| same_preview(&m.preview, &preview))
                .cloned()
                .unwrap_or_else(|| {
                    Arc::new(MessageModel {
                        key: MessageKey {
                            task_id: task_id.into(),
                            message_id: preview.id.clone(),
                        },
                        preview: preview.clone(),
                        body: None,
                    })
                });
            incoming.push(preview.id.clone());
            updates.insert(preview.id.clone(), model);
        }
        let additions = incoming
            .iter()
            .filter(|id| !existing.contains_key(*id))
            .count();
        if chat.messages.len() + additions > MAX_LOADED_MESSAGES {
            return Err(ModelError::Capacity);
        }
        let boundary = ticket
            .frontier
            .as_ref()
            .and_then(|f| chat.messages.iter().position(|m| m.key == f.before))
            .unwrap_or(0);
        // An overlap inside an older contiguous segment can use that segment's
        // earlier cursor. Reaching/extending its boundary must retain the actual
        // cursor returned by this page, even though this also closes a newer gap.
        let extends_oldest_segment = incoming.first().is_some_and(|id| {
            !existing.contains_key(id) || chat.frontiers.iter().any(|f| &f.before.message_id == id)
        });
        let overlaps = incoming.iter().any(|id| existing.contains_key(id));
        let mut merged: Vec<_> = chat
            .messages
            .iter()
            .map(|m| updates.get(&m.key.message_id).unwrap_or(m).clone())
            .collect();
        let mut insertion = if ticket.kind == PageKind::Latest {
            merged.len()
        } else {
            boundary
        };
        // Merge relative to existing identities and the requested gap boundary.
        // A gap backfill belongs before its newer segment, not before all rows.
        for id in incoming.iter().rev() {
            if let Some(position) = merged.iter().position(|m| &m.key.message_id == id) {
                insertion = position;
            } else {
                merged.insert(insertion, updates[id].clone());
            }
        }
        chat.messages = merged;
        let frontier = page.next_cursor.and_then(|cursor| {
            incoming.first().map(|id| HistoryFrontier {
                cursor,
                before: updates[id].key.clone(),
            })
        });
        match ticket.kind {
            PageKind::Latest if existing.is_empty() => {
                chat.frontiers = frontier.into_iter().collect();
            }
            PageKind::Latest if !overlaps => {
                if let Some(frontier) = frontier {
                    chat.frontiers.insert(0, frontier);
                }
            }
            PageKind::Prepend => {
                if frontier.is_none() {
                    chat.frontiers.clear();
                } else {
                    if !chat.frontiers.is_empty() {
                        chat.frontiers.remove(0);
                    }
                    // These boundaries are now inside the received page; their
                    // old cursors cannot describe its newly extended beginning.
                    chat.frontiers
                        .retain(|f| !updates.contains_key(&f.before.message_id));
                    if extends_oldest_segment {
                        if let Some(frontier) = frontier {
                            chat.frontiers.insert(0, frontier);
                        }
                    }
                }
            }
            _ => (),
        }
        chat.next_cursor = chat.frontiers.first().map(|f| f.cursor.clone());
        chat.total = page.total;
        chat.coverage = page.coverage;
        // A changed row invalidates the text range, never silently copies new text at old offsets.
        if chat.selection.as_ref().is_some_and(|(key, _)| {
            updates.get(&key.message_id).is_some_and(|m| {
                existing
                    .get(&key.message_id)
                    .is_some_and(|old| !Arc::ptr_eq(old, m))
            })
        }) {
            chat.selection = None;
        }
        Ok(())
    }
    pub fn begin_body(
        &self,
        key: &MessageKey,
        cursor: Option<String>,
    ) -> Result<BodyTicket, ModelError> {
        let page = self.page_identity(PageKind::Latest)?;
        let model = self
            .active()
            .and_then(|c| c.messages.iter().find(|m| &m.key == key))
            .ok_or(ModelError::Stale)?;
        if cursor.is_some()
            && model.body.as_ref().and_then(|b| b.next_cursor.as_ref()) != cursor.as_ref()
        {
            return Err(ModelError::Stale);
        }
        Ok(BodyTicket {
            page,
            key: key.clone(),
            body_ref: model.preview.body_ref.clone(),
            cursor,
        })
    }
    pub fn apply_text(&mut self, ticket: &BodyTicket, chunk: TextChunk) -> Result<(), ModelError> {
        if !self.valid_ticket(&ticket.page) {
            return Err(ModelError::Stale);
        }
        let chat = self.active_mut()?;
        let index = chat
            .messages
            .iter()
            .position(|m| m.key == ticket.key && m.preview.body_ref == ticket.body_ref)
            .ok_or(ModelError::Stale)?;
        let model = &chat.messages[index];
        // An already applied initial chunk cannot be appended/replayed.
        let old = match (&model.body, &ticket.cursor) {
            (None, None) => "",
            (Some(body), Some(cursor))
                if body.next_cursor.as_ref() == Some(cursor)
                    && body.revision == chunk.record_revision =>
            {
                &body.text
            }
            _ => return Err(ModelError::Stale),
        };
        let size = old.len() + chunk.text.len();
        let others: usize = chat
            .messages
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .map(|(_, m)| m.body.as_ref().map_or(0, |b| b.text.len()))
            .sum();
        if size > MAX_BODY_BYTES || size + others > MAX_CHAT_BODY_BYTES {
            return Err(ModelError::Capacity);
        }
        let text = format!("{old}{}", chunk.text);
        Arc::make_mut(&mut chat.messages[index]).body = Some(BodyText {
            text,
            revision: chunk.record_revision,
            next_cursor: chunk.next_cursor,
            capture_truncated: chunk.capture_truncated,
            coverage: chunk.coverage,
        });
        Ok(())
    }
    pub fn select(&mut self, key: &MessageKey, range: Range<usize>) -> Result<(), ModelError> {
        let chat = self.active_mut()?;
        let model = chat
            .messages
            .iter()
            .find(|m| &m.key == key)
            .ok_or(ModelError::Stale)?;
        if range.start > range.end || range.end > model.text().chars().count() {
            return Err(ModelError::InvalidSelection);
        }
        chat.selection = Some((key.clone(), range));
        Ok(())
    }
    pub fn selected_text(&self) -> Option<String> {
        let chat = self.active()?;
        let (key, range) = chat.selection.as_ref()?;
        let model = chat.messages.iter().find(|m| &m.key == key)?;
        Some(
            model
                .text()
                .chars()
                .skip(range.start)
                .take(range.end - range.start)
                .collect(),
        )
    }
    pub fn set_expanded(&mut self, key: &MessageKey, expanded: bool) -> Result<(), ModelError> {
        let chat = self.active_mut()?;
        if !chat.messages.iter().any(|m| &m.key == key) {
            return Err(ModelError::Stale);
        }
        if expanded {
            chat.expanded.insert(key.clone());
        } else {
            chat.expanded.remove(key);
        }
        Ok(())
    }
    pub fn is_expanded(&self, key: &MessageKey) -> bool {
        self.active().is_some_and(|c| c.expanded.contains(key))
    }
    pub fn set_scroll(&mut self, anchor: ScrollAnchor) -> Result<(), ModelError> {
        let chat = self.active_mut()?;
        if let ScrollAnchor::Message { key, .. } = &anchor {
            if !chat.messages.iter().any(|m| &m.key == key) {
                return Err(ModelError::Stale);
            }
        }
        chat.scroll = anchor;
        Ok(())
    }
    pub fn search_loaded(&self, query: &str) -> Vec<MessageKey> {
        if query.is_empty() {
            return vec![];
        }
        let query = query.to_lowercase();
        self.active()
            .map(|c| {
                c.messages
                    .iter()
                    .filter(|m| m.text().to_lowercase().contains(&query))
                    .map(|m| m.key.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
}
fn same_preview(a: &MessagePreview, b: &MessagePreview) -> bool {
    a.id == b.id
        && a.body_ref == b.body_ref
        && a.role == b.role
        && a.at == b.at
        && a.turn_id == b.turn_id
        && a.text_preview == b.text_preview
        && a.preview_incomplete == b.preview_incomplete
        && a.capture_truncated == b.capture_truncated
        && a.attachments.len() == b.attachments.len()
        && a.attachments
            .iter()
            .zip(&b.attachments)
            .all(|(a, b)| a.id == b.id && a.name == b.name && a.mime == b.mime)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftSaveState {
    Saved,
    Dirty,
    Saving,
    Unknown,
    Conflict,
    Rejected,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanSnapshotReconciliation {
    Unchanged,
    MetadataChanged,
    TextChanged,
    Deferred,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnterBehavior {
    CompleteComposition,
    InsertNewline,
}
#[derive(Debug, Clone)]
pub struct DraftSaveTicket {
    generation: String,
    instance: u64,
    serial: u64,
    edit_revision: u64,
    request: DraftSave,
}
impl DraftSaveTicket {
    /// Dispatch fencing only: this identity does not authorize a retry.
    pub fn generation(&self) -> &str {
        &self.generation
    }

    pub fn request(&self) -> DraftSave {
        self.request.clone()
    }
}

/// View-owned draft state. There is deliberately no provider Send operation.
#[derive(Debug)]
pub struct ComposerModel {
    generation: String,
    instance: u64,
    owner: DraftSummary,
    text: String,
    durable_text: String,
    edit_revision: u64,
    serial: u64,
    composing: bool,
    state: DraftSaveState,
    pending: Option<DraftSaveTicket>,
    undo: VecDeque<String>,
    redo: VecDeque<String>,
}
impl ComposerModel {
    pub fn new(generation: impl Into<String>, draft: DraftSummary) -> Self {
        Self {
            generation: generation.into(),
            instance: COMPOSER_INSTANCE.fetch_add(1, Ordering::Relaxed),
            text: draft.text.clone(),
            durable_text: draft.text.clone(),
            owner: draft,
            edit_revision: 0,
            serial: 0,
            composing: false,
            state: DraftSaveState::Saved,
            pending: None,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
        }
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Only an unchanged native buffer may follow clean authoritative snapshots.
    /// Changed text is adopted only before any local edit/undo history exists;
    /// otherwise defer to the explicit conflict/review path, retaining all edits.
    pub fn reconcile_clean_snapshot(
        &mut self,
        generation: &str,
        draft: DraftSummary,
        editing_text: &str,
    ) -> CleanSnapshotReconciliation {
        use CleanSnapshotReconciliation::*;
        if generation != self.generation
            || draft.project_id != self.owner.project_id
            || draft.task_id != self.owner.task_id
            || self.state != DraftSaveState::Saved
            || self.pending.is_some()
            || self.composing
            || self.text != self.durable_text
            || editing_text != self.text
        {
            return Deferred;
        }
        let text_changed = draft.text != self.text;
        if text_changed
            && (self.edit_revision != 0 || !self.undo.is_empty() || !self.redo.is_empty())
        {
            return Deferred;
        }
        let metadata_changed = self.owner.draft_revision != draft.draft_revision
            || self.owner.mode != draft.mode
            || self.owner.has_attachments != draft.has_attachments;
        if text_changed {
            self.text = draft.text.clone();
            self.durable_text = draft.text.clone();
        }
        self.owner = draft;
        if text_changed {
            TextChanged
        } else if metadata_changed {
            MetadataChanged
        } else {
            Unchanged
        }
    }
    pub fn pending_expected_revision(&self) -> Option<&str> {
        self.pending
            .as_ref()
            .map(|ticket| ticket.request.expected_draft_revision.as_str())
    }
    pub fn save_state(&self) -> &DraftSaveState {
        &self.state
    }
    pub fn owner(&self) -> &DraftSummary {
        &self.owner
    }
    pub fn edit_revision(&self) -> u64 {
        self.edit_revision
    }
    pub fn set_composing(&mut self, composing: bool) {
        self.composing = composing;
    }
    pub fn enter(&self) -> EnterBehavior {
        if self.composing {
            EnterBehavior::CompleteComposition
        } else {
            EnterBehavior::InsertNewline
        }
    }
    fn update_dirty(&mut self) {
        if self.state == DraftSaveState::Conflict {
            return;
        }
        if self.pending.is_none() {
            self.state = if self.text == self.durable_text {
                DraftSaveState::Saved
            } else {
                DraftSaveState::Dirty
            };
        }
    }
    pub fn edit(&mut self, text: &str) -> Result<(), ModelError> {
        if text.encode_utf16().count() > 16000 {
            return Err(ModelError::DraftTooLong);
        }
        if text == self.text {
            return Ok(());
        }
        self.undo
            .push_back(std::mem::replace(&mut self.text, text.into()));
        if self.undo.len() > MAX_UNDO_ENTRIES {
            self.undo.pop_front();
        }
        self.redo.clear();
        self.edit_revision += 1;
        self.update_dirty();
        Ok(())
    }
    pub fn undo(&mut self) -> Result<(), ModelError> {
        let text = self.undo.pop_back().ok_or(ModelError::NoChanges)?;
        self.redo.push_back(std::mem::replace(&mut self.text, text));
        self.edit_revision += 1;
        self.update_dirty();
        Ok(())
    }
    pub fn redo(&mut self) -> Result<(), ModelError> {
        let text = self.redo.pop_back().ok_or(ModelError::NoChanges)?;
        self.undo.push_back(std::mem::replace(&mut self.text, text));
        self.edit_revision += 1;
        self.update_dirty();
        Ok(())
    }
    pub fn begin_save(&mut self) -> Result<DraftSaveTicket, ModelError> {
        if self.state == DraftSaveState::Unknown {
            return Err(ModelError::UnknownMutation);
        }
        if self.state == DraftSaveState::Conflict {
            return Err(ModelError::Conflict);
        }
        if self.pending.is_some() {
            return Err(ModelError::SaveInFlight);
        }
        if self.text == self.durable_text {
            return Err(ModelError::NoChanges);
        }
        self.serial += 1;
        let ticket = DraftSaveTicket {
            generation: self.generation.clone(),
            instance: self.instance,
            serial: self.serial,
            edit_revision: self.edit_revision,
            request: DraftSave {
                project_id: self.owner.project_id.clone(),
                task_id: self.owner.task_id.clone(),
                text: self.text.clone(),
                expected_draft_revision: self.owner.draft_revision.clone(),
            },
        };
        self.pending = Some(ticket.clone());
        self.state = DraftSaveState::Saving;
        Ok(ticket)
    }
    fn valid_save(&self, ticket: &DraftSaveTicket) -> bool {
        ticket.generation == self.generation
            && ticket.instance == self.instance
            && self.pending.as_ref().is_some_and(|p| {
                p.serial == ticket.serial
                    && p.generation == ticket.generation
                    && p.request.project_id == ticket.request.project_id
                    && p.request.task_id == ticket.request.task_id
            })
    }
    pub fn complete_save(
        &mut self,
        ticket: &DraftSaveTicket,
        receipt: DraftReceipt,
    ) -> Result<(), ModelError> {
        if !self.valid_save(ticket)
            || receipt.project_id != self.owner.project_id
            || receipt.task_id != self.owner.task_id
        {
            return Err(ModelError::Stale);
        }
        if !receipt.durable {
            self.state = DraftSaveState::Unknown;
            return Err(ModelError::UnknownMutation);
        }
        self.owner.draft_revision = receipt.draft_revision;
        self.durable_text = ticket.request.text.clone();
        self.owner.text = self.durable_text.clone();
        self.pending = None;
        self.state = if ticket.edit_revision == self.edit_revision || self.text == self.durable_text
        {
            DraftSaveState::Saved
        } else {
            DraftSaveState::Dirty
        };
        Ok(())
    }
    pub fn mark_unknown(&mut self, ticket: &DraftSaveTicket) -> Result<(), ModelError> {
        if !self.valid_save(ticket) {
            return Err(ModelError::Stale);
        }
        self.state = DraftSaveState::Unknown;
        Ok(())
    }
    /// Only confirmed pre-dispatch rejection/conflict may release a pending save.
    pub fn reject_save(
        &mut self,
        ticket: &DraftSaveTicket,
        conflict: bool,
    ) -> Result<(), ModelError> {
        if !self.valid_save(ticket) {
            return Err(ModelError::Stale);
        }
        self.pending = None;
        self.state = if conflict {
            DraftSaveState::Conflict
        } else {
            DraftSaveState::Rejected
        };
        Ok(())
    }
    /// Reconcile a fresh authoritative snapshot after reconnect. Unknown writes are
    /// never replayed; edits made after a missing receipt stay local and dirty.
    pub fn recover(&mut self, generation: &str, draft: DraftSummary) -> Result<(), ModelError> {
        if draft.project_id != self.owner.project_id || draft.task_id != self.owner.task_id {
            return Err(ModelError::Stale);
        }
        let locally_changed = self.text != self.durable_text
            || self.pending.is_some()
            || self.state == DraftSaveState::Conflict;
        if !locally_changed {
            self.text = draft.text.clone();
            self.undo.clear();
            self.redo.clear();
        }
        self.generation = generation.into();
        self.owner = draft;
        self.durable_text = self.owner.text.clone();
        self.pending = None;
        self.composing = false;
        self.serial += 1;
        self.state = DraftSaveState::Saved;
        self.update_dirty();
        Ok(())
    }
}

#[cfg(test)]
mod task2b_hydrated_image_tests {
    use super::*;
    use serde_json::{json, Value};

    fn fixture() -> (CodeDraftSaveParams, CodeShelf) {
        // Post-hydration DTO fixture: unlike a raw response, this may contain
        // the source's fully read 500-point list. No content reference is used
        // as full-payload proof and no source process is claimed here.
        let image_id = "a38a4ff7320a3d8764ac959b264f15e335360d7c1e23a0627dee7f366c95c58f";
        let points: Vec<_> = (0..500)
            .map(|index| {
                if index % 2 == 0 {
                    json!({"x":0.1234567890123456,"y":0.8765432109876543})
                } else {
                    json!({"x":0.2345678901234567,"y":0.7654321098765432})
                }
            })
            .collect();
        let request: CodeDraftSaveParams = serde_json::from_value(json!({
            "owner":{"projectId":"fixture-project","taskId":"fixture-task"},
            "expectedDraftRevision":"9","text":"Measurement Code 0 café 漢字","mode":"plan",
            "files":[{"path":"fixture/café.rs","hash":"a".repeat(64)}],
            "images":[{"id":image_id,"name":"platform.png","mime":"image/png","bytes":68,
                "annotation":{"source":{"id":image_id,"name":"platform.png","mime":"image/png","bytes":68},
                    "marks":[{"kind":"pen","color":"#3b82f6","points":points},
                        {"kind":"comment","x":0.25,"y":0.5,"text":"Actual image café 漢字 🧭"}]}}],
            "annotations":[{"id":"autosave-note","page":"https://fixture.example/path",
                "target":{"selector":"html > body > article","tag":"article","title":"café 漢字",
                    "text":"bounded source evidence","rect":{"x":0.1,"y":0.2,"width":0.3,"height":0.4},
                    "styles":{"color":"red","fontSize":"14px"}},
                "note":"Full payload café 漢字","styleChanges":{"opacity":"0.75","borderRadius":"2px"}}]
        })).unwrap();
        let expected = serde_json::to_value(&request).unwrap();
        let shelf: CodeShelf = serde_json::from_value(json!({"draft":{
            "text":expected["text"],"mode":expected["mode"],"files":expected["files"],
            "images":expected["images"],"annotations":expected["annotations"],
            "updatedAt":"2026-11-10T17:00:00.000Z"},"entries":[],"draftRevision":"9"}))
        .unwrap();
        (request, shelf)
    }

    #[test]
    fn task2b_hydrated_full_draft_preserves_pen_comment_and_nested_optional_fields() {
        let (expected, shelf) = fixture();
        let output = serde_json::to_value(&shelf).unwrap();
        // Nulls arise from real output DTO serialization, not hand-injected
        // corruption. They are absent in the strict request mark variants.
        assert_eq!(
            output.pointer("/draft/images/0/annotation/marks/0/text"),
            Some(&Value::Null)
        );
        assert_eq!(
            output.pointer("/draft/images/0/annotation/marks/1/points"),
            Some(&Value::Null)
        );
        assert_eq!(
            output.pointer("/draft/annotations/0/target/styles/opacity"),
            Some(&Value::Null)
        );
        let actual = full_draft_from_shelf(expected.owner.clone(), &shelf)
            .expect("valid hydrated pen/comment output DTO must convert to the strict full draft");
        assert_eq!(serde_json::to_value(actual).unwrap(), serde_json::to_value(expected).unwrap(),
            "all owner/revision/text/mode/file/image/source/point/comment/browser-style fields must survive");
    }

    #[test]
    fn task2b_hydrated_model_loads_source_image_and_preserves_later_local_buffer() {
        let (expected, shelf) = fixture();
        let mut initial = expected.clone();
        initial.text.clear();
        initial.files.clear();
        initial.images.clear();
        initial.annotations.clear();
        initial.expected_draft_revision = Revision(0);
        let mut model = PromptShelfState::new("fixture".into(), initial);
        model
            .load(shelf.clone())
            .expect("ordinary model must accept the actual supported hydrated image shape");
        assert_eq!(
            serde_json::to_value(&model.draft).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        assert_eq!(model.state, DraftSaveState::Saved);
        assert!(!model.is_dirty() && !model.is_pending());
        let mut edited = model.draft.clone();
        edited.text = "later local café 漢字 edit".into();
        model.edit_payload(edited.clone()).unwrap();
        model
            .load(shelf)
            .expect("supported authoritative read may not reject or replace a later local buffer");
        assert_eq!(
            serde_json::to_value(&model.draft).unwrap(),
            serde_json::to_value(&edited).unwrap()
        );
        assert!(model.is_dirty());
        assert!(model.shelf.is_some());
    }

    fn known_applied_with_old_shelf(
    ) -> (PromptShelfState, CodeDraftSaveParams, CodeShelf, CodeShelf) {
        let (expected, mut fresh) = fixture();
        let mut old = expected.clone();
        old.text = "older durable text".into();
        old.images[0].annotation = None;
        old.annotations.clear();
        let old_payload = serde_json::to_value(&old).unwrap();
        let old_shelf: CodeShelf = serde_json::from_value(json!({"draft":{
            "text":old_payload["text"],"mode":old_payload["mode"],"files":old_payload["files"],
            "images":old_payload["images"],"annotations":old_payload["annotations"]},
            "entries":[],"draftRevision":"9"}))
        .unwrap();
        let mut model = PromptShelfState::new("fixture".into(), old);
        model.edit_payload(expected.clone()).unwrap();
        model.begin("unit-save", CodeMethod::CodeDraftSave).unwrap();
        let receipt: MutationReceipt<CodeDraftSaveEvidence> = serde_json::from_value(json!({
            "operationId":"unit-save","method":"code.draft.save","target":expected.owner,
            "outcome":"applied","stateRevision":"10","value":{"owner":expected.owner,"draft":fresh.draft}
        })).unwrap();
        model.saved(receipt).unwrap();
        assert!(!model.is_dirty() && model.is_pending());
        fresh.draft_revision = Revision(10);
        (model, expected, old_shelf, fresh)
    }

    #[test]
    fn task2b_hydrated_owned_old_read_retains_canonical_until_one_fresh_read() {
        let (mut model, expected, old, fresh) = known_applied_with_old_shelf();
        assert!(
            model.load_read(old.clone(), true).unwrap(),
            "real pre-Applied read requests one fresh follow-up"
        );
        assert_eq!(
            serde_json::to_value(&model.draft).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        assert!(model.is_pending());
        assert_eq!(
            serde_json::to_value(model.shelf.as_ref().unwrap()).unwrap(),
            serde_json::to_value(old).unwrap(),
            "real old source observation is cached, not dropped or adopted as durability"
        );
        assert!(!model.load_read(fresh, false).unwrap());
        assert!(!model.is_pending() && !model.is_dirty());
        assert_eq!(model.draft.text, expected.text);
        assert_eq!(model.draft.expected_draft_revision, Revision(10));
        // Existing unqualified callers still load a valid current shelf normally.
        let (mut unqualified, _, _, fresh) = known_applied_with_old_shelf();
        unqualified.load(fresh).unwrap();
        assert!(!unqualified.is_pending() && !unqualified.is_dirty());
        assert_eq!(unqualified.draft.expected_draft_revision, Revision(10));
    }

    #[test]
    fn task2b_hydrated_owned_contradictory_fresh_read_stops_without_another_followup() {
        let (mut model, expected, mut old, _) = known_applied_with_old_shelf();
        // A regressed revision cannot be the baseline of another write. An
        // equal-revision causal read has a distinct, explicitly reviewable outcome.
        old.draft_revision = Revision(expected.expected_draft_revision.0 - 1);
        assert!(model.load_read(old.clone(), true).unwrap());
        for _ in 0..2 {
            assert_eq!(
                model.load_read(old.clone(), false),
                Err(ModelError::Conflict),
                "matching current Applied provenance cannot request an unbounded stale-read loop"
            );
            assert_eq!(model.state, DraftSaveState::Conflict);
            assert!(model.is_pending());
            assert_eq!(
                serde_json::to_value(&model.draft).unwrap(),
                serde_json::to_value(&expected).unwrap()
            );
        }
    }

    #[test]
    fn task2b_hydrated_project_owner_keeps_required_null_task_id() {
        let (mut expected, shelf) = fixture();
        expected.owner.task_id = None;
        let actual = full_draft_from_shelf(expected.owner.clone(), &shelf)
            .expect("output normalization must not erase required project-owner taskId:null");
        let actual = serde_json::to_value(actual).unwrap();
        assert_eq!(actual.pointer("/owner/taskId"), Some(&Value::Null));
        assert_eq!(actual, serde_json::to_value(expected).unwrap());
    }

    #[test]
    fn task2b_hydrated_full_draft_rejects_missing_required_mark_fields_and_unresolved_content() {
        let (expected, shelf) = fixture();
        let output = serde_json::to_value(shelf).unwrap();
        for (path, replacement) in [
            ("/draft/images/0/annotation/marks/0/points", Value::Null),
            ("/draft/images/0/annotation/marks/0/color", Value::Null),
            ("/draft/images/0/annotation/marks/1/x", Value::Null),
            ("/draft/images/0/annotation/marks/1/text", Value::Null),
            (
                "/draft/images/0/annotation/marks/0/kind",
                json!("unsupported-kind"),
            ),
            (
                "/draft/images/0/annotation/marks/0/points",
                json!({"kind":"contentRef",
                "bodyRef":"code-content:isolated-test-token","encoding":"json","bytes":24001,
                "characters":24001,"hash":"b".repeat(64),"records":500}),
            ),
            (
                "/draft/annotations/0/note",
                json!({"kind":"contentRef",
                "bodyRef":"code-content:isolated-test-note","encoding":"utf8","bytes":27,
                "characters":22,"hash":"c".repeat(64)}),
            ),
        ] {
            let mut malformed = output.clone();
            *malformed.pointer_mut(path).unwrap() = replacement;
            let shelf: CodeShelf = serde_json::from_value(malformed).unwrap();
            assert!(full_draft_from_shelf(expected.owner.clone(), &shelf).is_err(),
                "optional-null normalization must not invent required fields or resolve opaque content at {path}");
        }
    }
}

#[cfg(test)]
mod causal_history_cache_tests {
    use super::*;
    #[test]
    fn causal_guard_preserves_only_the_proven_task() {
        let mut cache=ChatCache::new("generation");
        cache.activate("fixture-history");let before=cache.begin_page(PageKind::Latest).unwrap();
        cache.activate("other");
        let history_epoch=cache.chats["fixture-history"].invalidation_epoch;
        let other_epoch=cache.chats["other"].invalidation_epoch;
        assert!(cache.apply_invalidation_with_unchanged_task("generation",&Invalidation{revision:Revision(4),changed_task_ids:vec![],resync:true},"fixture-history"));
        assert_eq!(cache.chats["fixture-history"].invalidation_epoch,history_epoch);
        assert_eq!(cache.chats["other"].invalidation_epoch,other_epoch+1);
        assert_eq!(before.invalidation_epoch,history_epoch);
        assert!(!cache.apply_invalidation_with_unchanged_task("foreign",&Invalidation{revision:Revision(5),changed_task_ids:vec![],resync:true},"fixture-history"));
    }
}
