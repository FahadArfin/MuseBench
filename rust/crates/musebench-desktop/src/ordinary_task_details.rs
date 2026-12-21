use super::*;
#[path = "ordinary_runtime_status.rs"]
mod runtime_status;

#[cfg(test)]
mod tests {
    use super::{
        changed_lines_rows, comparison_rows, review_files, review_parent, OrdinaryCodeSectionPage,
        OrdinaryCodeSourceFile, Section, Target,
    };
    use serde_json::{json, Value};

    #[test]
    fn saved_review_comparison_only_uses_bounded_inline_content() {
        let file = |value| serde_json::from_value::<OrdinaryCodeSourceFile>(value).unwrap();
        let text = file(
            json!({"path":"café.txt","before":"a".repeat(2050),"after":"new","binary":false,"omitted":false}),
        );
        let rows = comparison_rows(&text);
        assert_eq!(rows.len(), 4);
        assert!(rows[0].starts_with("Before · part 1 of 3"));
        assert!(rows[3].ends_with("new"));
        let binary = file(json!({"path":"x","binary":true,"before":"not displayed"}));
        assert!(comparison_rows(&binary)[0].contains("Binary"));
        let omitted = file(json!({"path":"x","omitted":true,"after":"not displayed"}));
        assert!(comparison_rows(&omitted)[0].contains("omitted"));
        let referenced = file(
            json!({"path":"x","before":{"kind":"contentRef","bodyRef":"opaque","encoding":"utf8","bytes":100,"characters":100,"hash":"a".repeat(64)},"after":""}),
        );
        let rows = comparison_rows(&referenced);
        assert!(rows[0].contains("not loaded"));
        assert!(rows[1].contains("empty text"));
        let owner = Target {
            project_id: "p".into(),
            task_id: Some("t".into()),
        };
        let page:OrdinaryCodeSectionPage=serde_json::from_value(json!({"target":{"projectId":"p","taskId":"t"},"section":"review","revision":"r","items":[{"revision":"r","planApproved":false,"changes":[{"path":"café.txt","before":"old","after":"new"}],"check":null,"checks":[],"checkpoints":[]}],"nextCursor":null})).unwrap();
        assert_eq!(review_files(&page, &owner, Section::Review).len(), 1);
        let foreign = Target {
            project_id: "p".into(),
            task_id: Some("other".into()),
        };
        assert!(review_files(&page, &foreign, Section::Review).is_empty());
    }

    #[test]
    fn saved_hunks_preserve_disjoint_changes_and_line_endings() {
        let file: OrdinaryCodeSourceFile = serde_json::from_value(json!({
            "path":"unicode.txt",
            "before":"one\r\ncafé\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven\r\nlast",
            "after":"one\r\n漢字\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven\r\nend\n"
        }))
        .unwrap();
        let rows = changed_lines_rows(&file).unwrap();
        assert_eq!(
            rows.iter()
                .filter(|row| row.starts_with("Change group"))
                .count(),
            2
        );
        assert!(rows
            .iter()
            .any(|row| row.contains("Removed") && row.contains("café") && row.contains("CRLF")));
        assert!(rows
            .iter()
            .any(|row| row.contains("Added") && row.contains("漢字") && row.contains("CRLF")));
        assert!(rows
            .iter()
            .any(|row| row.contains("last") && row.contains("no final newline")));
        assert!(rows
            .iter()
            .any(|row| row.contains("end") && row.contains("LF")));
        let binary: OrdinaryCodeSourceFile =
            serde_json::from_value(json!({"path":"binary","binary":true,"before":"a","after":"b"}))
                .unwrap();
        assert!(changed_lines_rows(&binary).is_none());
        let large: OrdinaryCodeSourceFile =
            serde_json::from_value(json!({"path":"large","before":"a\n".repeat(1001),"after":"b"}))
                .unwrap();
        assert!(changed_lines_rows(&large).is_none());
        assert!(!comparison_rows(&large).is_empty());
    }

    #[test]
    fn connection_and_saved_session_keep_current_and_historical_facts_distinct() {
        let owner = Target {
            project_id: "p".into(),
            task_id: Some("t".into()),
        };
        let page = |section: &str, item: Value| -> OrdinaryCodeSectionPage {
            serde_json::from_value(json!({"target":{"projectId":"p","taskId":"t"},"section":section,"revision":"r","items":[item],"nextCursor":null})).unwrap()
        };
        let runtime = json!({"scope":"ordinary-code-v1","status":"unavailable","reason":"Explicit Connect is required.","permissionVerified":false,"liveVerified":false,"cleanup":"confirmed","runOptions":{},"children":{"items":[],"truncated":false}});
        let (_, rows) = Section::Runtime
            .rows(page("runtime", runtime), &owner)
            .unwrap();
        assert!(rows.iter().any(|v| v == "Current connection: unavailable"));
        assert!(rows.iter().any(|v| v == "Live connection: not verified"));
        let session = json!({"nativeSession":{"id":"synthetic","status":"needs-recovery","transport":"exec","seeded":true},"goal":null,"recentContext":null,"forkReceipts":[],"compactionReceipts":[],"inputReceipts":[],"steeringReceipts":[],"reviewContract":null,"reviewChildren":[],"executionReceipts":[{"id":"r","phase":"settled","result":"unknown","acceptance":"unknown","delivery":"not-requested"}]});
        let (_, rows) = Section::Session
            .rows(page("session", session), &owner)
            .unwrap();
        assert!(rows[0].contains("historical"));
        assert!(rows.iter().any(|v| v.contains("needs-recovery")));
        assert!(rows.iter().any(|v| v.contains("result unknown")));
    }

    #[test]
    fn saved_review_parent_is_bound_to_selected_inline_session() {
        let owner = Target {
            project_id: "project".into(),
            task_id: Some("child".into()),
        };
        let page: OrdinaryCodeSectionPage = serde_json::from_value(json!({
            "target":{"projectId":"project","taskId":"child"}, "section":"session", "revision":"r", "nextCursor":null,
            "items":[{"nativeSession":{},"goal":null,"recentContext":null,"forkReceipts":[],"compactionReceipts":[],"inputReceipts":[],"steeringReceipts":[],"reviewChildren":[],"executionReceipts":[],
                "reviewContract":{"parentTaskId":"parent","parentProjectId":"other","sourceRevision":"r","inputRevision":"r","role":"reviewer","question":"Check","budget":"standard","createdAt":"2026-01-01"}}]
        })).unwrap();
        let parent = review_parent(&page, &owner, Section::Session).unwrap();
        assert_eq!(parent.project_id, "other");
        assert_eq!(parent.task_id.as_deref(), Some("parent"));
        let foreign = Target {
            project_id: "project".into(),
            task_id: Some("different".into()),
        };
        assert!(review_parent(&page, &foreign, Section::Session).is_none());
        assert!(review_parent(&page, &owner, Section::Review).is_none());
    }

