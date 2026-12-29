//! Bounded Code input observation; runtime owner registration remains separate.
use crate::continuation_measurement_contract::{
    MeasurementAction, MeasurementError, ValidatedMeasurementPlan,
};
use crate::continuation_measurement_ledger::{InputRequest, ViewIdentity};
use musebench_core::{
    code_protocol::*,
    code_state::{same_target, CodeTicket},
};
type Result<T> = std::result::Result<T, MeasurementError>;
pub const STARTUP_INPUT: &str = "Continuation startup 🧭";

// Fixed diagnostic vocabulary only. Never forward arbitrary source messages,
// draft text, owner IDs, paths or hashes into the measurement failure receipt.
pub(crate) fn draft_failure_diagnostic(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "autosave Applied composer tracking failed" | "save Applied composer tracking failed" => "draft-applied-composer",
        "admitted autosave composer tracking failed" | "admitted autosave ticket disappeared" | "autosave admission failed" => "draft-save-admission",
        "save Applied evidence missing" | "save Applied draft missing" | "save Applied receipt mismatch" => "draft-applied-receipt",
        "autosave response state stale generation" | "save response state stale generation" => "draft-response-generation",
        "autosave response state stale selection" | "save response state stale selection" => "draft-response-selection",
        "autosave response state invalid" | "save response state invalid" => "draft-response-invalid",
        "autosave response state tracking failed" | "save response state tracking failed" => "draft-response-state",
        "save source request rejected" => "draft-source-rejected",
        "save source request conflict" => "draft-source-conflict",
        "save source request stale" => "draft-source-stale",
        "save source request disconnected" => "draft-source-disconnected",
        "save source request unknown" => "draft-source-unknown",
        "save source returned invalid" => "draft-source-invalid",
        "save source returned unavailable" => "draft-source-unavailable",
        "save source returned denied" => "draft-source-denied",
        "save source returned capacity" => "draft-source-capacity",
        "save source request failed" | "save source returned an error" => "draft-source-response",
        "save causal read admission mismatch" => "draft-read-admission",
        "save read metadata missing" => "draft-read-metadata",
        "save readback draft missing" | "save causal readback mismatch" => "draft-readback",
        "save request projection" | "save source annotations absent" | "save source projection" | "save source owner" | "save source incomplete or unsupported" => "draft-projection",
        "typed save serialization" | "typed save capacity" => "draft-serialization",
        "save request without arm" | "save frozen request mismatch" | "save admitted ticket mismatch" | "autosave input without arm" => "draft-frozen-request",
        "input clock regressed" | "save clock regressed" | "autosave clock overflow" | "save clock overflow" => "draft-clock",
        "input event serial replay" => "draft-input-replay",
        "input owner invalidated" => "draft-input-invalidated",
        "invalid save paint bounds" => "draft-paint",
        "Code draft action mismatch" | "Code save action mismatch" => "draft-action-identity",
        "source identity/revision stale" | "input source baseline stale" => "ledger-source-revision",
        "application layout epoch not fresh" | "input update layout not after arm" | "input arm layout stale" => "ledger-input-layout",
        "input handler action/view/source/serial mismatch" | "input completion identity/revision/layout mismatch" => "ledger-input-identity",
        "input handler has no current arm" | "input action missing fresh handler" | "input action handler pending" | "matching focused native input handler absent" | "input serial reused" => "ledger-input-observation",
        "observation sequence mismatch" | "invalid or replayed observation identity" | "owner evidence commit mismatch" => "ledger-observation-sequence",
        "phase/owner/plan/session binding mismatch" | "invalid view identity/epoch" | "view epoch regressed" => "ledger-owner",
        "owner evidence budget exhausted" | "leaf event budget exhausted" | "owner evidence too large" | "owner evidence overflow" | "observation sequence exhausted" => "ledger-evidence-budget",
        _ => return None,
    })
}

/// Result of a real bounded history-page application and subsequent visible
/// native container paint. The source checkpoint remains a separate gate.
#[derive(Clone)]
pub(crate) struct CodeHistoryFacts {
    pub(crate) action_id: String,
    pub(crate) owner: CodeInputOwner,
    pub(crate) ticket: CodeTicket,
    pub(crate) baseline_revision: u64,
    pub(crate) revision: u64,
    pub(crate) before_first: String,
    pub(crate) after_first: String,
    pub(crate) removed_sha256: String,
    pub(crate) added_sha256: String,
    pub(crate) anchor_id: String,
    pub(crate) anchor_offset_milli_px: i64,
    pub(crate) layout_epoch: u64,
    pub(crate) removed_count: usize,
    pub(crate) added_count: usize,
    pub(crate) loaded_count: usize,
    pub(crate) total: u64,
}

