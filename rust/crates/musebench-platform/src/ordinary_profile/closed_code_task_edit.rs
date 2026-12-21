use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TaskReviewStamp {
    file: Identity,
    epoch: u64,
    modified: u64,
    bytes: u64,
    counter: [u8; 4],
}
impl TaskReviewStamp {
    fn from(file: Identity, epoch: u64, stamp: &DatabaseStamp) -> Self {
        Self {
            file,
            epoch,
            modified: stamp.modified,
            bytes: stamp.bytes,
            counter: stamp.counter,
        }
    }
}

#[derive(Clone, Debug)]
pub enum SavedChatChange {
    Rename(String),
    Pin(bool),
    Archive(bool),
    Queue(SavedQueue, SavedQueueChange),
    Goal(SavedTaskGoal, SavedGoalChange),
    RunOption(SavedRunOptions,SavedOptionChange),
    Workflow(SavedWorkflows, String, String, String),
}

#[derive(PartialEq)]
struct Review {
    app: String,
    task_raw: String,
    record: Value,
    root: String,
    selected_root: Option<String>,
}
fn review(db:&Connection, active_project:Option<&str>, active_task:Option<&str>, project:&str, task:&str, updated:&str)->Result<Review> {
    review_with_goal(db,active_project,active_task,project,task,updated,false)
}
fn review_with_goal(
    db: &Connection,
    active_project: Option<&str>,
    active_task: Option<&str>,
    project: &str,
    task: &str,
    updated: &str,
    permit_saved_armed_goal:bool,
) -> Result<Review> {
    review_for_action(db,active_project,active_task,project,task,updated,permit_saved_armed_goal,EditScope::Controls)
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum EditScope { Controls, Queue, Metadata, Removal }

fn fresh_side_queue_task(db: &Connection, app: &Value, task: &Value) -> bool {
    let verify = || -> Result<bool> {
        let relation = &task["chatRelation"];
        let Some(fields) = relation.as_object() else { return Ok(false); };
        if task["mode"] != "muse" || task["requestOrigin"] != "placeholder"
            || task["request"] != "Side chat" || task["archived"] == true
            || relation["kind"] != "side" || relation["context"] != "fresh"
            || fields.len() != 5
            || !fields.keys().all(|k| matches!(k.as_str(), "kind" | "context" | "parentTaskId" | "parentTitle" | "createdAt"))
            || relation["createdAt"] != task["createdAt"] {
            return Ok(false);
        }
        let id = task["id"].as_str().filter(|s| valid_id(s)).ok_or(Unsupported)?;
        let project = task["projectId"].as_str().filter(|s| valid_id(s)).ok_or(Unsupported)?;
        let parent = relation["parentTaskId"].as_str().filter(|s| valid_id(s) && *s != id).ok_or(Unsupported)?;
        let label = relation["parentTitle"].as_str().filter(|s| !s.trim().is_empty() && !s.contains('\0') && s.encode_utf16().count() <= 100).ok_or(Unsupported)?;
        let stamp = relation["createdAt"].as_str().ok_or(Unsupported)?;
        let valid_stamp: bool = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1)=?1", [stamp], |r| r.get(0)).optional()?.unwrap_or(false);
        if !valid_stamp { return Ok(false); }

        // Apply every existing simple-task restriction to the body, admitting
        // only the two structural fields produced by fresh-side publication.
        let mut plain = task.clone();
        plain["chatRelation"] = Value::Null;
        plain["requestOrigin"] = json!("initial");
        if !simple_saved_task(&plain) { return Ok(false); }

        let rows = app["tasks"].as_array().ok_or(Unsupported)?;
        let matching = |key: &str| {
            let mut found = rows.iter().filter(|row| row["id"] == key);
            let row = found.next()?;
            found.next().is_none().then_some(row)
        };
        let child_row = matching(id).ok_or(Stale)?;
        let parent_row = matching(parent).ok_or(Stale)?;
        if child_row["projectId"] != project || child_row["mode"] != "muse"
            || child_row["createdAt"] != stamp || child_row["chatRelation"] != *relation
            || child_row["updatedAt"] != task["updatedAt"] || child_row["title"] != task["title"]
            || child_row["archived"] == true || child_row["runtimeBusy"] == true {
            return Ok(false);
        }
        let raw: String = db.query_row(
            "SELECT json FROM tasks WHERE id=?1 AND length(CAST(json AS BLOB))<=?2",
            params![parent, MEMBERS_LIMIT], |r| r.get(0),
        )?;
        let owner = json_value(&raw)?;
        Ok(owner["id"] == parent && owner["projectId"] == project
            && owner["mode"] == "muse" && owner["title"] == label
            && owner["archived"] != true && simple_saved_task(&owner)
            && parent_row["projectId"] == project && parent_row["title"] == owner["title"]
            && parent_row["updatedAt"] == owner["updatedAt"]
            && parent_row["chatRelation"] == owner["chatRelation"]
            && parent_row["mode"] == owner["mode"] && parent_row["archived"] != true
            && parent_row["runtimeBusy"] != true)
    };
    verify().unwrap_or(false)
}

