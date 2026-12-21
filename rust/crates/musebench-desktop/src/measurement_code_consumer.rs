//! Joins evidence captured by the retained Code owner into its original ledger.
//! The caller owns scheduling, focus and source admission; no evidence is minted here.
use crate::continuation_measurement_code::{CodeDraftFacts, CodeHistoryFacts, CodeSaveAdmissionFacts, CodeSavePersistenceFacts, CodeSelectFacts};
use crate::continuation_measurement_contract::{MeasurementAction, MeasurementOperation, MeasurementOwner};
use crate::continuation_measurement_ledger::{ActionReceipt, InputReceipt, MeasurementLedger, OwnerRecord, code_save_request_from_facts, code_save_completion_from_facts};

fn error(e: impl std::fmt::Display) -> String { e.to_string() }

pub(crate) fn admit_select(ledger: &mut MeasurementLedger, now: u64, action: &MeasurementAction, facts: &CodeSelectFacts) -> Result<(), String> {
    if facts.action_id != action.id || !matches!(action.operation, MeasurementOperation::CodeSelect(_)) { return Err("Code selection action mismatch".into()); }
    let record = ledger.prepare_owner_record(OwnerRecord::CodeSelect(facts))?;
    ledger.admit_action(now, ActionReceipt { observation:record.observation(), action_id:action.id.clone(), operation:action.operation.clone(), owner:MeasurementOwner::Code, view:facts.paint.view.clone(), source_id:facts.owner.source_id.clone(), baseline_revision:facts.baseline_revision, revision:facts.applied.state_revision.0, layout_epoch:facts.paint.serial }).map_err(error)?;
    ledger.commit_owner_record(record)
}

pub(crate) fn admit_history(ledger: &mut MeasurementLedger, now: u64, action: &MeasurementAction, facts: &CodeHistoryFacts) -> Result<(), String> {
    if facts.action_id != action.id || !matches!(action.operation, MeasurementOperation::CodeHistoryPrepend(_)) { return Err("Code history action mismatch".into()); }
    let record = ledger.prepare_owner_record(OwnerRecord::CodeHistory(facts))?;
    ledger.admit_action(now, ActionReceipt { observation:record.observation(), action_id:action.id.clone(), operation:action.operation.clone(), owner:MeasurementOwner::Code, view:facts.owner.view.clone(), source_id:facts.owner.source_id.clone(), baseline_revision:facts.baseline_revision, revision:facts.revision, layout_epoch:facts.layout_epoch }).map_err(error)?;
    ledger.commit_owner_record(record)
}

pub(crate) fn admit_draft(ledger: &mut MeasurementLedger, now: u64, action: &MeasurementAction, facts: &CodeDraftFacts) -> Result<(), String> {
    let input = &facts.input;
    if input.action_id != action.id || !matches!(action.operation, MeasurementOperation::CodeDraft(_)) || facts.persistence.admission.action_id != action.id { return Err("Code draft action mismatch".into()); }
    let revision = facts.persistence.shelf.draft_revision.0;
    let record = ledger.prepare_owner_record(OwnerRecord::CodeInput(input))?;
    ledger.admit_input(now, InputReceipt { observation:record.observation(), action_id:action.id.clone(), view:input.owner.view.clone(), source_id:input.owner.source_id.clone(), revision, input_serial:input.input_serial, content_sha256:input.text_sha256.clone(), layout_epoch:input.layout_epoch, handler_observed:true, visible:true, focused:true, editable:true }).map_err(error)?;
    ledger.commit_owner_record(record)?;
    let record = ledger.prepare_owner_record(OwnerRecord::CodeDraft(facts))?;
    ledger.admit_action(now, ActionReceipt { observation:record.observation(), action_id:action.id.clone(), operation:action.operation.clone(), owner:MeasurementOwner::Code, view:input.owner.view.clone(), source_id:input.owner.source_id.clone(), baseline_revision:input.baseline_revision, revision, layout_epoch:facts.persistence.layout_epoch }).map_err(error)?;
    ledger.commit_owner_record(record)
}

