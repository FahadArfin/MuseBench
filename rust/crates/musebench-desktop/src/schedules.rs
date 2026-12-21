//! Native schedule form. Every write goes through the existing source scheduler.
use crate::{
    continuation_shell::{
        LifecycleBindings, NativeConstructor, NativeSurface, SurfaceClose, SurfaceHooks,
    },
    schedules_service::SchedulesServiceHandle,
};
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputState, Textarea, TextareaState},
        Disableable,
    },
    *,
};
use musebench_core::schedules_protocol::*;
use musebench_platform::background::OwnerReceipt;
use serde_json::{json, Value};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

enum Purpose {
    Read,
    Write { save: bool },
    Close,
}
struct Pending {
    ticket: u64,
    purpose: Purpose,
    started: Instant,
}
struct Editor {
    id: Option<String>,
    revision: Option<u64>,
    fields: Vec<Entity<InputState>>,
    prompt: Entity<TextareaState>,
    full_access: bool,
    baseline: Vec<String>,
    baseline_access: bool,
}
impl Editor {
    fn new(
        row: Option<&Value>,
        snapshot: &SchedulesSnapshot,
        window: &mut Window,
        cx: &mut Context<SchedulesPanel>,
    ) -> Self {
        let spec=row.map(|r|r["spec"].clone()).unwrap_or_else(||json!({"title":"","projectId":snapshot.projects.first().and_then(|p|p["id"].as_str()).unwrap_or(""),"prompt":"","startAt":snapshot.suggested_start_at,"intervalMinutes":1440,"maxRuns":5,"runOptions":{"budget":"standard","reasoning":"high","approval":"ask"},"fullAccess":false}));
        let strings: Vec<String> = vec![
            spec["title"].as_str().unwrap_or("").into(),
            spec["projectId"].as_str().unwrap_or("").into(),
            spec["startAt"].as_str().unwrap_or("").into(),
            spec["intervalMinutes"].to_string(),
            spec["maxRuns"].to_string(),
            spec["runOptions"]["budget"]
                .as_str()
                .unwrap_or("standard")
                .into(),
            spec["runOptions"]["model"].as_str().unwrap_or("").into(),
            spec["runOptions"]["reasoning"]
                .as_str()
                .unwrap_or("high")
                .into(),
            spec["runOptions"]["approval"]
                .as_str()
                .unwrap_or("ask")
                .into(),
            spec["prompt"].as_str().unwrap_or("").into(),
        ];
        let fields = strings[..9]
            .iter()
            .map(|s| {
                cx.new(|cx| {
                    let mut input = InputState::new(window, cx);
                    input.set_value(s.clone(), window, cx);
                    input
                })
            })
            .collect();
        let prompt = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx).auto_grow(4, 10);
            input.set_value(strings[9].clone(), window, cx);
            input
        });
        let full_access = spec["fullAccess"] == true;
        Self {
            id: row.and_then(|r| r["id"].as_str()).map(str::to_owned),
            revision: row.and_then(|r| r["revision"].as_u64()),
            fields,
            prompt,
            full_access,
            baseline: strings,
            baseline_access: full_access,
        }
    }
    fn values(&self, cx: &App) -> Vec<String> {
        let mut v: Vec<_> = self
            .fields
            .iter()
            .map(|f| f.read(cx).value().to_string())
            .collect();
        v.push(self.prompt.read(cx).value().to_string());
        v
    }
    fn dirty(&self, cx: &App) -> bool {
        self.values(cx) != self.baseline || self.full_access != self.baseline_access
    }
    fn action(&self, cx: &App) -> Option<ScheduleAction> {
        let v = self.values(cx);
        Some(ScheduleAction::Save {
            id: self.id.clone(),
            expected_revision: self.revision,
            spec: ScheduleSpec {
                title: v[0].clone(),
                project_id: v[1].clone(),
                start_at: v[2].clone(),
                interval_minutes: v[3].parse().ok()?,
                max_runs: v[4].parse().ok()?,
                run_options: RunOptions {
                    budget: v[5].clone(),
                    model: (!v[6].is_empty()).then(|| v[6].clone()),
                    reasoning: v[7].clone(),
                    approval: v[8].clone(),
                },
                prompt: v[9].clone(),
                full_access: self.full_access,
            },
        })
    }
}
pub struct SchedulesPanel {
    service: SchedulesServiceHandle,
    snapshot: Option<SchedulesSnapshot>,
    pending: Option<Pending>,
    status: SchedulesStatus,
    unknown: bool,
    editor: Option<Editor>,
    review: Option<Value>,
    remove: Option<Value>,
    visible: bool,
    next_read: Instant,
    closing: Option<String>,
    receipt: Option<OwnerReceipt>,
}
impl SchedulesPanel {
    fn new(service: SchedulesServiceHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut result = Self {
            service,
            snapshot: None,
            pending: None,
            status: SchedulesStatus::Unavailable,
            unknown: false,
            editor: None,
            review: None,
            remove: None,
            visible: true,
            next_read: Instant::now(),
            closing: None,
            receipt: None,
        };
        result.read();
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            if this
                .update_in(cx, |this, _, cx| {
                    this.poll(cx);
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        result
    }
    fn submit(&mut self, request: SchedulesRequest, purpose: Purpose) {
        if self.pending.is_some() {
            return;
        }
        match self.service.submit_request(request) {
            Ok(ticket) => {
                self.pending = Some(Pending {
                    ticket: ticket.id,
                    purpose,
                    started: Instant::now(),
                })
            }
            Err(status) => {
                self.status = status;
                self.unknown |= status == SchedulesStatus::Unknown;
            }
        }
    }
    fn read(&mut self) {
        if self.closing.is_none() {
            self.submit(SchedulesRequest::Snapshot, Purpose::Read);
        }
    }
    fn can_enable(&self, id: &str, expected_revision: u64) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.available
                && snapshot.rows.iter().any(|row| {
                    row["id"] == id
                        && row["revision"].as_u64() == Some(expected_revision)
                        && row["active"].is_null()
                        && row["nextAt"].as_str().is_some()
                        && row["attempts"]
                            .as_u64()
                            .zip(row["spec"]["maxRuns"].as_u64())
                            .is_some_and(|(attempts, maximum)| attempts < maximum)
                        && row["history"].as_array().is_some_and(|history| {
                            !history.iter().any(|run| run["status"] == "uncertain")
                        })
                })
        })
    }
    fn command(&mut self, input: ScheduleAction) {
        if self.unknown || self.closing.is_some() {
            return;
        }
        if let ScheduleAction::Enable {
            id,
            expected_revision,
            ..
        } = &input
        {
            if !self.can_enable(id, *expected_revision) {
                self.status = SchedulesStatus::Denied;
                return;
            }
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let save = matches!(&input, ScheduleAction::Save { .. });
        self.submit(
            SchedulesRequest::Command {
                context: snapshot.context(),
                input: Box::new(input),
            },
            Purpose::Write { save },
        );
    }
    fn dirty(&self, cx: &App) -> bool {
        self.editor.as_ref().is_some_and(|e| e.dirty(cx))
    }
    fn poll(&mut self, cx: &App) {
        if let Some(p) = &self.pending {
            if let Some(result) = self.service.poll_result(p.ticket) {
                let pending = self.pending.take().unwrap();
                match result {
                    Ok(SchedulesReply::Snapshot(snapshot)) => {
                        self.status = snapshot.status;
                        if matches!(pending.purpose, Purpose::Write { .. }) {
                            self.review = None;
                            if matches!(pending.purpose, Purpose::Write { save: true }) {
                                let edited = self.editor.as_ref().and_then(|e| e.id.as_deref());
                                self.review = snapshot
                                    .rows
                                    .iter()
                                    .find(|row| match edited {
                                        Some(id) => row["id"] == id,
                                        None => !self.snapshot.as_ref().is_some_and(|previous| {
                                            previous.rows.iter().any(|old| old["id"] == row["id"])
                                        }),
                                    })
                                    .cloned();
                                self.editor = None;
                            }
                            self.remove = None;
                        }
                        self.snapshot = Some(snapshot);
                    }
                    Ok(SchedulesReply::Close(r)) => {
                        self.receipt = Some(OwnerReceipt {
                            owner_id: "schedules".into(),
                            persisted: r.persisted,
                            dirty: r.dirty,
                            busy: r.busy,
                            confirmed: r.confirmed,
                            unknown: r.unknown,
                        })
                    }
                    Ok(SchedulesReply::Outcome { status }) | Err(status) => {
                        self.status = status;
                        self.unknown |= status == SchedulesStatus::Unknown;
                    }
                }
                self.next_read = Instant::now() + Duration::from_secs(2);
            } else if p.started.elapsed() > Duration::from_secs(8) {
                self.status = SchedulesStatus::Unknown;
                self.unknown = true;
            }
        }
        if self.closing.is_some() {
            self.request_close(cx);
        } else if self.visible && self.pending.is_none() && Instant::now() >= self.next_read {
            self.read();
        }
    }
    fn request_close(&mut self, cx: &App) {
        if self.receipt.is_some() {
            return;
        }
        if self.unknown {
            self.receipt = Some(OwnerReceipt::unknown("schedules"));
            return;
        }
        if self.pending.is_some() {
            return;
        }
        if self.dirty(cx) {
            self.receipt = Some(OwnerReceipt {
                owner_id: "schedules".into(),
                persisted: false,
                dirty: true,
                busy: false,
                confirmed: false,
                unknown: false,
            });
            return;
        }
        if let Some(request_id) = self.closing.clone() {
            self.submit(SchedulesRequest::Close { request_id }, Purpose::Close);
        }
    }
    fn close(&mut self, action: SurfaceClose, cx: &App) -> Option<OwnerReceipt> {
        let request_id = match action {
            SurfaceClose::Begin { request_id } | SurfaceClose::Poll { request_id } => request_id,
        };
        if self.closing.as_ref().is_some_and(|s| s != &request_id) {
            return Some(OwnerReceipt::unknown("schedules"));
        }
        self.closing = Some(request_id);
        self.request_close(cx);
        self.receipt.clone()
    }
    fn resume(&mut self, request: &str) -> bool {
        if self.closing.as_deref() != Some(request)
            || self.unknown
            || !self.receipt.as_ref().is_some_and(|r| r.dirty && !r.unknown)
        {
            return false;
        }
        self.closing = None;
        self.receipt = None;
        true
    }
    fn observation(&self, cx: &App) -> Value {
        json!({"snapshot":self.snapshot,"pending":self.pending.is_some(),"status":self.status,"unknown":self.unknown,"dirty":self.dirty(cx),"visible":self.visible,"closing":self.closing,"editing":self.editor.is_some(),"reviewing":self.review.is_some()})
    }
    fn disabled(&self) -> bool {
        self.pending.is_some() || self.unknown || self.closing.is_some() || self.snapshot.is_none()
    }
    fn form_choice(
        &self,
        id: String,
        label: String,
        field: usize,
        value: String,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(SharedString::from(id.clone()))
            .accessibility_id(SharedString::from(id))
            .label(label)
            .disabled(self.disabled())
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(editor) = &this.editor {
                    editor.fields[field]
                        .update(cx, |input, cx| input.set_value(value.clone(), window, cx));
                }
                cx.notify();
            }))
    }
    fn action_button(
        &self,
        id: String,
        label: &str,
        action: ScheduleAction,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(SharedString::from(id.clone()))
            .accessibility_id(SharedString::from(id))
            .label(label.to_owned())
            .disabled(self.disabled() || disabled)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.command(action.clone());
                cx.notify();
            }))
    }
}
impl SchedulesPanel {
    #[inline(never)]
    fn render_editor(
        &self,
        mut view: Stateful<Div>,
        snapshot: &SchedulesSnapshot,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if let Some(editor) = &self.editor {
            let labels = [
                "Name",
                "Project ID (choose from projects below)",
                "First run (local YYYY-MM-DDTHH:mm, or ISO with offset)",
                "Elapsed repeat minutes (0 = once, 15–43200)",
                "Maximum attempts (1–100)",
                "Per-run budget: standard / extended / deep",
                "Model (blank = Muse default)",
                "Reasoning: none / minimal / low / medium / high / xhigh / max / ultra",
                "Approval: ask / auto / never",
            ];
            for (i, field) in editor.fields.iter().enumerate() {
                view = view.child(labels[i]).child(
                    Input::new(field)
                        .accessibility_id(SharedString::from(format!("schedules.field.{i}")))
                        .aria_label(labels[i])
                        .disabled(disabled),
                );
            }
            for project in &snapshot.projects {
                if let Some(id) = project["id"].as_str() {
                    view = view.child(self.form_choice(
                        format!("schedules.project.{id}"),
                        format!("Use project: {}", project["name"].as_str().unwrap_or(id)),
                        1,
                        id.into(),
                        cx,
                    ));
                }
            }
            view = view.child("Prompt").child(
                Textarea::new(&editor.prompt)
                    .accessibility_id("schedules.prompt")
                    .aria_label("Scheduled prompt")
                    .disabled(disabled),
            );
            view=view.child("Budgets: standard 3 min / 8 steps; extended 15 min / 32 steps; deep 45 min / 96 steps.");
            for (value, label) in [
                ("standard", "Standard · 3 min / 8 steps"),
                ("extended", "Extended · 15 min / 32 steps"),
                ("deep", "Deep · 45 min / 96 steps"),
            ] {
                view = view.child(self.form_choice(
                    format!("schedules.budget.{value}"),
                    label.into(),
                    5,
                    value.into(),
                    cx,
                ));
            }
            view = view.child(
                Button::new("schedules.access")
                    .accessibility_id("schedules.access")
                    .label(if editor.full_access {
                        "Full access ON — turns off shell sandbox"
                    } else {
                        "Sandbox on — full access OFF"
                    })
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(editor) = &mut this.editor {
                            editor.full_access = !editor.full_access;
                        }
                        cx.notify();
                    })),
            );
            let action = editor.action(cx);
            if let Some(action) = action {
                view = view.child(self.action_button(
                    "schedules.save".into(),
                    "Save paused and review",
                    action,
                    !snapshot.available,
                    cx,
                ));
            } else {
                view = view.child("Enter valid numeric interval and attempt limits before saving.");
            }
            view = view.child(
                Button::new("schedules.cancel")
                    .accessibility_id("schedules.cancel")
                    .label("Discard form")
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editor = None;
                        cx.notify();
                    })),
            );
        }
        view
    }
    #[inline(never)]
    fn render_rows(
        &self,
        mut view: Stateful<Div>,
        snapshot: &SchedulesSnapshot,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        for row in &snapshot.rows {
            let (Some(id), Some(revision)) = (row["id"].as_str(), row["revision"].as_u64()) else {
                continue;
            };
            let active = row["active"].is_object();
            let state = if active {
                row["active"]["status"].as_str().unwrap_or("unknown")
            } else if row["enabled"] == true {
                "Enabled"
            } else {
                "Paused"
            };
            view = view
                .child(format!(
                    "{} · {} · {} / {} attempts",
                    row["spec"]["title"].as_str().unwrap_or("Schedule"),
                    state,
                    row["attempts"],
                    row["spec"]["maxRuns"]
                ))
                .child(row["spec"]["prompt"].as_str().unwrap_or("").to_owned())
                .child(format!(
                    "Next: {} · {}",
                    row["nextAtLocal"]
                        .as_str()
                        .or_else(|| row["nextAt"].as_str())
                        .unwrap_or("No future run"),
                    row["reason"].as_str().unwrap_or("")
                ));
            if let Some(run_id) = row["active"]["id"].as_str() {
                view = view.child(self.action_button(
                    format!("schedules.stop.{id}"),
                    "Stop this run and pause",
                    ScheduleAction::Stop {
                        id: id.into(),
                        run_id: run_id.into(),
                    },
                    false,
                    cx,
                ));
            }
            if row["enabled"] == true {
                view = view.child(self.action_button(
                    format!("schedules.pause.{id}"),
                    "Pause future runs",
                    ScheduleAction::Pause {
                        id: id.into(),
                        expected_revision: revision,
                    },
                    false,
                    cx,
                ));
            } else {
                let row = row.clone();

                view = view.child(
                    Button::new(SharedString::from(format!("schedules.review.{id}")))
                        .accessibility_id(SharedString::from(format!("schedules.review.{id}")))
                        .label("Review and enable")
                        .disabled(disabled || !self.can_enable(id, revision))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.review = Some(row.clone());
                            cx.notify();
                        })),
                );
            }
            let edit = row.clone();
            view = view.child(
                Button::new(SharedString::from(format!("schedules.edit.{id}")))
                    .accessibility_id(SharedString::from(format!("schedules.edit.{id}")))
                    .label("Edit")
                    .disabled(disabled || active || self.editor.is_some())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(snapshot) = &this.snapshot {
                            this.editor = Some(Editor::new(Some(&edit), snapshot, window, cx));
                        }
                        cx.notify();
                    })),
            );
            let remove = row.clone();
            view = view.child(
                Button::new(SharedString::from(format!("schedules.remove.{id}")))
                    .accessibility_id(SharedString::from(format!("schedules.remove.{id}")))
                    .label("Remove…")
                    .disabled(disabled || active)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.remove = Some(remove.clone());
                        cx.notify();
                    })),
            );
            for run in row["history"].as_array().into_iter().flatten() {
                view = view.child(format!(
                    "{} · {} · {} · chat {}",
                    run["status"].as_str().unwrap_or("Unknown"),
                    run["dueAtLocal"]
                        .as_str()
                        .or_else(|| run["dueAt"].as_str())
                        .unwrap_or(""),
                    run["reason"].as_str().unwrap_or(""),
                    run["taskId"].as_str().unwrap_or("none")
                ));
            }
        }
        view
    }
    #[inline(never)]
    fn render_confirmations(
        &self,
        mut view: Stateful<Div>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if let Some(review) = &self.review {
            let id = review["id"].as_str().unwrap_or("");
            let revision = review["revision"].as_u64().unwrap_or(0);
            let eligible = self.can_enable(id, revision);
            view=view.child(format!("Review: {}\n{}\nProject: {}\nNext: {}\nAccess: {}\nLimits: {} attempts, {} budget\nApprovals: {} · Reasoning: {}",review["spec"]["title"],review["spec"]["prompt"],review["root"],review.get("nextAtLocal").unwrap_or(&review["nextAt"]),if review["spec"]["fullAccess"]==true{"Full access"}else{"Sandbox on"},review["spec"]["maxRuns"],review["spec"]["runOptions"]["budget"],review["spec"]["runOptions"]["approval"],review["spec"]["runOptions"]["reasoning"])).child("Enabling authorizes future requests to use your Muse allowance or API billing.");
            view = view.child(self.action_button(
                "schedules.confirm-enable".into(),
                "Confirm and enable schedule",
                ScheduleAction::Enable {
                    id: id.into(),
                    expected_revision: revision,
                    confirmed: true,
                },
                !eligible,
                cx,
            ));
            view = view.child(
                Button::new("schedules.keep-paused")
                    .label("Keep paused")
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.review = None;
                        cx.notify();
                    })),
            );
        }
        if let Some(remove) = &self.remove {
            view = view
                .child("Remove this schedule and its history? Saved chats remain.")
                .child(self.action_button(
                    "schedules.confirm-remove".into(),
                    "Confirm removal",
                    ScheduleAction::Remove {
                        id: remove["id"].as_str().unwrap_or("").into(),
                        expected_revision: remove["revision"].as_u64().unwrap_or(0),
                    },
                    false,
                    cx,
                ));
            view = view.child(
                Button::new("schedules.keep")
                    .accessibility_id("schedules.keep")
                    .label("Keep schedule")
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.remove = None;
                        cx.notify();
                    })),
            );
        }
        view
    }
}
impl Render for SchedulesPanel {
    #[inline(never)]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.disabled();
        let mut view = div()
            .id("schedules.destination")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child("Scheduled")
            .child(
                "Run bounded work while this app and computer are awake. Missed runs are skipped.",
            );
        view = view.child(format!("Source status: {:?}", self.status));
        if self.unknown {
            view = view.child(
                "Outcome unknown. No action was retried. Review the source before continuing.",
            );
        }
        let Some(snapshot) = self.snapshot.clone() else {
            return view
                .child("Reading schedules from the owned source…")
                .into_any_element();
        };
        view = view.child(format!(
            "Local time zone: {}. Repeats use elapsed minutes, not calendar or DST recurrence.",
            snapshot.timezone
        ));
        if !snapshot.available {
            view=view.child("Scheduling requires independent Muse connections. This host cannot enable schedules.");
        }
        view = view.child(
            Button::new("schedules.refresh")
                .accessibility_id("schedules.refresh")
                .label("Refresh source")
                .disabled(self.pending.is_some() || self.closing.is_some())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.read();
                    cx.notify();
                })),
        );
        view = view.child(
            Button::new("schedules.new")
                .accessibility_id("schedules.new")
                .label("New schedule")
                .disabled(
                    disabled
                        || !snapshot.available
                        || snapshot.projects.is_empty()
                        || self.editor.is_some(),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(snapshot) = &this.snapshot {
                        this.editor = Some(Editor::new(None, snapshot, window, cx));
                    }
                    cx.notify();
                })),
        );
        let view = self.render_editor(view, &snapshot, disabled, cx);
        let view = self.render_rows(view, &snapshot, disabled, cx);
        self.render_confirmations(view, disabled, cx)
            .into_any_element()
    }
}
pub fn native_constructor(generation: String, lifecycle: LifecycleBindings) -> NativeConstructor {
    Rc::new(move |host, window, cx| {
        if lifecycle
            .try_borrow()
            .map_err(|_| "schedules-lifecycle-busy")?
            .contains_key("schedules")
        {
            return Err("schedules-destination-already-owned");
        }
        let service = host
            .new_schedules_channel()
            .map_err(|_| "schedules-channel-busy")?;
        if service.generation() != generation {
            return Err("schedules-generation-mismatch");
        }
        let panel = cx.new(|cx| SchedulesPanel::new(service, window, cx));
        let visibility = panel.downgrade();
        let snapshot = panel.downgrade();
        let resume = panel.downgrade();
        lifecycle
            .try_borrow_mut()
            .map_err(|_| "schedules-lifecycle-busy")?
            .insert(
                "schedules".into(),
                SurfaceHooks {
                    visibility: Some(Rc::new(move |visible, _, cx| {
                        visibility
                            .update(cx, |this, cx| {
                                this.visible = visible;
                                if visible {
                                    this.next_read = Instant::now();
                                }
                                cx.notify();
                            })
                            .map_err(|_| "schedules-owner-unavailable")
                    })),
                    resume_close: Some(Rc::new(move |request, _, cx| {
                        resume
                            .update(cx, |this, _| this.resume(request))
                            .unwrap_or(false)
                    })),
                    snapshot: Some(Rc::new(move |cx| {
                        snapshot
                            .read_with(cx, |this, cx| this.observation(cx))
                            .unwrap_or_else(|_| json!({"unknown":true}))
                    })),
                },
            );
        let close = panel.downgrade();
        Ok(NativeSurface {
            view: panel.into(),
            owner_id: "schedules".into(),
            close: Rc::new(move |action, _, cx| {
                close
                    .update(cx, |this, cx| this.close(action, cx))
                    .ok()
                    .flatten()
            }),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{schedules_service::channel_with_budget, shared_budget::SharedBudget};
    use ::core::prelude::v1::test;
    #[track_caller]
    fn wait(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(12);
        while !ready() {
            assert!(Instant::now() < deadline, "schedule source deadline");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn actual_owned_schedule_channel_reads_without_start_and_reopens_same_source() {
        use crate::{
            app_control,
            host_service::{HostConfig, HostOwner},
        };
        use musebench_core::code_protocol::*;
        use musebench_platform::profile::PilotProfile;
        use std::{path::Path, sync::Arc};
        let root = std::env::temp_dir().join(format!(
            "musebench-schedules-owned-{}-{}",
            std::process::id(),
            app_control::now_ms()
        ));
        std::fs::create_dir_all(root.join("profiles/run")).unwrap();
        std::fs::create_dir(root.join("project")).unwrap();
        std::fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&root, &root.join("profiles/run")).unwrap());
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let (control, _) = app_control::channel("schedules-owned".into());
        let mut owner = HostOwner::launch_native_runtime_fixture(
            profile.clone(),
            HostConfig {
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                directory: repo,
                generation: "schedules-owned".into(),
            },
            control,
        )
        .unwrap();
        wait(|| owner.handle.is_ready());
        let code_call = |operation: CodeOperation| {
            let mut id = None;
            wait(|| match owner.handle.submit(operation.clone()) {
                Ok(value) => {
                    id = Some(value);
                    true
                }
                Err(musebench_bridge::HostError::Rejected) => false,
                Err(e) => panic!("Code admission {e:?}"),
            });
            let mut result = None;
            wait(|| {
                result = owner.handle.take_response(id.as_ref().unwrap());
                result.is_some()
            });
            let response = result.unwrap().unwrap();
            assert!(response.error.is_none(), "{:?}", response.error);
            response
        };
        let response = code_call(CodeOperation::CodeSnapshot(CodeSnapshotParams {}));
        let Some(CodeResult::CodeSnapshot(CodeData::Inline(snapshot))) = response.result else {
            panic!("Code snapshot")
        };
        code_call(CodeOperation::CodeProjectCreate(CodeProjectCreateParams {
            target: None,
            expected: CodeProjectCreateParamsExpected {
                selection: snapshot.selection,
            },
            name: "Schedule fixture".into(),
            goals: "Closed source fixture".into(),
            context: String::new(),
        }));
        let mut source_scope = None;
        let mut persisted_row = None;
        for n in 0..2 {
            let mut service = None;
            wait(|| match owner.handle.new_schedules_channel() {
                Ok(h) => {
                    service = Some(h);
                    true
                }
                Err(musebench_bridge::HostError::Rejected) => false,
                Err(e) => panic!("schedule channel {e:?}"),
            });
            let service = service.unwrap();
            let ticket = service.submit_request(SchedulesRequest::Snapshot).unwrap();
            let mut result = None;
            wait(|| {
                result = service.poll_result(ticket.id);
                result.is_some()
            });
            let SchedulesReply::Snapshot(snapshot) = result.take().unwrap().unwrap() else {
                panic!("source snapshot")
            };
            assert!(snapshot.available);
            let call = |request: SchedulesRequest| {
                let mut ticket = None;
                wait(|| match service.submit_request(request.clone()) {
                    Ok(value) => {
                        ticket = Some(value);
                        true
                    }
                    Err(SchedulesStatus::Unavailable) => false,
                    Err(e) => panic!("schedules admission {e:?}"),
                });
                let mut reply = None;
                wait(|| {
                    reply = service.poll_result(ticket.as_ref().unwrap().id);
                    reply.is_some()
                });
                reply.unwrap().unwrap()
            };
            if n == 0 {
                assert!(snapshot.rows.is_empty());
                let input = ScheduleAction::Save {
                    id: None,
                    expected_revision: None,
                    spec: ScheduleSpec {
                        title: "Native 审阅 🌙".into(),
                        project_id: snapshot.projects[0]["id"].as_str().unwrap().into(),
                        prompt: "Read-only synthetic 日本語".into(),
                        start_at: snapshot.suggested_start_at.clone(),
                        interval_minutes: 60,
                        max_runs: 3,
                        run_options: RunOptions {
                            reasoning: "high".into(),
                            approval: "ask".into(),
                            budget: "standard".into(),
                            model: None,
                        },
                        full_access: false,
                    },
                };
                let SchedulesReply::Snapshot(saved) = call(SchedulesRequest::Command {
                    context: snapshot.context(),
                    input: Box::new(input),
                }) else {
                    panic!("saved paused source")
                };
                assert_eq!(saved.rows[0]["enabled"], false);
                let row = &saved.rows[0];
                let SchedulesReply::Snapshot(enabled) = call(SchedulesRequest::Command {
                    context: saved.context(),
                    input: Box::new(ScheduleAction::Enable {
                        id: row["id"].as_str().unwrap().into(),
                        expected_revision: row["revision"].as_u64().unwrap(),
                        confirmed: true,
                    }),
                }) else {
                    panic!("enabled source")
                };
                assert_eq!(enabled.rows[0]["enabled"], true);
                let row = &enabled.rows[0];
                let SchedulesReply::Snapshot(paused) = call(SchedulesRequest::Command {
                    context: enabled.context(),
                    input: Box::new(ScheduleAction::Pause {
                        id: row["id"].as_str().unwrap().into(),
                        expected_revision: row["revision"].as_u64().unwrap(),
                    }),
                }) else {
                    panic!("paused source")
                };
                assert_eq!(paused.rows[0]["enabled"], false);
                assert_eq!(paused.rows[0]["attempts"], 0);
                assert!(paused.rows[0]["active"].is_null());
                persisted_row = Some(paused.rows[0].clone());
            } else {
                assert_eq!(snapshot.rows.first(), persisted_row.as_ref());
            }
            if let Some(scope) = &source_scope {
                assert_eq!(&snapshot.scope_id, scope);
            } else {
                source_scope = Some(snapshot.scope_id);
            }
            let ticket = service
                .submit_request(SchedulesRequest::Close {
                    request_id: format!("schedule-close-{n}"),
                })
                .unwrap();
            wait(|| {
                result = service.poll_result(ticket.id);
                result.is_some()
            });
            let SchedulesReply::Close(receipt) = result.take().unwrap().unwrap() else {
                panic!("source close")
            };
            assert!(receipt.persisted && receipt.confirmed && !receipt.unknown && !receipt.dirty);
            drop(service);
        }
        let cleanup = owner.shutdown();
        assert!(cleanup.fully_confirmed(), "{cleanup:?}");
        drop(owner);
        drop(profile);
        let resolved = root.canonicalize().unwrap();
        assert!(resolved.starts_with(std::env::temp_dir().canonicalize().unwrap()));
        assert!(resolved
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("musebench-schedules-owned-"));
        assert!(resolved
            .join(".musebench-rust-pilot-fixture.json")
            .is_file());
        wait(|| match std::fs::remove_dir_all(&resolved) {
            Ok(()) => true,
            Err(e) if matches!(e.raw_os_error(), Some(32 | 145)) => false,
            Err(e) => panic!("fixture cleanup {e}"),
        });
    }
    fn source_snapshot() -> Value {
        json!({"status":"completed","scopeId":"controller","generation":"g1","revision":1,"available":true,"timezone":"America/New_York","suggestedStartAt":"2026-12-01T12:00:00.000Z","projects":[{"id":"project","name":"Fixture"}],"rows":[]})
    }
    #[gpui_kit::test]
    fn unicode_dirty_form_survives_hidden_read_and_refused_close_with_exact_resume(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (handle, endpoint) = channel_with_budget("g1".into(), SharedBudget::new());
        let (panel, cx) = cx.add_window_view(|window, cx| SchedulesPanel::new(handle, window, cx));
        let request = endpoint.try_recv().expect("initial deferred source read");
        endpoint
            .complete_framed(request.ticket, Ok(source_snapshot()), None)
            .unwrap();
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.poll(cx);
                panel.editor = Some(Editor::new(
                    None,
                    panel.snapshot.as_ref().unwrap(),
                    window,
                    cx,
                ));
                panel.editor.as_ref().unwrap().fields[0].update(cx, |input, cx| {
                    input.set_value("审阅 🌙 résumé", window, cx)
                });
                panel
                    .editor
                    .as_ref()
                    .unwrap()
                    .prompt
                    .update(cx, |input, cx| {
                        input.set_value("日本語 retained", window, cx)
                    });
                panel.read();
                let refresh = endpoint.try_recv().unwrap();
                let mut changed = source_snapshot();
                changed["revision"] = json!(2);
                endpoint
                    .complete_framed(refresh.ticket, Ok(changed), None)
                    .unwrap();
                panel.poll(cx);
                assert_eq!(
                    panel.editor.as_ref().unwrap().values(cx)[0],
                    "审阅 🌙 résumé"
                );
                panel.visible = false;
                panel.next_read = Instant::now();
                panel.poll(cx);
                assert!(endpoint.try_recv().is_none());
                let receipt = panel
                    .close(
                        SurfaceClose::Begin {
                            request_id: "close-1".into(),
                        },
                        cx,
                    )
                    .unwrap();
                assert!(
                    receipt.dirty && !receipt.persisted && !receipt.unknown && !receipt.confirmed
                );
                assert!(!panel.resume("old"));
                assert!(panel.resume("close-1"));
                assert_eq!(
                    panel.editor.as_ref().unwrap().values(cx)[0],
                    "审阅 🌙 résumé"
                );
                assert_eq!(
                    panel.editor.as_ref().unwrap().values(cx)[9],
                    "日本語 retained"
                );
                assert!(!panel.editor.as_ref().unwrap().full_access);
                assert_eq!(panel.editor.as_ref().unwrap().values(cx)[5], "standard");
                panel.editor = None;
                assert!(panel
                    .close(
                        SurfaceClose::Begin {
                            request_id: "close-2".into()
                        },
                        cx
                    )
                    .is_none());
            })
        });
        let close = endpoint.try_recv().unwrap();
        assert_eq!(close.method, "close");
        endpoint.complete_framed(close.ticket,Ok(json!({"ownerId":"schedules","persisted":true,"dirty":false,"busy":false,"confirmed":true,"unknown":false})),None).unwrap();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.poll(cx);
                assert!(panel.receipt.as_ref().unwrap().confirmed);
                assert!(!panel.resume("close-2"));
            })
        });
    }

    #[gpui_kit::test]
    fn edited_uncertain_schedule_cannot_confirm_after_save_or_refresh(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, endpoint) = channel_with_budget("g1".into(), SharedBudget::new());
        let (panel, cx) = cx.add_window_view(|window, cx| SchedulesPanel::new(handle, window, cx));
        let mut source = source_snapshot();
        source["rows"] = json!([{"id":"schedule", "revision":1,"enabled":false,"active":null,"attempts":1,"nextAt":"2026-12-01T12:00:00.000Z","history":[{"status":"uncertain"}],"spec":{"title":"Uncertain", "projectId":"project","prompt":"Do not replay", "startAt":"2026-11-01T12:00:00.000Z","intervalMinutes":60,"maxRuns":3,"runOptions":{"budget":"standard","reasoning":"high","approval":"ask"},"fullAccess":false}}]);
        let initial = endpoint.try_recv().unwrap();
        endpoint
            .complete_framed(initial.ticket, Ok(source.clone()), None)
            .unwrap();
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.poll(cx);
                let snapshot = panel.snapshot.as_ref().unwrap();
                panel.editor = Some(Editor::new(Some(&snapshot.rows[0]), snapshot, window, cx));
                panel.editor.as_ref().unwrap().fields[2].update(cx, |input, cx| {
                    input.set_value("2026-12-02T12:00:00.000Z", window, cx)
                });
                panel.command(panel.editor.as_ref().unwrap().action(cx).unwrap());
                let save = endpoint.try_recv().expect("explicit edited save");
                assert_eq!(save.params["input"]["operation"], "save");
                assert_eq!(
                    save.params["input"]["spec"]["startAt"],
                    "2026-12-02T12:00:00.000Z"
                );
                source["revision"] = json!(2);
                source["rows"][0]["revision"] = json!(2);
                source["rows"][0]["spec"] = save.params["input"]["spec"].clone();
                endpoint
                    .complete_framed(save.ticket, Ok(source.clone()), None)
                    .unwrap();
                panel.poll(cx);
                assert!(panel.editor.is_none());
                assert_eq!(
                    panel.review.as_ref().unwrap()["history"][0]["status"],
                    "uncertain"
                );
                panel.command(ScheduleAction::Enable {
                    id: "schedule".into(),
                    expected_revision: 2,
                    confirmed: true,
                });
                assert!(
                    endpoint.try_recv().is_none(),
                    "auto review confirmation must not admit uncertain enable"
                );
                assert_eq!(panel.status, SchedulesStatus::Denied);

                // Source settlement can change history without changing the row revision.
                // A formerly eligible review must use the latest refreshed row's eligibility.
                panel.review.as_mut().unwrap()["history"] = json!([]);
                panel.read();
                let refresh = endpoint.try_recv().unwrap();
                source["revision"] = json!(3);
                endpoint
                    .complete_framed(refresh.ticket, Ok(source.clone()), None)
                    .unwrap();
                panel.poll(cx);
                assert!(panel.review.as_ref().unwrap()["history"]
                    .as_array()
                    .unwrap()
                    .is_empty());
                panel.command(ScheduleAction::Enable {
                    id: "schedule".into(),
                    expected_revision: 2,
                    confirmed: true,
                });
                assert!(
                    endpoint.try_recv().is_none(),
                    "refreshed uncertain row must fence old confirmation"
                );
                assert_eq!(panel.status, SchedulesStatus::Denied);
                assert!(!panel.unknown);
            })
        });
    }
}
