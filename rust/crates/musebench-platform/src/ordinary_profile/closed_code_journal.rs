use super::*;
const NOTE: &str = "Added to the local task journal. Manual and demo messages do not call a model.";

pub(super) fn eligible(
    db: &Connection,
    app: &str,
    record: &str,
    project: &str,
    task: &str,
) -> Result<bool> {
    // A saved active task and its standalone task row must agree. Older
    // controller records may need restoreTask or history.sync before editing.
    // The normal controller retains ownership of those upgrades.
    let qualified:bool=db.query_row(
        "SELECT coalesce(
           json_extract(?1,'$.activeProject.id')=?3 AND json_extract(?1,'$.task.id')=?4
           AND json_extract(?1,'$.activeProject.root')=(SELECT json_extract(json,'$.root') FROM projects WHERE id=?3)
           AND json_extract(?1,'$.task')=json(?2)
           AND json_extract(?2,'$.mode') IN ('manual','demo')
           AND json_extract(?2,'$.nativeSession') IS NULL AND json_extract(?2,'$.goal') IS NULL
           AND json_extract(?2,'$.check.status') IS NOT 'running'
           AND json_extract(?2,'$.validationRun.status') IS NOT 'running'
           AND coalesce(json_array_length(?2,'$.runs'),0)=0
           AND coalesce(json_array_length(?2,'$.promptQueue'),0)=0
           AND json_type(?2,'$.messages')='array' AND json_array_length(?2,'$.messages')<=150
           AND json_type(?1,'$.drafts')='object' AND json_extract(?1,'$.busy') IS NOT 1
           AND json_extract(?1,'$.runtime.sessionId') IS NULL
           AND NOT EXISTS (SELECT 1 FROM json_each(?1,'$.tasks') s
                  WHERE json_extract(s.value,'$.runtimeBusy')=1
                     OR strftime('%Y-%m-%dT%H:%M:%fZ',json_extract(s.value,'$.updatedAt')) IS NOT json_extract(s.value,'$.updatedAt')
                     OR json_type(s.value,'$.updatedAt') IS NOT 'text')
           AND EXISTS (SELECT 1 FROM history_coverage WHERE task_id=?4 AND coverage IN ('app-received','retained-legacy'))
           AND NOT EXISTS (
              SELECT 1 FROM json_each(?2,'$.messages') m
              LEFT JOIN chat_history h ON h.task_id=?4 AND h.message_id=json_extract(m.value,'$.id')
              WHERE h.message_id IS NULL OR h.role IS NOT json_extract(m.value,'$.role')
                 OR h.text IS NOT json_extract(m.value,'$.text')
                 OR json_extract(h.metadata,'$.id') IS NOT h.message_id
                 OR json_extract(h.metadata,'$.role') IS NOT h.role
           ),0)",params![app,record,project,task],|r|r.get(0))?;
    Ok(qualified)
}
pub(super) fn uuid(db: &Connection) -> Result<String> {
    let id: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
    let v = u8::from_str_radix(&id[16..17], 16).map_err(|_| Unsupported)? & 3 | 8;
    Ok(format!(
        "{}-{}-4{}-{v:x}{}-{}",
        &id[..8],
        &id[8..12],
        &id[13..16],
        &id[17..20],
        &id[20..]
    ))
}

