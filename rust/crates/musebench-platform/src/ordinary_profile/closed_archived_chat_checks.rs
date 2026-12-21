// A direct project check has one terminal receipt in the task, an output
// with the same ID, and possibly one retained activity event. No command is
// reconstructed or run. Other execution and recovery stores stay ineligible.
use super::super::super::project_check_record::tail as check_tail;

fn check_kind(receipt: &Value) -> Result<&'static str> {
    Ok(match receipt["status"].as_str() {
        Some("passed") if receipt["exitCode"] == 0 => "check_passed",
        Some("failed") => "check_failed",
        Some("cancelled") => "check_stopped",
        Some("stale") => "check_stale",
        _ => return Err(Unsupported),
    })
}

fn terminal_check(db: &Connection, row: &Value, max_log: usize) -> Result<()> {
    check_kind(row)?;
    if !row.as_object().is_some_and(|fields| fields.len() == 12 && fields.keys().all(|key| matches!(key.as_str(),
        "id" | "script" | "command" | "status" | "revision" | "exitCode" | "log" |
        "startedAt" | "endedAt" | "cleanupConfirmed" | "nodeMode" | "terminationReason"
    ))) || row["nodeMode"] != "direct-node-v1" || row["cleanupConfirmed"] != true
        || !matches!(row["terminationReason"].as_str(), Some("rootExit" | "stop"))
        || !row["exitCode"].is_null() && row["exitCode"].as_u64().is_none_or(|n| n > u32::MAX as u64)
        || row["id"].as_str().is_none_or(|s| !local_id(s))
        || row["revision"].as_str().is_none_or(|s| s.len() != 64
            || !s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')))
        || row["script"].as_str().is_none_or(|s| s.is_empty() || s.len() > 400 || s.chars().any(char::is_control))
        || row["command"].as_str().is_none_or(|s| !s.starts_with("Direct Node (") || s.len() > 32768 || s.contains('\0'))
        || row["log"].as_str().is_none_or(|s| s.contains('\0') || s.encode_utf16().count() > max_log)
    { return Err(Unsupported); }
    let times: bool = db.query_row(
        "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1)=?1 AND strftime('%Y-%m-%dT%H:%M:%fZ',?2)=?2
         AND ?1<=?2", params![row["startedAt"].as_str(),row["endedAt"].as_str()], |r|r.get(0),
    )?;
    if !times { return Err(Unsupported); }
    Ok(())
}

fn checked_receipts<'a>(db: &Connection, task: &'a Value) -> Result<BTreeMap<&'a str, &'a Value>> {
    let mut checks = BTreeMap::new();
    if task["check"].is_null() && empty(&task["checkReceipts"]) { return Ok(checks); }
    let rows = task["checkReceipts"].as_array().filter(|rows| (1..=40).contains(&rows.len())).ok_or(Unsupported)?;
    let current = &task["check"];
    terminal_check(db, current, 65_536)?;
    for receipt in rows {
        terminal_check(db, receipt, 8_000)?;
        let id = receipt["id"].as_str().ok_or(Unsupported)?;
        if checks.insert(id, receipt).is_some() { return Err(Unsupported); }
    }
    let last = rows.last().ok_or(Unsupported)?;
    let mut cached = current.clone();
    cached["log"] = json!(check_tail(current["log"].as_str().ok_or(Unsupported)?, 8_000));
    // A later project refresh invalidates the displayed result but leaves
    // the original receipt, output and notification at their settled status.
    if cached["status"] == "stale" && cached["revision"] != task["revision"] {
        cached["status"] = last["status"].clone();
    }
    if &cached != last { return Err(Stale); }
    Ok(checks)
}

pub(super) fn settled_check_target(db: &Connection, task: &Value, app: &Value) -> Result<()> {
    if checked_receipts(db, task)?.is_empty() { return Err(Unsupported); }
    // The projection stays in memory and is used solely to run the existing
    // exclusion checks on every field other than the verified check records.
    let mut rest = task.clone();
    rest["check"] = Value::Null;
    rest["checkReceipts"] = json!([]);
    local_metadata_target(db, &rest, app)
}

fn check_output(
    current: &Value, receipt: &Value, label: &str, body: &str, received: &str, status: &str,
) -> Result<()> {
    let command = receipt["command"].as_str().ok_or(Unsupported)?;
    let short = String::from_utf16_lossy(&command.encode_utf16().take(200).collect::<Vec<_>>());
    let length = received.parse::<usize>().map_err(|_| Unsupported)?;
    if label != short || length > 1_048_576 || body.contains('\0')
        || body.encode_utf16().count() != length || receipt["status"] != status
    { return Err(Stale); }
    // The timeout suffix in the output has an extra product prefix.
    let log = if receipt["terminationReason"] == "stop" {
        body.strip_suffix("\n[MuseBench] Project command timed out.")
            .map(|base| format!("{base}\nProject command timed out."))
    } else { None };
    let full = log.as_deref().unwrap_or(body);
    if receipt["log"] != check_tail(full, 8_000)
        || current["id"] == receipt["id"] && current["log"] != check_tail(full, 65_536)
    {
        return Err(Stale);
    }
    Ok(())
}

fn check_event(task: &str, receipt: &Value, event: &str, kind: &str, at: &str) -> Result<()> {
    let key = json!([task, "check", receipt["id"], kind, ""]);
    if kind != check_kind(receipt)? || receipt["endedAt"] != at
        || format!("{:x}", Sha256::digest(key.to_string().as_bytes())) != event
    { return Err(Stale); }
    Ok(())
}
