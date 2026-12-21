//! One retained Work destination. The original host and every mailbox outlive
//! all admitted work; only the shell's original drain receipt removes this view.
use crate::{
    continuation_shell::{
        LifecycleBindings, NativeSurface, SurfaceClose, SurfaceHooks, WorkConstructor,
    },
    editor_runtime::{
        EditorCloseState, EditorInitialization, EditorInitializationCleanup,
        EditorInitializationPoll, OwnedEditorRuntime, TrustedEditorSpec,
    },
    host_service::HostHandle,
    work_assets::WorkAssetsPanel,
    work_export::WorkExportPanel,
    work_jobs::{WorkAuxCloseState, WorkAuxRequests, WorkJobsPanel},
};
use gpui_kit::{component::button::Button, *};
use musebench_core::work_library::WorkNavigation;
use musebench_core::work_protocol::{
    WorkDocumentRead, WorkExportFormat, WorkJobCommand, WorkRequest,
};
use musebench_platform::{background::OwnerReceipt, profile::PilotProfile};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread::JoinHandle,
    time::Duration,
};

static NEXT_VIEW: AtomicU64 = AtomicU64::new(1);

fn merged_auxiliary_state(
    jobs: WorkAuxCloseState,
    export: Option<WorkAuxCloseState>,
) -> WorkAuxCloseState {
    export.map_or(jobs, |export| WorkAuxCloseState {
        pending: jobs.pending.saturating_add(export.pending),
        unknown: jobs.unknown || export.unknown,
        dirty: jobs.dirty || export.dirty,
    })
}

fn destination_receipt(
    owner_id: &str,
    editor: Option<EditorCloseState>,
    refused: bool,
    jobs: WorkAuxCloseState,
    assets: Option<WorkAuxCloseState>,
) -> Option<OwnerReceipt> {
    let editor = match editor {
        Some(EditorCloseState::Open) if refused => true,
        Some(EditorCloseState::Open | EditorCloseState::Pending) => return None,
        Some(EditorCloseState::Blocked(_)) => false,
        Some(EditorCloseState::Confirmed) | None => true,
    };
    let mut receipt = if editor && !jobs.unknown && !assets.is_some_and(|a| a.unknown) {
        OwnerReceipt::confirmed(owner_id)
    } else {
        OwnerReceipt::unknown(owner_id)
    };
    receipt.dirty = refused || jobs.dirty || assets.is_some_and(|a| a.dirty);
    if receipt.dirty {
        receipt.persisted = false;
    }
    Some(receipt)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Editor,
    Assets,
    Export,
    Jobs,
}

pub fn constructor(profile: Arc<PilotProfile>, generation: String, bundle_dir: PathBuf, lifecycle: LifecycleBindings) -> WorkConstructor {
    constructor_inner(profile, generation, bundle_dir, lifecycle, true)
}
// Test window has no Win32 HWND. The real owner and service channels still exist;
// only native file-dialog helpers are omitted in this routing fixture.
#[cfg(test)]
pub(crate) fn measurement_test_constructor(profile: Arc<PilotProfile>, generation: String, bundle_dir: PathBuf, lifecycle: LifecycleBindings) -> WorkConstructor {
    constructor_inner(profile, generation, bundle_dir, lifecycle, false)
}
fn constructor_inner(profile: Arc<PilotProfile>, generation: String, bundle_dir: PathBuf, lifecycle: LifecycleBindings, attach_files: bool) -> WorkConstructor {
    Rc::new(move |event, host, window, cx| {
        let (item_id, tab) = match event {
            WorkNavigation::OpenEditor(id) => (Some(id), Tab::Editor),
            WorkNavigation::OpenAssets(id) => (Some(id), Tab::Assets),
            WorkNavigation::OpenJobs(id) => (id, Tab::Jobs),
            WorkNavigation::OpenFinance | WorkNavigation::OpenSites => {
                return Err("work-destination-unavailable");
            }
        };
        let tab = if crate::native_work_golden::office_case() && tab == Tab::Editor {
            eprintln!("native-office-phase destination-created");
            Tab::Export
        } else { tab };
        let serial = NEXT_VIEW
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "view-identity-exhausted")?;
        // Opaque native identity never reuses an item's ID or a retired view.
        let view_id = format!(
            "native-work-{:x}-{serial}",
            Sha256::digest(generation.as_bytes())
        );
        let jobs_service = host
            .new_work_channel()
            .map_err(|_| "work-jobs-unavailable")?;
        let assets_service = item_id
            .as_ref()
            .map(|_| host.new_work_channel())
            .transpose()
            .map_err(|_| "work-assets-unavailable")?;
        let export_service = item_id
            .as_ref()
            .map(|_| host.new_work_channel())
            .transpose()
            .map_err(|_| "work-export-unavailable")?;
        let exports = export_service
            .zip(item_id.clone())
            .map(|(service, id)| cx.new(|_| WorkExportPanel::new(service, id)));
        let jobs = cx.new(|_| WorkJobsPanel::new(jobs_service, item_id.clone()));
        if attach_files { jobs.update(cx, |panel, _| panel.attach_files(host, profile.clone(), window))?; }
        let assets = assets_service
            .zip(item_id.clone())
            .map(|(service, id)| cx.new(|_| WorkAssetsPanel::new(service, id)));
        if attach_files { if let Some(panel) = &assets { panel.update(cx, |panel, _| panel.attach_files(host, profile.clone(), window))?; } }
        let golden_service = if crate::native_work_golden::enabled() {
            Some(
                host.new_work_channel()
                    .map_err(|_| "golden-work-source-unavailable")?,
            )
        } else {
            None
        };
        let entity = cx.new(|cx: &mut Context<WorkDestination>| {
            let destination = WorkDestination {
                host: host.clone(),
                profile: profile.clone(),
                generation: generation.clone(),
                bundle_dir: bundle_dir.clone(),
                owner_id: view_id.clone(),
                item_id,
                tab,
                jobs,
                assets,
                exports,
                runtime: None,
                initializing: None,
                preparing: None,
                visible: false,
                shown: false,
                measurement_editor_action: MeasurementEditorActionState::default(),
                measurement_editor_runtime: MeasurementEditorRuntimeState::default(),
                placed_bounds: None,
                closing: None,
                close_refused: false,
                error: None,
                started: false,
                golden: golden_service
                    .map(|service| GoldenWork::new(WorkAuxRequests::new(service))),
                continuation: if crate::continuation_workloads::surfaces::enabled() {
                    host.new_work_channel()
                        .ok()
                        .map(|service| ContinuationWork::new(WorkAuxRequests::new(service)))
                } else {
                    None
                },
            };
            cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if this
                    .update_in(cx, |this, window, cx| this.poll(window, cx))
                    .is_err()
                {
                    break;
                }
            })
            .detach();
            destination
        });
        if crate::native_work_golden::enabled() {
            let target = entity.downgrade();
            crate::native_work_golden::register(
                "editor",
                Rc::new(move |ticket, window, cx| {
                    target.update(cx, |view, cx| {
                        if crate::native_work_golden::office_case() {
                            view.golden_office_action(ticket, cx).map(|value| value.map(crate::native_work_golden::GoldenAdapterObservation::Office))
                        } else {
                            view.golden_action(ticket, window, cx).map(|value| value.map(crate::native_work_golden::GoldenAdapterObservation::Editor))
                        }
                    }).map_err(|_| "Golden Work owner closed".to_owned())?
                }),
            );
        }
        if crate::continuation_workloads::surfaces::enabled() {
            let owner = if entity.read(cx).item_id.as_deref()
                == Some("20261106-0000-4000-8000-000000000004")
            {
                "work-encoding"
            } else {
                "work-editor"
            };
            let target = entity.downgrade();
            crate::continuation_workloads::surfaces::register(
                owner,
                Rc::new(move |action, window, cx| {
                    target
                        .update(cx, |view, cx| view.continuation_action(action, window, cx))
                        .map_err(|_| "native editor owner closed".to_owned())?
                }),
            );
        }
        let close = entity.downgrade();
        let visibility = entity.downgrade();
        let snapshot = entity.downgrade();
        let resume = entity.downgrade();
        lifecycle.borrow_mut().insert(
            view_id.clone(),
            SurfaceHooks {
                visibility: Some(Rc::new(move |visible, _, cx| {
                    visibility
                        .update(cx, |this, cx| this.set_visible(visible, cx))
                        .unwrap_or(Err("work-owner-unavailable"))
                })),
                resume_close: Some(Rc::new(move |request, _, cx| {
                    resume
                        .update(cx, |this, cx| this.resume_close(request, cx))
                        .unwrap_or(false)
                })),
                snapshot: Some(Rc::new(move |cx| {
                    snapshot
                        .upgrade()
                        .map(|entity| entity.read(cx).snapshot(cx))
                        .unwrap_or(Value::Null)
                })),
            },
        );
        Ok(NativeSurface {
            view: entity.into(),
            owner_id: view_id,
            close: Rc::new(move |request, _, cx| {
                close
                    .update(cx, |this, cx| this.close(request, cx))
                    .ok()
                    .flatten()
            }),
        })
    })
}

struct ContinuationWork {
    requests: WorkAuxRequests,
    action: Option<crate::continuation_workloads::surfaces::Action>,
    started: bool,
    value: Option<Result<Value, String>>,
    baseline: Option<u64>,
    reopened: bool,
    reopening: bool,
    job: Option<String>,
    input_during_job: bool,
}
impl ContinuationWork {
    fn new(requests: WorkAuxRequests) -> Self {
        Self {
            requests,
            action: None,
            started: false,
            value: None,
            baseline: None,
            reopened: false,
            reopening: false,
            job: None,
            input_during_job: false,
        }
    }
}