    #[test]
    fn saved_task_details_read_selected_plan_queue_and_activity() {
        let owner = Target {
            project_id: "p".into(),
            task_id: Some("t".into()),
        };
        let page = |name: &str, item: Value| -> OrdinaryCodeSectionPage {
            serde_json::from_value(json!({"target":{"projectId":"p","taskId":"t"},
                "section":name, "revision":"r", "items":[item], "nextCursor":null}))
            .unwrap()
        };
        let summary = json!({"id":"t","projectId":"p","title":"Draft","plan":"Update the palette","criteria":["Preserve café"]});
        let (_, rows) = Section::Plan
            .rows(page("summary", summary.clone()), &owner)
            .unwrap();
        assert!(rows.iter().any(|text| text.contains("Preserve café")));
        assert!(Section::Queue
            .rows(page("summary", summary), &owner)
            .is_none());
        let queue = json!({"queueEnabled":true,"queuePaused":true,"items":[]});
        let (_, rows) = Section::Queue.rows(page("queue", queue), &owner).unwrap();
        assert!(rows.iter().any(|text| text == "Queue paused"));
        let mut event = json!({"id":"e","taskId":"t","kind":"done","at":"2026-11-18","title":"Saved event","projectName":"Example"});
        let record = |event| json!({"items":[],"events":[event]});
        let (_, rows) = Section::Activity
            .rows(page("activity", record(event.clone())), &owner)
            .unwrap();
        assert!(rows.iter().any(|text| text.contains("unread")));
        event["taskId"] = json!("another");
        assert!(Section::Activity
            .rows(page("activity", record(event)), &owner)
            .is_none());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    Plan,
    Queue,
    Activity,
    Review,
    Runtime,
    Session,
}

impl Section {
    fn request(self) -> OrdinaryCodeTaskReadParamsSection {
        match self {
            Self::Plan => OrdinaryCodeTaskReadParamsSection::V0,
            Self::Queue => OrdinaryCodeTaskReadParamsSection::V2,
            Self::Activity => OrdinaryCodeTaskReadParamsSection::V3,
            Self::Review => OrdinaryCodeTaskReadParamsSection::V4,
            Self::Runtime => OrdinaryCodeTaskReadParamsSection::V1,
            Self::Session => OrdinaryCodeTaskReadParamsSection::V5,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Plan => "Plan and criteria",
            Self::Queue => "Prompt queue",
            Self::Activity => "Chat activity",
            Self::Review => "Saved review",
            Self::Runtime => "Connection status",
            Self::Session => "Saved session",
        }
    }

    fn rows(self, page: OrdinaryCodeSectionPage, owner: &Target) -> Option<(String, Vec<String>)> {
        if page.target.project_id != owner.project_id
            || page.target.task_id != owner.task_id
            || page.next_cursor.is_some()
            || page.items.len() != 1
        {
            return None;
        }
        let OrdinaryCodeData::Inline(value) = page.items.into_iter().next()? else {
            return None;
        };
        let rows = match (self, page.section, value) {
            (
                Self::Plan,
                OrdinaryCodeSection::Summary,
                OrdinaryCodeSectionValue::Summary(summary),
            ) if Some(&summary.id) == owner.task_id.as_ref()
                && summary.project_id == owner.project_id =>
            {
                plan_rows(&summary)
            }
            (Self::Queue, OrdinaryCodeSection::Queue, OrdinaryCodeSectionValue::Queue(queue)) => {
                queue_rows(&queue)
            }
            (
                Self::Activity,
                OrdinaryCodeSection::Activity,
                OrdinaryCodeSectionValue::Activity(activity),
            ) => activity_rows(&activity, owner)?,
            (
                Self::Review,
                OrdinaryCodeSection::Review,
                OrdinaryCodeSectionValue::Review(review),
            ) => review_rows(&review),
            (
                Self::Runtime,
                OrdinaryCodeSection::Runtime,
                OrdinaryCodeSectionValue::Runtime(runtime),
            ) => runtime_rows(&runtime),
            (
                Self::Session,
                OrdinaryCodeSection::Session,
                OrdinaryCodeSectionValue::Session(session),
            ) => session_rows(&session),
            _ => return None,
        };
        Some((page.revision, rows))
    }
}

fn text_row(label: &str, text: &OrdinaryCodeText) -> String {
    match text {
        OrdinaryCodeData::Inline(value) => format!("{label} · {value}"),
        OrdinaryCodeData::Reference(_) => format!("{label} exceeds the inline reading limit."),
    }
}

fn plan_rows(summary: &OrdinaryCodeSummarySection) -> Vec<String> {
    let mut rows = vec![summary.title.clone()];
    if let Some(request) = &summary.request {
        rows.push(text_row("Request", request));
    }
    if let Some(plan) = &summary.plan {
        rows.push(text_row("Plan", plan));
    }
    if let Some(approved) = summary.plan_approved {
        rows.push(
            if approved {
                "Plan approved"
            } else {
                "Plan awaiting approval"
            }
            .into(),
        );
    }
    match &summary.criteria {
        Some(OrdinaryCodeData::Inline(items)) if !items.is_empty() => {
            rows.extend(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| text_row(&format!("Criterion {}", i + 1), item)),
            );
        }
        Some(OrdinaryCodeData::Reference(_)) => {
            rows.push("The criteria exceed the inline reading limit.".into())
        }
        _ => rows.push("No saved criteria.".into()),
    }
    rows
}

fn queue_rows(queue: &OrdinaryCodeQueueSection) -> Vec<String> {
    let mut rows = Vec::new();
    if let Some(enabled) = queue.queue_enabled {
        rows.push(
            if enabled {
                "Queue enabled"
            } else {
                "Queue disabled"
            }
            .into(),
        );
    }
    if queue.queue_paused == Some(true) {
        rows.push("Queue paused".into());
    }
    if queue.queue_hold == Some(true) {
        rows.push("Queue on hold".into());
    }
    if let Some(error) = &queue.queue_error {
        rows.push(text_row("Saved error", error));
    }
    match &queue.items {
        OrdinaryCodeData::Reference(_) => {
            rows.push("The queue exceeds the inline reading limit.".into())
        }
        OrdinaryCodeData::Inline(items) if items.is_empty() => {
            rows.push("No queued prompts.".into())
        }
        OrdinaryCodeData::Inline(items) => {
            for (index, item) in items.iter().enumerate() {
                let mut label = format!("Prompt {} · {}", index + 1, item.mode);
                if let Some(delivery) = &item.delivery {
                    label.push_str(&format!(" · {delivery}"));
                }
                rows.push(text_row(&label, &item.text));
                if let Some(workflow) = &item.workflow {
                    rows.push(format!(
                        "Workflow · {} · {}",
                        workflow.title, workflow.phase
                    ));
                }
            }
        }
    }
    rows
}

fn activity_rows(activity: &OrdinaryCodeActivitySection, owner: &Target) -> Option<Vec<String>> {
    let mut rows = Vec::new();
    let task = owner.task_id.as_ref()?;
    match &activity.items {
        OrdinaryCodeData::Reference(_) => {
            rows.push("Work activity exceeds the inline reading limit.".into())
        }
        OrdinaryCodeData::Inline(items) => {
            for item in items {
                if &item.task_id != task || item.project_id != owner.project_id {
                    return None;
                }
                rows.push(format!("{} · {} · {}", item.title, item.kind, item.label));
            }
        }
    }
    match &activity.events {
        OrdinaryCodeData::Reference(_) => {
            rows.push("Inbox activity exceeds the inline reading limit.".into())
        }
        OrdinaryCodeData::Inline(events) => {
            for event in events {
                if &event.task_id != task {
                    return None;
                }
                rows.push(format!(
                    "{} · {} · {} · {}",
                    event.at,
                    event.title,
                    event.kind,
                    if event.read_at.is_some() {
                        "read"
                    } else {
                        "unread"
                    }
                ));
            }
        }
    }
    if rows.is_empty() {
        rows.push("No activity recorded for this chat.".into());
    }
    Some(rows)
}

