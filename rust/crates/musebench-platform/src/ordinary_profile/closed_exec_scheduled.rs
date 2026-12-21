// A scheduled task is deliberately not the selected task.  These helpers
// operate on its own row and summary without rewriting the selected task or
// any draft.  Callers must additionally verify the held schedule occurrence.
impl SavedExecReview {
    pub(crate) fn load_scheduled(
        occurrence: &super::super::schedules::SavedScheduleOccurrence,
        deadline: Instant,
    ) -> Result<Self> {
        let spec = occurrence.spec();
        if spec.full_access
            || spec.run_options.approval != "ask"
            || spec.project_id != occurrence.project_id()
            || spec.prompt.trim().is_empty()
            || spec.prompt.contains('\0')
            || spec.prompt.encode_utf16().count() > 16000
            || spec.title.trim().is_empty()
            || spec.title.encode_utf16().count() > 200
        {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(occurrence.profile())?;
        let slot = recovery::process_slot(&roots)?;
        let (file, stamp, epoch, _) =
            read_closed_db(&roots, deadline, |db| occurrence.verify(db, None))?;
        let checkout = context::ReviewedCheckout::open(&roots, occurrence.root(), deadline)?;
        let (task, _) = commit_closed(
            &roots,
            file,
            &stamp,
            epoch,
            deadline,
            |db| {
                occurrence.verify(db, None)?;
                let old: String = db.query_row(
                    "SELECT json FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=?",
                    [MEMBERS_LIMIT],
                    |r| r.get(0),
                )?;
                let mut app = parse(&old)?;
                if app["busy"] != false
                    || app["preview"]["status"] != "stopped"
                    || app["runtime"]["permissionVerified"] == true
                    || !app["runtime"]["pending"].is_null()
                    || !app["runtime"]["sessionId"].is_null()
                    || matches!(
                        app["runtime"]["cleanup"].as_str(),
                        Some("pending" | "unconfirmed")
                    )
                    || app["tasks"]
                        .as_array()
                        .is_none_or(|v| v.iter().any(|t| t["runtimeBusy"] == true))
                {
                    return Err(Unsupported);
                }
                let id = journal::uuid(db)?;
                let now = records::now(db)?;
                let options = serde_json::to_value(&spec.run_options).map_err(|_| Unsupported)?;
                let task = json!({"id":id,"projectId":occurrence.project_id(),"title":spec.title,"createdAt":now,"updatedAt":now,
                "request":spec.prompt,"mode":"muse","runOptions":options,"plan":"Scheduled request explicitly enabled by the user.",
                "criteria":[],"planApproved":false,"baselineRevision":checkout.revision(),"revision":checkout.revision(),
                "changes":[],"messages":[],"shellResults":[],"runs":[],"promptQueue":[],"queuePaused":true,
                "check":null,"previewRevision":null,"acceptedRevision":null,"runtimeComplete":false,
                "scheduleOrigin":{"id":occurrence.id(),"runId":occurrence.run_id()}});
                let summary = json!({"id":id,"projectId":occurrence.project_id(),"title":spec.title,"chatRelation":null,"mode":"muse",
                "createdAt":now,"updatedAt":now,"acceptedRevision":null,"runtimeBusy":false,"runtimeStatus":null,
                "runtimeComplete":false,"pinned":false,"archived":false,"archivedAt":null});
                app["tasks"]
                    .as_array_mut()
                    .ok_or(Unsupported)?
                    .insert(0, summary);
                let next: String = db.query_row(
                    "SELECT json_set(?1,'$.tasks',json(?2))",
                    params![old, app["tasks"].to_string()],
                    |r| r.get(0),
                )?;
                if next.len() > MEMBERS_LIMIT as usize {
                    return Err(Unsupported);
                }
                db.execute(
                    "INSERT INTO tasks(id,json) VALUES(?1,?2)",
                    params![id, task.to_string()],
                )?;
                db.execute(
                    "INSERT INTO history_coverage(task_id,coverage) VALUES(?1,'app-received')",
                    [&id],
                )?;
                db.execute(
                    "INSERT INTO analytics_chats(task_id,title) VALUES(?1,?2)",
                    params![id, spec.title],
                )?;
                db.execute(
                    "INSERT INTO baselines(task_id,revision,json) VALUES(?1,?2,?3)",
                    params![id, checkout.revision(), checkout.files().to_string()],
                )?;
                if db.execute(
                    "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
                    params![next, old],
                )? != 1
                {
                    return Err(Stale);
                }
                occurrence.attach(db, &id)?;
                Ok(id)
            },
            || checkout.verify(&roots, deadline),
        )?;
        // Once the child and occurrence are durable, any failure is ambiguous;
        // the scheduler must settle it without creating a second child.
        Self::load_source(
            occurrence.profile(),
            occurrence.project_id(),
            &task,
            None,
            None,
            Some((occurrence.clone(), slot)),
            None,
            deadline,
        )
        .map_err(|_| Unknown)
    }
}

pub(super) fn scheduled_rows(db: &Connection, project: &str, task: &str) -> Result<Rows> {
    current_schema(db)?;
    let (app, task_row, project_row): (String, String, String) = db.query_row(
        "SELECT a.json,t.json,p.json FROM app a JOIN tasks t ON t.id=?1 JOIN projects p ON p.id=?2
         WHERE a.id=1 AND json_extract(t.json,'$.projectId')=p.id
         AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(t.json AS BLOB))<=?3
         AND length(CAST(p.json AS BLOB))<=?3",
        params![task, project, MEMBERS_LIMIT],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).optional()?.ok_or(Stale)?;
    let a = parse(&app)?;
    let t = parse(&task_row)?;
    let p = parse(&project_row)?;
    if t["id"] != task
        || p["id"] != project
        || t["projectId"] != project
        || !a["projects"]
            .as_array()
            .is_some_and(|items| items.iter().filter(|v| v["id"] == project).eq([&p]))
        || !a["tasks"].as_array().is_some_and(|items| {
            let mut found = items.iter().filter(|v| v["id"] == task);
            found
                .next()
                .is_some_and(|v| v["projectId"] == project && v["updatedAt"] == t["updatedAt"])
                && found.next().is_none()
        })
        || a["task"]["id"] == task
    {
        return Err(Stale);
    }
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM code_drafts WHERE draft_key=?1)",
        [format!("{project}:{task}")],
        |r| r.get(0),
    )?;
    if exists {
        return Err(Stale);
    }
    Ok(Rows {
        app,
        task: task_row,
        project: project_row,
        draft: None,
        background: true,
    })
}

