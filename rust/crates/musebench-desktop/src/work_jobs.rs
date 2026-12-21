//! Native job center and bounded request ownership for the existing Work actor.
//! Each panel requires its own persistent channel; never clone a polled library mailbox.
#[cfg(test)]
use ::core::prelude::v1::test;
use crate::work_service::{WorkEvent, WorkServiceError, WorkServiceHandle, WorkTicket};
use gpui_kit::{
    component::{button::Button, Disableable},
    *,
};
use musebench_core::work_protocol::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkAuxCloseState {
    pub pending: usize,
    pub unknown: bool,
    pub dirty: bool,
}
struct Transfer {
    handle: String,
    total: usize,
    hash: String,
    text: String,
}
/// A single logical operation may continue through bounded chunks. It remains
/// owned by the original generation, purpose and mutation outcome until receipt.
pub(crate) struct WorkAuxRequests {
    service: WorkServiceHandle,
    ticket: Option<WorkTicket>,
    transfer: Option<Transfer>,
    pub purpose: String,
    pub mutation: bool,
    pub unknown: bool,
    pub closing: bool,
    pub invalidated: bool,
}
impl WorkAuxRequests {
    pub fn new(service: WorkServiceHandle) -> Self {
        Self {
            service,
            ticket: None,
            transfer: None,
            purpose: String::new(),
            mutation: false,
            unknown: false,
            closing: false,
            invalidated: false,
        }
    }
    pub fn pending(&self) -> bool {
        self.ticket.is_some()
    }
    pub fn close_state(&self) -> WorkAuxCloseState {
        WorkAuxCloseState {
            pending: usize::from(self.pending()),
            unknown: self.unknown,
            dirty: false,
        }
    }
    pub fn begin_close(&mut self) {
        self.closing = true;
    }
    pub fn resume_close(&mut self) -> bool {
        if self.pending() || self.unknown {
            return false;
        }
        self.closing = false;
        true
    }
    pub fn submit(
        &mut self,
        request: WorkRequest,
        purpose: &str,
        mutation: bool,
    ) -> Result<(), WorkServiceError> {
        if self.closing || self.pending() || mutation && self.unknown {
            return Err(WorkServiceError::Busy);
        }
        let ticket = self.service.try_request(request)?;
        self.ticket = Some(ticket);
        self.purpose = purpose.into();
        self.mutation = mutation;
        Ok(())
    }
    fn fail(
        &mut self,
        error: WorkServiceError,
        lost: bool,
    ) -> Option<Result<Value, WorkServiceError>> {
        if self.mutation && (lost || matches!(error, WorkServiceError::Unknown)) {
            self.unknown = true;
        }
        self.ticket = None;
        self.transfer = None;
        Some(Err(if self.mutation && self.unknown {
            WorkServiceError::Unknown
        } else {
            error
        }))
    }
    pub fn malformed_receipt(&mut self) {
        if self.mutation {
            self.unknown = true;
        }
    }
    pub fn poll(&mut self) -> Option<Result<Value, WorkServiceError>> {
        let mut terminal = None;
        for event in self.service.poll() {
            match event {
                WorkEvent::Invalidated { generation, .. } => {
                    if generation == self.service.generation() {
                        self.invalidated = true;
                    }
                }
                WorkEvent::Completed { ticket, result } => {
                    if self.ticket.as_ref() != Some(&ticket)
                        || ticket.generation != self.service.generation()
                    {
                        continue;
                    }
                    let value = match result {
                        Ok(v) => v,
                        Err(e) => {
                            terminal = self.fail(e, self.transfer.is_some());
                            continue;
                        }
                    };
                    if let Some(transfer) = self.transfer.as_mut() {
                        let text = value["text"].as_str();
                        if text.is_none_or(|t| {
                            t.is_empty()
                                || t.len() > WORK_CHUNK_BYTES
                                || transfer.text.len() + t.len() > transfer.total
                        }) {
                            terminal = self.fail(WorkServiceError::Rejected, true);
                            continue;
                        }
                        transfer.text.push_str(text.unwrap());
                        let cursor = transfer.text.len();
                        if (cursor == transfer.total && !value["nextCursor"].is_null())
                            || (cursor < transfer.total
                                && value["nextCursor"].as_u64() != Some(cursor as u64))
                        {
                            terminal = self.fail(WorkServiceError::Rejected, true);
                            continue;
                        }
                        if cursor == transfer.total {
                            if format!("{:x}", Sha256::digest(transfer.text.as_bytes()))
                                != transfer.hash
                            {
                                terminal = self.fail(WorkServiceError::Rejected, true);
                                continue;
                            }
                            let parsed = serde_json::from_str(&transfer.text);
                            self.ticket = None;
                            self.transfer = None;
                            terminal = match parsed {
                                Ok(v) => Some(Ok(v)),
                                Err(_) => self.fail(WorkServiceError::Rejected, true),
                            };
                            continue;
                        }
                    } else if value.get("handle").is_some() {
                        let Some(handle) = value["handle"]
                            .as_str()
                            .filter(|h| !h.is_empty() && h.len() <= 128)
                        else {
                            terminal = self.fail(WorkServiceError::Rejected, true);
                            continue;
                        };
                        let Some(total) = value["totalBytes"].as_u64().filter(|n| {
                            *n > 0 && *n <= 16 * 1024 * 1024 + WORK_INLINE_BYTES as u64
                        }) else {
                            terminal = self.fail(WorkServiceError::Rejected, true);
                            continue;
                        };
                        let Some(hash) = value["sha256"].as_str().filter(|h| {
                            h.len() == 64
                                && h.bytes()
                                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                        }) else {
                            terminal = self.fail(WorkServiceError::Rejected, true);
                            continue;
                        };
                        self.transfer = Some(Transfer {
                            handle: handle.into(),
                            total: total as usize,
                            hash: hash.into(),
                            text: String::new(),
                        });
                    } else {
                        self.ticket = None;
                        terminal = Some(Ok(value));
                        continue;
                    }
                    if let Some(t) = &self.transfer {
                        match self.service.try_request(WorkRequest::DocumentReadChunk(
                            WorkReadChunkRequest {
                                handle: t.handle.clone(),
                                cursor: t.text.len(),
                            },
                        )) {
                            Ok(ticket) => self.ticket = Some(ticket),
                            Err(e) => terminal = self.fail(e, true),
                        }
                    }
                }
            }
        }
        terminal
    }
}
#[derive(Clone, Debug)]
pub struct NativeWorkJob {
    pub id: String,
    pub item_id: String,
    pub revision: u64,
    pub state: String,
    pub kind: String,
    pub format: String,
    pub progress: f64,
    pub uncertain: bool,
    pub remote: bool,
    pub verified_output: bool,
    pub warnings: Vec<String>,
    pub diagnostics: Option<WorkJobDiagnostics>,
}
impl NativeWorkJob {
    fn parse(v: &Value, item: Option<&str>) -> Result<Self, &'static str> {
        let id = identity(&v["id"])?;
        let item_id = identity(&v["itemId"])?;
        if item.is_some_and(|i| i != item_id) {
            return Err("Foreign job receipt");
        }
        let state = v["state"]
            .as_str()
            .filter(|s| {
                [
                    "queued",
                    "running",
                    "cancelling",
                    "completed",
                    "failed",
                    "cancelled",
                    "interrupted",
                ]
                .contains(s)
            })
            .ok_or("Invalid job state")?;
        let revision = v["revision"]
            .as_u64()
            .filter(|n| *n <= 9_007_199_254_740_991)
            .ok_or("Invalid job revision")?;
        let progress = v["progress"]
            .as_f64()
            .filter(|p| p.is_finite() && *p >= 0. && *p <= 1.)
            .ok_or("Invalid job progress")?;
        let short = |key: &str| {
            v[key]
                .as_str()
                .filter(|s| s.len() <= 64)
                .unwrap_or("")
                .to_string()
        };
        let hash = v["receipt"]["hash"]
            .as_str()
            .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            && v["receipt"]["itemId"].as_str() == Some(item_id.as_str())
            && v["receipt"]["revision"].as_u64() == Some(revision);
        let warnings = if v["receipt"]["warnings"].is_null() {
            vec![]
        } else {
            v["receipt"]["warnings"]
                .as_array()
                .filter(|a| a.len() <= 100)
                .ok_or("Invalid output warnings")?
                .iter()
                .map(|v| {
                    v.as_str()
                        .filter(|s| s.encode_utf16().count() <= 1000)
                        .map(str::to_string)
                        .ok_or("Invalid output warning")
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        Ok(Self {
            id,
            item_id,
            revision,
            state: state.into(),
            kind: short("kind"),
            format: short("format"),
            progress,
            uncertain: v["uncertainOutcome"] == true || v.get("persistenceError").is_some(),
            remote: v["remote"] == true,
            verified_output: state == "completed" && hash,
            warnings,
            diagnostics: v.get("diagnostics").map(|value|serde_json::from_value(value.clone()).map_err(|_|"Invalid job diagnostics")).transpose()?,
        })
    }
    pub fn can_retry(&self) -> bool {
        ["failed", "cancelled", "interrupted"].contains(&self.state.as_str())
            && !self.remote
            && !self.uncertain
    }
    pub fn can_cancel(&self) -> bool {
        ["queued", "running"].contains(&self.state.as_str()) && !self.uncertain
    }
}
pub(crate) fn identity(v: &Value) -> Result<String, &'static str> {
    v.as_str()
        .filter(|s| {
            !s.trim().is_empty()
                && s.encode_utf16().count() <= 128
                && s.chars()
                    .all(|c| c.is_alphanumeric() || "_:.- ".contains(c))
        })
        .map(str::to_string)
        .ok_or("Invalid Work identity")
}
/// Persisted source jobs are snapshots. Invalidation gaps request a full list,
/// never synthesize progress, replay a mutation or infer published output.
pub struct WorkJobsPanel {
    files: Option<crate::work_files::WorkFiles>,
    requests: WorkAuxRequests,
    pub jobs: Vec<NativeWorkJob>,
    item_id: Option<String>,
    pub status: String,
    started: bool,
    current_revision: Option<u64>,
    action_target: Option<NativeWorkJob>,
    selected_job: Option<String>,
}
impl WorkJobsPanel {
    pub fn new(service: WorkServiceHandle, item_id: Option<String>) -> Self {
        Self {
            files: None,
            requests: WorkAuxRequests::new(service),
            jobs: vec![],
            item_id,
            status: String::new(),
            started: false,
            current_revision: None,
            action_target: None,
            selected_job: None,
        }
    }
    pub fn attach_files(
        &mut self,
        host: &crate::host_service::HostHandle,
        profile: std::sync::Arc<musebench_platform::profile::PilotProfile>,
        window: &Window,
    ) -> Result<(), &'static str> {
        self.files = Some(crate::work_files::WorkFiles::new(
            host,
            profile,
            self.item_id.clone(),
            window,
        )?);
        Ok(())
    }
    // A fixture may navigate without rendering this panel. Start the same
    // initial persisted-list read that render normally starts, exactly once
    // per admitted Office job; the ordinary poll handles later invalidations.
    pub(crate) fn golden_prepare(&mut self) -> Result<(), &'static str> {
        if self.requests.closing || self.requests.unknown { return Err("Jobs owner unavailable"); }
        self.started = true;
        if !self.requests.pending() { self.refresh(); }
        if self.requests.pending() { Ok(()) } else { Err("Jobs initial read unavailable") }
    }
    // The finite golden route observes the same parsed, receipt-verified Jobs
    // state that enables the production Save verified output action.
    pub(crate) fn golden_completed(&self,id:&str,item:&str,revision:u64,format:&str)->Result<bool,&'static str>{
        if self.requests.unknown || self.requests.closing {return Err("Jobs owner unavailable");}
        let Some(job)=self.jobs.iter().find(|job|job.id==id) else{return Ok(false);};
        if job.item_id!=item||job.revision!=revision||job.kind!="export"||job.format!=format||job.uncertain{return Err("Jobs panel identity differs");}
        match job.state.as_str(){"queued"|"running"=>Ok(false),"completed" if job.verified_output=>Ok(true),_=>Err("Jobs panel did not verify a completed output")}
    }
    pub fn set_files_visible(&mut self, visible: bool) {
        if let Some(files) = &mut self.files {
            files.set_visible(visible);
        }
    }
    pub fn poll_files(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(files) = &mut self.files {
            if let Some(value) = files.poll(window, cx) {
                if value["saved"] == true
                    && value["bytes"].as_u64().is_some()
                    && value["sha256"]
                        .as_str()
                        .is_some_and(|hash| hash.len() == 64)
                {
                    self.status = "Verified output saved and flushed.".into();
                } else {
                    self.requests.unknown = true;
                    self.status = "Output save receipt unknown; do not retry.".into();
                }
            }
        }
    }
    fn save_output(&mut self, id: &str) {
        if self.requests.pending() || self.requests.unknown || self.requests.closing {
            return;
        }
        let Some(job) = self.jobs.iter().find(|job| {
            job.id == id && job.verified_output && Some(&job.item_id) == self.item_id.as_ref()
        }) else {
            return;
        };
        let extension = job.format.clone();
        if !extension.bytes().all(|b| b.is_ascii_alphanumeric()) || extension.len() > 12 {
            return;
        }
        if let Some(files) = &mut self.files {
            files.export(
                job.id.clone(),
                job.revision,
                format!("work-output.{extension}"),
                extension,
            );
        }
    }
    pub fn close_state(&self) -> WorkAuxCloseState {
        let mut state = self.requests.close_state();
        if let Some(files) = &self.files {
            state.pending += usize::from(files.busy() && !files.unknown());
            state.unknown |= files.unknown();
        }
        state
    }
    pub fn begin_close(&mut self) {
        if let Some(files) = &mut self.files {
            files.begin_close();
        }
        self.requests.begin_close();
    }
    pub fn resume_close(&mut self) -> bool {
        if self
            .files
            .as_mut()
            .is_some_and(|files| !files.resume_close())
        {
            return false;
        }
        self.requests.resume_close()
    }
    pub fn set_current_revision(&mut self, revision: u64) {
        self.current_revision = Some(revision);
    }
    pub fn refresh(&mut self) {
        if !self.requests.pending() {
            self.requests.invalidated = false;
            if let Err(e) = self.requests.submit(
                WorkRequest::JobsCommand(WorkJobCommand::Jobs {
                    item_id: self.item_id.clone(),
                }),
                "list",
                false,
            ) {
                self.status = e.to_string();
            }
        }
    }
    pub fn action(&mut self, id: &str, action: &str) {
        let Some(job) = self.jobs.iter().find(|j| j.id == id) else {
            return;
        };
        let target = job.clone();
        let command = match action {
            "cancel" if job.can_cancel() => WorkJobCommand::CancelJob {
                item_id: job.item_id.clone(),
                job_id: job.id.clone(),
            },
            "retry" if job.can_retry() => WorkJobCommand::RetryJob {
                item_id: job.item_id.clone(),
                job_id: job.id.clone(),
            },
            "open" if job.verified_output => WorkJobCommand::OpenJob {
                item_id: job.item_id.clone(),
                job_id: job.id.clone(),
            },
            _ => {
                self.status = "This job action has no confirmed source capability.".into();
                return;
            }
        };
        match self
            .requests
            .submit(WorkRequest::JobsCommand(command), action, true)
        {
            Ok(()) => {
                self.action_target = Some(target);
                self.status = "Waiting for job receipt…".into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(result) = self.requests.poll() {
            changed = true;
            match result {
                Err(e) => self.status = e.to_string(),
                Ok(value) => {
                    let purpose = self.requests.purpose.as_str();
                    if purpose == "list" {
                        let rows = value["jobs"]
                            .as_array()
                            .filter(|rows| rows.len() <= 20_000)
                            .ok_or("Invalid job list")
                            .and_then(|rows| {
                                rows.iter()
                                    .map(|v| NativeWorkJob::parse(v, self.item_id.as_deref()))
                                    .collect::<Result<Vec<_>, _>>()
                            });
                        match rows {
                            Ok(rows) => {
                                let unique = rows
                                    .iter()
                                    .map(|j| &j.id)
                                    .collect::<std::collections::BTreeSet<_>>();
                                if unique.len() != rows.len() {
                                    self.status = "Invalid duplicate job receipt".into();
                                } else {
                                    self.jobs = rows;
                                    self.status = format!("{} persisted jobs", self.jobs.len());
                                }
                            }
                            Err(e) => self.status = e.into(),
                        }
                    } else if self.action_target.as_ref().is_some_and(|target| {
                        if purpose == "open" {
                            return value["opened"] == true;
                        }
                        NativeWorkJob::parse(&value, Some(&target.item_id)).is_ok_and(|job| {
                            job.revision == target.revision
                                && job.kind == target.kind
                                && job.format == target.format
                                && match purpose {
                                    "cancel" => job.id == target.id,
                                    "retry" => job.id != target.id && value["retryOf"] == target.id,
                                    _ => false,
                                }
                        })
                    }) {
                        self.requests.invalidated = true;
                        self.status = "Job receipt confirmed; refreshing persisted state.".into();
                    } else {
                        self.requests.malformed_receipt();
                        self.status =
                            "Outcome unknown: invalid job action receipt; do not replay.".into();
                    }
                }
            }
        }
        if self.requests.invalidated && !self.requests.pending() && !self.requests.closing {
            self.refresh();
            changed = true;
        }
        changed
    }
}
impl Render for WorkJobsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.started {
            self.started = true;
            self.refresh();
            cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                if this
                    .update_in(cx, |this, _, cx| {
                        if this.poll() {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            })
            .detach();
        }
        let weak = cx.entity().downgrade();
        let list=uniform_list("work.jobs.rows",self.jobs.len(),move|range,_,cx|weak.update(cx,|this,cx|range.map(|i|{
   let job=this.jobs[i].clone();let cancel=job.id.clone();let retry=job.id.clone();let open=job.id.clone();let warning=job.id.clone();let stale=this.current_revision.is_some_and(|r|r!=job.revision);
   div().id(SharedString::from(format!("work.job.row.{}",job.id))).h(px(104.)).role(Role::ListItem).aria_label(format!("{} {} revision {}",job.kind,job.state,job.revision)).flex().flex_col().gap_1().child(format!("{} · {} · {} · {}% · revision {}{}",job.kind,job.format,job.state,(job.progress*100.) as u32,job.revision,if stale{" · Earlier revision"}else{""})).child(if job.uncertain{"Outcome unknown. Automatic retry is unavailable."}else if ["cancelled","failed","interrupted"].contains(&job.state.as_str()){"Export stopped. Open Job details for the saved reason and private-output uncertainty."}else if job.state=="completed"&&!job.verified_output{"Output receipt does not match this item and frozen revision."}else{"Source snapshot retained; output opens only after verified receipt."}).child(div().flex().gap_2()
    .child(Button::new(SharedString::from(format!("work.job.cancel.{cancel}"))).label("Cancel").disabled(!job.can_cancel()||this.requests.pending()||this.requests.unknown).on_click(cx.listener(move|this,_,_,cx|{this.action(&cancel,"cancel");cx.notify();})))
    .child(Button::new(SharedString::from(format!("work.job.retry.{retry}"))).label("Retry").disabled(!job.can_retry()||this.requests.pending()||this.requests.unknown).on_click(cx.listener(move|this,_,_,cx|{this.action(&retry,"retry");cx.notify();})))
    .child(Button::new(SharedString::from(format!("work.job.warnings.{warning}"))).label(format!("Job details ({} warnings)",job.warnings.len())).on_click(cx.listener(move|this,_,_,cx|{this.selected_job=Some(warning.clone());cx.notify();})))
    .child(Button::new(SharedString::from(format!("work.job.open.{open}"))).label("Save verified output…").disabled(!job.verified_output||Some(&job.item_id)!=this.item_id.as_ref()||this.requests.pending()||this.requests.unknown||!this.files.as_ref().is_some_and(|files|files.ready())).on_click(cx.listener(move|this,_,_,cx|{this.save_output(&open);cx.notify();}))))
  }).collect::<Vec<_>>()).unwrap_or_default()).h_full();
        let details = self.selected_job.as_ref().and_then(|id|self.jobs.iter().find(|job|&job.id==id)).map(|job|job.diagnostics.as_ref().map(WorkJobDiagnostics::summary).unwrap_or_else(||"No source status details were supplied. Private staged output has not been inspected; bytes may remain.".into()));
        let warnings = self
            .selected_job
            .as_ref()
            .and_then(|id| self.jobs.iter().find(|j| &j.id == id))
            .map(|job| job.warnings.clone())
            .unwrap_or_default();
        div()
            .id("work.jobs.panel")
            .role(Role::Group)
            .aria_label("Work jobs")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .child("Work jobs")
            .child(self.files.as_ref().map(|files|files.status.clone()).unwrap_or_default())
            .child(self.status.clone()).child(if self.requests.unknown {"An earlier operation has an unknown outcome. Mutating actions remain blocked; native recovery must reconcile it without replay."}else{""})
            .child(
                Button::new("work.jobs.refresh")
                    .label("Refresh jobs")
                    .disabled(self.requests.pending())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh();
                        cx.notify();
                    })),
            )
            .children(details.map(|details|div().id("work.job.output-warnings").role(Role::Group).aria_label("Saved job details and output warnings").max_h(px(180.)).overflow_y_scroll().child(div().id("work.job.status-detail").role(Role::Status).aria_label(details.clone()).child(details)).children(warnings.into_iter().map(|warning|div().child(warning))).into_any_element()))
            .child(
                div()
                    .id("work.jobs.list")
                    .flex_1()
                    .min_h_0()
                    .role(Role::List)
                    .aria_label("Persisted Work jobs")
                    .child(list),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work_service::channel;
    use ::core::prelude::v1::test;
    use serde_json::json;
    fn job() -> Value {
        json!({"id":"job-1","itemId":"item-1","revision":7,"state":"failed","progress":0,"kind":"export","format":"png","remote":false})
    }
    #[test]
    fn golden_job_list_starts_without_render_and_never_duplicates_pending_read() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkJobsPanel::new(handle, Some("item-1".into()));
        panel.golden_prepare().unwrap();
        let request = endpoint.try_recv().expect("initial owned list read");
        assert!(matches!(request.request, WorkRequest::JobsCommand(WorkJobCommand::Jobs { .. })));
        panel.golden_prepare().unwrap();
        assert!(endpoint.try_recv().is_none());
        let mut complete = job();
        complete["state"] = json!("completed");
        complete["receipt"] = json!({"itemId":"item-1","revision":7,"hash":"a".repeat(64)});
        endpoint.complete(request.ticket, Ok(json!({"jobs":[complete]}))).unwrap();
        panel.poll();
        assert_eq!(panel.golden_completed("job-1", "item-1", 7, "png"), Ok(true));
        assert_eq!(panel.golden_completed("job-1", "other", 7, "png"), Err("Jobs panel identity differs"));
    }
    #[test]
    fn mismatched_receipt_never_authorizes_output_for_another_revision() {
        let mut j = job();
        j["state"] = json!("completed");
        j["receipt"] = json!({"itemId":"item-1","revision":6,"hash":"a".repeat(64)});
        assert!(
            !NativeWorkJob::parse(&j, Some("item-1"))
                .unwrap()
                .verified_output
        );
    }
    #[test]
    fn uncertain_or_remote_failure_never_retries() {
        for field in ["uncertainOutcome", "remote"] {
            let mut j = job();
            j[field] = json!(true);
            assert!(!NativeWorkJob::parse(&j, None).unwrap().can_retry());
        }
        assert!(NativeWorkJob::parse(&job(), None).unwrap().can_retry());
    }
    #[test]
    fn unknown_action_is_sticky_and_close_reports_real_pending() {
        let (h, e) = channel("g".into());
        let mut p = WorkJobsPanel::new(h, Some("item-1".into()));
        p.jobs.push(NativeWorkJob::parse(&job(), None).unwrap());
        p.action("job-1", "retry");
        assert_eq!(p.close_state().pending, 1);
        p.begin_close();
        let c = e.try_recv().unwrap();
        e.complete(c.ticket, Err(WorkServiceError::Unknown))
            .unwrap();
        p.poll();
        assert_eq!(
            p.close_state(),
            WorkAuxCloseState {
                pending: 0,
                unknown: true,
                dirty: false
            }
        );
        p.action("job-1", "retry");
        assert!(e.try_recv().is_none());
    }
    #[test]
    fn invalidation_gap_resyncs_after_receipt_and_never_replays_action() {
        let (h, e) = channel("g".into());
        let mut p = WorkJobsPanel::new(h, Some("item-1".into()));
        p.refresh();
        let c = e.try_recv().unwrap();
        e.invalidate("41".into());
        p.poll();
        assert!(e.try_recv().is_none());
        e.complete(c.ticket, Ok(json!({"jobs":[job()]}))).unwrap();
        p.poll();
        assert!(matches!(
            e.try_recv().unwrap().request,
            WorkRequest::JobsCommand(WorkJobCommand::Jobs { .. })
        ));
        assert_eq!(p.jobs.len(), 1);
    }
    #[test]
    fn chunked_job_snapshot_checks_digest_and_owner_before_acceptance() {
        let (h, e) = channel("g".into());
        let mut p = WorkJobsPanel::new(h, Some("item-1".into()));
        p.refresh();
        let c = e.try_recv().unwrap();
        let text = json!({"jobs":[job()]}).to_string();
        e.complete(
            c.ticket,
            Ok(json!({"handle":"snap","totalBytes":text.len(),"sha256":"a".repeat(64)})),
        )
        .unwrap();
        p.poll();
        let c = e.try_recv().unwrap();
        e.complete(c.ticket, Ok(json!({"text":text,"nextCursor":null})))
            .unwrap();
        p.poll();
        assert!(p.jobs.is_empty());
        assert!(!p.close_state().unknown);
        assert_eq!(p.close_state().pending, 0);
    }
    #[test]
    fn valid_chunked_job_snapshot_materializes_without_losing_identity() {
        let (h, e) = channel("g".into());
        let mut p = WorkJobsPanel::new(h, Some("item-1".into()));
        p.refresh();
        let c = e.try_recv().unwrap();
        let text = json!({"jobs":[job()]}).to_string();
        let split = 10;
        e.complete(c.ticket,Ok(json!({"handle":"snap","totalBytes":text.len(),"sha256":format!("{:x}",Sha256::digest(text.as_bytes()))}))).unwrap();
        p.poll();
        let c = e.try_recv().unwrap();
        e.complete(
            c.ticket,
            Ok(json!({"text":&text[..split],"nextCursor":split})),
        )
        .unwrap();
        p.poll();
        assert_eq!(p.close_state().pending, 1);
        assert!(p.jobs.is_empty());
        let c = e.try_recv().unwrap();
        e.complete(
            c.ticket,
            Ok(json!({"text":&text[split..],"nextCursor":null})),
        )
        .unwrap();
        p.poll();
        assert_eq!(p.jobs.len(), 1);
        assert_eq!(p.jobs[0].id, "job-1");
        assert_eq!(p.jobs[0].revision, 7);
        assert_eq!(p.close_state().pending, 0);
    }
    #[test]
    fn foreign_job_receipt_cannot_replace_owned_list() {
        let (h, e) = channel("g".into());
        let mut p = WorkJobsPanel::new(h, Some("other-item".into()));
        p.refresh();
        let c = e.try_recv().unwrap();
        e.complete(c.ticket, Ok(json!({"jobs":[job()]}))).unwrap();
        p.poll();
        assert!(p.jobs.is_empty());
    }
}

