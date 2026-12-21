use super::*;
use gpui_kit::component::button::Button;
use crate::{ordinary_code_actor::{CheckpointRestore,CheckpointTicket},platform_runtime::{FileGrantCapability,NativeModalUi,Pending,PlatformRuntime,RuntimeReply}};
use musebench_platform::{services::{FilePurpose,PlatformError,PlatformOutcome,PlatformRequest},windows_services::ProjectDirectory};
use raw_window_handle::{HasWindowHandle,RawWindowHandle};
use std::sync::atomic::{AtomicU64,Ordering};
static NEXT_RESTORE:AtomicU64=AtomicU64::new(1);
const RESTORE_EPOCH:u64=1;
enum RestoreJob {Modal(NativeModalUi),Consume(FileGrantCapability,Pending<Result<ProjectDirectory,PlatformError>>),Restore{ticket:CheckpointTicket,owner:Target,selection:String}}
#[derive(Default)] struct RestorePicker {runtime:Option<PlatformRuntime>,job:Option<RestoreJob>,params:Option<serde_json::Value>,files:std::collections::BTreeMap<String,(Option<String>,Option<String>)>,unknown:bool}
impl RestorePicker {fn finish(&mut self){if let Some(runtime)=self.runtime.as_mut(){runtime.revoke();}}}


