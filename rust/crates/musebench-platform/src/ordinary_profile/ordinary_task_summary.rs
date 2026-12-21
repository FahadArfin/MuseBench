// Bounded, content-free facts about the selected saved chat.
// Included by ordinary_saved_task_details.rs after its common reader helpers.

fn saved_summary(
    task: &Value,
    summary: &Value,
    draft: &Value,
    records: &mut Records,
) -> Result<Vec<String>, ReadError> {
    const MAX_CRITERIA: usize = 20;
    fn text_fact(value: Option<&Value>, max: usize) -> String {
        match value {
            None | Some(Value::Null) => "not recorded".into(),
            Some(Value::String(s)) if s.contains('\0') => "invalid".into(),
            Some(Value::String(s)) => {
                let units = s.encode_utf16().count();
                if units > max {
                    "over the supported limit".into()
                } else if s.trim().is_empty() {
                    "empty".into()
                } else {
                    format!("present ({units} UTF-16 units)")
                }
            }
            Some(v) if v.is_object() && v["kind"] == "contentRef" => {
                "stored separately · not read here".into()
            }
            Some(_) => "unavailable or invalid".into(),
        }
    }
    fn revision(value: &Value) -> Option<&str> {
        value.as_str().filter(|s| {
            matches!(s.len(), 40 | 64)
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    }
    fn count(value: &Value, field: &str) -> String {
        match value.get(field) {
            None => "not recorded".into(),
            Some(Value::Array(items)) if items.len() <= 128 => items.len().to_string(),
            Some(Value::Array(_)) => "over the supported limit".into(),
            _ => "unavailable or invalid".into(),
        }
    }
    let mut facts = Vec::new();
    let mode = match task["mode"].as_str() {
        Some("manual") => "manual",
        Some("muse") => "Muse",
        _ => "unknown",
    };
    let archived = match task["archived"].as_bool() {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    let pinned = match summary["pinned"].as_bool() {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    facts.push(format!(
        "Saved chat · mode {mode} · archived {archived} · pinned {pinned}"
    ));
    let mut dates = Vec::new();
    for (key, label) in [("createdAt", "created"), ("updatedAt", "updated")] {
        if task[key]
            .as_str()
            .is_some_and(musebench_core::work::document::utc_timestamp)
        {
            if let Some(date) = timestamp(&task[key]) {
                dates.push(format!("{label} {date} UTC"));
            }
        }
    }
    line(&mut facts, "Saved dates", dates);
    facts.push(format!(
        "Request · {}",
        text_fact(task.get("request"), 12_000)
    ));
    let approved = match task["planApproved"].as_bool() {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    facts.push(format!(
        "Plan · {} · approved {approved}",
        text_fact(task.get("plan"), 16_000)
    ));
    match task.get("criteria") {
        None | Some(Value::Null) => facts.push("Criteria · not recorded".into()),
        Some(Value::Array(items)) if items.len() <= MAX_CRITERIA => {
            facts.push(format!("Criteria · {} items", items.len()));
            for (index, item) in items.iter().enumerate() {
                records.total = records
                    .total
                    .checked_add(1)
                    .ok_or(ReadError::Compatibility)?;
                if records.total > records.start && records.rows.len() < PAGE {
                    records.rows.push(format!(
                        "Criterion {} · {}",
                        index + 1,
                        text_fact(Some(item), 1_000)
                    ));
                }
            }
        }
        Some(Value::Array(_)) => facts.push("Criteria · over the supported limit".into()),
        _ => facts.push("Criteria · unavailable or invalid".into()),
    }
    let current = revision(&task["revision"]);
    let baseline = revision(&task["baselineRevision"]);
    let preview = revision(&task["previewRevision"]);
    let revision_status = if current.is_some() {
        "present"
    } else if task["revision"].is_null() {
        "not recorded"
    } else {
        "unavailable or invalid"
    };
    let base_status = match (baseline, current) {
        (Some(a), Some(b)) if a == b => "matches current",
        (Some(_), Some(_)) => "differs from current",
        (Some(_), None) => "present",
        _ if task["baselineRevision"].is_null() => "not recorded",
        _ => "unavailable or invalid",
    };
    let preview_status = match (preview, current) {
        (Some(a), Some(b)) if a == b => "matches current",
        (Some(_), Some(_)) => "differs from current",
        (Some(_), None) => "present",
        _ if task["previewRevision"].is_null() => "not recorded",
        _ => "unavailable or invalid",
    };
    facts.push(format!(
        "Revision · current {revision_status} · baseline {base_status} · preview {preview_status}"
    ));
    match draft {
        Value::Null => facts.push("Draft · not recorded".into()),
        Value::Object(_) if draft["kind"] == "contentRef" => {
            facts.push("Draft · stored separately · not read here".into())
        }
        Value::Object(_) => {
            let mode = match draft["mode"].as_str() {
                Some("chat") => "chat",
                Some("plan") => "plan",
                _ => "unknown",
            };
            facts.push(format!(
                "Draft · {} · mode {mode}",
                text_fact(draft.get("text"), 16_000)
            ));
            facts.push(format!(
                "Draft attachments · files {} · images {} · annotations {}",
                count(draft, "files"),
                count(draft, "images"),
                count(draft, "annotations")
            ));
        }
        _ => facts.push("Draft · unavailable or invalid".into()),
    }
    Ok(facts)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_summary_is_bounded_and_never_emits_private_fields() {
    let task = json!({"mode":"muse", "request":"private request", "plan":"private plan", "planApproved":false,
        "criteria":["private criterion", ""], "revision":"a".repeat(40), "baselineRevision":"a".repeat(40),
        "previewRevision":"b".repeat(40), "createdAt":"2026-01-01T00:00:00.000Z"});
    let draft = json!({"text":"secret draft", "mode":"plan", "files":[{"path":"private path"}], "images":[], "annotations":[]});
    let mut records = Records {
        start: 0,
        total: 0,
        rows: vec![],
    };
    let facts = saved_summary(&task, &json!({"pinned":false}), &draft, &mut records).unwrap();
    let output = format!("{facts:?}{:?}", records.rows);
    assert!(
        !output.contains("private")
            && !output.contains("secret")
            && !output.contains(&"a".repeat(40))
    );
    assert!(
        output.contains("baseline matches current")
            && output.contains("preview differs from current")
    );
    assert!(output.contains("Criterion 2 · empty") && output.contains("files 1"));
    let mut page = Records {
        start: 1,
        total: 0,
        rows: vec![],
    };
    saved_summary(&task, &json!({}), &Value::Null, &mut page).unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.rows.len(), 1);
    let mut empty = Records {
        start: 0,
        total: 0,
        rows: vec![],
    };
    let facts = saved_summary(
        &json!({"request":{"kind":"contentRef"},"criteria":vec!["x"; 21]}),
        &json!({}),
        &json!({"kind":"contentRef"}),
        &mut empty,
    )
    .unwrap();
    assert!(facts.iter().any(|s| s.contains("stored separately")));
    assert!(facts.iter().any(|s| s.contains("over the supported limit")));
}