#[cfg(test)]
mod action_owner_tests {
    use super::*;
    use crate::work_service::channel;
    use ::core::prelude::v1::test;
    use serde_json::json;
    #[test]
    fn cancel_receipt_for_another_job_is_unknown() {
        let (h, e) = channel("g".into());
        let mut p = WorkJobsPanel::new(h, Some("item-1".into()));
        let j = json!({"id":"job-1","itemId":"item-1","revision":7,"state":"running","progress":0,"kind":"export","format":"png","remote":false});
        p.jobs.push(NativeWorkJob::parse(&j, None).unwrap());
        p.action("job-1", "cancel");
        let c = e.try_recv().unwrap();
        let mut wrong = j.clone();
        wrong["id"] = json!("job-other");
        e.complete(c.ticket, Ok(wrong)).unwrap();
        p.poll();
        assert!(p.close_state().unknown);
        assert!(e.try_recv().is_none());
    }
    #[test]
    fn retry_receipt_must_keep_original_frozen_revision() {
        let (h, e) = channel("g".into());
        let mut p = WorkJobsPanel::new(h, Some("item-1".into()));
        let j = json!({"id":"job-1","itemId":"item-1","revision":7,"state":"failed","progress":0,"kind":"export","format":"png","remote":false});
        p.jobs.push(NativeWorkJob::parse(&j, None).unwrap());
        p.action("job-1", "retry");
        let c = e.try_recv().unwrap();
        let mut wrong = j.clone();
        wrong["id"] = json!("job-retry");
        wrong["retryOf"] = json!("job-1");
        wrong["revision"] = json!(6);
        e.complete(c.ticket, Ok(wrong)).unwrap();
        p.poll();
        assert!(p.close_state().unknown);
        assert!(e.try_recv().is_none());
    }
}

