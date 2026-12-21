//! Retained prepared Finance panel -> original common measurement ledger.
//! This does not manufacture startup, activity buckets, source closure or a phase.
use super::{FinanceNativeInput, FinancePanel};
use crate::continuation_measurement_contract::{
    digest, MeasurementAction, MeasurementOwner, ValidatedMeasurementPlan,
};
use crate::continuation_measurement_finance::{FinanceEffect, FinanceEvidence};
use crate::continuation_measurement_ledger::{
    ActionReceipt, ActivityOwnerFacts, ActivityReceipt, InputReceipt, InputRequest, LedgerStatus,
    MeasurementLedger, Observation, OwnerRecord, ReceiptBinding, ViewIdentity,
};
use crate::measurement_work_finance_preparation::WorkFinancePreparation;
use gpui_kit::{App, Entity, Focusable, WeakEntity, Window};
use std::rc::Rc;

impl FinancePanel {
    pub(crate) fn prepared_wait_reason(&self, generation: &str) -> &'static str {
        if !self.measurement_visible { return "finance-panel-hidden"; }
        if self.inputs.is_none() { return "finance-controls-uninitialized"; }
        if self.service.namespace().is_none() { return "finance-host-unavailable"; }
        if self.measurement_busy_read.is_some() { return "finance-read-mailbox-busy"; }
        if self.pending.values().any(|read| matches!(read.purpose, super::Purpose::Summary)) { return "finance-summary-in-flight"; }
        if self.pending.values().any(|read| matches!(read.purpose, super::Purpose::Rows)) { return "finance-rows-in-flight"; }
        if !self.has_current_scope() { return "finance-current-summary-unavailable"; }
        if !self.prepared_scope_ready(generation) { return "finance-protected-scope-unconfirmed"; }
        if self.measurement_page_ticket.is_none() { return "finance-first-page-unconfirmed"; }
        "finance-prepared-row-count-unconfirmed"
    }
    fn prepared_scope_ready(&self, generation: &str) -> bool {
        self.service.generation() == generation
            && self.service.namespace().is_some()
            && self.measurement_visible
            && self.closing.is_none()
            && self.pending.is_empty()
            && self.has_current_scope()
            && !self.sample
            && self.snapshot["protectedStorage"] == true
            && self.snapshot["error"].is_null()
            && self.query.is_empty()
            && self.account_id.is_none()
            && self.month == "2026-11"
            && self.currency == "USD"
            && !matches!(
                self.cleanup,
                super::CleanupState::Unknown | super::CleanupState::Unconfirmed
            )
            && self
                .measurement_summary_ticket
                .as_ref()
                .is_some_and(|t| t.id > 0 && t.generation == generation)
    }
    pub(crate) fn measurement_prepared_can_attach(&self, generation: &str) -> bool {
        self.measurement.is_none()
            && self.inputs.is_some()
            && self.prepared_scope_ready(generation)
            && self.total == 25000
            && !self.rows.is_empty()
            && self
                .measurement_page_ticket
                .as_ref()
                .is_some_and(|t| t.id > 0 && t.generation == generation)
    }
    pub(crate) fn measurement_prepare_first_page(
        &mut self,
        generation: &str,
    ) -> Result<bool, String> {
        if self.service.generation() != generation {
            return Err("Finance preflight host changed".into());
        }
        if self.measurement.is_some() || self.closing.is_some() { return Ok(false); }
        // Busy is a pre-dispatch refusal. No product read went in flight.
        // A rejected, disconnected or unknown completion is never retried here.
        if let Some((kind, epoch, refused)) = self.measurement_busy_read {
            if epoch == self.epoch && self.pending.is_empty() && self.measurement_visible {
                if kind == super::PreparedRead::FirstPage && !self.prepared_scope_ready(generation) { return Ok(false); }
                if self.measurement_read_retries >= 3 { return Err("Finance prepared read mailbox remained busy".into()); }
                if refused.elapsed() < std::time::Duration::from_millis(200) { return Ok(false); }
                self.measurement_read_retries += 1;
                match kind {
                    super::PreparedRead::Summary => self.request_summary(),
                    super::PreparedRead::FirstPage => self.load_rows(false),
                }
                return Ok(true);
            }
        }
        if self.measurement_first_page_requested || !self.prepared_scope_ready(generation) {
            return Ok(false);
        }
        // This is the ordinary Transactions button path. It issues a read,
        // never a store mutation. A pending or completed page is never repeated.
        self.measurement_first_page_requested = true;
        if self.total != 25000 || self.rows.is_empty() || self.measurement_page_ticket.is_none() {
            self.select_tab(super::FinanceTab::Transactions);
            return Ok(true);
        }
        Ok(false)
    }
}