pub(crate) fn arm_save(ledger: &mut MeasurementLedger, now: u64, facts: &CodeSaveAdmissionFacts) -> Result<(), String> {
    ledger.arm_code_save(now, code_save_request_from_facts(facts)?).map_err(error)
}
pub(crate) fn admit_save(ledger: &mut MeasurementLedger, now: u64, action: &MeasurementAction, facts: &CodeSavePersistenceFacts) -> Result<(), String> {
    if facts.admission.action_id != action.id || action.operation != MeasurementOperation::CodeSave { return Err("Code save action mismatch".into()); }
    let a = &facts.admission;
    let record = ledger.prepare_owner_record(OwnerRecord::CodeSaveCompletion(facts))?;
    ledger.admit_code_save(now, ActionReceipt { observation:record.observation(), action_id:action.id.clone(), operation:action.operation.clone(), owner:MeasurementOwner::Code, view:a.owner.view.clone(), source_id:a.owner.source_id.clone(), baseline_revision:a.baseline_revision, revision:facts.shelf.draft_revision.0, layout_epoch:facts.layout_epoch }, code_save_completion_from_facts(facts)?).map_err(error)?;
    ledger.commit_owner_record(record)
}

use crate::code_context::CodeContextView;
use crate::continuation_measurement_code::{CodeInputClock, CodeSelectAttachment, CodeSaveAttachment};
use crate::continuation_measurement_contract::{PhaseSource, ValidatedMeasurementPlan};
use gpui_kit::{Context, Window};
use musebench_core::code_protocol::Target;

#[derive(Clone, Debug)]
pub(crate) struct InputInstruction {
    pub request: crate::continuation_measurement_ledger::InputRequest,
    pub action: MeasurementAction,
    pub action_id: String,
    pub view_id: String,
    pub view_epoch: u64,
    pub input_serial: u64,
    pub text: String,
}
enum Pending { Select(MeasurementAction), HistoryReturn(MeasurementAction), History(MeasurementAction), DraftReturn(MeasurementAction), DraftPrepare(MeasurementAction), Draft(MeasurementAction), Save(MeasurementAction) }

