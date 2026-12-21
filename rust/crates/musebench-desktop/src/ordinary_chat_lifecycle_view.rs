use super::*;
use serde_json::{json, Value};
enum Request {
    Summary,
    History,
    Activity,
    Mutation(bool),
}
struct DeleteReview {
    owner: Target,
    selection: String,
    epoch: u64,
    summary: Value,
    total: Option<u64>,
    confirmed: bool,
}
#[derive(Default)]
pub(super) struct LifecycleUi {
    review: Option<DeleteReview>,
    events: Vec<Value>,
    cursor: Option<String>,
    event_owner: Option<(String, Target, u64)>,
    pending: Option<(Request, OrdinaryTicket)>,
    unknown: bool,
    status: String,
}
impl LifecycleUi {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
}
fn complete(v: &Value) -> bool {
    match v {
        Value::Object(o) => {
            o.get("kind").and_then(Value::as_str) != Some("contentRef")
                && o.get("truncated") != Some(&Value::Bool(true))
                && o.values().all(complete)
        }
        Value::Array(a) => a.iter().all(complete),
        _ => true,
    }
}
impl OrdinaryCodeView {
    fn lifecycle_current(&self, owner: &Target, selection: &str, epoch: u64) -> bool {
        !self.stale
            && !self.closing
            && !self.actor_stopped
            && self.event_epoch == epoch
            && self.snapshot.as_ref().is_some_and(|s| {
                s.selection == selection
                    && s.active.as_ref().is_some_and(|a| {
                        a.project_id == owner.project_id && a.task_id == owner.task_id
                    })
            })
    }
    fn lifecycle_send(&mut self, kind: Request, method: &str, params: Value) {
        if self.pending.is_some()
            || self.lifecycle.busy()
            || self.lifecycle.unknown
            || self.stale
            || self.closing
            || self.actor_stopped
        {
            return;
        }
        let Ok(operation) = serde_json::from_value::<OrdinaryCodeOperation>(
            json!({"method":method,"params":params}),
        ) else {
            self.lifecycle.status = "Lifecycle request is unavailable.".into();
            return;
        };
        match self.actor.submit(operation) {
            Ok(ticket) => self.lifecycle.pending = Some((kind, ticket)),
            Err(_) => self.lifecycle.status = "Lifecycle request was not admitted.".into(),
        }
    }
    fn lifecycle_review_delete(&mut self) {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        let Some(owner) = self.active().filter(|o| o.task_id.is_some()) else {
            return;
        };
        let params = json!({"target":owner,"section":"summary"});
        self.lifecycle.review = Some(DeleteReview {
            owner,
            selection: snapshot.selection.clone(),
            epoch: self.event_epoch,
            summary: Value::Null,
            total: None,
            confirmed: false,
        });
        self.lifecycle_send(Request::Summary, "code.task.read", params);
    }
    fn lifecycle_delete(&mut self) {
        let Some(r) = &self.lifecycle.review else {
            return;
        };
        if !r.confirmed
            || r.total.is_none()
            || !self.lifecycle_current(&r.owner, &r.selection, r.epoch)
            || self.dirty()
            || self.instructions_dirty()
        {
            return;
        }
        self.lifecycle_send(Request::Mutation(true),"code.task.delete",json!({"target":r.owner,"expected":{"selection":r.selection},"id":r.owner.task_id,"allowUnarchived":true}));
    }
    fn lifecycle_activity(&mut self, next: bool) {
        let Some(s) = self.snapshot.as_ref() else {
            return;
        };
        let Some(owner) = self.active() else {
            return;
        };
        let cursor = if next {
            self.lifecycle.cursor.clone()
        } else {
            None
        };
        self.lifecycle.event_owner = Some((s.selection.clone(), owner, self.event_epoch));
        self.lifecycle.events.clear();
        let params = if let Some(cursor) = cursor {
            json!({"cursor":cursor,"pageSize":50})
        } else {
            json!({"pageSize":50})
        };
        self.lifecycle_send(Request::Activity, "code.activity.read", params);
    }
    fn lifecycle_mark(&mut self, id: String, read: bool) {
        let Some((selection, owner, epoch)) = &self.lifecycle.event_owner else {
            return;
        };
        if !self.lifecycle_current(owner, selection, *epoch)
            || !self
                .lifecycle
                .events
                .iter()
                .any(|e| e["id"] == id && e["taskId"] == json!(owner.task_id))
        {
            return;
        }
        self.lifecycle_send(
            Request::Mutation(false),
            "code.activity.mark",
            json!({"target":owner,"expected":{"selection":selection},"ids":[id],"read":read}),
        );
    }
    fn clear_source_error(&mut self) {
        let Some(s) = self.snapshot.as_ref() else {
            return;
        };
        let Some(owner) = self.active() else {
            return;
        };
        if s.source_error
            .as_ref()
            .is_none_or(|error| error.is_empty() || error.len() > 4096)
        {
            return;
        }
        self.lifecycle_send(
            Request::Mutation(false),
            "code.error.clear",
            json!({"target":owner,"expected":{"selection":s.selection}}),
        );
    }
    pub(super) fn poll_lifecycle(&mut self) -> bool {
        let Some((kind, ticket)) = self.lifecycle.pending.take() else {
            return false;
        };
        let Some(result) = ticket.poll() else {
            self.lifecycle.pending = Some((kind, ticket));
            return false;
        };
        let value = result
            .ok()
            .filter(|r| r.error.is_none())
            .and_then(|r| r.result);
        if let Request::Mutation(deleting) = kind {
            match value
                .as_ref()
                .and_then(|r| r.mutation_identity())
                .map(|r| r.outcome)
            {
                Some(OrdinaryCodeOutcome::Applied) => {
                    self.lifecycle.review = None;
                    self.lifecycle.events.clear();
                    self.lifecycle.status=if matches!(value,Some(OrdinaryCodeResult::CodeErrorClear(_))){"Original controller error dismissed."}else if deleting{"The selected chat was permanently removed by the original store. Project files and sibling chats were retained."}else{"Original activity read status saved."}.into();
                    self.refresh();
                }
                Some(OrdinaryCodeOutcome::Rejected) => {
                    self.lifecycle.review = None;
                    self.lifecycle.events.clear();
                    self.lifecycle.status="Lifecycle change rejected. Reload the current source before reviewing again.".into();
                    self.stale = true;
                }
                _ => {
                    self.lifecycle.unknown = true;
                    self.lifecycle.status="Lifecycle outcome is unknown. Reopen the source to inspect its saved state; do not retry.".into();
                    self.stale = true;
                }
            }
            return true;
        }
        let Some(value) = value.and_then(|r| serde_json::to_value(r).ok()) else {
            self.lifecycle.status = "The original lifecycle read was unavailable.".into();
            return true;
        };
        match kind {
            Request::Summary => {
                let Some(r) = &mut self.lifecycle.review else {
                    return true;
                };
                if value["section"] != "summary"
                    || !value["nextCursor"].is_null()
                    || !complete(&value)
                    || value["items"].as_array().map_or(0, Vec::len) != 1
                {
                    self.lifecycle.review = None;
                    self.lifecycle.status =
                        "The complete saved chat summary is required for deletion.".into();
                    return true;
                }
                r.summary = value["items"][0].clone();
                let params = json!({"taskId":r.owner.task_id,"pageSize":100});
                self.lifecycle_send(Request::History, "history.read", params);
            }
            Request::History => {
                if let Some(r) = &mut self.lifecycle.review {
                    if value["coverage"] != "imported" && value["nextCursor"].is_null() {
                        r.total = value["total"].as_u64();
                        self.lifecycle.status="Review every listed loss, then confirm the named permanent removal. This cannot be undone.".into();
                    } else {
                        self.lifecycle.review = None;
                        self.lifecycle.status =
                            "Saved history exceeds the supported complete deletion review.".into();
                    }
                }
            }
            Request::Activity => {
                if let Some(rows) = value["items"].as_array() {
                    if complete(&value) {
                        self.lifecycle.events = rows.clone();
                        self.lifecycle.cursor = value["nextCursor"].as_str().map(str::to_owned);
                        self.lifecycle.status=if rows.is_empty(){"No original saved activity records on this page."}else{"Original saved activity. Only records for the selected chat can be marked here."}.into();
                    }
                }
            }
            Request::Mutation(_) => {}
        }
        true
    }
    pub(super) fn lifecycle_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let blocked = busy
            || self.lifecycle.busy()
            || self.lifecycle.unknown
            || self.stale
            || self.closing
            || self.actor_stopped;
        panel=panel.child(div().id("ordinary.lifecycle.heading").child("Chat lifecycle and saved activity"))
   .child(div().id("ordinary.lifecycle.status").role(Role::Status).aria_label(self.lifecycle.status.clone()).child(self.lifecycle.status.clone()))
   .child(div().child("Permanent removal supports selected disconnected manual chats only. Queued entries, attachments, saved prompts, linked chats, native sessions, runs, checkpoints, schedules and source-linked lessons must remain in the original app."))
   .child(Button::new("ordinary.lifecycle.delete.review").label("Review permanent removal of selected chat").disabled(blocked||self.dirty()||self.instructions_dirty()||!self.available(OrdinaryCodeMethod::CodeTaskDelete)).on_click(cx.listener(|this,_,_,cx|{this.lifecycle_review_delete();cx.notify();})));
        if let Some(error) = self.snapshot.as_ref().and_then(|s| s.source_error.as_ref()) {
            for text in accessible_message_chunks(error) {
                panel = panel.child(div().child(format!("Original controller error\n{text}")));
            }
            panel = panel.child(
                Button::new("ordinary.lifecycle.error.dismiss")
                    .label("Dismiss this original controller error")
                    .disabled(blocked || !self.available(OrdinaryCodeMethod::CodeErrorClear))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.clear_source_error();
                        cx.notify();
                    })),
            );
        }
        if let Some(r) = &self.lifecycle.review {
            if let Some(total) = r.total {
                let title = r.summary["title"].as_str().unwrap_or("Selected chat");
                let current = self.lifecycle_current(&r.owner, &r.selection, r.epoch);
                panel=panel.child(div().child(format!("Permanently remove \"{title}\"?\nDelete all {total} saved messages, the chat record and its baseline metadata, and the saved text draft below. Queue, attachments, saved prompt shelf, linked/source dependencies and execution/checkpoint captures must be empty. Project source files, project instructions and sibling chats stay intact.")))
    .child(div().child(format!("Reviewed baseline: {}",r.summary["baselineRevision"].as_str().unwrap_or("No baseline revision recorded"))));
                for text in
                    accessible_message_chunks(r.summary["draft"]["text"].as_str().unwrap_or(""))
                {
                    panel = panel.child(div().child(format!("Saved text draft to delete\n{text}")));
                }
                if r.confirmed {
                    panel = panel.child(
                        Button::new("ordinary.lifecycle.delete.confirm")
                            .label(format!("Permanently remove {title}"))
                            .disabled(blocked || !current || self.dirty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lifecycle_delete();
                                cx.notify();
                            })),
                    );
                } else {
                    panel = panel.child(
                        Button::new("ordinary.lifecycle.delete.losses")
                            .label("I reviewed these permanent losses")
                            .disabled(blocked || !current)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(r) = this.lifecycle.review.as_mut() {
                                    r.confirmed = true;
                                }
                                cx.notify();
                            })),
                    );
                }
                panel = panel.child(
                    Button::new("ordinary.lifecycle.delete.cancel")
                        .label("Keep this chat")
                        .disabled(self.lifecycle.busy())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.lifecycle.review = None;
                            cx.notify();
                        })),
                );
            }
        }
        panel = panel
            .child(
                Button::new("ordinary.lifecycle.activity.load")
                    .label("Read saved activity")
                    .disabled(
                        blocked
                            || self.active().is_none()
                            || !self.available(OrdinaryCodeMethod::CodeActivityRead),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.lifecycle_activity(false);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("ordinary.lifecycle.activity.next")
                    .label("Next saved activity page")
                    .disabled(blocked || self.lifecycle.cursor.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.lifecycle_activity(true);
                        cx.notify();
                    })),
            );
        for (i, row) in self.lifecycle.events.iter().enumerate() {
            let id = row["id"].as_str().unwrap_or("").to_owned();
            let unread = row["readAt"].is_null();
            let current =
                self.lifecycle
                    .event_owner
                    .as_ref()
                    .is_some_and(|(selection, owner, epoch)| {
                        self.lifecycle_current(owner, selection, *epoch)
                            && row["taskId"] == json!(owner.task_id)
                    });
            panel = panel
                .child(div().child(format!(
                    "{} · {} · {} · {}",
                    row["title"].as_str().unwrap_or("Chat"),
                    row["kind"].as_str().unwrap_or("Activity"),
                    row["at"].as_str().unwrap_or(""),
                    if unread { "Unread" } else { "Read" }
                )))
                .child(
                    Button::new(SharedString::from(format!(
                        "ordinary.lifecycle.activity.mark.{i}"
                    )))
                    .label(if unread { "Mark read" } else { "Mark unread" })
                    .disabled(
                        blocked
                            || !current
                            || !self.available(OrdinaryCodeMethod::CodeActivityMark),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lifecycle_mark(id.clone(), unread);
                        cx.notify();
                    })),
                );
        }
        panel
    }
}