#[derive(Default)]
pub(super) struct ValidationUi {
    owner: Option<(Target, String, u64)>,
    restore: RestorePicker,
    scripts: Vec<(String, String)>,
    selected: Vec<String>,
    reviewed: bool,
    confirm: bool,
    run_confirm: Option<String>,
    pub(super) action_confirm: Option<(String,String)>,
    setup_confirm: Option<String>,
    checks: Vec<OrdinaryCodeCheck>,
    running_check: Option<String>,
    output: Option<OrdinaryCodeOutputSelection>,
    checkpoints: Vec<OrdinaryCodeCheckpointSummary>,
    comparison: Option<OrdinaryCodeCheckpoint>,
    checkpoint_id: Option<String>,
    page: Option<OrdinaryCodeFilePage>,
    file: usize,
    part: usize,
    pending: Option<(Action, OrdinaryTicket)>,
    reload: bool,
    unknown: bool,
    status: String,
}
enum Action {
    Refresh,
    Save,
    Run,
    Cancel,
    OutputIndex(String),
    Output,
    Checkpoints,
    Inspect(String),
    Page(String),
}
impl ValidationUi {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some() || self.reload || self.restore.runtime.is_some()
    }
}
impl OrdinaryCodeView {
    fn validation_current(&self) -> bool {
        !self.stale
            && !self.closing
            && !self.actor_stopped
            && self
                .validation
                .owner
                .as_ref()
                .is_some_and(|(owner, selection, epoch)| {
                    *epoch == self.event_epoch
                        && self.checkpoint_owner_is_selected(owner, selection)
                })
    }
    fn checkpoint_owner_is_selected(&self, owner: &Target, selection: &str) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.selection == selection
                && snapshot.active.as_ref().is_some_and(|active| {
                    active.project_id == owner.project_id && active.task_id == owner.task_id
                })
        })
    }
    fn validation_send(&mut self, action: Action, operation: OrdinaryCodeOperation) {
        if self.validation.busy() || self.validation.unknown || self.pending.is_some() {
            return;
        }
        match self.actor.submit(operation) {
            Ok(ticket) => self.validation.pending = Some((action, ticket)),
            Err(_) => self.validation.status = "Local validation request was not admitted.".into(),
        }
    }
    fn validation_owner(&mut self) -> Option<Target> {
        let owner = self.active()?;
        let snapshot = self.snapshot.as_ref()?;
        let next = (owner.clone(), snapshot.selection.clone(), self.event_epoch);
        if !self
            .validation
            .owner
            .as_ref()
            .is_some_and(|(previous, selection, epoch)| {
                previous.project_id == next.0.project_id
                    && previous.task_id == next.0.task_id
                    && *selection == next.1
                    && *epoch == next.2
            })
        {
            self.validation.reviewed = false;
            self.validation.confirm = false;
            self.validation.run_confirm = None;
            self.validation.action_confirm=None;self.validation.setup_confirm=None;
            self.validation.scripts.clear();
            self.validation.selected.clear();
            self.validation.checkpoints.clear();
            self.validation.checks.clear();
            self.validation.running_check = None;
            self.validation.output = None;
            self.validation.comparison = None;
            self.validation.checkpoint_id = None;
            self.validation.page = None;

            self.validation.restore.files.clear();
        }
        self.validation.owner = Some(next);
        Some(owner)
    }
    fn load_validation_profile(&mut self) {
        if self.stale || self.closing || self.actor_stopped || self.dirty() {
            return;
        }
        let Some(owner) = self.validation_owner() else {
            return;
        };
        let selection = self.snapshot.as_ref().unwrap().selection.clone();
        self.validation.reviewed = false;
        self.validation.confirm = false;
        self.validation.run_confirm = None;
            self.validation.action_confirm=None;self.validation.setup_confirm=None;
        self.validation_send(
            Action::Refresh,
            OrdinaryCodeOperation::CodeRefresh(OrdinaryCodeRefreshParams {
                target: OrdinaryCodeRefreshParamsTarget {
                    project_id: owner.project_id,
                    task_id: owner.task_id,
                },
                expected: OrdinaryCodeRefreshParamsExpected { selection },
            }),
        );
    }
    fn review_validation_snapshot(&mut self) {
        self.validation.reviewed = false;
        self.validation.confirm = false;
        self.validation.run_confirm = None;
            self.validation.action_confirm=None;self.validation.setup_confirm=None;
        let Some(owner) = self.validation_owner() else {
            return;
        };
        let Some(project) = self.projects.iter().find(|p| p.id == owner.project_id) else {
            return;
        };
        let OrdinaryCodeData::Inline(scripts) = &project.scripts else {
            self.validation.status = "Configured scripts exceed the inline review limit.".into();
            return;
        };
        let values = scripts
            .iter()
            .map(|row| match &row.command {
                OrdinaryCodeData::Inline(command) if command.encode_utf16().count() <= 8192 => {
                    Some((row.name.clone(), command.clone()))
                }
                _ => None,
            })
            .collect::<Option<Vec<_>>>();
        let selected = match &project.validation_scripts {
            None => Some(vec![]),
            Some(OrdinaryCodeData::Inline(values)) => Some(values.clone()),
            _ => None,
        };
        if let (Some(values), Some(selected)) = (values, selected) {
            if values.len() <= 100 {
                self.validation.scripts = values;
                self.validation.selected = selected;
                self.validation.reviewed = true;
                self.validation.confirm = false;
                self.validation.run_confirm = None;
            self.validation.action_confirm=None;self.validation.setup_confirm=None;
                self.validation.status="Review the exact configured commands and choose 1–8 validation scripts. Saving config does not run them.".into();
                return;
            }
        }
        self.validation.status =
            "The complete validation configuration is too large for this editor.".into();
    }
    fn save_validation_profile(&mut self) {
        if !self.validation_current()
            || !self.validation.reviewed
            || !self.validation.confirm
            || self.validation.selected.is_empty()
            || self.validation.selected.len() > 8
        {
            return;
        }
        let Some((owner, selection, _)) = &self.validation.owner else {
            return;
        };
        let p = OrdinaryCodeValidationSaveParams {
            target: OrdinaryCodeValidationSaveParamsTarget {
                project_id: owner.project_id.clone(),
                task_id: owner.task_id.clone(),
            },
            expected: OrdinaryCodeValidationSaveParamsExpected {
                selection: selection.clone(),
            },
            project_id: owner.project_id.clone(),
            scripts: self.validation.selected.clone(),
        };
        self.validation_send(Action::Save, OrdinaryCodeOperation::CodeValidationSave(p));
    }
    pub(super) fn request_named_action(&mut self, id: String, revision: String) {
        if self.stale
            || self.closing
            || self.actor_stopped
            || self.validation.busy()
            || self.validation.unknown
            || self.dirty()
        {
            return;
        }
        let Some((owner, selection, view)) = &self.actions_review else {
            return;
        };
        if view.revision != revision
            || !self.snapshot.as_ref().is_some_and(|s| {
                s.selection == *selection
                    && s.active.as_ref().is_some_and(|a| {
                        a.project_id == owner.project_id && a.task_id == owner.task_id
                    })
            })
        {
            return;
        }
        let OrdinaryCodeData::Inline(rows) = &view.actions else {
            return;
        };
        let Some(row) = rows.iter().find(|a| a.id == id && a.supported) else {
            return;
        };
        let Some(OrdinaryCodeData::Inline(command)) = &row.command else {
            return;
        };
        let key = (id.clone(), revision.clone());
        if self.validation.action_confirm.as_ref() != Some(&key) {
            self.validation.action_confirm = Some(key);
            self.status=format!("Confirm direct Node action {} in {}: {} (timeout {} seconds). This executes saved project code with local user privileges. Shell commands are rejected; npm lifecycle/PATH/environment are not emulated.",row.name,row.cwd,command,row.timeout_seconds);
            return;
        }
        let Some(task_id) = owner.task_id.clone() else {
            return;
        };
        let params = serde_json::json!({"target":{"projectId":owner.project_id,"taskId":task_id},"expected":{"selection":selection},"projectId":owner.project_id,"taskId":task_id,"revision":revision,"actionId":id});
        if let Ok(params) = serde_json::from_value(params) {
            self.validation.action_confirm = None;
            self.validation_send(Action::Run, OrdinaryCodeOperation::CodeActionsRun(params));
        }
    }
    fn request_worktree_setup(&mut self, script: String) {
        if !self.validation_current()
            || !self.validation.reviewed
            || self.active().and_then(|a| a.task_id).is_none()
        {
            return;
        }
        let Some((reviewed, selection, _)) = &self.worktrees else {
            self.validation.status =
                "Review managed worktrees for the currently selected project before setup.".into();
            return;
        };
        let Some((owner, current, _)) = &self.validation.owner else {
            return;
        };
        if reviewed.project_id != owner.project_id
            || reviewed.task_id != owner.task_id
            || selection != current
        {
            return;
        }
        if self.validation.setup_confirm.as_ref() != Some(&script) {
            self.validation.setup_confirm = Some(script);
            self.validation.status="Confirm this direct Node setup in the selected existing managed worktree. Review the displayed package command. Project code executes with local user privileges; no shell or npm semantics are emulated.".into();
            return;
        }
        let params = serde_json::json!({"target":{"projectId":owner.project_id,"taskId":owner.task_id},"expected":{"selection":current},"projectId":owner.project_id,"script":script});
        if let Ok(params) = serde_json::from_value(params) {
            self.validation.setup_confirm = None;
            self.validation_send(
                Action::Run,
                OrdinaryCodeOperation::CodeWorktreeSetup(params),
            );
        }
    }
    fn request_project_check(&mut self, script: Option<String>) {
        if !self.validation_current()
            || !self.validation.reviewed
            || self.active().and_then(|a| a.task_id).is_none()
        {
            return;
        }
        let key = script.clone().unwrap_or_default();
        if self.validation.run_confirm.as_ref() != Some(&key) {
            self.validation.run_confirm = Some(key);
            self.validation.status="Confirm execution of the displayed project code with your local user privileges. Only node file.js or node --test explicit/file.test.mjs is supported. Shell commands are rejected. npm lifecycle hooks, PATH and npm environment are not emulated; pre/post scripts are skipped. No automatic preview or scheduling.".into();
            return;
        }
        let (owner, selection, _) = self.validation.owner.as_ref().unwrap();
        let mut params = serde_json::json!({"target":{"projectId":owner.project_id,"taskId":owner.task_id},"expected":{"selection":selection}});
        let operation = if let Some(script) = script {
            params["script"] = serde_json::json!(script);
            serde_json::from_value(params).map(OrdinaryCodeOperation::CodeCheckRun)
        } else {
            serde_json::from_value(params).map(OrdinaryCodeOperation::CodeValidationRun)
        };
        if let Ok(operation) = operation {
            self.validation.run_confirm = None;
            self.validation.action_confirm=None;self.validation.setup_confirm=None;
            self.validation_send(Action::Run, operation);
        }
    }
    fn read_project_check_output(&mut self, id: String, offset: u64) {
        let Some(task_id) = self.active().and_then(|a| a.task_id) else {
            return;
        };
        let operation = OrdinaryCodeOperation::CodeOutputRead(OrdinaryCodeOutputReadParams {
            task_id,
            id: Some(id),
            offset: Some(offset),
            query: None,
        });
        self.validation_send(Action::Output, operation);
    }
    fn open_project_check_output(&mut self, id: String) {
        let Some(task_id) = self.active().and_then(|target| target.task_id) else {
            return;
        };
        let operation = OrdinaryCodeOperation::CodeOutputRead(OrdinaryCodeOutputReadParams {
            task_id,
            id: None,
            offset: None,
            query: None,
        });
        self.validation.output = None;
        self.validation_send(Action::OutputIndex(id), operation);
    }
    fn cancel_project_check(&mut self) {
        if self.validation.running_check.is_none() || self.closing || self.actor_stopped {
            return;
        }
        let (Some(owner), Some(snapshot)) = (self.active(), self.snapshot.as_ref()) else {
            return;
        };
        let params = serde_json::json!({"target":{"projectId":owner.project_id,"taskId":owner.task_id},"expected":{"selection":snapshot.selection}});
        if let Ok(params) = serde_json::from_value(params) {
            self.validation_send(
                Action::Cancel,
                OrdinaryCodeOperation::CodeCheckCancel(params),
            );
        }
    }
    fn load_saved_checkpoints(&mut self) {
        if self.stale || self.closing || self.actor_stopped {
            return;
        }
        let Some(owner) = self.validation_owner() else {
            return;
        };
        if owner.task_id.is_none() {
            return;
        }
        self.validation.checkpoints.clear();
        self.validation.comparison = None;
        self.validation.reviewed = false;
        self.validation_send(
            Action::Checkpoints,
            OrdinaryCodeOperation::CodeTaskRead(OrdinaryCodeTaskReadParams {
                target: OrdinaryCodeTaskReadParamsTarget {
                    project_id: owner.project_id,
                    task_id: owner.task_id,
                },
                section: OrdinaryCodeTaskReadParamsSection::V4,
                cursor: None,
            }),
        );
    }
    fn inspect_saved_checkpoint(&mut self, id: String) {
        if !self.validation_current() || !self.validation.checkpoints.iter().any(|c| c.id == id) {
            return;
        }
        let Some(task_id) = self.active().and_then(|a| a.task_id) else {
            return;
        };
        self.validation.comparison = None;
        self.validation.checkpoint_id = None;
        self.validation.page = None;

        self.validation.restore.files.clear();
        self.validation.file = 0;
        self.validation.part = 0;
        self.validation_send(
            Action::Inspect(id.clone()),
            OrdinaryCodeOperation::CodeReviewCheckpoint(OrdinaryCodeReviewCheckpointParams {
                task_id,
                id,
            }),
        );
    }
    fn confirm_checkpoint_restore(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if !self.validation_current()||self.validation.restore.files.is_empty()||self.validation.restore.unknown||self.validation.busy()||self.dirty()||self.instructions_dirty()||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain||self.pending.is_some(){return;}
        let (Some((owner,selection,_)),Some(id),Some(comparison))=(&self.validation.owner,&self.validation.checkpoint_id,&self.validation.comparison) else{return;};
        let paths:Vec<_>=self.validation.restore.files.keys().collect();
        if paths.is_empty() || paths.len()>100 || !self.available(OrdinaryCodeMethod::CodeCheckpointRestore){return;}
        let params=serde_json::json!({"target":{"projectId":owner.project_id,"taskId":owner.task_id},"expected":{"selection":selection},"taskId":owner.task_id,"id":id,"revision":comparison.revision,"paths":paths});
        let hwnd=match window.window_handle().map(|h|h.as_raw()){Ok(RawWindowHandle::Win32(h))=>h.hwnd.get() as usize,_=>{self.validation.status="The native folder chooser is unavailable.".into();return;}};
        let generation=NEXT_RESTORE.fetch_add(1,Ordering::Relaxed);let Ok(mut runtime)=PlatformRuntime::new(hwnd,generation,format!("checkpoint-restore-{generation}"))else{self.validation.status="The native folder chooser is unavailable.".into();return;};
        let request=PlatformRequest::PickOpen{purpose:FilePurpose::ProjectOpen,filters:vec![]};
        match NativeModalUi::begin(&mut runtime,request,RESTORE_EPOCH,window,cx,None){Ok(modal)=>{self.validation.restore.params=Some(params);self.validation.restore.job=Some(RestoreJob::Modal(modal));self.validation.restore.runtime=Some(runtime);self.validation.status="Choose the exact selected project folder to confirm this restore.".into();},Err(_)=>{runtime.revoke();self.validation.restore.runtime=Some(runtime);self.validation.status="The native folder chooser is unavailable.".into();}}
    }
    pub(super) fn poll_checkpoint_restore(&mut self,window:&mut Window,cx:&mut Context<Self>)->bool{
        let Some(job)=self.validation.restore.job.take() else{if let Some(runtime)=self.validation.restore.runtime.as_mut(){if runtime.poll_closed().unwrap_or(false){self.validation.restore.runtime=None;return true;}}return false;};
        // Persisting the Before restore checkpoint invalidates the reviewed snapshot.
        // After admission the actor rechecks revisions and held preimages, and the
        // window continues to fence the original selection and native lifetime.
        let owner_current = match &job {
            RestoreJob::Restore { owner, selection, .. } => {
                !self.closing && !self.actor_stopped && self.checkpoint_owner_is_selected(owner, selection)
            }
            _ => self.validation_current(),
        };
        let current=owner_current&&!self.dirty()&&!self.instructions_dirty()&&!self.instructions_uncertain&&!self.memories.dirty()&&!self.memories.uncertain;
        let runtime=self.validation.restore.runtime.as_mut().expect("restore chooser owner");if !current{let _=runtime.set_document_epoch(RESTORE_EPOCH+1);}
        match job{
            RestoreJob::Modal(modal)=>match modal.request.reply.poll(){Ok(None)=>{self.validation.restore.job=Some(RestoreJob::Modal(modal));return false;},response=>{let restored=modal.finish(runtime,if current{RESTORE_EPOCH}else{RESTORE_EPOCH+1},window,cx).is_ok_and(|v|v.current);let cancelled=current&&restored&&matches!(&response,Ok(Some(PlatformOutcome::Cancelled)));if current&&restored{if let Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant))))=response{if grant.purpose()==FilePurpose::ProjectOpen&&grant.is_current(){if let Ok(pending)=runtime.consume_code_project_directory(grant.clone()){self.validation.restore.job=Some(RestoreJob::Consume(grant,pending));return true;}}}}self.validation.status=if cancelled{"Restore cancelled; no file was changed."}else{"The folder selection could not be verified; no restore was started."}.into();self.validation.restore.finish();}},
            RestoreJob::Consume(grant,pending)=>match pending.poll(){Ok(None)=>{self.validation.restore.job=Some(RestoreJob::Consume(grant,pending));return false;},Ok(Some(Ok(directory))) if current&&grant.is_current()=>{let input=CheckpointRestore{directory,grant,params:self.validation.restore.params.take().unwrap(),files:self.validation.restore.files.clone()};match self.actor.checkpoint_restore(input){Ok(ticket)=>{let (owner,selection,_)=self.validation.owner.as_ref().expect("validated checkpoint owner");self.validation.restore.job=Some(RestoreJob::Restore{ticket,owner:owner.clone(),selection:selection.clone()});self.validation.status="Restoring the reviewed files…".into();},Err(_)=>{self.validation.status="Restore was not admitted.".into();self.validation.restore.finish();}}},_=>{self.validation.status="The selected folder grant changed; no restore was started.".into();self.validation.restore.finish();}},
            RestoreJob::Restore{ticket,owner,selection}=>match ticket.poll(){None=>{self.validation.restore.job=Some(RestoreJob::Restore{ticket,owner,selection});return false;},Some(Ok(_))=>{self.validation.status="Selected files restored. The original Before restore checkpoint is retained.".into();self.validation.comparison=None;self.validation.page=None;self.validation.restore.files.clear();self.validation.restore.finish();self.refresh();},Some(Err(musebench_bridge::HostError::Rejected))=>{self.validation.restore.finish();self.validation.status="Restore was not started. Reload the checkpoint comparison before trying again.".into();},Some(Err(_))=>{self.validation.restore.unknown=true;self.validation.restore.finish();self.validation.status="Restore outcome is unknown. The pending file may be partial; close and reopen to review the Before restore checkpoint.".into();}}
        }true
    }
    fn checkpoint_page(&mut self, cursor: Option<String>) {
        if !self.validation_current() {
            return;
        }
        let Some(task_id) = self.active().and_then(|a| a.task_id) else {
            return;
        };
        let (Some(id), Some(comparison)) =
            (&self.validation.checkpoint_id, &self.validation.comparison)
        else {
            return;
        };
        let OrdinaryCodeData::Inline(files) = &comparison.files else {
            return;
        };
        let Some(file) = files.get(self.validation.file) else {
            return;
        };
        if file.restorable != Some(true)
            || (file.before_hash.is_none() && file.after_hash.is_none())
            || file.binary == Some(true)
        {
            return;
        }
        let path = file.path.clone();
        let params = serde_json::json!({"taskId":task_id,"scope":"checkpoint","checkpointId":id,"path":path,"revision":comparison.revision,"limit":100,"cursor":cursor});
        let mut params = params;
        if params["cursor"].is_null() {
            params.as_object_mut().unwrap().remove("cursor");
        }
        let Ok(params) = serde_json::from_value(params) else {
            self.validation.status = "Checkpoint file paging is unavailable.".into();
            return;
        };
        self.validation_send(
            Action::Page(path),
            OrdinaryCodeOperation::CodeReviewFilePage(params),
        );
    }
    pub(super) fn poll_validation(&mut self) -> bool {
        if self.validation.reload && self.pending.is_none() {
            self.validation.reload = false;
            if !self.stale {
                self.review_validation_snapshot();
            }
            return true;
        }
        let Some((action, ticket)) = self.validation.pending.take() else {
            return false;
        };
        let Some(result) = ticket.poll() else {
            self.validation.pending = Some((action, ticket));
            return false;
        };
        let mutation = matches!(
            action,
            Action::Refresh | Action::Save | Action::Run | Action::Cancel
        );
        let value = result
            .ok()
            .filter(|r| r.error.is_none())
            .and_then(|r| r.result);
        if mutation {
            let outcome = match &value {
                Some(OrdinaryCodeResult::CodeRefresh(r)) => Some(&r.outcome),
                Some(OrdinaryCodeResult::CodeValidationSave(r)) => Some(&r.outcome),
                Some(OrdinaryCodeResult::CodeCheckRun(r)) => Some(&r.outcome),
                Some(OrdinaryCodeResult::CodeActionsRun(r)) => Some(&r.outcome),
                Some(OrdinaryCodeResult::CodeWorktreeSetup(r)) => Some(&r.outcome),
                Some(OrdinaryCodeResult::CodeValidationRun(r)) => Some(&r.outcome),
                Some(OrdinaryCodeResult::CodeCheckCancel(r)) => Some(&r.outcome),
                _ => None,
            };
            self.validation.reviewed = false;
            self.validation.confirm = false;
            self.validation.run_confirm = None;
            self.validation.action_confirm=None;self.validation.setup_confirm=None;
            match outcome {
                Some(OrdinaryCodeOutcome::Applied) => {
                    self.validation.status = if matches!(action, Action::Run) {
                        "Project execution started. Read current checks to inspect original status and captured output.".into()
                    } else if matches!(action, Action::Cancel) {
                        "Check cancellation and owned-process cleanup confirmed by the original controller.".into()
                    } else if matches!(action, Action::Save) {
                        "Validation configuration saved by the original controller. No check was executed.".into()
                    } else {
                        "Source scripts refreshed.".into()
                    };
                    self.refresh();
                    self.validation.reload = matches!(action, Action::Refresh);
                }
                Some(OrdinaryCodeOutcome::Rejected) => {
                    self.validation.status =
                        "Project request was rejected; reload the current scripts and check before retrying.".into();
                    self.refresh();
                }
                _ => {
                    self.validation.unknown = true;
                    self.validation.status =
                        "Project request outcome is unknown. Reopen the source before retrying."
                            .into();
                }
            }
            return true;
        }
        if !self.validation_current() {
            self.validation.status = "Selected source changed; reload saved checkpoints.".into();
            return true;
        }
        match (action, value) {
            (
                Action::OutputIndex(id),
                Some(OrdinaryCodeResult::CodeOutputRead(OrdinaryCodeData::Inline(output))),
            ) => {
                if matches!(&output.items, OrdinaryCodeData::Inline(rows) if rows.iter().any(|row| row.id == id)) {
                    self.read_project_check_output(id, 0);
                } else {
                    self.validation.status = "This check has no retained output in the selected chat.".into();
                }
            }
            (
                Action::Output,
                Some(OrdinaryCodeResult::CodeOutputRead(OrdinaryCodeData::Inline(output))),
            ) => {
                self.validation.output = output.selected;
                self.validation.status="Original captured output. Truncation and retained length are shown; this is not a new check result.".into();
            }
            (
                Action::Checkpoints,
                Some(OrdinaryCodeResult::CodeTaskRead(OrdinaryCodeData::Inline(page))),
            ) => {
                if let [OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Review(review))] =
                    page.items.as_slice()
                {
                    if let OrdinaryCodeData::Inline(rows) = &review.checkpoints {
                        if rows.len() > 100 {
                            self.validation.status =
                                "Saved checkpoint list exceeds this bounded view.".into();
                            return true;
                        }
                        self.validation.checkpoints = rows.clone();
                        self.validation.running_check = review
                            .check
                            .as_ref()
                            .filter(|c| c.status == "running")
                            .map(|c| c.id.clone());
                        self.validation.checks = match &review.checks {
                            OrdinaryCodeData::Inline(checks) => checks.clone(),
                            _ => vec![],
                        };
                        if let Some(check) = &review.check {
                            if !self.validation.checks.iter().any(|c| c.id == check.id) {
                                self.validation.checks.push(check.clone());
                            }
                        }
                        self.validation.status = if rows.is_empty() {
                            "No saved checkpoints exist for this chat. No new checkpoint has been created.".into()
                        } else {
                            "Choose an original saved checkpoint to compare with current files. Restore and new acceptance remain unavailable.".into()
                        };
                        return true;
                    }
                }
                self.validation.status =
                    "Saved checkpoint metadata is incomplete or too large.".into();
            }
            (
                Action::Inspect(id),
                Some(OrdinaryCodeResult::CodeReviewCheckpoint(OrdinaryCodeData::Inline(value))),
            ) => {
                self.validation.status=format!("Checkpoint {id} compared with source revision {}. This is historical inspection, not acceptance.",value.revision);
                self.validation.checkpoint_id = Some(id);
                self.validation.comparison = Some(value);
            }
            (
                Action::Page(path),
                Some(OrdinaryCodeResult::CodeReviewFilePage(OrdinaryCodeData::Inline(page))),
            ) if page.path == path && page.status == "complete" => {
                self.validation.page = Some(page);
                self.validation.status =
                    "Read all comparison pages before reviewing the restore plan.".into();
            }
            _ => {
                self.validation.page = None;

                self.validation.status =
                    "The original checkpoint comparison is unavailable or incomplete.".into()
            }
        }
        true
    }
    pub(super) fn validation_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let blocked = busy
            || self.validation.busy()
            || self.validation.unknown
            || self.validation.restore.unknown
            || self.stale
            || self.closing
            || self.actor_stopped;
        panel=panel.child(div().child("Direct Node project checks and saved receipts. Run only code you trust: it executes with local user privileges. npm lifecycle/PATH/environment are not emulated. Supported commands: node relative/file.js or node --test explicit relative JavaScript files. Shell commands, automatic previews and scheduling are unavailable."))
            .child(Button::new("ordinary.validation.load").label("Reload and review project validation").disabled(blocked||self.active().is_none()||self.dirty()||!self.available(OrdinaryCodeMethod::CodeRefresh)).on_click(cx.listener(|this,_,_,cx|{this.load_validation_profile();cx.notify();})))
            .child(Button::new("ordinary.checkpoint.load").label("Read current checks, output and saved checkpoints").on_activate(blocked||self.active().and_then(|a|a.task_id).is_none()||!self.available(OrdinaryCodeMethod::CodeReviewCheckpoint), cx.listener(|this,_,_,cx|{this.load_saved_checkpoints();cx.notify();})))
            .child(div().id("ordinary.validation.status").role(Role::Label).aria_value(self.validation.status.clone()).child(self.validation.status.clone()));
        panel = panel.child(
            Button::new("ordinary.validation.review.loaded")
                .label("Review loaded project scripts")
                .disabled(blocked || self.active().is_none())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.review_validation_snapshot();
                    cx.notify();
                })),
        );
        for (index, check) in self.validation.checks.iter().enumerate() {
            let id = check.id.clone();
            panel = panel.child(
                Button::new(SharedString::from(format!("ordinary.check.output.{index}")))
                    .label("Read original captured output")
                    .disabled(blocked || !self.available(OrdinaryCodeMethod::CodeOutputRead))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_project_check_output(id.clone());
                        cx.notify();
                    })),
            );
            panel = panel.child(div().id(SharedString::from(format!("project-check-status-{}", check.id))).role(Role::Status).child(format!(
                "Check {} · {} · revision {} · exit {:?}",
                check.script.as_deref().unwrap_or(""),
                check.status,
                check.revision,
                check.exit_code
            )));
            if let Some(OrdinaryCodeData::Inline(log)) = &check.log {
                panel = panel.child(div().child(log.clone()));
            }
        }
        if let Some(output) = &self.validation.output {
            panel=panel.child(div().child(format!("Captured output {} · status {} · retained {} of {} characters · capture truncated {} · source truncated {}",output.label,output.status,output.length,output.received,output.capture_truncated,output.source_truncated)));
            if let OrdinaryCodeData::Inline(text) = &output.text {
                panel = panel.child(div().child(text.clone()));
                let next = output.offset + text.encode_utf16().count() as u64;
                if next < output.length {
                    let id = output.id.clone();
                    panel = panel.child(
                        Button::new("ordinary.check.output.next")
                            .label("Next captured output page")
                            .disabled(blocked)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.read_project_check_output(id.clone(), next);
                                cx.notify();
                            })),
                    );
                }
            }
        }
        if self.validation.running_check.is_some() {
            panel = panel.child(
                Button::new("ordinary.check.cancel")
                    .label("Cancel reviewed running check")
                    .disabled(
                        self.validation.busy()
                            || self.closing
                            || self.actor_stopped
                            || !self.available(OrdinaryCodeMethod::CodeCheckCancel),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cancel_project_check();
                        cx.notify();
                    })),
            );
        }
        if !self.validation_current() {
            return panel;
        }
        if self.validation.reviewed {
            panel = panel.child(
                Button::new("ordinary.validation.clear.selection")
                    .label("Clear validation selection")
                    .disabled(blocked || self.validation.selected.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.validation_current() {
                            this.validation.selected.clear();
                            this.validation.confirm = false;
                        }
                        cx.notify();
                    })),
            );

            panel = panel.child(div().child(format!(
                "Selected validation order: {}",
                self.validation.selected.join(" → ")
            )));
            for (index, (name, command)) in self.validation.scripts.iter().enumerate() {
                let name = name.clone();
                let chosen = self.validation.selected.contains(&name);
                let setup_name = name.clone();
                panel = panel.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.worktree.setup.{index}"
                    )))
                    .label(
                        if self.validation.setup_confirm.as_ref() == Some(&setup_name) {
                            format!("Confirm selected worktree setup: {setup_name}")
                        } else {
                            format!("Review selected worktree setup: {setup_name}")
                        },
                    )
                    .disabled(
                        blocked
                            || self.active().and_then(|a| a.task_id).is_none()
                            || self.worktrees.is_none()
                            || !self.available(OrdinaryCodeMethod::CodeWorktreeSetup),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.request_worktree_setup(setup_name.clone());
                        cx.notify();
                    })),
                );
                let run_name = name.clone();
                panel = panel.child(
                    Button::new(SharedString::from(format!("ordinary.check.run.{index}")))
                        .label(if self.validation.run_confirm.as_ref() == Some(&run_name) {
                            format!("Confirm direct Node execution: {run_name}")
                        } else {
                            format!("Review direct Node execution: {run_name}")
                        })
                        .disabled(
                            blocked
                                || self.active().and_then(|a| a.task_id).is_none()
                                || !self.available(OrdinaryCodeMethod::CodeCheckRun),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.request_project_check(Some(run_name.clone()));
                            cx.notify();
                        })),
                );
                panel = panel
                    .child(div().child(format!("{name}: {command}")))
                    .child(
                        Button::new(SharedString::from(format!(
                            "ordinary.validation.script.{index}"
                        )))
                        .label(if chosen {
                            "Remove from validation"
                        } else {
                            "Add to validation"
                        })
                        .disabled(blocked || !chosen && self.validation.selected.len() >= 8)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.validation_current() {
                                return;
                            }
                            if let Some(index) =
                                this.validation.selected.iter().position(|s| s == &name)
                            {
                                this.validation.selected.remove(index);
                            } else if this.validation.selected.len() < 8 {
                                this.validation.selected.push(name.clone());
                            }
                            this.validation.confirm = false;
                            cx.notify();
                        })),
                    );
            }
            panel = panel.child(
                Button::new("ordinary.validation.run")
                    .label(if self.validation.run_confirm.as_deref() == Some("") {
                        "Confirm direct Node validation execution"
                    } else {
                        "Review saved validation execution"
                    })
                    .disabled(
                        blocked
                            || self.active().and_then(|a| a.task_id).is_none()
                            || !self.available(OrdinaryCodeMethod::CodeValidationRun),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.request_project_check(None);
                        cx.notify();
                    })),
            );
            panel=panel.child(Button::new("ordinary.validation.confirm").label(if self.validation.confirm{"Confirm save validation configuration"}else{"Review validation save"}).disabled(blocked||self.validation.selected.is_empty()||self.validation.selected.len()>8||!self.available(OrdinaryCodeMethod::CodeValidationSave)).on_click(cx.listener(|this,_,_,cx|{if this.validation.confirm{this.save_validation_profile();}else{this.validation.confirm=true;this.validation.status="Confirm saving the selected script names for this project. This does not run commands, inspect a preview, or accept a revision.".into();}cx.notify();})));
        }
        for (index, row) in self.validation.checkpoints.iter().enumerate() {
            let id = row.id.clone();
            panel = panel.child(
                Button::new(SharedString::from(format!(
                    "ordinary.checkpoint.inspect.{index}"
                )))
                .label(format!(
                    "Inspect saved checkpoint: {} · {}",
                    row.title, row.revision
                ))
                .on_activate(blocked, cx.listener(move |this, _, _, cx| {
                    this.inspect_saved_checkpoint(id.clone());
                    cx.notify();
                })),
            );
        }
        if let Some(comparison) = &self.validation.comparison {
            if let OrdinaryCodeData::Inline(operations) = &comparison.operations {
                for operation in operations {
                    if let Some(path) = &operation.pending {
                        panel=panel.child(div().id("ordinary.checkpoint.restore.pending").role(Role::Status).child(format!("Restore interrupted or in progress: {path} may be partial. {} of {} files completed. Review the Before restore checkpoint before further changes.",operation.completed,operation.total)));
                    }
                }
            }
            let OrdinaryCodeData::Inline(files) = &comparison.files else {
                return panel.child("Checkpoint file list exceeds the inline limit.");
            };
            let count = files.len();
            if count == 0 {
                return panel.child("No file differences in this saved checkpoint comparison.");
            }
            if let Some(file) = files.get(self.validation.file) {
                panel = panel.child(div().child(format!(
                    "File {} of {count}: {}",
                    self.validation.file + 1,
                    file.path
                )));
                let can_compare = file.restorable == Some(true)
                    && (file.before_hash.is_some() || file.after_hash.is_some())
                    && file.binary != Some(true);
                panel = panel.child(
                    Button::new("ordinary.checkpoint.file.full")
                        .label("Read complete file comparison")
                        .on_activate(
                            blocked
                                || !can_compare
                                || !self.available(OrdinaryCodeMethod::CodeReviewFilePage), cx.listener(|this, _, _, cx| {
                            this.validation.page = None;

                            this.checkpoint_page(None);
                            cx.notify();
                        })),
                );
                if let Some(page) = self
                    .validation
                    .page
                    .as_ref()
                    .filter(|p| p.path == file.path)
                {
                    if let OrdinaryCodeData::Inline(rows) = &page.rows {
                        for row in rows {
                            if let OrdinaryCodeData::Inline(text) = &row.text {
                                panel = panel.child(div().child(format!("{} {}", row.kind, text)));
                            }
                        }
                    }
                    if let Some(cursor) = page.next_cursor.clone() {
                        panel = panel.child(
                            Button::new("ordinary.checkpoint.page.next")
                                .label("Next comparison page")
                                .on_activate(blocked, cx.listener(move |this, _, _, cx| {
                                    this.checkpoint_page(Some(cursor.clone()));
                                    cx.notify();
                                })),
                        );
                    } else {
                        if can_compare {
                            let name=file.path.clone();
                            let hashes=(file.before_hash.clone(),file.after_hash.clone());
                            let selected=self.validation.restore.files.contains_key(&name);
                            panel=panel.child(Button::new("ordinary.checkpoint.plan.review")
                                .label(if selected {format!("Remove {name} from restore")} else {format!("Select {name} for restore")})
                                .on_activate(blocked || !selected && self.validation.restore.files.len()>=100, cx.listener(move |this,_,_,cx|{
                                    if this.validation_current() {
                                        let files=&mut this.validation.restore.files;
                                        if files.remove(&name).is_none() && files.len()<100 {files.insert(name.clone(),hashes.clone());}

                                    }
                                    cx.notify();
                                })));
                        }
                    }
                }
                if !self.validation.restore.files.is_empty() {
                    let paths=self.validation.restore.files.iter().map(|(path,(before,after))| format!("{} {path}", if before.is_none() {"Create"} else if after.is_none() {"Delete"} else {"Replace"})).collect::<Vec<_>>();
                    panel=panel.child(div().child(format!("Files selected for restore: {}",paths.join(", "))))
                        .child(Button::new("ordinary.checkpoint.restore.confirm")
                            .label(format!("Restore {} selected and choose project folder",paths.len()))
                            .on_activate(blocked||self.dirty()||!self.available(OrdinaryCodeMethod::CodeCheckpointRestore), cx.listener(|this,_,window,cx|{this.confirm_checkpoint_restore(window,cx);cx.notify();})));
                }
                for (next, id, label) in [
                    (
                        false,
                        "ordinary.checkpoint.file.previous",
                        "Previous checkpoint file",
                    ),
                    (
                        true,
                        "ordinary.checkpoint.file.next",
                        "Next checkpoint file",
                    ),
                ] {
                    panel = panel.child(
                        Button::new(id)
                            .label(label)
                            .on_activate(
                                blocked
                                    || if next {
                                        self.validation.file + 1 >= count
                                    } else {
                                        self.validation.file == 0
                                    }, cx.listener(move |this, _, _, cx| {
                                if next {
                                    if this.validation.file + 1 < count {
                                        this.validation.file += 1;
                                    }
                                } else {
                                    this.validation.file = this.validation.file.saturating_sub(1);
                                }
                                this.validation.part = 0;
                                this.validation.page = None;

                                cx.notify();
                            })),
                    );
                }
            }
        }
        panel
    }
}
