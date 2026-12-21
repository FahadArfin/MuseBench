fn create_relation(
    db: &Connection,
    project: &str,
    source: &Value,
    app_raw: &str,
    next_project: Option<&Value>,
    main: (String, String),
    action: &SavedRelationAction,
    queued: Option<&Value>,
    files: &Value,
    revision: &str,
) -> Result<(String, String)> {
    let mut app = json_value(app_raw)?;
    if let Some(p) = next_project {
        let row = app["projects"]
            .as_array_mut()
            .and_then(|rows| rows.iter_mut().find(|row| row["id"] == project))
            .ok_or(Stale)?;
        *row = p.clone();
        app["activeProject"] = p.clone();
        if db.execute(
            "UPDATE projects SET json=?1 WHERE id=?2",
            params![p.to_string(), project],
        )? != 1
        {
            return Err(Stale);
        }
    }
    let source_id = source["id"].as_str().ok_or(Unsupported)?;
    let source_title = source["title"].as_str().ok_or(Unsupported)?;
    let side = !matches!(action, SavedRelationAction::Fork { .. });
    let request = if side {
        "Side chat"
    } else {
        source["request"]
            .as_str()
            .filter(|r| !r.is_empty() && r.encode_utf16().count() <= 12000)
            .ok_or(Unsupported)?
    };
    let mode = if source["mode"] == "muse" {
        ChatMode::DisconnectedMuse
    } else {
        ChatMode::Manual
    };
    let options = queued
        .and_then(|row| row.get("runOptions"))
        .unwrap_or(&source["runOptions"]);
    if task_edit::restored_run_options(options) != *options {
        return Err(Unsupported);
    }
    let now:String=db.query_row("SELECT max(strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ',?1,'+0.001 seconds'))",[source["updatedAt"].as_str().ok_or(Unsupported)?],|r|r.get(0))?;
    let after: String = db.query_row(
        "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1,'+0.001 seconds')",
        [&now],
        |r| r.get(0),
    )?;
    let mut child = create_task_shell(
        db,
        project,
        request,
        mode,
        Some(options),
        files,
        revision,
        &after,
        false,
    )?;
    let id = child["id"].as_str().ok_or(Unsupported)?.to_owned();
    let (kind, context, parent_id, parent_title) = if side {
        ("side", "fresh", main.0.as_str(), main.1.as_str())
    } else {
        ("fork", "retained", source_id, source_title)
    };
    let mut relation = json!({"kind":kind,"context":context,"parentTaskId":parent_id,"parentTitle":parent_title,"createdAt":after});
    let title = journal::relation_clip(
        &format!(
            "{} - {source_title}",
            if side { "Side chat" } else { "Fork" }
        ),
        100,
    )?;
    child["title"] = json!(title);
    child["requestOrigin"] = json!(if side {
        "placeholder"
    } else if source["mode"] != "muse"
        && (source["requestOrigin"] == "initial"
            || source["requestOrigin"].is_null() && source["chatRelation"].is_null())
    {
        "initial"
    } else {
        "history"
    });
    let side_draft = match action {
        SavedRelationAction::Side { text } if !text.is_empty() => Some(json!({"text":text})),
        _ => None,
    };
    let mut draft = queued.or(side_draft.as_ref());
    if let SavedRelationAction::Fork { message_id } = action {
        child["forkedFrom"] = json!(source_id);
        let rows = source["messages"].as_array().ok_or(Unsupported)?;
        let index = if let Some(message_id) = message_id {
            let (index, message) = rows
                .iter()
                .enumerate()
                .find(|(_, m)| {
                    m["id"] == *message_id
                        && matches!(m["role"].as_str(), Some("user" | "assistant"))
                })
                .ok_or(Stale)?;
            relation["messageId"] = json!(message_id);
            if message["role"] == "assistant" {
                index + 1
            } else {
                draft = Some(message);
                index
            }
        } else {
            rows.len()
        };
        let retained = rows[..index]
            .iter()
            .filter(|m| m["role"] != "system")
            .collect::<Vec<_>>();
        let drop_count = retained.len().saturating_sub(149);
        for message in retained.into_iter().skip(drop_count) {
            let copy = journal::copied_message(db, source, message)?;
            super::super::exec_turn::append_relation_message(db, &mut child, copy)?;
        }
        let note = json!({"id":journal::uuid(db)?,"role":"system","text":"Saved conversation context copied through the selected point. Current project files are unchanged.","at":after});
        super::super::exec_turn::append_relation_message(db, &mut child, note)?;
    }
    child["chatRelation"] = relation.clone();
    if let Some(d) = draft {
        let arr = |key: &str| d.get(key).cloned().unwrap_or_else(|| json!([]));
        let value = json!({"text":d["text"],"mode":queued.and_then(|q|q["mode"].as_str()).unwrap_or("chat"),"updatedAt":after,"images":arr("images"),"files":arr("files"),"annotations":arr("annotations")});
        let key = format!("{project}:{id}");
        if value.to_string().len() > DRAFT_LIMIT as usize {
            return Err(Unsupported);
        }
        db.execute(
            "INSERT INTO code_drafts(draft_key,json) VALUES(?1,?2)",
            params![key, value.to_string()],
        )?;
        app["drafts"]
            .as_object_mut()
            .ok_or(Unsupported)?
            .insert(key, value);
    }
    if queued.is_some() {
        let mut replacement = source.clone();
        let id = &queued.ok_or(Stale)?["id"];
        replacement["promptQueue"]
            .as_array_mut()
            .ok_or(Stale)?
            .retain(|q| q["id"] != *id);
        replacement["queueHold"] = json!(true);
        replacement["queuePaused"] = json!(true);
        replacement["updatedAt"] = json!(now);
        if db.execute(
            "UPDATE tasks SET json=?1 WHERE id=?2 AND json_extract(json,'$.updatedAt')=?3",
            params![
                replacement.to_string(),
                source_id,
                source["updatedAt"].as_str().ok_or(Unsupported)?
            ],
        )? != 1
        {
            return Err(Stale);
        }
        app["tasks"]
            .as_array_mut()
            .ok_or(Unsupported)?
            .iter_mut()
            .find(|t| t["id"] == source_id)
            .ok_or(Stale)?["updatedAt"] = json!(now);
    }
    if child.to_string().len() > MEMBERS_LIMIT as usize {
        return Err(Unsupported);
    }
    db.execute(
        "INSERT INTO tasks(id,json)VALUES(?1,?2)",
        params![id, child.to_string()],
    )?;
    if child["mode"] == "muse" {
        db.execute(
            "UPDATE analytics_chats SET title=?1 WHERE task_id=?2",
            params![title, id],
        )?;
    }
    let rows = app["tasks"].as_array_mut().ok_or(Unsupported)?;
    rows.insert(0,json!({"id":id,"projectId":project,"title":title,"chatRelation":relation,"mode":child["mode"],"createdAt":after,"updatedAt":after,"acceptedRevision":null,"runtimeBusy":false,"runtimeStatus":null,"runtimeComplete":false,"pinned":false,"archived":false,"archivedAt":null}));
    rows.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
    app["task"] = child;
    app["error"] = Value::Null;
    let raw = app.to_string();
    if raw.len() > MEMBERS_LIMIT as usize {
        return Err(Unsupported);
    }
    if db.execute(
        "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
        params![raw, app_raw],
    )? != 1
    {
        return Err(Stale);
    }
    let correct:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM app a JOIN tasks t ON t.id=json_extract(a.json,'$.task.id') WHERE a.id=1 AND t.id=?1 AND json(t.json)=json_extract(a.json,'$.task'))",[&id],|r|r.get(0))?;
    if !correct {
        return Err(Stale);
    }
    Ok((id, raw))
}