#[cfg(test)]
mod warning_tests {
    use super::*;
    use ::core::prelude::v1::test;
    use serde_json::json;
    #[test]
    fn output_warning_metadata_is_bounded_before_native_projection() {
        let j = json!({"id":"job-1","itemId":"item-1","revision":7,"state":"failed","progress":0,"kind":"export","format":"png","remote":false,"receipt":{"warnings":vec!["Warning";101]}});
        assert!(NativeWorkJob::parse(&j, None).is_err());
    }
}

#[cfg(test)]
mod resume_tests {
    use super::*;
    use crate::work_service::channel;
    use ::core::prelude::v1::test;
    use serde_json::json;
    #[test]
    fn resume_never_drops_pending_or_unknown_and_never_replays() {
        let (h, e) = channel("g".into());
        let mut p = WorkJobsPanel::new(h, None);
        p.refresh();
        let c = e.try_recv().unwrap();
        p.begin_close();
        assert!(!p.resume_close());
        assert_eq!(p.close_state().pending, 1);
        e.complete(c.ticket, Ok(json!({"jobs":[]}))).unwrap();
        p.poll();
        assert!(p.resume_close());
        assert_eq!(p.close_state().pending, 0);
        assert!(e.try_recv().is_none());
        p.requests.unknown = true;
        p.begin_close();
        assert!(!p.resume_close());
        assert!(p.close_state().unknown);
        assert!(e.try_recv().is_none());
    }
}
