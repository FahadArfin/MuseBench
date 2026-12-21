use super::*;
use gpui_kit::component::{
    input::{InputEvent, Textarea, TextareaState},
};
use musebench_platform::ordinary_profile::{
    ColdComposerError, OrdinarySavedNavigation, SavedWorkflowChange, SavedWorkflows,
};
use serde_json::{Value, json};

type WorkflowHost = OrdinaryStartupView;
include!("shared_workflow_editor.rs");

#[derive(Default)]
pub(super) struct Library {
    source: Option<SavedWorkflows>,
    selected: Option<Selection>,
    revision: u64,
    pub writing: bool,
}
impl OrdinaryStartupView {
    fn workflow_stamp(&self) -> Option<WorkflowStamp> {
        self.workflows.source.as_ref()?;
        let s = self.workflows.selected.as_ref()?;
        if self.selected.as_ref() != Some(s) || self.saved.sidebar.active.as_ref() != Some(s) {
            return None;
        }
        Some((
            s.project_id.clone(),
            s.task_id.clone(),
            String::new(),
            self.workflows.revision,
        ))
    }
    fn workflow_source(&self) -> Option<Vec<Value>> {
        Some(self.workflows.source.as_ref()?.library.clone())
    }
    fn workflow_blocked(&self) -> bool {
        self.busy() || self.workflow_stamp().is_none()
    }
    fn reviewed_workflow_queue(&self) -> Option<Vec<String>> {
        self.workflows.source.as_ref()?.queue.clone()
    }
    pub(super) fn open_workflows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.allow_native_navigation(window, cx) {
            return;
        }
        let selected = (self.workflows.selected == self.selected)
            .then(|| self.workflow_ui.selected.clone())
            .flatten();
        self.workflow_ui = WorkflowUi {
            selected,
            ..Default::default()
        };
        self.read_workflows(None, window, cx);
    }
    fn workflow_submit(
        &mut self,
        method: &str,
        extra: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workflow_blocked() || self.workflow_ui.uncertain {
            return;
        }
        let change = match method {
            "code.workflow.save" => SavedWorkflowChange::Save(extra["workflow"].clone()),
            "code.workflow.delete" => {
                let Some(id) = extra["id"].as_str() else {
                    return;
                };
                SavedWorkflowChange::Delete(id.into())
            }
            "code.workflow.queue" => {
                let (Some(workflow), Some(objective), Some(request)) = (
                    extra["workflowId"].as_str(),
                    extra["objective"].as_str(),
                    extra["id"].as_str(),
                ) else {
                    return;
                };
                if self
                    .workflows
                    .selected
                    .as_ref()
                    .and_then(|s| s.task_id.as_deref())
                    != extra["taskId"].as_str()
                {
                    return;
                }
                if let Some((id, pending)) = self
                    .workflows
                    .source
                    .as_ref()
                    .and_then(|source| source.prior_workflow(workflow, objective))
                {
                    self.workflow_ui.queue_error = Some(if pending {
                        format!(
                            "Receipt {id} already has queued steps. Cancel this review to inspect the saved queue."
                        )
                    } else {
                        format!(
                            "Receipt {id} already accepted these phases. Use Queue a separate run below only for a new request."
                        )
                    });
                    cx.notify();
                    return;
                }
                SavedWorkflowChange::Queue {
                    workflow: workflow.into(),
                    objective: objective.into(),
                    request: request.into(),
                }
            }
            _ => return,
        };
        self.read_workflows(Some(change), window, cx);
    }
    fn read_workflows(
        &mut self,
        change: Option<SavedWorkflowChange>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sel) = self
            .saved
            .sidebar
            .active
            .clone()
            .filter(|s| Some(s) == self.selected.as_ref())
        else {
            self.status = "Open a saved project first.".into();
            cx.notify();
            return;
        };
        let profile = self.saved.profile.clone();
        let prior = self.workflows.source.clone();
        let write = change.is_some();
        let (selected_id, message) = match &change {
            Some(SavedWorkflowChange::Save(row)) => {
                (row["id"].as_str().map(str::to_owned), "Workflow saved.")
            }
            Some(SavedWorkflowChange::Delete(_)) => {
                (None, "Workflow removed. Queued phases are unchanged.")
            }
            Some(SavedWorkflowChange::Queue { workflow, .. }) => (
                Some(workflow.clone()),
                "Phases added to the paused queue. Nothing was sent.",
            ),
            None => (
                self.workflow_ui.selected.clone(),
                "Workflow library loaded.",
            ),
        };
        if !write {
            self.workflows.source = None;
        }
        self.workflows.writing = write;
        self.loading = true;
        self.section = Section::Workflows;
        self.status = "Reading the workflow library…".into();
        let owner = sel.clone();
        let op = cx.background_executor().spawn(async move {
            let deadline = || Instant::now() + Duration::from_secs(6);
            let queued = match &change {
                Some(SavedWorkflowChange::Queue {
                    workflow,
                    request,
                    objective,
                }) => Some((workflow.clone(), request.clone(), objective.clone())),
                _ => None,
            };
            if let Some(action) = change {
                let result = OrdinarySavedNavigation::change_workflow(
                    profile.clone(),
                    prior.ok_or(ColdComposerError::Stale)?,
                    action,
                    deadline(),
                );
                if !matches!(
                    (&result, &queued),
                    (Err(ColdComposerError::Unknown), Some(_))
                ) {
                    result?;
                }
            }
            let view = OrdinarySavedNavigation::workflows(
                profile,
                &owner.project_id,
                owner.task_id.as_deref(),
                deadline(),
            )
            .map_err(|e| if write { ColdComposerError::Unknown } else { e })?;
            if let Some((workflow, request, objective)) = queued {
                if !view.confirms_held_run(&workflow, &objective, &request) {
                    return Err(ColdComposerError::Unknown);
                }
            }
            Ok(view)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = op.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.workflows.writing = false;
                if this.selected.as_ref() != Some(&sel)
                    || this.saved.sidebar.active.as_ref() != Some(&sel)
                {
                    this.workflows = Library::default();
                    this.workflow_ui = WorkflowUi::default();
                    cx.notify();
                    return;
                }
                match result {
                    Ok(view) => {
                        let chosen = selected_id
                            .filter(|id| view.library.iter().any(|r| r["id"] == *id))
                            .or_else(|| view.library.first()?.get("id")?.as_str().map(str::to_owned));
                        this.workflow_ui = WorkflowUi { selected: chosen, ..Default::default() };
                        this.workflows.revision = this.workflows.revision.wrapping_add(1);
                        this.workflows.selected = Some(sel);
                        this.workflows.source = Some(view);
                        if write {
                            this.composer.detach();
                            this.prompt_queue.dismiss();
                        }
                        this.status = message.into();
                    }
                    Err(ColdComposerError::Unknown) => {
                        this.workflow_ui.uncertain = true;
                        if write {
                            this.composer.detach();
                            this.prompt_queue.dismiss();
                        }
                        this.status = "The save outcome is unknown. Review the saved library before retrying.".into();
                    }
                    Err(ColdComposerError::Stale) => {
                        this.workflow_ui.uncertain = true;
                        this.status = "The saved workflow or selected chat changed. Discard this review and reload.".into();
                    }
                    Err(ColdComposerError::Unsupported) => {
                        this.status = "The workflow, chat, or queue cannot accept this operation. Check the fields and available queue slots.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn workflow_button(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("ordinary.tools.workflows")
            .ghost().icon(ShellIcon::Workflow).selected(self.section == Section::Workflows)
            .tooltip("Workflows").accessibility_label(if self.section == Section::Workflows {
                "Hide workflows"
            } else {
                "Show workflows"
            })
            .on_activate(
                busy || self.selected.is_none(),
                cx.listener(|this, _, w, cx| {
                    if this.section == Section::Workflows {
                        if this.allow_native_navigation(w, cx) {
                            this.section = Section::Code;
                            this.ensure_composer(w, cx);
                            cx.notify();
                        }
                    } else {
                        this.open_workflows(w, cx);
                    }
                }),
            )
    }
    pub(super) fn render_workflows(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = div()
            .id("ordinary.saved.workflow.library")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                Button::new("ordinary.saved.workflow.reload")
                    .label("Reload workflow library")
                    .on_activate(
                        busy || self.workflow_edit_open(),
                        cx.listener(|this, _, w, cx| this.open_workflows(w, cx)),
                    ),
            )
            .child(
                Button::new("ordinary.saved.workflow.back")
                    .label("Back to chat")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, w, cx| {
                            if this.allow_native_navigation(w, cx) {
                                this.section = Section::Code;
                                this.ensure_composer(w, cx);
                                cx.notify();
                            }
                        }),
                    ),
            );
        let mut panel = panel;
        let Some(source) = self
            .workflows
            .source
            .as_ref()
            .filter(|_| self.workflow_stamp().is_some())
        else {
            return self.workflow_controls(panel, busy, cx);
        };
        if source.receipt_review_unavailable {
            panel = panel.child("Saved workflow receipts could not be verified. Queueing is unavailable for this chat.");
        }
        if (!source.pending_steps().is_empty() || !source.held_prompts().is_empty())
            && !self.workflow_edit_open()
        {
            let stamp = self.workflow_stamp();
            let chat = self
                .selected
                .as_ref()
                .and_then(|s| s.task_id.as_deref())
                .unwrap_or_default();
            let title = self
                .saved
                .sidebar
                .known_tasks()
                .find(|row| row.id == chat)
                .map(|row| row.title.as_str())
                .unwrap_or("Saved chat");
            panel = panel.child(format!("Pending decisions · {title} · Chat {chat}"))
                .child("A queue receipt confirms acceptance only. Review the prompt and checks before sending.");
            for (id, step) in source.pending_steps() {
                let kind = if source.has_receipt(id) {
                    "Receipt"
                } else {
                    "Missing receipt for request"
                };
                panel = panel.child(format!("{step} · {kind} {id}"));
            }
            panel = panel.children(source.held_prompts().iter().cloned());
            panel = panel.child(
                Button::new("ordinary.workflow.inbox.queue")
                    .label("Review pending steps in saved queue")
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, w, cx| {
                            if v.workflow_stamp() != stamp
                                || v.workflow_blocked()
                                || v.workflow_edit_open()
                                || !v.allow_native_navigation(w, cx)
                            {
                                return;
                            }
                            v.section = Section::Code;
                            v.read_workflow_queue(w, cx);
                            cx.notify();
                        }),
                    ),
            );
        }
        let mut panel = self.workflow_controls(panel, busy, cx);
        let Some(review) = &self.workflow_ui.queue_review else {
            return panel;
        };
        let Some(workflow) = review.template["id"].as_str() else {
            return panel;
        };
        if let Some((previous, pending)) = source.prior_workflow(workflow, &review.objective) {
            panel = panel.child(format!(
                "Already accepted in this chat · Receipt {previous}"
            ));
            if pending {
                return panel.child(
                    "Some original steps remain queued. Cancel this review to inspect them.",
                );
            }
            let request = review.request.clone();
            let prior = previous.to_owned();
            panel = panel.child("No steps remain for this receipt. Delivery is unconfirmed. A separate run adds a new set of paused prompts.")
                .child(Button::new("ordinary.workflow.inbox.repeat").label("Queue a separate run")
                    .on_activate(busy || self.workflow_ui.uncertain || !self.workflow_queue_current(review,cx),
                        cx.listener(move |v,_,w,cx| {
                            if v.workflow_blocked() || v.workflow_ui.uncertain { return; }
                            let Some(review) = &v.workflow_ui.queue_review else { return };
                            let Some(field) = &v.workflow_ui.objective else { return };
                            if review.request != request || !v.workflow_queue_current(review,cx)
                                || field.input.update(cx, |i,cx| i.marked_text_range(w,cx).is_some()) { return; }
                            let Some(source) = &mut v.workflows.source else { return };
                            let Some(workflow) = review.template["id"].as_str() else { return };
                            if source.choose_new_run(workflow, &review.objective, &prior, &request).is_err() { return; }
                            let action = SavedWorkflowChange::Queue { workflow: workflow.to_owned(),
                                objective: review.objective.clone(), request: request.clone() };
                            v.read_workflows(Some(action),w,cx);
                        })));
        }
        panel
    }
}