/// One scheduler for the retained CodeContext and its already-started ledger.
pub(crate) struct CodeMeasurementConsumer {
    plan: ValidatedMeasurementPlan,
    clock: CodeInputClock,
    origin_ms: u64,
    targets: [Target; 5],
    pending: Option<Pending>,
    instruction: Option<InputInstruction>,
    instruction_ready: bool,
    trace_seen: u32,
    last_poll_ms: Option<u64>,
    draft_prepare_started: Option<(u16,u64)>,
}
impl CodeMeasurementConsumer {
    pub(crate) fn new(plan: ValidatedMeasurementPlan, clock: CodeInputClock, origin_ms: u64) -> Result<Self,String> {
        if plan.profile_id() != "code-active120" || !matches!(plan.phase_source(), PhaseSource::GuardedCode { .. }) { return Err("guarded Code plan required".into()); }
        let targets = std::array::from_fn(|index| Target { project_id:if index==0 { "fixture-project-history".into() } else { format!("fixture-project-stream-{}",index-1) }, task_id:Some(if index==0 { "fixture-history".into() } else { format!("fixture-stream-{}",index-1) }) });
        Ok(Self { plan,clock,origin_ms,targets,pending:None,instruction:None,instruction_ready:false,trace_seen:0,last_poll_ms:None,draft_prepare_started:None })
    }
    pub(crate) fn input_instruction(&self) -> Option<&InputInstruction> { if self.instruction_ready { self.instruction.as_ref() } else { None } }
    pub(crate) fn draft_focus_action(&self) -> Option<&str> {
        match &self.pending { Some(Pending::DraftPrepare(action)) => Some(&action.id), _ => None }
    }
    // Bounded fixed labels only; never log identities, payloads, or source data.
    fn trace_once(&mut self, bit: u32, label: &'static str, now: u64, ledger: &MeasurementLedger) {
        if self.trace_seen & bit == 0 {
            self.trace_seen |= bit;
            let snapshot = ledger.snapshot();
            let cycle = self.plan.actions().get(snapshot.actions_completed).map(|action| action.cycle).unwrap_or(0);
            eprintln!("measurement-code: stage=active wait={label} elapsed_ms={} cycle={cycle} actions={} buckets={}", now.saturating_sub(self.origin_ms), snapshot.actions_completed, snapshot.buckets_completed);
        }
    }
    fn admit_activity(&mut self, now:u64, ledger:&mut MeasurementLedger, chat:&mut CodeContextView, window:&mut Window, cx:&mut Context<CodeContextView>) -> Result<(),String> {
        use crate::continuation_measurement_ledger::{ActivityOwnerFacts,ActivityReceipt};
        let Some((bucket,progress,owner,action_id,view,source_id,action_observation))=ledger.measurement_activity_candidate(now) else { self.trace_once(1, "action-candidate", now, ledger); return Ok(()); };
        if owner != MeasurementOwner::Code { return Err("unexpected Code activity owner".into()); }
        let Some(paint)=chat.measurement_activity_paint(&view,&source_id,window,cx) else { self.trace_once(2, "matching-paint", now, ledger); return Ok(()); };
        if !ledger.measurement_activity_paint_is_fresh(&view,paint) { self.trace_once(4, "fresh-paint", now, ledger); return Ok(()); }
        let facts=ActivityOwnerFacts {action_id,action_observation,bucket,progress,view:view.clone(),source_id,paint_serial:paint};
        let record=ledger.prepare_owner_record(OwnerRecord::Activity(&facts))?;
        ledger.admit_activity(now,ActivityReceipt {observation:record.observation(),bucket_index:bucket,progress,owner,view,layout_epoch:paint}).map_err(error)?;
        ledger.commit_owner_record(record)?;
        self.trace_once(8, "activity-admitted", now, ledger);
        Ok(())
    }
    pub(crate) fn poll(&mut self, now:u64, ledger:&mut MeasurementLedger, chat:&mut CodeContextView, window:&mut Window, cx:&mut Context<CodeContextView>) -> Result<Option<InputInstruction>,String> {
        let stage = match &self.pending {
            None => "due", Some(Pending::Select(_)) => "select",
            Some(Pending::HistoryReturn(_)) => "history-return", Some(Pending::History(_)) => "history",
            Some(Pending::DraftReturn(_)) => "draft-return", Some(Pending::DraftPrepare(_)) => "draft-prepare",
            Some(Pending::Draft(_)) => "draft-persistence", Some(Pending::Save(_)) => "explicit-save",
        };
        // poll_inner takes the pending action before checking its evidence. Keep
        // only its public schedule coordinates for diagnostics on an early Err.
        let draft_context = match &self.pending {
            Some(Pending::DraftReturn(action)|Pending::DraftPrepare(action)|Pending::Draft(action)) => Some((action.index, action.cycle)),
            _ => None,
        };
        let result = self.poll_inner(now, ledger, chat, window, cx);
        if let Err(e) = &result {
            let category = match e.as_str() {
                "autosave composer unavailable" | "autosave composer absent" | "draft composer absent" => "composer",
                "input not currently ready" | "invalid input arm" | "invalid canonical save arm" => "arm",
                "input owner cannot be rebound" | "input observer already belongs to another owner" | "input owner or lifecycle changed" | "save owner or lifecycle changed" => "owner",
                "autosave original input mismatch" | "autosave admission lacks the exact original input payload" => "input",
                "save current payload changed" | "save shelf serial superseded" => "persistence",
                "fixed action deadline missed" | "input deadline elapsed" | "save deadline elapsed" => "deadline",
                "Code input arm unavailable" => "input-arm",
                _ => crate::continuation_measurement_code::draft_failure_diagnostic(e).unwrap_or("other"),
            };
            eprintln!("measurement-code: stage={stage} failure={category}");
            if let Some((action_index,cycle))=draft_context {
                let wait=self.draft_prepare_started.filter(|(index,_)|*index==action_index).map(|(_,start)|now.saturating_sub(start));
                eprintln!("measurement-draft: cycle={cycle} phase_elapsed_ms={} prepare_wait_ms={wait:?}",now.saturating_sub(self.origin_ms));
                chat.measurement_draft_wait_diagnostic(&self.targets[cycle as usize % self.targets.len()],window,cx);
            }
        }
        result
    }
    fn poll_inner(&mut self, now:u64, ledger:&mut MeasurementLedger, chat:&mut CodeContextView, window:&mut Window, cx:&mut Context<CodeContextView>) -> Result<Option<InputInstruction>,String> {
        if let Some(previous)=self.last_poll_ms {
            if now.saturating_sub(previous)>1000 && self.trace_seen & 67108864 == 0 {
                eprintln!("measurement-code: stage=active wait=poll-gap gap_ms={} elapsed_ms={}",now.saturating_sub(previous),now.saturating_sub(self.origin_ms));
                self.trace_seen |= 67108864;
            }
        }
        self.last_poll_ms=Some(now);
        if now.saturating_sub(self.origin_ms)>=4000 { self.trace_once(134217728,"first-4s-tick",now,ledger); }
        let due = ledger.due_action(now).map_err(error)?;
        if self.pending.is_none() {
            let Some(action)=due else {
                self.admit_activity(now,ledger,chat,window,cx)?;
                if ledger.snapshot().actions_completed == self.plan.actions().len() {
                    chat.retire_finished_history_guard().map_err(error)?;
                }
                return Ok(self.instruction.clone());
            };
            self.pending=Some(match action.operation {
                MeasurementOperation::CodeSelect(_) => {
                    let owner=chat.measurement_owner(false).map_err(error)?;
                    chat.measurement_attach_select(CodeSelectAttachment { plan:self.plan.clone(),owner,targets:self.targets.clone(),clock:self.clock.clone(),origin_ms:self.origin_ms }).map_err(error)?;
                    if !chat.measurement_arm_select(&action).map_err(error)? { self.trace_once(32, "select-pre-enqueue", now, ledger); return Ok(None); }
                    self.trace_once(64, "select-admitted", now, ledger); cx.notify(); Pending::Select(action)
                }
                MeasurementOperation::CodeHistoryPrepend(_) => { self.trace_once(8192, "history-due", now, ledger); Pending::HistoryReturn(action) },
                MeasurementOperation::CodeDraft(_) => Pending::DraftReturn(action),
                MeasurementOperation::CodeSave => {
                    let owner=chat.measurement_owner(true).map_err(error)?;
                    let Some((baseline,floor))=chat.measurement_composer_baseline(cx) else {return Err("save composer unavailable".into());};
                    chat.measurement_attach_save(CodeSaveAttachment {plan:self.plan.clone(),owner,targets:self.targets.clone(),clock:self.clock.clone(),origin_ms:self.origin_ms},cx).map_err(error)?;
                    if !chat.measurement_arm_save(&action,baseline,floor,window,cx).map_err(error)? { return Ok(None); }
                    let facts=chat.measurement_save_admission().ok_or("save admission unavailable")?; arm_save(ledger,now,&facts)?; Pending::Save(action)
                }
                _ => return Err("non-Code action in Code consumer".into()),
            });
        }
        let Some(pending)=self.pending.take() else { return Ok(None); };
        self.pending=match pending {
            Pending::Select(action) => match chat.measurement_take_select_facts().map_err(error)? { Some(facts)=>{admit_select(ledger,now,&action,&facts)?;self.trace_once(128, "select-complete", now, ledger);chat.measurement_release_select();None},None=>{match chat.measurement_select_wait_stage() {
                "selection-response" => self.trace_once(256,"selection-response",now,ledger),
                "snapshot-admission" => self.trace_once(512,"snapshot-admission",now,ledger),
                "snapshot-response" => self.trace_once(1024,"snapshot-response",now,ledger),
                "selection-paint" => self.trace_once(2048,"selection-paint",now,ledger),
                _ => self.trace_once(4096,"selection-owner",now,ledger),
            };Some(Pending::Select(action))} },
            Pending::HistoryReturn(action) => {
                // Two bounded checkpoints distinguish a transient first paint
                // from a persistent window/selection or service admission stall.
                let elapsed=now.saturating_sub(self.origin_ms);
                for (at,bit,label) in [(8000,4194304,"history-checkpoint-8s"),(14000,8388608,"history-checkpoint-14s")] {
                    if elapsed>=at && self.trace_seen & bit == 0 {
                        chat.measurement_return_wait_diagnostic(&self.targets[0]);
                        chat.measurement_position_wait_diagnostic();
                        chat.measurement_arm_wait_diagnostic();
                        self.trace_once(bit,label,now,ledger);
                    }
                }
                if !chat.measurement_return_target(&self.targets[0]).map_err(error)? {
                    if self.trace_seen & 16384 == 0 { chat.measurement_return_wait_diagnostic(&self.targets[0]); }
                    self.trace_once(16384, "history-return", now, ledger); Some(Pending::HistoryReturn(action))
                }
                else if !chat.measurement_history_guard_ready().map_err(error)? { if self.trace_seen & 16 == 0 { chat.measurement_history_wait_diagnostic(); } self.trace_once(16, "history-guard", now, ledger); Some(Pending::HistoryReturn(action)) }
                else if !chat.measurement_position_history(cx).map_err(error)? {
                    if self.trace_seen & 32768 == 0 { chat.measurement_position_wait_diagnostic(); }
                    self.trace_once(32768, "history-position", now, ledger); Some(Pending::HistoryReturn(action))
                }
                else if !chat.measurement_history_armable() {
                    if self.trace_seen & 65536 == 0 { chat.measurement_arm_wait_diagnostic(); }
                    self.trace_once(65536, "history-admission-gate", now, ledger); Some(Pending::HistoryReturn(action))
                }
                else if let Some(source)=chat.measurement_history_snapshot().map_err(error)? {
                    if self.trace_seen & 268435456 == 0 { chat.measurement_arm_wait_diagnostic(); self.trace_once(268435456,"history-admission-candidates",now,ledger); }
                    let owner=chat.measurement_owner(false).map_err(error)?;
                    if !chat.measurement_arm_history(&action,owner,source).map_err(error)? { self.trace_once(131072, "history-pre-enqueue", now, ledger); Some(Pending::HistoryReturn(action)) }
                    else {self.trace_once(262144, "history-admitted", now, ledger);cx.notify();Some(Pending::History(action))}
                } else { self.trace_once(524288, "history-source-snapshot", now, ledger); Some(Pending::HistoryReturn(action)) }
            }
            Pending::History(action) => {
                let elapsed=now.saturating_sub(self.origin_ms);
                for (at,bit,label) in [(8000,16777216,"history-completion-checkpoint-8s"),(14000,33554432,"history-completion-checkpoint-14s")] {
                    if elapsed>=at && self.trace_seen & bit == 0 {
                        chat.measurement_completion_wait_diagnostic();
                        self.trace_once(bit,label,now,ledger);
                    }
                }
                if !chat.measurement_history_guard_ready().map_err(error)? {
                    if self.trace_seen & 16 == 0 { chat.measurement_history_wait_diagnostic(); } self.trace_once(16, "history-guard", now, ledger); Some(Pending::History(action))
                } else {
                    // Take the H3 snapshot only after the current guard settles;
                    // facts recheck that same lease/revision and final barrier.
                    let source=chat.measurement_history_snapshot().map_err(error)?;
                    match chat.measurement_take_history_facts(source.as_ref()).map_err(error)? {Some(facts)=>{admit_history(ledger,now,&action,&facts)?;self.trace_once(1048576, "history-complete", now, ledger);None},None=>{if source.is_some() && chat.measurement_request_history_repaint(cx) { self.trace_once(536870912, "history-repaint-requested", now, ledger); } if self.trace_seen & 2097152 == 0 { chat.measurement_completion_wait_diagnostic(); } self.trace_once(2097152, "history-completion", now, ledger);Some(Pending::History(action))}}
                }
            }
            Pending::DraftReturn(action) => {
                let target=&self.targets[action.cycle as usize % 5];
                if !chat.measurement_return_target(target).map_err(error)? {Some(Pending::DraftReturn(action))}
                else if !chat.measurement_draft_attachable(cx) { Some(Pending::DraftReturn(action)) }
                else {
                    let owner=chat.measurement_owner(true).map_err(error)?;
                    chat.measurement_attach_draft(CodeSaveAttachment {plan:self.plan.clone(),owner,targets:self.targets.clone(),clock:self.clock.clone(),origin_ms:self.origin_ms},cx).map_err(error)?;
                    cx.notify();
                    self.draft_prepare_started=Some((action.index,now));
                    Some(Pending::DraftPrepare(action))
                }
            }
            Pending::DraftPrepare(action) => {
                if !chat.measurement_draft_armable(window,cx).map_err(error)? { Some(Pending::DraftPrepare(action)) }
                else {
                    let q=chat.measurement_arm_draft(&action,window,cx).map_err(error)?; ledger.arm_input(now,q.clone()).map_err(error)?;
                    self.instruction=Some(InputInstruction {request:q.clone(),action:action.clone(),action_id:q.action_id,view_id:q.view.id,view_epoch:q.view.epoch,input_serial:q.input_serial,text:action.operation.input_text().ok_or("draft text absent")?.to_owned()});
                    Some(Pending::Draft(action))
                }
            }
            Pending::Draft(action) => match chat.measurement_take_draft_facts(cx).map_err(error)? {Some(facts)=>{admit_draft(ledger,now,&action,&facts)?;chat.measurement_release_draft();self.instruction=None;self.instruction_ready=false;self.draft_prepare_started=None;None},None=>Some(Pending::Draft(action))},
            Pending::Save(action) => match chat.measurement_take_save_facts(cx).map_err(error)? {Some(facts)=>{admit_save(ledger,now,&action,&facts)?;chat.measurement_release_save();None},None=>Some(Pending::Save(action))},
        };
        self.admit_activity(now,ledger,chat,window,cx)?;
        if matches!(self.pending,Some(Pending::Draft(_))) {
            // Taking the genuine input evidence clears the composer arm. The
            // draft remains pending until its autosave, causal read and paint
            // are joined, so an idle input observer is normal after capture.
            if chat.measurement_draft_input(window,cx).map_err(error)?.is_some() {
                self.instruction_ready=false;
                return Ok(None);
            }
            self.instruction_ready=false;
            return match chat.measurement_draft_status(window,cx).map_err(error)? {
                crate::continuation_measurement_code::CodeArmStatus::Armed => { self.instruction_ready=true; Ok(self.instruction.clone()) },
                crate::continuation_measurement_code::CodeArmStatus::Pending | crate::continuation_measurement_code::CodeArmStatus::Complete => Ok(None),
                crate::continuation_measurement_code::CodeArmStatus::Idle => Err("Code input arm unavailable".into()),
            };
        }
        Ok(None)
    }
}
