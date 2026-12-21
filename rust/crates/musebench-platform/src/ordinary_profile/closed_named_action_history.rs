// Project only completed, named check receipts from the selected task. These
// never enter the validation profile or the captured output lookup by ID.
use serde::Deserialize;
use serde_json::{value::RawValue, Value};

pub(super) struct Run {
    pub(super) label: String,
    pub(super) details: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task<'a> {
    id: String,
    project_id: String,
    imported: Option<bool>,
    #[serde(borrow)]
    check_receipts: &'a RawValue,
}

pub(super) fn recent(raw: &str, project: &str, task: &str, root: &str) -> Vec<Run> {
    let Ok(owner) = serde_json::from_str::<Task<'_>>(raw) else { return vec![] };
    if owner.project_id != project || owner.id != task || owner.imported == Some(true)
        || root.is_empty() || owner.check_receipts.get().len() > 4 * 1024 * 1024
    {
        return vec![];
    }
    let Ok(rows) = serde_json::from_str::<Vec<&RawValue>>(owner.check_receipts.get()) else {
        return vec![];
    };
    if rows.len() > 40 { return vec![]; }
    rows.iter().rev().filter_map(|row| {
        if row.get().len() > 128 * 1024 { return None; }
        project_run(&serde_json::from_str(row.get()).ok()?, root)
    }).take(5).collect()
}

fn short(value: &Value, limit: usize) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= limit
        && !s.chars().any(char::is_control))
}

fn project_run(row: &Value, root: &str) -> Option<Run> {
    let action = &row["action"];
    if !row.as_object()?.keys().all(|key| matches!(key.as_str(),
        "id" | "script" | "command" | "status" | "revision" | "exitCode" | "log" |
        "startedAt" | "endedAt" | "cleanupConfirmed" | "nodeMode" | "terminationReason" | "action"
    )) || !action.as_object()?.keys().all(|key| matches!(key.as_str(),
        "id" | "name" | "definitionRevision" | "cwd" | "shell" | "platform" | "timeoutSeconds"
    )) { return None; }
    short(&row["id"], 500)?;
    short(&action["id"], 200)?;
    let name = short(&action["name"], 80)?;
    let folder = short(&action["cwd"], 32767)?;
    let status = row["status"].as_str()?;
    let started = short(&row["startedAt"], 40)?;
    let command = row["command"].as_str()?;
    let log = row["log"].as_str()?;
    if action["platform"] != "win32" || row["script"] != name
        || !matches!(status, "passed" | "failed" | "cancelled" | "stale" | "interrupted" | "unknown")
        || command.trim().is_empty() || command.encode_utf16().count() > 4500
        || log.encode_utf16().count() > 8000
    {
        return None;
    }
    // The receipt contains an absolute folder. Only display descendants of
    // the held workspace. Never resolve a path, open a file or execute it.
    let root = root.trim_end_matches('\\');
    if folder != root {
        let relative = folder.strip_prefix(root)?.strip_prefix('\\')?;
        if relative.contains(['/', ':']) || relative.split('\\').any(|component| {
            component.is_empty() || component.ends_with(['.', ' '])
        }) { return None; }
    }
    let plain = |text: &str| -> String {
        text.chars().map(|c| match c {
            '\n' | '\t' => c,
            _ if c.is_control() => ' ',
            _ => c,
        }).collect()
    };
    let output = if log.is_empty() { "No output.".to_owned() } else { plain(log) };
    Some(Run {
        label: format!("{name} · {status} · {started}"),
        details: format!("Command\n{}\nFolder\n{folder}\nSaved output excerpt\n{output}", plain(command)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn receipt(i: usize) -> Value {
        let name = format!("Build {i}");
        json!({
            "id":format!("run-{i}"), "script":name, "command":"node build.js",
            "startedAt":"2026-12-10T12:00:00.000Z", "log":format!("output {i}"),
            "status":"passed","action":{"name":name,"id":"build","platform":"win32",
                "cwd":r"C:\project\tools","definitionRevision":"old"}
        })
    }

    fn history(rows: Vec<Value>) -> Vec<Run> {
        let task = json!({"id":"chat","projectId":"p","check":receipt(77),"checkReceipts":rows});
        recent(&task.to_string(), "p", "chat", r"C:\project")
    }

    #[test]
    fn named_action_history_is_newest_first_and_separate_from_checks() {
        let mut rows = (0..7).map(receipt).collect::<Vec<_>>();
        rows.push(json!({"script":"Build 6","status":"passed","log":"test"}));
        let runs = history(rows);
        assert_eq!(runs.len(), 5);
        assert!(runs[0].label.starts_with("Build 6"));
        assert!(runs[4].label.starts_with("Build 2"));
        assert!(runs[0].details.contains(r"C:\project\tools"));
        assert!(runs[0].details.contains("node build.js"));
        assert!(runs[0].details.contains("output 6"));
    }

    #[test]
    fn named_action_history_rejects_foreign_or_interactive_rows() {
        let task = json!({"id":"chat","projectId":"p","checkReceipts":[receipt(1)]});
        assert!(recent(&task.to_string(), "p", "other", r"C:\project").is_empty());
        assert!(recent(&task.to_string(), "other", "chat", r"C:\project").is_empty());
        for folder in [r"C:\project-2", r"C:\project\..\other", r"C:\project\sub/../other"] {
            let mut row = receipt(1);
            row["action"]["cwd"] = json!(folder);
            assert!(history(vec![row]).is_empty());
        }
        let mut interactive = receipt(1);
        interactive["interactive"] = json!(true);
        let mut oversized = receipt(2);
        oversized["log"] = json!("x".repeat(8001));
        let mut running = receipt(3);
        running["status"] = json!("running");
        assert!(history(vec![interactive, oversized, running]).is_empty());
    }
}
