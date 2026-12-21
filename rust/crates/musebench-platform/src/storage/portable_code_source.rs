//! Produce an already-detached source image for the portable Code importer.
//! Only the caller's in-memory SQLite backup is changed.
use super::*;

pub(crate) struct PortableCodeImage {
    pub(crate) bytes: Vec<u8>,
    pub(crate) external_roots: Vec<String>,
    pub(crate) references: BTreeMap<String, Option<u64>>,
}

// Inspect SQLite's borrowed bytes before copying them into an owned buffer.
fn bounded_blob(row: &rusqlite::Row<'_>, column: usize) -> rusqlite::Result<Option<Vec<u8>>> {
    match row.get_ref(column)? {
        rusqlite::types::ValueRef::Blob(bytes) if bytes.len() <= MAX_ROW => Ok(Some(bytes.to_vec())),
        rusqlite::types::ValueRef::Blob(_) => Ok(None),
        other => Err(rusqlite::Error::InvalidColumnType(column, String::new(), other.data_type())),
    }
}

fn dos_root(value: &str) -> bool {
    let normalized = value.replace('\\', "/");
    let bytes = normalized.as_bytes();
    bytes.len() > 3 && bytes.len() <= 32760 && bytes[0].is_ascii_alphabetic()
        && bytes[1..3] == *b":/" && !normalized.chars().any(char::is_control)
        && normalized[3..].split('/').all(|part| !part.is_empty()
            && !matches!(part,"." | "..") && !part.ends_with(['.', ' ']) && !part.contains(':'))
}

// Lessons are user-authored project history. Preserve their visible content
// and status, but do not carry a prior workspace's validation, source links,
// or proposal base into a detached project. In particular, an old proposal
// cannot be accepted against a newly authorized checkout without new review.
pub(super) fn detached_lessons(project: &Value) -> Result<Option<Value>> {
    let Some(value) = project.get("lessons") else { return Ok(None); };
    if value.is_null() { return Ok(None); }
    let rows = value.as_array().filter(|rows| rows.len() <= 50).ok_or(StorageError("UNSUPPORTED"))?;
    let mut ids = BTreeSet::new();
    let mut retained = Vec::with_capacity(rows.len());
    for row in rows {
        let id = row["id"].as_str().filter(|s| ident(s)).ok_or(StorageError("CORRUPT"))?;
        if !ids.insert(id) { return fail("CONFLICT"); }
        for (field, limit) in [("title", 100usize), ("text", 1500), ("applicability", 200)] {
            let value = row[field].as_str().ok_or(StorageError("CORRUPT"))?;
            if value.trim().is_empty() || value.encode_utf16().count() > limit || value.contains('\0') {
                return fail("UNSUPPORTED");
            }
        }
        if !matches!(row["status"].as_str(), Some("proposed" | "accepted" | "rejected" | "revoked")) {
            return fail("CORRUPT");
        }
        let mut lesson = keep(row, &["id", "title", "text", "applicability", "status"]);
        // A null base ensures an old proposal cannot match current instructions.
        lesson["base"] = Value::Null;
        lesson["validation"] = Value::Null;
        retained.push(lesson);
    }
    Ok(Some(Value::Array(retained)))
}

fn add_reference(
    refs: &mut BTreeMap<String, Option<u64>>, path: String, size: Option<u64>,
) -> Result<()> {
    if let Some(previous) = refs.get(&path).copied().flatten() {
        if size.is_some_and(|size| size != previous) { return fail("CORRUPT"); }
    } else {
        refs.insert(path, size);
    }
    if refs.len() > 9999 { return fail("UNSUPPORTED"); }
    Ok(())
}

