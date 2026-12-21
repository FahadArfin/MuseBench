// The original Work service's private controller. Only a source-format, fully
// closed database is eligible for creation from the ordinary native library.
use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;
use std::collections::BTreeSet;

const BRIEF: &str =
    "Creative Work project. Direct edits remain local until an explicit Muse action.";
const PLAN: &str = "Review the request and local project. Describe the intended change, then approve this plan before accepting work.";
const WELCOME: &str = "Muse chat started. Send a request to connect with your selected approval access. Planning is optional; execution access is set in your connection settings.";
type Result<T> = std::result::Result<T, WorkSaveError>;
impl From<rusqlite::Error> for WorkSaveError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Compatibility
    }
}
pub(in super::super) struct Owners<'a> {
    pub item: &'a str,
    pub project: &'a str,
    pub task: &'a str,
    pub messages: [&'a str; 2],
    pub at: &'a str,
}
fn schema(db: &Connection) -> Result<()> {
    let mut query=db.prepare("SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*' ORDER BY name LIMIT 31")?;
    let ddl = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if ddl.len() != 29
        || format!("{:x}", Sha256::digest(ddl.join("\0")))
            != "cebf4834dabdad38f49c93de743d006ba520ce4b5ef908398b708134a5f9d802"
    {
        return Err(WorkSaveError::Compatibility);
    }
    Ok(())
}
pub(super) fn prepare(db: &Connection, bootstrap: bool, workspace: &str) -> Result<()> {
    if bootstrap {
        super::super::super::fresh_controller::create_schema(db)?;
        let workflows = super::super::super::fresh_controller::default_workflows()?;
        let app = json!({"projects":[],"activeProject":null,"task":null,"checkpoints":[],
            "preview":{"status":"stopped","url":null,"log":"","script":null},
            "runtime":{"status":"unavailable","permissionVerified":false,"cleanup":"confirmed","messages":[]},
            "busy":false,"error":null,"projectCreationRoot":workspace,"workflows":workflows,
            "drafts":{},"memories":"","tasks":[]});
        db.execute("INSERT INTO app(id,json) VALUES(1,?)", [app.to_string()])?;
    }
    schema(db)?;
    let ok:bool=db.query_row("SELECT coalesce(length(CAST(json AS blob))<=8388608 AND
        json_type(json,'$.projects')='array' AND json_array_length(json,'$.projects')<1000
        AND json_type(json,'$.tasks')='array' AND json_array_length(json,'$.tasks')<1000
        AND json_extract(json,'$.busy')=0 AND json_extract(json,'$.preview.status')='stopped'
        AND json_extract(json,'$.runtime.status')='unavailable' AND json_extract(json,'$.runtime.sessionId') IS NULL
        AND NOT EXISTS(SELECT 1 FROM json_each(app.json,'$.tasks') s WHERE json_extract(s.value,'$.runtimeBusy')=1)
        AND (SELECT count(*) FROM projects)=json_array_length(json,'$.projects')
        AND (SELECT count(*) FROM tasks)=json_array_length(json,'$.tasks'),0) FROM app WHERE id=1",[],|r|r.get(0)).optional()?.unwrap_or(false);
    if !ok {
        return Err(WorkSaveError::Compatibility);
    }
    Ok(())
}
pub(super) fn insert(db: &Connection, ids: &Owners, package: &[u8], workspace: &str) -> Result<()> {
    insert_with_brief(db, ids, package, workspace, BRIEF)
}
pub(super) fn insert_with_brief(db: &Connection, ids: &Owners, package: &[u8], workspace: &str, brief: &str) -> Result<()> {
    insert_with_options(db,ids,package,workspace,brief,json!({"reasoning":"high","approval":"ask","budget":"extended"}))
}
pub(super) fn insert_with_options(db:&Connection,ids:&Owners,package:&[u8],workspace:&str,brief:&str,options:serde_json::Value)->Result<()> {
    let title=musebench_core::work::error::utf16_prefix(brief,100).ok_or(WorkSaveError::Compatibility)?;
    let at = ids.at;
    let name = format!("musebench-work-{}", ids.item);
    let project = json!({"id":ids.project,"name":name,"root":workspace,"demo":false,"scripts":{},"repositoryUrl":null,"branch":null});
    let hash = format!("{:x}", Sha256::digest(package));
    let baseline_revision = format!("{:x}", Sha256::digest(format!("package.json\0{hash}\0")));
    let baseline = json!({"package.json":{"hash":&hash,"size":package.len(),"binary":false,"object":&hash,
        "text":std::str::from_utf8(package).map_err(|_|WorkSaveError::Rejected)?}});
    let mut messages = Vec::new();
    for (id, text) in ids.messages.iter().zip([WELCOME, PLAN]) {
        messages.push(json!({"id":id,"role":"system","text":text,"at":at}));
        let meta = json!({"id":id,"role":"system","at":at,"captureTruncated":false});
        db.execute("INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?,?,'system',?,?)",params![ids.task,id,text,meta.to_string()])?;
        let words = text
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .filter(|word| !word.is_empty())
            .map(str::to_ascii_lowercase)
            .collect::<BTreeSet<_>>();
        for term in words {
            db.execute(
                "INSERT INTO history_terms(task_id,term,message_id) VALUES(?,?,?)",
                params![ids.task, term, id],
            )?;
        }
    }
    let task = json!({"runOptions":options,
        "id":ids.task,"projectId":ids.project,"createdAt":at,"updatedAt":at,"title":title,"request":brief,
        "requestOrigin":"initial","mode":"muse","plan":PLAN,"criteria":["The requested change works in the preview.","The selected project check passes."],
        "planApproved":false,"baselineRevision":&baseline_revision,"revision":&baseline_revision,
        "changes":[],"shellResults":[],"runs":[],"promptQueue":[],"queuePaused":true,"check":null,"previewRevision":null,
        "acceptedRevision":null,"runtimeComplete":false,"queueHold":true,"messages":messages});
    let summary = json!({"id":ids.task,"projectId":ids.project,"title":title,"chatRelation":null,"mode":"muse",
        "createdAt":at,"updatedAt":at,"acceptedRevision":null,"runtimeBusy":false,"runtimeStatus":"unavailable",
        "runtimeComplete":false,"pinned":false,"archived":false,"archivedAt":null});
    db.execute(
        "INSERT INTO projects(id,json) VALUES(?,?)",
        params![ids.project, project.to_string()],
    )?;
    db.execute(
        "INSERT INTO tasks(id,json) VALUES(?,?)",
        params![ids.task, task.to_string()],
    )?;
    db.execute(
        "INSERT INTO history_coverage(task_id,coverage) VALUES(?,'app-received')",
        [ids.task],
    )?;
    db.execute(
        "INSERT INTO baselines(task_id,revision,json) VALUES(?,?,?)",
        params![ids.task, baseline_revision, baseline.to_string()],
    )?;
    db.execute(
        "INSERT INTO analytics_chats(task_id,title) VALUES(?,?)",
        params![ids.task, title],
    )?;
    // Use SQLite's JSON editor so unrelated stored values never pass through a
    // floating-point representation. The original sorts task summaries newest first.
    let changed = db.execute(
        "UPDATE app SET json=json_set(json,
        '$.projects[#]',json(?1),'$.activeProject',json(?1),'$.task',json(?2),'$.error',NULL,
        '$.tasks',json((SELECT json_group_array(json(row)) FROM (SELECT row FROM (
          SELECT value AS row,cast(key AS integer) AS position FROM json_each(app.json,'$.tasks')
          UNION ALL SELECT ?3,-1) ORDER BY json_extract(row,'$.updatedAt') DESC,position
        )))) WHERE id=1",
        params![project.to_string(), task.to_string(), summary.to_string()],
    )?;
    if changed != 1 {
        return Err(WorkSaveError::Rejected);
    }
    Ok(())
}

