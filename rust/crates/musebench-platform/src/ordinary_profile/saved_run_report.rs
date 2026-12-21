mod context_receipt {
    use super::*;
    include!("saved_context_receipt.rs");
}
fn counter(value: &Value) -> Option<u64> {
    let v = value.as_f64()?;
    (v.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&v)).then_some(v as u64)
}
pub(in super::super) fn saved_usage(input: &Value) -> Option<Value> {
    let mut usage = json!({});
    for key in [
        "inputTokens",
        "cachedTokens",
        "outputTokens",
        "reasoningTokens",
        "calls",
        "completedCalls",
        "failedCalls",
        "cancelledCalls",
        "reportedRuns",
        "totalRuns",
    ] {
        usage[key] = json!(counter(&input[key])?);
    }
    if usage["reportedRuns"] == 0
        || usage["reportedRuns"].as_u64()? > usage["totalRuns"].as_u64()?
    {
        return None;
    }
    let children = input.get("childrenIncluded")?;
    if !children.is_boolean() && !children.is_null() {
        return None;
    }
    usage["childrenIncluded"] = children.clone();
    Some(usage)
}
fn saved_skill_receipt(input: &Value) -> Option<Value> {
    let id = input["id"].as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 200
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_:./-".contains(&b))
    })?;
    let scope = input["scope"]
        .as_str()
        .filter(|s| matches!(*s, "bundled" | "user" | "project" | "plugin"))?;
    let bytes = counter(&input["bytes"])?;
    let total = counter(&input["total"])?;
    if bytes > total {
        return None;
    }
    let id_field = |key: &str| {
        input[key]
            .as_str()
            .filter(|s| s.encode_utf16().count() <= 200)
    };
    Some(
        json!({"id":id,"scope":scope,"bytes":bytes,"total":total,"truncated":input["truncated"].as_bool()?,"callId":id_field("callId")?,"runId":id_field("runId")?}),
    )
}