/// Private owner facts only. These types neither authenticate a source nor
/// construct a phase Observation; the registered root sequencer remains absent.
pub(crate) struct CodeSaveAttachment {
    pub(crate) plan: ValidatedMeasurementPlan,
    pub(crate) owner: CodeInputOwner,
    pub(crate) targets: [Target; 5],
    pub(crate) clock: CodeInputClock,
    pub(crate) origin_ms: u64,
}
#[derive(Clone)]
pub(crate) struct CodeSaveAdmissionFacts {
    pub(crate) action_id: String,
    pub(crate) owner: CodeInputOwner,
    pub(crate) ticket: CodeTicket,
    pub(crate) request: CodeDraftSaveParams,
    pub(crate) baseline_revision: u64,
    pub(crate) layout_floor: u64,
    pub(crate) deadline_ms: u64,
}
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct CodeSaveReadParent {
    pub(crate) ticket_id: String,
    pub(crate) typed_sha256: String,
}
#[derive(Clone)]
pub(crate) struct CodeSavePersistenceFacts {
    pub(crate) admission: CodeSaveAdmissionFacts,
    pub(crate) applied: MutationReceipt<CodeDraftSaveEvidence>,
    pub(crate) applied_typed_sha256: String,
    pub(crate) read_ticket: CodeTicket,
    pub(crate) read_serial: u64,
    pub(crate) read_parent_ticket_id: String,
    pub(crate) read_parent_typed_sha256: String,
    pub(crate) shelf: CodeShelf,
    pub(crate) shelf_typed_sha256: String,
    pub(crate) layout_epoch: u64,
}
struct SaveArm {
    action: MeasurementAction,
    baseline: u64,
    layout_floor: u64,
    deadline: u64,
    frozen: Option<(CodeDraftSaveParams, serde_json::Value)>,
    autosave: bool,
}
/// One explicitly classified save, its actual Applied receipt, one newly
/// admitted causal shelf read and one later application container paint.
/// Explicit saves permit equal revision; canonical autosaves require advance.
/// Classification is frozen at arm; all failures are sticky and never resend.
pub(crate) struct CodeSaveMeasurement {
    attachment: CodeSaveAttachment,
    target: Target,
    last_time: u64,
    arm: Option<SaveArm>,
    admission: Option<CodeSaveAdmissionFacts>,
    applied: Option<(MutationReceipt<CodeDraftSaveEvidence>, String)>,
    read: Option<(CodeTicket, u64, CodeSaveReadParent)>,
    shelf: Option<(CodeShelf, String, u64)>,
    layout: Option<u64>,
    taken: bool,
    failure: Option<&'static str>,
}
fn bounded_identity(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}
fn typed_digest<T: serde::Serialize>(value: &T) -> Result<String> {
    let bytes =
        serde_json::to_vec(value).map_err(|_| MeasurementError("typed save serialization"))?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(MeasurementError("typed save capacity"));
    }
    Ok(crate::continuation_measurement_contract::digest(&bytes))
}
fn request_projection(request: &CodeDraftSaveParams) -> Result<serde_json::Value> {
    // The request DTO is the lossless common representation. Revision and the
    // source-only updatedAt do not participate in this content projection.
    let mut value =
        serde_json::to_value(request).map_err(|_| MeasurementError("save request projection"))?;
    value
        .as_object_mut()
        .ok_or(MeasurementError("save request projection"))?
        .remove("expectedDraftRevision");
    typed_digest(&value)?;
    Ok(value)
}
fn source_projection(owner: &Target, draft: &CodeDraft) -> Result<serde_json::Value> {
    // rust-code-projection.mjs emits concrete arrays (including annotations).
    // Missing annotations are therefore rejected, rather than guessed empty.
    if draft.annotations.is_none() {
        return Err(MeasurementError("save source annotations absent"));
    }
    let mut value =
        serde_json::to_value(draft).map_err(|_| MeasurementError("save source projection"))?;
    // Output DTO Option fields serialize as null while request DTO Option fields
    // omit None. Decode through the exact request schema after omitting only
    // these typed optional nulls. Required nulls and unresolved CodeData refs
    // still fail the concrete String/Vec/number/enum request decoder.
    fn omit_optional_nulls(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(fields) => {
                fields.retain(|_, value| !value.is_null());
                fields.values_mut().for_each(omit_optional_nulls);
            }
            serde_json::Value::Array(rows) => rows.iter_mut().for_each(omit_optional_nulls),
            _ => {}
        }
    }
    omit_optional_nulls(&mut value);
    let fields = value
        .as_object_mut()
        .ok_or(MeasurementError("save source projection"))?;
    fields.remove("updatedAt");
    fields.insert(
        "owner".into(),
        serde_json::to_value(owner).map_err(|_| MeasurementError("save source owner"))?,
    );
    fields.insert("expectedDraftRevision".into(), serde_json::json!("0"));
    let normalized: CodeDraftSaveParams = serde_json::from_value(value)
        .map_err(|_| MeasurementError("save source incomplete or unsupported"))?;
    request_projection(&normalized)
}
impl CodeSaveMeasurement {
    #[cfg(test)]
    pub(crate) fn task2b_diagnostic(&self) -> serde_json::Value {
        serde_json::json!({
            "failure": self.failure, "now": self.attachment.clock.elapsed_ms(), "lastTime": self.last_time,
            "arm": self.arm.as_ref().map(|a| serde_json::json!({"action":a.action.id,
                "baseline":a.baseline,"layoutFloor":a.layout_floor,"deadline":a.deadline,"frozen":a.frozen.is_some()})),
            "save": self.admission.as_ref().map(|a| &a.ticket.id),
            "applied": self.applied.as_ref().map(|(r, h)| serde_json::json!({"ticket":r.operation_id,"hash":h})),
            "read": self.read.as_ref().map(|(t,s,p)| serde_json::json!({"ticket":t.id,"serial":s,"parent":p.ticket_id})),
            "shelf": self.shelf.as_ref().map(|(s,_,floor)| serde_json::json!({"revision":s.draft_revision.0,"layoutFloor":floor})),
            "layout": self.layout, "taken":self.taken
        })
    }
    pub(crate) fn new(attachment: CodeSaveAttachment, target: Target) -> Result<Self> {
        let owner = &attachment.owner;
        let targets: std::collections::BTreeSet<_> = attachment
            .targets
            .iter()
            .map(|t| (t.project_id.clone(), t.task_id.clone()))
            .collect();
        if !bounded_identity(&owner.id, 128)
            || !bounded_identity(&owner.generation, 128)
            || !bounded_identity(&owner.view.id, 128)
            || !bounded_identity(&owner.source_id, 128)
            || targets.len() != 5
            || attachment.targets.iter().any(|t| {
                !bounded_identity(&t.project_id, 200)
                    || t.task_id
                        .as_ref()
                        .is_none_or(|id| !bounded_identity(id, 200))
            })
            || !attachment
                .targets
                .iter()
                .any(|t| same_target(&Some(t.clone()), &Some(target.clone())))
        {
            return Err(MeasurementError("invalid save attachment"));
        }
        let now = attachment.clock.elapsed_ms();
        Ok(Self {
            attachment,
            target,
            last_time: now,
            arm: None,
            admission: None,
            applied: None,
            read: None,
            shelf: None,
            layout: None,
            taken: false,
            failure: None,
        })
    }
    pub(crate) fn fail<T>(&mut self, reason: &'static str) -> Result<T> {
        if self.failure.is_none() {
            // Capture gates before sticky failure retires their evidence. These
            // scalars describe progress; they never substitute for any gate.
            eprintln!("measurement-draft-persistence: failure={} armed={} frozen={} admitted={} applied={} read={} shelf={} painted={} taken={} baseline={:?} readback_revision={:?}",
                draft_failure_diagnostic(reason).unwrap_or("unclassified"), self.arm.is_some(),
                self.arm.as_ref().is_some_and(|a|a.frozen.is_some()), self.admission.is_some(),
                self.applied.is_some(), self.read.is_some(), self.shelf.is_some(), self.layout.is_some(), self.taken,
                self.arm.as_ref().map(|a|a.baseline), self.shelf.as_ref().map(|(s,_,_)|s.draft_revision.0));
        }
        let reason = *self.failure.get_or_insert(reason);
        self.applied = None;
        self.read = None;
        self.shelf = None;
        self.layout = None;
        Err(MeasurementError(reason))
    }
    pub(crate) fn check(&mut self) -> Result<()> {
        if let Some(reason) = self.failure {
            return Err(MeasurementError(reason));
        }
        let now = self.attachment.clock.elapsed_ms();
        if now < self.last_time {
            return self.fail("save clock regressed");
        }
        self.last_time = now;
        if !self.taken && self.arm.as_ref().is_some_and(|arm| now > arm.deadline) {
            return self.fail("save deadline elapsed");
        }
        Ok(())
    }
    pub(crate) fn validate_current(
        &mut self,
        owner: (&str, u64),
        target: Option<Target>,
        open: bool,
        current: Option<&CodeDraftSaveParams>,
        buffer: Option<&str>,
        current_shelf_serial: Option<u64>,
    ) -> Result<()> {
        let (generation, epoch) = owner;
        self.check()?;
        if generation != self.attachment.owner.generation
            || epoch != self.attachment.owner.selection_epoch
            || !same_target(&Some(self.target.clone()), &target)
            || !open
        {
            return self.fail("save owner or lifecycle changed");
        }
        if let Some((frozen, projection)) = self.arm.as_ref().and_then(|arm| arm.frozen.as_ref()) {
            if current
                .is_none_or(|value| request_projection(value).ok().as_ref() != Some(projection))
                || buffer != Some(frozen.text.as_str())
            {
                return self.fail("save current payload changed");
            }
        }
        if !self.taken
            && self
                .read
                .as_ref()
                .is_some_and(|(_, serial, _)| Some(*serial) != current_shelf_serial)
        {
            return self.fail("save shelf serial superseded");
        }
        Ok(())
    }
    pub(crate) fn arm(
        &mut self,
        action: &MeasurementAction,
        baseline: u64,
        layout_floor: u64,
    ) -> Result<()> {
        self.arm_kind(action, baseline, layout_floor, false)
    }
    fn arm_kind(
        &mut self,
        action: &MeasurementAction,
        baseline: u64,
        layout_floor: u64,
        autosave: bool,
    ) -> Result<()> {
        self.check()?;
        let start = self
            .attachment
            .origin_ms
            .checked_add(action.at_ms)
            .ok_or(MeasurementError("save clock overflow"))?;
        let deadline = self
            .attachment
            .origin_ms
            .checked_add(action.deadline_ms)
            .ok_or(MeasurementError("save clock overflow"))?;
        let valid_operation = if autosave {
            matches!(
                action.operation,
                crate::continuation_measurement_contract::MeasurementOperation::CodeDraft(_)
            ) && same_target(
                &Some(self.target.clone()),
                &Some(self.attachment.targets[action.cycle as usize % 5].clone()),
            )
        } else {
            action.operation
                == crate::continuation_measurement_contract::MeasurementOperation::CodeSave
        };
        if self.arm.is_some()
            || !self.attachment.plan.actions().contains(action)
            || !valid_operation
            || self.last_time < start
            || self.last_time > deadline
            || layout_floor == 0
        {
            return Err(MeasurementError("invalid canonical save arm"));
        }
        self.arm = Some(SaveArm {
            action: action.clone(),
            baseline,
            layout_floor,
            deadline,
            frozen: None,
            autosave,
        });
        Ok(())
    }
    pub(crate) fn awaiting_admission(&self) -> bool {
        self.arm.is_some() && self.admission.is_none() && self.failure.is_none()
    }
    pub(crate) fn freeze_request(&mut self, request: CodeDraftSaveParams) -> Result<()> {
        self.check()?;
        let projection = request_projection(&request)?;
        let Some(arm) = self.arm.as_ref() else {
            return self.fail("save request without arm");
        };
        let expected_text =
            self.attachment
                .plan
                .actions()
                .iter()
                .find(|a| {
                    a.cycle == arm.action.cycle
                        && matches!(a.operation,
                crate::continuation_measurement_contract::MeasurementOperation::CodeDraft(_))
                })
                .and_then(|a| a.operation.input_text());
        if arm.frozen.is_some()
            || self.admission.is_some()
            || request.expected_draft_revision.0 != arm.baseline
            || !same_target(&Some(request.owner.clone()), &Some(self.target.clone()))
            || expected_text != Some(request.text.as_str())
        {
            return self.fail("save frozen request mismatch");
        }
        self.arm.as_mut().unwrap().frozen = Some((request, projection));
        Ok(())
    }
    fn ticket_matches(&self, ticket: &CodeTicket, method: CodeMethod) -> bool {
        bounded_identity(&ticket.id, 200)
            && ticket.method == method
            && ticket.generation == self.attachment.owner.generation
            && ticket.selection_epoch == self.attachment.owner.selection_epoch
            && same_target(&ticket.target, &Some(self.target.clone()))
    }
    pub(crate) fn admit_save(&mut self, ticket: CodeTicket) -> Result<()> {
        self.check()?;
        if !self.ticket_matches(&ticket, CodeMethod::CodeDraftSave)
            || self.admission.is_some()
            || self
                .arm
                .as_ref()
                .and_then(|arm| arm.frozen.as_ref())
                .is_none()
        {
            return self.fail("save admitted ticket mismatch");
        }
        let arm = self.arm.as_ref().unwrap();
        self.admission = Some(CodeSaveAdmissionFacts {
            action_id: arm.action.id.clone(),
            owner: self.attachment.owner.clone(),
            ticket,
            request: arm.frozen.as_ref().unwrap().0.clone(),
            baseline_revision: arm.baseline,
            layout_floor: arm.layout_floor,
            deadline_ms: arm.deadline,
        });
        Ok(())
    }
    pub(crate) fn admission(&self) -> Option<CodeSaveAdmissionFacts> {
        if self.failure.is_some() {
            None
        } else {
            self.admission.clone()
        }
    }
    pub(crate) fn owns(&self, ticket: &CodeTicket) -> bool {
        self.admission
            .as_ref()
            .is_some_and(|a| a.ticket.id == ticket.id)
            || self
                .read
                .as_ref()
                .is_some_and(|(t, _, _)| t.id == ticket.id)
    }
    pub(crate) fn applied(
        &mut self,
        ticket: &CodeTicket,
        receipt: &MutationReceipt<CodeDraftSaveEvidence>,
    ) -> Result<bool> {
        if !self
            .admission
            .as_ref()
            .is_some_and(|a| a.ticket.id == ticket.id)
        {
            return Ok(false);
        }
        self.check()?;
        let Some(CodeData::Inline(value)) = &receipt.value else {
            return self.fail("save Applied evidence missing");
        };
        let Some(draft) = &value.draft else {
            return self.fail("save Applied draft missing");
        };
        let projection = match source_projection(&value.owner, draft) {
            Ok(value) => value,
            Err(error) => return self.fail(error.0),
        };
        if self.applied.is_some()
            || !self.ticket_matches(ticket, CodeMethod::CodeDraftSave)
            || receipt.operation_id != ticket.id
            || receipt.method != ticket.method
            || !matches!(receipt.outcome, CodeOutcome::Applied)
            || receipt.error.is_some()
            || !same_target(&receipt.target, &ticket.target)
            || projection != self.arm.as_ref().unwrap().frozen.as_ref().unwrap().1
        {
            return self.fail("save Applied receipt mismatch");
        }
        let hash = match typed_digest(receipt) {
            Ok(value) => value,
            Err(error) => return self.fail(error.0),
        };
        self.applied = Some((receipt.clone(), hash));
        Ok(true)
    }
    pub(crate) fn awaiting_causal_read(&self) -> bool {
        self.admission.is_some() && !self.taken && self.read.is_none() && self.failure.is_none()
    }
    pub(crate) fn waiting_read(&self) -> Option<(Target, CodeSaveReadParent)> {
        if self.failure.is_some() || self.taken || self.read.is_some() {
            return None;
        }
        self.applied.as_ref().map(|(_, hash)| {
            (
                self.target.clone(),
                CodeSaveReadParent {
                    ticket_id: self.admission.as_ref().unwrap().ticket.id.clone(),
                    typed_sha256: hash.clone(),
                },
            )
        })
    }
    pub(crate) fn admit_read(
        &mut self,
        ticket: CodeTicket,
        serial: u64,
        parent: CodeSaveReadParent,
    ) -> Result<()> {
        self.check()?;
        let expected = self.waiting_read();
        if !self.ticket_matches(&ticket, CodeMethod::CodePromptsRead)
            || serial == 0
            || expected.as_ref().map(|(_, p)| p) != Some(&parent)
            || ticket.id == parent.ticket_id
        {
            return self.fail("save causal read admission mismatch");
        }
        self.read = Some((ticket, serial, parent));
        Ok(())
    }
    pub(crate) fn shelf(
        &mut self,
        ticket: &CodeTicket,
        serial: u64,
        parent: Option<&CodeSaveReadParent>,
        shelf: &CodeShelf,
        layout_floor: u64,
    ) -> Result<()> {
        if !self
            .read
            .as_ref()
            .is_some_and(|(read, _, _)| read.id == ticket.id)
        {
            return Ok(());
        }
        self.check()?;
        let Some(draft) = &shelf.draft else {
            return self.fail("save readback draft missing");
        };
        let projection = match source_projection(&self.target, draft) {
            Ok(v) => v,
            Err(e) => return self.fail(e.0),
        };
        let (_, admitted_serial, admitted_parent) = self.read.as_ref().unwrap();
        if self.shelf.is_some()
            || !self.ticket_matches(ticket, CodeMethod::CodePromptsRead)
            || serial != *admitted_serial
            || parent != Some(admitted_parent)
            || shelf.draft_revision.0 < self.arm.as_ref().unwrap().baseline
            || self
                .arm
                .as_ref()
                .is_some_and(|a| a.autosave && shelf.draft_revision.0 <= a.baseline)
            || projection != self.arm.as_ref().unwrap().frozen.as_ref().unwrap().1
        {
            return self.fail("save causal readback mismatch");
        }
        let hash = match typed_digest(shelf) {
            Ok(v) => v,
            Err(e) => return self.fail(e.0),
        };
        self.shelf = Some((shelf.clone(), hash, layout_floor));
        Ok(())
    }
    pub(crate) fn paint_binding(&self) -> Option<(String, String)> {
        if self.failure.is_some() || self.taken || self.shelf.is_none() {
            return None;
        }
        Some((
            self.admission.as_ref()?.ticket.id.clone(),
            self.read.as_ref()?.0.id.clone(),
        ))
    }
    pub(crate) fn observe_paint(
        &mut self,
        binding: &(String, String),
        layout_epoch: u64,
        child: [f32; 4],
        viewport: [f32; 4],
        mask: [f32; 4],
        visible: bool,
    ) -> Result<()> {
        self.check()?;
        if self.paint_binding().as_ref() != Some(binding) {
            return Ok(());
        }
        let mut left = f32::NEG_INFINITY;
        let mut top = f32::NEG_INFINITY;
        let mut right = f32::INFINITY;
        let mut bottom = f32::INFINITY;
        for bounds in [child, viewport, mask] {
            if bounds.iter().any(|value| !value.is_finite()) {
                return self.fail("invalid save paint bounds");
            }
            left = left.max(bounds[0]);
            top = top.max(bounds[1]);
            right = right.min(bounds[0] + bounds[2]);
            bottom = bottom.min(bounds[1] + bounds[3]);
        }
        if visible
            && child[2] >= 16.
            && child[3] >= 16.
            && right > left
            && bottom > top
            && right.is_finite()
            && bottom.is_finite()
            && layout_epoch > self.arm.as_ref().unwrap().layout_floor
            && layout_epoch > self.shelf.as_ref().unwrap().2
        {
            self.layout = Some(layout_epoch);
        }
        Ok(())
    }
    pub(crate) fn take(&mut self) -> Result<Option<CodeSavePersistenceFacts>> {
        self.check()?;
        if self.taken || self.layout.is_none() || self.shelf.is_none() {
            return Ok(None);
        }
        let admission = self.admission.clone().unwrap();
        let (applied, applied_typed_sha256) = self.applied.clone().unwrap();
        let (read_ticket, read_serial, parent) = self.read.clone().unwrap();
        let (shelf, shelf_typed_sha256, _) = self.shelf.clone().unwrap();
        self.taken = true;
        Ok(Some(CodeSavePersistenceFacts {
            admission,
            applied,
            applied_typed_sha256,
            read_ticket,
            read_serial,
            read_parent_ticket_id: parent.ticket_id,
            read_parent_typed_sha256: parent.typed_sha256,
            shelf,
            shelf_typed_sha256,
            layout_epoch: self.layout.unwrap(),
        }))
    }
}