impl FinanceNativeInput {
    // Only the actual Input element's paint callback supplies these values.
    pub(super) fn observe_painted_update(
        &mut self,
        view: &ViewIdentity,
        action: Option<&str>,
        revision: u64,
        epoch: u64,
        text: &str,
        visible: bool,
        focused: bool,
    ) {
        if !self.update_painted
            && self.handler_observed
            && self.request.view == *view
            && action == Some(self.request.action_id.as_str())
            && revision == self.revision
            && epoch > self.layout_epoch
            && epoch > self.request.layout_epoch
            && digest(text.as_bytes()) == self.content_sha256
            && visible
            && focused
            && self.editable
        {
            self.layout_epoch = epoch;
            self.update_painted = true;
        }
    }
}

pub(crate) enum FinancePoll {
    Pending,
    Input { request: InputRequest, text: String },
    Completed(String),
    OtherOwner,
}

/// Kept by the shell, along with the source's held preparation and exact entity.
/// The caller must lend the already-started original ledger and its own clock.
pub(crate) struct PreparedFinanceConsumer {
    panel: WeakEntity<FinancePanel>,
    preparation: Rc<WorkFinancePreparation>,
    plan: ValidatedMeasurementPlan,
    binding: ReceiptBinding,
    pending: Option<MeasurementAction>,
    armed: Option<InputRequest>,
    input_admitted: bool,
    failed: bool,
    input_announced: bool,
    last_stage: Option<(u16, &'static str)>,
    last_action: Option<(FinanceEvidence, Observation, u8)>,
}
impl PreparedFinanceConsumer {
    pub(crate) fn attach(
        panel: &Entity<FinancePanel>,
        preparation: Rc<WorkFinancePreparation>,
        plan: ValidatedMeasurementPlan,
        binding: ReceiptBinding,
        cx: &mut App,
    ) -> Result<Self, String> {
        FinancePanel::measurement_v3_attach_prepared(
            panel,
            &preparation,
            &plan,
            binding.clone(),
            cx,
        )?;
        Ok(Self {
            panel: panel.downgrade(),
            preparation,
            plan,
            binding,
            pending: None,
            armed: None,
            input_admitted: false,
            failed: false,
            input_announced: false,
            last_stage: None,
            last_action: None,
        })
    }
    pub(crate) fn owns(&self, panel: &Entity<FinancePanel>) -> bool {
        self.panel
            .upgrade()
            .is_some_and(|owned| owned.entity_id() == panel.entity_id())
    }
    pub(crate) fn is_ready(&self, window: &Window, cx: &App) -> bool {
        self.panel.upgrade().is_some_and(|panel| {
            let p = panel.read(cx);
            !self.failed
                && p.measurement_visible
                && p.closing.is_none()
                && p.pending.is_empty()
                && p.has_current_scope()
                && p.measurement_input_bounds.is_some()
                && p.measurement_input_layout_epoch > 0
                && p.measurement
                    .as_ref()
                    .is_some_and(|m| !m.failed() && m.receipt_binding() == &self.binding)
                && window.is_visible()
                && window.is_window_active()
        })
    }
    pub(crate) fn start_witness(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<(ViewIdentity, String, u64)> {
        if !self.is_ready(window, cx) || self.pending.is_some() || self.last_action.is_some() {
            return None;
        }
        let panel = self.panel.upgrade()?;
        let p = panel.read(cx);
        let model = p.measurement.as_ref()?;
        let view = model.current_view();
        let namespace = p.service.namespace()?;
        let source = format!("finance-{}-{namespace}", p.service.generation());
        if view.epoch == 0 || model.source_id() != source || model.active_id().is_some() {
            return None;
        }
        Some((view, source, p.measurement_input_layout_epoch))
    }
    // Normal surface visibility already increments the view epoch on hide.
    // Returning to this exact entity must not restore an old view identity.
    pub(crate) fn reveal(&mut self, window: &Window, cx: &mut App) -> Result<(), String> {
        let panel = self.panel.upgrade().ok_or("Finance panel retired")?;
        if self.failed
            || self.pending.is_some()
            || !window.is_visible()
            || !window.is_window_active()
        {
            return Err("Finance reveal unavailable".into());
        }
        panel.update(cx, |p, cx| {
            if !p.measurement_visible
                || p.closing.is_some()
                || p.measurement
                    .as_ref()
                    .is_none_or(|m| m.failed() || m.receipt_binding() != &self.binding)
            {
                return Err("Finance normal visibility or source not restored".into());
            }
            p.measurement_activity_paint = None;
            cx.notify();
            Ok(())
        })
    }
    fn admit_activity(
        &self,
        now: u64,
        ledger: &mut MeasurementLedger,
        window: &Window,
        cx: &App,
    ) -> Result<(), String> {
        let snapshot = ledger.snapshot();
        let Some(origin) = snapshot.phase_origin_ms else {
            return Ok(());
        };
        let Some(elapsed) = now.checked_sub(origin) else {
            return Err("Finance activity clock regressed".into());
        };
        let bucket = snapshot.buckets_completed;
        let Some((action, observation, cycle)) = &self.last_action else {
            return Ok(());
        };
        if bucket >= self.plan.bucket_count()
            || bucket != *cycle as usize
            || elapsed / 10000 != bucket as u64
            || self.plan.activity_owner(bucket) != MeasurementOwner::Finance
        {
            return Ok(());
        }
        let panel = self.panel.upgrade().ok_or("Finance panel retired")?;
        let p = panel.read(cx);
        if !p.measurement_visible || !window.is_visible() || !window.is_window_active() {
            return Ok(());
        }
        let Some(paint) = p.measurement_activity_paint.as_ref().filter(|paint| {
            paint.action_id == action.action_id
                && paint.view == action.view
                && paint.source_id == action.source_id
                && paint.revision == action.revision
                && paint.epoch > action.layout_epoch
                && p.measurement
                    .as_ref()
                    .is_some_and(|m| m.admits_activity_layout(paint))
        }) else {
            return Ok(());
        };
        if !ledger.measurement_activity_paint_is_fresh(&paint.view, paint.epoch) {
            return Ok(());
        }
        let facts = ActivityOwnerFacts {
            action_id: action.action_id.clone(),
            action_observation: observation.clone(),
            bucket,
            progress: snapshot.actions_completed as u64,
            view: paint.view.clone(),
            source_id: paint.source_id.clone(),
            paint_serial: paint.epoch,
        };
        let record = ledger.prepare_owner_record(OwnerRecord::Activity(&facts))?;
        ledger
            .admit_activity(
                now,
                ActivityReceipt {
                    observation: record.observation(),
                    bucket_index: bucket,
                    progress: facts.progress,
                    owner: MeasurementOwner::Finance,
                    view: paint.view.clone(),
                    layout_epoch: paint.epoch,
                },
            )
            .map_err(|e| e.to_string())?;
        ledger.commit_owner_record(record)
    }
    pub(crate) fn poll(
        &mut self,
        now: u64,
        ledger: &mut MeasurementLedger,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<FinancePoll, String> {
        if self.failed {
            return Err("Finance consumer fenced".into());
        }
        let result = self.poll_inner(now, ledger, window, cx);
        if result.is_err() {
            self.failed = true;
            let _ = ledger.fail("Finance source consumer failed");
            if let Some(panel) = self.panel.upgrade() {
                panel.update(cx, |p, _| {
                    if let Some(m) = p.measurement.as_mut() {
                        m.fail("Finance source consumer failed");
                    }
                });
            }
        }
        result
    }
    fn poll_inner(
        &mut self,
        now: u64,
        ledger: &mut MeasurementLedger,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<FinancePoll, String> {
        if ledger.binding() != self.binding
            || self.preparation.plan_sha256() != self.plan.plan_sha256()
            || ledger.snapshot().status != LedgerStatus::Running
        {
            return Err("Finance original active ledger changed".into());
        }
        let origin = ledger
            .snapshot()
            .phase_origin_ms
            .ok_or("Finance phase not started")?;
        let elapsed = now
            .checked_sub(origin)
            .ok_or("Finance phase clock regressed")?;
        self.admit_activity(now, ledger, window, cx)?;
        let Some(action) = ledger.due_action(now).map_err(|e| e.to_string())? else {
            return Ok(FinancePoll::Pending);
        };
        if action.operation.owner() != MeasurementOwner::Finance {
            if self.pending.is_some() {
                return Err("Finance pending action displaced".into());
            }
            return Ok(FinancePoll::OtherOwner);
        }
        if self.plan.actions().get(action.index as usize) != Some(&action) {
            return Err("Finance action is not from retained plan".into());
        }
        if let Some(pending) = &self.pending {
            if pending != &action {
                return Err("Finance action reordered".into());
            }
        } else {
            self.pending = Some(action.clone());
            self.input_admitted = false;
        }
        let panel = self.panel.upgrade().ok_or("Finance panel retired")?;
        // Actual lifecycle and source identity, not caller-supplied readiness.
        let valid = panel
            .read(cx)
            .measurement
            .as_ref()
            .is_some_and(|m| m.receipt_binding() == &self.binding && !m.failed())
            && panel.read(cx).measurement_visible
            && panel.read(cx).closing.is_none()
            && window.is_visible()
            && window.is_window_active();
        if !valid {
            return Err("Finance panel hidden, unfocused or rebound".into());
        }
        let effect = panel.update(cx, |p, cx| {
            p.measurement_v3_action(&action, elapsed, window, cx)
        })?;
        let state = panel.read(cx);
        if let Some(model) = &state.measurement {
            let stage = model.stage_name();
            if self.last_stage != Some((action.index, stage)) {
                self.last_stage = Some((action.index, stage));
                eprintln!("measurement-finance: index={} elapsed_ms={elapsed} stage={stage} handler={} input_admitted={} rows={} outstanding={}",
                    action.index, state.measurement_input_captured, self.input_admitted, state.rows.len(), state.pending.len());
            }
        }
        if let FinanceEffect::Input(request) = &effect {
            if self.armed.is_some() {
                return Err("Finance input arm replay".into());
            }
            self.armed = Some(request.clone());
        }
        if let Some(request) = self.armed.as_ref().filter(|_| !self.input_announced) {
            let p = panel.read(cx);
            if p.measurement_input_captured {
                return Err("Finance input preceded published request".into());
            }
            let focused = p
                .inputs
                .as_ref()
                .is_some_and(|inputs| inputs.query.read(cx).focus_handle(cx).is_focused(window));
            if p.measurement_input_bounds.is_none() || !focused {
                return Ok(FinancePoll::Pending);
            }
            ledger
                .arm_input(now, request.clone())
                .map_err(|e| e.to_string())?;
            self.input_announced = true;
            return Ok(FinancePoll::Input {
                request: request.clone(),
                text: action
                    .operation
                    .input_text()
                    .ok_or("Finance input text absent")?
                    .into(),
            });
        }
        if self.armed.is_some() && !self.input_admitted {
            if let Some(fact) = panel.update(cx, |p, _| p.measurement_v3_take_input()) {
                let receipt = admit_input(ledger, now, &action, &fact)?;
                panel.update(cx, |p, _| p.measurement_v3_input(receipt, elapsed))?;
                self.input_admitted = true;
            }
        }
        if let FinanceEffect::Complete(fact) = effect {
            if fact.action_id != action.id
                || fact.operation != action.operation
                || fact.owner != MeasurementOwner::Finance
            {
                return Err("Finance actual completion changed action".into());
            }
            let record = ledger.prepare_owner_record(OwnerRecord::FinanceAction(&fact))?;
            let last_action = (fact.clone(), record.observation(), action.cycle);
            ledger
                .admit_action(
                    now,
                    ActionReceipt {
                        observation: record.observation(),
                        action_id: fact.action_id,
                        operation: fact.operation,
                        owner: fact.owner,
                        view: fact.view,
                        source_id: fact.source_id,
                        baseline_revision: fact.baseline_revision,
                        revision: fact.revision,
                        layout_epoch: fact.layout_epoch,
                    },
                )
                .map_err(|e| e.to_string())?;
            ledger.commit_owner_record(record)?;
            self.last_action = Some(last_action);
            self.pending = None;
            self.input_announced = false;
            self.armed = None;
            self.input_admitted = false;
            return Ok(FinancePoll::Completed(action.id));
        }
        Ok(FinancePoll::Pending)
    }
}
fn admit_input(
    ledger: &mut MeasurementLedger,
    now: u64,
    action: &MeasurementAction,
    fact: &FinanceNativeInput,
) -> Result<InputReceipt, String> {
    if action.operation.owner() != MeasurementOwner::Finance
        || action.id != fact.request.action_id
        || action
            .operation
            .input_text()
            .map(|s| digest(s.as_bytes()))
            .as_ref()
            != Some(&fact.content_sha256)
    {
        return Err("Finance native input differs from current action".into());
    }
    let record = ledger.prepare_owner_record(OwnerRecord::FinanceInput(fact))?;
    let receipt = InputReceipt {
        observation: record.observation(),
        action_id: fact.request.action_id.clone(),
        view: fact.request.view.clone(),
        source_id: fact.request.source_id.clone(),
        revision: fact.revision,
        input_serial: fact.request.input_serial,
        content_sha256: fact.content_sha256.clone(),
        layout_epoch: fact.layout_epoch,
        handler_observed: fact.handler_observed,
        visible: fact.visible,
        focused: fact.focused,
        editable: fact.editable,
    };
    ledger
        .admit_input(now, receipt.clone())
        .map_err(|e| e.to_string())?;
    ledger.commit_owner_record(record)?;
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input() -> FinanceNativeInput {
        FinanceNativeInput {
            request: InputRequest {
                action_id: "query".into(),
                view: ViewIdentity {
                    id: "retained-finance".into(),
                    epoch: 3,
                },
                source_id: "source".into(),
                baseline_revision: 4,
                input_serial: 2,
                layout_epoch: 7,
            },
            content_sha256: digest(b"expected"),
            revision: 4,
            layout_epoch: 8,
            handler_observed: true,
            update_painted: false,
            visible: true,
            focused: true,
            editable: true,
        }
    }
    #[test]
    fn handler_is_not_a_matching_painted_update() {
        let mut fact = input();
        let view = fact.request.view.clone();
        fact.observe_painted_update(&view, Some("query"), 4, 8, "expected", true, true);
        assert!(!fact.update_painted);
        fact.observe_painted_update(&view, Some("query"), 4, 9, "expected", true, true);
        assert!(fact.update_painted);
        assert_eq!(fact.layout_epoch, 9);
    }
    #[test]
    fn stale_hidden_unfocused_or_changed_input_cannot_be_promoted() {
        for change in 0..7 {
            let mut fact = input();
            let mut view = fact.request.view.clone();
            if change == 0 {
                view.epoch += 1;
            }
            fact.observe_painted_update(
                &view,
                Some(if change == 1 { "other" } else { "query" }),
                if change == 2 { 5 } else { 4 },
                9,
                if change == 3 { "other" } else { "expected" },
                change != 4,
                change != 5,
            );
            if change == 6 {
                assert!(fact.update_painted);
            } else {
                assert!(!fact.update_painted);
            }
        }
    }
}