fn review_queue_edit(
    db: &Connection, active_project: Option<&str>, active_task: Option<&str>,
    project: &str, task: &str, updated: &str,
) -> Result<Review> {
    review_for_action(db, active_project, active_task, project, task, updated, false, EditScope::Queue)
}
fn review_for_action(
    db: &Connection,
    active_project: Option<&str>,
    active_task: Option<&str>,
    project: &str,
    task: &str,
    updated: &str,
    permit_saved_armed_goal: bool,
    scope: EditScope,
) -> Result<Review> {
    current_schema(db)?;
    let (app,raw,root):(String,String,String)=db.query_row(
        "SELECT a.json,t.json,json_extract(p.json,'$.root') FROM app a, tasks t,projects p
         WHERE a.id=1 AND t.id=?1 AND p.id=?2 AND json_extract(t.json,'$.id')=t.id
           AND json_extract(t.json,'$.projectId')=p.id AND p.id=json_extract(p.json,'$.id')
           AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(t.json AS BLOB))<=?3
           AND 1=(SELECT count(*) FROM json_each(a.json,'$.projects') s WHERE json_extract(s.value,'$.id')=p.id
                                                                  AND json_extract(s.value,'$.root')=json_extract(p.json,'$.root'))",
        params![task,project,MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(Stale)?;
    let a = json_value(&app)?;
    let t = json_value(&raw)?;
    if a["activeProject"]["id"].as_str() != active_project
        || a["task"]["id"].as_str() != active_task
        || t["updatedAt"] != updated
    {
        return Err(Stale);
    }
    let mut rows = a["tasks"]
        .as_array()
        .ok_or(Unsupported)?
        .iter()
        .filter(|v| v["id"] == task);
    let summary = rows.next().ok_or(Stale)?;
    if rows.next().is_some()
        || summary["projectId"] != project
        || summary["updatedAt"] != updated
        || summary["title"] != t["title"]
        || (summary["pinned"] == true) != (t["pinned"] == true)
        || (summary["archived"] == true) != (t["archived"] == true)
        || active_task == Some(task) && a["task"] != t
    {
        return Err(Stale);
    }
    let settled_goal=permit_saved_armed_goal && active_project==Some(project) && active_task==Some(task)
        && super::super::exec_turn::editable_settled_goal(db,&a,&t)?;
    // A settled chat can keep its receipts, context and saved connection while
    // the display metadata changes. This never authorizes execution or deletion.
    let metadata = scope == EditScope::Metadata;
    if metadata && (runtime_in_transition(&a) || !ledger_idle(db)?) {
        return Err(Unsupported);
    }
    let supported = |record: &Value| {
        simple_saved_task_with_goal(record, permit_saved_armed_goal)
            || scope == EditScope::Queue && fresh_side_queue_task(db, &a, record)
            || metadata && passive_navigation_task(db, record, if record["id"] == task {
                Some(root.as_str())
            } else { a["activeProject"]["root"].as_str() })
            || matches!(scope, EditScope::Metadata | EditScope::Removal) && archived_removal::local_metadata_target(db, record, &a).is_ok()
            || scope == EditScope::Removal && archived_removal::settled_check_target(db, record, &a).is_ok()
    };
    if !supported(&t) && !settled_goal
        || a["busy"] == true
        || a["runtime"]["permissionVerified"] == true
        || !a["runtime"]["sessionId"].is_null()
        || matches!(
            a["runtime"]["cleanup"].as_str(),
            Some("pending" | "unconfirmed")
        )
        || a["preview"]["status"] != "stopped"
        || a["tasks"]
            .as_array()
            .ok_or(Unsupported)?
            .iter()
            .any(|s| s["runtimeBusy"] == true)
        || !a["task"].is_null() && !supported(&a["task"]) && !settled_goal
    {
        return Err(Unsupported);
    }
    let held = a["activeProject"]["root"].as_str().map(str::to_owned);
    if active_project.is_some() != held.is_some() {
        return Err(Stale);
    }
    if let Some(id) = active_project {
        let present:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1 AND json_extract(json,'$.root')=json_extract(?2,'$.activeProject.root'))",params![id,app],|r|r.get(0))?;
        if !present {
            return Err(Stale);
        }
    }
    if let Some(id) = active_task {
        let same:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?1 AND json(json)=json_extract(?2,'$.task'))",params![id,app],|r|r.get(0))?;
        if !same {
            return Err(Stale);
        }
    }
    let consistent:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM history_coverage WHERE task_id=?1 AND coverage IN ('app-received','retained-legacy')) AND NOT EXISTS (
       SELECT 1 FROM json_each(?2,'$.messages') m LEFT JOIN chat_history h ON h.task_id=?1 AND h.message_id=json_extract(m.value,'$.id')
       WHERE h.message_id IS NULL OR h.role IS NOT json_extract(m.value,'$.role')
          OR (CASE WHEN ?4 AND json_type(m.value,'$.contextTruncated')='true'
                   THEN substr(h.text,1,length(json_extract(m.value,'$.text'))) ELSE h.text END)
                IS NOT json_extract(m.value,'$.text')
          OR json_extract(h.metadata,'$.id') IS NOT h.message_id OR json_extract(h.metadata,'$.role') IS NOT h.role)
       AND NOT EXISTS(SELECT 1 FROM json_each(?3,'$.tasks') s LEFT JOIN tasks t ON t.id=json_extract(s.value,'$.id')
           WHERE t.id IS NULL OR json_extract(s.value,'$.updatedAt') IS NOT json_extract(t.json,'$.updatedAt')
              OR strftime('%Y-%m-%dT%H:%M:%fZ',json_extract(s.value,'$.updatedAt')) IS NOT json_extract(s.value,'$.updatedAt'))",
       params![task,raw,app,metadata],|r|r.get(0))?;
    if !consistent {
        return Err(Unsupported);
    }
    Ok(Review {
        app,
        task_raw: raw,
        record: t,
        root,
        selected_root: held,
    })
}
impl OrdinarySavedNavigation {
    pub fn edit_chat(
        profile: Arc<OrdinaryProfile>,
        active_project: Option<&str>,
        active_task: Option<&str>,
        project: &str,
        task: &str,
        updated: &str,
        change: SavedChatChange,
        deadline: Instant,
    ) -> Result<()> {
        if !valid_id(project)
            || !valid_id(task)
            || active_project.is_some_and(|s| !valid_id(s))
            || active_task.is_some_and(|s| !valid_id(s))
        {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let metadata = matches!(change, SavedChatChange::Archive(_) | SavedChatChange::Pin(_) | SavedChatChange::Rename(_));
        let offline = metadata || matches!(change, SavedChatChange::Queue(_, SavedQueueChange::Handoff { .. }));
        let _exclusive = if offline {
            no_pending_session_open(&roots)?;
            Some(super::super::exec_turn::offline_slot(&roots)?)
        } else { None };
        let read =
            |db: &Connection| review_for_action(db, active_project, active_task, project, task, updated,
                matches!(change, SavedChatChange::Goal(..)),
                if metadata { EditScope::Metadata } else if matches!(change, SavedChatChange::Queue(..)) { EditScope::Queue } else { EditScope::Controls });
        let (identity, stamp, epoch, before) = read_closed_db(&roots, deadline, read)?;
        let destination = roots.hold_project_workspace(&before.root)?;
        let selected = before
            .selected_root
            .as_ref()
            .filter(|p| **p != before.root)
            .map(|p| roots.hold_project_workspace(p))
            .transpose()?;
        if let SavedChatChange::Queue(queue, _) = &change {
            // Queue review belongs to the selected source chat. A handoff can
            // target another project, so compare against its held source root.
            queue.check_workspace(&roots, selected.as_ref().unwrap_or(&destination))?;
        }
        let (queue_source, queue_media) = if let SavedChatChange::Queue(queue, SavedQueueChange::AddDraft) = &change {
            (Some(source::SourceCapture::open(&roots, &before.root, deadline)?),
                Some(queue.hold_media(&roots, deadline)?))
        } else if matches!(&change, SavedChatChange::Queue(_, SavedQueueChange::EditFiles { files, .. }) if !files.is_empty()) {
            (Some(source::SourceCapture::open(&roots, &before.root, deadline)?), None)
        } else if let SavedChatChange::Queue(queue, SavedQueueChange::Handoff { .. }) = &change {
            // The selected chat owns the files. The recipient may be in another project.
            let source = if queue.handoff_has_files() {
                Some(source::SourceCapture::open(&roots, before.selected_root.as_deref().ok_or(Stale)?, deadline)?)
            } else { None };
            (source, None)
        } else {
            (None, None)
        };
        let verify = || {
            if offline {
                no_pending_session_open(&roots)?;
                if roots.profile.schedule_runtime_in_use.load(Ordering::Acquire) { return Err(Unsupported); }
            }
            if let Some(source) = &queue_source {
                source.verify(&roots, deadline)?;
            }
            if let Some(media) = &queue_media {
                media.verify(&roots, deadline)?;
            }
            roots.check_project_workspace(&destination)?;
            if let Some(w) = &selected {
                roots.check_project_workspace(w)?;
            }
            if let SavedChatChange::Queue(queue, _) = &change {
                queue.check_workspace(&roots, selected.as_ref().unwrap_or(&destination))?;
            }
            Ok(())
        };
        // A draft transfer inserts a fresh ID and timestamp and removes the draft.
        // Keep its exact database representation only until the immediate readback.
        let adding = matches!(&change, SavedChatChange::Queue(_, SavedQueueChange::AddDraft));
        let mut append_post = None;
        let committed = commit_closed(
            &roots,
            identity,
            &stamp,
            epoch,
            deadline,
            |db| {
                if read(db)? != before {
                    return Err(Stale);
                }
                let mut t = before.record.clone();
                let now: String =
                    db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
                        r.get(0)
                    })?;
                // Electron purges old archives during startup. The standalone
                // reader keeps them, including legacy chats without a date.
                // Explicit restore is safe even after the retention interval.
                let restoring = t["archived"] == true && matches!(change, SavedChatChange::Archive(false));
                if restoring {
                    // Do not silently replace a legacy cached draft with a
                    // different copy when the controller refreshes its map.
                    let app = json_value(&before.app)?;
                    let summary = app["tasks"].as_array().ok_or(Stale)?.iter()
                        .find(|row| row["id"] == task).ok_or(Stale)?;
                    if summary["archivedAt"] != t["archivedAt"] { return Err(Stale); }
                    if !app["drafts"].is_null() {
                        let stored = original_drafts(db)?;
                        let drafts = app["drafts"].as_object().ok_or(Unsupported)?;
                        if drafts.iter().any(|(key, draft)| stored.get(key) != Some(draft)) {
                            return Err(Stale);
                        }
                    }
                }
                if t["archived"] == true && !restoring {
                    let eligible: bool = db.query_row(
                        "SELECT coalesce(julianday(?)-julianday(?)<30,0)",
                        params![now, t["archivedAt"].as_str()],
                        |r| r.get(0),
                    )?;
                    if !eligible {
                        return Err(Unsupported);
                    }
                }
                match &change {
                    SavedChatChange::RunOption(view,change)=>run_options::apply(view,change,TaskReviewStamp::from(identity,epoch,&stamp),&before,&mut t)?,
                    SavedChatChange::Workflow(view, workflow, request, objective) => {
                        workflows::queue_phases(db, view, workflow, request, objective, TaskReviewStamp::from(identity,epoch,&stamp), &before, &mut t, &now)?;
                    }
                    SavedChatChange::Goal(owner,action)=>goal::apply(owner,action,TaskReviewStamp::from(identity,epoch,&stamp),&before,&mut t)?,
                    SavedChatChange::Queue(queue, action) => {
                        queue::apply(
                            db,
                            queue,
                            action,
                            TaskReviewStamp::from(identity, epoch, &stamp),
                            &before,
                            queue_source.as_ref(),
                            &mut t,
                            &now,
                        )?;
                    }
                    SavedChatChange::Rename(name) => {
                        let value = name.trim_matches(|c: char| {
                            c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()
                        });
                        if name.encode_utf16().count() > 100
                            || name.contains('\0')
                            || value.is_empty()
                        {
                            return Err(Unsupported);
                        }
                        t["title"] = json!(value);
                    }
                    SavedChatChange::Pin(v) => {
                        if *v && t["archived"] == true {
                            return Err(Unsupported);
                        }
                        t["pinned"] = json!(v);
                    }
                    SavedChatChange::Archive(v) => {
                        if *v && t["archived"] != true {
                            t["archivedAt"] = json!(now);
                        }
                        if !*v {
                            t["archivedAt"] = Value::Null;
                        }
                        t["archived"] = json!(v);
                    }
                }
                if t["archived"] == true || restoring {
                    // Restoring a chat never starts its saved queue.
                    t["queueHold"] = json!(true);
                    t["queuePaused"] = json!(true);
                    t["pinned"] = json!(false);
                }
                if t == before.record {
                    return Ok(Some(before.app.clone()));
                }
                let modified: String = db.query_row(
                    "SELECT max(?1,strftime('%Y-%m-%dT%H:%M:%fZ',?2,'+0.001 seconds'))",
                    params![now, updated],
                    |r| r.get(0),
                )?;
                t["updatedAt"] = json!(modified);
                if t["mode"] == "muse" {
                    db.execute("INSERT INTO analytics_chats(task_id,title) VALUES(?,?) ON CONFLICT(task_id) DO UPDATE SET title=excluded.title WHERE title!=excluded.title",params![task,t["title"].as_str().ok_or(Unsupported)?])?;
                    for msg in t["messages"].as_array().ok_or(Unsupported)? {
                        if msg["role"] == "user" {
                            let at: Option<String> = db.query_row(
                                "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?)",
                                [msg["at"].as_str()],
                                |r| r.get(0),
                            )?;
                            if let Some(at) = at {
                                db.execute("INSERT OR IGNORE INTO analytics_events(task_id,event_id,kind,at,label) VALUES(?,?,'messages',?,'')",params![task,msg["id"].as_str(),at])?;
                            }
                        }
                    }
                }
                // Keep opaque fields in the controller's original encoding.
                let mut raw = before.task_raw.clone();
                let mut patch = db.prepare("SELECT json_set(?1,?2,json(?3))")?;
                for key in [
                    "title",
                    "pinned",
                    "archived",
                    "archivedAt",
                    "queueEnabled",
                    "workflowReceipts",
                    "handoffReceipts",
                    "promptQueue",
                    "goal",
                    "runOptions",
                    "queuePaused",
                    "queueHold",
                    "updatedAt",
                ] {
                    if t.get(key) != before.record.get(key) {
                        if key == "promptQueue" {
                            if let SavedChatChange::Queue(_, action @ (SavedQueueChange::Edit { .. }
                                | SavedQueueChange::EditPrompt { .. } | SavedQueueChange::EditFiles { .. })) = &change {
                                raw = queue::patch_edit(db, &raw, action, &t[key])?;
                                continue;
                            }
                        }
                        raw = patch.query_row(
                            params![raw, format!("$.{key}"), t[key].to_string()],
                            |r| r.get(0),
                        )?;
                    }
                }
                if raw.len() > MEMBERS_LIMIT as usize
                    || db.execute(
                        "UPDATE tasks SET json=? WHERE id=? AND json=?",
                        params![raw, task, before.task_raw],
                    )? != 1
                {
                    return Err(Stale);
                }
                // Beginning or saving a queue edit does not own any drafts.
                // Retain the controller's cache, including legacy-only entries.
                let app = if matches!(&change, SavedChatChange::Queue(_, action)
                    if !matches!(action, SavedQueueChange::AddDraft)) {
                    before.app.clone()
                } else {
                    let draft_bytes:i64=db.query_row("SELECT coalesce(sum(length(CAST(json AS BLOB))+length(CAST(draft_key AS BLOB))+8),0) FROM code_drafts",[],|r|r.get(0))?;
                    if draft_bytes > MEMBERS_LIMIT {
                        return Err(Unsupported);
                    }
                    db.query_row("SELECT json_set(?1,'$.drafts',json((SELECT json_group_object(draft_key,json(json)) FROM code_drafts)))",
                        [&before.app], |r| r.get(0))?
                };
                // Preserve the untouched active task and unrelated app fields.
                let post:String=db.query_row("SELECT json_set(?1,'$.task',json(CASE WHEN json_extract(?1,'$.task.id')=?2
                       THEN ?3 ELSE json_extract(?1,'$.task') END),'$.error',NULL,
                       '$.tasks',json((SELECT json_group_array(json(summary)) FROM (
                           SELECT CASE WHEN t.id=?2 THEN json_set(s.value,'$.title',json_extract(?3,'$.title'),
                                  '$.updatedAt',json_extract(?3,'$.updatedAt'),'$.archivedAt',json_extract(?3,'$.archivedAt'),
                                  '$.pinned',json(CASE WHEN json_extract(?3,'$.pinned') THEN 'true' ELSE 'false' END),
                                  '$.archived',json(CASE WHEN json_extract(?3,'$.archived') THEN 'true' ELSE 'false' END))
                                ELSE s.value END AS summary
                           FROM json_each(?1,'$.tasks') s JOIN tasks t ON t.id=json_extract(s.value,'$.id')
                           ORDER BY json_extract(t.json,'$.updatedAt') DESC,t.rowid DESC))))",params![app,task,raw],|r|r.get(0))?;
                if post.len() > MEMBERS_LIMIT as usize
                    || db.execute(
                        "UPDATE app SET json=? WHERE id=1 AND json=?",
                        params![post, before.app],
                    )? != 1
                {
                    return Err(Stale);
                }
                if adding {
                    append_post = Some((raw, post));
                    Ok(None)
                } else {
                    Ok(Some(post))
                }
            },
            verify,
        );
        if let Some((expected_task, expected_app)) = append_post {
            // Only a lost commit acknowledgement may be reconciled. An admission
            // error before commit is definitive, even if the SQL closure ran.
            let expected_epoch = match committed {
                Ok((None, next)) => next,
                Err(Unknown) => epoch.checked_add(1).ok_or(Unknown)?,
                Err(error) => return Err(error),
                Ok((Some(_), _)) => return Err(Unknown),
            };
            let (fid, _, ep, exact) = read_closed_db(&roots, deadline, |db| {
                queue::append_matches(db, project, task, &expected_task, &expected_app)
            }).map_err(|_| Unknown)?;
            if fid != identity || ep != expected_epoch || !exact || verify().is_err() {
                return Err(Unknown);
            }
            return Ok(());
        }
        let (post, new_epoch) = committed?;
        let post = post.ok_or(Unknown)?;
        let (fid, _, ep, stored) = read_closed_db(&roots, deadline, |db| {
            Ok(db.query_row("SELECT json FROM app WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })?)
        })
        .map_err(|_| Unknown)?;
        if fid != identity || ep != new_epoch || post != stored || verify().is_err() {
            return Err(Unknown);
        }
        Ok(())
    }
}

mod archived_removal { include!("closed_archived_chat_removal.rs"); }
pub use archived_removal::ArchivedChatRemovalReview;
#[cfg(feature = "standalone-image")]
pub use archived_removal::UnarchivedChatRemovalReview;
pub(super) use archived_removal::can_select_attached_manual;

mod goal {include!("closed_code_goal.rs");}
pub use goal::{SavedGoalChange,SavedTaskGoal};
pub(super) use goal::supported as supported_goal;

mod queue {
    include!("closed_code_queue.rs");
}
pub use queue::{SavedQueue, SavedQueueChange, SavedQueueRow};

mod workflows { include!("closed_code_workflows.rs"); }
pub use workflows::{SavedWorkflows, SavedWorkflowChange};

mod run_options {include!("closed_code_run_options.rs");}
pub use run_options::{SavedRunOptions,SavedOptionChange};

// Original restoreRunOptions falls back as a whole for malformed saved values.
pub(super) fn restored_run_options(value:&Value)->Value{
    if queue::options(value){value.clone()}else{json!({"reasoning":"high","approval":"ask","budget":"extended"})}
}
