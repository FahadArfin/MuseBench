use super::*;
use serde_json::{json, Value};

/// The desktop owns runtime status. Never treat a saved runtime flag as
/// evidence of a live turn, or copy a pending prompt or a run ID to the phone.
struct CodeActivity {
    selected: Option<Selection>,
    runtime: Value,
    held: Vec<Value>,
}

impl CodeActivity {
    fn read(view: &OrdinaryStartupView) -> Self {
        let selected =
            if view.closing || view.opening || view.has_full_view() || view.temporary_chat.open() {
                None
            } else {
                view.cli_target()
            };
        Self {
            runtime: view.local_cli.control_runtime(selected.as_ref()),
            selected,
            held: view.held_chat_activity(),
        }
    }

    fn is_selected(&self, task: &Value, project: &Value) -> bool {
        self.selected.as_ref().is_some_and(|target| {
            target.task_id.as_deref() == task.as_str()
                && project.as_str() == Some(target.project_id.as_str())
        })
    }

    fn status(&self, task: &Value, project: &Value, selected: bool) -> &'static str {
        let owner = self
            .held
            .iter()
            .find(|owner| owner["taskId"] == *task && owner["projectId"] == *project);
        if selected && self.runtime["needsAttention"] == true
            || owner.is_some_and(|row| row["pendingKind"].is_string() || row["status"] == "waiting")
        {
            return "waiting";
        }
        if selected && self.runtime["status"] == "running"
            || owner.is_some_and(|row| row["runId"].is_string())
        {
            return "running";
        }
        if selected && self.runtime["status"] == "connected" {
            return "connected";
        }
        "idle"
    }
}

impl OrdinaryStartupView {
    pub(crate) fn mobile_code_page(&self, mut page: Value) -> Value {
        // The owner is for the in-process activity check only. ChatPage does
        // not include a project field in the Android protocol.
        let Some(project) = page
            .as_object_mut()
            .and_then(|fields| fields.remove("projectId"))
        else {
            return Value::Null;
        };
        let activity = CodeActivity::read(self);
        let selected = page["selected"] == true && activity.is_selected(&page["taskId"], &project);
        let status = activity.status(&page["taskId"], &project, selected);
        page["selected"] = json!(selected);
        page["status"] = json!(status);
        page
    }

    /// Merge an authenticated profile read with the current window. The host
    /// adds the desktop name and only this device's command receipts.
    pub(crate) fn mobile_code_state(&self, mut inventory: Value) -> Value {
        let activity = CodeActivity::read(self);
        let saved_task = inventory["selectedTaskId"].take();
        let mut selected_task = Value::Null;
        let mut needs_attention = false;
        // A connected, idle MSP session is a valid Send target.
        let mut busy = self.busy_with_cli(self.local_cli.preview_blocked());
        let mut chats = inventory["chats"].take();
        if let Some(rows) = chats.as_array_mut() {
            for row in rows {
                let selected =
                    row["id"] == saved_task && activity.is_selected(&row["id"], &row["projectId"]);
                let status = activity.status(&row["id"], &row["projectId"], selected);
                row["status"] = json!(status);
                row["busy"] = json!(matches!(status, "running" | "waiting"));
                busy |= row["busy"] == true;
                if selected {
                    selected_task = row["id"].clone();
                    needs_attention = status == "waiting";
                }
            }
        }
        let notice = needs_attention.then_some(if self.muse_requires_recovery() {
            "Check this chat's status on your desktop."
        } else {
            "Approval or input is needed on your desktop."
        });
        let mut result = json!({
            "busy": busy, "selectedTaskId": selected_task,
            "needsAttention": needs_attention, "notice": notice
        });
        result["projects"] = inventory["projects"].take();
        result["chats"] = chats;
        result
    }
}
