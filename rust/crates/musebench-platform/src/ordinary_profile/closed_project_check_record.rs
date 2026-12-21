use super::*;
pub(super) fn tail(text: &str, limit: usize) -> String {
    let mut used = 0;
    let from = text
        .char_indices()
        .rev()
        .take_while(|(_, ch)| {
            used += ch.len_utf16();
            used <= limit
        })
        .last()
        .map_or(text.len(), |(i, _)| i);
    text[from..].to_owned()
}
fn now(db: &Connection) -> Result<String> {
    Ok(
        db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
            r.get(0)
        })?,
    )
}
pub(super) fn begin(
    db: &Connection,
    t: &mut Value,
    id: &str,
    name: &str,
    command: &str,
    revision: &str,
) -> Result<()> {
    let label =
        format!("Direct Node ({name}; npm lifecycle/PATH/environment not emulated): {command}");
    begin_labeled(db, t, id, name, &label, revision)
}
fn begin_labeled(
    db: &Connection,
    t: &mut Value,
    id: &str,
    name: &str,
    label: &str,
    revision: &str,
) -> Result<()> {
    let task = t["id"].as_str().ok_or(Stale)?.to_owned();
    let at = now(db)?;
    t["check"] = json!({"id":id,"script":name,"command":label,"status":"running","revision":revision,"exitCode":null,"log":"","startedAt":at});
    db.execute(
        "INSERT INTO captured_outputs(task_id,id,label,status) VALUES(?1,?2,?3,'running')",
        params![
            task,
            id,
            String::from_utf16_lossy(&label.encode_utf16().take(200).collect::<Vec<_>>())
        ],
    )?;
    db.execute("UPDATE captured_outputs SET body='',status='expired' WHERE task_id=?1 AND seq NOT IN (SELECT seq FROM captured_outputs WHERE task_id=?1 ORDER BY seq DESC LIMIT 16)",[&task])?;
    db.execute("UPDATE captured_outputs SET body='',status='expired' WHERE seq NOT IN (SELECT seq FROM captured_outputs ORDER BY seq DESC LIMIT 128)",[])?;
    Ok(())
}
pub(super) fn end(
    db: &Connection,
    t: &mut Value,
    id: &str,
    status: &str,
    code: Option<u32>,
    log: &str,
    captured: &str,
    cleanup: bool,
    reason: Option<&str>,
) -> Result<()> {
    finish(
        db,
        t,
        id,
        status,
        code,
        log,
        captured,
        cleanup,
        reason,
        "direct-node-v1",
    )
}

// The tutorial has no process, executable or package command. Its static
// check and captured output are published in a single transaction.
pub(super) fn tutorial(
    db: &Connection,
    t: &mut Value,
    id: &str,
    revision: &str,
    enabled: bool,
    passed: bool,
    log: &str,
) -> Result<()> {
    begin_labeled(
        db,
        t,
        id,
        "test",
        "Willow & Leaf tutorial · Tea filter check",
        revision,
    )?;
    t["check"]["tutorialCheck"] = json!({"revision":revision,"filterEnabled":enabled});
    finish(
        db,
        t,
        id,
        if passed { "passed" } else { "failed" },
        Some(if passed { 0 } else { 1 }),
        log,
        log,
        true,
        Some("completed"),
        "static-tutorial-v1",
    )
}

fn finish(
    db: &Connection,
    t: &mut Value,
    id: &str,
    status: &str,
    code: Option<u32>,
    log: &str,
    captured: &str,
    cleanup: bool,
    reason: Option<&str>,
    mode: &str,
) -> Result<()> {
    let at = now(db)?;
    let task = t["id"].as_str().ok_or(Stale)?.to_owned();
    let check = &mut t["check"];
    check
        .as_object_mut()
        .ok_or(Stale)?
        .remove("nativeCheckOwner");
    check["status"] = status.into();
    check["endedAt"] = at.clone().into();
    check["exitCode"] = json!(code);
    check["log"] = tail(log, 65536).into();
    check["cleanupConfirmed"] = cleanup.into();
    check["nodeMode"] = mode.into();
    if let Some(reason) = reason {
        check["terminationReason"] = json!(reason);
    }
    let mut receipt = check.clone();
    receipt["log"] = tail(log, 8000).into();
    if t["checkReceipts"].is_null() {
        t["checkReceipts"] = json!([]);
    }
    let list = t["checkReceipts"].as_array_mut().ok_or(Unsupported)?;
    list.retain(|r| r["id"] != id);
    list.push(receipt);
    if list.len() > 40 {
        list.drain(..list.len() - 40);
    }
    if db.execute("UPDATE captured_outputs SET status=?3,body=?4,received=?5 WHERE task_id=?1 AND id=?2 AND status='running'",params![task,id,status,captured,captured.encode_utf16().count() as i64])?!=1{return Err(Stale);}
    if let Some(kind) = match status {
        "passed" => Some("check_passed"),
        "failed" => Some("check_failed"),
        "cancelled" => Some("check_stopped"),
        "stale" => Some("check_stale"),
        _ => None,
    } {
        let key = format!(
            "{:x}",
            Sha256::digest(json!([task, "check", id, kind, ""]).to_string().as_bytes())
        );
        db.execute(
            "INSERT OR IGNORE INTO activity_inbox VALUES(?1,?2,'check',?3,?4,?5,NULL)",
            params![key, task, id, kind, at],
        )?;
    }
    Ok(())
}
