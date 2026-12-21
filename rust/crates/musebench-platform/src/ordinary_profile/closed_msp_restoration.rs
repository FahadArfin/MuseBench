use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct RetainedTurn {
    pub(super) turn: String,
    pub(super) prompt: String,
    pub(super) receipt: String,
}

/// The original controller exposes only its 20 newest receipts. It correlates
/// an MSP root turn with BOTH the corresponding execution and task run.
pub(super) fn retained(
    db: &Connection,
    task: &Value,
    prior: Option<&Link>,
) -> Result<(Vec<RetainedTurn>,Option<String>)> {
    let task_id = task["id"].as_str().ok_or(Unsupported)?;
    let mut stmt = db.prepare(
        "SELECT id, CASE WHEN length(CAST(json AS BLOB))<=65536 THEN json END
         FROM execution_receipts WHERE task_id=?1 ORDER BY rowid DESC LIMIT 20",
    )?;
    let rows = stmt.query_map([task_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
    })?;
    let mut retained = Vec::new();
    for row in rows {
        let (id, raw) = row?;
        let raw = raw.ok_or(Unsupported)?;
        let receipt: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
        if receipt["taskId"] != task_id || receipt["id"] != id {
            return Err(Unsupported);
        }
        let Some(session) = prior else { continue };
        if receipt["nativeSessionId"] != session.id
            || receipt["result"] != "unknown"
            || !matches!(receipt["phase"].as_str(), Some("running" | "settled"))
            || !matches!(receipt["acceptance"].as_str(), Some("unknown" | "accepted"))
            || receipt["delivery"] == "submitted"
        {
            continue;
        }
        let Some(turn) = receipt["runId"].as_str().filter(|id| valid_session(id)) else {
            continue;
        };
        let mut runs = task["runs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["id"] == id || r["runId"] == turn);
        let Some(run) = runs.next() else { continue };
        if runs.next().is_some()
            || run["id"] != id
            || run["promptId"] != id
            || run["runId"] != turn
            || !matches!(
                run["status"].as_str(),
                Some("waiting" | "working" | "interrupted")
            )
        {
            continue;
        }
        if retained.iter().any(|r: &RetainedTurn| r.turn == turn) {
            return Err(Unsupported);
        }
        retained.push(RetainedTurn {
            turn: turn.into(),
            prompt: id,
            receipt: raw,
        });
    }
    // Reject concurrent or unrecognized execution, including rows beyond the visible 20.
    let unresolved:i64=db.query_row("SELECT COUNT(*) FROM execution_receipts WHERE task_id=?1 AND
        (json_extract(json,'$.phase') IS NOT 'settled' OR json_extract(json,'$.delivery')='submitted')",[task_id],|r|r.get(0))?;
    let active = retained
        .iter()
        .filter(|r| {
            serde_json::from_str::<Value>(&r.receipt).is_ok_and(|v| v["phase"] == "running")
        })
        .count();
    let dispatched = if unresolved > active as i64 { primary::records::dispatched(db,task,prior)? } else { None };
    if unresolved != active as i64 + i64::from(dispatched.is_some()) || unresolved > 1 {
        return Err(Unsupported);
    }
    Ok((retained,dispatched))
}

pub(super) fn mark_running(
    db: &Connection,
    task: &mut Value,
    owner: &RetainedTurn,
    waiting: bool,
) -> Result<()> {
    let now: String = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
        r.get(0)
    })?;
    let task_id = task["id"].as_str().ok_or(Unsupported)?.to_owned();
    let mut receipt: Value = serde_json::from_str(&owner.receipt).map_err(|_| Unsupported)?;
    receipt["phase"] = json!("running");
    receipt["result"] = json!("unknown");
    // A successful restoration proves the root turn and session. It does not
    // demonstrate acceptance, cleanup, or a fresh process ID.
    receipt["updatedAt"] = json!(now);
    if db.execute(
        "UPDATE execution_receipts SET json=?1 WHERE id=?2 AND task_id=?3 AND json=?4",
        params![receipt.to_string(), owner.prompt, task_id, owner.receipt],
    )? != 1
    {
        return Err(Stale);
    }
    let run = task["runs"]
        .as_array_mut()
        .ok_or(Unsupported)?
        .iter_mut()
        .find(|r| r["id"] == owner.prompt && r["runId"] == owner.turn)
        .ok_or(Stale)?;
    let status = if waiting { "waiting" } else { "working" };
    run["status"] = json!(status);
    run.as_object_mut().ok_or(Unsupported)?.remove("endedAt");
    for message in task["messages"].as_array_mut().ok_or(Unsupported)? {
        if message["id"] == owner.prompt || message["turnId"] == owner.prompt {
            message["outcome"] = json!(status);
            if db.execute("UPDATE chat_history SET metadata=json_set(metadata,'$.outcome',?1) WHERE task_id=?2 AND message_id=?3 AND json_extract(metadata,'$.id')=message_id",
                params![status,task_id,message["id"].as_str().ok_or(Unsupported)?])?!=1{return Err(Unsupported);}
        }
    }
    Ok(())
}
