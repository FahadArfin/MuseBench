// Read-only review facts. Never return source text, paths, identifiers or logs.
fn saved_review(
    task: &Value,
    checkpoints: &Value,
    owner: &Owner<'_>,
    records: &mut Records,
    deadline: Instant,
) -> Result<Vec<String>, ReadError> {
    const LIMIT: usize = 100_000;
    fn revision(value: &Value) -> Option<&str> {
        value
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 800 && !s.chars().any(char::is_control))
    }
    fn relation(value: &Value, current: Option<&str>) -> &'static str {
        if value.is_null() {
            "not recorded"
        } else if let Some(value) = revision(value) {
            if current.is_some_and(|v| v == value) {
                "matches saved revision"
            } else if current.is_some() {
                "differs from saved revision"
            } else {
                "recorded · saved revision unavailable"
            }
        } else {
            "unsupported"
        }
    }
    fn status(v: &Value) -> &'static str {
        match v.as_str() {
            Some("passed") => "passed",
            Some("failed") => "failed",
            Some("cancelled") => "cancelled",
            Some("stale") => "stale",
            Some("running") => "running",
            Some("interrupted") => "interrupted",
            Some("unknown") => "unknown",
            Some("pending") => "pending",
            _ => "unsupported",
        }
    }
    fn content(v: Option<&Value>) -> String {
        match v {
            None | Some(Value::Null) => "not recorded".into(),
            Some(Value::String(s)) => format!("inline · {} UTF-16 units", s.encode_utf16().count()),
            Some(value) if value["kind"] == "contentRef" => {
                match (value["bytes"].as_u64(), value["characters"].as_u64()) {
                    (Some(b), Some(c)) => format!("stored reference · {b} bytes · {c} characters"),
                    (Some(b), None) => format!("stored reference · {b} bytes"),
                    _ => "stored reference · length unavailable".into(),
                }
            }
            Some(_) => "unsupported".into(),
        }
    }
    fn push(records: &mut Records, row: String) {
        records.total += 1;
        if records.total > records.start && records.rows.len() < PAGE {
            records.rows.push(row);
        }
    }
    if Instant::now() >= deadline {
        return Err(ReadError::Compatibility);
    }
    let current = revision(&task["revision"]);
    let mut facts = vec![
        format!(
            "Saved revision · {}",
            if current.is_some() {
                "recorded"
            } else {
                "missing or unsupported"
            }
        ),
        format!(
            "Baseline · {}",
            relation(&task["baselineRevision"], current)
        ),
        format!("Preview · {}", relation(&task["previewRevision"], current)),
        format!(
            "Accepted · {}",
            relation(&task["acceptedRevision"], current)
        ),
    ];
    facts.push(format!(
        "Plan approval · {}",
        match task.get("planApproved").and_then(Value::as_bool) {
            Some(true) => "approved",
            Some(false) => "not approved",
            None => "not recorded or unsupported",
        }
    ));
    let check = &task["check"];
    if check.is_null() {
        facts.push("Current check · not recorded".into());
    } else if check.is_object() {
        facts.push(format!(
            "Current check · {} · {}",
            status(&check["status"]),
            relation(&check["revision"], current)
        ));
    } else {
        facts.push("Current check · unsupported".into());
    }
    let mut scanned = 0usize;
    let mut tick = || -> Result<(), ReadError> {
        scanned += 1;
        if scanned > LIMIT || Instant::now() >= deadline {
            Err(ReadError::Compatibility)
        } else {
            Ok(())
        }
    };
    match task.get("changes") {
        None | Some(Value::Null) => facts.push("Saved changes · not recorded".into()),
        Some(Value::Array(items)) => {
            if items.len() > LIMIT {
                return Err(ReadError::Compatibility);
            }
            facts.push(format!("Saved changes · {}", items.len()));
            for item in items {
                tick()?;
                if !item.is_object() {
                    push(records, "Change · unsupported record".into());
                    continue;
                }
                let kind = match item["status"].as_str() {
                    Some("added") => "added",
                    Some("modified") => "modified",
                    Some("deleted") => "deleted",
                    Some("removed") => "removed",
                    _ => "unsupported",
                };
                let omitted = match item.get("omitted").and_then(Value::as_bool) {
                    Some(true) => "yes",
                    Some(false) => "no",
                    None => "unknown",
                };
                let binary = match item.get("binary").and_then(Value::as_bool) {
                    Some(true) => "yes",
                    Some(false) => "no",
                    None => "unknown",
                };
                push(records,format!("Change · {kind} · omitted {omitted} · binary {binary} · before {} · after {} · {}",content(item.get("before")),content(item.get("after")),relation(&item["revision"],current)));
            }
        }
        Some(_) => facts.push("Saved changes · unsupported".into()),
    }
    match task.get("checkReceipts") {
        None | Some(Value::Null) => facts.push("Check receipts · not recorded".into()),
        Some(Value::Array(items)) => {
            if items.len() > LIMIT {
                return Err(ReadError::Compatibility);
            }
            facts.push(format!("Check receipts · {}", items.len()));
            for item in items.iter().rev() {
                tick()?;
                if !owner.matches_task(item) {
                    continue;
                }
                push(
                    records,
                    format!(
                        "Check receipt · {} · {}",
                        status(&item["status"]),
                        relation(&item["revision"], current)
                    ),
                );
            }
        }
        Some(_) => facts.push("Check receipts · unsupported".into()),
    }
    match checkpoints {
        Value::Null => facts.push("Checkpoints · not recorded".into()),
        Value::Array(items) => {
            if items.len() > 1_000 {
                return Err(ReadError::Compatibility);
            }
            let mut owned = 0usize;
            for item in items {
                tick()?;
                if item["taskId"] != owner.task || !owner.matches_task(item) {
                    continue;
                }
                owned += 1;
                let at = timestamp(&item["createdAt"])
                    .map(|s| format!(" · created {s}"))
                    .unwrap_or_default();
                push(
                    records,
                    format!("Checkpoint · {}{at}", relation(&item["revision"], current)),
                );
            }
            facts.push(format!("Matching saved checkpoints · {owned}"));
        }
        _ => facts.push("Checkpoints · unsupported".into()),
    }
    Ok(facts)
}