pub(super) fn scheduled_save(
    db: &Connection,
    raw: &Rows,
    task: &Value,
    id: &str,
    modified: &str,
) -> Result<()> {
    let mut app = parse(&raw.app)?;
    let mut matches = app["tasks"]
        .as_array_mut()
        .ok_or(Unsupported)?
        .iter_mut()
        .filter(|item| item["id"] == id);
    let summary = matches.next().ok_or(Stale)?;
    summary["updatedAt"] = json!(modified);
    summary["runtimeComplete"] = json!(task["runtimeComplete"] == true);
    summary["acceptedRevision"] = task["acceptedRevision"].clone();
    if matches.next().is_some() {
        return Err(Stale);
    }
    // A completed user turn can clear its own draft while another chat is selected.
    // Scheduled tasks do not own a draft and leave the original map untouched.
    let sql=if raw.draft.is_some(){
        "SELECT json_set(?1,'$.tasks',json((SELECT json_group_array(json(s)) FROM (
            SELECT entry.value AS s FROM json_each(?2) entry JOIN tasks t ON t.id=json_extract(entry.value,'$.id')
            ORDER BY json_extract(t.json,'$.updatedAt') DESC,t.rowid DESC))),
            '$.drafts',json((SELECT json_group_object(draft_key,json(json)) FROM code_drafts)))"
    }else{"SELECT json_set(?1,'$.tasks',json(?2))"};
    let app: String = db.query_row(
        sql,
        params![raw.app, app["tasks"].to_string()],
        |r| r.get(0),
    )?;
    if app.len() > MEMBERS_LIMIT as usize
        || db.execute(
            "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
            params![app, raw.app],
        )? != 1
    {
        return Err(Stale);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduled_save_keeps_selected_task_and_all_drafts() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE app(id INTEGER PRIMARY KEY,json TEXT NOT NULL)")
            .unwrap();
        let app = json!({"task":{"id":"selected","messages":["kept"]},
            "activeProject":{"id":"other"},"drafts":{"other:selected":{"text":"do not erase"}},
            "tasks":[{"id":"selected","updatedAt":"before"},
                {"id":"scheduled","projectId":"p","updatedAt":"before","pinned":true}]});
        let before = app.to_string();
        db.execute("INSERT INTO app VALUES(1,?)", [&before])
            .unwrap();
        let raw = Rows {
            app: before,
            task: String::new(),
            project: String::new(),
            draft: None,
            background: true,
        };
        let task = json!({"runtimeComplete":true,"acceptedRevision":"r"});
        scheduled_save(&db, &raw, &task, "scheduled", "after").unwrap();
        let text: String = db
            .query_row("SELECT json FROM app", [], |r| r.get(0))
            .unwrap();
        let after = parse(&text).unwrap();
        assert_eq!(after["task"], app["task"]);
        assert_eq!(after["activeProject"], app["activeProject"]);
        assert_eq!(after["drafts"], app["drafts"]);
        assert_eq!(after["tasks"][0], app["tasks"][0]);
        assert_eq!(after["tasks"][1]["pinned"], true);
        assert_eq!(after["tasks"][1]["updatedAt"], "after");
        assert_eq!(after["tasks"][1]["runtimeComplete"], true);
    }
}
