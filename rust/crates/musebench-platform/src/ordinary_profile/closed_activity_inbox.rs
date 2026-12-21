use super::*;
use crate::process::{PendingRequestBody, ReviewedInteractiveRequest};
include!("closed_activity_requests.rs");
use std::collections::BTreeMap;

// Recent activity is a controller view. No questions, approvals, run payloads,
// command strings or other task content are exposed by this snapshot.
pub struct SavedActivityInbox {
    roots: OrdinarySourceRoots,
    file: Identity,
    folders: BTreeMap<String, (String, Identity)>,
    rows: Vec<Activity>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Activity {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub title: String,
    pub project_name: String,
    pub updated_at: String,
    pub archived: bool,
    pub at: String,
    pub read_at: Option<String>,
    pub label: &'static str,
    source_id: String,
    kind: String,
    root: String,
}

fn label(source: &str, kind: &str) -> Result<&'static str> {
    Ok(match (source, kind) {
        ("run", "run_completed") => "Run completed",
        ("run", "run_attention") => "Run needs attention",
        ("run", "run_stopped") => "Run stopped",
        ("run", "response_requested") => "Response requested",
        ("run", "approval_requested") => "Approval requested",
        ("check", "check_passed") => "Check passed",
        ("check", "check_failed") => "Check did not pass",
        ("check", "check_stopped") => "Check stopped",
        ("check", "check_stale") => "Check result became stale",
        _ => return Err(Unsupported),
    })
}

fn recent(db: &Connection) -> Result<Vec<Activity>> {
    current_schema(db)?;
    let valid: bool = db.query_row(
        "SELECT octet_length(json)<=?1 AND json_array_length(json,'$.tasks')<=25000
             AND json_array_length(json,'$.projects')<=25000 FROM app WHERE id=1",
        [MEMBERS_LIMIT], |r| r.get(0),
    )?;
    if !valid { return Err(Unsupported); }
    // Apply the controller's event limit before joining the saved inventory.
    // Orphan events have no chat to open and are not eligible for a bulk edit.
    let mut query = db.prepare(
        "WITH recent AS MATERIALIZED (
            SELECT rowid AS seq,* FROM activity_inbox
            WHERE at>=strftime('%Y-%m-%dT%H:%M:%fZ','now','-30 days')
            ORDER BY at DESC,rowid DESC LIMIT 200
        ), saved AS MATERIALIZED (
            SELECT json FROM app WHERE id=1 AND octet_length(json)<=?1
        ), members AS MATERIALIZED (
            SELECT t.value->>'$.id' AS id,t.value->>'$.projectId' AS project,
                   t.value->>'$.title' AS title,coalesce(t.value->>'$.archived',0) AS archived
            FROM saved a,json_each(a.json,'$.tasks') t
        ), registered AS MATERIALIZED (
            SELECT p.value->>'$.id' AS id,p.value->>'$.root' AS root,count(*) AS copies
            FROM saved a,json_each(a.json,'$.projects') p GROUP BY p.value->>'$.id'
        )
        SELECT e.id,e.task_id,e.source,e.source_id,e.kind,e.at,e.read_at,m.project,
               m.title,p.json->>'$.name',t.json->>'$.updatedAt',m.archived,r.root,
               t.json->>'$.id'=e.task_id AND t.json->>'$.projectId'=m.project
               AND t.json->>'$.title'=m.title AND coalesce(t.json->>'$.archived',0)=m.archived
               AND p.json->>'$.id'=m.project AND p.json->>'$.root'=r.root AND r.copies=1
               AND julianday(e.at) IS NOT NULL AND (e.read_at IS NULL OR julianday(e.read_at) IS NOT NULL)
        FROM recent e JOIN members m ON m.id=e.task_id
        LEFT JOIN tasks t ON t.id=m.id AND octet_length(t.json)<=?1
        LEFT JOIN projects p ON p.id=m.project AND octet_length(p.json)<=524288
        LEFT JOIN registered r ON r.id=m.project
        ORDER BY e.at DESC,e.seq DESC LIMIT 201",
    )?;
    let mut rows = query.query([MEMBERS_LIMIT])?;
    let mut output = Vec::new();
    let mut seen = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let field = |i: usize, max: usize| -> Result<String> {
            let value = row.get_ref(i)?.as_str().map_err(|_| Unsupported)?;
            if value.len() > max || value.contains('\0') { return Err(Unsupported); }
            Ok(value.to_owned())
        };
        let id = field(0, 64)?;
        let task_id = field(1, 800)?;
        let project_id = field(7, 800)?;
        let source_id = field(3, 800)?;
        let kind = field(4, 64)?;
        let read_at = match row.get_ref(6)? {
            rusqlite::types::ValueRef::Null => None,
            _ => Some(field(6, 128)?),
        };
        if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_digit() || matches!(b,b'a'..=b'f'))
            || !valid_id(&task_id) || !valid_id(&project_id)
            || source_id.is_empty() || source_id.encode_utf16().count() > 200
            || output.len() >= 200 || !seen.insert(id.clone()) || !row.get::<_, bool>(13)?
        {
            return Err(Stale);
        }
        output.push(Activity {
            id, project_id, task_id, source_id, read_at,
            label: label(&field(2, 8)?, &kind)?,
            kind, at: field(5, 128)?, title: field(8, 4096)?, project_name: field(9, 4096)?,
            updated_at: field(10, 128)?, archived: row.get(11)?, root: field(12, 32768)?,
        });
    }
    Ok(output)
}