// Current owner observations and saved receipts describe different times.
// Neither is proof that an external process was launched by this view.
fn runtime_rows(runtime: &OrdinaryCodeRuntimeSection) -> Vec<String> {
    let mut rows = vec![format!(
        "Current connection: {}",
        runtime
            .status
            .as_deref()
            .map(review_label)
            .unwrap_or_else(|| "not reported".into())
    )];
    if let Some(reason) = &runtime.reason {
        rows.push(text_row("Connection detail", reason));
    }
    rows.push(format!(
        "Current permission: {}",
        match runtime.permission_verified {
            Some(true) => "verified",
            Some(false) => "not verified",
            None => "not reported",
        }
    ));
    rows.push(format!(
        "Live connection: {}",
        if runtime.live_verified {
            "verified by source"
        } else {
            "not verified"
        }
    ));
    rows.push(format!(
        "Runtime cleanup: {}",
        runtime
            .cleanup
            .as_deref()
            .map(review_label)
            .unwrap_or_else(|| "not reported".into())
    ));
    rows.push(format!(
        "Current operation: {}",
        match runtime.operation_busy {
            Some(true) => "busy",
            Some(false) => "not busy",
            None => "not reported",
        }
    ));
    rows.push(format!("Current transport: {}", if runtime.transport.is_some() { "exec" } else { "not reported" }));
    rows.extend(runtime_status::access_rows(runtime_status::AccessStatus {
        status: runtime.status.as_deref(),
        permission_verified: runtime.permission_verified,
        live_verified: runtime.live_verified,
        cleanup: runtime.cleanup.as_deref(),
        requested_full_access: runtime.full_access,
        effective_full_access: runtime.effective_full_access,
        requested_shell: runtime.shell_enabled,
        effective_shell: runtime.effective_shell_enabled,
    }));
    if let Some(reason) = &runtime.shell_unavailable_reason {
        rows.push(format!("Shell detail: {}", review_label(reason)));
    }
    for (label, value) in [
        ("Image input", runtime.images_supported),
        ("Models", runtime.models_supported),
        ("Hooks", runtime.hooks_supported),
        ("Questions", runtime.questions_supported),
        ("Steering", runtime.steering_supported),
        ("Child sessions", runtime.child_controls_supported),
        ("Session compaction", runtime.compaction_supported),
        ("Interactive mode", runtime.interactive_available),
        ("Workspace tools", runtime.workspace_tools),
    ] {
        rows.push(runtime_status::capability_row(label, value));
    }
    for (label, version) in [("SDK version", &runtime.sdk_version), ("Host version", &runtime.host_version)] {
        rows.push(format!("{label}: {}", version.as_deref().map(review_label).unwrap_or_else(|| "not reported".into())));
    }
    rows
}
fn session_rows(session: &OrdinaryCodeSessionSection) -> Vec<String> {
    let mut rows = vec![
        "Saved session details are historical and do not establish a current connection.".into(),
    ];
    let saved = &session.native_session;
    if saved.id.is_none() && saved.status.is_none() && saved.transport.is_none() {
        rows.push("No saved native session is recorded for this chat.".into());
    } else {
        rows.push(format!(
            "Saved session status: {}",
            saved
                .status
                .as_deref()
                .map(review_label)
                .unwrap_or_else(|| "not recorded".into())
        ));
        rows.push(format!(
            "Saved transport: {}",
            saved
                .transport
                .as_deref()
                .map(review_label)
                .unwrap_or_else(|| "not recorded".into())
        ));
        if let Some(seeded) = saved.seeded {
            rows.push(format!(
                "Saved session history seeded: {}",
                if seeded { "yes" } else { "no" }
            ));
        }
        if let Some(full) = saved.full_access {
            rows.push(format!(
                "Saved access request: {}",
                if full { "full access" } else { "restricted" }
            ));
        }
        if let Some(tools) = saved.workspace_tools {
            rows.push(format!(
                "Saved workspace tools: {}",
                if tools { "enabled" } else { "disabled" }
            ));
        }
    }
    if let Some(contract) = &session.review_contract {
        rows.push(format!(
            "Independent review · {}",
            review_label(&contract.role)
        ));
        rows.push(text_row("Review question", &contract.question));
        rows.push("This saved review belongs to a parent chat.".into());
    }
    match &session.execution_receipts {
        OrdinaryCodeData::Reference(_) => {
            rows.push("Saved execution receipts exceed the inline reading limit.".into())
        }
        OrdinaryCodeData::Inline(items) if items.is_empty() => {
            rows.push("No execution receipts are recorded for this chat.".into())
        }
        OrdinaryCodeData::Inline(items) => {
            for (index, receipt) in items.iter().take(100).enumerate() {
                let field = |v: &Option<String>| {
                    v.as_deref()
                        .map(review_label)
                        .unwrap_or_else(|| "not recorded".into())
                };
                rows.push(format!(
                    "Saved execution {} · phase {} · result {} · acceptance {} · delivery {}",
                    index + 1,
                    field(&receipt.phase),
                    field(&receipt.result),
                    field(&receipt.acceptance),
                    field(&receipt.delivery)
                ));
                if let Some(version) = receipt.host_version.as_deref().filter(|version|
                    version.len() <= 32 && version.split('.').count() == 3
                        && version.split('.').all(|part| !part.is_empty()
                            && part.bytes().all(|b| b.is_ascii_digit()))) {
                    rows.push(format!("Saved execution {} CLI host version · {version}", index + 1));
                }
                if let Some(reason) = &receipt.reason {
                    rows.push(format!(
                        "Saved execution {} detail · {}",
                        index + 1,
                        review_label(reason)
                    ));
                }
            }
        }
    }
    rows
}

// Only the inline fields from the already admitted review result are used.
// Missing or referenced sides remain explicitly unavailable; no path is opened.
fn comparison_rows(file: &OrdinaryCodeSourceFile) -> Vec<String> {
    if file.binary == Some(true) {
        return vec!["Binary file content is not available for text comparison.".into()];
    }
    if file.omitted == Some(true) {
        return vec![
            "The saved review omitted file content; no complete comparison is available.".into(),
        ];
    }
    let mut rows = Vec::new();
    if file.approximate == Some(true) {
        rows.push("This saved comparison is marked approximate.".into());
    }
    for (label, side) in [("Before", &file.before), ("After", &file.after)] {
        match side {
            None => rows.push(format!("{label}: not included in this saved review.")),
            Some(OrdinaryCodeData::Reference(_)) => rows.push(format!(
                "{label}: content exceeds the inline limit and is not loaded here."
            )),
            Some(OrdinaryCodeData::Inline(text)) if text.is_empty() => {
                rows.push(format!("{label}: empty text."))
            }
            Some(OrdinaryCodeData::Inline(text)) => {
                let chunks = accessible_message_chunks(text);
                let total = chunks.len();
                for (index, chunk) in chunks.into_iter().enumerate() {
                    rows.push(format!("{label} · part {} of {total}\n{chunk}", index + 1));
                }
            }
        }
    }
    rows
}
// Diff only the two complete inline values already delivered by this selected
// review. The limits keep the synchronous UI work finite; the full reader is
// still available for larger values and every unsupported representation.
fn changed_lines_rows(file: &OrdinaryCodeSourceFile) -> Option<Vec<String>> {
    if file.binary == Some(true) || file.omitted == Some(true) {
        return None;
    }
    let (Some(OrdinaryCodeData::Inline(before)), Some(OrdinaryCodeData::Inline(after))) =
        (&file.before, &file.after)
    else {
        return None;
    };
    if before.len().saturating_add(after.len()) > 128 * 1024
        || before.lines().take(1001).count() > 1000
        || after.lines().take(1001).count() > 1000
    {
        return None;
    }
    let diff = similar::TextDiff::from_lines(before.as_str(), after.as_str());
    let groups = diff.grouped_ops(2);
    if groups.is_empty() {
        return Some(vec!["The saved before and after text are identical.".into()]);
    }
    let mut rows = vec![
        "Saved changes with two context lines. Line endings are shown; no patch is applied.".into(),
    ];
    if file.approximate == Some(true) {
        rows.push("The original saved review marked its comparison approximate.".into());
    }
    for (group_index, group) in groups.iter().enumerate() {
        rows.push(format!(
            "Change group {} of {}",
            group_index + 1,
            groups.len()
        ));
        for op in group {
            for change in diff.iter_changes(op) {
                let tag = match change.tag() {
                    similar::ChangeTag::Equal => "Context",
                    similar::ChangeTag::Delete => "Removed",
                    similar::ChangeTag::Insert => "Added",
                };
                let line = change.value();
                let (text, ending) = if let Some(text) = line.strip_suffix("\r\n") {
                    (text, "CRLF")
                } else if let Some(text) = line.strip_suffix('\n') {
                    (text, "LF")
                } else {
                    (line, "no final newline")
                };
                let old = change
                    .old_index()
                    .map(|n| (n + 1).to_string())
                    .unwrap_or_else(|| "–".into());
                let new = change
                    .new_index()
                    .map(|n| (n + 1).to_string())
                    .unwrap_or_else(|| "–".into());
                let chunks = if text.is_empty() {
                    vec![String::new()]
                } else {
                    accessible_message_chunks(text)
                };
                let total = chunks.len();
                for (part, chunk) in chunks.into_iter().enumerate() {
                    rows.push(format!("{tag} · before {old} · after {new} · {ending} · part {} of {total}\n{chunk}",part+1));
                }
            }
        }
    }
    Some(rows)
}