#[cfg(test)]
#[test]
fn saved_review_redacts_content_and_filters_checkpoint_owner() {
    let owner = Owner {
        project: "p",
        task: "t",
        root: "private-root",
        session: None,
    };
    let task = json!({"revision":"secret-revision","baselineRevision":"secret-revision","planApproved":true,
        "changes":[{"path":"secret-path","status":"modified","revision":"secret-revision","omitted":false,"before":"private text","after":{"kind":"contentRef","bodyRef":"secret-ref","bytes":15,"characters":12}}],
        "check":{"status":"passed","revision":"secret-revision","log":"secret-log"},
        "checkReceipts":[{"taskId":"t","status":"passed","revision":"secret-revision","command":"secret-command"}]});
    let checkpoints = json!([{"taskId":"t","projectId":"p","revision":"secret-revision","title":"secret-title"},{"taskId":"other","revision":"secret-revision"}]);
    let mut records = Records {
        start: 0,
        total: 0,
        rows: vec![],
    };
    let facts = saved_review(
        &task,
        &checkpoints,
        &owner,
        &mut records,
        Instant::now() + std::time::Duration::from_secs(1),
    )
    .unwrap();
    let all = format!("{facts:?}{:?}", records.rows);
    assert!(!all.contains("secret") && !all.contains("private"));
    assert!(all.contains("stored reference · 15 bytes · 12 characters"));
    assert!(all.contains("Matching saved checkpoints · 1"));
    assert_eq!(records.total, 3);
}

#[cfg(test)]
#[test]
fn saved_review_reports_missing_and_bounds() {
    let owner = Owner {
        project: "p",
        task: "t",
        root: "r",
        session: None,
    };
    let mut records = Records {
        start: 0,
        total: 0,
        rows: vec![],
    };
    let facts = saved_review(
        &json!({}),
        &Value::Null,
        &owner,
        &mut records,
        Instant::now() + std::time::Duration::from_secs(1),
    )
    .unwrap();
    assert!(facts.iter().any(|s| s.contains("not recorded")));
    assert!(saved_review(
        &json!({"changes":vec![Value::Null;100_001]}),
        &Value::Null,
        &owner,
        &mut records,
        Instant::now() + std::time::Duration::from_secs(1)
    )
    .is_err());
    assert!(saved_review(
        &json!({}),
        &Value::Null,
        &owner,
        &mut records,
        Instant::now()
    )
    .is_err());
}
