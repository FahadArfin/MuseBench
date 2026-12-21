//! Recover the public saved-chat index independently of all execution state.
//! A task row can outlive its sidebar membership. Only source members may
//! appear in the recovered index, never every row in the tasks table.
use super::{fail, ident, json, keep, BTreeMap, BTreeSet, Budget, Result, StorageError, Value};

const LINK_FIELDS: &[&str] = &[
    "kind", "context", "parentTaskId", "parentTitle", "createdAt", "messageId",
];

pub(super) fn detach_lineage(task: &mut Value) -> Result<()> {
    let link = &task["chatRelation"];
    let default_origin = if link.is_null() {
        "initial"
    } else {
        let origin = match (link["kind"].as_str(), link["context"].as_str()) {
            (Some("side"), Some("fresh")) if task["forkedFrom"].is_null() => "placeholder",
            (Some("fork"), Some("retained" | "native")) => "history",
            _ => return fail("UNSUPPORTED"),
        };
        let label = |key: &str, max: usize| {
            link[key].as_str().is_some_and(|s| {
                !s.trim().is_empty() && !s.contains('\0') && s.encode_utf16().count() <= max
            })
        };
        if !label("parentTaskId", 200)
            || link["parentTaskId"] == task["id"]
            || !label("parentTitle", 100)
            || !label("createdAt", 80)
            || (link.get("messageId").is_some() && !label("messageId", 200))
            || (!task["forkedFrom"].is_null() && task["forkedFrom"] != link["parentTaskId"])
        {
            return fail("CORRUPT");
        }
        // The historical origin of a native fork remains display provenance.
        // Never copy a receipt, a session ID or an executable continuation.
        let relation = keep(link, LINK_FIELDS);
        task["chatRelation"] = relation;
        origin
    };
    if !task["forkedFrom"].is_null()
        && (task["forkedFrom"].as_str().is_none_or(|s| !ident(s)) || task["forkedFrom"] == task["id"])
    {
        return fail("CORRUPT");
    }
    if !matches!(task["requestOrigin"].as_str(), Some("initial" | "history" | "placeholder")) {
        task["requestOrigin"] = json!(default_origin);
    }
    Ok(())
}

fn summary(task: &Value) -> Result<Value> {
    for (key, limit) in [
        ("title", 4096), ("mode", 64), ("createdAt", 128),
        ("updatedAt", 128), ("archivedAt", 128),
    ] {
        if !task[key].is_null()
            && task[key].as_str().is_none_or(|s| s.len() > limit || s.contains('\0'))
        {
            return fail("UNSUPPORTED");
        }
    }
    for key in ["archived", "pinned"] {
        if !task[key].is_null() && !task[key].is_boolean() {
            return fail("CORRUPT");
        }
    }
    let mut row = keep(task, &[
        "id", "projectId", "title", "mode", "createdAt", "updatedAt", "forkedFrom",
    ]);
    row["chatRelation"] = task["chatRelation"].clone();
    row["archivedAt"] = task["archivedAt"].clone();
    row["archived"] = Value::Bool(task["archived"] == true);
    row["pinned"] = Value::Bool(task["pinned"] == true);
    row["acceptedRevision"] = Value::Null;
    row["runtimeBusy"] = Value::Bool(false);
    row["runtimeComplete"] = Value::Bool(false);
    row["runtimeStatus"] = json!("unavailable");
    Ok(row)
}

pub(super) fn restore(
    app: &mut Value,
    original: &Value,
    tasks: &[(String, Value)],
    projects: &BTreeSet<String>,
    budget: &Budget,
) -> Result<()> {
    let by_id: BTreeMap<_, _> = tasks.iter().map(|(id, task)| (id.as_str(), task)).collect();
    let selected = original.get("task").filter(|v| !v.is_null());
    let source = match original.get("tasks") {
        Some(Value::Array(rows)) => rows.as_slice(),
        // Older snapshots can identify a selection without a public index.
        None => selected.map_or(&[][..], std::slice::from_ref),
        _ => return fail("UNSUPPORTED"),
    };
    if source.len() > tasks.len() {
        return fail("CONFLICT");
    }
    let mut members = BTreeMap::new();
    let mut per_project = BTreeMap::new();
    let mut rows = Vec::with_capacity(source.len());
    for entry in source {
        budget.check()?;
        let id = entry["id"].as_str().ok_or(StorageError("CORRUPT"))?;
        let task = *by_id.get(id).ok_or(StorageError("CONFLICT"))?;
        let project = task["projectId"].as_str().ok_or(StorageError("CORRUPT"))?;
        if entry["projectId"] != project
            || (!entry["archived"].is_null() && !entry["archived"].is_boolean())
            || (entry["archived"] == true) != (task["archived"] == true)
            || entry.get("chatRelation").is_some_and(|link| {
                if link.is_null() {
                    !task["chatRelation"].is_null()
                } else {
                    keep(link, LINK_FIELDS) != task["chatRelation"]
                }
            })
            || members.insert(id, task).is_some()
        {
            return fail("CONFLICT");
        }
        let count = per_project.entry(project).or_insert(0usize);
        *count += 1;
        if *count > 25_000 {
            // Match the native saved-chat library's per-project bound.
            return fail("UNSUPPORTED");
        }
        rows.push(summary(task)?);
    }
    app["task"] = if let Some(selection) = selected {
        let task = selection["id"].as_str()
            .and_then(|id| members.get(id).copied())
            .ok_or(StorageError("CONFLICT"))?;
        if selection["projectId"] != task["projectId"]
            || task["projectId"] != app["activeProject"]["id"]
        {
            return fail("CONFLICT");
        }
        task.clone()
    } else {
        Value::Null
    };
    // Keep the original sequence for timestamp ties. Per-section ranks have
    // last-occurrence precedence in both the original and native readers.
    app["tasks"] = Value::Array(rows);
    let mut orders = serde_json::Map::new();
    if let Some(sections) = original["sidebarOrder"].as_object() {
        for (section, order) in sections {
            budget.check()?;
            let owner = section.strip_prefix("project:").filter(|p| projects.contains(*p));
            if owner.is_none() && !matches!(section.as_str(), "projects" | "pinned" | "recents") {
                continue;
            }
            let Some(ids) = order.as_array() else { continue };
            let mut seen = BTreeSet::new();
            let mut ranks = Vec::new();
            for id in ids.iter().rev().filter_map(Value::as_str) {
                let belongs = match section.as_str() {
                    "projects" => projects.contains(id),
                    "pinned" => members.get(id).is_some_and(|t| t["pinned"] == true),
                    "recents" => members.get(id).is_some_and(|t| t["pinned"] != true),
                    _ => members.get(id).is_some_and(|t| t["projectId"].as_str() == owner),
                };
                if belongs && seen.insert(id) {
                    ranks.push(json!(id));
                }
            }
            ranks.reverse();
            orders.insert(section.clone(), Value::Array(ranks));
        }
    }
    app["sidebarOrder"] = Value::Object(orders);
    budget.check()
}