// The report describes the latest prepared request for the selected task.
// Match its actual last retained run and exact execution receipt. A newer
// package, unrelated receipt or current global runtime supplies no version.
fn saved_cli_host_version(
    db: &Connection,
    project: &str,
    task: &str,
    prepared: &Value,
) -> Option<String> {
    check_table(
        db, "execution_receipts",
        "CREATE TABLE execution_receipts(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,json TEXT NOT NULL)",
    ).ok()?;
    // Materialize only bounded source rows before running any additional
    // JSON extraction. A large or malformed historical row merely withholds
    // this optional version label, leaving the existing report usable.
    let (id, prompt, run, root): (String, String, Option<String>, String) =
        db.query_row(
            "WITH bounded AS MATERIALIZED (
                SELECT CASE WHEN length(CAST(t.json AS BLOB))<=16777216 THEN t.json END AS task_json,
                    CASE WHEN length(CAST(p.json AS BLOB))<=524288 THEN p.json END AS project_json,
                    CASE WHEN length(CAST(a.json AS BLOB))<=16777216 THEN a.json END AS app_json
                FROM tasks t JOIN projects p ON p.id=?1 JOIN app a ON a.id=1
                WHERE t.id=?2
             )
             SELECT json_extract(task_json,'$.runs[#-1].id'),
                json_extract(task_json,'$.runs[#-1].promptId'),
                json_extract(task_json,'$.runs[#-1].runId'),
                json_extract(project_json,'$.root')
             FROM bounded
             WHERE json_extract(task_json,'$.id')=?2
                AND json_extract(task_json,'$.projectId')=?1
                AND json_extract(project_json,'$.id')=?1
                AND json_extract(app_json,'$.activeProject.id')=?1
                AND json_extract(app_json,'$.activeProject.root')=json_extract(project_json,'$.root')
                AND json_extract(app_json,'$.task.id')=?2
                AND json_extract(app_json,'$.task.projectId')=?1
                AND json_extract(app_json,'$.task.updatedAt')=json_extract(task_json,'$.updatedAt')
                AND json_extract(app_json,'$.task.runs[#-1].id')=json_extract(task_json,'$.runs[#-1].id')
                AND json_extract(app_json,'$.task.runs[#-1].promptId')=json_extract(task_json,'$.runs[#-1].promptId')
                AND json_extract(app_json,'$.task.runs[#-1].runId') IS json_extract(task_json,'$.runs[#-1].runId')
                AND json_extract(app_json,'$.task.contextSummary.receipt.promptHash') IS json_extract(task_json,'$.contextSummary.receipt.promptHash')
                AND json_extract(app_json,'$.task.contextSummary.receipt.revision') IS json_extract(task_json,'$.contextSummary.receipt.revision')
                AND length(CAST(json_extract(task_json,'$.runs[#-1].id') AS BLOB))<=800
                AND length(CAST(json_extract(task_json,'$.runs[#-1].promptId') AS BLOB))<=800
                AND coalesce(length(CAST(json_extract(task_json,'$.runs[#-1].runId') AS BLOB)),0)<=800
                AND length(CAST(json_extract(project_json,'$.root') AS BLOB))<=32760",
            params![project, task],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
        ).ok()?;
    if id.is_empty() || id.chars().any(char::is_control) || prompt != id
        || root.is_empty() || run.as_ref().is_some_and(|run|
        run.is_empty() || run.len() > 800 || run.chars().any(char::is_control)) {
        return None;
    }
    let raw: String = db.query_row(
        "SELECT json FROM execution_receipts WHERE id=?1 AND task_id=?2
             AND length(CAST(json AS BLOB))<=524288",
        params![id,task], |r| r.get(0),
    ).ok()?;
    let receipt: Value = serde_json::from_str(&raw).ok()?;
    if receipt["id"] != id || receipt["taskId"] != task
        || receipt.get("runId")? != &json!(run)
        || receipt["promptHash"] != prepared["promptHash"]
        || receipt.get("revision")? != &prepared["revision"]
        || !receipt["projectId"].is_null() && receipt["projectId"] != project
        || !receipt["root"].is_null() && receipt["root"] != root {
        return None;
    }
    let recovery = &receipt["nativeRecovery"];
    let native_session = &receipt["nativeSessionId"];
    if !native_session.is_null() && native_session.as_str().is_none_or(|value|
        value.is_empty() || value.len() > 800 || value.chars().any(char::is_control)) {
        return None;
    }
    if !recovery.is_null() {
        if recovery["version"] != 1 || recovery["projectId"] != project
            || recovery["taskId"] != task || recovery["promptId"] != id {
            return None;
        }
        match recovery["owner"].as_str()? {
            "musebench-gpui-restricted-exec" => {
                // Restricted exec uses an ephemeral native session, not a
                // durable task session. Its persisted recovery marker and
                // the exact run/request tuple establish this receipt's owner.
                if recovery["root"] != root || recovery["promptHash"] != prepared["promptHash"]
                    || recovery["revision"] != prepared["revision"]
                    || !recovery["sessionId"].is_null()
                    || (!native_session.is_null() && run.is_none()) {
                    return None;
                }
            }
            "musebench-gpui-primary-msp" => {
                // A primary MSP receipt retains its own historical session.
                // A newer or cleared live session cannot alter this evidence.
                if native_session.is_null() || recovery["sessionId"] != *native_session
                    || (!recovery["root"].is_null() && recovery["root"] != root) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    // If a receipt has both session fields they must agree, whether it is
    // an original Electron row or a native recovery record. The exact saved
    // run and request identity above supplies the historical owner; no
    // current runtime/session state is used to infer a CLI version.
    if !receipt["sessionId"].is_null() && receipt["sessionId"] != *native_session {
        return None;
    }
    receipt["hostVersion"].as_str().filter(|version| version.len() <= 32
        && version.split('.').count() == 3
        && version.split('.').all(|part| !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit()))).map(str::to_owned)
}

impl OrdinarySourceRoots {
    pub(crate) fn saved_run_report(
        &self,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        if [project, task]
            .iter()
            .any(|s| s.is_empty() || s.len() > 800)
        {
            return Err(ProfileError::InvalidRequest);
        }
        self.read_bootstrap_task_db(task,deadline,|db|{
            valid_member(db,task)?;
            let row:Option<(Option<String>,Option<String>,Option<String>)>=db.query_row("SELECT
                CASE WHEN json_type(t.json,'$.nativeUsage')='object' AND length(CAST(json_extract(t.json,'$.nativeUsage') AS BLOB))<=65536 THEN json_extract(t.json,'$.nativeUsage') END,
                CASE WHEN json_type(t.json,'$.skillReceipts')='array' AND length(CAST(json_extract(t.json,'$.skillReceipts') AS BLOB))<=1048576 THEN json_extract(t.json,'$.skillReceipts') END,
                CASE WHEN json_type(t.json,'$.contextSummary.receipt')='object' AND length(CAST(json_extract(t.json,'$.contextSummary.receipt') AS BLOB))<=262144 THEN json_extract(t.json,'$.contextSummary.receipt') END
                FROM tasks t JOIN app a ON a.id=1 WHERE t.id=?2 AND json_extract(t.json,'$.id')=?2 AND json_extract(t.json,'$.projectId')=?1
                AND json_extract(a.json,'$.activeProject.id')=?1 AND json_extract(a.json,'$.task.id')=?2 AND json_extract(a.json,'$.task.projectId')=?1
                AND json_extract(a.json,'$.task.updatedAt')=json_extract(t.json,'$.updatedAt')",params![project,task],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
            let (usage,skills,receipt)=row.ok_or(ReadError::Stale)?;
            let usage=usage.as_deref().and_then(|s|serde_json::from_str(s).ok()).and_then(|s|saved_usage(&s));
            let input:Value=skills.as_deref().and_then(|s|serde_json::from_str(s).ok()).unwrap_or(Value::Null);
            let mut skills=input.as_array().into_iter().flatten().rev().filter_map(saved_skill_receipt).take(32).collect::<Vec<_>>();
            skills.reverse();
            let prepared=receipt.as_deref().and_then(|s|serde_json::from_str(s).ok()).and_then(|r|context_receipt::project(&r,project,task));
            let host_version=prepared.as_ref().and_then(|prepared| saved_cli_host_version(db,project,task,prepared));
            let mut report=json!({"usage":usage,"skills":skills,"prepared":prepared});
            // Older receipts have no CLI evidence. Preserve their original shape.
            if let Some(version)=host_version {
                report["hostVersion"]=json!(version);
            }
            Ok(report)
        })
    }
}
