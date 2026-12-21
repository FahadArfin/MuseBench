//! Native export admission over the existing Work sole writer. No filesystem
//! paths, second job queue, page dispatch or output-publishing authority lives here.
#[cfg(test)]
use ::core::prelude::v1::test;
use crate::work_jobs::{identity, WorkAuxCloseState, WorkAuxRequests};
use crate::work_service::WorkServiceHandle;
use gpui_kit::{
    component::{button::Button, Disableable},
    *,
};
use musebench_core::work_protocol::{
    WorkDocumentRead, WorkExportFormat, WorkJobCommand, WorkRequest,
};
use serde_json::{json, Value};

const MAX_SAFE_REVISION: u64 = 9_007_199_254_740_991;

// Mirrors the existing source studio's finite family formats. Source runtime
// capabilities still decide availability; this list never grants an encoder.
fn formats_for(kind: &str) -> &'static [&'static str] {
    match kind {
        "design" | "image" => &["png", "jpeg", "webp", "pdf", "json"],
        "slides" => &["pptx", "pdf", "json"],
        "document" => &["docx", "pdf", "json"],
        "video" => &["mp4", "srt", "vtt", "json"],
        "motion" => &["mp4", "gif", "json"],
        _ => &[],
    }
}
fn export_format(format: &str) -> Option<WorkExportFormat> {
    Some(match format {
        "png" => WorkExportFormat::Png,
        "jpeg" => WorkExportFormat::Jpeg,
        "webp" => WorkExportFormat::Webp,
        "pdf" => WorkExportFormat::Pdf,
        "json" => WorkExportFormat::Json,
        "pptx" => WorkExportFormat::Pptx,
        "docx" => WorkExportFormat::Docx,
        "mp4" => WorkExportFormat::Mp4,
        "gif" => WorkExportFormat::Gif,
        "srt" => WorkExportFormat::Srt,
        "vtt" => WorkExportFormat::Vtt,
        _ => return None,
    })
}
fn label_for(format: &str) -> &'static str {
    match format {
        "png" => "PNG image",
        "jpeg" => "JPEG image",
        "webp" => "WebP image",
        "pdf" => "PDF",
        "json" => "Editable project JSON",
        "pptx" => "Editable PowerPoint",
        "docx" => "Editable Word",
        "mp4" => "MP4 video",
        "gif" => "Animated GIF",
        "srt" => "SRT subtitles",
        "vtt" => "WebVTT subtitles",
        _ => "Unavailable format",
    }
}
// Deliberately finite presets. The existing source validators also check these
// settings against the current saved document before freezing a render snapshot.
fn settings_for(kind: &str, format: &str) -> Value {
    match (kind, format) {
        ("design" | "image", "png" | "webp") => json!({"transparent":true}),
        ("design" | "image", "jpeg") => json!({"background":"#ffffff"}),
        ("video", "mp4") => {
            json!({"resolution":720,"fps":24,"quality":"balanced","burnCaptions":true})
        }
        ("motion", "mp4") => json!({"fps":24}),
        ("motion", "gif") => json!({"fps":15}),
        _ => json!({}),
    }
}
fn settings_label(kind: &str, format: &str) -> &'static str {
    match (kind, format) {
        ("design" | "image", "png" | "webp") => {
            "Original canvas dimensions; transparency preserved."
        }
        ("design" | "image", "jpeg") => "Original canvas dimensions; white background.",
        ("video", "mp4") => {
            "720p, 24 fps, balanced quality; source aspect ratio, full timeline, captions included."
        }
        ("motion", "mp4") => "24 fps; source motion duration and bounded source dimensions.",
        ("motion", "gif") => "15 fps; source motion duration and bounded GIF dimensions.",
        _ => "All saved pages or source content, using the source writer's format defaults.",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SavedExportSource {
    item_id: String,
    kind: String,
    revision: u64,
}
impl SavedExportSource {
    fn parse(value: &Value, item_id: &str) -> Result<Self, &'static str> {
        let document = value.get("document").unwrap_or(value);
        let kind = document["kind"]
            .as_str()
            .filter(|kind| !formats_for(kind).is_empty())
            .ok_or("Unsupported saved export source")?;
        let revision = document["revision"]
            .as_u64()
            .filter(|revision| *revision <= MAX_SAFE_REVISION)
            .ok_or("Invalid saved export revision")?;
        if document["version"] != 2 || document["id"].as_str() != Some(item_id) {
            return Err("Export source belongs to another item or version");
        }
        Ok(Self {
            item_id: item_id.into(),
            kind: kind.into(),
            revision,
        })
    }
}
#[derive(Clone, Debug)]
struct ExportChoice {
    format: String,
    available: bool,
    reason: String,
    warnings: Vec<String>,
}
fn bounded_text(value: &Value, maximum: usize) -> Option<String> {
    value
        .as_str()
        .filter(|text| {
            text.encode_utf16().count() <= maximum && !text.chars().any(char::is_control)
        })
        .map(str::to_owned)
}
fn choices_for(
    value: &Value,
    source: &SavedExportSource,
) -> Result<Vec<ExportChoice>, &'static str> {
    if value["externalSave"] != false || value["destination"] != "managed-private" {
        return Err("Exports require the retained managed-output owner");
    }
    let expected = formats_for(&source.kind);
    let rows = value["formats"]
        .as_array()
        .filter(|rows| rows.len() == expected.len())
        .ok_or("Incomplete export capabilities")?;
    let mut choices = Vec::new();
    for row in rows {
        let format = row["format"]
            .as_str()
            .filter(|format| expected.contains(format))
            .ok_or("Unexpected export format")?;
        if choices
            .iter()
            .any(|choice: &ExportChoice| choice.format == format)
        {
            return Err("Duplicate export capability");
        }
        let available = row["available"]
            .as_bool()
            .ok_or("Invalid export availability")?;
        let reason = if row["reason"].is_null() {
            String::new()
        } else {
            bounded_text(&row["reason"], 1000).ok_or("Invalid export capability reason")?
        };
        let warnings = if row["warnings"].is_null() {
            vec![]
        } else {
            row["warnings"]
                .as_array()
                .filter(|rows| rows.len() <= 100)
                .ok_or("Invalid export warnings")?
                .iter()
                .map(|warning| bounded_text(warning, 1000).ok_or("Invalid export warning"))
                .collect::<Result<Vec<_>, _>>()?
        };
        choices.push(ExportChoice {
            format: format.into(),
            available,
            reason,
            warnings,
        });
    }
    Ok(choices)
}
#[derive(Clone, Debug)]
struct ExportTarget {
    source: SavedExportSource,
    format: String,
}
#[derive(Clone, Debug)]
struct ExportJob {
    id: String,
    item_id: String,
    revision: u64,
    format: String,
    state: String,
}
impl ExportJob {
    fn parse(value: &Value, target: &ExportTarget) -> Result<Self, &'static str> {
        let id = identity(&value["id"])?;
        let state = value["state"]
            .as_str()
            .filter(|state| {
                [
                    "queued",
                    "running",
                    "cancelling",
                    "completed",
                    "failed",
                    "cancelled",
                    "interrupted",
                ]
                .contains(state)
            })
            .ok_or("Invalid export job state")?;
        if value["itemId"].as_str() != Some(target.source.item_id.as_str())
            || value["revision"].as_u64() != Some(target.source.revision)
            || value["kind"] != "export"
            || value["format"].as_str() != Some(target.format.as_str())
            || value["uncertainOutcome"] == true
        {
            return Err("Export job does not match the admitted item, revision and format");
        }
        Ok(Self {
            id,
            item_id: target.source.item_id.clone(),
            revision: target.source.revision,
            format: target.format.clone(),
            state: state.into(),
        })
    }
    fn can_cancel(&self) -> bool {
        matches!(self.state.as_str(), "queued" | "running")
    }
    fn target(&self) -> ExportTarget {
        ExportTarget {
            source: SavedExportSource {
                item_id: self.item_id.clone(),
                kind: String::new(),
                revision: self.revision,
            },
            format: self.format.clone(),
        }
    }
}
enum ExportPhase {
    Idle,
    Snapshot,
    Capabilities,
    Preflight(ExportTarget),
    Creating(ExportTarget),
    Cancelling(ExportJob),
}