struct GoldenWork {
    requests: WorkAuxRequests,
    ticket: Option<crate::native_work_golden::GoldenTicket>,
    started: bool,
    done: bool,
    observer: Option<crate::native_work_golden_observer::NativeGoldenObserver>,
    closing_binding: Option<crate::native_work_golden::ViewBinding>,
    export_started: bool,
    export_job: Option<(String,u64)>,
    export_receipt: Option<Value>,
    close_failures: crate::editor_runtime::CloseFailureLog,
    unknown: bool,
}
impl GoldenWork {
    fn new(requests: WorkAuxRequests) -> Self {
        Self {
            requests,
            ticket: None,
            started: false,
            done: true,
            observer: None,
            closing_binding: None,
            export_started: false,
            export_job: None,
            export_receipt: None,
            close_failures: crate::editor_runtime::CloseFailureLog::default(),
            unknown: false,
        }
    }
}
fn measurement_editor_probe_ready(
    value: &Value,
    action: &str,
    view: &str,
    epoch: u64,
    serial: u64,
) -> bool {
    value["actionId"] == action
        && value["viewId"] == view
        && value["epoch"] == epoch
        && value["inputSerial"] == serial
        && value["listenerArmed"] == true
        && value["focused"] == true
        && value["visible"] == true
        && value["editable"] == true
}
fn measurement_input_exposable(
    failed: bool,
    closing: bool,
    owner_error: bool,
    ready: bool,
) -> bool {
    !failed && !closing && !owner_error && ready
}
#[derive(Debug, PartialEq, Eq)]
enum MeasurementCloseAttempt {
    Pending,
    Unknown,
    Submitted(bool),
}
fn measurement_failed_close_attempt(
    status: crate::editor_runtime::MeasurementFailureCloseStatus,
    submit: impl FnOnce() -> bool,
) -> MeasurementCloseAttempt {
    use crate::editor_runtime::MeasurementFailureCloseStatus as Status;
    match status {
        Status::Pending => MeasurementCloseAttempt::Pending,
        Status::Unknown => MeasurementCloseAttempt::Unknown,
        Status::Ready => MeasurementCloseAttempt::Submitted(submit()),
    }
}
fn route_editor_input_owned(
    now: u64,
    ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
    action: &crate::continuation_measurement_contract::MeasurementAction,
    evidence: crate::continuation_measurement_editor_proof::EditorInputEvidence,
) -> Result<crate::continuation_measurement_editor_proof::EditorInputPermit, String> {
    let prepared = ledger.prepare_owner_record(crate::continuation_measurement_ledger::OwnerRecord::EditorInput(&evidence))?;
    let observation = prepared.observation();
    let receipt = crate::continuation_measurement_ledger::InputReceipt { observation, action_id:evidence.action_id, view:evidence.view, source_id:evidence.source_id, revision:evidence.revision, input_serial:evidence.input_serial, content_sha256:evidence.content_sha256, layout_epoch:evidence.layout_epoch, handler_observed:true, visible:true, focused:true, editable:true };
    let permit = route_editor_input(now, ledger, action, receipt)?;
    ledger.commit_owner_record(prepared)?;
    Ok(permit)
}
fn route_editor_completion_owned(
    now: u64,
    ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
    action: &crate::continuation_measurement_contract::MeasurementAction,
    baseline_revision: u64,
    proof: crate::continuation_measurement_editor_proof::EditorCompletionProof,
) -> Result<(), String> {
    let p = &proof.observation.facts.snapshot;
    let prepared = ledger.prepare_owner_record(crate::continuation_measurement_ledger::OwnerRecord::EditorCompletion(&proof.observation.facts))?;
    let receipt = crate::continuation_measurement_ledger::ActionReceipt { observation:prepared.observation(), action_id:action.id.clone(), operation:action.operation.clone(), owner:crate::continuation_measurement_contract::MeasurementOwner::Editor, view:p.view.clone(), source_id:p.source_id.clone(), baseline_revision, revision:p.saved_revision, layout_epoch:p.paint_serial };
    route_editor_completion(now, ledger, action, receipt, proof)?;
    ledger.commit_owner_record(prepared)
}
fn route_editor_open_owned(
    now: u64,
    ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
    action: &crate::continuation_measurement_contract::MeasurementAction,
    proof: crate::continuation_measurement_editor_proof::EditorOpenProof,
) -> Result<(), String> {
    let prepared = ledger.prepare_owner_record(crate::continuation_measurement_ledger::OwnerRecord::EditorOpen(proof.facts()))?;
    route_editor_open(now, ledger, action, prepared.observation(), proof)?;
    ledger.commit_owner_record(prepared)
}
fn route_editor_open(
    now: u64,
    ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
    action: &crate::continuation_measurement_contract::MeasurementAction,
    observation: crate::continuation_measurement_ledger::Observation,
    proof: crate::continuation_measurement_editor_proof::EditorOpenProof,
) -> Result<(), String> {
    use crate::continuation_measurement_contract::{MeasurementOperation, MeasurementOwner};
    use crate::continuation_measurement_ledger::ActionReceipt;
    if action.operation != MeasurementOperation::EditorOpen {
        return Err("editor open action mismatch".into());
    }
    let p = proof.facts();
    let receipt = ActionReceipt {
        observation,
        action_id: action.id.clone(),
        operation: action.operation.clone(),
        owner: MeasurementOwner::Editor,
        view: p.view.clone(),
        source_id: p.source_id.clone(),
        baseline_revision: p.saved_revision,
        revision: p.saved_revision,
        layout_epoch: p.paint_serial,
    };
    ledger
        .admit_editor_open(now, receipt, proof)
        .map_err(|e| e.to_string())
}
fn route_editor_baseline(
    now: u64,
    ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
    action: &crate::continuation_measurement_contract::MeasurementAction,
    proof: crate::continuation_measurement_editor_proof::EditorMutationProof,
) -> Result<(), String> {
    if proof.facts.snapshot.action_id != action.id {
        return Err("editor baseline action mismatch".into());
    }
    ledger
        .arm_editor(now, &action.id, proof)
        .map_err(|e| e.to_string())
}
fn route_editor_input(
    now: u64,
    ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
    action: &crate::continuation_measurement_contract::MeasurementAction,
    receipt: crate::continuation_measurement_ledger::InputReceipt,
) -> Result<crate::continuation_measurement_editor_proof::EditorInputPermit, String> {
    if receipt.action_id != action.id
        || !matches!(
            &action.operation,
            crate::continuation_measurement_contract::MeasurementOperation::EditorTitle(_)
        )
    {
        return Err("editor input action mismatch".into());
    }
    ledger
        .admit_editor_input(now, receipt)
        .map_err(|e| e.to_string())
}
fn route_editor_completion(
    now: u64,
    ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
    action: &crate::continuation_measurement_contract::MeasurementAction,
    receipt: crate::continuation_measurement_ledger::ActionReceipt,
    proof: crate::continuation_measurement_editor_proof::EditorCompletionProof,
) -> Result<(), String> {
    if receipt.action_id != action.id || receipt.operation != action.operation {
        return Err("editor completion action mismatch".into());
    }
    ledger
        .admit_editor(now, receipt, proof)
        .map_err(|e| e.to_string())
}
// Finite private dispatcher stages; no external script or owner authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MeasurementEditorStep {
    StartOpen,
    PollOpen,
    StartBaseline,
    PollBaseline,
    ArmInput,
    PollInput,
    StartAfterInput,
    Command,
    StartAfterCommand,
    PollCompletion,
}
// The existing destination retains one in-flight canonical editor action.
#[derive(Default)]
struct MeasurementEditorActionState {
    active: Option<crate::continuation_measurement_contract::MeasurementAction>,
    last_completed: Option<u16>,
    step: Option<MeasurementEditorStep>,
    failed: bool,
}
impl MeasurementEditorActionState {
    fn poll_editor_step(
        &mut self,
        now: u64,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        mut run: impl FnMut(
            MeasurementEditorStep,
            &crate::continuation_measurement_contract::MeasurementAction,
            &mut crate::continuation_measurement_ledger::MeasurementLedger,
        ) -> Result<bool, String>,
    ) -> Result<bool, String> {
        use self::MeasurementEditorStep as Step;
        use crate::continuation_measurement_contract::MeasurementOperation as Op;
        if self.failed {
            return Err("editor measurement already failed".into());
        }
        let result = (|| {
            // Every pending poll rechecks the unchanged ledger clock/deadline.
            let Some(action) = ledger.due_action(now).map_err(|e| e.to_string())? else {
                if self.active.is_some() {
                    return Err("editor active action is no longer due".into());
                }
                return Ok(false);
            };
            if !matches!(
                &action.operation,
                Op::EditorOpen
                    | Op::EditorTitle(_)
                    | Op::EditorUndo
                    | Op::EditorRedo
                    | Op::EditorSave
            ) {
                if self.active.is_some() {
                    return Err("editor active action changed owner".into());
                }
                return Ok(false);
            }
            if self.active.is_none() {
                self.begin(&action).map_err(str::to_owned)?;
            }
            if self.active.as_ref() != Some(&action) {
                return Err("editor current action changed".into());
            }
            let step = *self
                .step
                .get_or_insert(if action.operation == Op::EditorOpen {
                    Step::StartOpen
                } else {
                    Step::StartBaseline
                });
            let before = ledger.snapshot().actions_completed;
            if !run(step, &action, ledger)? {
                return Ok(false);
            }
            match step {
                Step::PollOpen | Step::PollCompletion => {
                    if before.checked_add(1) != Some(ledger.snapshot().actions_completed) {
                        return Err("editor completion did not advance ledger".into());
                    }
                    self.completed(&action).map_err(str::to_owned)?;
                    self.step = None;
                    Ok(true)
                }
                _ => {
                    if ledger.snapshot().actions_completed != before {
                        return Err("editor advanced before completion".into());
                    }
                    self.step = Some(match step {
                        Step::StartOpen => Step::PollOpen,
                        Step::StartBaseline => Step::PollBaseline,
                        Step::PollBaseline if matches!(&action.operation, Op::EditorTitle(_)) => {
                            Step::ArmInput
                        }
                        Step::PollBaseline => Step::Command,
                        Step::ArmInput => Step::PollInput,
                        Step::PollInput => Step::StartAfterInput,
                        Step::Command => Step::StartAfterCommand,
                        Step::StartAfterInput | Step::StartAfterCommand => Step::PollCompletion,
                        Step::PollOpen | Step::PollCompletion => unreachable!(),
                    });
                    Ok(false)
                }
            }
        })();
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn begin(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
    ) -> Result<(), &'static str> {
        use crate::continuation_measurement_contract::MeasurementOperation as Op;
        if self.active.is_some()
            || self.last_completed.is_some_and(|last| action.index <= last)
            || !matches!(
                &action.operation,
                Op::EditorOpen
                    | Op::EditorTitle(_)
                    | Op::EditorUndo
                    | Op::EditorRedo
                    | Op::EditorSave
            )
        {
            return Err("editor action unavailable or replayed");
        }
        self.active = Some(action.clone());
        Ok(())
    }
    fn completed(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
    ) -> Result<(), &'static str> {
        if self.active.as_ref() != Some(action) {
            return Err("editor completion differs from active action");
        }
        self.last_completed = Some(action.index);
        self.active = None;
        Ok(())
    }
    #[cfg(test)]
    fn admit_open(
        &mut self,
        now: u64,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        observation: crate::continuation_measurement_ledger::Observation,
        proof: crate::continuation_measurement_editor_proof::EditorOpenProof,
    ) -> Result<(), String> {
        let action = self.active.as_ref().ok_or("editor action absent")?.clone();
        route_editor_open(now, ledger, &action, observation, proof)?;
        self.completed(&action).map_err(str::to_owned)
    }
    #[cfg(test)]
    fn arm_baseline(
        &mut self,
        now: u64,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        proof: crate::continuation_measurement_editor_proof::EditorMutationProof,
    ) -> Result<(), String> {
        let action = self.active.as_ref().ok_or("editor action absent")?;
        route_editor_baseline(now, ledger, action, proof)
    }
    #[cfg(test)]
    fn admit_input(
        &mut self,
        now: u64,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        receipt: crate::continuation_measurement_ledger::InputReceipt,
    ) -> Result<crate::continuation_measurement_editor_proof::EditorInputPermit, String> {
        let action = self.active.as_ref().ok_or("editor action absent")?;
        route_editor_input(now, ledger, action, receipt)
    }
    #[cfg(test)]
    fn admit_completion(
        &mut self,
        now: u64,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        receipt: crate::continuation_measurement_ledger::ActionReceipt,
        proof: crate::continuation_measurement_editor_proof::EditorCompletionProof,
    ) -> Result<(), String> {
        let action = self.active.as_ref().ok_or("editor action absent")?.clone();
        route_editor_completion(now, ledger, &action, receipt, proof)?;
        self.completed(&action).map_err(str::to_owned)
    }
}
// Shared by the actual source callback and controlled test callback path.
fn measurement_command_activation_transition(
    armed: &mut bool,
    action: &crate::continuation_measurement_contract::MeasurementAction,
    view: &crate::continuation_measurement_ledger::ViewIdentity,
    serial: u64,
    value: &Value,
) -> Result<bool, String> {
    use crate::continuation_measurement_contract::MeasurementOperation as Op;
    let operation = match action.operation { Op::EditorUndo => "undo", Op::EditorRedo => "redo", Op::EditorSave => "save", _ => return Err("editor command operation changed".into()) };
    if value["actionId"] != action.id || value["operation"] != operation || value["viewId"] != view.id || value["epoch"] != view.epoch
        || value["commandSerial"] != serial || value["commandIssueGate"] != true || value["commandArmed"] != true
        || value["commandActivated"] != *armed || value["commandPremature"] == true || value["invoked"] == true
    { return Err("editor command callback changed".into()); }
    if !*armed {
        if value["commandTrusted"] == true { return Err("editor command before activation".into()); }
        *armed = true;
        return Ok(false);
    }
    Ok(true)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EditorCommandRequest {
    pub(crate) action_id: String,
    pub(crate) operation: crate::continuation_measurement_contract::MeasurementOperation,
    pub(crate) view: crate::continuation_measurement_ledger::ViewIdentity,
    pub(crate) source_id: String,
    pub(crate) command_serial: u64,
    pub(crate) layout_epoch: u64,
    pub(crate) baseline_revision: u64,
}
#[derive(Default)]
struct MeasurementEditorRuntimeState {
    baseline_revision: Option<u64>,
    edit_sequence: Option<u64>,
    next_input_serial: u64,
    input_request: Option<crate::continuation_measurement_ledger::InputRequest>,
    input_callback_received: bool,
    input_probe_ready: bool,
    operator_handoff_pending: bool,
    operator_handoff_consumed: bool,
    #[cfg(test)]
    operator_fixture_active: bool,
    #[cfg(test)]
    operator_fixture_outcomes: std::collections::VecDeque<Option<bool>>,
    #[cfg(test)]
    command_fixture_outcomes: std::collections::VecDeque<Option<bool>>,
    #[cfg(test)]
    command_fixture_active: bool,
    #[cfg(test)]
    command_callback_fixture: Option<std::collections::VecDeque<Option<Value>>>,
    next_command_serial: u64,
    command_serial: Option<u64>,
    command_issued: bool,
    command_arm_ack: bool,
    command_consumed: bool,
    command_layout: Option<u64>,
    command_view: Option<crate::continuation_measurement_ledger::ViewIdentity>,
    input_permit: Option<crate::continuation_measurement_editor_proof::EditorInputPermit>,
    #[cfg(test)]
    prepared_fixture_outcomes: Option<std::collections::VecDeque<Option<(crate::continuation_measurement_editor_proof::EditorOpenFacts, musebench_core::editor::EditorSource, String)>>>,
    prepared_pending: Option<(crate::continuation_measurement_contract::MeasurementAction, crate::continuation_measurement_ledger::ReceiptBinding, crate::continuation_measurement_runtime::PreparedEditorTarget)>,
    prepared_last_observer: u64,
    command: Option<crate::continuation_measurement_editor_proof::EditorCommandProof>,
}
pub(crate) struct WorkDestination {
    host: HostHandle,
    profile: Arc<PilotProfile>,
    generation: String,
    bundle_dir: PathBuf,
    owner_id: String,
    item_id: Option<String>,
    tab: Tab,
    jobs: Entity<WorkJobsPanel>,
    assets: Option<Entity<WorkAssetsPanel>>,
    exports: Option<Entity<WorkExportPanel>>,
    runtime: Option<OwnedEditorRuntime>,
    initializing: Option<EditorInitialization>,
    preparing: Option<JoinHandle<Result<TrustedEditorSpec, String>>>,
    visible: bool,
    shown: bool,
    measurement_editor_action: MeasurementEditorActionState,
    measurement_editor_runtime: MeasurementEditorRuntimeState,
    placed_bounds: Option<[f32; 4]>,
    closing: Option<String>,
    close_refused: bool,
    error: Option<&'static str>,
    started: bool,
    continuation: Option<ContinuationWork>,
    golden: Option<GoldenWork>,
}
// This is the placement gate used by the actual owner path. A cached, still
// eligible paint never reissues native placement. A failed change is hidden and
// fenced by the caller, regardless of whether the hide itself succeeds.
fn update_editor_placement(
    shown: &mut bool,
    cached: &mut Option<[f32; 4]>,
    rect: [f32; 4],
    apply: impl FnOnce() -> bool,
    hide: impl FnOnce() -> bool,
) -> Result<bool, ()> {
    if *shown && *cached == Some(rect) {
        return Ok(false);
    }
    if !apply() {
        *shown = false;
        *cached = None;
        let _ = hide();
        return Err(());
    }
    *shown = true;
    *cached = Some(rect);
    Ok(true)
}
impl WorkDestination {
    // Tests-first: the real owner must supply its current editor/item identity.
    pub(crate) fn measurement_editor_item(&self) -> Option<String> {
        if self.tab != Tab::Editor || !self.visible || self.closing.is_some() || self.close_refused || self.error.is_some() { return None; }
        self.item_id.clone()
    }
    #[cfg(test)]
    pub(crate) fn measurement_replace_item_fixture(&mut self, item: String) { self.item_id = Some(item); }
    // Read-only current native placement/paint witness; never a readiness receipt.
    pub(crate) fn measurement_editor_paint(&self, window: &Window) -> Option<(String, musebench_core::editor::EditorSource, u64)> {
        let item = self.measurement_editor_item()?;
        if !window.is_window_active() || !self.shown || self.placed_bounds.is_none() { return None; }
        let (source, serial) = self.runtime.as_ref()?.measurement_current_paint()?;
        Some((item, source, serial))
    }
    pub(crate) fn measurement_editor_owned_by(&self, owner: &str) -> bool {
        self.owner_id == owner && self.measurement_editor_item().is_some()
    }
    #[allow(dead_code)]
    fn measurement_editor_begin(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
    ) -> Result<(), &'static str> {
        if self.closing.is_some()
            || self.error.is_some()
            || self.item_id.is_none()
            || self.runtime.is_none()
        {
            return Err("editor owner unavailable");
        }
        self.measurement_editor_action.begin(action)
    }
    // Controlled callback outcomes exercise the real owner path; they do not
    // claim a native WebView or operating-system focus observation.
    #[cfg(test)]
    pub(crate) fn measurement_seed_operator_fixture(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        request: crate::continuation_measurement_ledger::InputRequest,
        outcomes: Vec<Option<bool>>,
    ) {
        self.measurement_editor_action.active = Some(action.clone());
        self.measurement_editor_action.step = Some(MeasurementEditorStep::PollInput);
        self.measurement_editor_runtime.input_request = Some(request);
        self.measurement_editor_runtime.input_probe_ready = true;
        self.measurement_editor_runtime.operator_fixture_active = true;
        self.measurement_editor_runtime.operator_fixture_outcomes = outcomes.into();
    }
    // Controlled observer results exercise the retained Work API, not a live WebView.
    #[cfg(test)]
    pub(crate) fn measurement_seed_prepared_observer_fixture(
        &mut self,
        outcomes: Vec<Option<(crate::continuation_measurement_editor_proof::EditorOpenFacts, musebench_core::editor::EditorSource, String)>>,
    ) {
        self.measurement_editor_runtime.prepared_fixture_outcomes = Some(outcomes.into());
    }
    // The test-only controlled observer does not claim a native paint.
    pub(crate) fn measurement_prepared_editor_ready(&self, window: &Window) -> bool {
        #[cfg(test)]
        if self.measurement_editor_runtime.prepared_fixture_outcomes.is_some() { return true; }
        self.measurement_editor_paint(window).is_some()
    }
    pub(crate) fn measurement_prepare_editor_target(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        phase: crate::continuation_measurement_ledger::ReceiptBinding,
        target: &crate::continuation_measurement_runtime::PreparedEditorTarget,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Result<Option<crate::continuation_measurement_editor_proof::PreparedEditorWitness>, String> {
        let result = self.measurement_prepare_editor_target_inner(action, phase, target, window);
        if result.is_err() {
            self.measurement_editor_action.failed = true;
            if let Some(runtime) = &mut self.runtime { runtime.fail_measurement_dispatch(); }
        }
        result
    }
    fn measurement_prepare_editor_target_inner(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        phase: crate::continuation_measurement_ledger::ReceiptBinding,
        target: &crate::continuation_measurement_runtime::PreparedEditorTarget,
        window: &mut Window,
    ) -> Result<Option<crate::continuation_measurement_editor_proof::PreparedEditorWitness>, String> {
        use crate::continuation_measurement_contract::{valid_hash, MeasurementOperation};
        if self.measurement_editor_action.failed || self.closing.is_some() || self.error.is_some()
            || action.operation != MeasurementOperation::EditorOpen || target.kind != "design"
            || !valid_hash(&target.document_sha256) || self.measurement_editor_item().as_deref() != Some(target.item_id.as_str())
        { return Err("prepared editor owner or target unavailable".into()); }
        if let Some((pending_action, pending_phase, pending_target)) = &self.measurement_editor_runtime.prepared_pending {
            if pending_action != action || pending_phase != &phase || pending_target != target {
                return Err("prepared editor observation scope changed".into());
            }
        } else {
            #[cfg(test)]
            let controlled = self.measurement_editor_runtime.prepared_fixture_outcomes.is_some();
            #[cfg(not(test))]
            let controlled = false;
            if !controlled {
                self.measurement_editor_paint(window).ok_or("prepared editor paint unavailable")?;
                self.runtime.as_mut().ok_or("prepared editor owner unavailable")?.start_measurement_open(action, phase.clone())?;
            }
            self.measurement_editor_runtime.prepared_pending = Some((action.clone(), phase.clone(), target.clone()));
        }
        #[cfg(test)]
        let controlled_result = if let Some(outcomes) = &mut self.measurement_editor_runtime.prepared_fixture_outcomes {
            Some(outcomes.pop_front().flatten())
        } else { None };
        #[cfg(not(test))]
        let controlled_result: Option<Option<(crate::continuation_measurement_editor_proof::EditorOpenFacts, musebench_core::editor::EditorSource, String)>> = None;
        let (facts, source, kind) = match controlled_result {
            Some(None) => return Ok(None),
            Some(Some(result)) => result,
            None => {
                let Some(proof) = self.runtime.as_mut().ok_or("prepared editor owner unavailable")?.poll_measurement_open()? else { return Ok(None); };
                let (item, source, paint) = self.measurement_editor_paint(window).ok_or("prepared editor paint unavailable")?;
                let kind = self.runtime.as_ref().and_then(|runtime| runtime.measurement_current_kind()).ok_or("prepared editor kind unavailable")?.to_owned();
                let facts = proof.into_facts();
                if item != facts.item_id || paint != facts.paint_serial { return Err("prepared editor paint or item changed".into()); }
                (facts, source, kind)
            }
        };
        self.measurement_editor_runtime.prepared_pending = None;
        if facts.phase != phase || facts.action_id != action.id || facts.item_id != target.item_id || facts.source_id != target.item_id
            || kind != target.kind || facts.saved_revision != target.revision || facts.document_sha256 != target.document_sha256
            || source.generation != self.generation || source.view_id != facts.view.id || source.navigation_epoch != facts.view.epoch
            || source.url != musebench_core::editor::EDITOR_DOCUMENT_URL || !source.top_frame
            || facts.paint_serial == 0 || facts.observer_serial <= self.measurement_editor_runtime.prepared_last_observer
            || facts.dirty || facts.outcome_unknown || facts.pending_mutations != 0 || facts.pending_transfers != 0
            || facts.pending_drafts != 0 || facts.pending_asset_streams != 0 || facts.flush_state != "idle"
            || facts.snapshot_source != "source-saved-document" || facts.edit_sequence != facts.saved_sequence
        { return Err("prepared editor observation mismatched or not clean".into()); }
        self.measurement_editor_runtime.prepared_last_observer = facts.observer_serial;
        Ok(Some(crate::continuation_measurement_editor_proof::PreparedEditorWitness::mint(
            crate::continuation_measurement_editor_proof::PreparedEditorFacts {
                phase, action_id: action.id.clone(), item_id: facts.item_id, kind, saved_revision: facts.saved_revision,
                document_sha256: facts.document_sha256, generation: source.generation, view: facts.view,
                paint_serial: facts.paint_serial, observer_serial: facts.observer_serial,
            }
        )))
    }
    // Controlled arm callback outcomes exercise the retained Work owner, not a live WebView.
    #[cfg(test)]
    pub(crate) fn measurement_seed_command_operator_fixture(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        outcomes: Vec<Option<bool>>,
    ) {
        self.measurement_editor_action.active = Some(action.clone());
        self.measurement_editor_action.step = Some(MeasurementEditorStep::Command);
        self.measurement_editor_runtime.command_fixture_active = true;
        self.measurement_editor_runtime.command_fixture_outcomes = outcomes.into();
    }
    // Synthetic source callbacks pass through the same arm/activation transition.
    #[cfg(test)]
    pub(crate) fn measurement_seed_command_callback_fixture(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        callbacks: Vec<Option<Value>>,
    ) {
        self.measurement_editor_action.active = Some(action.clone());
        self.measurement_editor_action.step = Some(MeasurementEditorStep::Command);
        self.measurement_editor_runtime.command_callback_fixture = Some(callbacks.into());
    }
    pub(crate) fn measurement_editor_take_command_request(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<EditorCommandRequest>, String> {
        let result = self.measurement_editor_take_command_request_inner(action, window, cx);
        if result.is_err() {
            self.measurement_editor_action.failed = true;
            if let Some(runtime) = &mut self.runtime { runtime.fail_measurement_dispatch(); }
        }
        result
    }
    fn measurement_editor_take_command_request_inner(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<EditorCommandRequest>, String> {
        use crate::continuation_measurement_contract::MeasurementOperation as Op;
        if self.measurement_editor_runtime.command_consumed { return Ok(None); }
        if self.measurement_editor_action.failed || self.closing.is_some() || self.error.is_some()
            || self.measurement_editor_action.active.as_ref() != Some(action)
            || self.measurement_editor_action.step != Some(MeasurementEditorStep::Command)
            || !matches!(action.operation, Op::EditorUndo | Op::EditorRedo | Op::EditorSave)
        { return Err("editor command handoff owner unavailable".into()); }
        let item = self.measurement_editor_item().ok_or("editor command item unavailable")?;
        let serial = match self.measurement_editor_runtime.command_serial {
            Some(serial) => serial,
            None => {
                let serial = self.measurement_editor_runtime.next_command_serial.checked_add(1).ok_or("editor command serial exhausted")?;
                self.measurement_editor_runtime.next_command_serial = serial;
                self.measurement_editor_runtime.command_serial = Some(serial);
                serial
            }
        };
        #[cfg(test)]
        if let Some(callbacks) = &mut self.measurement_editor_runtime.command_callback_fixture {
            let Some(value) = callbacks.pop_front().flatten() else { return Ok(None); };
            let view = crate::continuation_measurement_ledger::ViewIdentity { id: "editor-view".into(), epoch: 1 };
            if !measurement_command_activation_transition(&mut self.measurement_editor_runtime.command_arm_ack, action, &view, serial, &value)? { return Ok(None); }
            self.measurement_editor_runtime.command_issued = true;
            self.measurement_editor_runtime.command_consumed = true;
            self.measurement_editor_runtime.command_view = Some(view.clone());
            self.measurement_editor_runtime.command_layout = Some(2);
            return Ok(Some(EditorCommandRequest { action_id: action.id.clone(), operation: action.operation.clone(), view, source_id: item, command_serial: serial, layout_epoch: 2, baseline_revision: 4 }));
        }
        #[cfg(test)]
        if self.measurement_editor_runtime.command_fixture_active {
            match self.measurement_editor_runtime.command_fixture_outcomes.pop_front().flatten() {
                None => return Ok(None),
                Some(false) => return Err("controlled editor command mismatch".into()),
                Some(true) => {
                    let view = crate::continuation_measurement_ledger::ViewIdentity { id: "editor-view".into(), epoch: 1 };
                    self.measurement_editor_runtime.command_issued = true;
                    self.measurement_editor_runtime.command_consumed = true;
                    self.measurement_editor_runtime.command_view = Some(view.clone());
                    self.measurement_editor_runtime.command_layout = Some(2);
                    return Ok(Some(EditorCommandRequest { action_id: action.id.clone(), operation: action.operation.clone(), view, source_id: item, command_serial: serial, layout_epoch: 2, baseline_revision: 4 }));
                }
            }
        }
        let (current_item, source, paint) = self.measurement_editor_paint(window).ok_or("editor command paint unavailable")?;
        if item != current_item { return Err("editor command item changed".into()); }
        let revision = self.measurement_editor_runtime.baseline_revision.ok_or("editor baseline unavailable")?;
        let sequence = self.measurement_editor_runtime.edit_sequence.ok_or("editor sequence unavailable")?;
        let Some((value, proof)) = self.runtime.as_mut().ok_or("editor owner unavailable")?
            .measurement_editor_trusted_command_probe(action, revision, sequence, serial, self.measurement_editor_runtime.command_arm_ack, cx)?
        else { return Ok(None); };
        let callback_view = crate::continuation_measurement_ledger::ViewIdentity { id: source.view_id.clone(), epoch: source.navigation_epoch };
        if !measurement_command_activation_transition(&mut self.measurement_editor_runtime.command_arm_ack, action, &callback_view, serial, &value)? {
            if proof.is_some() { return Err("editor command before activation".into()); }
            return Ok(None);
        }
        let (after_item, after_source, after_paint) = self.measurement_editor_paint(window).ok_or("editor command paint unavailable")?;
        if after_item != item || after_source.view_id != source.view_id || after_source.navigation_epoch != source.navigation_epoch || after_paint != paint {
            return Err("editor command source or paint changed".into());
        }
        let view = crate::continuation_measurement_ledger::ViewIdentity { id: source.view_id, epoch: source.navigation_epoch };
        self.measurement_editor_runtime.command_issued = true;
        self.measurement_editor_runtime.command_consumed = true;
        self.measurement_editor_runtime.command = proof;
        self.measurement_editor_runtime.command_view = Some(view.clone());
        self.measurement_editor_runtime.command_layout = Some(paint);
        Ok(Some(EditorCommandRequest { action_id: action.id.clone(), operation: action.operation.clone(), view, source_id: item, command_serial: serial, layout_epoch: paint, baseline_revision: revision }))
    }
    // This one-shot handoff uses the same editor callback slot and checks the
    // current owner and paint again after the asynchronous child query.
    pub(crate) fn measurement_editor_take_input_request(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<crate::continuation_measurement_ledger::InputRequest>, String> {
        let result = self.measurement_editor_take_input_request_inner(action, window, cx);
        if result.is_err() {
            self.measurement_editor_action.failed = true;
            if let Some(runtime) = &mut self.runtime { runtime.fail_measurement_dispatch(); }
        }
        result
    }
    fn measurement_editor_take_input_request_inner(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<crate::continuation_measurement_ledger::InputRequest>, String> {
        let state = &self.measurement_editor_runtime;
        if state.operator_handoff_consumed { return Ok(None); }
        if self.measurement_editor_action.failed || self.closing.is_some() || self.error.is_some()
            || self.measurement_editor_action.active.as_ref() != Some(action)
            || self.measurement_editor_action.step != Some(MeasurementEditorStep::PollInput)
        { return Err("editor input handoff owner unavailable".into()); }
        let Some(request) = state.input_request.clone() else { return Ok(None); };
        if !state.input_probe_ready { return Ok(None); }
        if request.action_id != action.id || self.measurement_editor_item().as_deref() != Some(request.source_id.as_str()) {
            return Err("editor input handoff binding changed".into());
        }
        self.measurement_editor_runtime.operator_handoff_pending = true;
        #[cfg(test)]
        if self.measurement_editor_runtime.operator_fixture_active {
            match self.measurement_editor_runtime.operator_fixture_outcomes.pop_front().flatten() {
                None => return Ok(None),
                Some(false) => { self.measurement_editor_action.failed = true; return Err("controlled editor handoff mismatch".into()); },
                Some(true) => {
                    self.measurement_editor_runtime.operator_handoff_pending = false;
                    self.measurement_editor_runtime.operator_handoff_consumed = true;
                    return Ok(Some(request));
                }
            }
        }
        let Some((item, source, _)) = self.measurement_editor_paint(window) else {
            return Err("editor input handoff paint unavailable".into());
        };
        if item != request.source_id || source.view_id != request.view.id || source.navigation_epoch != request.view.epoch {
            return Err("editor input handoff source changed".into());
        }
        let revision = self.measurement_editor_runtime.baseline_revision.ok_or("editor baseline unavailable")?;
        let sequence = self.measurement_editor_runtime.edit_sequence.ok_or("editor sequence unavailable")?;
        let runtime = self.runtime.as_mut().ok_or("editor owner unavailable")?;
        if !runtime.measurement_editor_handoff_focus(action, revision, sequence, request.input_serial, cx)? {
            return Ok(None);
        }
        let Some((item, source, _)) = self.measurement_editor_paint(window) else {
            return Err("editor input handoff paint unavailable".into());
        };
        if item != request.source_id || source.view_id != request.view.id || source.navigation_epoch != request.view.epoch {
            return Err("editor input handoff source changed".into());
        }
        self.measurement_editor_runtime.operator_handoff_pending = false;
        self.measurement_editor_runtime.operator_handoff_consumed = true;
        Ok(Some(request))
    }
    #[allow(dead_code)]
    pub(crate) fn measurement_editor_input_request(
        &self,
    ) -> Option<crate::continuation_measurement_ledger::InputRequest> {
        if measurement_input_exposable(
            self.measurement_editor_action.failed,
            self.closing.is_some(),
            self.error.is_some(),
            self.measurement_editor_runtime.input_probe_ready,
        ) {
            self.measurement_editor_runtime.input_request.clone()
        } else {
            None
        }
    }
    #[allow(dead_code)]
    pub(crate) fn measurement_editor_poll(
        &mut self,
        now: u64,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        use self::MeasurementEditorStep as Step;
        use crate::editor_runtime::{MeasurementMutationResult, MeasurementMutationTrigger};
        if self.closing.is_some()
            || self.error.is_some()
            || self.item_id.is_none()
            || self.runtime.is_none()
        {
            self.measurement_editor_action.failed = true;
            if let Some(runtime) = &mut self.runtime {
                runtime.fail_measurement_dispatch();
            }
            return Err("editor owner unavailable".into());
        }
        let item_id = self.item_id.as_ref().expect("checked editor item").clone();
        if self.measurement_editor_runtime.command_issued {
            let (_, source, paint) = self.measurement_editor_paint(window).ok_or("editor command paint unavailable")?;
            let view = self.measurement_editor_runtime.command_view.as_ref().ok_or("editor command view absent")?;
            if source.view_id != view.id || source.navigation_epoch != view.epoch || self.measurement_editor_runtime.command_layout.is_none_or(|before| paint < before) {
                self.measurement_editor_action.failed = true;
                if let Some(runtime) = &mut self.runtime { runtime.fail_measurement_dispatch(); }
                return Err("editor command source or paint changed".into());
            }
        }
        let runtime = self.runtime.as_mut().expect("checked editor owner");
        let state = &mut self.measurement_editor_runtime;
        let result =
            self.measurement_editor_action
                .poll_editor_step(now, ledger, |step, action, ledger| {
                    match step {
                        Step::StartOpen => {
                            runtime.start_measurement_open(action, ledger.binding())?;
                            Ok(true)
                        }
                        Step::PollOpen => {
                            let Some(proof) = runtime.poll_measurement_open()? else {
                                return Ok(false);
                            };
                            let p = proof.facts();
                            if p.item_id != item_id {
                                return Err("editor open item changed".into());
                            }
                            route_editor_open_owned(now, ledger, action, proof)?;
                            Ok(true)
                        }
                        Step::StartBaseline => {
                            state.baseline_revision = None;
                            state.edit_sequence = None;
                            state.input_request = None;
                            state.input_callback_received = false;
                            state.input_probe_ready = false;
                            state.operator_handoff_pending = false;
                            state.operator_handoff_consumed = false;
                            state.input_permit = None;
                            state.command = None;
                            state.command_serial = None;
                            state.command_issued = false;
                            state.command_arm_ack = false;
                            state.command_consumed = false;
                            state.command_layout = None;
                            state.command_view = None;
                            runtime.start_measurement_mutation_observer(
                                action.clone(),
                                ledger.binding(),
                                MeasurementMutationTrigger::Baseline,
                            )?;
                            Ok(true)
                        }
                        Step::PollBaseline => {
                            let Some(result) =
                                runtime.poll_measurement_mutation_observer(window, cx)?
                            else {
                                return Ok(false);
                            };
                            let MeasurementMutationResult::Baseline(proof) = result else {
                                return Err("editor baseline observer result mismatch".into());
                            };
                            if proof.facts.snapshot.item_id != item_id {
                                return Err("editor baseline item changed".into());
                            }
                            let revision = proof.facts.snapshot.saved_revision;
                            let sequence = proof.facts.snapshot.edit_sequence;
                            route_editor_baseline(now, ledger, action, proof)?;
                            state.baseline_revision = Some(revision);
                            state.edit_sequence = Some(sequence);
                            Ok(true)
                        }
                        Step::ArmInput => {
                            let serial = state
                                .next_input_serial
                                .checked_add(1)
                                .ok_or("editor input serial exhausted")?;
                            let revision = state
                                .baseline_revision
                                .ok_or("editor baseline unavailable")?;
                            let request = runtime
                                .measurement_editor_input_request(action, revision, serial)?;
                            ledger
                                .arm_input(now, request.clone())
                                .map_err(|e| e.to_string())?;
                            state.next_input_serial = serial;
                            state.input_request = Some(request);
                            Ok(true)
                        }
                        Step::PollInput => {
                            if state.operator_handoff_pending { return Ok(false); }
                            let request = state
                                .input_request
                                .as_ref()
                                .ok_or("editor input request absent")?;
                            let revision = state
                                .baseline_revision
                                .ok_or("editor baseline unavailable")?;
                            let sequence =
                                state.edit_sequence.ok_or("editor sequence unavailable")?;
                            if !state.input_callback_received {
                                let Some((value, _)) = runtime.measurement_editor_probe(
                                    action,
                                    revision,
                                    sequence,
                                    request.input_serial,
                                    cx,
                                )?
                                else {
                                    return Ok(false);
                                };
                                // Do not expose input to the driver until this exact
                                // action's listener probe has actually returned.
                                state.input_probe_ready = measurement_editor_probe_ready(
                                    &value,
                                    &action.id,
                                    &request.view.id,
                                    request.view.epoch,
                                    request.input_serial,
                                );
                                if !value.get("update").is_some_and(|v| v.is_object()) {
                                    return Ok(false);
                                }
                                state.input_callback_received = true;
                            }
                            let Some(receipt) = runtime.measurement_editor_input_evidence(
                                action,
                                request.input_serial,
                                window,
                                cx,
                            )?
                            else {
                                return Ok(false);
                            };
                            let permit = route_editor_input_owned(now, ledger, action, receipt)?;
                            state.input_request = None;
                            state.input_probe_ready = false;
                            state.input_permit = Some(permit);
                            Ok(true)
                        }
                        Step::StartAfterInput => {
                            let permit = state
                                .input_permit
                                .take()
                                .ok_or("editor input permit absent")?;
                            runtime.start_measurement_mutation_observer(
                                action.clone(),
                                ledger.binding(),
                                MeasurementMutationTrigger::Input(permit),
                            )?;
                            Ok(true)
                        }
                        Step::Command => {
                            let revision = state
                                .baseline_revision
                                .ok_or("editor baseline unavailable")?;
                            let sequence =
                                state.edit_sequence.ok_or("editor sequence unavailable")?;
                            if !state.command_issued { return Ok(false); }
                            if state.command.is_some() { state.command_issued = false; return Ok(true); }
                            let serial = state.command_serial.ok_or("editor command serial absent")?;
                            let Some((_, command)) = runtime
                                .measurement_editor_trusted_command_probe(action, revision, sequence, serial, true, cx)?
                            else {
                                return Ok(false);
                            };
                            let Some(command) = command else {
                                return Ok(false);
                            };
                            state.command_issued = false;
                            state.command = Some(command);
                            Ok(true)
                        }
                        Step::StartAfterCommand => {
                            let command =
                                state.command.take().ok_or("editor command proof absent")?;
                            runtime.start_measurement_mutation_observer(
                                action.clone(),
                                ledger.binding(),
                                MeasurementMutationTrigger::Command(command),
                            )?;
                            Ok(true)
                        }
                        Step::PollCompletion => {
                            let Some(result) =
                                runtime.poll_measurement_mutation_observer(window, cx)?
                            else {
                                return Ok(false);
                            };
                            let MeasurementMutationResult::Complete(proof) = result else {
                                return Err("editor completion observer result mismatch".into());
                            };
                            let p = &proof.observation.facts.snapshot;
                            if p.item_id != item_id {
                                return Err("editor completion item changed".into());
                            }
                            route_editor_completion_owned(now, ledger, action, state.baseline_revision.ok_or("editor baseline unavailable")?, proof)?;
                            Ok(true)
                        }
                    }
                });
        if result.is_err() {
            runtime.fail_measurement_dispatch();
        }
        result
    }
    fn golden_office_action(
        &mut self,
        ticket: &crate::native_work_golden::GoldenTicket,
        cx: &mut Context<Self>,
    ) -> Result<Option<crate::native_work_golden::GoldenOfficeObservation>, String> {
        use crate::native_work_golden::GoldenOperation as Op;
        if self.closing.is_some() || self.error.is_some() || self.item_id != crate::native_work_golden::planned_item() {
            return Err("Office selected Work source unavailable".into());
        }
        let mut state = self.golden.take().ok_or("Office Work adapter absent")?;
        let result = (|| {
            if state.unknown || state.requests.unknown { return Err("Office Work outcome unknown".into()); }
            if state.ticket.as_ref() != Some(ticket) {
                if !state.done || state.requests.pending() { return Err("Earlier Office operation unresolved; never replay".into()); }
                state.ticket = Some(ticket.clone()); state.started = false; state.done = false;
                state.export_started = false; state.export_job = None; state.export_receipt = None;
                eprintln!("native-office-phase action-{:?}", ticket.operation);
            }
            if state.done { return Err("Office completion cannot replay".into()); }
            if !matches!(ticket.operation, Op::Open | Op::OfficeExport | Op::RequestNormalClose) { return Err("Unsupported Office operation".into()); }
            if ticket.operation == Op::OfficeExport {
                let format=match crate::native_work_golden::planned_kind().as_deref(){Some("document")=>"docx",Some("slides")=>"pptx",_=>return Err("Unsupported golden Office family".into())};
                if !state.started {self.select_tab(Tab::Export,cx);if self.tab!=Tab::Export{return Err("Cannot select native export panel".into());}state.started=true;return Ok(None);}
                let panel=self.exports.clone().ok_or("Native export panel unavailable")?;
                if !state.export_started {
                    // The fixture route can be hidden and never render its child panel.
                    // Drain only that panel's existing channel before trying its normal
                    // preflight path; no request is replayed while it remains pending.
                    let admitted=panel.update(cx,|panel,cx|{if panel.poll(){cx.notify();}panel.golden_start(format)}).map_err(str::to_owned)?;
                    if !admitted{return Ok(None);}eprintln!("native-office-phase export-admitted");state.export_started=true;return Ok(None);
                }
                if state.export_job.is_none() {
                    let job=panel.update(cx,|panel,cx|{if panel.poll(){cx.notify();}panel.golden_job(format)}).map_err(str::to_owned)?;
                    let Some(job)=job else{return Ok(None);};eprintln!("native-office-phase job-created");state.export_job=Some(job);
                    self.select_tab(Tab::Jobs,cx);if self.tab!=Tab::Jobs{return Err("Cannot select native Jobs panel".into());}
                    self.jobs.update(cx,|jobs,_|jobs.golden_prepare()).map_err(str::to_owned)?;
                }
                if state.export_receipt.is_none() {
                    let (job_id,revision)=state.export_job.as_ref().ok_or("Export job identity missing")?;
                    let completed=self.jobs.update(cx,|jobs,cx|{if jobs.poll(){cx.notify();}jobs.golden_completed(job_id,self.item_id.as_deref().ok_or("Golden item missing")?,*revision,format)}).map_err(str::to_owned)?;
                    if !completed {return Ok(None);}
                    if let Some(result)=state.requests.poll(){
                        let result=result.map_err(|e|e.to_string())?;
                        let rows=result["jobs"].as_array().ok_or("Job list unavailable")?;
                        let job=rows.iter().find(|row|row["id"].as_str()==Some(job_id.as_str())).ok_or("Admitted export job missing")?;
                        if job["itemId"].as_str()!=self.item_id.as_deref() || job["revision"].as_u64()!=Some(*revision) || job["format"]!=format || job["kind"]!="export" || job["uncertainOutcome"]==true{return Err("Export job identity changed".into());}
                        match job["state"].as_str(){
                            Some("queued"|"running")=>return Ok(None),
                            Some("completed")=>{
                                let receipt=&job["receipt"];let hash=receipt["hash"].as_str().filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))).ok_or("Export hash missing")?;
                                let bytes=receipt["bytes"].as_u64().filter(|n|*n>0&&*n<=64*1024*1024).ok_or("Export byte count invalid")?;
                                if receipt["itemId"].as_str()!=self.item_id.as_deref()||receipt["revision"].as_u64()!=Some(*revision)||receipt["format"]!=format{return Err("Export source receipt mismatch".into());}
                                state.export_receipt=Some(json!({"jobId":job_id,"itemId":self.item_id,"revision":revision,"format":format,"state":"completed","sha256":hash,"bytes":bytes,"destination":"managed-private"}));
                            },_=>return Err("Golden export did not complete".into()),
                        }
                    } else if !state.requests.pending(){state.requests.submit(WorkRequest::JobsCommand(WorkJobCommand::Jobs{item_id:self.item_id.clone()}),"golden-office-job",false).map_err(|e|e.to_string())?;return Ok(None);} else {return Ok(None);}
                    if state.export_receipt.is_none(){return Ok(None);}
                    eprintln!("native-office-phase job-receipt-verified");
                }
            }
            if let Some(value) = state.requests.poll() {
                let value = value.map_err(|error| error.to_string())?;
                let document = value.get("document").unwrap_or(&value).clone();
                if document["id"].as_str() != self.item_id.as_deref() || document["kind"].as_str() != crate::native_work_golden::planned_kind().as_deref() || document["revision"].as_u64().is_none() { return Err("Office saved source read identity mismatch".into()); }
                eprintln!("native-office-phase saved-source-read");
                state.done = true;
                return Ok(Some(crate::native_work_golden::GoldenOfficeObservation { generation: self.generation.clone(), owner_id: self.owner_id.clone(), document, export: state.export_receipt.take() }));
            }
            if !state.requests.pending() {
                state.requests.submit(WorkRequest::DocumentRead(WorkDocumentRead { item_id: self.item_id.clone().ok_or("Office item absent")?, revision: None, inline_budget: Some(64 * 1024) }), "native-office-source-read", false).map_err(|error| error.to_string())?;
                eprintln!("native-office-phase source-read-admitted");
            }
            Ok(None)
        })();
        if result.is_err() { state.unknown = true; }
        self.golden = Some(state);
        result
    }
    fn golden_action(
        &mut self,
        ticket: &crate::native_work_golden::GoldenTicket,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<crate::native_work_golden::GoldenObservation>, String> {
        use crate::native_work_golden::{GoldenObservation, GoldenOperation as Op, ViewBinding};
        if self.closing.is_some()
            || self.error.is_some()
            || self.item_id != crate::native_work_golden::planned_item()
        {
            return Err("Golden editor source unavailable".into());
        }
        let mut state = self
            .golden
            .take()
            .ok_or("Golden editor adapter not installed")?;
        let result = (|| {
            if state.unknown || state.requests.unknown {
                return Err("Golden editor observation outcome unknown".into());
            }
            if state.ticket.as_ref() != Some(ticket) {
                if !state.done || state.observer.is_some() || state.requests.pending() {
                    return Err("Earlier golden adapter operation unresolved; never replay".into());
                }
                state.ticket = Some(ticket.clone());
                state.started = false;
                state.done = false;
                state.closing_binding = None;
                state.export_started = false;
                state.export_job = None;
                state.export_receipt = None;
            }
            if state.done {
                return Err("Golden adapter completion cannot replay".into());
            }
            if matches!(ticket.operation, Op::EditorClose | Op::SubDebounceClose) {
                let runtime = self.runtime.as_mut().ok_or("Golden close runtime absent")?;
                if !state.started {
                    state.closing_binding = Some(runtime.golden_binding()?);
                    runtime
                        .request_close(cx)
                        .map_err(|error| error.to_string())?;
                    state.started = true;
                    return Ok(None);
                }
                match runtime.close_state() {
                    EditorCloseState::Confirmed => {}
                    EditorCloseState::Blocked(_) => {
                        if let Some(evidence) =
                            runtime.golden_close_failure(ticket.id, &mut state.close_failures)
                        {
                            eprintln!("native-editor-close-failed {evidence}");
                        }
                        return Err("Golden ordinary editor close failed".into());
                    }
                    _ => return Ok(None),
                }
                let lifecycle = runtime
                    .golden_closed_lifecycle()
                    .ok_or("Golden final close lifecycle receipt absent")?;
                if let Some(value) = state.requests.poll() {
                    let value = value.map_err(|error| error.to_string())?;
                    let document = value.get("document").unwrap_or(&value).clone();
                    if document["id"].as_str() != self.item_id.as_deref()
                        || document["revision"] != lifecycle["savedRevision"]
                    {
                        return Err(
                            "Golden post-close saved read differs from actual flush receipt".into(),
                        );
                    }
                    state.done = true;
                    return Ok(Some(GoldenObservation {
                        binding: state
                            .closing_binding
                            .clone()
                            .ok_or("Golden close binding absent")?,
                        visible: false,
                        document,
                        lifecycle,
                        snapshot_source: "source-saved-document",
                        export: None,
                    }));
                }
                if !state.requests.pending() {
                    state
                        .requests
                        .submit(
                            WorkRequest::DocumentRead(WorkDocumentRead {
                                item_id: self.item_id.clone().ok_or("Golden source item absent")?,
                                revision: lifecycle["savedRevision"].as_u64(),
                                inline_budget: Some(64 * 1024),
                            }),
                            "native-golden-closed-read",
                            false,
                        )
                        .map_err(|error| error.to_string())?;
                }
                return Ok(None);
            }
            if matches!(ticket.operation, Op::EditorReopen | Op::SubDebounceReopen)
                && !state.started
            {
                if !self.runtime.as_ref().is_some_and(|runtime| {
                    matches!(runtime.close_state(), EditorCloseState::Confirmed)
                }) {
                    return Err("Golden reopen requires confirmed ordinary close".into());
                }
                self.runtime = None;
                self.shown = false;
                self.prepare_editor();
                state.started = true;
                return Ok(None);
            }
            let Some(runtime) = self.runtime.as_mut() else {
                return Ok(None);
            };
            let native = runtime.snapshot();
            if native["bound"] != true {
                return Ok(None);
            }
            if !matches!(ticket.operation, Op::RouteAway) && native["nativeVisible"] != true {
                return Ok(None);
            }
            // Native binding is posted before React's initial read completes.
            // Await the actual UI owner's authoritative document receipt, without
            // starting an observer or weakening its lifecycle acceptance guard.
            if !native["documentRevision"]
                .as_u64()
                .is_some_and(|revision| revision <= 9_007_199_254_740_991)
            {
                return Ok(None);
            }
            let operation = match ticket.operation {
                Op::Edit => Some("edit"),
                Op::Undo => Some("undo"),
                Op::Redo => Some("redo"),
                Op::Save => Some("save"),
                Op::SubDebounceEdit => Some("sub-debounce-edit"),
                _ => None,
            };
            if let Some(operation) = operation {
                if !state.started {
                    if runtime.golden_probe(ticket.id, operation, cx)?.is_none() {
                        return Ok(None);
                    }
                    state.started = true;
                }
            }
            if state.observer.is_none() {
                let mut observer = runtime.golden_observer()?;
                observer.start()?;
                state.observer = Some(observer);
                return Ok(None);
            }
            let Some(snapshot) = state.observer.as_mut().expect("admitted observer").poll()? else {
                return Ok(None);
            };
            let source_value = snapshot.to_value();
            if source_value["documentSha256"]
                != crate::native_work_golden::document_hash(&snapshot.document)?
            {
                return Err("Golden source snapshot hash differs".into());
            }
            let actual = runtime.golden_binding()?;
            let binding = ViewBinding {
                generation: snapshot.generation,
                view_id: snapshot.view_id,
                epoch: snapshot.navigation_epoch,
                item_id: snapshot.item_id,
            };
            if actual != binding {
                return Err("Golden observed source is no longer current".into());
            }
            let visible = runtime.snapshot()["nativeVisible"]
                .as_bool()
                .ok_or("Native visibility readback failed")?;
            state.observer = None;
            state.done = true;
            Ok(Some(GoldenObservation {
                binding,
                visible,
                document: snapshot.document,
                lifecycle: snapshot.lifecycle,
                snapshot_source: snapshot.snapshot_source,
                export: state.export_receipt.take(),
            }))
        })();
        if result.is_err() {
            state.unknown = true;
        }
        self.golden = Some(state);
        result
    }
    fn continuation_action(
        &mut self,
        action: crate::continuation_workloads::surfaces::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<crate::continuation_workloads::surfaces::Observation, String> {
        use crate::continuation_workloads::surfaces::{Action, Observation};
        if self.closing.is_some() || self.error.is_some() {
            return Err("native editor surface unavailable".into());
        }
        let state = self
            .continuation
            .as_mut()
            .ok_or("editor continuation absent")?;
        if state.requests.unknown {
            return Err("editor continuation source outcome unknown".into());
        }
        if state.action != Some(action) {
            if state.requests.pending() {
                return Ok(Observation::Pending);
            }
            state.action = Some(action);
            state.started = false;
            state.value = None;
        }
        match action {
            Action::EditorOpen | Action::EncodingOpen => {
                let Some(runtime) = &self.runtime else {
                    return Ok(Observation::Pending);
                };
                let snapshot = runtime.snapshot();
                if snapshot["bound"] != true || snapshot["nativeVisible"] != true {
                    return Ok(Observation::Pending);
                }
                state.baseline = state.baseline.or(snapshot["documentRevision"].as_u64());
                if state.baseline.is_none() {
                    return Ok(Observation::Pending);
                }
                Ok(Observation::Complete)
            }
            Action::EditorTitle | Action::EditorUndo | Action::EditorRedo | Action::EditorSave => {
                self.runtime
                    .as_mut()
                    .ok_or("editor runtime absent")?
                    .continuation_probe(action, window, cx)
            }
            Action::EditorReopen => {
                if !state.started {
                    self.runtime
                        .as_mut()
                        .ok_or("editor runtime absent")?
                        .request_close(cx)
                        .map_err(|e| e.to_string())?;
                    state.started = true;
                    state.reopening = true;
                    return Ok(Observation::Pending);
                }
                if state.reopening {
                    match self.runtime.as_ref().map(|r| r.close_state()) {
                        Some(EditorCloseState::Confirmed) => {
                            self.runtime = None;
                            self.shown = false;
                            state.reopening = false;
                            self.prepare_editor();
                            return Ok(Observation::Pending);
                        }
                        Some(EditorCloseState::Blocked(_)) => {
                            return Err("editor fresh reopen close failed".into())
                        }
                        _ => return Ok(Observation::Pending),
                    }
                }
                let Some(runtime) = &self.runtime else {
                    return Ok(Observation::Pending);
                };
                let snapshot = runtime.snapshot();
                if snapshot["bound"] == true && snapshot["nativeVisible"] == true {
                    state.reopened = true;
                    Ok(Observation::Complete)
                } else {
                    Ok(Observation::Pending)
                }
            }
            Action::EncodingExport => {
                if !state.started {
                    let revision = self
                        .runtime
                        .as_ref()
                        .and_then(|r| r.snapshot()["documentRevision"].as_u64())
                        .ok_or("video revision absent")?;
                    state.requests.submit(WorkRequest::JobsCommand(WorkJobCommand::Export{item_id:self.item_id.clone().ok_or("video item absent")?,revision,format:WorkExportFormat::Mp4,settings:Some(json!({"aspectRatio":"16:9","resolution":720,"fps":24,"quality":"balanced","burnCaptions":true,"range":{"start":0,"end":900000}}))}),"continuation-encoding-export",true).map_err(|e|e.to_string())?;
                    state.started = true;
                    return Ok(Observation::Pending);
                }
                let Some(value) = state.value.take() else {
                    return Ok(Observation::Pending);
                };
                let value = value?;
                let job = value["job"]["id"]
                    .as_str()
                    .ok_or("actual encoding job missing")?;
                state.job = Some(job.into());
                Ok(Observation::Complete)
            }
            Action::EncodingEdit => {
                if self.item_id.as_deref() != Some("20261106-0000-4000-8000-000000000004") {
                    return self
                        .runtime
                        .as_mut()
                        .ok_or("encoding input editor absent")?
                        .continuation_probe(action, window, cx);
                }
                if !state.started {
                    crate::continuation_workloads::surfaces::invoke(
                        "work-library",
                        Action::EditorOpen,
                        window,
                        cx,
                    )?;
                    state.started = true;
                    return Ok(Observation::Pending);
                }
                let observed = crate::continuation_workloads::surfaces::invoke(
                    "work-editor",
                    Action::EncodingEdit,
                    window,
                    cx,
                )?;
                if matches!(
                    &observed,
                    Observation::DomInput {
                        update: Some(_),
                        ..
                    }
                ) && !state.requests.pending()
                {
                    // Read actual source job state after the observed trusted input; a queued/completed job does not establish overlap.
                    state
                        .requests
                        .submit(
                            WorkRequest::JobsCommand(WorkJobCommand::Jobs {
                                item_id: self.item_id.clone(),
                            }),
                            "continuation-input-job-state",
                            false,
                        )
                        .map_err(|e| e.to_string())?;
                }
                if let Some(value) = state.value.take() {
                    let value = value?;
                    state.input_during_job = value["jobs"].as_array().is_some_and(|rows| {
                        rows.iter().any(|v| {
                            v["id"].as_str() == state.job.as_deref() && v["state"] == "running"
                        })
                    });
                }
                Ok(observed)
            }
            Action::EncodingWait => {
                if let Some(value) = state.value.take() {
                    let value = value?;
                    let job = value["jobs"]
                        .as_array()
                        .and_then(|rows| {
                            rows.iter()
                                .find(|v| v["id"].as_str() == state.job.as_deref())
                        })
                        .ok_or("actual encoding job missing")?;
                    match job["state"].as_str() {
                        Some("completed") => return Ok(Observation::Complete),
                        Some("failed" | "cancelled" | "interrupted") => {
                            return Err("actual encoding job failed".into())
                        }
                        _ => {}
                    }
                }
                if !state.requests.pending() {
                    state
                        .requests
                        .submit(
                            WorkRequest::JobsCommand(WorkJobCommand::Jobs {
                                item_id: self.item_id.clone(),
                            }),
                            "continuation-encoding-wait",
                            false,
                        )
                        .map_err(|e| e.to_string())?;
                }
                Ok(Observation::Pending)
            }
            Action::Observe => {
                if state.job.is_some() {
                    if !state.started {
                        state
                            .requests
                            .submit(
                                WorkRequest::DocumentRead(WorkDocumentRead {
                                    item_id: "20261106-0000-4000-8000-000000000000".into(),
                                    revision: None,
                                    inline_budget: Some(128 * 1024),
                                }),
                                "continuation-encoding-edited-read",
                                false,
                            )
                            .map_err(|e| e.to_string())?;
                        state.started = true;
                        return Ok(Observation::Pending);
                    }
                    let Some(value) = state.value.take() else {
                        return Ok(Observation::Pending);
                    };
                    let value = value?;
                    let document = value.get("document").unwrap_or(&value);
                    if document["id"] != "20261106-0000-4000-8000-000000000000"
                        || document["title"] != "Continuation encoding design"
                        || document["revision"]
                            .as_u64()
                            .is_none_or(|revision| revision < 1)
                    {
                        return Err("actual edited encoding design was not committed".into());
                    }
                    let content = json!({"id":document["id"],"kind":document["kind"],"title":document["title"],"assets":document["assets"],"data":document["data"]});
                    return Ok(Observation::Semantic(
                        json!({"inputDuringJob":state.input_during_job,"editedItemId":document["id"],"editedTitle":document["title"],"editedDocumentSha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&content).map_err(|e|e.to_string())?))}),
                    ));
                }
                if !state.started {
                    match self
                        .runtime
                        .as_mut()
                        .ok_or("editor observation runtime absent")?
                        .continuation_probe(Action::Observe, window, cx)?
                    {
                        Observation::Complete => {}
                        _ => return Ok(Observation::Pending),
                    }
                    state
                        .requests
                        .submit(
                            WorkRequest::DocumentRead(WorkDocumentRead {
                                item_id: self
                                    .item_id
                                    .clone()
                                    .ok_or("editor observation item absent")?,
                                revision: None,
                                inline_budget: Some(128 * 1024),
                            }),
                            "continuation-editor-read",
                            false,
                        )
                        .map_err(|e| e.to_string())?;
                    state.started = true;
                    return Ok(Observation::Pending);
                }
                let Some(value) = state.value.take() else {
                    return Ok(Observation::Pending);
                };
                let value = value?;
                let document = value.get("document").unwrap_or(&value);
                let revision = document["revision"]
                    .as_u64()
                    .ok_or("actual saved revision absent")?;
                let content = json!({"id":document["id"],"kind":document["kind"],"title":document["title"],"assets":document["assets"],"data":document["data"]});
                let mut hashes = document["assets"]
                    .as_array()
                    .ok_or("actual asset list absent")?
                    .iter()
                    .filter_map(|a| a["hash"].as_str().map(str::to_owned))
                    .collect::<Vec<_>>();
                hashes.sort();
                Ok(Observation::Semantic(
                    json!({"itemId":document["id"],"title":document["title"],"documentSha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&content).map_err(|e|e.to_string())?)),"revisionDelta":revision.saturating_sub(state.baseline.ok_or("baseline revision absent")?),"assetHashes":hashes,"dirty":false,"reopened":state.reopened}),
                ))
            }
            _ => Err("unsupported native editor continuation action".into()),
        }
    }
    fn prepare_editor(&mut self) {
        if self.runtime.is_some()
            || self.initializing.is_some()
            || self.preparing.is_some()
            || self.error.is_some()
            || self.closing.is_some()
        {
            return;
        }
        let Some(item) = self.item_id.clone() else {
            return;
        };
        let profile = self.profile.clone();
        let generation = self.generation.clone();
        let view = format!(
            "{}-editor-{}",
            self.owner_id,
            NEXT_VIEW.fetch_add(1, Ordering::Relaxed)
        );
        let bundle = self.bundle_dir.clone();
        match std::thread::Builder::new()
            .name("work-editor-prepare".into())
            .spawn(move || TrustedEditorSpec::prepare(profile, generation, view, item, &bundle))
        {
            Ok(task) => self.preparing = Some(task),
            Err(_) => self.error = Some("Editor preparation could not start."),
        }
    }
    fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) -> Result<(), &'static str> {
        // Hide is synchronous and read back by the runtime before route changes.
        if !visible || self.tab != Tab::Editor || self.closing.is_some() {
            if let Some(runtime) = &mut self.runtime {
                runtime.invalidate_measurement_paint();
                if runtime.entity().is_some() {
                    runtime
                        .set_visible(false, cx)
                        .map_err(|_| "editor-hide-unconfirmed")?;
                }
            }
            self.shown = false;
            self.placed_bounds = None;
        }
        self.visible = visible;
        self.jobs.update(cx, |panel, _| {
            panel.set_files_visible(visible && self.tab == Tab::Jobs)
        });
        if let Some(panel) = &self.assets {
            panel.update(cx, |panel, _| {
                panel.set_files_visible(visible && self.tab == Tab::Assets)
            });
        }
        cx.notify();
        Ok(())
    }
    fn select_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        let visible = self.visible;
        if self.set_visible(false, cx).is_err() {
            self.error = Some("Native editor visibility is unconfirmed.");
            return;
        }
        self.tab = tab;
        self.visible = visible;
        self.jobs.update(cx, |panel, _| {
            panel.set_files_visible(visible && tab == Tab::Jobs)
        });
        if let Some(panel) = &self.assets {
            panel.update(cx, |panel, _| {
                panel.set_files_visible(visible && tab == Tab::Assets)
            });
        }
        if tab == Tab::Editor {
            self.prepare_editor();
        }
        cx.notify();
    }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.continuation {
            if let Some(value) = state.requests.poll() {
                if state.requests.purpose == "continuation-input-job-state" {
                    match value {
                        Ok(value) => {
                            state.input_during_job = value["jobs"].as_array().is_some_and(|rows| {
                                rows.iter().any(|v| {
                                    v["id"].as_str() == state.job.as_deref()
                                        && v["state"] == "running"
                                })
                            })
                        }
                        Err(error) => state.value = Some(Err(error.to_string())),
                    }
                } else {
                    state.value = Some(value.map_err(|e| e.to_string()));
                }
            }
        }
        let mut export_changed = false;
        if let Some(exports) = &self.exports {
            export_changed = exports.update(cx, |panel, cx| {
                let changed = panel.poll();
                if changed {
                    cx.notify();
                }
                changed
            });
        }
        let mut changed = self.jobs.update(cx, |jobs, cx| {
            jobs.poll_files(window, cx);
            let changed = jobs.poll();
            if changed {
                cx.notify();
            }
            changed
        });
        changed |= export_changed;
        if let Some(assets) = &self.assets {
            changed |= assets.update(cx, |assets, cx| {
                assets.poll_files(window, cx);
                let changed = assets.poll();
                if changed {
                    cx.notify();
                }
                changed
            });
        }
        if self
            .preparing
            .as_ref()
            .is_some_and(|task| task.is_finished())
        {
            let result = self.preparing.take().expect("finished task").join();
            if self.closing.is_none() {
                match result {
                    Ok(Ok(spec)) => {
                        match self
                            .host
                            .new_editor_channel()
                            .map_err(|_| ())
                            .and_then(|channel| {
                                EditorInitialization::begin(spec, channel, window).map_err(|_| ())
                            }) {
                            Ok(initialization) => self.initializing = Some(initialization),
                            Err(_) => {
                                self.error =
                                    Some("The editor could not open. Your document is safe.")
                            }
                        }
                    }
                    _ => {
                        self.error = Some(
                            "Trusted editor preparation failed; the source document is retained.",
                        )
                    }
                }
            }
            changed = true;
        }
        if let Some(initialization) = &mut self.initializing {
            match initialization.poll(self.closing.is_some(), window, cx) {
                EditorInitializationPoll::Ready(runtime) => {
                    self.runtime = Some(*runtime);
                    self.initializing = None;
                    changed = true;
                }
                EditorInitializationPoll::Failed => {
                    self.error = Some("The editor could not open. Your document is safe.");
                    changed = true;
                }
                EditorInitializationPoll::TimedOut => {
                    self.error = Some("The editor took too long to open. Your document is safe.");
                    changed = true;
                }
                EditorInitializationPoll::Cancelled => changed = true,
                EditorInitializationPoll::Pending | EditorInitializationPoll::Finished => {}
            }
        }
        if let Some(runtime) = &mut self.runtime {
            let before = runtime.snapshot();
            runtime.poll(cx);
            let state = runtime.snapshot();
            if let Some(revision) = state["documentRevision"].as_u64() {
                self.jobs
                    .update(cx, |jobs, _| jobs.set_current_revision(revision));
            }
            // First show/focus occurs only from the measured GPUI paint path.
            // Hidden loading bounds are never exposed by a timer callback.
            if self.closing.is_some()
                && !self.close_refused
                && !self.measurement_editor_action.failed
                && self.error.is_none()
                && matches!(runtime.close_state(), EditorCloseState::Open)
                && state["bound"] == true
                && runtime.request_close(cx).is_err()
            {
                // Synchronous rejection left the runtime Open: no flush was
                // admitted. Do not automatically replay it on the next tick.
                self.close_refused = true;
            }
            changed |= before != runtime.snapshot();
        }
        if changed {
            cx.notify();
        }
    }
    fn place_editor(
        &mut self,
        bounds: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        viewport: [f32; 2],
        cx: &mut Context<Self>,
    ) {
        let Some(runtime) = &mut self.runtime else {
            return;
        };
        let rect = [
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ];
        let fits = rect.iter().all(|n| n.is_finite())
            && rect[2] > 0.
            && rect[3] > 0.
            && bounds.intersect(&clip) == bounds
            && viewport.iter().all(|n| n.is_finite() && *n > 0.)
            && rect[0] >= 0.
            && rect[1] >= 0.
            && rect[0] + rect[2] <= viewport[0]
            && rect[1] + rect[3] <= viewport[1];
        let eligible = self.visible
            && self.tab == Tab::Editor
            && self.closing.is_none()
            && self.error.is_none()
            && runtime.snapshot()["bound"] == true
            && matches!(runtime.close_state(), EditorCloseState::Open);
        if !fits || !eligible {
            if runtime.entity().is_some() && runtime.set_visible(false, cx).is_err() {
                self.error = Some("Native editor visibility is unconfirmed.");
            }
            runtime.invalidate_measurement_paint();
            self.shown = false;
            self.placed_bounds = None;
            return;
        }
        let Some(entity) = runtime.entity() else {
            runtime.invalidate_measurement_paint();
            self.shown = false;
            self.placed_bounds = None;
            if runtime.set_visible(false, cx).is_err() {
                self.error = Some("Native editor visibility is unconfirmed.");
            }
            return;
        };
        let was_shown = self.shown;
        let placed = update_editor_placement(
            &mut self.shown,
            &mut self.placed_bounds,
            rect,
            || {
                entity
                    .read(cx)
                    .set_bounds(wry::Rect {
                        position: wry::dpi::LogicalPosition::new(
                            f64::from(rect[0]),
                            f64::from(rect[1]),
                        )
                        .into(),
                        size: wry::dpi::LogicalSize::new(f64::from(rect[2]), f64::from(rect[3]))
                            .into(),
                    })
                    .is_ok()
                    && (was_shown || runtime.set_visible(true, cx).is_ok())
            },
            || runtime.set_visible(false, cx).is_ok(),
        );
        match placed {
            Ok(_) => {
                runtime.record_measurement_paint();
                if !was_shown {
                    let _ = runtime.focus(cx);
                    cx.notify();
                }
            }
            Err(()) => {
                runtime.invalidate_measurement_paint();
                self.error = Some("Native editor placement is unconfirmed.");
                cx.notify();
            }
        }
    }
    fn close(&mut self, request: SurfaceClose, cx: &mut Context<Self>) -> Option<OwnerReceipt> {
        let request = match request {
            SurfaceClose::Begin { request_id } => {
                if self.closing.as_ref().is_some_and(|id| id != &request_id) {
                    return None;
                }
                self.closing = Some(request_id.clone());
                if self.measurement_editor_action.active.is_some() {
                    self.measurement_editor_action.failed = true;
                    if let Some(runtime) = &mut self.runtime {
                        runtime.fail_measurement_dispatch();
                    }
                }
                if let Some(initialization) = &mut self.initializing {
                    initialization.cancel();
                }
                if let Some(state) = &mut self.golden {
                    state.requests.begin_close();
                    if !state.done || state.observer.is_some() || state.requests.pending() {
                        state.unknown = true;
                    }
                }
                if let Some(state) = &mut self.continuation {
                    state.requests.begin_close();
                }
                self.jobs.update(cx, |jobs, _| jobs.begin_close());
                if let Some(exports) = &self.exports {
                    exports.update(cx, |panel, _| panel.begin_close());
                }
                if let Some(assets) = &self.assets {
                    assets.update(cx, |assets, _| assets.begin_close());
                }
                if self.set_visible(false, cx).is_err() {
                    self.error =
                        Some("Native editor hide is unconfirmed; the owner remains retained.");
                    return Some(OwnerReceipt::unknown(&self.owner_id));
                }
                if let Some(runtime) = &mut self.runtime {
                    if matches!(runtime.close_state(), EditorCloseState::Open)
                        && runtime.snapshot()["bound"] == true
                    {
                        if self.measurement_editor_action.failed {
                            let status = runtime.measurement_failure_close_status(cx);
                            match measurement_failed_close_attempt(status, || {
                                runtime.request_close(cx).is_ok()
                            }) {
                                MeasurementCloseAttempt::Pending => return None,
                                MeasurementCloseAttempt::Unknown => {
                                    return Some(OwnerReceipt::unknown(&self.owner_id))
                                }
                                MeasurementCloseAttempt::Submitted(ok) => self.close_refused = !ok,
                            }
                        } else {
                            self.close_refused = runtime.request_close(cx).is_err();
                        }
                    }
                }
                request_id
            }
            SurfaceClose::Poll { request_id } => request_id,
        };
        if self.closing.as_ref() != Some(&request) || self.preparing.is_some() {
            return None;
        }
        if self.measurement_editor_action.failed && !self.close_refused {
            if let Some(runtime) = &mut self.runtime {
                if matches!(runtime.close_state(), EditorCloseState::Open)
                    && runtime.snapshot()["bound"] == true
                {
                    let status = runtime.measurement_failure_close_status(cx);
                    match measurement_failed_close_attempt(status, || {
                        runtime.request_close(cx).is_ok()
                    }) {
                        MeasurementCloseAttempt::Pending => return None,
                        MeasurementCloseAttempt::Unknown => {
                            return Some(OwnerReceipt::unknown(&self.owner_id))
                        }
                        MeasurementCloseAttempt::Submitted(ok) => self.close_refused = !ok,
                    }
                }
            }
        }
        // This receipt also retains the actual GPUI parent: the shell cannot
        // detach this destination or remove its HWND without every owner drain.
        if let Some(initialization) = &self.initializing {
            match initialization.cleanup_state() {
                EditorInitializationCleanup::Pending => return None,
                EditorInitializationCleanup::Unknown => {
                    return Some(OwnerReceipt::unknown(&self.owner_id))
                }
                EditorInitializationCleanup::Settled => {}
            }
        }
        if self.golden.as_ref().is_some_and(|state| {
            state.unknown
                || state.requests.unknown
                || state.requests.pending()
                || state.observer.is_some()
        }) {
            return Some(OwnerReceipt::unknown(&self.owner_id));
        }
        if let Some(state) = &self.continuation {
            if state.requests.pending() {
                return None;
            }
            if state.requests.unknown {
                return Some(OwnerReceipt::unknown(&self.owner_id));
            }
        }
        let jobs = merged_auxiliary_state(
            self.jobs.read(cx).close_state(),
            self.exports
                .as_ref()
                .map(|panel| panel.read(cx).close_state()),
        );
        let assets = self.assets.as_ref().map(|a| a.read(cx).close_state());
        if jobs.pending > 0 || assets.is_some_and(|a| a.pending > 0) {
            return None;
        }
        let runtime_state = self.runtime.as_ref().map(|r| r.snapshot());
        let refused = self.close_refused
            && self
                .runtime
                .as_ref()
                .is_some_and(|r| matches!(r.close_state(), EditorCloseState::Open));
        if refused
            && runtime_state
                .as_ref()
                .is_some_and(|s| s["pending"] != 0 || s["queued"] != 0)
        {
            return None;
        }
        destination_receipt(
            &self.owner_id,
            self.runtime.as_ref().map(|runtime| runtime.close_state()),
            refused,
            jobs,
            assets,
        )
    }
    fn resume_close(&mut self, request: &str, cx: &mut Context<Self>) -> bool {
        if self.closing.as_deref() != Some(request)
            || self.preparing.is_some()
            || self.initializing.as_ref().is_some_and(|initialization| {
                initialization.cleanup_state() != EditorInitializationCleanup::Settled
            })
        {
            return false;
        }
        if self.golden.as_ref().is_some_and(|state| {
            state.unknown || state.requests.pending() || state.observer.is_some()
        }) {
            return false;
        }
        // Admitted editor close is irreversible. Its blocked/unknown proof is
        // never cleared or replayed by a window-level cancellation.
        if self.runtime.as_ref().is_some_and(|r| {
            let state = r.snapshot();
            !matches!(r.close_state(), EditorCloseState::Confirmed)
                && !crate::continuation_shell::lifecycle::unadmitted_editor_can_resume(
                    self.close_refused,
                    matches!(r.close_state(), EditorCloseState::Open),
                    state["pending"].as_u64(),
                    state["queued"].as_u64(),
                )
        }) {
            return false;
        }
        let jobs = merged_auxiliary_state(
            self.jobs.read(cx).close_state(),
            self.exports
                .as_ref()
                .map(|panel| panel.read(cx).close_state()),
        );
        let assets = self.assets.as_ref().map(|a| a.read(cx).close_state());
        if jobs.pending > 0 || jobs.unknown || assets.is_some_and(|a| a.pending > 0 || a.unknown) {
            return false;
        }
        if self
            .exports
            .as_ref()
            .is_some_and(|panel| !panel.update(cx, |panel, _| panel.resume_close()))
        {
            return false;
        }
        if !self.jobs.update(cx, |jobs, _| jobs.resume_close()) {
            return false;
        }
        if let Some(assets) = &self.assets {
            if !assets.update(cx, |assets, _| assets.resume_close()) {
                return false;
            }
        }
        if let Some(state) = &mut self.continuation {
            if !state.requests.resume_close() {
                return false;
            }
        }
        if let Some(state) = &mut self.golden {
            if !state.requests.resume_close() {
                return false;
            }
        }
        self.closing = None;
        self.close_refused = false;
        cx.notify();
        true
    }
    fn snapshot(&self, cx: &App) -> Value {
        let jobs = self.jobs.read(cx).close_state();
        let assets = self.assets.as_ref().map(|a| a.read(cx).close_state());
        // Explicit allowlist: no asset headers, source tokens, paths or document contents.
        let editor=self.runtime.as_ref().map(|runtime| {let state=runtime.snapshot();json!({"bound":state["bound"],"nativeVisible":state["nativeVisible"],"documentRevision":state["documentRevision"],"pending":state["pending"],"queued":state["queued"],"ownerRevokeConfirmed":state["ownerRevokeConfirmed"],"close":match runtime.close_state(){EditorCloseState::Open=>"open",EditorCloseState::Pending=>"pending",EditorCloseState::Confirmed=>"confirmed",EditorCloseState::Blocked(_)=>"blocked"}})});
        json!({"viewId":self.owner_id,"tab":match self.tab{Tab::Editor=>"editor",Tab::Assets=>"assets",Tab::Export=>"export",Tab::Jobs=>"jobs"},"preparing":self.preparing.is_some(),"initialization":self.initializing.as_ref().map(|initialization|initialization.snapshot()),"closing":self.closing.is_some(),"failed":self.error.is_some(),"editor":editor,"jobs":{"pending":jobs.pending,"unknown":jobs.unknown,"dirty":jobs.dirty},"assets":assets.map(|a|json!({"pending":a.pending,"unknown":a.unknown,"dirty":a.dirty})),"export":self.exports.as_ref().map(|panel|panel.read(cx).snapshot())})
    }
}
impl Render for WorkDestination {
    #[inline(never)]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.started {
            self.started = true;
            if self.tab == Tab::Editor {
                self.prepare_editor();
            }
        }
        let mut tabs = div().flex().gap_2();
        for (tab, id, label) in [
            (Tab::Editor, "work.destination.editor", "Editor"),
            (Tab::Assets, "work.destination.assets", "Assets and brands"),
            (Tab::Export, "work.destination.export", "Export"),
            (Tab::Jobs, "work.destination.jobs", "Jobs"),
        ] {
            if self.item_id.is_none() && tab != Tab::Jobs {
                continue;
            }
            tabs = tabs.child(
                Button::new(id)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.select_tab(tab, cx))),
            );
        }
        let content = match self.tab {
            Tab::Editor => self
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.entity())
                .map(|entity| EditorPlacement {inner:entity.into_any_element(),owner:cx.entity().downgrade()}.into_any_element())
                .unwrap_or_else(|| {
                    div()
                        .child(self.error.unwrap_or(if self.runtime.as_ref().is_some_and(|r|matches!(r.close_state(),EditorCloseState::Confirmed)) {
                            "Editor closed. Close this destination and reopen the item to continue editing."
                        } else if self.closing.is_some() {
                            "Editor closed or closing; source retained."
                        } else {
                            "Preparing trusted editor…"
                        }))
                        .into_any_element()
                }),
            Tab::Assets => self
                .assets
                .as_ref()
                .map(|a| a.clone().into_any_element())
                .unwrap_or_else(|| {
                    div()
                        .child("Select a Work item to browse its assets.")
                        .into_any_element()
                }),
            Tab::Export => self.exports.as_ref().map(|panel|panel.clone().into_any_element()).unwrap_or_else(||div().child("Select a saved Work item to export.").into_any_element()),
            Tab::Jobs => self.jobs.clone().into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(tabs)
            .child(div().flex_1().min_h_0().child(content))
            .child("Open the editor to preview and apply a brand to its current retained snapshot.")
    }
}

