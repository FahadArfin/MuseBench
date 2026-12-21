//! One fixed prepared-local Work/Finance schedule on the original product panes.
use super::*;
use crate::continuation_measurement_contract::{MeasurementAction, MeasurementOwner};
use crate::continuation_measurement_input_handoff::InputHandoff;
use crate::continuation_measurement_ledger::{InputRequest, ViewIdentity};
use crate::finance::measurement_consumer::FinancePoll;
use crate::measurement_work_consumer::WorkPoll;

#[derive(Default, PartialEq)]
enum Stage {
    #[default]
    Composer,
    Work,
    Finance,
    Active,
    Closing,
}

#[derive(Default)]
pub(super) struct WorkspaceSchedule {
    stage: Stage,
    last_wait: Option<&'static str>,
    work_layout: Option<(ViewIdentity, String, u64)>,
    input: Option<(MeasurementAction, InputRequest, String)>,
}
impl WorkspaceSchedule {
    fn waiting(&mut self, reason: &'static str) {
        if self.last_wait != Some(reason) {
            self.last_wait = Some(reason);
            eprintln!("measurement-workspace: waiting={reason}");
        }
    }

    pub(super) fn stage_label(&self) -> &'static str {
        match self.stage {
            Stage::Composer => "composer",
            Stage::Work => "work",
            Stage::Finance => "finance",
            Stage::Active => "active",
            Stage::Closing => "closing",
        }
    }

    pub(super) fn has_left_composer(&self) -> bool {
        self.stage != Stage::Composer
    }
    pub(super) fn take_instruction(
        &mut self,
        handoff: &mut InputHandoff,
    ) -> Result<Option<serde_json::Value>, String> {
        match self.input.take() {
            Some((action, request, text)) => handoff
                .issue(&action, &request, &text)
                .map_err(str::to_owned),
            None => Ok(None),
        }
    }
}