/// Own one persistent mailbox. Known rejections require explicit user refresh;
/// admitted mutations always drain and unknown receipts never authorize replay.
pub struct WorkExportPanel {
    requests: WorkAuxRequests,
    item_id: String,
    source: Option<SavedExportSource>,
    choices: Vec<ExportChoice>,
    selected: Option<String>,
    phase: ExportPhase,
    last_job: Option<ExportJob>,
    started: bool,
    golden_refreshes: u8,
    status: String,
}
impl WorkExportPanel {
    pub fn new(service: WorkServiceHandle, item_id: String) -> Self {
        Self {
            requests: WorkAuxRequests::new(service),
            item_id,
            source: None,
            choices: vec![],
            selected: None,
            phase: ExportPhase::Idle,
            last_job: None,
            started: false,
            golden_refreshes: 0,
            status: "Read the saved project to choose an export format.".into(),
        }
    }
    fn clear_source(&mut self) {
        self.source = None;
        self.choices.clear();
        self.selected = None;
    }
    fn can_request(&self) -> bool {
        !self.requests.pending() && !self.requests.closing && !self.requests.unknown
    }
    fn source_read(&self) -> WorkRequest {
        WorkRequest::DocumentRead(WorkDocumentRead {
            item_id: self.item_id.clone(),
            revision: None,
            inline_budget: Some(128 * 1024),
        })
    }
    pub fn refresh(&mut self) {
        if !self.can_request() {
            return;
        }
        self.clear_source();
        self.requests.invalidated = false;
        match self
            .requests
            .submit(self.source_read(), "export-snapshot", false)
        {
            Ok(()) => {
                self.phase = ExportPhase::Snapshot;
                self.status = "Reading the saved project…".into();
            }
            Err(error) => self.status = error.to_string(),
        }
    }
    fn select_format(&mut self, format: &str) {
        if !self.can_request() || self.requests.invalidated {
            return;
        }
        if self
            .choices
            .iter()
            .any(|choice| choice.available && choice.format == format)
        {
            self.selected = Some(format.into());
        }
    }
    fn can_export(&self) -> bool {
        self.can_request()
            && !self.requests.invalidated
            && self.source.is_some()
            && self
                .choices
                .iter()
                .any(|choice| choice.available && Some(&choice.format) == self.selected.as_ref())
    }
    fn start_export(&mut self) {
        if !self.can_export() {
            return;
        }
        let target = ExportTarget {
            source: self.source.as_ref().expect("checked saved source").clone(),
            format: self
                .selected
                .as_ref()
                .expect("checked export choice")
                .clone(),
        };
        match self
            .requests
            .submit(self.source_read(), "export-preflight", false)
        {
            Ok(()) => {
                self.phase = ExportPhase::Preflight(target);
                self.status = "Checking the saved revision before export…".into();
            }
            Err(error) => self.status = error.to_string(),
        }
    }
    // Fixed fixture driver invokes the same format/preflight/create path as the buttons.
    pub(crate) fn golden_start(&mut self, format: &str) -> Result<bool, &'static str> {
        if self.requests.closing || self.requests.unknown {return Err("Export owner unavailable");}
        if !self.started {self.started=true;self.refresh();return Ok(false);}
        if self.requests.pending() {return Ok(false);}
        if self.requests.invalidated {
            // A readiness or unrelated Work change can race the initial
            // read-only snapshot. Permit one fresh observation before any
            // export admission; never replay a preflight or mutation.
            if self.golden_refreshes==0 {self.golden_refreshes=1;self.refresh();if self.requests.pending(){return Ok(false);}}
            return Err("Export source invalidated");
        }
        if self.source.is_none() {return Err(match self.status.as_str(){
            "Unsupported saved export source"=>"Export source kind invalid",
            "Invalid saved export revision"=>"Export source revision invalid",
            "Export source belongs to another item or version"=>"Export source identity invalid",
            _=>"Export source read failed",
        });}
        if !self.choices.iter().any(|c|c.format==format && c.available) {return Err("Golden Office format unavailable");}
        self.select_format(format);self.start_export();
        if matches!(self.phase,ExportPhase::Preflight(_)){Ok(true)}else{Err("Export preflight was not admitted")}
    }
    pub(crate) fn golden_job(&self, format:&str) -> Result<Option<(String,u64)>, &'static str> {
        if self.requests.unknown {return Err("Export outcome unknown");}
        if let Some(job)=&self.last_job {if job.format!=format || job.item_id!=self.item_id{return Err("Foreign export job");}return Ok(Some((job.id.clone(),job.revision)));}
        if self.requests.pending(){Ok(None)}else{Err("Export job was not confirmed")}
    }
    fn cancel_last_export(&mut self) {
        if !self.can_request() {
            return;
        }
        let Some(job) = self
            .last_job
            .as_ref()
            .filter(|job| job.can_cancel())
            .cloned()
        else {
            return;
        };
        let request = WorkRequest::JobsCommand(WorkJobCommand::CancelJob {
            item_id: job.item_id.clone(),
            job_id: job.id.clone(),
        });
        match self.requests.submit(request, "export-cancel", true) {
            Ok(()) => {
                self.phase = ExportPhase::Cancelling(job);
                self.status = "Waiting for the export cancellation receipt…".into();
            }
            Err(error) => self.status = error.to_string(),
        }
    }
    pub fn poll(&mut self) -> bool {
        let result = self.requests.poll();
        let stale = self.requests.invalidated && self.source.is_some();
        if stale {
            self.clear_source();
            self.status =
                "The saved project changed. Refresh exports before starting another export.".into();
        }
        let Some(result) = result else {
            return stale;
        };
        let phase = std::mem::replace(&mut self.phase, ExportPhase::Idle);
        let value = match result {
            Ok(value) => value,
            Err(error) => {
                self.clear_source();
                self.status = format!("{error} Refresh exports before taking another action.");
                return true;
            }
        };
        match phase {
            ExportPhase::Snapshot | ExportPhase::Capabilities | ExportPhase::Preflight(_)
                if self.requests.closing || self.requests.invalidated =>
            {
                self.clear_source();
                self.status =
                    "Export was not started. Reopen or refresh the saved project before exporting."
                        .into();
            }
            ExportPhase::Snapshot => match SavedExportSource::parse(&value, &self.item_id) {
                Ok(source) => {
                    let request = WorkRequest::JobsCommand(WorkJobCommand::ExportCapabilities {
                        item_id: self.item_id.clone(),
                    });
                    match self.requests.submit(request, "export-capabilities", false) {
                        Ok(()) => {
                            self.source = Some(source);
                            self.phase = ExportPhase::Capabilities;
                            self.status = "Checking available export formats…".into();
                        }
                        Err(error) => {
                            self.clear_source();
                            self.status = error.to_string();
                        }
                    }
                }
                Err(error) => {
                    self.clear_source();
                    self.status = error.into();
                }
            },
            ExportPhase::Capabilities => {
                let parsed = self
                    .source
                    .as_ref()
                    .ok_or("Saved export source is unavailable")
                    .and_then(|source| choices_for(&value, source));
                match parsed {
                    Ok(choices) => {
                        self.selected = choices
                            .iter()
                            .find(|choice| choice.available)
                            .map(|choice| choice.format.clone());
                        self.choices = choices;
                        self.status = "Choose an available format for the saved revision.".into();
                    }
                    Err(error) => {
                        self.clear_source();
                        self.status = error.into();
                    }
                }
            }
            ExportPhase::Preflight(target) => {
                let current = SavedExportSource::parse(&value, &self.item_id);
                if current.as_ref() != Ok(&target.source)
                    || self.source.as_ref() != Some(&target.source)
                    || !self.can_export()
                {
                    self.clear_source();
                    self.status =
                        "The saved revision changed. Refresh exports before exporting.".into();
                } else if let Some(format) = export_format(&target.format) {
                    let request = WorkRequest::JobsCommand(WorkJobCommand::Export {
                        item_id: target.source.item_id.clone(),
                        revision: target.source.revision,
                        format,
                        settings: Some(settings_for(&target.source.kind, &target.format)),
                    });
                    match self.requests.submit(request, "export-create", true) {
                        Ok(()) => {
                            self.phase = ExportPhase::Creating(target);
                            self.status = "Starting the export job…".into();
                        }
                        Err(error) => self.status = error.to_string(),
                    }
                }
            }
            ExportPhase::Creating(target) => {
                self.clear_source();
                let job = ExportJob::parse(&value["job"], &target);
                if value["externalSave"] == false
                    && value["destination"] == "managed-private"
                    && job.is_ok()
                {
                    self.last_job = job.ok();
                    self.status = "Export job created. Open Jobs to follow progress and save the verified output.".into();
                } else {
                    self.requests.malformed_receipt();
                    self.status =
                        "Export status could not be confirmed. Check Jobs before trying again."
                            .into();
                }
            }
            ExportPhase::Cancelling(target) => match ExportJob::parse(&value, &target.target()) {
                Ok(job) if job.id == target.id => {
                    self.last_job = Some(job);
                    self.status = "Cancellation receipt received. Open Jobs to inspect the persisted outcome.".into();
                }
                _ => {
                    self.requests.malformed_receipt();
                    self.status =
                        "Export cancellation outcome unknown. Do not replay cancellation.".into();
                }
            },
            ExportPhase::Idle => {
                self.status =
                    "Unexpected export observation. Refresh exports before continuing.".into();
                self.clear_source();
            }
        }
        true
    }
    pub fn close_state(&self) -> WorkAuxCloseState {
        self.requests.close_state()
    }
    pub fn begin_close(&mut self) {
        self.requests.begin_close();
    }
    pub fn resume_close(&mut self) -> bool {
        self.requests.resume_close()
    }
    pub fn snapshot(&self) -> Value {
        json!({"savedRevision":self.source.as_ref().map(|source|source.revision),"format":self.selected,"pending":self.requests.pending(),"unknown":self.requests.unknown,"closing":self.requests.closing,"stale":self.requests.invalidated})
    }
    #[inline(never)]
    fn format_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.choices
            .iter()
            .map(|choice| {
                let format = choice.format.clone();
                let selected = self.selected.as_ref() == Some(&choice.format);
                let mut row = div().flex().flex_col().gap_1().child(
                    Button::new(SharedString::from(format!(
                        "work.export.format.{}",
                        choice.format
                    )))
                    .label(format!(
                        "{}{}",
                        if selected { "Selected: " } else { "" },
                        label_for(&choice.format)
                    ))
                    .disabled(!choice.available || !self.can_request() || self.requests.invalidated)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_format(&format);
                        cx.notify();
                    })),
                );
                if !choice.available {
                    row = row.child(if choice.reason.is_empty() {
                        "This format is currently unavailable.".into()
                    } else {
                        choice.reason.clone()
                    });
                }
                for warning in &choice.warnings {
                    row = row.child(warning.clone());
                }
                row.into_any_element()
            })
            .collect()
    }
}
impl Render for WorkExportPanel {
    #[inline(never)]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.started {
            self.started = true;
            self.refresh();
        }
        let saved = self
            .source
            .as_ref()
            .map(|source| {
                format!(
                    "Saved {} project · revision {}",
                    source.kind, source.revision
                )
            })
            .unwrap_or_else(|| "No current saved export snapshot.".into());
        let preset = self
            .source
            .as_ref()
            .zip(self.selected.as_ref())
            .map(|(source, format)| settings_label(&source.kind, format))
            .unwrap_or("");
        let rows = self.format_rows(cx);
        div().id("work.export.panel").role(Role::Group).aria_label("Export Work project").size_full().flex().flex_col().gap_2().p_4().overflow_y_scroll()
            .child("Export Work project")
            .child(saved)
            .child("Export uses the last saved revision. Save your changes in the Editor before exporting.")
            .child(self.status.clone())
            .child(Button::new("work.export.refresh").label("Refresh saved project").disabled(!self.can_request()).on_click(cx.listener(|this,_,_,cx| { this.refresh();cx.notify(); })))
            .children(rows)
            .child(preset)
            .child(Button::new("work.export.start").label("Start export of saved revision").disabled(!self.can_export()).on_click(cx.listener(|this,_,_,cx| { this.start_export();cx.notify(); })))
            .child(Button::new("work.export.cancel").label("Cancel this export").disabled(!self.can_request() || !self.last_job.as_ref().is_some_and(ExportJob::can_cancel)).on_click(cx.listener(|this,_,_,cx| { this.cancel_last_export();cx.notify(); })))
            .child("Open Jobs to follow export progress and save completed files.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work_service::{channel, WorkServiceEndpoint, WorkServiceError};
    use ::core::prelude::v1::test;
    use serde_json::json;

    // Independent finite source contract oracle. No format or setting expectation
    // is computed by the production mapping being tested.
    const CASES: &[(&str, &str, &str)] = &[
        ("design", "png", r##"{"transparent":true}"##),
        ("design", "jpeg", r##"{"background":"#ffffff"}"##),
        ("design", "webp", r##"{"transparent":true}"##),
        ("design", "pdf", "{}"),
        ("design", "json", "{}"),
        ("image", "png", r##"{"transparent":true}"##),
        ("image", "jpeg", r##"{"background":"#ffffff"}"##),
        ("image", "webp", r##"{"transparent":true}"##),
        ("image", "pdf", "{}"),
        ("image", "json", "{}"),
        ("slides", "pptx", "{}"),
        ("slides", "pdf", "{}"),
        ("slides", "json", "{}"),
        ("document", "docx", "{}"),
        ("document", "pdf", "{}"),
        ("document", "json", "{}"),
        (
            "video",
            "mp4",
            r##"{"resolution":720,"fps":24,"quality":"balanced","burnCaptions":true}"##,
        ),
        ("video", "srt", "{}"),
        ("video", "vtt", "{}"),
        ("video", "json", "{}"),
        ("motion", "mp4", r##"{"fps":24}"##),
        ("motion", "gif", r##"{"fps":15}"##),
        ("motion", "json", "{}"),
    ];
    fn expected_formats(kind: &str) -> Vec<&'static str> {
        CASES
            .iter()
            .filter(|row| row.0 == kind)
            .map(|row| row.1)
            .collect()
    }
    fn source(kind: &str, revision: u64) -> Value {
        json!({"document":{"version":2,"id":"item-1","kind":kind,"revision":revision}})
    }
    fn capabilities(kind: &str) -> Value {
        json!({"externalSave":false,"destination":"managed-private","formats":expected_formats(kind).iter().map(|f|json!({"format":f,"label":f.to_uppercase(),"available":true})).collect::<Vec<_>>()})
    }
    fn ready(kind: &str) -> (WorkExportPanel, WorkServiceEndpoint) {
        let (handle, endpoint) = channel("export-generation".into());
        let mut panel = WorkExportPanel::new(handle, "item-1".into());
        panel.refresh();
        let command = endpoint.try_recv().unwrap();
        assert!(
            matches!(&command.request, WorkRequest::DocumentRead(read) if read.item_id=="item-1"&&read.revision.is_none())
        );
        endpoint
            .complete(command.ticket, Ok(source(kind, 7)))
            .unwrap();
        panel.poll();
        let command = endpoint.try_recv().unwrap();
        assert!(
            matches!(&command.request, WorkRequest::JobsCommand(WorkJobCommand::ExportCapabilities{item_id}) if item_id=="item-1")
        );
        endpoint
            .complete(command.ticket, Ok(capabilities(kind)))
            .unwrap();
        panel.poll();
        assert_eq!(panel.source.as_ref().unwrap().revision, 7);
        assert!(!panel.requests.pending());
        (panel, endpoint)
    }
    fn admit(
        panel: &mut WorkExportPanel,
        endpoint: &WorkServiceEndpoint,
        kind: &str,
        format: &str,
    ) {
        panel.select_format(format);
        panel.start_export();
        let preflight = endpoint.try_recv().unwrap();
        assert!(
            matches!(&preflight.request, WorkRequest::DocumentRead(read) if read.item_id=="item-1"&&read.revision.is_none())
        );
        endpoint
            .complete(preflight.ticket, Ok(source(kind, 7)))
            .unwrap();
        panel.poll();
    }
    fn job(format: &str) -> Value {
        json!({"id":"job-1","itemId":"item-1","revision":7,"kind":"export","format":format,"state":"queued"})
    }
    fn created(format: &str) -> Value {
        json!({"job":job(format),"externalSave":false,"destination":"managed-private"})
    }
    #[test]
    fn native_export_all_six_kinds_use_finite_source_formats_and_saved_revision() {
        for kind in ["design", "image", "slides", "document", "video", "motion"] {
            assert_eq!(formats_for(kind), expected_formats(kind));
            for (_, format, expected_settings) in CASES.iter().filter(|row| row.0 == kind) {
                let (mut panel, endpoint) = ready(kind);
                admit(&mut panel, &endpoint, kind, format);
                let command = endpoint.try_recv().unwrap();
                match command.request {
                    WorkRequest::JobsCommand(WorkJobCommand::Export {
                        item_id,
                        revision,
                        format: actual,
                        settings,
                    }) => {
                        assert_eq!(item_id, "item-1");
                        assert_eq!(revision, 7);
                        assert_eq!(serde_json::to_value(actual).unwrap(), *format);
                        assert_eq!(
                            settings,
                            Some(serde_json::from_str::<Value>(expected_settings).unwrap())
                        );
                        assert!(!settings.unwrap().to_string().contains("path"));
                    }
                    other => panic!("Expected normal source export, got {other:?}"),
                }
                endpoint
                    .complete(command.ticket, Ok(created(format)))
                    .unwrap();
                panel.poll();
                assert_eq!(panel.last_job.as_ref().unwrap().id, "job-1");
                assert!(!panel.close_state().unknown);
                assert!(
                    endpoint.try_recv().is_none(),
                    "never replay export after a receipt"
                );
            }
        }
    }
    #[test]
    fn native_export_refuses_unavailable_foreign_and_pathlike_formats() {
        let (mut panel, endpoint) = ready("design");
        panel
            .choices
            .iter_mut()
            .for_each(|choice| choice.available = false);
        for format in ["png", "mp4", "../output.png", "C:\\output.png", "svg"] {
            panel.select_format(format);
            panel.start_export();
            assert!(endpoint.try_recv().is_none());
        }
    }
    #[test]
    fn native_export_preflight_rejects_changed_or_foreign_source_before_mutation() {
        for changed in [
            source("design", 8),
            source("image", 7),
            json!({"document":{"version":2,"id":"foreign","kind":"design","revision":7}}),
        ] {
            let (mut panel, endpoint) = ready("design");
            panel.select_format("png");
            panel.start_export();
            let command = endpoint.try_recv().unwrap();
            endpoint.complete(command.ticket, Ok(changed)).unwrap();
            panel.poll();
            assert!(endpoint.try_recv().is_none());
            assert!(panel.source.is_none());
            assert!(
                !panel.close_state().unknown,
                "known nonadmission is not an unknown mutation"
            );
        }
    }
    #[test]
    fn golden_export_refreshes_one_invalidated_read_without_replaying_mutation() {
        let (handle, endpoint) = channel("export-generation".into());
        let mut panel = WorkExportPanel::new(handle, "item-1".into());
        assert_eq!(panel.golden_start("docx"), Ok(false));
        let read = endpoint.try_recv().unwrap();
        endpoint.invalidate("1".into());
        endpoint.complete(read.ticket, Ok(source("document", 7))).unwrap();
        panel.poll();
        assert_eq!(panel.golden_start("docx"), Ok(false));
        let retry = endpoint.try_recv().unwrap();
        assert!(matches!(retry.request, WorkRequest::DocumentRead(_)));
        endpoint.invalidate("2".into());
        endpoint.complete(retry.ticket, Ok(source("document", 7))).unwrap();
        panel.poll();
        assert_eq!(panel.golden_start("docx"), Err("Export source invalidated"));
        assert!(endpoint.try_recv().is_none());
    }
    #[test]
    fn native_export_invalidation_during_snapshot_or_preflight_requires_explicit_refresh() {
        let (mut panel, endpoint) = ready("design");
        panel.select_format("png");
        panel.start_export();
        let command = endpoint.try_recv().unwrap();
        endpoint.invalidate("8".into());
        endpoint
            .complete(command.ticket, Ok(source("design", 7)))
            .unwrap();
        panel.poll();
        assert!(endpoint.try_recv().is_none());
        panel.start_export();
        assert!(endpoint.try_recv().is_none());
        panel.refresh();
        let command = endpoint.try_recv().unwrap();
        endpoint.invalidate("9".into());
        endpoint
            .complete(command.ticket, Ok(source("design", 8)))
            .unwrap();
        panel.poll();
        assert!(
            endpoint.try_recv().is_none(),
            "do not advance to capabilities after invalidated source read"
        );
    }
    #[test]
    fn native_export_close_drains_preflight_without_creating_or_replaying_a_job() {
        let (mut panel, endpoint) = ready("document");
        panel.select_format("docx");
        panel.start_export();
        panel.start_export();
        let command = endpoint.try_recv().unwrap();
        assert!(
            endpoint.try_recv().is_none(),
            "one outstanding operation per panel"
        );
        panel.begin_close();
        assert_eq!(panel.close_state().pending, 1);
        assert!(!panel.resume_close());
        endpoint
            .complete(command.ticket, Ok(source("document", 7)))
            .unwrap();
        panel.poll();
        assert_eq!(panel.close_state().pending, 0);
        assert!(endpoint.try_recv().is_none());
        assert!(panel.resume_close());
        panel.poll();
        assert!(endpoint.try_recv().is_none());
    }
    #[test]
    fn native_export_admitted_creation_drains_real_receipt_during_close() {
        let (mut panel, endpoint) = ready("slides");
        admit(&mut panel, &endpoint, "slides", "pptx");
        let command = endpoint.try_recv().unwrap();
        panel.begin_close();
        assert_eq!(panel.close_state().pending, 1);
        endpoint
            .complete(command.ticket, Ok(created("pptx")))
            .unwrap();
        panel.poll();
        assert_eq!(
            panel.close_state(),
            WorkAuxCloseState {
                pending: 0,
                unknown: false,
                dirty: false
            }
        );
        assert_eq!(panel.last_job.as_ref().unwrap().id, "job-1");
        assert!(endpoint.try_recv().is_none());
    }
    #[test]
    fn native_export_malformed_or_lost_mutation_receipt_is_sticky_unknown_without_replay() {
        let mut foreign = created("png");
        foreign["job"]["itemId"] = json!("foreign");
        let mut revision = created("png");
        revision["job"]["revision"] = json!(8);
        let mut format = created("pdf");
        format["job"]["state"] = json!("running");
        let mut external = created("png");
        external["externalSave"] = json!(true);
        for value in [
            Ok(foreign),
            Ok(revision),
            Ok(format),
            Ok(external),
            Ok(json!({"job":{"id":"fake"}})),
            Err(WorkServiceError::Unknown),
        ] {
            let (mut panel, endpoint) = ready("design");
            admit(&mut panel, &endpoint, "design", "png");
            let command = endpoint.try_recv().unwrap();
            endpoint.complete(command.ticket, value).unwrap();
            panel.poll();
            assert!(panel.close_state().unknown);
            panel.start_export();
            panel.refresh();
            panel.cancel_last_export();
            assert!(endpoint.try_recv().is_none());
            panel.begin_close();
            assert!(!panel.resume_close());
        }
    }
    #[test]
    fn native_export_known_rejection_never_automatically_retries() {
        let (mut panel, endpoint) = ready("video");
        admit(&mut panel, &endpoint, "video", "srt");
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete(command.ticket, Err(WorkServiceError::Rejected))
            .unwrap();
        panel.poll();
        assert!(!panel.close_state().unknown);
        panel.poll();
        panel.start_export();
        assert!(endpoint.try_recv().is_none());
        panel.refresh();
        assert!(endpoint.try_recv().is_some());
    }
    #[test]
    fn native_export_cancel_uses_only_the_owned_job_identity_and_validates_actual_receipt() {
        let (mut panel, endpoint) = ready("motion");
        admit(&mut panel, &endpoint, "motion", "gif");
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete(command.ticket, Ok(created("gif")))
            .unwrap();
        panel.poll();
        panel.cancel_last_export();
        let command = endpoint.try_recv().unwrap();
        assert!(
            matches!(&command.request,WorkRequest::JobsCommand(WorkJobCommand::CancelJob{item_id,job_id})if item_id=="item-1"&&job_id=="job-1")
        );
        panel.begin_close();
        assert_eq!(panel.close_state().pending, 1);
        let mut cancelled = job("gif");
        cancelled["state"] = json!("cancelled");
        endpoint.complete(command.ticket, Ok(cancelled)).unwrap();
        panel.poll();
        assert!(!panel.close_state().unknown);
        assert_eq!(panel.last_job.as_ref().unwrap().state, "cancelled");
        assert!(endpoint.try_recv().is_none());
    }
    #[test]
    fn native_export_rejects_duplicate_or_cross_kind_capability_rows() {
        let original = capabilities("design")["formats"].clone();
        let mut duplicate = original.clone();
        duplicate[1]["format"] = json!("png");
        let mut cross_kind = original.clone();
        cross_kind[0]["format"] = json!("mp4");
        let mut invalid_availability = original.clone();
        invalid_availability[0]["available"] = json!("yes");
        for formats in [duplicate, cross_kind, invalid_availability] {
            let (handle, endpoint) = channel("g".into());
            let mut panel = WorkExportPanel::new(handle, "item-1".into());
            panel.refresh();
            let command = endpoint.try_recv().unwrap();
            endpoint
                .complete(command.ticket, Ok(source("design", 7)))
                .unwrap();
            panel.poll();
            let command = endpoint.try_recv().unwrap();
            endpoint.complete(command.ticket,Ok(json!({"formats":formats,"externalSave":false,"destination":"managed-private"}))).unwrap();
            panel.poll();
            panel.select_format("png");
            panel.start_export();
            assert!(endpoint.try_recv().is_none());
        }
    }
}