fn collect_refs(
    value: &Value, project: &str, refs: &mut BTreeMap<String, Option<u64>>,
    budget: &Budget, depth: usize,
) -> Result<()> {
    budget.check()?;
    if depth > 64 { return fail("UNSUPPORTED"); }
    if let Some(map) = value.as_object() {
        if let Some(object) = map.get("object").and_then(Value::as_str) {
            if map.contains_key("hash") || map.contains_key("size") {
                let digest = map.get("hash").and_then(Value::as_str).filter(|id| hash_id(id)).ok_or(StorageError("CORRUPT"))?;
                let size = map.get("size").and_then(Value::as_u64).ok_or(StorageError("CORRUPT"))?;
                if digest != object || map.get("binary").is_some_and(|v| *v == true) {
                    return fail("CORRUPT");
                }
                add_reference(refs, format!("source-objects/{digest}"), Some(size))?;
            }
        }
        if let (Some(id), Some(mime), Some(size)) = (
            map.get("id").and_then(Value::as_str),
            map.get("mime").and_then(Value::as_str),
            map.get("bytes").and_then(Value::as_u64),
        ) {
            let ext = match mime {
                "image/png" => "png", "image/jpeg" => "jpg", "image/webp" => "webp",
                _ => return fail("UNSUPPORTED"),
            };
            if !hash_id(id) || size == 0 || size > 8 * 1024 * 1024 || project.is_empty() {
                return fail("CORRUPT");
            }
            add_reference(refs, format!("code-images/{}/{id}.{ext}", hash(project.as_bytes())), Some(size))?;
        }
        for child in map.values() { collect_refs(child, project, refs, budget, depth + 1)?; }
    } else if let Some(items) = value.as_array() {
        for child in items { collect_refs(child, project, refs, budget, depth + 1)?; }
    }
    Ok(())
}

fn safe_prompt(
    value: &Value, project: &str, refs: &mut BTreeMap<String, Option<u64>>,
    budget: &Budget,
) -> Result<()> {
    if value.as_object().is_none_or(|o| o.keys().any(|k| !matches!(
        k.as_str(), "text" | "files" | "images" | "annotations" | "mode" | "updatedAt"
    ))) {
        return fail("UNSUPPORTED");
    }
    chat_annotations::validate(value)?;
    collect_refs(value, project, refs, budget, 0)?;
    if value["text"].as_str().is_none_or(|s| s.encode_utf16().count() > 16000)
        || value.get("mode").is_some_and(|v| !matches!(v.as_str(), Some("chat" | "plan"))) {
        return fail("UNSUPPORTED");
    }
    if let Some(files) = value.get("files") {
        for file in files.as_array().filter(|rows| rows.len() <= 8).ok_or(StorageError("CORRUPT"))? {
            if file["path"].as_str().is_none_or(|p| !chat_files::safe_path(p)) {
                return fail("UNSUPPORTED");
            }
            file["hash"].as_str().filter(|id| hash_id(id)).ok_or(StorageError("CORRUPT"))?;
        }
    }
    Ok(())
}

/// Prepare only the current or parked draft's verified inline captures. All other
/// attachments still require a captured managed source object. A new-chat
/// draft has no task baseline and cannot borrow one from another chat.
fn draft_baseline(
    db: &Connection,
    project: &str,
    key: &str,
    draft: &Value,
    tasks: &BTreeMap<String, String>,
    refs: &mut BTreeMap<String, Option<u64>>,
    baselines: &mut BTreeMap<String, serde_json::Map<String, Value>>,
    budget: &Budget,
) -> Result<()> {
    let Some(files) = draft.get("files").and_then(Value::as_array) else { return Ok(()); };
    if files.is_empty() { return Ok(()); }
    let task = key.strip_prefix(project).and_then(|key| key.strip_prefix(':')).filter(|id|
        tasks.get(*id).is_some_and(|owner| owner == project));
    let original = task.and_then(|id| chat_files::BoundBaseline::read(db, project, id, budget).ok());
    for file in files {
        budget.check()?;
        let path = file["path"].as_str().ok_or(StorageError("CORRUPT"))?;
        let digest = file["hash"].as_str().ok_or(StorageError("CORRUPT"))?;
        // The legacy inline format is exactly a path/hash pair in the draft.
        // Reuse the importer's proof of its original task, baseline revision,
        // path, text, size and hash. No original workspace is accessed.
        let inline = if file.as_object().is_some_and(|value| value.len() == 2) {
            original.as_ref().and_then(|row| row.bytes(path, digest).ok())
        } else { None };
        if let (Some(task), Some(bytes)) = (task, inline) {
            let text = String::from_utf8(bytes).map_err(|_| StorageError("CORRUPT"))?;
            let files = baselines.get_mut(task).ok_or(StorageError("CONFLICT"))?;
            let row = json!({"hash":digest,"binary":false,"size":text.len(),"text":text});
            if files.insert(path.to_owned(), row.clone()).is_some_and(|old| old != row) {
                return fail("CONFLICT");
            }
        } else {
            add_reference(refs, format!("source-objects/{digest}"), None)?;
        }
    }
    Ok(())
}