pub(super) fn append(db: &Connection, basis: &Basis, project: &str, task: &str) -> Result<()> {
    if !basis.view.journal_available {
        return Err(Unsupported);
    }
    let key = format!("{project}:{task}");
    let at: String = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
        r.get(0)
    })?;
    let updated:String=db.query_row(
        "SELECT MAX(?1,strftime('%Y-%m-%dT%H:%M:%fZ',json_extract(json,'$.updatedAt'),'+0.001 seconds')) FROM tasks WHERE id=?2",
        params![at,task],|r|r.get(0))?;
    let mut appended = Vec::new();
    for (role, text) in [("user", basis.view.text.as_str()), ("system", NOTE)] {
        let id = uuid(db)?;
        let mut msg = json!({"id":id,"role":role,"text":text,"at":at});
        let mut metadata = json!({"id":id,"role":role,"at":at,"captureTruncated":false});
        if role == "user" {
            for field in ["files", "images", "annotations"] {
                msg[field] = json!([]);
            }
            for field in ["images", "annotations"] {
                metadata[field] = json!([]);
            }
        }
        db.execute(
            "INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?,?,?,?,?)",
            params![
                task,
                id,
                role,
                text,
                serde_json::to_string(&metadata).map_err(|_| Unsupported)?
            ],
        )?;
        let mut insert =
            db.prepare("INSERT INTO history_terms(task_id,term,message_id) VALUES(?,?,?)")?;
        for term in musebench_core::history_find::history_terms(text) {
            insert.execute(params![task, term, id])?;
        }
        appended.push(msg.to_string());
    }
    // The original controller retains the newest 150 messages in task JSON; the
    // history table above owns complete text for every message.
    let trim: i64 = db.query_row(
        "SELECT max(0,json_array_length(json,'$.messages')+2-150) FROM tasks WHERE id=?",
        [task],
        |r| r.get(0),
    )?;
    let changed = db.execute(
        "UPDATE tasks SET json=json_set(json,'$.updatedAt',?2,'$.messages',json((
            SELECT json_group_array(json(value)) FROM (
                SELECT value FROM (
                   SELECT value,CAST(key AS INTEGER) AS n FROM json_each(tasks.json,'$.messages')
                   UNION ALL SELECT ?3,150 UNION ALL SELECT ?4,151
                ) ORDER BY n LIMIT -1 OFFSET ?5
            )
        ))) WHERE id=?1",
        params![task, updated, appended[0], appended[1], trim],
    )?;
    if changed != 1
        || db.execute(
            "DELETE FROM code_drafts WHERE draft_key=?1 AND json=?2",
            params![key, basis.raw.as_deref()],
        )? != 1
    {
        return Err(Stale);
    }
    // Rebuild the original app mirrors from the same transaction. Draft edits
    // made between controller snapshots can legitimately exist only in code_drafts.
    let draft_bytes:i64=db.query_row("SELECT coalesce(sum(length(CAST(json AS BLOB))+length(CAST(draft_key AS BLOB))+8),0) FROM code_drafts",[],|r|r.get(0))?;
    if draft_bytes > MEMBERS_LIMIT {
        return Err(Unsupported);
    }
    let changed=db.execute(
        "UPDATE app SET json=json_set(json,'$.task',json((SELECT json FROM tasks WHERE id=?1)),
            '$.error',NULL,'$.drafts',json((SELECT json_group_object(draft_key,json(json)) FROM code_drafts)),
            '$.tasks', json((
                SELECT json_group_array(json(item)) FROM (
                    SELECT CASE WHEN t.id=?1 THEN json_set(s.value,'$.updatedAt',?2) ELSE s.value END AS item,
                           CASE WHEN t.id=?1 THEN ?2 ELSE json_extract(s.value,'$.updatedAt') END AS modified,
                           t.rowid AS insertion
                    FROM json_each(app.json,'$.tasks') s LEFT JOIN tasks t ON t.id=json_extract(s.value,'$.id')
                    ORDER BY modified DESC,insertion DESC
                )
            ))) WHERE id=1",params![task,updated])?;
    if changed != 1 {
        return Err(Stale);
    }
    Ok(())
}

pub(super) fn relation_clip(s: &str, max: usize) -> Result<String> {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n == max {
            return Ok(s[..i].into());
        }
        n += c.len_utf16();
        if n > max {
            return Err(Unsupported);
        }
    }
    Ok(s.into())
}
pub(super) fn copied_message(db: &Connection, original: &Value, source: &Value) -> Result<Value> {
    let mut message = json!({"id":uuid(db)?,"role":source["role"],"text":source["text"],"contextTruncated":source["contextTruncated"]==true,"at":source["at"]});
    let mut snapshots=Vec::new();
    let mut units=0usize;
    if let Some(items)=source["sources"].as_array().filter(|items|items.len()<=8){
        for item in items {
            if let (Some(path), Some(hash), Some(text))=(item["path"].as_str(),item["hash"].as_str(),item["text"].as_str()) {
                units+=item.to_string().encode_utf16().count();
                if units>24000 {break;}
                snapshots.push(json!({"path":path,"hash":hash,"text":text}));
            }
        }
    }
    message["sources"]=Value::Array(snapshots);
    for field in ["files", "images", "annotations"] {
        if let Some(v) = source.get(field) {
            message[field] = v.clone();
        }
    }
    let prompt = source["turnId"]
        .as_str()
        .or(source["id"].as_str())
        .ok_or(Unsupported)?;
    let outcome = original["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["promptId"] == prompt)
        .and_then(|r| r.get("status"))
        .or_else(|| source.get("outcome"));
    if let Some(v) = outcome {
        message["outcome"] = v.clone();
    }
    Ok(message)
}