impl ContinuationShell {
    pub(super) fn measurement_workspace_tick(
        &mut self,
        now: std::time::Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let Some(root) = self.bindings.measurement_root.clone() else {
            return Ok(false);
        };
        let Some(owner) = root
            .try_borrow()
            .map_err(|_| "workspace root busy")?
            .retained()
        else {
            return Ok(false);
        };
        if !owner
            .try_borrow()
            .map_err(|_| "workspace run busy")?
            .measurement_is_work_finance()
        {
            return Ok(false);
        }
        if self.disposed || self.visibility_unknown || self.measurement_failure_reason.is_some() {
            return Err("workspace scheduling unavailable".into());
        }
        if self.closing.is_some() {
            return Ok(true);
        }
        if let Some(existing) = &self.measurement_owner {
            if !Rc::ptr_eq(existing, &owner) {
                return Err("workspace owner replaced".into());
            }
        } else {
            self.measurement_owner = Some(owner.clone())
        }
        if self.prepared_workspace.stage == Stage::Closing {
            self.begin_close(window, cx);
            return Ok(true);
        }
        // A terminal actor cannot service another first-page read or a later action.
        // The normal close path still owns every pending and unknown source operation.
        if self.host.is_closed() {
            return Err("prepared workspace source closed".into());
        }
        if self.prepared_workspace.stage == Stage::Active {
            let active = owner
                .try_borrow_mut()
                .map_err(|_| "workspace run busy")?
                .with_prepared_active(now, |at, ledger| {
                    let due = ledger.due_action(at).map_err(|e| e.to_string())?;
                    if let Some(action) = &due {
                        match action.operation.owner() {
                            MeasurementOwner::WorkLibrary if crate::measurement_work_consumer::work_reveal_pending(&self.route,self.work.read(cx).measurement_is_deactivated()) => {
                                self.measurement_show_prepared_work(window, cx)?;
                                return Ok(());
                            }
                            MeasurementOwner::Finance if self.route != "finance" => {
                                self.route("finance", window, cx).map_err(str::to_owned)?;
                                self.measurement_finance_reveal(window, cx)?;
                                return Ok(());
                            }
                            MeasurementOwner::WorkLibrary | MeasurementOwner::Finance => {}
                            _ => return Err("foreign action in workspace plan".into()),
                        }
                    }
                    // Poll even between actions so that later, visible activity paints
                    // can close their original bucket before the next route switch.
                    let input = match self.route.as_str() {
                        "work" => {
                            match self.measurement_poll_prepared_work(at, ledger, window, cx)? {
                                WorkPoll::Input { request, text } => Some((request, text)),
                                WorkPoll::Completed(_) => {
                                    self.prepared_workspace.input = None;
                                    None
                                }
                                WorkPoll::Pending | WorkPoll::OtherOwner => None,
                            }
                        }
                        "finance" => match self.measurement_finance_poll(at, ledger, window, cx)? {
                            FinancePoll::Input { request, text } => Some((request, text)),
                            FinancePoll::Completed(_) => {
                                self.prepared_workspace.input = None;
                                None
                            }
                            FinancePoll::Pending | FinancePoll::OtherOwner => None,
                        },
                        _ => return Err("active workspace pane missing".into()),
                    };
                    if let Some((request, text)) = input {
                        let action = due.ok_or("input without a due action")?;
                        if request.action_id != action.id {
                            return Err("workspace input target changed".into());
                        }
                        self.prepared_workspace.input = Some((action, request, text));
                    }
                    Ok(())
                })?;
            if active.is_none()
                && owner
                    .try_borrow_mut()
                    .map_err(|_| "workspace run busy")?
                    .measurement_mixed_finish(now)?
            {
                self.prepared_workspace.stage = Stage::Closing;
                self.begin_close(window, cx);
            }
            return Ok(true);
        }
        let (plan, _) = owner
            .try_borrow_mut()
            .map_err(|_| "workspace run busy")?
            .measurement_startup_configuration(now)?;
        let binding = owner
            .try_borrow()
            .map_err(|_| "workspace run busy")?
            .workspace_binding()
            .ok_or("workspace binding missing")?;
        let preparation = root
            .try_borrow()
            .map_err(|_| "workspace root busy")?
            .admission
            .as_ref()
            .and_then(|admission| admission.work_finance.clone())
            .ok_or("original workspace preparation missing")?;
        match self.prepared_workspace.stage {
            Stage::Composer => {
                if self.route != "code" {
                    self.route("code", window, cx).map_err(str::to_owned)?;
                    return Ok(true);
                }
                // The ordinary Code workspace opens on Projects. Reveal its retained
                // Chat tab before asking the real composer for focus or input.
                let Ok(workspace) = self.measurement_workspace() else {
                    self.prepared_workspace.waiting("code-workspace");
                    return Ok(true);
                };
                if workspace.read(cx).measurement_chat().is_err()
                    && !workspace.update(cx, |workspace, cx| {
                        workspace.measurement_show_chat(window, cx)
                    })
                {
                    self.prepared_workspace.waiting("chat-tab");
                    return Ok(true);
                }
                let Some(bound) = self.measurement_mixed_startup.as_ref() else {
                    self.prepared_workspace.waiting("composer-focus");
                    return Ok(true);
                };
                if bound.request.is_none() {
                    self.prepared_workspace.waiting("composer-input-request");
                    return Ok(true);
                }
                let chat = bound.chat.upgrade().ok_or("startup chat retired")?;
                let current = self.measurement_workspace()?.read(cx).measurement_chat()?;
                if current.entity_id() != chat.entity_id() {
                    return Err("startup chat replaced".into());
                }
                let Some(proof) = chat
                    .update(cx, |chat, cx| {
                        chat.measurement_take_startup_input(window, cx)
                    })
                    .map_err(|e| e.to_string())?
                else {
                    self.prepared_workspace.waiting("composer-input-paint");
                    return Ok(true);
                };
                self.measurement_prephase_proof = Some(proof);
                self.prepared_workspace.stage = Stage::Work;
            }
            Stage::Work => {
                if self.route != "work" {
                    self.route("work", window, cx).map_err(str::to_owned)?;
                    return Ok(true);
                }
                if self.measurement_work_consumer.is_none() {
                    if !self.measurement_work_can_attach(window, cx) {
                        self.prepared_workspace.waiting("work-source");
                        return Ok(true);
                    }
                    self.measurement_attach_prepared_work(preparation, plan, binding, cx)?;
                }
                let Some(witness) = self.measurement_prepared_work_witness(window, cx) else {
                    self.prepared_workspace.waiting("work-visible-layout");
                    return Ok(true);
                };
                self.prepared_workspace.work_layout = Some((
                    witness.view().clone(),
                    witness.source_id().to_owned(),
                    witness.layout_epoch(),
                ));
                self.prepared_workspace.stage = Stage::Finance;
            }
            Stage::Finance => {
                if self.route != "finance" {
                    self.route("finance", window, cx).map_err(str::to_owned)?;
                    return Ok(true);
                }
                if self.measurement_finance_consumer.is_none() {
                    self.measurement_finance_prepare_first_page(window, cx)?;
                    if let Some(reason) = self.measurement_finance_start_wait(window, cx)? {
                        self.prepared_workspace.waiting(reason);
                        return Ok(true);
                    }
                    self.measurement_finance_attach_prepared(plan, preparation, binding, cx)?;
                    cx.notify();
                }
                let Some(finance) = self.measurement_finance_start_witness(window, cx) else {
                    self.prepared_workspace.waiting("finance-visible-layout");
                    return Ok(true);
                };
                let work = self
                    .prepared_workspace
                    .work_layout
                    .as_ref()
                    .ok_or("verified Work pane missing")?;
                if !self
                    .measurement_work_consumer
                    .as_ref()
                    .is_some_and(|c| c.owns(&self.work))
                {
                    return Err("Work pane replaced".into());
                }
                let chat = self
                    .measurement_mixed_startup
                    .as_ref()
                    .and_then(|s| s.chat.upgrade())
                    .ok_or("startup chat retired")?;
                let proof = self
                    .measurement_prephase_proof
                    .as_ref()
                    .ok_or("trusted startup input missing")?;
                let continuity = chat
                    .read(cx)
                    .measurement_startup_proof_current(proof, cx)
                    .map_err(|e| e.to_string())?
                    .ok_or("startup draft changed")?;
                owner
                    .try_borrow_mut()
                    .map_err(|_| "workspace run busy")?
                    .start_prepared_workspace(now, proof, &continuity, work, &finance)?;
                self.prepared_workspace.stage = Stage::Active;
                eprintln!("measurement-workspace: phase=active");
            }
            Stage::Closing | Stage::Active => unreachable!(),
        }
        Ok(true)
    }
}