/// A new, private database containing only the selected detached projects.
pub(crate) struct MigrationWorkController {
    db: Connection,
    base: String,
}

pub(crate) fn migration_work_time() -> String {
    super::utc()
}
pub(crate) fn migration_work_id() -> Result<String> {
    super::random_uuid()
}

impl MigrationWorkController {
    pub(crate) fn new(base: String) -> Result<Self> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA foreign_keys=ON;PRAGMA secure_delete=ON")?;
        prepare(&db, true, &base)?;
        Ok(Self { db, base })
    }

    pub(crate) fn insert(
        &self, item: &str, project: &str, task: &str, package: &[u8], at: &str, legacy: bool,
    ) -> Result<()> {
        let messages = [migration_work_id()?, migration_work_id()?];
        let ids = Owners { item, project, task, messages: [&messages[0], &messages[1]], at };
        let root = format!(r"{}\work-{item}", self.base);
        let brief = if legacy {
            "Revise this private copy of the shared artifact. Publishing back to its space is a separate action."
        } else { BRIEF };
        insert_with_brief(&self.db, &ids, package, &root, brief)
    }

    pub(crate) fn finish(mut self) -> Result<Vec<u8>> {
        prepare(&self.db, false, &self.base)?;
        let ok: String = self.db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        if ok != "ok" { return Err(WorkSaveError::Rejected); }
        let mut image = self.db.serialize("main")?.to_vec();
        // An in-memory connection serializes an entirely checkpointed database.
        // Use SQLite's persisted read/write format for the ordinary WAL owner;
        // there are no journal frames or pending transactions in this image.
        if image.len() < 100 || &image[..16] != b"SQLite format 3\0" || image[18..20] != [1, 1] {
            return Err(WorkSaveError::Rejected);
        }
        image[18..20].copy_from_slice(&[2, 2]);
        Ok(image)
    }
}

#[cfg(test)]
mod rejected_package_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn invalid_package_leaves_controller_unchanged_and_retry_succeeds() {
        let db = Connection::open_in_memory().unwrap();
        prepare(&db, true, "workspace").unwrap();
        let ids = Owners { item: "item", project: "project", task: "task", messages: ["one", "two"], at: "2026-01-01T00:00:00.000Z" };
        let original: String = db.query_row("SELECT json FROM app WHERE id=1", [], |r| r.get(0)).unwrap();
        assert!(matches!(insert_with_options(&db, &ids, &[0xff], "workspace", "brief", json!({})), Err(WorkSaveError::Rejected)));
        let after: String = db.query_row("SELECT json FROM app WHERE id=1", [], |r| r.get(0)).unwrap();
        assert_eq!(after, original);
        for table in ["chat_history", "projects", "tasks", "baselines", "history_coverage", "history_terms", "analytics_chats"] {
            let count: i64 = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap();
            assert_eq!(count, 0, "{table}");
        }
        insert_with_options(&db, &ids, br#"{}"#, "workspace", "brief", json!({})).unwrap();
        let count: i64 = db.query_row("SELECT count(*) FROM tasks WHERE id='task'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 1);
        prepare(&db, false, "workspace").unwrap();
    }
}