fn review_files(
    page: &OrdinaryCodeSectionPage,
    owner: &Target,
    section: Section,
) -> Vec<OrdinaryCodeSourceFile> {
    if section != Section::Review
        || page.target.project_id != owner.project_id
        || page.target.task_id != owner.task_id
        || page.next_cursor.is_some()
        || page.items.len() != 1
    {
        return Vec::new();
    }
    match &page.items[0] {
        OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Review(review)) => match &review.changes
        {
            OrdinaryCodeData::Inline(files) => files.iter().take(100).cloned().collect(),
            OrdinaryCodeData::Reference(_) => Vec::new(),
        },
        _ => Vec::new(),
    }
}
// The parent comes only from this selected chat's inline saved session.
fn review_parent(
    page: &OrdinaryCodeSectionPage,
    owner: &Target,
    section: Section,
) -> Option<Target> {
    if section != Section::Session
        || page.target.project_id != owner.project_id
        || page.target.task_id != owner.task_id
        || page.next_cursor.is_some()
        || page.items.len() != 1
    {
        return None;
    }
    let OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Session(session)) = &page.items[0]
    else {
        return None;
    };
    let contract = session.review_contract.as_ref()?;
    if !musebench_core::protocol::valid_identifier(&contract.parent_project_id)
        || !musebench_core::protocol::valid_identifier(&contract.parent_task_id)
        || owner.task_id.as_ref() == Some(&contract.parent_task_id)
    {
        return None;
    }
    Some(Target {
        project_id: contract.parent_project_id.clone(),
        task_id: Some(contract.parent_task_id.clone()),
    })
}

fn reviewer_ready(page:&OrdinaryCodeSectionPage,owner:&Target,section:Section)->bool {
    if section!=Section::Session || page.target.project_id!=owner.project_id || page.target.task_id!=owner.task_id || page.next_cursor.is_some() || page.items.len()!=1 {return false;}
    let OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Session(session))=&page.items[0] else{return false;};
    let Some(contract)=&session.review_contract else{return false;};
    let OrdinaryCodeData::Inline(receipts)=&session.execution_receipts else{return false;};
    contract.integrated_at.is_none() && receipts.first().is_some_and(|receipt|receipt.phase.as_deref()==Some("settled") && receipt.result.as_deref()==Some("completed"))
}

struct Comparison {
    file_index: usize,
    rows: Vec<String>,
    changed_rows: Option<Vec<String>>,
    show_changes: bool,
    page: usize,
    source_revision: Option<String>,
    next_cursor: Option<String>,
}

pub(super) struct Details {
    exec_verified: Option<bool>,
    retained_exec: bool,
    plan: Option<saved_plan::SavedPlan>,
    goal: Option<OrdinaryCodeGoal>,
    run_options: Option<OrdinaryCodeRunOptions>,
    approval_revision: Option<String>,
    confirming_approval: bool,
    check_control: Option<(String,String)>,
    owner: Target,
    selection: String,
    section: Section,
    revision: String,
    rows: Vec<String>,
    page: usize,
    review_files: Vec<OrdinaryCodeSourceFile>,
    review_parent: Option<Target>,
    reviewer_ready: bool,
    review_page: usize,
    comparison: Option<Comparison>,
}

