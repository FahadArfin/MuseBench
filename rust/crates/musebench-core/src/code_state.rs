//! Native Code presentation state. The shared desktop host owns transport and persistence.
use crate::{code_protocol::*, protocol::Revision};
use std::collections::BTreeMap;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeTasksQuery {
    pub project_id: Option<String>,
    pub include_archived: bool,
}
#[derive(Debug, Clone)]
pub struct CodeTicket {
    pub id: String,
    pub generation: String,
    pub selection_epoch: u64,
    pub target: Option<Target>,
    pub method: CodeMethod,
    pub tasks_query: Option<CodeTasksQuery>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeFailure {
    Rejected,
    Conflict,
    Stale,
    Disconnected,
    Unknown,
}
#[derive(Debug, Clone)]
pub enum CodeEvent {
    Completed {
        ticket: CodeTicket,
        result: Result<Box<CodeResponse>, CodeFailure>,
    },
    Invalidated {
        generation: String,
        revision: Revision,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeStateError {
    Busy,
    Closing,
    StaleGeneration,
    StaleSelection,
    InvalidResponse,
    MissingTarget,
    DraftTooLarge,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptOutcome {
    Applied,
    Rejected,
    Unknown,
}
#[derive(Debug, Clone)]
pub struct CodeReceipt {
    pub id: String,
    pub method: CodeMethod,
    pub target: Option<Target>,
    pub outcome: ReceiptOutcome,
}
#[derive(Debug, Clone, Default)]
struct Draft {
    text: String,
    persisted: String,
}
pub struct CodeViewState {
    pub generation: String,
    pub selection_epoch: u64,
    pub selection: String,
    pub active: Option<Target>,
    pub revision: Revision,
    pub snapshot: Option<CodeSnapshot>,
    pub worktrees: Option<CodeWorktrees>,
    pub receipts: Vec<CodeReceipt>,
    pub include_archived: bool,
    pub tasks_query: Option<CodeTasksQuery>,
    pending: BTreeMap<String, CodeTicket>,
    drafts: BTreeMap<String, Draft>,
    closing: bool,
}
pub fn same_target(a: &Option<Target>, b: &Option<Target>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.project_id == b.project_id && a.task_id == b.task_id,
        (None, None) => true,
        _ => false,
    }
}
fn key(target: &Target) -> String {
    format!(
        "{}:{}:{}",
        target.project_id.len(),
        target.project_id,
        target.task_id.as_deref().unwrap_or("")
    )
}
impl CodeViewState {
    pub fn new(generation: String) -> Self {
        Self {
            generation,
            selection_epoch: 0,
            selection: String::new(),
            active: None,
            revision: Revision(0),
            snapshot: None,
            worktrees: None,
            receipts: vec![],
            include_archived: false,
            tasks_query: None,
            pending: BTreeMap::new(),
            drafts: BTreeMap::new(),
            closing: false,
        }
    }
    pub fn select(&mut self, target: Option<Target>) {
        if !same_target(&self.active, &target) {
            self.selection_epoch = self.selection_epoch.saturating_add(1);
            self.active = target;
            self.worktrees = None;
            self.tasks_query = None;
        }
    }
    pub fn selected_instructions(&self) -> Option<&str> {
        let project_id = &self.active.as_ref()?.project_id;
        let project = self
            .snapshot
            .as_ref()?
            .projects
            .items
            .iter()
            .find_map(|project| match project {
                CodeData::Inline(project) if &project.id == project_id => Some(project),
                _ => None,
            })?;
        match &project.instructions {
            None => Some(""),
            Some(CodeData::Inline(text)) => Some(text),
            Some(CodeData::Reference(_)) => None,
        }
    }
    fn desired_tasks_query(&self) -> Option<CodeTasksQuery> {
        Some(CodeTasksQuery {
            project_id: Some(self.active.as_ref()?.project_id.clone()),
            include_archived: self.include_archived,
        })
    }
    pub fn set_include_archived(&mut self, include: bool) {
        if include == self.include_archived || self.closing {
            return;
        }
        self.include_archived = include;
        self.selection_epoch = self.selection_epoch.saturating_add(1);
        self.tasks_query = None;
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.tasks = CodePage {
                items: vec![],
                next_cursor: None,
            };
        }
    }
    pub fn tasks_page_params(&self, next: bool) -> Option<CodeTasksPageParams> {
        let query = self.desired_tasks_query()?;
        let snapshot = self.snapshot.as_ref()?;
        let cursor = if next {
            if self.tasks_query.as_ref() != Some(&query) {
                return None;
            }
            Some(snapshot.tasks.next_cursor.clone()?)
        } else {
            None
        };
        Some(CodeTasksPageParams {
            cursor,
            page_size: Some(50),
            project_id: query.project_id,
            include_archived: query.include_archived,
        })
    }
    pub fn begin(&mut self, ticket: CodeTicket) -> Result<(), CodeStateError> {
        if self.closing {
            return Err(CodeStateError::Closing);
        }
        if ticket.generation != self.generation {
            return Err(CodeStateError::StaleGeneration);
        }
        if self.pending.len() >= 32 {
            return Err(CodeStateError::Busy);
        }
        if self.pending.contains_key(&ticket.id) {
            return Err(CodeStateError::InvalidResponse);
        }
        self.pending.insert(ticket.id.clone(), ticket);
        Ok(())
    }
    pub fn contains_pending(&self, id: &str) -> bool {
        self.pending.contains_key(id)
    }
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }
    pub fn busy(&self, target: &Option<Target>) -> bool {
        self.pending
            .values()
            .any(|p| p.method.is_mutation() && same_target(&p.target, target))
            || self
                .receipts
                .iter()
                .any(|r| r.outcome == ReceiptOutcome::Unknown && same_target(&r.target, target))
    }
    pub fn begin_close(&mut self) {
        self.closing = true;
    }
    /// Resume local editing after a refused close, retaining every draft and receipt.
    /// Unknown effects and admitted requests cannot be cancelled by this action.
    pub fn resume_close(&mut self) -> bool {
        if !self.closing || !self.pending.is_empty() || self.has_unknown() {
            return false;
        }
        self.closing = false;
        true
    }
    pub fn is_closing(&self) -> bool {
        self.closing
    }
    pub fn has_unknown(&self) -> bool {
        self.receipts
            .iter()
            .any(|r| r.outcome == ReceiptOutcome::Unknown)
    }
    pub fn can_close(&self) -> bool {
        self.closing && self.pending.is_empty() && !self.has_unknown() && !self.has_dirty_drafts()
    }
    pub fn set_draft(&mut self, text: String) -> Result<(), CodeStateError> {
        if self.closing {
            return Err(CodeStateError::Closing);
        }
        if text.len() > 16384 {
            return Err(CodeStateError::DraftTooLarge);
        }
        let target = self.active.as_ref().ok_or(CodeStateError::MissingTarget)?;
        if self.drafts.len() >= 100 && !self.drafts.contains_key(&key(target)) {
            return Err(CodeStateError::Busy);
        }
        self.drafts.entry(key(target)).or_default().text = text;
        Ok(())
    }
    pub fn load_draft(&mut self, target: &Target, text: String) {
        self.drafts.entry(key(target)).or_insert_with(|| Draft {
            text: text.clone(),
            persisted: text,
        });
    }
    pub fn draft(&self) -> &str {
        self.active
            .as_ref()
            .and_then(|t| self.drafts.get(&key(t)))
            .map_or("", |d| d.text.as_str())
    }
    pub fn confirm_draft(&mut self, target: &Target, text: &str) {
        if let Some(d) = self.drafts.get_mut(&key(target)) {
            d.persisted = text.into();
        }
    }
    pub fn has_dirty_drafts(&self) -> bool {
        self.drafts.values().any(|d| d.text != d.persisted)
    }
    pub fn apply(&mut self, event: CodeEvent) -> Result<(), CodeStateError> {
        match event {
            CodeEvent::Invalidated {
                generation,
                revision,
            } => {
                if generation != self.generation {
                    return Err(CodeStateError::StaleGeneration);
                }
                self.revision = self.revision.max(revision);
                Ok(())
            }
            CodeEvent::Completed { ticket, result } => {
                if ticket.generation != self.generation {
                    return Err(CodeStateError::StaleGeneration);
                }
                let pending = self
                    .pending
                    .get(&ticket.id)
                    .ok_or(CodeStateError::InvalidResponse)?;
                if pending.generation != ticket.generation
                    || pending.method != ticket.method
                    || pending.selection_epoch != ticket.selection_epoch
                    || !same_target(&pending.target, &ticket.target)
                    || pending.tasks_query != ticket.tasks_query
                {
                    return Err(CodeStateError::InvalidResponse);
                }
                // A malformed response never discharges the real pending receipt.
                if let Ok(response) = &result {
                    if response.generation != self.generation
                        || response.request_id != ticket.id
                        || response.method != ticket.method
                    {
                        return Err(CodeStateError::InvalidResponse);
                    }
                    if let Some(identity) = response
                        .result
                        .as_ref()
                        .and_then(CodeResult::mutation_identity)
                    {
                        if identity.operation_id != ticket.id
                            || identity.method != ticket.method
                            || !same_target(identity.target, &ticket.target)
                        {
                            return Err(CodeStateError::InvalidResponse);
                        }
                    }
                }
                self.pending.remove(&ticket.id);
                if ticket.method.is_mutation() {
                    let outcome = match &result {
                        Ok(response) => match response
                            .result
                            .as_ref()
                            .and_then(CodeResult::mutation_identity)
                        {
                            Some(identity) => match identity.outcome {
                                CodeOutcome::Applied => ReceiptOutcome::Applied,
                                CodeOutcome::Rejected => ReceiptOutcome::Rejected,
                                CodeOutcome::Unknown => ReceiptOutcome::Unknown,
                            },
                            None => {
                                if response.error.is_some() {
                                    ReceiptOutcome::Rejected
                                } else {
                                    ReceiptOutcome::Unknown
                                }
                            }
                        },
                        Err(CodeFailure::Unknown | CodeFailure::Disconnected) => {
                            ReceiptOutcome::Unknown
                        }
                        Err(_) => ReceiptOutcome::Rejected,
                    };
                    // Keep unknown receipts until explicitly reconciled by an owner; later snapshots are not receipts.
                    if self.receipts.len() >= 128 {
                        if let Some(index) = self
                            .receipts
                            .iter()
                            .position(|r| r.outcome != ReceiptOutcome::Unknown)
                        {
                            self.receipts.remove(index);
                        }
                    }
                    self.receipts.push(CodeReceipt {
                        id: ticket.id,
                        method: ticket.method,
                        target: ticket.target,
                        outcome,
                    });
                    return Ok(());
                }
                if ticket.selection_epoch != self.selection_epoch
                    || (!matches!(ticket.method, CodeMethod::CodeSnapshot)
                        && !same_target(&ticket.target, &self.active))
                {
                    return Err(CodeStateError::StaleSelection);
                }
                if ticket.method == CodeMethod::CodeTasksPage
                    && ticket.tasks_query != self.desired_tasks_query()
                {
                    return Err(CodeStateError::StaleSelection);
                }
                let Ok(response) = result else { return Ok(()) };
                match response.result {
                    Some(CodeResult::CodeSnapshot(CodeData::Inline(mut snapshot))) => {
                        if snapshot.revision < self.revision {
                            return Err(CodeStateError::StaleSelection);
                        }
                        self.revision = snapshot.revision;
                        self.selection = snapshot.selection.clone();
                        self.select(snapshot.active.clone());
                        if self.include_archived {
                            snapshot.tasks = CodePage {
                                items: vec![],
                                next_cursor: None,
                            };
                            self.tasks_query = None;
                        } else {
                            self.tasks_query = self.desired_tasks_query();
                        }
                        self.snapshot = Some(snapshot);
                    }
                    Some(CodeResult::CodeProjectsPage(CodeData::Inline(page))) => {
                        if let Some(snapshot) = &mut self.snapshot {
                            snapshot.projects = page;
                        }
                    }
                    Some(CodeResult::CodeTasksPage(CodeData::Inline(page))) => {
                        if let Some(snapshot) = &mut self.snapshot {
                            snapshot.tasks = page;
                        }
                        self.tasks_query = ticket.tasks_query;
                    }
                    Some(CodeResult::CodeWorktreesRead(CodeData::Inline(worktrees))) => {
                        self.worktrees = Some(worktrees)
                    }
                    _ => {}
                }
                Ok(())
            }
        }
    }
}
