// Keep this read shared with dispatch. A preview does not ask the CLI for
// models, claim a prompt, consume a staged excerpt or start a session.
#[allow(clippy::too_many_arguments)]
fn assemble_selected_context(
    db: &Connection,
    source: &Source,
    task: &Value,
    project_id: &str,
    task_id: &str,
    expected_draft: Option<&Option<String>>,
    submitted: &str,
    refs: &[exec_turn::SavedTurnFile],
    recent: Option<&Value>,
    media: &PromptMedia,
    deadline: Instant,
) -> Result<exec_turn::PreparedContext> {
    let app = current_app(db)?;
    if app["activeProject"]["id"] != project_id || app["task"]["id"] != task_id {
        return Err(Stale);
    }
    // Mobile sends have no claim on the desktop draft.
    if let Some(expected) = expected_draft {
        if &saved_draft(db, &app, project_id, task_id)?.0 != expected {
            return Err(Stale);
        }
    }
    let project = app["projects"]
        .as_array()
        .and_then(|p| p.iter().find(|p| p["id"] == project_id))
        .ok_or(Stale)?;
    exec_turn::primary_records_eligible(db, task_id)?;
    exec_turn::assemble_primary_context(
        task,
        project,
        app["memories"].as_str().ok_or(Unsupported)?,
        submitted,
        refs,
        &source.roots,
        &source.workspace,
        task["nativeSession"]["seeded"] == true,
        recent,
        Some(media),
        deadline,
    )
}

// Only events belonging to the reviewed session are relevant to its context.
// The protocol records metadata, not the generated summary text.
fn reviewed_compactions(task: &Value, session: Option<&str>) -> Vec<Value> {
    let Some(session) = session else { return Vec::new() };
    task["contextCompactions"].as_array().into_iter().flatten()
        .filter(|row| row["sessionId"].as_str() == Some(session))
        .rev().take(30).map(|row| json!({
            "status": row["status"], "trigger": row["trigger"], "at": row["at"],
            "tokensBefore": row["tokensBefore"], "tokensAfter": row["tokensAfter"],
            "summarizedThrough": row["summarizedThrough"]
        })).collect()
}

#[cfg(test)]
#[test]
fn preview_compactions_are_session_scoped_and_do_not_expose_unrecorded_summary() {
    let task = json!({"contextCompactions":[
        {"sessionId":"a","status":"compacted","trigger":"auto","tokensBefore":100,"summary":"private"},
        {"sessionId":"b","status":"failed"}
    ]});
    let rows = reviewed_compactions(&task, Some("a"));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["tokensBefore"], 100);
    assert!(rows[0].get("summary").is_none());
    assert!(reviewed_compactions(&task, None).is_empty());
}

fn inspect_session_draft(
    db: &Connection,
    source: &Source,
    task: &Value,
    session: Option<&str>,
    deadline: Instant,
) -> Result<(String, Value)> {
    let app = current_app(db)?;
    if app["task"] != *task || app["activeProject"]["id"] != source.project
        || !task["reviewContract"].is_null()
    {
        return Err(Stale);
    }
    let (raw, draft) = saved_draft(db, &app, &source.project, &source.task)?;
    let text = submission_text(&draft, draft["text"].as_str().ok_or(Unsupported)?)
        .ok_or(Unsupported)?;
    let media = PromptMedia::read(&draft)?;
    let images = navigation::prompt_images(&source.roots, &source.project, &draft, deadline)?;
    let recent = match session {
        Some(id) => recent_context::staged(task, id)?,
        None if task["recentContext"]["stagedDigest"].is_null() => None,
        None => return Err(Stale),
    };
    let refs = super::super::draft_files::references(&draft)?;
    let prepared = assemble_selected_context(
        db, source, task, &source.project, &source.task, Some(&raw),
        text, &refs, recent.as_ref(), &media, deadline,
    )?;
    images.verify(&source.roots, deadline)?;
    let mut summary = prepared.summary;
    summary["sourceAudit"] = prepared.source_audit;
    summary["mode"] = json!("chat");
    summary["compactionEvents"] = json!(reviewed_compactions(task, session));
    let descriptors = media.images.as_array().ok_or(Unsupported)?;
    if descriptors.len() != images.wire.len() { return Err(Stale); }
    summary["images"] = Value::Array(descriptors.iter().map(|image| {
        json!({"name":image["name"],"mime":image["mime"],"bytes":image["bytes"]})
    }).collect());
    summary["annotationCount"] = json!(media.annotations.as_array().map_or(0, Vec::len));
    Ok((prepared.prompt, summary))
}

impl OrdinaryMspSession {
    pub fn inspect_connected_context(
        &self,
        peer: &InteractiveMspSession,
        deadline: Instant,
    ) -> Result<(String, Value)> {
        let task = self.selected_primary(peer, deadline)?;
        let preview = self.source.read_owned(deadline, |db| {
            inspect_session_draft(db, &self.source, &task, Some(&self.id), deadline)
        })?;
        retained_grant::current(self, peer, deadline).map_err(|_| Stale)?;
        Ok(preview)
    }

    pub fn inspect_offline_context(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<(String, Value)> {
        let source = Source::load(profile, project, task, deadline)?;
        if source.pending()?.is_some() || source.basis.unacknowledged.is_some() {
            return Err(Unknown);
        }
        let session = match &source.basis.prior {
            Some(link) if link.status == "ready" => Some(link.id.as_str()),
            Some(_) => return Err(Stale),
            None => None,
        };
        let record: Value = serde_json::from_str(&source.basis.task).map_err(|_| Unsupported)?;
        let (file, stamp, epoch, preview) = read_closed_db(&source.roots, deadline, |db| {
            inspect_session_draft(db, &source, &record, session, deadline)
        })?;
        if file != source.file || stamp != source.stamp || epoch != source.epoch {
            return Err(Stale);
        }
        source.current(deadline)?;
        Ok(preview)
    }
}
