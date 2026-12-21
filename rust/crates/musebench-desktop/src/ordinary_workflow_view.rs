use super::*;
use serde_json::{Value, json};
type WorkflowHost = OrdinaryCodeView;
include!("shared_workflow_editor.rs");

fn inline_workflows(snapshot: &OrdinaryCodeSnapshot) -> Option<Vec<Value>> {
    let OrdinaryCodeData::Inline(rows) = &snapshot.workflows else {
        return None;
    };
    rows.iter()
        .map(|row| {
            let value = serde_json::to_value(row).ok()?;
            let _: OrdinaryCodeWorkflowSaveParamsWorkflow =
                serde_json::from_value(value.clone()).ok()?;
            Some(value)
        })
        .collect()
}
impl OrdinaryCodeView {
    fn workflow_stamp(&self) -> Option<WorkflowStamp> {
        let s = self.snapshot.as_ref()?;
        let a = s.active.as_ref()?;
        Some((
            a.project_id.clone(),
            a.task_id.clone(),
            s.selection.clone(),
            self.event_epoch,
        ))
    }
    fn workflow_source(&self) -> Option<Vec<Value>> {
        inline_workflows(self.snapshot.as_ref()?)
    }
    fn workflow_blocked(&self) -> bool {
        self.pending.is_some()
            || self.stale
            || self.actor_stopped
            || !self.available(OrdinaryCodeMethod::CodeWorkflowSave)
    }
    fn workflow_submit(
        &mut self,
        method: &str,
        extra: Value,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        if self.workflow_blocked() || self.workflow_ui.uncertain {
            return;
        }
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        let Some(target) = snapshot.active.as_ref() else {
            return;
        };
        let mut params = json!({"target":target,"expected":{"selection":snapshot.selection}});
        if let (Some(to), Some(from)) = (params.as_object_mut(), extra.as_object()) {
            to.extend(from.clone());
        }
        let Ok(operation) = serde_json::from_value::<OrdinaryCodeOperation>(
            json!({"method":method,"params":params}),
        ) else {
            self.status = "Workflow input is invalid. Review the fields.".into();
            return;
        };
        if !self.available(operation.method()) {
            self.status = "This workflow operation is unavailable for the selected chat.".into();
            return;
        }
        self.send(Pending::Workflow, operation);
    }
    pub(super) fn receive_workflow(&mut self, result: &OrdinaryCodeResult) {
        match result.mutation_identity().map(|r| r.outcome) {
            Some(OrdinaryCodeOutcome::Applied) => {
                self.workflow_ui = WorkflowUi::default();
                self.stale = true;
                self.status =
                    "Workflow change saved. Reload the library; queued phases remain paused."
                        .into();
            }
            Some(OrdinaryCodeOutcome::Unknown) => {
                self.workflow_ui.uncertain = true;
                self.stale = true;
                self.status="Workflow outcome is unknown. Keep your edits and reopen the source before trying again.".into();
            }
            _ => {
                self.stale = true;
                self.status =
                    "Workflow change was rejected. Keep your edits and reload the source.".into();
            }
        }
    }
}
