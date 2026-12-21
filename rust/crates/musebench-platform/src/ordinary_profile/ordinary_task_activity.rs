// Bounded, content-free summaries of task-owned saved activity observations.

const ACTIVITY_SCAN_LIMIT: usize = 10_000;

fn activity_owned(row: &Value, owner: &Owner<'_>) -> bool {
    if !row.is_object() || row["taskId"].as_str() != Some(owner.task) {
        return false;
    }
    for (key, expected) in [
        ("projectId", Some(owner.project)),
        ("root", Some(owner.root)),
        ("sessionId", owner.session),
        ("nativeSessionId", owner.session),
    ] {
        if let Some(value) = row.get(key) {
            if value.is_null() && matches!(key, "sessionId" | "nativeSessionId") {
                continue;
            }
            if !expected.is_some_and(|id| value.as_str() == Some(id)) {
                return false;
            }
        }
    }
    true
}

fn activity_event_label(row: &Value) -> Option<&'static str> {
    match (row["source"].as_str()?, row["kind"].as_str()?) {
        ("run", "run_completed") => Some("Saved run completion"),
        ("run", "run_stopped") => Some("Saved run stop"),
        ("run", "run_attention") => Some("Saved run attention"),
        ("run", "response_requested") => Some("Saved input request"),
        ("run", "approval_requested") => Some("Saved approval request"),
        ("check", "check_passed") => Some("Saved check passed"),
        ("check", "check_failed") => Some("Saved check failed"),
        ("check", "check_stopped") => Some("Saved check stopped"),
        ("check", "check_stale") => Some("Saved check became stale"),
        _ => None,
    }
}

fn saved_activity(
    work: &Value,
    inbox: &Value,
    owner: &Owner<'_>,
    records: &mut Records,
    deadline: Instant,
) -> Result<Vec<String>, ReadError> {
    let mut facts = Vec::new();
    for (value, source) in [(work, "work"), (inbox, "inbox")] {
        let Some(rows) = value.as_array() else {
            facts.push(if source == "work" {
                "Live work activity is not available in saved history.".into()
            } else {
                "Recent saved inbox activity is unavailable.".into()
            });
            continue;
        };
        if rows.len() > ACTIVITY_SCAN_LIMIT {
            facts.push(format!("Saved {source} activity exceeds the review limit."));
            continue;
        }
        let mut matched = 0usize;
        let mut unrecognized = 0usize;
        let mut unread = 0usize;
        let mut unread_unknown = 0usize;
        for (index, row) in rows.iter().enumerate() {
            if index % 64 == 0 && Instant::now() >= deadline {
                return Err(ReadError::Stale);
            }
            if !activity_owned(row, owner) {
                continue;
            }
            matched += 1;
            if source == "work" {
                let label = match row["kind"].as_str() {
                    Some("run") => "Saved work run observation",
                    Some("check") => "Saved work check observation",
                    _ => {
                        unrecognized += 1;
                        continue;
                    }
                };
                records.add(
                    label,
                    row,
                    &[("canStop", "stop was offered"), ("at", "recorded")],
                );
            } else {
                let Some(label) = activity_event_label(row) else {
                    unrecognized += 1;
                    continue;
                };
                let read = match row.get("readAt") {
                    Some(Value::Null) => {
                        unread += 1;
                        Some(false)
                    }
                    Some(value) if timestamp(value).is_some() => Some(true),
                    _ => {
                        unread_unknown += 1;
                        None
                    }
                };
                let mut safe = json!({"at":row["at"]});
                if let Some(read) = read {
                    safe["read"] = json!(read);
                }
                records.add(label, &safe, &[("at", "recorded"), ("read", "read")]);
            }
        }
        if source == "work" {
            facts.push(format!("Saved work observations for this chat: {matched}. These are historical, not live status."));
        } else {
            facts.push(format!("{matched} recent events in this chat · {unread} recognized unread · {unread_unknown} with unknown read status. The inbox covers up to 200 events across chats over 30 days."));
        }
        if unrecognized != 0 {
            facts.push(format!("{unrecognized} matching {source} records have unrecognized states and were not shown."));
        }
    }
    Ok(facts)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_activity_filters_owner_and_never_exposes_private_fields() {
    let owner = Owner {
        project: "project",
        task: "task",
        root: "root",
        session: None,
    };
    let work = json!([{"taskId":"task","projectId":"project","kind":"run","canStop":true,
        "label":"private label","id":"private id"},
        {"taskId":"foreign","projectId":"project","kind":"check"},
        {"taskId":"task","projectId":"foreign","kind":"check"},
        {"taskId":"task","projectId":null,"kind":"check"}]);
    let inbox = json!([{"taskId":"task","source":"run","kind":"run_completed",
        "at":"2026-01-02T03:04:05.000Z","readAt":null,"title":"private title"},
        {"taskId":"task","source":"check","kind":"not-known","readAt":null},
        {"taskId":"task","root":"other","source":"run","kind":"run_completed"}]);
    let mut records = Records {
        start: 0,
        total: 0,
        rows: Vec::new(),
    };
    let facts = saved_activity(
        &work,
        &inbox,
        &owner,
        &mut records,
        Instant::now() + std::time::Duration::from_secs(1),
    )
    .unwrap();
    assert_eq!(records.total, 2);
    assert!(facts.iter().any(|s| s.contains("1 recognized unread")));
    assert!(facts.iter().any(|s| s.contains("unrecognized")));
    assert!(!format!("{facts:?}{:?}", records.rows).contains("private"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_activity_reports_unavailable_and_bounded_inputs() {
    let owner = Owner {
        project: "p",
        task: "t",
        root: "r",
        session: None,
    };
    let mut records = Records {
        start: 0,
        total: 0,
        rows: Vec::new(),
    };
    let oversized = Value::Array(vec![Value::Null; ACTIVITY_SCAN_LIMIT + 1]);
    let facts = saved_activity(
        &Value::Null,
        &oversized,
        &owner,
        &mut records,
        Instant::now() + std::time::Duration::from_secs(1),
    )
    .unwrap();
    assert!(facts[0].contains("not available"));
    assert!(facts[1].contains("exceeds"));
    assert_eq!(records.total, 0);
}