impl OrdinaryCodeView {
    pub(super) fn load_details(&mut self, section: Section) {
        if self.closing
            || self.stale
            || self.actor_stopped
            || self.pending.is_some()
            || !self.available(OrdinaryCodeMethod::CodeTaskRead)
        {
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let Some(target) = snapshot
            .active
            .clone()
            .filter(|owner| owner.task_id.is_some())
        else {
            return;
        };
        let selection = snapshot.selection.clone();
        if self.queue_edit_open(){self.status="Save or discard the queued text edit before loading other details.".into();return;}
        self.details = None;
        self.status = format!("Loading {}…", section.label());
        self.send(
            Pending::Details {
                target: target.clone(),
                selection,
                section,
            },
            OrdinaryCodeOperation::CodeTaskRead(OrdinaryCodeTaskReadParams {
                target,
                section: section.request(),
                cursor: None,
            }),
        );
    }

    pub(super) fn receive_details(
        &mut self,
        target: Target,
        selection: String,
        section: Section,
        response: OrdinaryCodeData<OrdinaryCodeSectionPage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.details = None;
        if self.closing || self.stale || !self.is_detail_owner(&target, &selection) {
            self.status = "The selected chat changed while loading its details.".into();
            return;
        }
        if let OrdinaryCodeData::Inline(page) = response {
            if section==Section::Review {self.preview_ui.receive(&target,&selection,self.event_epoch,&page);}
            let plan = (section == Section::Plan).then(|| saved_plan::SavedPlan::from_summary(&page)).flatten();
            let (goal,run_options)=if section==Section::Session{match page.items.first(){Some(OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Session(session)))=>(session.goal.clone(),session.run_options.clone()),_=>(None,None)}}else{(None,None)};
            if section==Section::Session {
                let next=goal.as_ref().and_then(|goal|match &goal.objective{OrdinaryCodeData::Inline(text)=>Some(text.clone()),_=>None}).unwrap_or_default();
                let composing=self.goal_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let actual=self.goal_input.read(cx).value().to_string();
                let previous_saved=self.goal_saved.clone();if !composing&&actual==previous_saved{self.syncing=true;self.goal_input.update(cx,|input,cx|input.set_value(next.clone(),window,cx));self.syncing=false;self.goal_text=next.clone();}self.goal_saved=next;
            }
            if section==Section::Queue {self.receive_queue_review(&target,&selection,&page);}
            let approval_revision = plan.as_ref().and_then(|p| p.approval_revision(&page));
            let files = review_files(&page, &target, section);
            let parent = review_parent(&page, &target, section);
            let reviewer_ready = reviewer_ready(&page, &target, section);
            let exec_verified=match (section,page.items.as_slice()) {
                (Section::Runtime,[OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Runtime(runtime))]) => runtime.permission_verified,
                _ => None,
            };
            if section==Section::Runtime {
                self.plan_connection=if exec_verified==Some(true){Some((target.clone(),selection.clone()))}else{None};
            }
            let retained_exec=matches!((section,page.items.as_slice()),
                (Section::Runtime,[OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Runtime(r))])
                    if r.session_id.is_some() && (r.permission_verified==Some(true) || matches!(r.status.as_deref(),Some("blocked"|"uncertain"))));
            let check_control = match (section,page.items.as_slice()) {
                (Section::Activity,[OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Activity(activity))]) => match &activity.items {
                    OrdinaryCodeData::Inline(items) => items.iter().find(|row|row.kind=="check" && row.can_stop
                        && row.id.starts_with("check:") && row.project_id==target.project_id
                        && Some(&row.task_id)==target.task_id.as_ref())
                        .and_then(|row| Some((row.id.clone(),row.control_id.clone()?))),
                    _ => None,
                },
                _ => None,
            };
            if let Some((revision, rows)) = section.rows(page, &target) {
                self.details = Some(Details {
                    exec_verified,
                    retained_exec,
                    plan,
                    goal,
                    run_options,
                    approval_revision,
                    confirming_approval: false,
                    check_control,
                    owner: target,
                    selection,
                    section,
                    revision,
                    rows,
                    page: 0,
                    review_files: files,
                    review_parent: parent,
                    reviewer_ready,
                    review_page: 0,
                    comparison: None,
                });
                self.status = format!("{} loaded.", section.label());
                return;
            }
        }
        self.status = format!(
            "{} is too large or unavailable for this chat.",
            section.label()
        );
    }

    pub(super) fn is_detail_owner(&self, owner: &Target, selection: &str) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.selection == selection
                && snapshot.active.as_ref().is_some_and(|active| {
                    active.project_id == owner.project_id && active.task_id == owner.task_id
                })
        })
    }

    fn open_comparison(&mut self, index: usize) {
        if self.pending.is_some() { return; }
        let Some(detail)=self.details.as_ref() else { return };
        if detail.section != Section::Review || self.stale || !self.is_detail_owner(&detail.owner,&detail.selection) || index>=detail.review_files.len() { return; }
        if !self.available(OrdinaryCodeMethod::CodeReviewFile) || !self.available(OrdinaryCodeMethod::CodeReviewFilePage) {
            let rows=comparison_rows(&detail.review_files[index]);
            let changed_rows=changed_lines_rows(&detail.review_files[index]);
            let show_changes=changed_rows.is_some();
            if let Some(detail)=self.details.as_mut() { detail.comparison=Some(Comparison{file_index:index,rows,changed_rows,show_changes,page:0,source_revision:None,next_cursor:None}); }
            return;
        }
        let (target,selection)=(detail.owner.clone(),detail.selection.clone());
        let Some(task_id)=target.task_id.clone() else { return };
        self.send(Pending::ReviewFiles(target,selection,index),OrdinaryCodeOperation::CodeReviewFile(OrdinaryCodeReviewFileParams {task_id,scope:OrdinaryCodeReviewFileParamsScope::V1,run_id:None}));
    }
    pub(super) fn receive_task_review_files(&mut self,target:Target,selection:String,index:usize,data:OrdinaryCodeData<OrdinaryCodeFileReview>) {
        if self.closing || self.stale || !self.is_detail_owner(&target,&selection) { return; }
        let Some(detail)=self.details.as_ref() else {return};
        if (detail.owner.project_id!=target.project_id || detail.owner.task_id!=target.task_id) || detail.selection!=selection || detail.section!=Section::Review || index>=detail.review_files.len() {return;}
        let OrdinaryCodeData::Inline(review)=data else {self.status="File review is too large to load.".into();return};
        let file=&detail.review_files[index];
        let OrdinaryCodeData::Inline(rows)=review.files else {self.status="File review is too large to load.".into();return};
        let matches:Vec<_>=rows.iter().filter(|row|row.path==file.path && row.before_hash==file.before_hash && row.after_hash==file.after_hash).collect();
        if review.status!="complete" || matches.len()!=1 {self.status="The saved file changed. Refresh the review.".into();return;}
        let row=matches[0];
        if row.binary==Some(true) || !row.available {
            let message=row.reason.clone().unwrap_or_else(||"Binary or captured file content is unavailable.".into());
            if let Some(d)=self.details.as_mut(){d.comparison=Some(Comparison{file_index:index,rows:vec![message],changed_rows:None,show_changes:false,page:0,source_revision:None,next_cursor:None});}return;
        }
        let Some(task_id)=target.task_id.clone() else {return};
        let path=file.path.clone();let revision=review.revision;
        self.send(Pending::ReviewPage(target,selection,index,revision.clone()),OrdinaryCodeOperation::CodeReviewFilePage(OrdinaryCodeReviewFilePageParams{checkpoint_id:None,task_id,scope:OrdinaryCodeReviewFilePageParamsScope::V1,run_id:None,path,revision,cursor:None,limit:Some(100)}));
    }
    pub(super) fn receive_task_review_page(&mut self,target:Target,selection:String,index:usize,revision:String,data:OrdinaryCodeData<OrdinaryCodeFilePage>) {
        if self.closing || self.stale || !self.is_detail_owner(&target,&selection) {return;}
        let Some(detail)=self.details.as_ref() else {return};if (detail.owner.project_id!=target.project_id || detail.owner.task_id!=target.task_id) || detail.selection!=selection || detail.section!=Section::Review || index>=detail.review_files.len(){return;}
        let OrdinaryCodeData::Inline(page)=data else {self.status="File page is too large to load.".into();return};
        if page.path!=detail.review_files[index].path || page.revision!=revision {self.status="File review changed.".into();return;}
        let mut rendered=Vec::new();
        if page.status!="complete" {rendered.push(page.reason.unwrap_or_else(||"Saved text is unavailable.".into()));}
        else if let OrdinaryCodeData::Inline(lines)=page.rows {for line in lines {let text=match line.text {OrdinaryCodeData::Inline(text)=>text,OrdinaryCodeData::Reference(_)=>{self.status="A file line exceeds the available page limit.".into();return;}};for chunk in accessible_message_chunks(&text){rendered.push(format!("{} · before {} · after {}\n{}",line.kind,line.old_line.map(|v|v.to_string()).unwrap_or_else(||"–".into()),line.new_line.map(|v|v.to_string()).unwrap_or_else(||"–".into()),chunk));}}}
        else {self.status="File page content is unavailable.".into();return;}
        if rendered.is_empty(){rendered.push("No text changes in this page.".into());}
        if let Some(d)=self.details.as_mut(){d.comparison=Some(Comparison{file_index:index,rows:rendered,changed_rows:None,show_changes:false,page:0,source_revision:Some(revision),next_cursor:page.next_cursor});}
    }
    fn next_task_review_source_page(&mut self) {
        let Some(detail)=self.details.as_ref() else {return};let Some(comparison)=detail.comparison.as_ref() else {return};
        let (Some(cursor),Some(revision),Some(task_id))=(comparison.next_cursor.clone(),comparison.source_revision.clone(),detail.owner.task_id.clone()) else {return};
        let (target,selection,index,path)=(detail.owner.clone(),detail.selection.clone(),comparison.file_index,detail.review_files[comparison.file_index].path.clone());
        self.send(Pending::ReviewPage(target,selection,index,revision.clone()),OrdinaryCodeOperation::CodeReviewFilePage(OrdinaryCodeReviewFilePageParams{checkpoint_id:None,task_id,scope:OrdinaryCodeReviewFilePageParamsScope::V1,run_id:None,path,revision,cursor:Some(cursor),limit:Some(100)}));
    }

    pub(super) fn detail_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel=self.queue_controls(panel,busy,cx);
        let disabled = busy
            || self.stale
            || self.active().and_then(|v| v.task_id).is_none()
            || !self.available(OrdinaryCodeMethod::CodeTaskRead);
        let mut tabs = div().flex().flex_wrap().gap_2();
        for (id, section) in [
            ("ordinary.detail.plan", Section::Plan),
            ("ordinary.detail.queue", Section::Queue),
            ("ordinary.detail.activity", Section::Activity),
            ("ordinary.review.load", Section::Review),
            ("ordinary.detail.runtime", Section::Runtime),
            ("ordinary.detail.session", Section::Session),
        ] {
            tabs = tabs.child(
                Button::new(id)
                    .label(section.label())
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_details(section);
                        cx.notify();
                    })),
            );
        }
        panel = panel.child(tabs);
        let Some(detail) = &self.details else {
            return panel;
        };
        if self.stale || !self.is_detail_owner(&detail.owner, &detail.selection) {
            return panel;
        }
        if let Some((id,control))=&detail.check_control {
            let id=id.clone();
            let control=control.clone();
            let owner=detail.owner.clone();
            let selection=detail.selection.clone();
            panel=panel.child(Button::new("ordinary.activity.stop-check")
                .label("Stop running local check").disabled(busy || !self.available(OrdinaryCodeMethod::CodeWorkStop))
                .on_click(cx.listener(move |this,_,_,cx|{
                    if this.stale || this.pending.is_some() || !this.is_detail_owner(&owner,&selection)
                        || !this.details.as_ref().is_some_and(|d| d.check_control.as_ref().is_some_and(|(a,b)| a==&id && b==&control)) {return;}
                    let Some(task_id)=owner.task_id.clone() else { return };
                    let params=OrdinaryCodeWorkStopParams {
                        target:OrdinaryCodeWorkStopParamsTarget {project_id:owner.project_id.clone(),task_id:Some(task_id.clone())},
                        expected:OrdinaryCodeWorkStopParamsExpected {selection:selection.clone()},
                        task_id,id:id.clone(),control_id:control.clone(),
                    };
                    this.send(Pending::StopLocalCheck, OrdinaryCodeOperation::CodeWorkStop(params));
                    cx.notify();
                })));
        }
        let title = format!("{} · {} {}", detail.section.label(), if detail.section == Section::Runtime { "source observation" } else { "saved record" }, detail.revision);
        panel = panel.child(
            div()
                .id("ordinary.detail.title")
                .role(Role::Heading)
                .aria_label(title.clone())
                .child(title),
        );
        if let Some(plan) = &detail.plan {
            let (owner, selection, revision, plan) = (detail.owner.clone(), detail.selection.clone(), detail.revision.clone(), plan.clone());
            panel = panel.child(Button::new("ordinary.plan.edit").label("Edit saved plan")
                .disabled(busy || !self.available(OrdinaryCodeMethod::CodePlanUpdate))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.details.as_ref().is_some_and(|d| d.section == Section::Plan && d.revision == revision && d.plan.as_ref() == Some(&plan)) {
                        this.edit_saved_plan(owner.clone(), selection.clone(), plan.clone(), window, cx);
                    }
                })));
        }
        if let Some(task_revision) = &detail.approval_revision {
            let record = detail.revision.clone();
            let revision = task_revision.clone();
            let confirming = detail.confirming_approval;
            if confirming {
                panel = panel.child("Approving this saved plan marks the manual work context complete.");
            }
            panel = panel.child(Button::new("ordinary.plan.approve")
                .label(if confirming { "Confirm manual plan approval" } else { "Approve saved manual plan" })
                .disabled(busy || !self.available(OrdinaryCodeMethod::CodePlanApprove))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.closing || this.stale || this.actor_stopped || this.pending.is_some() { return; }
                    let Some(detail) = &this.details else {return};
                    if detail.revision != record || detail.approval_revision.as_ref() != Some(&revision)
                        || detail.confirming_approval != confirming || !this.is_detail_owner(&detail.owner, &detail.selection) { return; }
                    if confirming {
                        let op=OrdinaryCodePlanApproveParams {
                            target:OrdinaryCodePlanApproveParamsTarget {project_id:detail.owner.project_id.clone(),task_id:detail.owner.task_id.clone()},
                            expected:OrdinaryCodePlanApproveParamsExpected {selection:detail.selection.clone()},
                        };
                        this.send(Pending::PlanApprove(revision.clone()), OrdinaryCodeOperation::CodePlanApprove(op));
                    } else if let Some(detail)=&mut this.details {detail.confirming_approval=true;}
                    cx.notify();
                })));
            if confirming {
                panel=panel.child(Button::new("ordinary.plan.cancel-approval").label("Keep awaiting approval").disabled(busy)
                    .on_click(cx.listener(|this,_,_,cx|{if let Some(detail)=&mut this.details{detail.confirming_approval=false;}cx.notify();})));
            }
        }
        if let Some(comparison) = &detail.comparison {
            let file = &detail.review_files[comparison.file_index];
            let heading = format!("Saved comparison · {}", review_label(&file.path));
            panel = panel
                .child(
                    div()
                        .id("ordinary.review.compare.heading")
                        .role(Role::Heading)
                        .aria_label(heading.clone())
                        .child(heading),
                )
                .child(
                    div()
                        .id("ordinary.review.compare.notice")
                        .role(Role::Group)
                        .aria_label("Read-only saved content; no changes are applied.")
                        .child("Read-only saved content; no changes are applied."),
                );
            if comparison.source_revision.is_none()
                && comparison.changed_rows.is_none()
                && file.binary != Some(true)
                && file.omitted != Some(true)
                && matches!(
                    (&file.before, &file.after),
                    (
                        Some(OrdinaryCodeData::Inline(_)),
                        Some(OrdinaryCodeData::Inline(_))
                    )
                )
            {
                panel = panel.child(div().id("ordinary.review.compare.limit").role(Role::Group)
                    .aria_label("Changed-line view exceeds its limit; full saved text is available below.")
                    .child("Changed-line view exceeds its limit; full saved text is available below."));
            }
            if comparison.changed_rows.is_some() {
                let show_changes = comparison.show_changes;
                panel = panel.child(
                    Button::new("ordinary.review.compare.mode")
                        .label(if show_changes {
                            "Show full before and after"
                        } else {
                            "Show changed lines"
                        })
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(c) =
                                this.details.as_mut().and_then(|d| d.comparison.as_mut())
                            {
                                c.show_changes = !show_changes;
                                c.page = 0;
                            }
                            cx.notify();
                        })),
                );
            }
            let rows = if comparison.show_changes {
                comparison.changed_rows.as_ref().unwrap_or(&comparison.rows)
            } else {
                &comparison.rows
            };
            let pages = rows.len().div_ceil(5).max(1);
            for (index, row) in rows.iter().enumerate().skip(comparison.page * 5).take(5) {
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!(
                            "ordinary.review.compare.part.{index}"
                        )))
                        .role(Role::Group)
                        .aria_label(row.clone())
                        .child(row.clone()),
                );
            }
            if pages > 1 {
                panel = panel
                    .child(format!(
                        "Comparison page {} of {pages}",
                        comparison.page + 1
                    ))
                    .child(
                        Button::new("ordinary.review.compare.previous")
                            .label("Previous comparison page")
                            .disabled(busy || comparison.page == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(c) =
                                    this.details.as_mut().and_then(|d| d.comparison.as_mut())
                                {
                                    c.page = c.page.saturating_sub(1);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ordinary.review.compare.next")
                            .label("Next comparison page")
                            .disabled(busy || comparison.page + 1 >= pages)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(c) =
                                    this.details.as_mut().and_then(|d| d.comparison.as_mut())
                                {
                                    let len = if c.show_changes {
                                        c.changed_rows.as_ref().map_or(c.rows.len(), Vec::len)
                                    } else {
                                        c.rows.len()
                                    };
                                    c.page = (c.page + 1).min(len.saturating_sub(1) / 5);
                                }
                                cx.notify();
                            })),
                    );
            }
            if comparison.next_cursor.is_some() && comparison.page + 1 >= pages {
                panel=panel.child(Button::new("ordinary.review.compare.more").label("Load next saved comparison lines").disabled(busy).on_click(cx.listener(|this,_,_,cx|{this.next_task_review_source_page();cx.notify();})));
            }
            return panel.child(
                Button::new("ordinary.review.compare.back")
                    .label("Back to saved review")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(d) = this.details.as_mut() {
                            d.comparison = None;
                        }
                        cx.notify();
                    })),
            );
        }
        if detail.section == Section::Runtime {
            let mut actions = div().id("ordinary.runtime.actions").role(Role::Group).aria_label("Runtime actions in this window");
            if let Some((owner, selection, notice)) = self.runtime_notice.as_ref() {
                if self.is_detail_owner(owner, selection) && detail.selection == *selection && !self.stale {
                    actions=actions.child(div().id("ordinary.runtime.last-action").role(Role::Status).aria_label(notice.clone()).child(notice.clone()));
                }
            }
            for row in runtime_status::action_rows(runtime_status::WindowActions {
                connect: self.available(OrdinaryCodeMethod::CodeRuntimeConnect),
                disconnect: self.available(OrdinaryCodeMethod::CodeRuntimeDisconnect),
                access: self.available(OrdinaryCodeMethod::CodeRuntimeAccess),
                models: self.available(OrdinaryCodeMethod::CodeRuntimeModels),
                // The ordinary send method currently serves local journals only.
                send: false,
            }) {
                actions = actions.child(div().child(row));
            }
            actions=actions.child(Button::new("ordinary.runtime.choose-cli").label("Choose Muse CLI executable")
                .on_activate(busy||self.stale||self.muse_cli.busy(),cx.listener(|this,_,window,cx|{this.choose_muse_cli(window,cx);cx.notify();})));
            if self.snapshot.as_ref().is_some_and(|s|self.muse_cli.verified(&s.selection).is_some()){
                if !detail.retained_exec && detail.exec_verified!=Some(true) && detail.owner.task_id.is_some() {
                    let reviewing=self.muse_cli.interactive_review.as_ref().is_some_and(|(t,s)|t.project_id==detail.owner.project_id && t.task_id==detail.owner.task_id && *s==detail.selection);
                    let disabled=busy||self.stale||self.muse_cli.busy();
                    if reviewing {
                        let explanation="This starts the selected Muse CLI with Full access to read its interactive host and permission profiles. It closes before a chat session starts.";
                        actions=actions.child(div().id("ordinary.runtime.interactive.scope").role(Role::Group).aria_label(explanation).child(explanation))
                            .child(Button::new("ordinary.runtime.interactive.confirm").label("Allow Full access for this check").on_activate(disabled,
                                cx.listener(|this,_,_,cx|{this.review_interactive_host(true);cx.notify();})))
                            .child(Button::new("ordinary.runtime.interactive.cancel").label("Cancel host check").on_activate(disabled,
                                cx.listener(|this,_,_,cx|{this.muse_cli.interactive_review=None;cx.notify();})));
                    } else {
                        actions=actions.child(Button::new("ordinary.runtime.interactive.review").label("Review interactive CLI capability check")
                            .on_activate(disabled,cx.listener(|this,_,_,cx|{this.review_interactive_host(false);cx.notify();})));
                    }
                }
                if !detail.retained_exec && detail.exec_verified != Some(true) && self.available(OrdinaryCodeMethod::CodeRuntimeConnect) {
                    actions=actions.child(Button::new("ordinary.runtime.connect-exec").label("Connect restricted Muse CLI")
                        .on_activate(busy||self.stale||self.muse_cli.busy(),cx.listener(|this,_,_,cx|{this.change_exec_connection(true);cx.notify();})));
                }
                actions=actions.child(Button::new("ordinary.runtime.check-cli-version").label("Check CLI version")
                    .on_activate(busy||self.stale||self.muse_cli.busy(),cx.listener(|this,_,_,cx|{this.check_selected_muse_version();cx.notify();})));
                if self.available(OrdinaryCodeMethod::CodeRuntimeModels) {
                    actions=actions.child(Button::new("ordinary.runtime.refresh-models").label("Refresh models from selected CLI")
                        .on_activate(busy||self.stale||self.muse_cli.busy(),cx.listener(|this,_,_,cx|{this.refresh_selected_models();cx.notify();})));
                }
            }
            if detail.retained_exec && self.available(OrdinaryCodeMethod::CodeRuntimeDisconnect) {
                actions=actions.child(Button::new("ordinary.runtime.disconnect-exec").label("Disconnect Muse CLI for this chat")
                    .on_activate(busy||self.stale||self.muse_cli.busy(),cx.listener(|this,_,_,cx|{this.change_exec_connection(false);cx.notify();})));
            }
            if let Some(catalog) = self.catalog_view.as_ref().filter(|c| c.target.project_id == detail.owner.project_id
                && c.target.task_id == detail.owner.task_id && c.selection == detail.selection && self.is_detail_owner(&c.target, &c.selection) && !self.stale) {
                let description = format!("{} models · {}", catalog.rows.len(), catalog.source);
                actions = actions.child(div().id("ordinary.runtime.model-catalog").role(Role::Heading)
                    .aria_label(description.clone()).child(description));
                for row in catalog.rows.iter().skip(catalog.page * 8).take(8) {
                    let label = review_label(row.label.as_deref().unwrap_or(&row.id));
                    let suffix = if row.is_default == Some(true) { " · default" } else { "" };
                    actions = actions.child(div().child(format!("{label} · {}{suffix}", row.id)));
                }
                if catalog.rows.len() > 8 {
                    actions = actions.child(Button::new("ordinary.runtime.models.previous").label("Previous models")
                        .on_activate(busy || catalog.page == 0, cx.listener(|this,_,_,cx|{
                            if let Some(c)=&mut this.catalog_view { c.page=c.page.saturating_sub(1); } cx.notify();
                        }))).child(Button::new("ordinary.runtime.models.next").label("Next models")
                        .on_activate(busy || (catalog.page+1)*8 >= catalog.rows.len(), cx.listener(|this,_,_,cx|{
                            if let Some(c)=&mut this.catalog_view { c.page=(c.page+1).min(c.rows.len().saturating_sub(1)/8); } cx.notify();
                        })));
                }
            }
            if !self.muse_cli.status.is_empty(){
                actions=actions.child(div().id("ordinary.runtime.cli-status").role(Role::Status)
                    .aria_label(self.muse_cli.status.clone()).child(self.muse_cli.status.clone()));
            }
            panel = panel.child(actions).child(Button::new("ordinary.runtime.refresh")
                .label("Refresh connection status")
                .disabled(busy || !self.available(OrdinaryCodeMethod::CodeTaskRead))
                .on_click(cx.listener(|this, _, _, cx| { this.load_details(Section::Runtime); cx.notify(); })));
        }
        if detail.section == Section::Session {
            let goal_armed=detail.goal.as_ref().is_some_and(|goal|goal.driver.armed==Some(true));
            panel=panel.child(div().id("ordinary.goal.heading").role(Role::Heading).aria_label("Local goal").child("Local goal"))
                .child(div().child("Saving stores a paused local goal. This window has no start or resume action."))
                .child(Textarea::new(&self.goal_input).aria_label("Local chat goal").disabled(busy||self.stale||detail.owner.task_id.is_none()))
                .child(Button::new("ordinary.goal.save").label("Save paused goal").disabled(busy||self.stale||self.goal_text.trim().is_empty()||self.goal_text!=self.goal_input.read(cx).value().as_ref()||self.goal_text==self.goal_saved||!self.available(OrdinaryCodeMethod::CodeGoalSet)).on_click(cx.listener(|this,_,window,cx|{this.save_goal(window,cx);cx.notify();})))
                .child(Button::new("ordinary.goal.pause").label("Pause local goal").disabled(busy||self.stale||!goal_armed||!self.available(OrdinaryCodeMethod::CodeGoalPause)).on_click(cx.listener(|this,_,_,cx|{this.pause_goal();cx.notify();})));
            if let Some(options)=&detail.run_options {
                let budget=options.budget.as_deref().unwrap_or("standard").to_owned();let reasoning=options.reasoning.as_deref().unwrap_or("low").to_owned();let approval=options.approval.as_deref().unwrap_or("ask").to_owned();
                panel=panel.child(div().id("ordinary.runtime.options.heading").role(Role::Heading).aria_label("Per-chat run settings").child("Per-chat run settings"))
                    .child(div().child("These settings are saved to this chat. Command definitions are never executed from this panel."));
                for value in ["standard","extended","deep"] {let selected=value==budget;let reasoning=reasoning.clone();let approval=approval.clone();let value=value.to_owned();panel=panel.child(Button::new(SharedString::from(format!("ordinary.runtime.budget.{value}"))).label(format!("Budget: {value}{}",if selected{" · selected"}else{""})).disabled(busy||self.stale||!self.available(OrdinaryCodeMethod::CodeRuntimeOptions)||selected).on_click(cx.listener(move|this,_,_,cx|{this.save_run_options(Some(&value),&reasoning,&approval);cx.notify();})));}
                for value in ["none","minimal","low","medium","high","xhigh","max","ultra"] {let selected=value==reasoning;let budget=budget.clone();let approval=approval.clone();let value=value.to_owned();panel=panel.child(Button::new(SharedString::from(format!("ordinary.runtime.reasoning.{value}"))).label(format!("Reasoning: {value}{}",if selected{" · selected"}else{""})).disabled(busy||self.stale||!self.available(OrdinaryCodeMethod::CodeRuntimeOptions)||selected).on_click(cx.listener(move|this,_,_,cx|{this.save_run_options(Some(&budget),&value,&approval);cx.notify();})));}
                for value in ["ask","auto","never"] {let selected=value==approval;let budget=budget.clone();let reasoning=reasoning.clone();let value=value.to_owned();panel=panel.child(Button::new(SharedString::from(format!("ordinary.runtime.approval.{value}"))).label(format!("Approval: {value}{}",if selected{" · selected"}else{""})).disabled(busy||self.stale||!self.available(OrdinaryCodeMethod::CodeRuntimeOptions)||selected).on_click(cx.listener(move|this,_,_,cx|{this.save_run_options(Some(&budget),&reasoning,&value);cx.notify();})));}
            } else {panel=panel.child(div().child("Per-chat run settings are incomplete and remain read-only."));}
        }
        if let Some(parent) = &detail.review_parent {
            if detail.reviewer_ready && self.available(OrdinaryCodeMethod::CodeReviewerIntegrate) {
                let owner=detail.owner.clone();let selection=detail.selection.clone();
                panel=panel.child(Button::new("ordinary.session.integrate-review").label("Add completed review to parent draft").disabled(busy || self.dirty() || self.instructions_dirty() || self.instructions_uncertain || self.memories.dirty() || self.memories.uncertain).on_click(cx.listener(move |this,_,window,cx|{
                    let composing=this.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some()) || this.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
                    if composing || this.input.read(cx).value().to_string()!=this.saved || this.instructions_input.read(cx).value().to_string()!=this.instructions_saved || this.dirty() || this.instructions_dirty() || this.instructions_uncertain || this.memories.dirty() || this.memories.uncertain || this.closing || this.stale || this.actor_stopped || this.pending.is_some() || !this.is_detail_owner(&owner,&selection) {return;}
                    let Some(task_id)=owner.task_id.clone() else{return;};
                    let op=OrdinaryCodeReviewerIntegrateParams{target:OrdinaryCodeReviewerIntegrateParamsTarget{project_id:owner.project_id.clone(),task_id:Some(task_id.clone())},expected:OrdinaryCodeReviewerIntegrateParamsExpected{selection:selection.clone()},task_id};
                    this.send(Pending::ReviewerIntegrate,OrdinaryCodeOperation::CodeReviewerIntegrate(op));cx.notify();
                })));
            }
            let parent = parent.clone();
            panel = panel.child(
                Button::new("ordinary.session.review-parent")
                    .label("Open parent chat")
                    .disabled(busy || !self.available(OrdinaryCodeMethod::CodeTaskSelect))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let valid = this.details.as_ref().is_some_and(|d| {
                            d.section == Section::Session
                                && !this.stale
                                && this.is_detail_owner(&d.owner, &d.selection)
                                && d.review_parent.as_ref().is_some_and(|p| {
                                    p.project_id == parent.project_id && p.task_id == parent.task_id
                                })
                        });
                        if valid {
                            if let Some(id) = parent.task_id.clone() {
                                this.open_saved_target(id, parent.project_id.clone(), false, window, cx);
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        let start = detail.page * 25;
        for (i, row) in detail.rows.iter().enumerate().skip(start).take(25) {
            for (j, part) in accessible_message_chunks(row).into_iter().enumerate() {
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!("ordinary.detail.row.{i}.{j}")))
                        .role(Role::Group)
                        .aria_label(part.clone())
                        .child(part),
                );
            }
        }
        if detail.rows.len() > 25 {
            let pages = detail.rows.len().div_ceil(25);
            panel = panel
                .child(format!("Page {} of {pages}", detail.page + 1))
                .child(
                    Button::new("ordinary.detail.back")
                        .label("Previous page")
                        .disabled(busy || detail.page == 0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(d) = &mut this.details {
                                d.page = d.page.saturating_sub(1);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("ordinary.detail.next")
                        .label("Next page")
                        .disabled(busy || detail.page + 1 >= pages)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(d) = &mut this.details {
                                d.page = (d.page + 1).min(d.rows.len().saturating_sub(1) / 25);
                            }
                            cx.notify();
                        })),
                );
        }
        if detail.section == Section::Review && !detail.review_files.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.review.files.heading")
                    .role(Role::Heading)
                    .aria_label("Compare saved file content")
                    .child("Compare saved file content"),
            );
            for (index, file) in detail
                .review_files
                .iter()
                .enumerate()
                .skip(detail.review_page * 25)
                .take(25)
            {
                let label = format!("Compare saved content · {}", review_label(&file.path));
                panel = panel.child(
                    Button::new(SharedString::from(format!("ordinary.review.file.{index}")))
                        .label(label)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_comparison(index);
                            cx.notify();
                        })),
                );
            }
            let pages = detail.review_files.len().div_ceil(25);
            if pages > 1 {
                panel = panel
                    .child(format!("File page {} of {pages}", detail.review_page + 1))
                    .child(
                        Button::new("ordinary.review.files.previous")
                            .label("Previous files")
                            .disabled(busy || detail.review_page == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(d) = this.details.as_mut() {
                                    d.review_page = d.review_page.saturating_sub(1);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ordinary.review.files.next")
                            .label("Next files")
                            .disabled(busy || detail.review_page + 1 >= pages)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(d) = this.details.as_mut() {
                                    d.review_page = (d.review_page + 1)
                                        .min(d.review_files.len().saturating_sub(1) / 25);
                                }
                                cx.notify();
                            })),
                    );
            }
        }
        panel
    }
}
