/// Select only a completed, idle, active task and its most recent nonblank reply.
fn saved_prediction(
    db: &Connection,
    app: &str,
    record: &str,
    project: &str,
    task: &str,
) -> Result<Option<(String, &'static str)>> {
    Ok(
        ready_prediction_reply(db, app, record, project, task)?.map(|(id, text, _)| {
            let fallback =
                musebench_core::composer_prediction::local_prediction(&text).unwrap_or("");
            (
                format!("{id}:{:x}", Sha256::digest(text.as_bytes())),
                fallback,
            )
        }),
    )
}

fn ready_prediction_reply(
    db: &Connection,
    app: &str,
    record: &str,
    project: &str,
    task: &str,
) -> Result<Option<(String, String, Value)>> {
    let ready: bool = db.query_row(
        "SELECT coalesce(json_extract(?1,'$.activeProject.id')=?3 AND json_extract(?1,'$.task.id')=?4
            AND json_extract(?1,'$.task')=json(?2)
            AND json_type(?2,'$.runtimeComplete')='true' AND coalesce(json_type(?2,'$.archived'),'false')='false'
            AND coalesce(json_extract(?2,'$.recentContext.stagedDigest'),'')=''
            AND coalesce(json_array_length(?2,'$.promptQueue'),0)=0 AND json_extract(?1,'$.busy') IS NOT 1
            AND (json_extract(?1,'$.runtime') IS NULL OR json_extract(?1,'$.runtime.status') IN ('completed','idle','closed','unavailable'))
            AND coalesce(json_array_length(?1,'$.runtime.pendingRequests'),0)=0
            AND coalesce(json_extract(?1,'$.runtime.pending'),0)=0 AND coalesce(json_extract(?1,'$.runtime.childrenBusy'),0)=0
            AND coalesce(json_extract(?1,'$.runtime.operationBusy'),0)=0 AND coalesce(json_extract(?1,'$.runtime.restoringRequests'),0)=0
            AND json_type(?2,'$.messages')='array',0)",
        params![app,record,project,task], |r| r.get(0))?;
    if !ready {
        return Ok(None);
    }
    let record: Value = serde_json::from_str(record).map_err(|_| Unsupported)?;
    let messages = record["messages"].as_array().ok_or(Unsupported)?;
    // The enclosing task row already has a byte bound. Read from the end so a
    // long established chat remains eligible without sorting the entire history.
    for row in messages.iter().rev() {
        let Some(role @ ("assistant" | "user")) = row["role"].as_str() else {
            continue;
        };
        let Some(text) = row["text"].as_str() else {
            // A malformed newer user/assistant message makes the latest reply
            // unknowable; never fall back to a previous conversation turn.
            return Ok(None);
        };
        if musebench_core::composer_prediction::blank(text) {
            continue;
        }
        let Some(id) = row["id"].as_str().filter(|id| !id.is_empty() && id.encode_utf16().count() <= 200 && !id.contains('\0')) else {
            return Ok(None);
        };
        if role != "assistant" {
            return Ok(None);
        }
        return Ok(Some((id.to_owned(), text.to_owned(), record)));
    }
    Ok(None)
}

#[cfg(test)]
#[test]
fn prediction_does_not_skip_a_malformed_newer_user_turn() {
    let db = Connection::open_in_memory().unwrap();
    let mut record = json!({"id":"task","runtimeComplete":true,
        "messages":[{"id":"reply","role":"assistant","text":"A prior answer"}]});
    let app = |record: &Value| json!({"activeProject":{"id":"project"},"task":record,
        "busy":false,"runtime":{"status":"idle"}}).to_string();
    assert!(ready_prediction_reply(&db, &app(&record), &record.to_string(), "project", "task")
        .unwrap().is_some());
    record["messages"].as_array_mut().unwrap().push(json!({"id":"new","role":"user","text":null}));
    assert!(ready_prediction_reply(&db, &app(&record), &record.to_string(), "project", "task")
        .unwrap().is_none());
}