fn valid_activity_ids(ids:&[String])->bool {
    (1..=200).contains(&ids.len()) && ids.iter().collect::<BTreeSet<_>>().len()==ids.len()
}

#[cfg(test)]
#[test]
fn activity_update_rejects_empty_duplicate_and_oversized_selection() {
    assert!(!valid_activity_ids(&[]));
    assert!(!valid_activity_ids(&["same".into(),"same".into()]));
    assert!(valid_activity_ids(&["a".into(),"b".into()]));
    assert!(!valid_activity_ids(&(0..201).map(|n|n.to_string()).collect::<Vec<_>>()));
}

impl SavedActivityInbox {
    pub fn read(profile: Arc<OrdinaryProfile>, deadline: Instant) -> Result<Self> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let mut folders = BTreeMap::new();
        let mut held = Vec::new();
        let (file, _, _, rows) = read_closed_db(&roots, deadline, |db| {
            let rows = recent(db)?;
            for row in &rows {
                if folders.contains_key(&row.project_id) { continue; }
                if Instant::now() >= deadline { return Err(Unsupported); }
                let folder = roots.open_checked_project_child(&row.root)?;
                let identity = file_identity(&folder.held.last().ok_or(Stale)?.file)?;
                folders.insert(row.project_id.clone(), (row.root.clone(), identity));
                held.push(folder);
            }
            Ok(rows)
        })?;
        for folder in held {
            if Instant::now() >= deadline { return Err(Unsupported); }
            OrdinarySourceRoots::revalidate_project_child(&folder)?;
        }
        roots.revalidate()?;
        Ok(Self { roots, file, folders, rows })
    }

    pub fn rows(&self) -> &[Activity] { &self.rows }

    pub fn set_read(
        &self, ids: &[String], read: bool, owners: &[SavedChatNavigation], deadline: Instant,
    ) -> Result<()> {
        self.update(ids, read, false, owners, deadline)
    }

    /// The active chat must also match on disk. Archived chats are opened in
    /// the read-only history viewer and never change the controller selection.
    pub fn mark_opened(
        &self, id: &str, owners: &[SavedChatNavigation], deadline: Instant,
    ) -> Result<()> {
        self.update(&[id.to_owned()], true, true, owners, deadline)
    }

    fn update(
        &self, ids: &[String], read: bool, opened: bool,
        owners: &[SavedChatNavigation], deadline: Instant,
    ) -> Result<()> {
        if !valid_activity_ids(ids) { return Err(Unsupported); }
        let mut expected = BTreeMap::new();
        for id in ids {
            let row = self.rows.iter().find(|row| &row.id == id).ok_or(Stale)?;
            if expected.insert(id.as_str(), row).is_some() { return Err(Unsupported); }
        }
        let roots = &self.roots;
        let write = || {
            let verify = |db: &Connection| -> Result<()> {
                let current = recent(db)?;
                for (&id, &before) in &expected {
                    let row = current.iter().find(|row| row.id == id).ok_or(Stale)?;
                    // A live run can update its task timestamp between review
                    // and click. Only the reviewed event and owner may be edited.
                    if row.task_id != before.task_id || row.project_id != before.project_id
                        || row.root != before.root || row.archived != before.archived
                        || row.at != before.at || row.read_at != before.read_at
                        || row.kind != before.kind || row.source_id != before.source_id
                    { return Err(Stale); }
                    if opened && !row.archived {
                        let active: bool = db.query_row(
                            "SELECT json->>'$.activeProject.id'=?1 AND json->>'$.task.id'=?2 FROM app WHERE id=1",
                            params![row.project_id, row.task_id], |r| r.get(0),
                        )?;
                        if !active { return Err(Stale); }
                    }
                }
                Ok(())
            };
            let (file, stamp, epoch, ()) = read_closed_db(roots, deadline, verify)?;
            if self.file != file { return Err(Stale); }
            let mut held = BTreeMap::new();
            for row in expected.values() {
                if held.contains_key(&row.project_id) { continue; }
                if Instant::now() >= deadline { return Err(Unsupported); }
                let (path, original) = self.folders.get(&row.project_id).ok_or(Stale)?;
                let folder = roots.open_checked_project_child(path)?;
                if file_identity(&folder.held.last().ok_or(Stale)?.file)? != *original {
                    return Err(Stale);
                }
                held.insert(row.project_id.clone(), folder);
            }
            commit_closed(roots, file, &stamp, epoch, deadline, |db| {
                verify(db)?;
                let at: Option<String> = db.query_row(
                    "SELECT CASE WHEN ?1 THEN strftime('%Y-%m-%dT%H:%M:%fZ','now') END",
                    [read], |r| r.get(0),
                )?;
                let mut change = db.prepare(
                    "UPDATE activity_inbox SET read_at=?1 WHERE id=?2 AND task_id=?3 AND read_at IS ?4",
                )?;
                for (&id, row) in &expected {
                    if change.execute(params![at,id,row.task_id,row.read_at])? != 1 {
                        return Err(Stale);
                    }
                }
                Ok(())
            }, || {
                roots.revalidate()?;
                for folder in held.values() { OrdinarySourceRoots::revalidate_project_child(folder)?; }
                Ok(())
            })?;
            Ok(())
        };
        if owners.is_empty() { write() } else {
            SavedChatNavigation::with_owners_write(owners, roots, deadline, |_| write())
        }
    }
}
