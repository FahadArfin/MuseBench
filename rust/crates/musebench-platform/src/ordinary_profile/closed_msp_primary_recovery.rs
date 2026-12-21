pub(in super::super) fn unmatched_accepted(
    basis: &Basis,
    restored: Option<&restoration::RetainedTurn>,
) -> Result<Option<restoration::RetainedTurn>> {
    let mut result = None;
    for run in &basis.retained {
        if restored.is_some_and(|owner| owner.turn == run.turn) {
            continue;
        }
        let receipt: Value = serde_json::from_str(&run.receipt).map_err(|_| Unsupported)?;
        if receipt["phase"] == "running"
            && receipt["acceptance"] == "accepted"
            && receipt["nativeRecovery"]["owner"] == OWNER
        {
            if result.replace(run.clone()).is_some() {
                return Err(Stale);
            }
        }
    }
    Ok(result)
}
// An idle or different active turn on a newly authenticated peer cannot prove how
// an earlier accepted run ended. Preserve the original turn and its message IDs.
pub(in super::super) fn interrupt_accepted(
    db: &Connection,
    task: &mut Value,
    owner: &restoration::RetainedTurn,
    session: &str,
) -> Result<()> {
    let receipt: Value = serde_json::from_str(&owner.receipt).map_err(|_| Unsupported)?;
    let marker = &receipt["nativeRecovery"];
    let root = task["nativeSession"]["root"].as_str().ok_or(Stale)?;
    let task_id = task["id"].as_str().ok_or(Stale)?;
    if receipt["id"] != owner.prompt
        || receipt["taskId"] != task_id
        || receipt["phase"] != "running"
        || receipt["result"] != "unknown"
        || receipt["acceptance"] != "accepted"
        || receipt["runId"] != owner.turn
        || receipt["nativeSessionId"] != session
        || marker["owner"] != OWNER
        || marker["version"] != 1
        || marker["projectId"] != task["projectId"]
        || marker["taskId"] != task_id
        || marker["sessionId"] != session
        || marker["promptId"] != owner.prompt
        || marker["commandId"].as_str().is_none_or(|id| !uuid_v7(id))
    {
        return Err(Stale);
    }
    let capture_raw:String=db.query_row("SELECT json FROM run_changes WHERE task_id=?1 AND run_id=?2 AND length(CAST(json AS BLOB))<=?3",params![task_id,owner.prompt,MEMBERS_LIMIT],|r|r.get(0))?;
    let capture: Value = serde_json::from_str(&capture_raw).map_err(|_| Unsupported)?;
    if capture["status"] != "pending"
        || capture["taskId"] != task_id
        || capture["runId"] != owner.prompt
        || capture["root"] != root
        || marker["baselineHash"] != digest(&capture["baseline"].to_string())
    {
        return Err(Stale);
    }
    let saved = Orphan {
        id: owner.prompt.clone(),
        receipt_raw: owner.receipt.clone(),
        receipt,
        capture_raw,
        capture,
    };
    interrupt(db,task,saved,"The retained Muse session reopened without the previously accepted turn. Its outcome is unknown.")
}
