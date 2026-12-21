//! Revision-bound Code presentation only. The source controller remains the sole authority.
use crate::{code_protocol::*, code_state::*};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};
#[derive(Clone)]
struct PendingReview {
    binding: Option<ReviewBinding>,
    invalidation_epoch: Arc<()>,
}
struct PackageCheck {
    id: String,
    revision: String,
    target: Target,
}
#[derive(Debug, Clone)]
pub struct ReviewBinding {
    pub target: Target,
    pub revision: String,
    pub path: Option<String>,
    pub before_hash: Option<String>,
    pub after_hash: Option<String>,
    pub checkpoint_id: Option<String>,
    pub run_id: Option<String>,
}
impl PartialEq for ReviewBinding {
    fn eq(&self, other: &Self) -> bool {
        same_target(&Some(self.target.clone()), &Some(other.target.clone()))
            && self.revision == other.revision
            && self.path == other.path
            && self.before_hash == other.before_hash
            && self.after_hash == other.after_hash
            && self.checkpoint_id == other.checkpoint_id
            && self.run_id == other.run_id
    }
}
impl Eq for ReviewBinding {}
pub enum CodeReviewEvent {
    Begin {
        ticket: CodeTicket,
        binding: Option<ReviewBinding>,
    },
    SelectSource(Option<ReviewBinding>),
    Service(CodeEvent),
}
#[derive(Debug, Clone, Default)]
pub struct ReviewEligibility {
    /// Displays controller acceptance only; this model never creates acceptance evidence.
    pub accepted: bool,
    pub current_check_passed: bool,
    pub preview_inspected: bool,
    pub plan_approved: bool,
}
pub struct CodeReviewState {
    pub transport: CodeViewState,
    pub summary: Option<CodeSummarySection>,
    pub review: Option<CodeReviewSection>,
    pub source: Option<ReviewBinding>,
    pub files: Option<CodeFileReview>,
    pub checkpoint: Option<CodeCheckpoint>,
    pub run: Option<CodeRunReview>,
    pub diff: Option<CodeSourceFile>,
    pub page: Option<CodeFilePage>,
    pub output: Option<CodeOutput>,
    pub actions: Option<CodeActions>,
    pub semantic: Option<CodeSemantic>,
    pub feedback: Option<CodeFeedback>,
    pub refresh_needed: bool,
    pub evidence_current: bool,
    pending: BTreeMap<String, PendingReview>,
    invalidation_epoch: Arc<()>,
    checkpoint_binding: Option<ReviewBinding>,
    package_checks: VecDeque<PackageCheck>,
}
impl CodeReviewState {
    pub fn new(generation: String) -> Self {
        Self {
            transport: CodeViewState::new(generation),
            summary: None,
            review: None,
            source: None,
            files: None,
            checkpoint: None,
            run: None,
            diff: None,
            page: None,
            output: None,
            actions: None,
            semantic: None,
            feedback: None,
            refresh_needed: false,
            evidence_current: false,
            pending: BTreeMap::new(),
            invalidation_epoch: Arc::new(()),
            checkpoint_binding: None,
            package_checks: VecDeque::new(),
        }
    }
    pub fn apply(&mut self, event: CodeReviewEvent) -> Result<(), CodeStateError> {
        match event {
            CodeReviewEvent::Begin { ticket, binding } => {
                if binding.as_ref().is_some_and(|b| {
                    !same_target(&Some(b.target.clone()), &ticket.target)
                        || self.source.as_ref() != Some(b)
                }) {
                    return Err(CodeStateError::StaleSelection);
                }
                self.transport.begin(ticket.clone())?;
                self.pending.insert(
                    ticket.id,
                    PendingReview {
                        binding,
                        invalidation_epoch: self.invalidation_epoch.clone(),
                    },
                );
                Ok(())
            }
            CodeReviewEvent::SelectSource(source) => {
                if self.transport.is_closing() {
                    return Err(CodeStateError::Closing);
                }
                if source
                    .as_ref()
                    .is_some_and(|b| !same_target(&Some(b.target.clone()), &self.transport.active))
                {
                    return Err(CodeStateError::StaleSelection);
                }
                if source != self.source {
                    self.diff = None;
                    self.page = None;
                    self.feedback = None;
                    self.semantic = None;
                    let keep_checkpoint = match (&source, &self.checkpoint_binding) {
                        (Some(a), Some(b)) => {
                            a.checkpoint_id == b.checkpoint_id
                                && a.revision == b.revision
                                && same_target(&Some(a.target.clone()), &Some(b.target.clone()))
                        }
                        _ => false,
                    };
                    if !keep_checkpoint {
                        self.checkpoint = None;
                        self.checkpoint_binding = None;
                    }
                }
                self.source = source;
                Ok(())
            }
            CodeReviewEvent::Service(CodeEvent::Invalidated {
                generation,
                revision,
            }) => {
                self.transport.apply(CodeEvent::Invalidated {
                    generation,
                    revision,
                })?;
                // Tokens distinguish every accepted invalidation, including
                // repeated revisions, without a wrapping numeric epoch. Only
                // the bounded pending requests retain older tokens.
                self.invalidation_epoch = Arc::new(());
                self.evidence_current = false;
                self.refresh_needed = true;
                Ok(())
            }
            CodeReviewEvent::Service(event @ CodeEvent::Completed { .. }) => {
                let CodeEvent::Completed { ticket, result } = &event else {
                    unreachable!()
                };
                let ticket = ticket.clone();
                let pending = self.pending.get(&ticket.id).cloned();
                let binding = pending.as_ref().and_then(|p| p.binding.clone());
                let payload = result.as_ref().ok().and_then(|r| r.result.clone());
                let before = self.transport.active.clone();
                let applied = self.transport.apply(event);
                if !self.transport.contains_pending(&ticket.id) {
                    self.pending.remove(&ticket.id);
                }
                applied?;
                if !same_target(&before, &self.transport.active) {
                    self.clear_selection();
                }
                if ticket.method.is_mutation() {
                    // CodeCheck deliberately omits the action discriminant. A
                    // script label can be an action name, so only exact native
                    // package-check admission receipts establish this provenance.
                    let package = match &payload {
                        Some(
                            CodeResult::CodeCheckRun(receipt)
                            | CodeResult::CodeValidationRun(receipt),
                        ) if matches!(receipt.outcome, CodeOutcome::Applied) => {
                            match (&receipt.target, &receipt.value) {
                                (Some(target), Some(CodeData::Inline(value)))
                                    if target.task_id.as_deref()
                                        == Some(value.task_id.as_str()) =>
                                {
                                    Some(PackageCheck {
                                        id: value.check_id.clone(),
                                        revision: value.revision.clone(),
                                        target: target.clone(),
                                    })
                                }
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    if let Some(package) = package {
                        if self.package_checks.len() == 128 {
                            self.package_checks.pop_front();
                        }
                        self.package_checks.push_back(package);
                    }
                    self.refresh_needed = true;
                    self.evidence_current = false;
                    // Receipt identity is retained by CodeViewState even after selection changes.
                    return Ok(());
                }
                // Transport validation above discharges the exact read first.
                // A section captured before invalidation cannot restore old
                // review evidence or overwrite a freshly read plan summary.
                if ticket.method == CodeMethod::CodeTaskRead
                    && pending.as_ref().is_none_or(|p| {
                        !Arc::ptr_eq(&p.invalidation_epoch, &self.invalidation_epoch)
                    })
                {
                    return Err(CodeStateError::StaleSelection);
                }
                if binding
                    .as_ref()
                    .is_some_and(|b| self.source.as_ref() != Some(b))
                {
                    return Err(CodeStateError::StaleSelection);
                }
                match payload {
                    Some(CodeResult::CodeTaskRead(CodeData::Inline(page))) => {
                        if !same_target(&Some(page.target), &self.transport.active) {
                            return Err(CodeStateError::StaleSelection);
                        }
                        for item in page.items {
                            if let CodeData::Inline(value) = item {
                                match value {
                                    CodeSectionValue::Summary(summary) => {
                                        self.summary = Some(*summary)
                                    }
                                    CodeSectionValue::Review(review) => {
                                        if self
                                            .review
                                            .as_ref()
                                            .is_some_and(|r| r.revision != review.revision)
                                        {
                                            self.source = None;
                                            self.diff = None;
                                            self.page = None;
                                            self.checkpoint = None;
                                            self.checkpoint_binding = None;
                                            self.feedback = None;
                                            self.semantic = None;
                                        }
                                        self.review = Some(*review);
                                        self.evidence_current = true;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    Some(CodeResult::CodeReviewFile(CodeData::Inline(files))) => {
                        if self
                            .transport
                            .active
                            .as_ref()
                            .and_then(|t| t.task_id.as_deref())
                            != Some(files.task_id.as_str())
                        {
                            return Err(CodeStateError::InvalidResponse);
                        }
                        self.files = Some(files);
                    }
                    Some(CodeResult::CodeReviewCheckpoint(CodeData::Inline(checkpoint))) => {
                        let b = binding.ok_or(CodeStateError::InvalidResponse)?;
                        if b.checkpoint_id.is_none() || b.revision != checkpoint.revision {
                            return Err(CodeStateError::StaleSelection);
                        }
                        self.checkpoint_binding = Some(b);
                        self.checkpoint = Some(checkpoint);
                    }
                    Some(CodeResult::CodeReviewRun(CodeData::Inline(run))) => {
                        if self
                            .transport
                            .active
                            .as_ref()
                            .and_then(|t| t.task_id.as_deref())
                            != Some(run.task_id.as_str())
                        {
                            return Err(CodeStateError::InvalidResponse);
                        }
                        self.run = Some(run);
                    }
                    Some(CodeResult::CodeReviewDiff(CodeData::Inline(diff))) => {
                        let b = binding.ok_or(CodeStateError::InvalidResponse)?;
                        if b.path.as_deref() != Some(diff.path.as_str())
                            || b.before_hash != diff.before_hash
                            || b.after_hash != diff.after_hash
                        {
                            return Err(CodeStateError::InvalidResponse);
                        }
                        self.diff = Some(diff);
                    }
                    Some(CodeResult::CodeReviewFilePage(CodeData::Inline(page))) => {
                        let b = binding.ok_or(CodeStateError::InvalidResponse)?;
                        if b.revision != page.revision
                            || b.path.as_deref() != Some(page.path.as_str())
                        {
                            return Err(CodeStateError::StaleSelection);
                        }
                        self.page = Some(page);
                    }
                    Some(CodeResult::CodeReviewFeedback(CodeData::Inline(feedback))) => {
                        self.feedback = Some(feedback)
                    }
                    Some(CodeResult::CodeOutputRead(CodeData::Inline(output))) => {
                        self.output = Some(output)
                    }
                    Some(CodeResult::CodeActionsRead(CodeData::Inline(actions))) => {
                        let target = Target {
                            project_id: actions.project_id.clone(),
                            task_id: Some(actions.task_id.clone()),
                        };
                        if !same_target(&Some(target), &self.transport.active) {
                            return Err(CodeStateError::InvalidResponse);
                        }
                        self.actions = Some(actions);
                    }
                    Some(CodeResult::CodeSourceNavigate(CodeData::Inline(semantic))) => {
                        self.semantic = Some(semantic)
                    }
                    _ => {}
                }
                Ok(())
            }
        }
    }
    fn clear_selection(&mut self) {
        self.summary = None;
        self.review = None;
        self.source = None;
        self.files = None;
        self.checkpoint = None;
        self.checkpoint_binding = None;
        self.run = None;
        self.diff = None;
        self.page = None;
        self.output = None;
        self.actions = None;
        self.semantic = None;
        self.feedback = None;
        self.evidence_current = false;
    }
    pub fn editable_plan(&self) -> Option<(String, Vec<String>)> {
        let summary = self.summary.as_ref()?;
        let CodeData::Inline(plan) = summary.plan.as_ref()? else {
            return None;
        };
        let CodeData::Inline(criteria) = summary.criteria.as_ref()? else {
            return None;
        };
        let criteria = criteria
            .iter()
            .map(|item| match item {
                CodeData::Inline(text) => Some(text.clone()),
                CodeData::Reference(_) => None,
            })
            .collect::<Option<Vec<_>>>()?;
        Some((plan.clone(), criteria))
    }
    pub fn validation_scripts(&self) -> Option<Vec<String>> {
        let target = self.transport.active.as_ref()?;
        let snapshot = self.transport.snapshot.as_ref()?;
        let project = snapshot.projects.items.iter().find_map(|item| match item {
            CodeData::Inline(project) if project.id == target.project_id => Some(project),
            _ => None,
        })?;
        match &project.validation_scripts {
            Some(CodeData::Inline(scripts)) => Some(scripts.clone()),
            Some(CodeData::Reference(_)) => None,
            None => Some(vec![]),
        }
    }
    pub fn eligibility(&self) -> ReviewEligibility {
        let Some(r) = self.review.as_ref().filter(|_| self.evidence_current) else {
            return ReviewEligibility::default();
        };
        ReviewEligibility {
            accepted: r.accepted_revision.as_ref() == Some(&r.revision),
            current_check_passed: r.check.as_ref().is_some_and(|c| {
                c.status == "passed"
                    && c.revision == r.revision
                    && c.exit_code == Some(0)
                    && c.script.as_ref().is_some_and(|script| !script.is_empty())
                    && self.package_checks.iter().any(|proof| {
                        proof.id == c.id
                            && proof.revision == r.revision
                            && same_target(&Some(proof.target.clone()), &self.transport.active)
                    })
            }),
            preview_inspected: r.preview_revision.as_ref() == Some(&r.revision),
            plan_approved: r.plan_approved,
        }
    }
    pub fn restorable_paths(&self) -> Vec<String> {
        let (Some(source), Some(binding), Some(checkpoint)) =
            (&self.source, &self.checkpoint_binding, &self.checkpoint)
        else {
            return vec![];
        };
        if source.revision != binding.revision
            || source.checkpoint_id != binding.checkpoint_id
            || !same_target(&Some(source.target.clone()), &self.transport.active)
        {
            return vec![];
        }
        match &checkpoint.files {
            CodeData::Inline(files) => files
                .iter()
                .filter(|f| {
                    f.restorable == Some(true) && f.binary != Some(true) && f.omitted != Some(true)
                })
                .map(|f| f.path.clone())
                .collect(),
            CodeData::Reference(_) => vec![],
        }
    }
    pub fn restore_operation(&self, paths: Vec<String>) -> Result<CodeOperation, CodeStateError> {
        if self.transport.is_closing() {
            return Err(CodeStateError::Closing);
        }
        let binding = self
            .checkpoint_binding
            .as_ref()
            .ok_or(CodeStateError::MissingTarget)?;
        let allowed = self.restorable_paths();
        if paths.is_empty()
            || paths.len() > 100
            || paths.iter().any(|p| !allowed.contains(p))
            || paths.iter().collect::<BTreeSet<_>>().len() != paths.len()
        {
            return Err(CodeStateError::InvalidResponse);
        }
        Ok(CodeOperation::CodeCheckpointRestore(
            CodeCheckpointRestoreParams {
                target: binding.target.clone(),
                expected: CodeProjectCreateParamsExpected {
                    selection: self.transport.selection.clone(),
                },
                task_id: binding
                    .target
                    .task_id
                    .clone()
                    .ok_or(CodeStateError::MissingTarget)?,
                id: binding
                    .checkpoint_id
                    .clone()
                    .ok_or(CodeStateError::MissingTarget)?,
                revision: binding.revision.clone(),
                paths,
            },
        ))
    }
    pub fn file_page_operation(
        &self,
        cursor: Option<String>,
    ) -> Result<CodeOperation, CodeStateError> {
        let b = self.source.as_ref().ok_or(CodeStateError::MissingTarget)?;
        self.file_page_operation_for(b, cursor)
    }
    /// Build a captured page request before replacing the admitted source.
    pub fn file_page_operation_for(
        &self,
        b: &ReviewBinding,
        cursor: Option<String>,
    ) -> Result<CodeOperation, CodeStateError> {
        if b.checkpoint_id.is_some()
            || !same_target(&Some(b.target.clone()), &self.transport.active)
        {
            return Err(CodeStateError::StaleSelection);
        }
        Ok(CodeOperation::CodeReviewFilePage(
            CodeReviewFilePageParams {
                task_id: b
                    .target
                    .task_id
                    .clone()
                    .ok_or(CodeStateError::MissingTarget)?,
                scope: if b.run_id.is_some() {
                    CodeReviewFilePageParamsScope::Run
                } else {
                    CodeReviewFilePageParamsScope::All
                },
                run_id: b.run_id.clone(),
                checkpoint_id: None,
                path: b.path.clone().ok_or(CodeStateError::MissingTarget)?,
                revision: b.revision.clone(),
                cursor,
                limit: Some(50),
            },
        ))
    }
}
pub fn inline_list<T>(value: &CodeList<T>) -> &[T] {
    match value {
        CodeData::Inline(items) => items,
        CodeData::Reference(_) => &[],
    }
}
pub fn text(value: &CodeText) -> String {
    match value {
        CodeData::Inline(text) => text.clone(),
        CodeData::Reference(r) => format!(
            "Retained content ({} bytes); bounded content reader required.",
            r.bytes
        ),
    }
}