/// Records the native editor's actual laid-out content rectangle and inherited
/// clip. First exposure happens after child layout, never from fixed bounds.
struct EditorPlacement {
    inner: AnyElement,
    owner: WeakEntity<WorkDestination>,
}
impl IntoElement for EditorPlacement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for EditorPlacement {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.inner.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(window, cx);
        let clip = window.content_mask().bounds;
        let size = window.viewport_size();
        let viewport = [f32::from(size.width), f32::from(size.height)];
        let _ = self
            .owner
            .update(cx, |this, cx| this.place_editor(bounds, clip, viewport, cx));
    }
}

#[cfg(test)]
pub(crate) mod receipt_tests {
    use crate::continuation_measurement_contract::{
        MeasurementOperation, TrustedMeasurementBinding, ValidatedMeasurementPlan,
    };
    use crate::continuation_measurement_editor_proof::{EditorOpenFacts, EditorOpenProof};
    use crate::continuation_measurement_ledger::{
        ActionReceipt, MeasurementLedger, Observation, PhaseAdmission, PhaseOwner, ReadyReceipt,
        StartReceipt, ViewIdentity,
    };
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    pub(crate) fn fixture() -> (MeasurementLedger, ActionReceipt, EditorOpenFacts) {
        let fixtures: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/continuation_measurement_contract2.json"
        ))
        .unwrap();
        let plan = fixtures["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == "full120s-mixed-edit-personal120")
            .unwrap()["canonicalPlan"]
            .as_str()
            .unwrap();
        let hash = format!("{:x}", Sha256::digest(plan.as_bytes()));
        let binding = TrustedMeasurementBinding {
            session_id: "20261109-0000-4000-8000-000000000001".into(),
            target: "native".into(),
            source_sha256: "a".repeat(64),
            artifact_sha256: "b".repeat(64),
            corpus_sha256: "c".repeat(64),
            preparation_sha256: "d".repeat(64),
            plan_sha256: hash,
        };
        let plan = ValidatedMeasurementPlan::parse(plan.as_bytes(), &binding).unwrap();
        let action = plan.actions()[0].clone();
        assert_eq!(action.operation, MeasurementOperation::EditorOpen);
        let mut ledger = MeasurementLedger::new(
            plan,
            PhaseOwner {
                id: "owner".into(),
                generation: "generation".into(),
                phase_id: "phase".into(),
            },
            0,
        )
        .unwrap();
        let obs = |ledger: &MeasurementLedger, n| Observation {
            binding: ledger.binding(),
            observation_id: format!("observation-{n}"),
            sequence: n,
            unknown: false,
            receipt_sha256: "e".repeat(64),
        };
        let view = ViewIdentity {
            id: "editor-view".into(),
            epoch: 1,
        };
        ledger
            .admit_ready(
                1,
                ReadyReceipt {
                    observation: obs(&ledger, 1),
                    view: view.clone(),
                    trusted: true,
                    committed: true,
                    visible: true,
                    focused: true,
                    editable: true,
                },
            )
            .unwrap();
        ledger
            .start_phase(
                2,
                StartReceipt {
                    observation: obs(&ledger, 2),
                    admission: PhaseAdmission::PreparedLocal,
                },
            )
            .unwrap();
        let receipt = ActionReceipt {
            observation: obs(&ledger, 3),
            action_id: action.id.clone(),
            operation: action.operation,
            owner: crate::continuation_measurement_contract::MeasurementOwner::Editor,
            view: view.clone(),
            source_id: "editor-source".into(),
            baseline_revision: 4,
            revision: 4,
            layout_epoch: 1,
        };
        let proof = EditorOpenFacts {
            phase: ledger.binding(),
            item_id: "editor-item".into(),
            view,
            source_id: "editor-source".into(),
            action_id: action.id,
            observer_serial: 1,
            paint_serial: 1,
            saved_revision: 4,
            edit_sequence: 0,
            saved_sequence: 0,
            title: "Original".into(),
            document_sha256: "a".repeat(64),
            content_sha256: "b".repeat(64),
            snapshot_source: "source-saved-document".into(),
            dirty: false,
            outcome_unknown: false,
            pending_mutations: 0,
            pending_transfers: 0,
            pending_drafts: 0,
            pending_asset_streams: 0,
            flush_state: "idle".into(),
        };
        (ledger, receipt, proof)
    }

    // The ledger is real; proof facts here are controlled test fixtures.
    pub(crate) fn operator_ledger_fixture(item_id: &str) -> (MeasurementLedger, crate::continuation_measurement_contract::MeasurementAction, crate::continuation_measurement_ledger::InputRequest) {
        use crate::continuation_measurement_editor_proof::EditorMutationJoin;
        use crate::continuation_measurement_ledger::InputRequest;
        let (mut ledger, mut receipt, mut proof) = fixture();
        receipt.source_id = item_id.into();
        proof.item_id = item_id.into();
        proof.source_id = item_id.into();
        ledger.admit_editor_open(2, receipt, EditorOpenProof::mint(proof)).unwrap();
        let action = ledger.due_action(2002).unwrap().unwrap();
        let mut state = super::MeasurementEditorActionState { active: Some(action.clone()), ..Default::default() };
        let mut baseline = mutation_snapshot(&ledger, &action.id, 2, 4, 0, "Original", "b", true, EditorMutationJoin::Baseline);
        baseline.facts.snapshot.item_id = item_id.into();
        baseline.facts.snapshot.source_id = item_id.into();
        state.arm_baseline(2002, &mut ledger, baseline).unwrap();
        let request = InputRequest { action_id: action.id.clone(), view: ViewIdentity { id: "editor-view".into(), epoch: 1 }, source_id: item_id.into(), baseline_revision: 4, input_serial: 1, layout_epoch: 2 };
        ledger.arm_input(2002, request.clone()).unwrap();
        (ledger, action, request)
    }
    // The ledger is real; earlier actions and source proofs are controlled fixtures.
    pub(crate) fn command_operator_ledger_fixture(item_id: &str, index: usize) -> (MeasurementLedger, crate::continuation_measurement_contract::MeasurementAction) {
        use crate::continuation_measurement_editor_proof::EditorMutationJoin;
        assert!((2..=4).contains(&index));
        let (mut ledger, mut receipt, mut proof) = fixture();
        receipt.source_id = item_id.into(); proof.item_id = item_id.into(); proof.source_id = item_id.into();
        ledger.admit_editor_open(2, receipt, EditorOpenProof::mint(proof)).unwrap();
        ledger.test_seed_prior_editor_actions(index, 4, 1);
        let at = 2 + index as u64 * 2000;
        let action = ledger.due_action(at).unwrap().unwrap();
        let (title, content) = if index == 3 { ("Original", "b") } else { ("Measurement design 0", "c") };
        let mut baseline = mutation_snapshot(&ledger, &action.id, index as u64 + 2, 4, 1, title, content, false, EditorMutationJoin::Baseline);
        baseline.facts.snapshot.item_id = item_id.into(); baseline.facts.snapshot.source_id = item_id.into();
        ledger.arm_editor(at, &action.id, baseline).unwrap();
        (ledger, action)
    }

    fn mutation_snapshot(
        ledger: &MeasurementLedger,
        action_id: &str,
        observer_serial: u64,
        saved_revision: u64,
        edit_sequence: u64,
        title: &str,
        content: &str,
        saved: bool,
        join: crate::continuation_measurement_editor_proof::EditorMutationJoin,
    ) -> crate::continuation_measurement_editor_proof::EditorMutationProof {
        use crate::continuation_measurement_editor_proof::{
            EditorMutationFacts, EditorMutationProof,
        };
        let (_, _, mut snapshot) = fixture();
        snapshot.phase = ledger.binding();
        snapshot.action_id = action_id.into();
        snapshot.observer_serial = observer_serial;
        snapshot.paint_serial = match observer_serial {
            2 => 1,
            3 | 4 => 4,
            5 | 6 => 5,
            7 | 8 => 6,
            9 => 7,
            _ => 0,
        };
        snapshot.saved_revision = saved_revision;
        snapshot.edit_sequence = edit_sequence;
        snapshot.saved_sequence = if saved { edit_sequence } else { 0 };
        snapshot.title = title.into();
        snapshot.content_sha256 = content.repeat(64);
        snapshot.snapshot_source = if saved {
            "source-saved-document"
        } else {
            "host-retained-draft"
        }
        .into();
        snapshot.dirty = !saved;
        EditorMutationProof::test_mint(EditorMutationFacts {
            snapshot,
            join,
            retained_sequence: (!saved).then_some(edit_sequence),
            non_title_sha256: Some("9".repeat(64)),
        })
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_open_dispatch_admits_actual_ledger_once() {
        let (mut ledger, receipt, proof) = fixture();
        let action = ledger.due_action(2).unwrap().unwrap();
        let mut state = super::MeasurementEditorActionState {
            active: Some(action.clone()),
            ..Default::default()
        };
        state
            .admit_open(
                2,
                &mut ledger,
                receipt.observation,
                EditorOpenProof::mint(proof),
            )
            .expect("owner open proof must advance current ledger action");
        assert_eq!(ledger.snapshot().actions_completed, 1);
        assert!(
            state.completed(&action).is_err(),
            "open cannot complete twice"
        );
    }
    #[::core::prelude::v1::test]
    fn owner_receipt_editor_l1_identity_is_joined_to_l2_actual_proof() {
        use crate::continuation_measurement_editor_proof::{EditorCompletionProof, EditorInputEvidence, EditorMutationJoin};
        use crate::continuation_measurement_ledger::InputRequest;
        let (mut ledger, _, proof) = fixture();
        let open_action = ledger.due_action(2).unwrap().unwrap();
        super::route_editor_open_owned(2, &mut ledger, &open_action, EditorOpenProof::mint(proof)).unwrap();
        let action = ledger.due_action(2002).unwrap().unwrap();
        let baseline = mutation_snapshot(&ledger, &action.id, 2, 4, 0, "Original", "b", true, EditorMutationJoin::Baseline);
        ledger.arm_editor(2002, &action.id, baseline).unwrap();
        let view = ViewIdentity { id: "editor-view".into(), epoch: 1 };
        ledger.arm_input(2002, InputRequest { action_id: action.id.clone(), view: view.clone(), source_id: "editor-source".into(), baseline_revision: 4, input_serial: 1, layout_epoch: 2 }).unwrap();
        // Controlled fixture values stand in for the already-validated actual L1 callback.
        let evidence = EditorInputEvidence { action_id: action.id.clone(), view, source_id: "editor-source".into(), revision: 4, input_serial: 1, content_sha256: format!("{:x}", Sha256::digest("Measurement design 0".as_bytes())), layout_epoch: 3 };
        let permit = super::route_editor_input_owned(2002, &mut ledger, &action, evidence).unwrap();
        assert_eq!(permit.observation_id, "owner-observation-4");
        assert_eq!(permit.observation_sequence, 4);
        let l1 = ledger.latest_observation_fixture().unwrap();
        let expected = br#"{"actionId":"mixed-edit-personal120-2","contentSha256":"11298a4a036f72930fdd6da21d0bd360bb6580cbf14651062d4e517736f7549d","domain":"musebench.measurement.owner-observation.v1","inputSerial":1,"kind":"editor-input","layoutEpoch":3,"navigationEpoch":1,"ownerGeneration":"generation","ownerId":"owner","phaseId":"phase","planSha256":"8de2edcccdda32722e6c0bfe42780b4f90c2015b861e0ac807c76c27920b7f9d","revision":4,"sequence":4,"sessionId":"20261109-0000-4000-8000-000000000001","sourceId":"editor-source","target":"native","viewId":"editor-view"}"#;
        assert_eq!(ledger.latest_owned_receipt_bytes_fixture().as_deref(), Some(expected.as_slice()));
        assert_eq!(l1.receipt_sha256, "e13fd1f0294e78079b626953d8aea0db2fcc5e634930274823a89d6ca00e5edf");
        let input_digest = l1.receipt_sha256;
        let mutation = mutation_snapshot(&ledger, &action.id, 3, 4, 1, "Measurement design 0", "c", false,
            EditorMutationJoin::Input { input_serial: permit.input_serial, observation_id: permit.observation_id.clone(), observation_sequence: permit.observation_sequence });
        let completion = EditorCompletionProof::test_input(mutation, permit);
        super::route_editor_completion_owned(2002, &mut ledger, &action, 4, completion).unwrap();
        let l2 = ledger.latest_observation_fixture().unwrap();
        assert_eq!(l2.sequence, 5);
        assert_eq!(l2.observation_id, "owner-observation-5");
        assert_ne!(l2.receipt_sha256, input_digest);
        let expected = br#"{"actionId":"mixed-edit-personal120-2","contentSha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","dirty":true,"documentSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","domain":"musebench.measurement.owner-observation.v1","editSequence":1,"flushState":"idle","inputSerial":1,"itemId":"editor-item","joinKind":"input","joinObservationId":"owner-observation-4","joinObservationSequence":4,"kind":"editor-completion","navigationEpoch":1,"nonTitleSha256":"9999999999999999999999999999999999999999999999999999999999999999","observerSerial":3,"outcomeUnknown":false,"ownerGeneration":"generation","ownerId":"owner","paintSerial":4,"pendingAssetStreams":0,"pendingDrafts":0,"pendingMutations":0,"pendingTransfers":0,"phaseId":"phase","planSha256":"8de2edcccdda32722e6c0bfe42780b4f90c2015b861e0ac807c76c27920b7f9d","retainedSequence":1,"savedRevision":4,"savedSequence":0,"sequence":5,"sessionId":"20261109-0000-4000-8000-000000000001","snapshotSource":"host-retained-draft","sourceId":"editor-source","target":"native","titleSha256":"11298a4a036f72930fdd6da21d0bd360bb6580cbf14651062d4e517736f7549d","viewId":"editor-view"}"#;
        assert_eq!(ledger.latest_owned_receipt_bytes_fixture().as_deref(), Some(expected.as_slice()));
        assert_eq!(l2.receipt_sha256, "7e587d8540bc43aab01bb4ab360b5de3e7adc2fe5a41faf3d56e0da46a502656");

        assert_eq!(ledger.snapshot().actions_completed, 2);
    }
    #[::core::prelude::v1::test]
    fn owner_receipt_editor_foreign_l1_join_cannot_mint_l2() {
        use crate::continuation_measurement_editor_proof::{EditorCompletionProof, EditorInputEvidence, EditorMutationJoin};
        use crate::continuation_measurement_ledger::InputRequest;
        let (mut ledger, _, proof) = fixture();
        let open_action = ledger.due_action(2).unwrap().unwrap();
        super::route_editor_open_owned(2, &mut ledger, &open_action, EditorOpenProof::mint(proof)).unwrap();
        let action = ledger.due_action(2002).unwrap().unwrap();
        let baseline = mutation_snapshot(&ledger, &action.id, 2, 4, 0, "Original", "b", true, EditorMutationJoin::Baseline);
        ledger.arm_editor(2002, &action.id, baseline).unwrap();
        let view = ViewIdentity { id: "editor-view".into(), epoch: 1 };
        ledger.arm_input(2002, InputRequest { action_id: action.id.clone(), view: view.clone(), source_id: "editor-source".into(), baseline_revision: 4, input_serial: 1, layout_epoch: 2 }).unwrap();
        // Controlled fixture values stand in for the already-validated actual L1 callback.
        let evidence = EditorInputEvidence { action_id: action.id.clone(), view, source_id: "editor-source".into(), revision: 4, input_serial: 1, content_sha256: format!("{:x}", Sha256::digest("Measurement design 0".as_bytes())), layout_epoch: 3 };
        let permit = super::route_editor_input_owned(2002, &mut ledger, &action, evidence).unwrap();
        assert_eq!(permit.observation_id, "owner-observation-4");
        assert_eq!(permit.observation_sequence, 4);
        let l1 = ledger.latest_observation_fixture().unwrap();
        let expected = br#"{"actionId":"mixed-edit-personal120-2","contentSha256":"11298a4a036f72930fdd6da21d0bd360bb6580cbf14651062d4e517736f7549d","domain":"musebench.measurement.owner-observation.v1","inputSerial":1,"kind":"editor-input","layoutEpoch":3,"navigationEpoch":1,"ownerGeneration":"generation","ownerId":"owner","phaseId":"phase","planSha256":"8de2edcccdda32722e6c0bfe42780b4f90c2015b861e0ac807c76c27920b7f9d","revision":4,"sequence":4,"sessionId":"20261109-0000-4000-8000-000000000001","sourceId":"editor-source","target":"native","viewId":"editor-view"}"#;
        assert_eq!(ledger.latest_owned_receipt_bytes_fixture().as_deref(), Some(expected.as_slice()));
        assert_eq!(l1.receipt_sha256, "e13fd1f0294e78079b626953d8aea0db2fcc5e634930274823a89d6ca00e5edf");
        let mutation = mutation_snapshot(&ledger, &action.id, 3, 4, 1, "Measurement design 0", "c", false,
            EditorMutationJoin::Input { input_serial: permit.input_serial, observation_id: "foreign-observation".into(), observation_sequence: permit.observation_sequence });
        let completion = EditorCompletionProof::test_input(mutation, permit);
        assert!(super::route_editor_completion_owned(2002, &mut ledger, &action, 4, completion).is_err());
        assert_eq!(ledger.snapshot().actions_completed, 1);
        assert_eq!(ledger.latest_observation_fixture().unwrap().observation_id, "owner-observation-4");
        assert_eq!(ledger.latest_owned_receipt_bytes_fixture().as_deref(), Some(expected.as_slice()), "rejected L2 cannot replace the L1 receipt");
    }
    #[::core::prelude::v1::test]
    fn owner_receipt_editor_open_consumes_actual_proof_and_same_ledger_sequence() {
        let (mut ledger, _supplied_receipt, proof) = fixture();
        let action = ledger.due_action(2).unwrap().unwrap();
        super::route_editor_open_owned(2, &mut ledger, &action, EditorOpenProof::mint(proof)).expect("actual owner proof admits the action");
        assert_eq!(ledger.snapshot().actions_completed, 1);
        let observation = ledger.latest_observation_fixture().expect("accepted editor proof creates observation");
        assert_eq!(observation.binding, ledger.binding());
        assert_eq!(observation.sequence, 3);
        assert_eq!(observation.observation_id, "owner-observation-3");
        let expected = br#"{"actionId":"mixed-edit-personal120-1","contentSha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","dirty":false,"documentSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","domain":"musebench.measurement.owner-observation.v1","editSequence":0,"flushState":"idle","itemId":"editor-item","kind":"editor-open","navigationEpoch":1,"observerSerial":1,"outcomeUnknown":false,"ownerGeneration":"generation","ownerId":"owner","paintSerial":1,"pendingAssetStreams":0,"pendingDrafts":0,"pendingMutations":0,"pendingTransfers":0,"phaseId":"phase","planSha256":"8de2edcccdda32722e6c0bfe42780b4f90c2015b861e0ac807c76c27920b7f9d","savedRevision":4,"savedSequence":0,"sequence":3,"sessionId":"20261109-0000-4000-8000-000000000001","snapshotSource":"source-saved-document","sourceId":"editor-source","target":"native","titleSha256":"88d759ea02cef4b82885c6c620473162757c75522805707c20e2be76a40a2825","viewId":"editor-view"}"#;
        assert_eq!(ledger.latest_owned_receipt_bytes_fixture().as_deref(), Some(expected.as_slice()));
        assert_eq!(observation.receipt_sha256, "92c518aea8bbd14af3ac21c98e3d24d82f2662ff7749786c7a352a507d24072a");
    }
    #[::core::prelude::v1::test]
    fn owner_receipt_editor_stale_paint_cannot_mint_or_advance() {
        let (mut ledger, _, mut proof) = fixture();
        let action = ledger.due_action(2).unwrap().unwrap();
        proof.paint_serial = 0;
        assert!(super::route_editor_open_owned(2, &mut ledger, &action, EditorOpenProof::mint(proof)).is_err());
        assert_eq!(ledger.snapshot().actions_completed, 0);
        assert!(ledger.latest_owned_receipt_bytes_fixture().is_none());
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_title_baseline_must_arm_actual_ledger_before_input() {
        use crate::continuation_measurement_editor_proof::EditorMutationJoin;
        use crate::continuation_measurement_ledger::InputRequest;
        let (mut ledger, receipt, proof) = fixture();
        ledger
            .admit_editor_open(2, receipt, EditorOpenProof::mint(proof))
            .unwrap();
        let action = ledger.due_action(2002).unwrap().unwrap();
        let mut state = super::MeasurementEditorActionState {
            active: Some(action.clone()),
            ..Default::default()
        };
        let baseline = mutation_snapshot(
            &ledger,
            &action.id,
            2,
            4,
            0,
            "Original",
            "b",
            true,
            EditorMutationJoin::Baseline,
        );
        state
            .arm_baseline(2002, &mut ledger, baseline)
            .expect("actual owner baseline must arm current action");
        let request = InputRequest {
            action_id: action.id,
            view: ViewIdentity {
                id: "editor-view".into(),
                epoch: 1,
            },
            source_id: "editor-source".into(),
            baseline_revision: 4,
            input_serial: 1,
            layout_epoch: 2,
        };
        ledger
            .arm_input(2002, request)
            .expect("L0 follows owner baseline");
        assert_eq!(ledger.snapshot().actions_completed, 1);
    }
    fn dispatch_mutation_baseline(
        index: usize,
        at: u64,
        rev: u64,
        seq: u64,
        title: &str,
        content: &str,
        saved: bool,
    ) {
        use crate::continuation_measurement_editor_proof::EditorMutationJoin;
        {
            let (mut ledger, receipt, proof) = fixture();
            ledger
                .admit_editor_open(2, receipt, EditorOpenProof::mint(proof))
                .unwrap();
            ledger.test_seed_prior_editor_actions(index, rev, seq);
            let action = ledger.due_action(at).unwrap().unwrap();
            let mut state = super::MeasurementEditorActionState {
                active: Some(action.clone()),
                ..Default::default()
            };
            let baseline = mutation_snapshot(
                &ledger,
                &action.id,
                index as u64 + 2,
                rev,
                seq,
                title,
                content,
                saved,
                EditorMutationJoin::Baseline,
            );
            state
                .arm_baseline(at, &mut ledger, baseline)
                .expect("each command arms from its own owner observation");
            assert_eq!(ledger.snapshot().actions_completed, index);
        }
    }

    #[::core::prelude::v1::test]
    fn mixed_destination_undo_uses_its_own_baseline() {
        dispatch_mutation_baseline(2, 4002, 4, 1, "Measurement design 0", "c", false);
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_redo_uses_its_own_baseline() {
        dispatch_mutation_baseline(3, 6002, 4, 2, "Original", "b", false);
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_save_uses_its_own_baseline() {
        dispatch_mutation_baseline(4, 8002, 5, 3, "Measurement design 0", "c", true);
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_title_routes_input_through_actual_ledger_permit() {
        use crate::continuation_measurement_editor_proof::EditorMutationJoin;
        use crate::continuation_measurement_ledger::{InputReceipt, InputRequest};
        let (mut ledger, open, proof) = fixture();
        ledger
            .admit_editor_open(2, open, EditorOpenProof::mint(proof))
            .unwrap();
        let action = ledger.due_action(2002).unwrap().unwrap();
        let baseline = mutation_snapshot(
            &ledger,
            &action.id,
            2,
            4,
            0,
            "Original",
            "b",
            true,
            EditorMutationJoin::Baseline,
        );
        ledger.arm_editor(2002, &action.id, baseline).unwrap();
        let view = ViewIdentity {
            id: "editor-view".into(),
            epoch: 1,
        };
        ledger
            .arm_input(
                2002,
                InputRequest {
                    action_id: action.id.clone(),
                    view: view.clone(),
                    source_id: "editor-source".into(),
                    baseline_revision: 4,
                    input_serial: 1,
                    layout_epoch: 2,
                },
            )
            .unwrap();
        let obs = Observation {
            binding: ledger.binding(),
            observation_id: "observation-4".into(),
            sequence: 4,
            unknown: false,
            receipt_sha256: "e".repeat(64),
        };
        let input = InputReceipt {
            observation: obs,
            action_id: action.id.clone(),
            view,
            source_id: "editor-source".into(),
            revision: 4,
            input_serial: 1,
            content_sha256: format!("{:x}", Sha256::digest("Measurement design 0".as_bytes())),
            layout_epoch: 3,
            handler_observed: true,
            visible: true,
            focused: true,
            editable: true,
        };
        let mut state = super::MeasurementEditorActionState {
            active: Some(action),
            ..Default::default()
        };
        let permit = state
            .admit_input(2002, &mut ledger, input)
            .expect("ledger must issue the input permit before source observer start");
        assert_eq!(permit.input_serial, 1);
        assert_eq!(ledger.snapshot().actions_completed, 1);
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_command_completion_routes_causal_proof_through_ledger() {
        use crate::continuation_measurement_editor_proof::{
            EditorCommandProof, EditorCompletionProof, EditorMutationJoin,
        };
        let (mut ledger, open, proof) = fixture();
        ledger
            .admit_editor_open(2, open, EditorOpenProof::mint(proof))
            .unwrap();
        ledger.test_seed_prior_editor_actions(2, 4, 1);
        let action = ledger.due_action(4002).unwrap().unwrap();
        let baseline = mutation_snapshot(
            &ledger,
            &action.id,
            4,
            4,
            1,
            "Measurement design 0",
            "c",
            false,
            EditorMutationJoin::Baseline,
        );
        ledger.arm_editor(4002, &action.id, baseline).unwrap();
        let proof = mutation_snapshot(
            &ledger,
            &action.id,
            5,
            4,
            2,
            "Original",
            "b",
            false,
            EditorMutationJoin::Command {
                operation: action.operation.clone(),
                callback_sequence: 1,
            },
        );
        let completion = EditorCompletionProof::test_command(
            proof,
            EditorCommandProof::test_mint(action.id.clone(), 1),
        );
        let receipt = ActionReceipt {
            observation: Observation {
                binding: ledger.binding(),
                observation_id: "observation-4".into(),
                sequence: 4,
                unknown: false,
                receipt_sha256: "e".repeat(64),
            },
            action_id: action.id.clone(),
            operation: action.operation.clone(),
            owner: crate::continuation_measurement_contract::MeasurementOwner::Editor,
            view: ViewIdentity {
                id: "editor-view".into(),
                epoch: 1,
            },
            source_id: "editor-source".into(),
            baseline_revision: 4,
            revision: 4,
            layout_epoch: 5,
        };
        let mut state = super::MeasurementEditorActionState {
            active: Some(action),
            ..Default::default()
        };
        state
            .admit_completion(4002, &mut ledger, receipt, completion)
            .expect("only joined command and source proof complete current action");
        assert_eq!(ledger.snapshot().actions_completed, 3);
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_owner_poll_uses_ledger_due_action_and_never_restarts_pending_open() {
        use super::MeasurementEditorStep as Step;
        let (mut ledger, receipt, proof) = fixture();
        let mut state = super::MeasurementEditorActionState::default();
        let mut calls = Vec::new();
        let mut receipt = Some(receipt);
        let mut proof = Some(proof);
        state
            .poll_editor_step(2, &mut ledger, |step, action, _| {
                calls.push((step, action.id.clone()));
                Ok(true)
            })
            .expect("start exact due open");
        state
            .poll_editor_step(3, &mut ledger, |step, action, _| {
                calls.push((step, action.id.clone()));
                Ok(false)
            })
            .expect("pending open observer stays owned");
        state
            .poll_editor_step(4, &mut ledger, |step, action, ledger| {
                calls.push((step, action.id.clone()));
                ledger
                    .admit_editor_open(
                        4,
                        receipt.take().unwrap(),
                        EditorOpenProof::mint(proof.take().unwrap()),
                    )
                    .map_err(|e| e.to_string())?;
                Ok(true)
            })
            .expect("exact settled proof completes open");
        assert_eq!(
            calls.iter().map(|x| x.0).collect::<Vec<_>>(),
            vec![Step::StartOpen, Step::PollOpen, Step::PollOpen]
        );
        assert!(calls.iter().all(|x| x.1 == calls[0].1));
        assert_eq!(ledger.snapshot().actions_completed, 1);
        let mut invoked = false;
        state
            .poll_editor_step(5, &mut ledger, |_, _, _| {
                invoked = true;
                Ok(true)
            })
            .expect("next canonical action not due");
        assert!(!invoked, "completed open is never replayed");
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_owner_poll_uses_original_deadline_and_retains_late_pending() {
        use crate::continuation_measurement_ledger::ActivityReceipt;
        let (mut ledger, _, _) = fixture();
        let mut state = super::MeasurementEditorActionState::default();
        state
            .poll_editor_step(2, &mut ledger, |_, _, _| Ok(true))
            .unwrap();
        for (n, time, bucket) in [(3, 3, 0), (4, 20001, 1)] {
            let obs = Observation {
                binding: ledger.binding(),
                observation_id: format!("activity-{n}"),
                sequence: n,
                unknown: false,
                receipt_sha256: "e".repeat(64),
            };
            ledger
                .admit_activity(
                    time,
                    ActivityReceipt {
                        observation: obs,
                        owner: if bucket == 0 {
                            crate::continuation_measurement_contract::MeasurementOwner::Editor
                        } else {
                            crate::continuation_measurement_contract::MeasurementOwner::Personal
                        },
                        view: ViewIdentity {
                            id: format!("activity-{bucket}"),
                            epoch: 1,
                        },
                        bucket_index: bucket,
                        progress: n,
                        layout_epoch: n,
                    },
                )
                .unwrap();
        }
        let mut count = 0;
        state
            .poll_editor_step(20002, &mut ledger, |_, _, _| {
                count += 1;
                Ok(false)
            })
            .expect("original deadline is inclusive");
        assert_eq!(count, 1);
        assert!(state
            .poll_editor_step(20003, &mut ledger, |_, _, _| {
                count += 1;
                Ok(true)
            })
            .is_err());
        assert_eq!(
            count, 1,
            "late callback is never polled or adopted after deadline"
        );
        assert!(
            state.active.is_some(),
            "deadline failure does not release outstanding owner"
        );
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_owner_poll_starts_observer_only_after_exact_command_finishes() {
        use super::MeasurementEditorStep as Step;
        use crate::continuation_measurement_editor_proof::EditorMutationJoin;
        let (mut ledger, receipt, proof) = fixture();
        ledger
            .admit_editor_open(2, receipt, EditorOpenProof::mint(proof))
            .unwrap();
        ledger.test_seed_prior_editor_actions(2, 4, 1);
        let action = ledger.due_action(4002).unwrap().unwrap();
        let baseline = mutation_snapshot(
            &ledger,
            &action.id,
            4,
            4,
            1,
            "Measurement design 0",
            "c",
            false,
            EditorMutationJoin::Baseline,
        );
        let mut baseline = Some(baseline);
        let mut state = super::MeasurementEditorActionState::default();
        let mut calls = Vec::new();
        for ready in [true, true, false, true, true] {
            state
                .poll_editor_step(4002, &mut ledger, |step, actual, ledger| {
                    assert_eq!(actual.id, action.id);
                    calls.push(step);
                    if step == Step::PollBaseline {
                        ledger
                            .arm_editor(4002, &actual.id, baseline.take().unwrap())
                            .map_err(|e| e.to_string())?;
                    }
                    Ok(ready)
                })
                .unwrap();
        }
        assert_eq!(
            calls,
            vec![
                Step::StartBaseline,
                Step::PollBaseline,
                Step::Command,
                Step::Command,
                Step::StartAfterCommand
            ]
        );
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_owner_poll_title_observer_waits_for_ledger_input_permit() {
        use super::MeasurementEditorStep as Step;
        use crate::continuation_measurement_editor_proof::EditorMutationJoin;
        use crate::continuation_measurement_ledger::{InputReceipt, InputRequest};
        let (mut ledger, open, proof) = fixture();
        ledger
            .admit_editor_open(2, open, EditorOpenProof::mint(proof))
            .unwrap();
        let action = ledger.due_action(2002).unwrap().unwrap();
        let mut baseline = Some(mutation_snapshot(
            &ledger,
            &action.id,
            2,
            4,
            0,
            "Original",
            "b",
            true,
            EditorMutationJoin::Baseline,
        ));
        let mut permit = None;
        let mut calls = Vec::new();
        let mut state = super::MeasurementEditorActionState::default();
        let mut input_polls = 0;
        for _ in 0..6 {
            state
                .poll_editor_step(2002, &mut ledger, |step, actual, ledger| {
                    assert_eq!(actual.id, action.id);
                    calls.push(step);
                    let view = ViewIdentity {
                        id: "editor-view".into(),
                        epoch: 1,
                    };
                    match step {
                        Step::PollBaseline => ledger
                            .arm_editor(2002, &actual.id, baseline.take().unwrap())
                            .map_err(|e| e.to_string())?,
                        Step::ArmInput => ledger
                            .arm_input(
                                2002,
                                InputRequest {
                                    action_id: actual.id.clone(),
                                    view,
                                    source_id: "editor-source".into(),
                                    baseline_revision: 4,
                                    input_serial: 1,
                                    layout_epoch: 2,
                                },
                            )
                            .map_err(|e| e.to_string())?,
                        Step::PollInput => {
                            input_polls += 1;
                            if input_polls == 1 {
                                return Ok(false);
                            }
                            let obs = Observation {
                                binding: ledger.binding(),
                                observation_id: "observation-4".into(),
                                sequence: 4,
                                unknown: false,
                                receipt_sha256: "e".repeat(64),
                            };
                            permit = Some(
                                ledger
                                    .admit_editor_input(
                                        2002,
                                        InputReceipt {
                                            observation: obs,
                                            action_id: actual.id.clone(),
                                            view,
                                            source_id: "editor-source".into(),
                                            revision: 4,
                                            input_serial: 1,
                                            content_sha256: format!(
                                                "{:x}",
                                                Sha256::digest("Measurement design 0".as_bytes())
                                            ),
                                            layout_epoch: 3,
                                            handler_observed: true,
                                            visible: true,
                                            focused: true,
                                            editable: true,
                                        },
                                    )
                                    .map_err(|e| e.to_string())?,
                            );
                        }
                        Step::StartAfterInput => assert!(
                            permit.take().is_some(),
                            "source observer starts only after ledger input admission"
                        ),
                        _ => {}
                    }
                    Ok(true)
                })
                .unwrap();
        }
        assert_eq!(
            calls,
            vec![
                Step::StartBaseline,
                Step::PollBaseline,
                Step::ArmInput,
                Step::PollInput,
                Step::PollInput,
                Step::StartAfterInput
            ]
        );
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_listener_ready_requires_exact_armed_current_identity() {
        let valid = serde_json::json!({"actionId":"action", "viewId":"view", "epoch":1, "inputSerial":2, "listenerArmed":true, "focused":true, "visible":true, "editable":true});
        assert!(super::measurement_editor_probe_ready(
            &valid, "action", "view", 1, 2
        ));
        for (key, value) in [
            ("listenerArmed", serde_json::json!(false)),
            ("actionId", serde_json::json!("old")),
            ("viewId", serde_json::json!("other")),
            ("epoch", serde_json::json!(2)),
            ("inputSerial", serde_json::json!(3)),
        ] {
            let mut invalid = valid.clone();
            invalid[key] = value;
            assert!(
                !super::measurement_editor_probe_ready(&invalid, "action", "view", 1, 2),
                "reject {key}"
            );
        }
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_pending_input_hidden_on_any_failure_or_close() {
        assert!(super::measurement_input_exposable(
            false, false, false, true
        ));
        for (failed, closing, error) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            assert!(!super::measurement_input_exposable(
                failed, closing, error, true
            ));
        }
        assert!(!super::measurement_input_exposable(
            false, false, false, false
        ));
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_failed_close_waits_before_single_native_admission() {
        use super::{
            measurement_failed_close_attempt as attempt, MeasurementCloseAttempt as Attempt,
        };
        use crate::editor_runtime::MeasurementFailureCloseStatus as Status;
        use std::cell::Cell;
        let calls = Cell::new(0);
        let submit = || {
            calls.set(calls.get() + 1);
            true
        };
        assert_eq!(attempt(Status::Pending, submit), Attempt::Pending);
        assert_eq!(
            calls.get(),
            0,
            "waiting for source is not a rejected native close"
        );
        assert_eq!(attempt(Status::Unknown, submit), Attempt::Unknown);
        assert_eq!(calls.get(), 0, "unknown outcome retains ownership");
        assert_eq!(attempt(Status::Ready, submit), Attempt::Submitted(true));
        assert_eq!(
            calls.get(),
            1,
            "one admitted native close after drains settle"
        );
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_failed_close_distinguishes_native_refusal() {
        use super::{
            measurement_failed_close_attempt as attempt, MeasurementCloseAttempt as Attempt,
        };
        use crate::editor_runtime::MeasurementFailureCloseStatus as Status;
        assert_eq!(attempt(Status::Ready, || false), Attempt::Submitted(false));
    }
    fn measurement_action(
        index: usize,
    ) -> crate::continuation_measurement_contract::MeasurementAction {
        use crate::continuation_measurement_contract::{
            TrustedMeasurementBinding, ValidatedMeasurementPlan,
        };
        use sha2::{Digest, Sha256};
        let fixtures: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/continuation_measurement_contract2.json"
        ))
        .unwrap();
        let plan = fixtures["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == "full120s-mixed-edit-personal120")
            .unwrap()["canonicalPlan"]
            .as_str()
            .unwrap();
        let binding = TrustedMeasurementBinding {
            session_id: "20261109-0000-4000-8000-000000000001".into(),
            target: "native".into(),
            source_sha256: "a".repeat(64),
            artifact_sha256: "b".repeat(64),
            corpus_sha256: "c".repeat(64),
            preparation_sha256: "d".repeat(64),
            plan_sha256: format!("{:x}", Sha256::digest(plan.as_bytes())),
        };
        ValidatedMeasurementPlan::parse(plan.as_bytes(), &binding)
            .unwrap()
            .actions()[index]
            .clone()
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_action_cannot_replace_unsettled_action_or_replay() {
        let open = measurement_action(0);
        let title = measurement_action(1);
        let mut owner = super::MeasurementEditorActionState::default();
        owner.begin(&open).expect("current EditorOpen begins once");
        assert!(
            owner.begin(&title).is_err(),
            "unsettled source action cannot be replaced"
        );
    }
    #[::core::prelude::v1::test]
    fn mixed_destination_action_completes_only_same_current_identity() {
        let open = measurement_action(0);
        let title = measurement_action(1);
        let mut owner = super::MeasurementEditorActionState::default();
        owner.begin(&open).expect("current EditorOpen begins once");
        assert!(
            owner.completed(&title).is_err(),
            "foreign completion cannot advance owner"
        );
    }
    #[::core::prelude::v1::test]
    fn measurement_placement_gate_reuses_confirmed_bounds_and_fences_failed_change() {
        use std::cell::Cell;
        let calls = Cell::new(0);
        let hides = Cell::new(0);
        let mut shown = false;
        let mut cached = None;
        let a = [1., 2., 300., 200.];
        let b = [1., 2., 320., 200.];
        let hide = || {
            hides.set(hides.get() + 1);
            true
        };
        assert_eq!(
            super::update_editor_placement(
                &mut shown,
                &mut cached,
                a,
                || {
                    calls.set(calls.get() + 1);
                    true
                },
                hide
            ),
            Ok(true)
        );
        assert_eq!(
            super::update_editor_placement(
                &mut shown,
                &mut cached,
                a,
                || {
                    calls.set(calls.get() + 1);
                    true
                },
                hide
            ),
            Ok(false)
        );
        assert_eq!(calls.get(), 1);
        assert_eq!(
            super::update_editor_placement(
                &mut shown,
                &mut cached,
                b,
                || {
                    calls.set(calls.get() + 1);
                    false
                },
                hide
            ),
            Err(())
        );
        assert_eq!(calls.get(), 2);
        assert_eq!(hides.get(), 1);
        assert!(!shown);
        assert_eq!(cached, None);
    }
    #[::core::prelude::v1::test]
    fn measurement_placement_gate_invalidates_even_when_hide_fails() {
        let mut shown = true;
        let mut cached = Some([1., 2., 300., 200.]);
        assert_eq!(
            super::update_editor_placement(
                &mut shown,
                &mut cached,
                [2., 2., 300., 200.],
                || false,
                || false
            ),
            Err(())
        );
        assert!(!shown);
        assert_eq!(cached, None);
    }
    use super::*;

    #[::core::prelude::v1::test]
    fn review_dirty_auxiliary_receipts_are_unpersisted_without_editor_or_after_editor_close() {
        let clean = WorkAuxCloseState {
            pending: 0,
            unknown: false,
            dirty: false,
        };
        let dirty = WorkAuxCloseState {
            dirty: true,
            ..clean
        };
        for editor in [None, Some(EditorCloseState::Confirmed)] {
            for (jobs, assets) in [(dirty, None), (clean, Some(dirty))] {
                let receipt =
                    destination_receipt("retained-owner", editor.clone(), false, jobs, assets)
                        .unwrap();
                assert!(receipt.confirmed);
                assert!(receipt.dirty);
                assert!(
                    !receipt.persisted,
                    "dirty auxiliary data is not persisted: {editor:?}"
                );
                assert!(!receipt.unknown && !receipt.busy);
            }
        }
    }
    #[::core::prelude::v1::test]
    fn native_export_auxiliary_pending_unknown_and_dirty_are_not_lost_at_destination_close() {
        let jobs = WorkAuxCloseState {
            pending: 1,
            unknown: false,
            dirty: false,
        };
        let export = WorkAuxCloseState {
            pending: 1,
            unknown: true,
            dirty: false,
        };
        let merged = merged_auxiliary_state(jobs, Some(export));
        assert_eq!(
            merged,
            WorkAuxCloseState {
                pending: 2,
                unknown: true,
                dirty: false
            }
        );
        let receipt = destination_receipt("owner", None, false, merged, None).unwrap();
        assert!(receipt.unknown && !receipt.confirmed);
        let dirty = merged_auxiliary_state(
            WorkAuxCloseState {
                pending: 0,
                unknown: false,
                dirty: true,
            },
            None,
        );
        assert!(dirty.dirty);
    }
}
