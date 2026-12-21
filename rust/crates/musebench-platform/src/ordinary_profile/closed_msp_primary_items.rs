// Fold only assistant items attested by the exact verified peer. An SDK item may
// replace its text in a later revision. Its stable original timestamp and row
// identity are retained across both incremental and terminal observations.
pub(super) fn observe_chain(task:&mut Value,p:&PendingInteractiveTurn,root:&str,owned:&[String])->Result<()> {
    if owned.is_empty() || owned.len()>5 || owned[0]!=root || owned.iter().any(|id|!valid_session(id)) ||
        owned.iter().collect::<std::collections::BTreeSet<_>>().len()!=owned.len(){return Err(Stale);}
    let run=active(task,p)?;
    let known=run["ownedRunIds"].as_array().ok_or(Stale)?;
    if run["runId"]!=root || known.len()>owned.len() || !known.iter().zip(owned).all(|(a,b)|a.as_str()==Some(b.as_str())){return Err(Stale);}
    run["ownedRunIds"]=json!(owned);
    Ok(())
}
include!("closed_msp_primary_tool_rows.rs");
pub(super) fn observe_items(
    db: &Connection,
    task: &mut Value,
    p: &PendingInteractiveTurn,
    turn: &str,
    items: &[(String, String)],
) -> Result<()> {
    let (_, row) = receipt(db, p)?;
    if row["acceptance"] != "accepted"
        || row["phase"] != "running"
        || row["runId"] != turn
        || active(task, p)?["runId"] != turn
    {
        return Err(Stale);
    }
    save_items(db, task, &p.task, &p.prompt, items, None, &now(db)?)
}
pub(in super::super) fn save_items(
    db: &Connection,
    task: &mut Value,
    task_id: &str,
    prompt: &str,
    items: &[(String, String)],
    outcome: Option<&str>,
    at: &str,
) -> Result<()> {
    if task["id"] != task_id || items.len() > 150 {
        return Err(Unsupported);
    }
    for (foreign, body) in items {
        if !valid_session(foreign) || body.encode_utf16().count() > 1_048_576 {
            return Err(Unsupported);
        }
        let id = format!("runtime:{foreign}");
        let old:Option<(String,String,String)>=db.query_row(
            "SELECT role,text,metadata FROM chat_history WHERE task_id=?1 AND message_id=?2 AND length(CAST(text AS BLOB))<=4194304 AND length(CAST(metadata AS BLOB))<=1048576",
            params![task_id,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        let preview = clipped(body, 16_000);
        let truncated = preview.len() != body.len();
        if let Some((role, previous, raw)) = old {
            let mut meta: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
            if role != "assistant"
                || meta["role"] != "assistant"
                || meta["id"] != id
                || meta["turnId"] != prompt
                || !meta["at"].is_string()
            {
                return Err(Stale);
            }
            if !list(task, "messages")?.iter().any(|m| m["id"] == id) {
                if list(task, "messages")?.len() != 150 {
                    return Err(Stale);
                }
                let mut shown = meta.clone();
                shown
                    .as_object_mut()
                    .ok_or(Stale)?
                    .remove("captureTruncated");
                let previous_preview = clipped(&previous, 16_000);
                shown["contextTruncated"] = json!(previous_preview.len() != previous.len());
                shown["text"] = json!(previous_preview);
                let messages = list(task, "messages")?;
                messages.remove(0);
                messages.push(shown);
            }
            let shown = list(task, "messages")?
                .iter_mut()
                .find(|m| m["id"] == id)
                .ok_or(Stale)?;
            if shown["role"] != "assistant"
                || shown["turnId"] != prompt
                || shown["at"] != meta["at"]
                || shown["text"] != clipped(&previous, 16_000)
            {
                return Err(Stale);
            }
            if let Some(outcome) = outcome {
                meta["outcome"] = json!(outcome);
                shown["outcome"] = json!(outcome);
            }
            let metadata = meta.to_string();
            if previous == *body && metadata == raw {
                continue;
            }
            if db.execute("UPDATE chat_history SET text=?1,metadata=?2 WHERE task_id=?3 AND message_id=?4 AND text=?5 AND metadata=?6",params![body,metadata,task_id,id,previous,raw])?!=1{return Err(Stale);}
            if previous != *body {
                let before = musebench_core::history_find::history_terms(&previous)
                    .into_iter()
                    .collect::<std::collections::BTreeSet<_>>();
                let after = musebench_core::history_find::history_terms(body)
                    .into_iter()
                    .collect::<std::collections::BTreeSet<_>>();
                for term in before.difference(&after) {
                    db.execute(
                        "DELETE FROM history_terms WHERE task_id=?1 AND term=?2 AND message_id=?3",
                        params![task_id, term, id],
                    )?;
                }
                for term in after.difference(&before) {
                    db.execute(
                        "INSERT INTO history_terms(task_id,term,message_id) VALUES(?1,?2,?3)",
                        params![task_id, term, id],
                    )?;
                }
                shown["text"] = json!(preview);
                shown["contextTruncated"] = json!(truncated);
            }
        } else {
            if list(task, "messages")?.iter().any(|m| m["id"] == id) {
                return Err(Stale);
            }
            let mut message = json!({"id":id,"role":"assistant","text":preview,"at":at,"turnId":prompt,"contextTruncated":truncated});
            if let Some(outcome) = outcome {
                message["outcome"] = json!(outcome);
            }
            exec_turn::append_steering_user(db, task, message, body)?;
        }
    }
    if let Some(outcome) = outcome {
        // On disconnect, the peer may have no terminal payload. Preserve every
        // earlier checked partial and mark its actual run outcome.
        db.execute("UPDATE chat_history SET metadata=json_set(metadata,'$.outcome',?1) WHERE task_id=?2 AND role='assistant' AND message_id LIKE 'runtime:%' AND json_extract(metadata,'$.turnId')=?3",params![outcome,task_id,prompt])?;
        for message in list(task, "messages")?
            .iter_mut()
            .filter(|m| m["role"] == "assistant" && m["turnId"] == prompt)
        {
            if !message["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("runtime:"))
            {
                return Err(Stale);
            }
            message["outcome"] = json!(outcome);
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn redisplayed_long_runtime_message_retains_truncation_marker() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE chat_history(task_id TEXT, message_id TEXT, role TEXT, text TEXT, metadata TEXT); CREATE TABLE history_terms(task_id TEXT, term TEXT, message_id TEXT);").unwrap();
    let body = "x".repeat(16_001);
    let metadata = json!({"id":"runtime:item", "role":"assistant", "at":"original", "turnId":"prompt", "captureTruncated":false});
    db.execute("INSERT INTO chat_history VALUES (?1,?2,?3,?4,?5)", params!["task", "runtime:item", "assistant", body, metadata.to_string()]).unwrap();
    let messages: Vec<Value> = (0..150).map(|i| json!({"id":format!("other-{i}"), "role":"assistant", "text":"other"})).collect();
    let mut task = json!({"id":"task", "messages":messages});
    save_items(&db, &mut task, "task", "prompt", &[("item".into(), body.clone())], None, "later").unwrap();
    let restored = task["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(restored["id"], "runtime:item");
    assert_eq!(restored["at"], "original");
    assert_eq!(restored["text"].as_str().unwrap().len(), 16_000);
    assert_eq!(restored["contextTruncated"], true);
    let saved: String = db.query_row("SELECT text FROM chat_history WHERE task_id='task' AND message_id='runtime:item'", [], |r| r.get(0)).unwrap();
    assert_eq!(saved, body);
}
