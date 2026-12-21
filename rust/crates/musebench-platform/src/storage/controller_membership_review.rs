//! Saved association observations from authenticated, private SQLite images.
//! No live controller, path access, normalization, merge or write authority.
use rusqlite::{types::ValueRef, Connection};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

const MAX_ROWS: usize = 10_000;
const MAX_ROW: usize = 2 * 1024 * 1024;
const MAX_TOTAL: usize = 8 * 1024 * 1024;
const PROJECT_DDL: &str = "CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)";
const TASK_DDL: &str = "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)";
const APP_DDL: &str = "CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL)";
#[derive(PartialEq)]
struct Project {
    name: String,
    root: String,
}
#[derive(PartialEq)]
struct Task {
    project: String,
    title: String,
    archived: bool,
    pinned: bool,
    archived_at: Option<String>,
}
pub(super) struct Rows {
    projects: BTreeMap<String, Project>,
    tasks: BTreeMap<String, Task>,
    unlisted_project_rows: usize,
}
fn text(value: &Value, limit: usize) -> Option<String> {
    let s = value.as_str()?;
    (!s.is_empty() && s.len() <= limit && !s.contains('\0')).then(|| s.into())
}
fn project(value: &Value) -> Option<Project> {
    Some(Project {
        name: text(value.get("name")?, 4096)?,
        root: text(value.get("root")?, 32768)?,
    })
}
fn boolean(value: Option<&Value>) -> Option<bool> {
    match value {
        None => Some(false),
        Some(v) => v.as_bool(),
    }
}
fn task(value: &Value) -> Option<Task> {
    let archived = boolean(value.get("archived"))?;
    let archived_at = match value.get("archivedAt") {
        None | Some(Value::Null) if !archived => None,
        Some(v) => Some(text(v, 128)?),
        _ => return None,
    };
    Some(Task {
        project: text(value.get("projectId")?, 512)?,
        title: text(value.get("title")?, 4096)?,
        archived,
        pinned: boolean(value.get("pinned"))?,
        archived_at,
    })
}
fn row_json(bytes: &[u8], total: &mut usize) -> Option<Value> {
    *total = total.checked_add(bytes.len())?;
    if bytes.len() > MAX_ROW || *total > MAX_TOTAL {
        return None;
    }
    let value: Value = serde_json::from_slice(bytes).ok()?;
    value.as_object()?;
    Some(value)
}
fn table(
    db: &Connection,
    sql: &str,
    deadline: Instant,
    total: &mut usize,
) -> Option<BTreeMap<String, Value>> {
    let mut stmt = db.prepare(sql).ok()?;
    let mut cursor = stmt.query([]).ok()?;
    let mut result = BTreeMap::new();
    while let Some(row) = cursor.next().ok()? {
        if result.len() >= MAX_ROWS || Instant::now() >= deadline {
            return None;
        }
        let (ValueRef::Text(id), ValueRef::Text(bytes)) =
            (row.get_ref(0).ok()?, row.get_ref(1).ok()?)
        else {
            return None;
        };
        if id.is_empty() || id.len() > 512 || id.contains(&0) {
            return None;
        }
        *total = total.checked_add(id.len())?;
        let id = std::str::from_utf8(id).ok()?.to_owned();
        let value = row_json(bytes, total)?;
        if value.get("id").and_then(Value::as_str) != Some(id.as_str())
            || result.insert(id, value).is_some()
        {
            return None;
        }
    }
    Some(result)
}
// Only the caller's already qualified, authenticated in-memory snapshot is read.
// Project membership is app.projects, matching original controller startup;
// the separate projects table corroborates records, never substitutes a list.
pub(super) fn read(db: &Connection, deadline: Instant) -> Option<Rows> {
    if Instant::now() >= deadline {
        return None;
    }
    for (name, expected) in [
        ("app", APP_DDL),
        ("projects", PROJECT_DDL),
        ("tasks", TASK_DDL),
    ] {
        let ddl: String = db
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name=?",
                [name],
                |r| r.get(0),
            )
            .ok()?;
        if ddl != expected {
            return None;
        }
    }
    let mut total = 0;
    let stored = table(
        db,
        "SELECT id,json FROM projects LIMIT 10001",
        deadline,
        &mut total,
    )?;
    let mut stored_projects = BTreeMap::new();
    for (id, value) in stored {
        stored_projects.insert(id, project(&value)?);
    }
    let mut stmt = db.prepare("SELECT json FROM app WHERE id=1").ok()?;
    let mut cursor = stmt.query([]).ok()?;
    let mut projects = BTreeMap::new();
    {
        let row = cursor.next().ok()??;
        let ValueRef::Text(bytes) = row.get_ref(0).ok()? else {
            return None;
        };
        let app = row_json(bytes, &mut total)?;
        let list = app.get("projects")?.as_array()?;
        if list.len() > MAX_ROWS {
            return None;
        }
        for value in list {
            let id = text(value.get("id")?, 512)?;
            let record = project(value)?;
            if stored_projects.get(&id) != Some(&record) || projects.insert(id, record).is_some() {
                return None;
            }
        }
    }
    let unlisted_project_rows = stored_projects.len().checked_sub(projects.len())?;
    let values = table(
        db,
        "SELECT id,json FROM tasks LIMIT 10001",
        deadline,
        &mut total,
    )?;
    let mut tasks = BTreeMap::new();
    for (id, value) in values {
        tasks.insert(id, task(&value)?);
    }
    (Instant::now() < deadline).then_some(Rows {
        projects,
        tasks,
        unlisted_project_rows,
    })
}
pub(super) const UNAVAILABLE:&str="Saved project/task membership comparison unavailable: all three bounded authoritative app/project/task images must agree with their stored identities and supported membership fields. Missing, malformed, oversized or unsupported rows are unknown; equal table totals do not establish equal membership.";
pub(super) fn changes<K: Ord, T: PartialEq>(
    label: &str,
    base: &BTreeMap<K, T>,
    left: &BTreeMap<K, T>,
    right: &BTreeMap<K, T>,
) -> String {
    let keys: BTreeSet<_> = base.keys().chain(left.keys()).chain(right.keys()).collect();
    let (mut unchanged, mut l, mut r, mut same, mut different, mut added, mut absent) =
        (0, 0, 0, 0, 0, 0, 0);
    for key in &keys {
        let (b, a, c) = (base.get(*key), left.get(*key), right.get(*key));
        match (a == b, c == b) {
            (true, true) => unchanged += 1,
            (false, true) => l += 1,
            (true, false) => r += 1,
            (false, false) if a == c => same += 1,
            _ => different += 1,
        };
        if b.is_none() {
            added += 1;
        } else if a.is_none() || c.is_none() {
            absent += 1;
        }
    }
    format!("{label}: {} identities; {unchanged} unchanged, {l} original-only changes, {r} candidate-only changes, {same} identical changes, {different} different changes on both sides. {added} identities added since sealed; {absent} sealed identities absent on at least one side.",keys.len())
}
fn transition(base: &Rows, side: &Rows) -> (usize, usize, usize) {
    let (mut moved, mut archived, mut restored) = (0, 0, 0);
    for (id, b) in &base.tasks {
        if let Some(s) = side.tasks.get(id) {
            moved += usize::from(s.project != b.project);
            archived += usize::from(!b.archived && s.archived);
            restored += usize::from(b.archived && !s.archived);
        }
    }
    (moved, archived, restored)
}
pub(super) fn compare(
    base: Option<&Rows>,
    original: Option<&Rows>,
    candidate: Option<&Rows>,
) -> String {
    let (Some(b), Some(l), Some(r)) = (base, original, candidate) else {
        return UNAVAILABLE.into();
    };
    let lm = transition(b, l);
    let rm = transition(b, r);
    let archived = |v: &Rows| v.tasks.values().filter(|t| t.archived).count();
    let unresolved = |v: &Rows| {
        v.tasks
            .values()
            .filter(|t| !v.projects.contains_key(&t.project))
            .count()
    };
    format!("Saved controller project/task membership (stored fields only):\n{}\n{}\nTask project associations changed: original {}, candidate {} (existing tasks only; saved IDs, not workspace moves). Archived tasks: sealed {}, original {}, candidate {}. Archive transitions: original {} archived / {} restored, candidate {} archived / {} restored (existing tasks only). Unresolved stored task-to-project associations: sealed {}, original {}, candidate {}. Project-table rows not in the authoritative app list: sealed {}, original {}, candidate {}.\nCompared app project membership/name/root spelling and task project association/title/pin/archive/stored archive timestamp. Task archive is the original supported state; project archive is not inferred. Other opaque fields, filesystem identity, history, archive expiry and active selection are not validated. No names, roots, task text or identifiers are displayed. Absence is not deletion advice; different changes do not authorize a merge. Original stores and pointers were not changed.",changes("Projects",&b.projects,&l.projects,&r.projects),changes("Tasks",&b.tasks,&l.tasks,&r.tasks),lm.0,rm.0,archived(b),archived(l),archived(r),lm.1,lm.2,rm.1,rm.2,unresolved(b),unresolved(l),unresolved(r),b.unlisted_project_rows,l.unlisted_project_rows,r.unlisted_project_rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;
    fn image(project: &str, archived: bool) -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL);CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL);CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL);").unwrap();
        let projects = json!([{"id":"PRIVATE-P1","name":"PRIVATE-NAME","root":"PRIVATE-PATH","opaque":{"future":1}},{"id":"PRIVATE-P2","name":"Other","root":"Other path"}]);
        db.execute(
            "INSERT INTO app VALUES(1,?)",
            [json!({"projects":projects,"opaque":["preserve"]}).to_string()],
        )
        .unwrap();
        for p in projects.as_array().unwrap() {
            db.execute(
                "INSERT INTO projects VALUES(?,?)",
                [p["id"].as_str().unwrap(), &p.to_string()],
            )
            .unwrap();
        }
        db.execute("INSERT INTO tasks VALUES('PRIVATE-TASK',?)",[json!({"id":"PRIVATE-TASK","projectId":project,"title":"PRIVATE-TITLE","archived":archived,"archivedAt":if archived{json!("2026-11-23T00:00:00.000Z")}else{Value::Null},"opaque":{"history":"PRIVATE-CONTENT"}}).to_string()]).unwrap();
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        db
    }
    #[test]
    fn equal_counts_expose_moves_archive_changes_and_missing_associations_read_only() {
        let mut b = image("PRIVATE-P1", false);
        let l = image("PRIVATE-P2", false);
        let r = image("PRIVATE-P1", true);
        let deadline = Instant::now() + Duration::from_secs(2);
        let base = read(&b, deadline).unwrap();
        let left = read(&l, deadline).unwrap();
        let right = read(&r, deadline).unwrap();
        let before = b.serialize("main").unwrap().to_vec();
        let changes = b.total_changes();
        let text = compare(Some(&base), Some(&left), Some(&right));
        assert!(text.contains("Tasks: 1 identities; 0 unchanged, 0 original-only changes, 0 candidate-only changes, 0 identical changes, 1 different changes"));
        assert!(text.contains("Task project associations changed: original 1, candidate 0"));
        assert!(text.contains("Archived tasks: sealed 0, original 0, candidate 1"));
        assert!(text.contains("Archive transitions: original 0 archived / 0 restored, candidate 1 archived / 0 restored"));
        assert!(!text.contains("PRIVATE"));
        assert_eq!(b.total_changes(), changes);
        assert_eq!(b.serialize("main").unwrap().to_vec(), before);
        let orphan = image("MISSING", false);
        let orphan = read(&orphan, deadline).unwrap();
        assert!(compare(Some(&base), Some(&orphan), Some(&right)).contains(
            "Unresolved stored task-to-project associations: sealed 0, original 1, candidate 0"
        ));
        assert_eq!(compare(None, Some(&left), Some(&right)), UNAVAILABLE);
        assert!(read(&b, Instant::now()).is_none());
        let bad = image("PRIVATE-P1", false);
        bad.execute_batch("PRAGMA query_only=OFF;UPDATE projects SET json='{}' WHERE id='PRIVATE-P1';PRAGMA query_only=ON").unwrap();
        assert!(read(&bad, deadline).is_none());
        let mismatch = image("PRIVATE-P1", false);
        mismatch.execute_batch("PRAGMA query_only=OFF").unwrap();
        mismatch
            .execute(
                "UPDATE tasks SET json=?",
                [json!({"id":"WRONG","projectId":"PRIVATE-P1","title":"x"}).to_string()],
            )
            .unwrap();
        assert!(read(&mismatch, deadline).is_none());
        let missing_app = image("PRIVATE-P1", false);
        missing_app.execute_batch("PRAGMA query_only=OFF;DELETE FROM app;PRAGMA query_only=ON").unwrap();
        assert!(read(&missing_app, deadline).is_none());
        let unlisted = image("PRIVATE-P1", false);
        unlisted.execute_batch("PRAGMA query_only=OFF;UPDATE app SET json=json_remove(json,'$.projects[1]');PRAGMA query_only=ON").unwrap();
        let unlisted = read(&unlisted, deadline).unwrap();
        let membership = compare(Some(&base), Some(&unlisted), Some(&right));
        assert!(membership.contains("Project-table rows not in the authoritative app list: sealed 0, original 1, candidate 0"));
        assert!(membership.contains("1 sealed identities absent on at least one side"));
        assert!(!membership.contains("PRIVATE"));
    }
}