#[cfg(test)]
mod draft_diagnostic_tests {
    use super::draft_failure_diagnostic;

    #[test]
    fn persistence_failure_categories_are_distinct_and_closed() {
        let cases = [
            ("autosave Applied composer tracking failed", "draft-applied-composer"),
            ("save Applied receipt mismatch", "draft-applied-receipt"),
            ("save causal read admission mismatch", "draft-read-admission"),
            ("save causal readback mismatch", "draft-readback"),
            ("autosave response state stale selection", "draft-response-selection"),
            ("save source request conflict", "draft-source-conflict"),
            ("save source incomplete or unsupported", "draft-projection"),
            ("input event serial replay", "draft-input-replay"),
            ("input completion identity/revision/layout mismatch", "ledger-input-identity"),
            ("observation sequence mismatch", "ledger-observation-sequence"),
        ];
        for (reason, expected) in cases { assert_eq!(draft_failure_diagnostic(reason), Some(expected)); }
        assert_eq!(draft_failure_diagnostic("private draft text or source path"), None);
        assert_eq!(draft_failure_diagnostic("save source request conflict: private detail"), None);
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeInputOwner {
    pub id: String,
    pub generation: String,
    pub view: ViewIdentity,
    pub source_id: String,
    pub selection_epoch: u64,
}
#[derive(Clone, Debug)]
pub struct CodeInputContext {
    pub owner: CodeInputOwner,
    pub window_active: bool,
    pub window_visible: bool,
    pub focused: bool,
    pub enabled: bool,
    pub shelf_loaded: bool,
    pub composing: bool,
    pub closing: bool,
    pub has_error: bool,
}
#[derive(Clone, Debug)]
pub struct CodeEditSnapshot {
    pub context: CodeInputContext,
    pub event_serial: u64,
    pub text: String,
    pub elapsed_ms: u64,
}
#[derive(Clone, Debug)]
pub struct CodeLayoutSnapshot {
    pub context: CodeInputContext,
    pub event_serial: u64,
    pub render_event_serial: u64,
    pub capture_serial: u64,
    pub render_arm_serial: u64,
    pub engine_sha256: String,
    pub model_sha256: String,
    pub layout_epoch: u64,
    pub elapsed_ms: u64,
    pub child_bounds: [f32; 4],
    pub viewport_bounds: [f32; 4],
    pub mask_bounds: [f32; 4],
}
#[derive(Clone, Debug, PartialEq)]
pub struct CodeInputEvidence {
    pub action_id: String,
    pub owner: CodeInputOwner,
    pub baseline_revision: u64,
    pub input_serial: u64,
    pub event_serial: u64,
    pub text_sha256: String,
    pub handler_elapsed_ms: u64,
    pub update_elapsed_ms: u64,
    pub layout_epoch: u64,
    pub visible_bounds: [f32; 4],
}

// A startup proof is constructed only by the checked input state below.
// It carries local in-process input facts, never authenticated Node authority.
pub(crate) struct CodeStartupProof { evidence: CodeInputEvidence, origin: std::time::Instant }
impl CodeStartupProof {
    pub(crate) fn evidence(&self) -> &CodeInputEvidence { &self.evidence }
    pub(crate) fn origin(&self) -> std::time::Instant { self.origin }
}
// Opaque current-data recheck for the exact previously captured proof.
pub(crate) struct CodeStartupContinuity { origin: std::time::Instant, owner: CodeInputOwner, input_serial: u64, event_serial: u64 }
impl CodeStartupContinuity {
    pub(crate) fn matches(&self, proof: &CodeStartupProof) -> bool {
        self.origin == proof.origin && self.owner == proof.evidence.owner
            && self.input_serial == proof.evidence.input_serial && self.event_serial == proof.evidence.event_serial
    }
}
#[derive(Clone)]
pub struct CodeInputClock(
    std::time::Instant,
    #[cfg(test)] std::sync::Arc<std::sync::atomic::AtomicU64>,
);
impl CodeInputClock {
    pub fn from_origin(origin: std::time::Instant) -> Self {
        Self(
            origin,
            #[cfg(test)]
            Default::default(),
        )
    }
    pub(crate) fn origin(&self) -> std::time::Instant { self.0 }
    pub fn elapsed_ms(&self) -> u64 {
        let elapsed = self.0.elapsed().as_millis().min(u64::MAX as u128) as u64;
        #[cfg(test)]
        let elapsed = elapsed.saturating_add(self.1.load(std::sync::atomic::Ordering::SeqCst));
        elapsed
    }
    /// Test time advances the same real monotonic origin; it cannot reset it.
    #[cfg(test)]
    pub(crate) fn advance_for_test(&self, delta_ms: u64) {
        let _ = self.1.try_update(
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
            |offset| Some(offset.saturating_add(delta_ms)),
        );
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeArmStatus {
    Idle,
    Pending,
    Armed,
    Complete,
}
struct Arm {
    request: InputRequest,
    expected: String,
    deadline: u64,
    requested_at: u64,
    acknowledged_epoch: Option<u64>,
    event: Option<(u64, u64)>,
}
pub struct CodeInputState {
    plan: ValidatedMeasurementPlan,
    owner: CodeInputOwner,
    last_time: u64,
    last_event: u64,
    last_input: u64,
    layout: u64,
    ready: bool,
    composing: bool,
    arm: Option<Arm>,
    evidence: Option<CodeInputEvidence>,
    failure: Option<&'static str>,
    origin: Option<u64>,
    completed: std::collections::BTreeSet<String>,
}
impl CodeInputState {
    pub(crate) fn can_reuse(&self, plan: &ValidatedMeasurementPlan, owner: &CodeInputOwner) -> bool {
        self.failure.is_none() && self.arm.is_none() && self.evidence.is_none()
            && self.plan.plan_sha256() == plan.plan_sha256() && &self.owner == owner
    }
    pub(crate) fn rebind_after_completion(&mut self, plan: &ValidatedMeasurementPlan, owner: CodeInputOwner) -> Result<()> {
        if self.failure.is_some() || self.arm.is_some() || self.evidence.is_some()
            || self.plan.plan_sha256() != plan.plan_sha256() || self.owner.generation != owner.generation
            || self.owner.view.id != owner.view.id || owner.selection_epoch <= self.owner.selection_epoch
            || owner.view.epoch != owner.selection_epoch { return Err(MeasurementError("input owner cannot be rebound")); }
        self.owner = owner; self.ready = false; Ok(())
    }
    pub fn new(plan: ValidatedMeasurementPlan, owner: CodeInputOwner, now: u64) -> Result<Self> {
        if owner.id.is_empty()
            || owner.generation.is_empty()
            || owner.view.id.is_empty()
            || owner.source_id.is_empty()
        {
            return Err(MeasurementError("invalid input owner"));
        }
        Ok(Self {
            plan,
            owner,
            last_time: now,
            last_event: 0,
            last_input: 0,
            layout: 0,
            ready: false,
            composing: false,
            arm: None,
            evidence: None,
            failure: None,
            origin: None,
            completed: Default::default(),
        })
    }
    fn check(&mut self, now: u64) -> Result<()> {
        if let Some(f) = self.failure {
            return Err(MeasurementError(f));
        }
        if now < self.last_time {
            return self.fail("input clock regressed");
        }
        self.last_time = now;
        if self.evidence.is_none() && self.arm.as_ref().is_some_and(|a| now > a.deadline) {
            return self.fail("input deadline elapsed");
        }
        Ok(())
    }
    fn fail<T>(&mut self, reason: &'static str) -> Result<T> {
        self.failure = Some(reason);
        self.arm = None;
        self.evidence = None;
        self.ready = false;
        Err(MeasurementError(reason))
    }
    fn stable_context(c: &CodeInputContext) -> bool {
        c.window_active && c.window_visible && c.focused && c.enabled && c.shelf_loaded
    }
    fn context(&mut self, c: &CodeInputContext) -> Result<bool> {
        if c.owner != self.owner || c.closing || c.has_error {
            return self.fail("input owner or lifecycle changed");
        }
        self.composing = c.composing;
        Ok(Self::stable_context(c) && !c.composing)
    }
    fn arm(&mut self, q: InputRequest, expected: &str, deadline: u64, now: u64) -> Result<()> {
        self.check(now)?;
        if self.arm.is_some()
            || self.evidence.is_some()
            || q.view != self.owner.view
            || q.source_id != self.owner.source_id
            || q.input_serial <= self.last_input
            || q.layout_epoch != self.layout
            || self.layout == 0
            || self.completed.contains(&q.action_id)
            || now > deadline
        {
            return Err(MeasurementError("invalid input arm"));
        }
        self.last_input = q.input_serial;
        self.ready = false;
        self.arm = Some(Arm {
            request: q,
            expected: crate::continuation_measurement_contract::digest(expected.as_bytes()),
            deadline,
            requested_at: now,
            acknowledged_epoch: None,
            event: None,
        });
        Ok(())
    }
    pub fn arm_startup(&mut self, q: InputRequest, now: u64) -> Result<()> {
        if q.action_id != "startup" {
            return Err(MeasurementError("invalid startup action"));
        }
        self.arm(q, STARTUP_INPUT, 60000, now)
    }
    pub fn arm_action(
        &mut self,
        a: &MeasurementAction,
        q: InputRequest,
        origin: u64,
        now: u64,
    ) -> Result<()> {
        if !self.plan.actions().iter().any(|v| v == a)
            || !matches!(
                a.operation,
                crate::continuation_measurement_contract::MeasurementOperation::CodeDraft(_)
            )
            || q.action_id != a.id
            || self.origin.is_some_and(|v| v != origin)
        {
            return Err(MeasurementError("invalid fixed input action"));
        }
        let start = origin
            .checked_add(a.at_ms)
            .ok_or(MeasurementError("action clock overflow"))?;
        let deadline = origin
            .checked_add(a.deadline_ms)
            .ok_or(MeasurementError("action clock overflow"))?;
        if now < start {
            return Err(MeasurementError("action too early"));
        }
        let text = a.operation.input_text().unwrap();
        self.arm(q, text, deadline, now)?;
        self.origin = Some(origin);
        Ok(())
    }
    pub fn observe_edit(&mut self, e: CodeEditSnapshot) -> Result<()> {
        if self.evidence.is_none() && self.arm.as_ref().is_some_and(|a| e.elapsed_ms > a.deadline) {
            return self.fail("input deadline elapsed");
        }
        self.check(e.elapsed_ms)?;
        let usable = self.context(&e.context)?;
        if e.event_serial <= self.last_event {
            return self.fail("input event serial replay");
        }
        self.last_event = e.event_serial;
        if self.evidence.is_some() {
            return Ok(());
        }
        if let Some(a) = self.arm.as_mut() {
            a.event = None;
            if !Self::stable_context(&e.context) {
                a.acknowledged_epoch = None;
            }
            if usable
                && a.acknowledged_epoch.is_some()
                && crate::continuation_measurement_contract::digest(e.text.as_bytes()) == a.expected
            {
                a.event = Some((e.event_serial, e.elapsed_ms));
            }
        }
        Ok(())
    }
    pub fn observe_layout(&mut self, l: CodeLayoutSnapshot) -> Result<()> {
        self.check(l.elapsed_ms)?;
        let usable = self.context(&l.context)?;
        if !crate::continuation_measurement_contract::valid_hash(&l.engine_sha256)
            || !crate::continuation_measurement_contract::valid_hash(&l.model_sha256)
            || [l.child_bounds, l.viewport_bounds, l.mask_bounds]
                .iter()
                .flatten()
                .any(|v| !v.is_finite())
        {
            return self.fail("invalid input layout");
        }
        let mut left = f32::NEG_INFINITY;
        let mut top = f32::NEG_INFINITY;
        let mut right = f32::INFINITY;
        let mut bottom = f32::INFINITY;
        for b in [l.child_bounds, l.viewport_bounds, l.mask_bounds] {
            left = left.max(b[0]);
            top = top.max(b[1]);
            right = right.min(b[0] + b[2]);
            bottom = bottom.min(b[1] + b[3]);
        }
        let visible = l.child_bounds[2] >= 16.
            && l.child_bounds[3] >= 16.
            && right > left
            && bottom > top
            && right.is_finite()
            && bottom.is_finite();
        if l.layout_epoch <= self.layout {
            return Ok(());
        }
        self.layout = l.layout_epoch;
        self.ready = usable && visible;
        if self.evidence.is_some() {
            return Ok(());
        }
        if let Some(a) = self.arm.as_mut() {
            if !usable || !visible {
                if !visible || !Self::stable_context(&l.context) {
                    a.acknowledged_epoch = None;
                }
                a.event = None;
                return Ok(());
            }
            if l.render_arm_serial != a.request.input_serial {
                return Ok(());
            }
            if a.acknowledged_epoch.is_none() {
                if l.layout_epoch > a.request.layout_epoch && l.elapsed_ms >= a.requested_at {
                    a.acknowledged_epoch = Some(l.layout_epoch);
                    a.event = None;
                }
                return Ok(());
            }
            if let Some((serial, handler)) = a.event {
                if l.layout_epoch > a.acknowledged_epoch.unwrap()
                    && l.event_serial == serial
                    && l.render_event_serial == serial
                    && l.capture_serial == serial
                    && l.elapsed_ms >= handler
                    && l.engine_sha256 == a.expected
                    && l.model_sha256 == a.expected
                {
                    self.evidence = Some(CodeInputEvidence {
                        action_id: a.request.action_id.clone(),
                        owner: self.owner.clone(),
                        baseline_revision: a.request.baseline_revision,
                        input_serial: a.request.input_serial,
                        event_serial: serial,
                        text_sha256: a.expected.clone(),
                        handler_elapsed_ms: handler,
                        update_elapsed_ms: l.elapsed_ms,
                        layout_epoch: l.layout_epoch,
                        visible_bounds: [left, top, right - left, bottom - top],
                    });
                }
            }
        }
        Ok(())
    }
    pub fn validate_current(
        &mut self,
        c: &CodeInputContext,
        _engine: &str,
        _model: &str,
        now: u64,
    ) -> Result<bool> {
        self.check(now)?;
        let usable = self.context(c)?;
        if !usable {
            self.ready = false;
            if self.evidence.is_none() {
                if let Some(a) = self.arm.as_mut() {
                    if !Self::stable_context(c) {
                        a.acknowledged_epoch = None;
                    }
                    a.event = None;
                }
            }
        }
        Ok(usable)
    }
    pub fn validate_identity(&mut self, c: &CodeInputContext, now: u64) -> Result<()> {
        self.check(now)?;
        self.context(c)?;
        Ok(())
    }
    pub fn status(&mut self, now: u64) -> Result<CodeArmStatus> {
        self.check(now)?;
        Ok(if self.evidence.is_some() {
            CodeArmStatus::Complete
        } else if let Some(a) = &self.arm {
            if a.acknowledged_epoch.is_some() && !self.composing {
                CodeArmStatus::Armed
            } else {
                CodeArmStatus::Pending
            }
        } else {
            CodeArmStatus::Idle
        })
    }
    pub(crate) fn render_arm_serial(&self) -> u64 {
        self.arm.as_ref().map_or(0, |a| a.request.input_serial)
    }
    pub(crate) fn startup_continuity(&self, proof: &CodeStartupProof, origin: std::time::Instant, engine: &str, model: &str) -> Option<CodeStartupContinuity> {
        let evidence = proof.evidence();
        if origin != proof.origin() || self.failure().is_some() || self.owner() != &evidence.owner
            || self.last_event() != evidence.event_serial || engine != STARTUP_INPUT || model != STARTUP_INPUT { return None; }
        Some(CodeStartupContinuity { origin, owner: evidence.owner.clone(), input_serial: evidence.input_serial, event_serial: evidence.event_serial })
    }
    pub(crate) fn startup_context_lost(&mut self) {
        if self.arm.as_ref().is_some_and(|a| a.request.action_id == "startup") {
            let _ = self.invalidate("startup input context lost");
        }
    }
    pub(crate) fn take_startup_proof(&mut self, context: &CodeInputContext, engine: &str, model: &str, now: u64, origin: std::time::Instant) -> Result<Option<CodeStartupProof>> {
        let usable = self.validate_current(context, &crate::continuation_measurement_contract::digest(engine.as_bytes()), &crate::continuation_measurement_contract::digest(model.as_bytes()), now)?;
        if !usable { return self.fail("startup input no longer focused and editable"); }
        if self.status(now)? != CodeArmStatus::Complete { return Ok(None); }
        if engine != STARTUP_INPUT || model != STARTUP_INPUT || !self.ready() {
            return self.fail("startup input changed after paint");
        }
        let evidence = self.take_evidence(now)?.ok_or(MeasurementError("startup evidence unavailable"))?;
        if evidence.action_id != "startup" || evidence.event_serial != self.last_event {
            return self.fail("startup input changed after paint");
        }
        Ok(Some(CodeStartupProof { evidence, origin }))
    }
    pub fn take_evidence(&mut self, now: u64) -> Result<Option<CodeInputEvidence>> {
        self.check(now)?;
        let result = self.evidence.take();
        if let Some(e) = &result {
            self.completed.insert(e.action_id.clone());
            self.arm = None;
        }
        Ok(result)
    }
    pub fn invalidate(&mut self, _: &str) -> Result<()> {
        self.fail("input owner invalidated")
    }
    pub fn programmatic_sync(&mut self, now: u64) -> Result<()> {
        self.check(now)?;
        if self.arm.is_some() {
            return self.fail("programmatic synchronization while armed");
        }
        self.ready = false;
        Ok(())
    }
    pub fn ready(&self) -> bool {
        self.ready && self.failure.is_none()
    }
    pub fn layout_epoch(&self) -> u64 {
        self.layout
    }
    pub fn failure(&self) -> Option<&str> {
        self.failure
    }
    pub(crate) fn candidate_serial(&self, text: &str) -> Option<u64> {
        let a = self.arm.as_ref()?;
        let (serial, _) = a.event?;
        if crate::continuation_measurement_contract::digest(text.as_bytes()) == a.expected {
            Some(serial)
        } else {
            None
        }
    }
    pub(crate) fn owner(&self) -> &CodeInputOwner {
        &self.owner
    }
    pub(crate) fn last_event(&self) -> u64 {
        self.last_event
    }
}

#[cfg(test)]
mod task2b_clock_tests {
    use super::CodeInputClock;

    #[test]
    fn task2b_clock_clones_share_monotonic_test_advance() {
        let clock = CodeInputClock::from_origin(std::time::Instant::now());
        let clone = clock.clone();
        let before = clock.elapsed_ms();
        clone.advance_for_test(12000);
        assert!(clock.elapsed_ms() >= before.saturating_add(12000));
        let advanced = clock.elapsed_ms();
        clock.advance_for_test(0);
        assert!(clone.elapsed_ms() >= advanced);
    }

    #[test]
    fn task2b_clock_test_advance_saturates_instead_of_wrapping() {
        let clock = CodeInputClock::from_origin(std::time::Instant::now());
        clock.advance_for_test(u64::MAX);
        clock.advance_for_test(1);
        assert_eq!(clock.elapsed_ms(), u64::MAX);
    }
}

#[cfg(test)]
mod task2b_save_projection_tests {
    // Pure DTO/projection vectors, not source or producer authority.
    use super::*;
    fn rich() -> (CodeDraftSaveParams, CodeDraft) {
        let request = serde_json::json!({
            "owner": {"projectId":"fixture-project", "taskId":"fixture-task"},
            "expectedDraftRevision":"7", "text":"café 漢字 🧭", "mode":"plan",
            "files":[{"path":"assets/café.rs","hash":"a".repeat(64)}],
            "images":[{"id":"fixture-image","name":"漢字.png","mime":"image/png","bytes":24,
                "annotation":{"source":{"id":"source-image","name":"source.png","mime":"image/png","bytes":24},
                    "marks":[{"kind":"comment","x":0.25,"y":0.5,"text":"note 漢字"},
                        {"kind":"pen","color":"#abcdef","points":[{"x":0.1,"y":0.2},{"x":0.3,"y":0.4}]}]}}],
            "annotations":[{"id":"annotation-1","page":"fixture://page", "target":{
                "selector":"#content","tag":"article","title":"title café","text":"body 漢字",
                "rect":{"x":1.25,"y":2.5,"width":300.0,"height":180.0},"styles":{"color":"red","fontSize":"14px"}},
                "note":"annotation note", "styleChanges":{"opacity":"0.75","borderRadius":"2px"}}]
        });
        let mut source = request.clone();
        let fields = source.as_object_mut().unwrap();
        fields.remove("owner");
        fields.remove("expectedDraftRevision");
        fields.insert(
            "updatedAt".into(),
            serde_json::json!("2026-11-10T00:00:00Z"),
        );
        (
            serde_json::from_value(request).unwrap(),
            serde_json::from_value(source).unwrap(),
        )
    }
    #[test]
    fn task2b_projection_retains_all_nested_fields_and_source_optional_representations() {
        let (request, draft) = rich();
        let expected = request_projection(&request).unwrap();
        assert_eq!(source_projection(&request.owner, &draft).unwrap(), expected);
        let source = serde_json::to_value(&draft).unwrap();
        for (pointer, replacement) in [
            ("/text", serde_json::json!("different")),
            ("/mode", serde_json::json!("chat")),
            ("/files/0/hash", serde_json::json!("b".repeat(64))),
            ("/files/0/path", serde_json::json!("other.rs")),
            ("/images/0/name", serde_json::json!("other.png")),
            ("/images/0/bytes", serde_json::json!(25)),
            (
                "/images/0/annotation/source/id",
                serde_json::json!("other-source"),
            ),
            (
                "/images/0/annotation/marks/0/text",
                serde_json::json!("changed note"),
            ),
            (
                "/images/0/annotation/marks/1/points/0/x",
                serde_json::json!(0.9),
            ),
            ("/annotations/0/page", serde_json::json!("fixture://other")),
            (
                "/annotations/0/target/selector",
                serde_json::json!("#other"),
            ),
            ("/annotations/0/target/rect/width", serde_json::json!(301.0)),
            (
                "/annotations/0/target/styles/fontSize",
                serde_json::json!("15px"),
            ),
            (
                "/annotations/0/styleChanges/opacity",
                serde_json::json!("0.5"),
            ),
            ("/annotations/0/note", serde_json::json!("different note")),
        ] {
            let mut changed = source.clone();
            *changed.pointer_mut(pointer).unwrap() = replacement;
            let changed: CodeDraft = serde_json::from_value(changed).unwrap();
            assert_ne!(
                source_projection(&request.owner, &changed).unwrap(),
                expected,
                "lost field {pointer}"
            );
        }
    }
    #[test]
    fn task2b_projection_rejects_unresolved_source_and_absent_annotations() {
        let (request, mut draft) = rich();
        draft.annotations = None;
        assert!(source_projection(&request.owner, &draft).is_err());
        let (_, mut draft) = rich();
        draft.text = CodeData::Reference(ContentRef {
            kind: ContentRefKind::ContentRef,
            body_ref: "unresolved-fixture-text".into(),
            encoding: ContentEncoding::Utf8,
            bytes: 2,
            characters: 2,
            hash: "a".repeat(64),
            records: None,
        });
        assert!(source_projection(&request.owner, &draft).is_err());
    }
}

/// Optional private owner attachment. No ledger or source authority is minted.
pub(crate) struct CodeSelectAttachment {
    pub(crate) plan: ValidatedMeasurementPlan,
    pub(crate) owner: CodeInputOwner,
    pub(crate) targets: [Target; 5],
    pub(crate) clock: CodeInputClock,
    pub(crate) origin_ms: u64,
}
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct CodeSelectReadParent {
    pub(crate) ticket_id: String,
    pub(crate) typed_sha256: String,
}
#[derive(Clone)]
pub(crate) struct CodeSelectPaintBinding {
    pub(crate) arm_serial: u64,
    pub(crate) selection_ticket_id: String,
    pub(crate) snapshot_ticket_id: String,
    pub(crate) target: Target,
    pub(crate) selection_epoch: u64,
}
impl PartialEq for CodeSelectPaintBinding {
    fn eq(&self, other: &Self) -> bool {
        self.arm_serial == other.arm_serial
            && self.selection_ticket_id == other.selection_ticket_id
            && self.snapshot_ticket_id == other.snapshot_ticket_id
            && self.selection_epoch == other.selection_epoch
            && same_target(&Some(self.target.clone()), &Some(other.target.clone()))
    }
}
#[derive(Clone)]
pub(crate) struct CodeSelectPaintFacts {
    pub(crate) selection_ticket_id: String,
    pub(crate) snapshot_ticket_id: String,
    pub(crate) view: ViewIdentity,
    pub(crate) target: Target,
    pub(crate) selection_epoch: u64,
    pub(crate) serial: u64,
    pub(crate) render_generation: u64,
    pub(crate) elapsed_ms: u64,
    pub(crate) child_bounds: [f32; 4],
    pub(crate) viewport_bounds: [f32; 4],
    pub(crate) mask_bounds: [f32; 4],
    pub(crate) active: bool,
    pub(crate) visible: bool,
    pub(crate) history: bool,
}
#[derive(Clone)]
pub(crate) struct CodeSelectFacts {
    pub(crate) action_id: String,
    pub(crate) owner: CodeInputOwner,
    pub(crate) baseline_revision: u64,
    pub(crate) deadline_ms: u64,
    pub(crate) selection_ticket: CodeTicket,
    pub(crate) applied: MutationReceipt<CodeTaskSelectEvidence>,
    pub(crate) applied_typed_sha256: String,
    pub(crate) applied_elapsed_ms: u64,
    pub(crate) snapshot_ticket: CodeTicket,
    pub(crate) snapshot_parent_ticket_id: String,
    pub(crate) snapshot_parent_typed_sha256: String,
    pub(crate) snapshot: CodeSnapshot,
    pub(crate) snapshot_typed_sha256: String,
    pub(crate) snapshot_elapsed_ms: u64,
    pub(crate) prior_paint_serial: Option<u64>,
    pub(crate) paint: CodeSelectPaintFacts,
}
struct SelectArm {
    action: MeasurementAction,
    owner: CodeInputOwner,
    before: Target,
    target: Target,
    baseline: u64,
    deadline: u64,
    floor: u64,
    prior: Option<u64>,
    ticket: Option<CodeTicket>,
    applied: Option<(MutationReceipt<CodeTaskSelectEvidence>, String, u64)>,
    read: Option<(CodeTicket, CodeSelectReadParent)>,
    snapshot: Option<(CodeSnapshot, String, u64, u64)>,
    paint: Option<CodeSelectPaintFacts>,
}
/// One real navigation, one newly admitted post-Applied snapshot and a later
/// selected-history-container paint. Counters are local ordering, not receipts.
pub(crate) struct CodeSelectMeasurement {
    attachment: CodeSelectAttachment,
    current: Target,
    epoch: u64,
    last_time: u64,
    serial: u64,
    arm: Option<SelectArm>,
    prior: Option<CodeSelectPaintFacts>,
    completed: std::collections::BTreeSet<String>,
    failure: Option<&'static str>,
}
impl CodeSelectMeasurement {
    pub(crate) fn new(attachment: CodeSelectAttachment, current: Target) -> Result<Self> {
        let distinct: std::collections::BTreeSet<_> = attachment
            .targets
            .iter()
            .map(|t| (t.project_id.clone(), t.task_id.clone()))
            .collect();
        if !bounded_identity(&attachment.owner.id, 200)
            || !bounded_identity(&attachment.owner.generation, 200)
            || !bounded_identity(&attachment.owner.view.id, 200)
            || !bounded_identity(&attachment.owner.source_id, 200)
            || distinct.len() != 5
            || attachment.targets.iter().any(|t| t.project_id != current.project_id
                || !bounded_identity(&t.project_id, 200)
                || t.task_id.as_ref().is_none_or(|id| !bounded_identity(id, 200)))
            || !attachment.targets.iter().any(|t| same_target(&Some(t.clone()), &Some(current.clone())))
        {
            return Err(MeasurementError("invalid selection attachment"));
        }
        Ok(Self {
            last_time: attachment.clock.elapsed_ms(),
            epoch: attachment.owner.selection_epoch,
            attachment,
            current,
            serial: 0,
            arm: None,
            prior: None,
            completed: Default::default(),
            failure: None,
        })
    }
    pub(crate) fn fail<T>(&mut self, reason: &'static str) -> Result<T> {
        let reason = *self.failure.get_or_insert(reason);
        self.arm = None;
        Err(MeasurementError(reason))
    }
    pub(crate) fn check(&mut self) -> Result<()> {
        if let Some(reason) = self.failure {
            return Err(MeasurementError(reason));
        }
        let now = self.attachment.clock.elapsed_ms();
        if now < self.last_time {
            return self.fail("selection clock regressed");
        }
        self.last_time = now;
        if self.arm.as_ref().is_some_and(|a| now > a.deadline) {
            return self.fail("selection deadline elapsed");
        }
        Ok(())
    }
    pub(crate) fn validate_current(
        &mut self,
        generation: &str,
        epoch: u64,
        target: Option<Target>,
        open: bool,
    ) -> Result<()> {
        self.check()?;
        if generation != self.attachment.owner.generation || !open {
            return self.fail("selection owner or lifecycle changed");
        }
        let mut valid = epoch == self.epoch && same_target(&target, &Some(self.current.clone()));
        if let Some(a) = &self.arm {
            // An older ordinary snapshot can reflect the new selected source
            // after Applied. It is allowed to update ordinary state, but cannot
            // become the measured child read or supply any paint binding.
            if a.applied.is_some() {
                let expected_epoch =
                    if same_target(&Some(a.before.clone()), &Some(a.target.clone())) {
                        a.owner.selection_epoch
                    } else {
                        a.owner.selection_epoch.saturating_add(1)
                    };
                valid |= epoch == expected_epoch && same_target(&target, &Some(a.target.clone()));
            }
        }
        if !valid {
            return self.fail("selection current target or epoch changed");
        }
        Ok(())
    }
    pub(crate) fn arm(
        &mut self,
        action: &MeasurementAction,
        baseline: u64,
        floor: u64,
    ) -> Result<Target> {
        self.check()?;
        let crate::continuation_measurement_contract::MeasurementOperation::CodeSelect(slot) =
            &action.operation
        else {
            return Err(MeasurementError("not a canonical selection"));
        };
        let slot = *slot;
        let start = self
            .attachment
            .origin_ms
            .checked_add(action.at_ms)
            .ok_or(MeasurementError("selection clock overflow"))?;
        let deadline = self
            .attachment
            .origin_ms
            .checked_add(action.deadline_ms)
            .ok_or(MeasurementError("selection clock overflow"))?;
        if self.arm.is_some()
            || slot > 4
            || !self.attachment.plan.actions().contains(action)
            || self.completed.contains(&action.id)
            || self.last_time < start
            || self.last_time > deadline
            || self.prior.as_ref().is_some_and(|p| p.serial > floor)
        {
            return Err(MeasurementError("invalid canonical selection arm"));
        }
        self.serial = self
            .serial
            .checked_add(1)
            .ok_or(MeasurementError("selection arm capacity"))?;
        let target = self.attachment.targets[slot as usize].clone();
        let mut owner = self.attachment.owner.clone();
        owner.selection_epoch = self.epoch;
        owner.view.epoch = self.epoch;
        self.arm = Some(SelectArm {
            action: action.clone(),
            owner,
            before: self.current.clone(),
            target: target.clone(),
            baseline,
            deadline,
            floor,
            prior: self.prior.as_ref().map(|p| p.serial),
            ticket: None,
            applied: None,
            read: None,
            snapshot: None,
            paint: None,
        });
        Ok(target)
    }
    fn same_ticket(a: &CodeTicket, b: &CodeTicket) -> bool {
        a.id == b.id
            && a.method == b.method
            && a.generation == b.generation
            && a.selection_epoch == b.selection_epoch
            && same_target(&a.target, &b.target)
            && a.tasks_query == b.tasks_query
    }
    pub(crate) fn admit(&mut self, ticket: CodeTicket) -> Result<()> {
        self.check()?;
        let Some(a) = &self.arm else {
            return self.fail("selection admission without arm");
        };
        if a.ticket.is_some()
            || !bounded_identity(&ticket.id, 200)
            || ticket.method != CodeMethod::CodeTaskSelect
            || ticket.generation != a.owner.generation
            || ticket.selection_epoch != a.owner.selection_epoch
            || !same_target(&ticket.target, &Some(a.before.clone()))
        {
            return self.fail("selection admitted ticket mismatch");
        }
        self.arm.as_mut().unwrap().ticket = Some(ticket);
        Ok(())
    }
    pub(crate) fn owns(&self, ticket: &CodeTicket) -> bool {
        self.arm.as_ref().is_some_and(|a| {
            a.ticket.as_ref().is_some_and(|t| t.id == ticket.id)
                || a.read.as_ref().is_some_and(|(t, _)| t.id == ticket.id)
        })
    }
    pub(crate) fn applied(
        &mut self,
        ticket: &CodeTicket,
        receipt: &MutationReceipt<CodeTaskSelectEvidence>,
    ) -> Result<()> {
        if !self
            .arm
            .as_ref()
            .is_some_and(|a| a.ticket.as_ref().is_some_and(|t| t.id == ticket.id))
        {
            return Ok(());
        }
        self.check()?;
        let a = self.arm.as_ref().unwrap();
        let Some(CodeData::Inline(value)) = &receipt.value else {
            return self.fail("selection Applied evidence missing");
        };
        if !Self::same_ticket(a.ticket.as_ref().unwrap(), ticket)
            || a.applied.is_some()
            || receipt.operation_id != ticket.id
            || receipt.method != ticket.method
            || !same_target(&receipt.target, &ticket.target)
            || !matches!(receipt.outcome, CodeOutcome::Applied)
            || receipt.error.is_some()
            || value.project_id != a.target.project_id
            || Some(value.task_id.clone()) != a.target.task_id
            || receipt.state_revision.0 < a.baseline
        {
            return self.fail("selection Applied receipt mismatch");
        }
        let hash = match typed_digest(receipt) {
            Ok(v) => v,
            Err(e) => return self.fail(e.0),
        };
        self.arm.as_mut().unwrap().applied = Some((receipt.clone(), hash, self.last_time));
        Ok(())
    }
    pub(crate) fn waiting_snapshot(&self) -> Option<CodeSelectReadParent> {
        if self.failure.is_some() {
            return None;
        }
        let a = self.arm.as_ref()?;
        if a.read.is_some() {
            return None;
        }
        let (_, hash, _) = a.applied.as_ref()?;
        Some(CodeSelectReadParent {
            ticket_id: a.ticket.as_ref()?.id.clone(),
            typed_sha256: hash.clone(),
        })
    }
    pub(crate) fn admit_snapshot(
        &mut self,
        ticket: CodeTicket,
        parent: CodeSelectReadParent,
    ) -> Result<()> {
        self.check()?;
        let valid_context = self.arm.as_ref().is_some_and(|a| {
            let expected_epoch = if same_target(&Some(a.before.clone()), &Some(a.target.clone())) {
                a.owner.selection_epoch
            } else {
                a.owner.selection_epoch.saturating_add(1)
            };
            ticket.selection_epoch == self.epoch
                && same_target(&ticket.target, &Some(self.current.clone()))
                || ticket.selection_epoch == expected_epoch
                    && same_target(&ticket.target, &Some(a.target.clone()))
        });
        if self.waiting_snapshot().as_ref() != Some(&parent)
            || ticket.id == parent.ticket_id
            || !bounded_identity(&ticket.id, 200)
            || ticket.method != CodeMethod::CodeSnapshot
            || ticket.generation != self.attachment.owner.generation
            || !valid_context
        {
            return self.fail("selection causal snapshot admission mismatch");
        }
        self.arm.as_mut().unwrap().read = Some((ticket, parent));
        Ok(())
    }
    pub(crate) fn snapshot(
        &mut self,
        ticket: &CodeTicket,
        parent: Option<&CodeSelectReadParent>,
        snapshot: &CodeSnapshot,
        epoch: u64,
    ) -> Result<()> {
        if !self
            .arm
            .as_ref()
            .is_some_and(|a| a.read.as_ref().is_some_and(|(t, _)| t.id == ticket.id))
        {
            return Ok(());
        }
        self.check()?;
        let a = self.arm.as_ref().unwrap();
        let (read, p) = a.read.as_ref().unwrap();
        let applied = &a.applied.as_ref().unwrap().0;
        let expected_epoch = if same_target(&Some(a.before.clone()), &Some(a.target.clone())) {
            a.owner.selection_epoch
        } else {
            a.owner.selection_epoch.saturating_add(1)
        };
        // Snapshot content is currently applied inline by the ordinary owner.
        // Never hash unresolved nested references as fully hydrated evidence.
        let resolved = serde_json::to_value(snapshot)
            .ok()
            .and_then(|value| {
                musebench_core::model::CodeContentDocument::new(ticket.generation.clone(), value)
                    .ok()
            })
            .is_some_and(|mut d| d.next_reference().is_none());
        if a.snapshot.is_some()
            || !Self::same_ticket(read, ticket)
            || parent != Some(p)
            || !same_target(&snapshot.active, &Some(a.target.clone()))
            || snapshot.selection.is_empty()
            || snapshot.revision.0 < a.baseline
            || snapshot.revision < applied.state_revision
            || epoch != expected_epoch
            || !resolved
        {
            return self.fail("selection causal snapshot mismatch or unresolved content");
        }
        let hash = match typed_digest(snapshot) {
            Ok(v) => v,
            Err(e) => return self.fail(e.0),
        };
        self.current = a.target.clone();
        self.epoch = epoch;
        self.arm.as_mut().unwrap().snapshot = Some((snapshot.clone(), hash, self.last_time, epoch));
        Ok(())
    }
    pub(crate) fn paint_binding(&self) -> Option<CodeSelectPaintBinding> {
        if self.failure.is_some() {
            return None;
        }
        let a = self.arm.as_ref()?;
        let (_, _, _, epoch) = a.snapshot.as_ref()?;
        Some(CodeSelectPaintBinding {
            arm_serial: self.serial,
            selection_ticket_id: a.ticket.as_ref()?.id.clone(),
            snapshot_ticket_id: a.read.as_ref()?.0.id.clone(),
            target: a.target.clone(),
            selection_epoch: *epoch,
        })
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn observe_paint(
        &mut self,
        binding: &CodeSelectPaintBinding,
        serial: u64,
        render_generation: u64,
        child: [f32; 4],
        viewport: [f32; 4],
        mask: [f32; 4],
        active: bool,
        visible: bool,
        history: bool,
    ) -> Result<()> {
        self.check()?;
        if self.paint_binding().as_ref() != Some(binding) {
            return Ok(());
        }
        let a = self.arm.as_ref().unwrap();
        if a.paint.is_some() || serial <= a.floor || render_generation == 0 {
            return Ok(());
        }
        let mut left = f32::NEG_INFINITY;
        let mut top = f32::NEG_INFINITY;
        let mut right = f32::INFINITY;
        let mut bottom = f32::INFINITY;
        for b in [child, viewport, mask] {
            if b.iter().any(|v| !v.is_finite()) {
                return self.fail("selection paint geometry invalid");
            }
            left = left.max(b[0]);
            top = top.max(b[1]);
            right = right.min(b[0] + b[2]);
            bottom = bottom.min(b[1] + b[3]);
        }
        if !active
            || !visible
            || !history
            || child[2] < 16.
            || child[3] < 16.
            || right <= left
            || bottom <= top
            || !right.is_finite()
            || !bottom.is_finite()
        {
            return Ok(());
        }
        let paint = CodeSelectPaintFacts {
            selection_ticket_id: binding.selection_ticket_id.clone(),
            snapshot_ticket_id: binding.snapshot_ticket_id.clone(),
            view: a.owner.view.clone(),
            target: binding.target.clone(),
            selection_epoch: binding.selection_epoch,
            serial,
            render_generation,
            elapsed_ms: self.last_time,
            child_bounds: child,
            viewport_bounds: viewport,
            mask_bounds: mask,
            active,
            visible,
            history,
        };
        self.arm.as_mut().unwrap().paint = Some(paint);
        Ok(())
    }
    // Finite diagnostic only; no ticket or source data leaves the owner.
    pub(crate) fn wait_stage(&self) -> &'static str {
        let Some(a) = &self.arm else { return "selection-owner"; };
        if a.ticket.is_none() || a.applied.is_none() { return "selection-response"; }
        if a.read.is_none() { return "snapshot-admission"; }
        if a.snapshot.is_none() { return "snapshot-response"; }
        if a.paint.is_none() { return "selection-paint"; }
        "selection-ready"
    }
    pub(crate) fn prior_paint(&self) -> Option<CodeSelectPaintFacts> {
        self.prior.clone()
    }
    pub(crate) fn take(&mut self) -> Result<Option<CodeSelectFacts>> {
        self.check()?;
        let Some(a) = self.arm.as_ref().filter(|a| a.paint.is_some()) else {
            return Ok(None);
        };
        let (applied, ahash, atime) = a.applied.as_ref().unwrap();
        let (read, parent) = a.read.as_ref().unwrap();
        let (snapshot, shash, stime, _) = a.snapshot.as_ref().unwrap();
        let facts = CodeSelectFacts {
            action_id: a.action.id.clone(),
            owner: a.owner.clone(),
            baseline_revision: a.baseline,
            deadline_ms: a.deadline,
            selection_ticket: a.ticket.as_ref().unwrap().clone(),
            applied: applied.clone(),
            applied_typed_sha256: ahash.clone(),
            applied_elapsed_ms: *atime,
            snapshot_ticket: read.clone(),
            snapshot_parent_ticket_id: parent.ticket_id.clone(),
            snapshot_parent_typed_sha256: parent.typed_sha256.clone(),
            snapshot: snapshot.clone(),
            snapshot_typed_sha256: shash.clone(),
            snapshot_elapsed_ms: *stime,
            prior_paint_serial: a.prior,
            paint: a.paint.as_ref().unwrap().clone(),
        };
        self.completed.insert(a.action.id.clone());
        self.prior = a.paint.clone();
        self.arm = None;
        Ok(Some(facts))
    }
}

pub(crate) type CodeDraftAttachment = CodeSaveAttachment;
#[derive(Clone)]
pub(crate) struct CodeDraftFacts {
    pub(crate) input: CodeInputEvidence,
    pub(crate) persistence: CodeSavePersistenceFacts,
}
/// Retains the original Task2A fact. Only the actual autosave owner path may
/// admit its persistence join; explicit saves cannot substitute for this arm.
pub(crate) struct CodeDraftMeasurement {
    pub(crate) persistence: CodeSaveMeasurement,
    input: Option<CodeInputEvidence>,
}
impl CodeDraftMeasurement {
    pub(crate) fn new(attachment: CodeDraftAttachment, target: Target) -> Result<Self> {
        Ok(Self {
            persistence: CodeSaveMeasurement::new(attachment, target)?,
            input: None,
        })
    }
    pub(crate) fn arm(
        &mut self,
        action: &MeasurementAction,
        baseline: u64,
        floor: u64,
    ) -> Result<InputRequest> {
        self.persistence.arm_kind(action, baseline, floor, true)?;
        let owner = &self.persistence.attachment.owner;
        Ok(InputRequest {
            action_id: action.id.clone(),
            view: owner.view.clone(),
            source_id: owner.source_id.clone(),
            baseline_revision: baseline,
            input_serial: action.index as u64 + 1,
            layout_epoch: floor,
        })
    }
    pub(crate) fn diagnostic_selection_epoch(&self) -> u64 {
        self.persistence.attachment.owner.selection_epoch
    }
    pub(crate) fn awaiting_input(&self) -> bool {
        self.persistence.awaiting_admission() && self.input.is_none()
    }
    pub(crate) fn origin_ms(&self) -> u64 {
        self.persistence.attachment.origin_ms
    }
    pub(crate) fn input(&self) -> Option<CodeInputEvidence> {
        self.input.clone()
    }
    pub(crate) fn receive_input(
        &mut self,
        input: CodeInputEvidence,
        request: CodeDraftSaveParams,
    ) -> Result<()> {
        self.persistence.check()?;
        let Some(a) = self.persistence.arm.as_ref() else {
            return self.persistence.fail("autosave input without arm");
        };
        let due = self
            .persistence
            .attachment
            .origin_ms
            .checked_add(a.action.at_ms)
            .ok_or(MeasurementError("autosave clock overflow"))?;
        if self.input.is_some()
            || !a.autosave
            || input.action_id != a.action.id
            || input.owner != self.persistence.attachment.owner
            || input.baseline_revision != a.baseline
            || input.input_serial != a.action.index as u64 + 1
            || input.event_serial == 0
            || input.layout_epoch <= a.layout_floor
            || input.handler_elapsed_ms < due
            || input.update_elapsed_ms < input.handler_elapsed_ms
            || input.update_elapsed_ms > a.deadline
            || input.update_elapsed_ms > self.persistence.last_time
            || input.visible_bounds.iter().any(|v| !v.is_finite())
            || input.visible_bounds[2] <= 0.
            || input.visible_bounds[3] <= 0.
            || a.action.operation.input_text().is_none_or(|s| {
                crate::continuation_measurement_contract::digest(s.as_bytes()) != input.text_sha256
            })
            || crate::continuation_measurement_contract::digest(request.text.as_bytes())
                != input.text_sha256
        {
            return self.persistence.fail("autosave original input mismatch");
        }
        self.persistence.arm.as_mut().unwrap().layout_floor = input.layout_epoch;
        // Freeze the full actual model payload while retaining the immutable
        // original handler/update/layout evidence, never caller timestamps.
        if let Err(e) = self.persistence.freeze_request(request) {
            return self.persistence.fail(e.0);
        }
        self.input = Some(input);
        Ok(())
    }
    pub(crate) fn prepare_autosave(&mut self, request: &CodeDraftSaveParams) -> Result<()> {
        self.persistence.check()?;
        let frozen = self
            .persistence
            .arm
            .as_ref()
            .and_then(|a| a.frozen.as_ref());
        if self.input.is_none()
            || !self.persistence.awaiting_admission()
            || frozen.is_none_or(|(f, p)| {
                f.expected_draft_revision != request.expected_draft_revision
                    || request_projection(request).ok().as_ref() != Some(p)
            })
        {
            return self
                .persistence
                .fail("autosave admission lacks the exact original input payload");
        }
        Ok(())
    }
    pub(crate) fn take(&mut self) -> Result<Option<CodeDraftFacts>> {
        let result = self.persistence.take()?;
        Ok(result.map(|persistence| CodeDraftFacts {
            input: self.input.as_ref().unwrap().clone(),
            persistence,
        }))
    }
}