fn baseline_revision(files: &serde_json::Map<String, Value>) -> Result<String> {
    let mut paths: Vec<_> = files.keys().collect();
    paths.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let mut revision = Sha256::new();
    for path in paths {
        let digest = files[path.as_str()]["hash"].as_str().filter(|id| hash_id(id))
            .ok_or(StorageError("CORRUPT"))?;
        revision.update(path.as_bytes());
        revision.update([0]);
        revision.update(digest.as_bytes());
        revision.update([0]);
    }
    Ok(format!("{:x}", revision.finalize()))
}
pub(crate) fn sanitize(
    db: &mut Connection, deadline: Instant,
) -> Result<PortableCodeImage> {
    if !qualify_snapshot(db, StoreId::Controller)? { return fail("UNSUPPORTED"); }
    let mut budget = Budget { deadline, rows: 0, json: 0 };
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; PRAGMA journal_mode=MEMORY; PRAGMA secure_delete=ON")
        .map_err(|_| StorageError("CORRUPT"))?;
    if db.query_row("PRAGMA integrity_check(1)", [], |r| r.get::<_, String>(0))
        .map_err(|_| StorageError("CORRUPT"))? != "ok" { return fail("CORRUPT"); }
    let app_bytes = db.query_row("SELECT CAST(json AS BLOB) FROM app WHERE id=1", [], |r| bounded_blob(r, 0))
        .map_err(|_| StorageError("CORRUPT"))?.ok_or(StorageError("UNSUPPORTED"))?;
    let original = budget.parse(&app_bytes)?;
    let stored = rows(db, "projects", "id", &mut budget)?;
    let mut tasks = rows(db, "tasks", "id", &mut budget)?;
    let mut projects = original["projects"].as_array().filter(|v| !v.is_empty() && v.len() <= 256)
        .ok_or(StorageError("UNSUPPORTED"))?.clone();
    if projects.len() != stored.len() { return fail("CONFLICT"); }
    let mut project_roots = BTreeMap::new();
    let mut roots = BTreeSet::new();
    for p in &mut projects {
        let id = p["id"].as_str().filter(|id| ident(id)).ok_or(StorageError("CORRUPT"))?.to_owned();
        let root = p["root"].as_str().filter(|root| dos_root(root)).ok_or(StorageError("UNSUPPORTED"))?.to_owned();
        if !stored.iter().any(|(key, row)| key == &id && row == p)
            || project_roots.insert(id, root.clone()).is_some()
            || !roots.insert(root.replace('\\', "/").to_lowercase())
        { return fail("CONFLICT"); }
        let lessons = detached_lessons(p)?;
        *p = keep(p, &["id","name","root","instructions","createdAt","updatedAt"]);
        if let Some(lessons) = lessons { p["lessons"] = lessons; }
        p["scripts"] = json!({});
        p["demo"] = json!(false);
    }
    let mut task_projects = BTreeMap::new();
    let mut owners = BTreeMap::new();
    for id in project_roots.keys() { owners.insert(format!("{id}:new"), id.clone()); }
    let mut refs = BTreeMap::new();
    for (id, task) in &mut tasks {
        let project = task["projectId"].as_str().filter(|p| project_roots.contains_key(*p))
            .ok_or(StorageError("CONFLICT"))?.to_owned();
        if !ident(id) || task["id"] != id.as_str()
            || task_projects.insert(id.clone(), project.clone()).is_some()
            || owners.insert(format!("{project}:{id}"), project.clone()).is_some() {
            return fail("CONFLICT");
        }
        let mut checked = 0;
        detach_task(task, &project_roots[&project], &mut checked)?;
        // Do not export workspace execution or check/restore capabilities,
        // even as unverified opaque payloads.
        for field in ["validationRun", "check", "checkReceipts"] {
            task.as_object_mut().ok_or(StorageError("CORRUPT"))?.remove(field);
        }
        collect_refs(task, &project, &mut refs, &budget, 0)?;
    }
    let mut app = keep(&original, &["activeProject","projects","drafts"]);
    let project_ids = project_roots.keys().cloned().collect::<BTreeSet<_>>();

    if !app["activeProject"].is_null() {
        let active = projects.iter().find(|p| p["id"] == app["activeProject"]["id"])
            .ok_or(StorageError("CONFLICT"))?;
        app["activeProject"] = active.clone();
    }
    let drafts = if exists(db, "code_drafts")? {
        rows(db, "code_drafts", "draft_key", &mut budget)?
    } else {
        chat_annotations::check_record(db, &app_bytes)?;
        original["drafts"].as_object().map(|o| o.iter().map(|(k,v)| (k.clone(),v.clone())).collect())
            .unwrap_or_default()
    };
    let mut baselines: BTreeMap<String, serde_json::Map<String, Value>> =
        tasks.iter().map(|(id, _)| (id.clone(), serde_json::Map::new())).collect();
    for (key, value) in &drafts {
        let project = owners.get(key).ok_or(StorageError("CONFLICT"))?;
        safe_prompt(value, project, &mut refs, &budget)?;
        draft_baseline(db, project, key, value, &task_projects, &mut refs, &mut baselines, &budget)?;
    }
    for (owner, value) in rows(db, "saved_prompts", "owner_key", &mut budget)? {
        let project = owners.get(&owner).ok_or(StorageError("CONFLICT"))?;
        safe_prompt(&value, project, &mut refs, &budget)?;
        draft_baseline(db, project, &owner, &value, &task_projects, &mut refs, &mut baselines, &budget)?;
    }
    let mut baseline_rows = Vec::with_capacity(tasks.len());
    for (id, task) in &mut tasks {
        let files = baselines.remove(id).ok_or(StorageError("CONFLICT"))?;
        let revision = baseline_revision(&files)?;
        task["baselineRevision"] = json!(revision);
        task["revision"] = json!(revision);
        task["changes"] = json!([]);
        let raw = Value::Object(files).to_string();
        if raw.len() > MAX_ROW { return fail("UNSUPPORTED"); }
        baseline_rows.push((id.clone(), revision, raw));
    }
    chat_index::restore(&mut app, &original, &tasks, &project_ids, &budget)?;
    let mut archive_metadata = Vec::new();
    let mut archive_ids = BTreeSet::new();
    if exists(db, "imported_chats")? {
        let mut q = db.prepare("SELECT id,CAST(provenance AS BLOB) FROM imported_chats ORDER BY rowid")
            .map_err(|_| StorageError("CORRUPT"))?;
        let mut cursor = q.query([]).map_err(|_| StorageError("CORRUPT"))?;
        while let Some(row) = cursor.next().map_err(|_| StorageError("CORRUPT"))? {
            let id: String = row.get(0).map_err(|_| StorageError("CORRUPT"))?;
            let bytes = bounded_blob(row, 1).map_err(|_| StorageError("CORRUPT"))?
                .ok_or(StorageError("UNSUPPORTED"))?;
            if !ident(&id) || task_projects.contains_key(&id) || !archive_ids.insert(id.clone()) {
                return fail("CONFLICT");
            }
            let value = budget.parse(&bytes)?;
            archive_metadata.push((id, keep(&value, &["format","sourceName","sourceDigest","importedAt","messageCount","omittedMessages","omittedBlocks"])));
        }
    }
    let mut history = Vec::new();
    if exists(db, "chat_history")? {
        let mut q = db.prepare("SELECT task_id,message_id,role,CAST(metadata AS BLOB),length(CAST(text AS BLOB)) FROM chat_history ORDER BY seq")
            .map_err(|_| StorageError("CORRUPT"))?;
        let mut cursor = q.query([]).map_err(|_| StorageError("CORRUPT"))?;
        while let Some(row) = cursor.next().map_err(|_| StorageError("CORRUPT"))? {
            let task: String = row.get(0).map_err(|_| StorageError("CORRUPT"))?;
            let id: String = row.get(1).map_err(|_| StorageError("CORRUPT"))?;
            let role: String = row.get(2).map_err(|_| StorageError("CORRUPT"))?;
            let bytes = bounded_blob(row, 3).map_err(|_| StorageError("CORRUPT"))?
                .ok_or(StorageError("UNSUPPORTED"))?;
            let size: usize = row.get::<_,i64>(4).map_err(|_| StorageError("CORRUPT"))?
                .try_into().map_err(|_| StorageError("CORRUPT"))?;
            budget.json = budget.json.checked_add(size).ok_or(StorageError("UNSUPPORTED"))?;
            let original = budget.parse(&bytes)?;
            let mut meta = keep(&original, &["id","role","at","outcome","images","annotations","captureTruncated","archiveAttachments","archiveDetails"]);
            if let Some(project) = task_projects.get(&task) {
                if meta.get("archiveAttachments").is_some() || meta.get("archiveDetails").is_some() {
                    return fail("UNSUPPORTED");
                }
                chat_files::retain_history(&original, &mut meta, &id, &role)?;
                collect_refs(&meta, project, &mut refs, &budget, 0)?;
            } else if archive_ids.contains(&task) {
                if let Some(items) = meta.get("archiveAttachments") {
                    for item in items.as_array().ok_or(StorageError("CORRUPT"))? {
                        if let Some(mime) = item.get("archiveImageMime").and_then(Value::as_str) {
                            let sha = item["sha256"].as_str().ok_or(StorageError("CORRUPT"))?;
                            let size = item["size"].as_u64().ok_or(StorageError("CORRUPT"))?;
                            let path = import_attachments::archive_image_path(&task, sha, mime).ok_or(StorageError("CORRUPT"))?;
                            add_reference(&mut refs, path, Some(size))?;
                        }
                    }
                }
                collect_refs(&meta, "", &mut refs, &budget, 0)?;
            } else {
                return fail("CONFLICT");
            }
            history.push((task,id,meta));
        }
    }
    // The original manual/demo journal can store file labels only in the
    // visible task message. Recover the same historical snapshots that the
    // detached importer supports while the original baseline is still here.
    // The indexed task and full untruncated message must match immutable
    // history. BoundBaseline verifies the original database's owner and
    // baseline revision, independent of the rebuilt draft-only revisions in
    // the planned tasks. An empty object map deliberately admits inline
    // baseline text only; no unmanaged workspace or unrelated object is read.
    let indexed: BTreeSet<String> = app["tasks"].as_array()
        .ok_or(StorageError("CORRUPT"))?.iter()
        .map(|task| task["id"].as_str().map(str::to_owned).ok_or(StorageError("CORRUPT")))
        .collect::<Result<_>>()?;
    let journal_recovery = chat_files::recover_journal(
        db, &mut tasks, &mut app, &indexed, &mut history, &BTreeMap::new(), &mut budget,
    )?;
    app["projects"] = json!(projects);
    app["drafts"] = Value::Object(drafts.iter().cloned().collect());
    app["memories"] = json!("");
    app["workflows"] = json!([]);
    app["runtime"] = json!({"status":"unavailable","binary":null,"liveVerified":false});
    app["preview"] = json!({"status":"stopped","url":null,"log":"","script":null});
    app["busy"] = json!(false);
    app["error"] = Value::Null;
    app["localMigration"] = json!({"mode":MODE,"workspaceRestored":false});
    if !journal_recovery.omissions.is_empty() {
        app["localMigration"]["journalOmissions"] = json!(journal_recovery.omissions);
    }
    let app_json = app.to_string();
    if app_json.len() > 16 * 1024 * 1024 { return fail("UNSUPPORTED"); }
    db.execute_batch("BEGIN IMMEDIATE").map_err(|_| StorageError("IO"))?;
    for p in &projects { write_json(db, "projects", "id", p["id"].as_str().ok_or(StorageError("CORRUPT"))?, p)?; }
    for (id, task) in &tasks { write_json(db, "tasks", "id", id, task)?; }
    for table in ["execution_receipts","code_schedules","activity_inbox","analytics_chats","analytics_events",
        "baselines","checkpoints","run_changes","restore_operations","captured_outputs"] {
        if exists(db, table)? {
            db.execute(&format!("DELETE FROM {table}"), []).map_err(|_| StorageError("IO"))?;
        }
    }
    // Never retain the original workspace baselines. Rebuild only detached
    // draft-owned content plus a canonical empty baseline for every other
    // saved task so the native selection path remains reachable.
    if !baseline_rows.is_empty() {
        if !exists(db, "baselines")? {
            db.execute_batch("CREATE TABLE baselines(task_id TEXT PRIMARY KEY,revision TEXT NOT NULL,json TEXT NOT NULL)")
                .map_err(|_| StorageError("IO"))?;
        }
        for (id, revision, raw) in baseline_rows {
            db.execute("INSERT INTO baselines(task_id,revision,json) VALUES(?1,?2,?3)",
                rusqlite::params![id,revision,raw]).map_err(|_| StorageError("IO"))?;
        }
    }
    for (id, meta) in archive_metadata {
        db.execute("UPDATE imported_chats SET provenance=?1 WHERE id=?2", rusqlite::params![meta.to_string(),id])
            .map_err(|_| StorageError("IO"))?;
    }
    for (task,id,meta) in history {
        db.execute("UPDATE chat_history SET metadata=?1 WHERE task_id=?2 AND message_id=?3",
            rusqlite::params![meta.to_string(),task,id]).map_err(|_| StorageError("IO"))?;
    }
    db.execute("UPDATE app SET json=? WHERE id=1", [app_json]).map_err(|_| StorageError("IO"))?;
    db.execute_batch("COMMIT; VACUUM").map_err(|_| StorageError("IO"))?;
    budget.check()?;
    let bytes = db.serialize("main").map_err(|_| StorageError("IO"))?.to_vec();
    if bytes.len() > 32 * 1024 * 1024 { return fail("UNSUPPORTED"); }
    let external_roots = project_roots.into_values().collect();
    Ok(PortableCodeImage {bytes, external_roots, references:refs})
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn portable_blob_limit_is_checked_before_copying() {
    let db = Connection::open_in_memory().unwrap();
    let at_limit = vec![0u8; MAX_ROW];
    let accepted = db.query_row("SELECT ?1", [&at_limit], |row| bounded_blob(row, 0)).unwrap();
    assert_eq!(accepted.as_deref(), Some(at_limit.as_slice()));
    let too_large = vec![0u8; MAX_ROW + 1];
    let rejected = db.query_row("SELECT ?1", [&too_large], |row| bounded_blob(row, 0)).unwrap();
    assert!(rejected.is_none());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn portable_lessons_keep_user_content_without_old_authority() {
    let project = json!({"lessons":[
        {"id":"lesson-1","title":"Check logs","text":"Inspect the build log", "applicability":"Before retrying",
         "status":"accepted","base":"old instructions", "sourceTaskId":"foreign", "validation":{"status":"passed"}},
        {"id":"lesson-2","title":"Review","text":"Review output","applicability":"After edits","status":"proposed","base":""}
    ]});
    let retained = detached_lessons(&project).unwrap().unwrap();
    assert_eq!(retained[0]["text"], "Inspect the build log");
    assert_eq!(retained[0]["status"], "accepted");
    assert!(retained[0]["sourceTaskId"].is_null());
    assert!(retained[0]["validation"].is_null());
    assert!(retained[1]["base"].is_null());
    let duplicate = json!({"lessons":[project["lessons"][0].clone(),project["lessons"][0].clone()]});
    assert!(detached_lessons(&duplicate).is_err());
}
