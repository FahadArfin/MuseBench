use super::*;
use crate::windows_services::{ProjectDirectory, checkpoint_file::CheckpointFileWrite};

#[derive(Clone)]
pub struct SavedCheckpointEntry {
    pub id: String,
    pub title: String,
    pub created: String,
}
#[derive(Clone)]
pub struct SavedCheckpointPath {
    pub path: String,
    pub change: String,
    pub restorable: bool,
}
pub struct SavedCheckpointList {
    pub checkpoints: Vec<SavedCheckpointEntry>,
    pub operations: Vec<String>,
    pub operation_details: Vec<SavedRestoreOperation>,
}
/// Read-only projection of the authoritative restore journal. A completed
/// path records completion reported by its original writer; it
/// makes no assertion about the bytes currently in the workspace.
pub struct SavedRestoreOperation {
    pub id: String,
    pub status: String,
    pub paths: Vec<SavedRestorePath>,
}
pub struct SavedRestorePath {
    pub path: String,
    pub state: &'static str,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreRecord {
    id: String,
    status: String,
    paths: Vec<String>,
    before: serde_json::Map<String, Value>,
    after: serde_json::Map<String, Value>,
    completed: Vec<String>,
    #[serde(default, deserialize_with = "pending_path")]
    pending: Option<String>,
}

fn pending_path<'de, D: serde::Deserializer<'de>>(decoder: D) -> std::result::Result<Option<String>, D::Error> {
    // The writers omit pending between transitions; explicit null is not a
    // valid pending marker and must not become an unattempted classification.
    <String as serde::Deserialize>::deserialize(decoder).map(Some)
}

fn restore_operation(id: &str, raw: &str) -> Result<SavedRestoreOperation> {
    let record: RestoreRecord = serde_json::from_str(raw).map_err(|_| Unsupported)?;
    if !valid_id(id) || id != record.id || !matches!(record.status.as_str(), "applying" | "completed")
        || !(1..=100).contains(&record.paths.len()) || record.completed.len() > record.paths.len()
        || !record.paths.iter().enumerate().all(|(index, path)| path_allowed(path)
            && !record.paths[..index].iter().any(|prior| same_path(prior, path)))
        || record.completed.as_slice() != &record.paths[..record.completed.len()]
        || record.pending.as_ref().is_some_and(|path| record.paths.get(record.completed.len()) != Some(path))
        || record.status == "completed" && (record.pending.is_some() || record.completed.len() != record.paths.len())
    {
        return Err(Unsupported);
    }
    // The maps describe only the selected paths. Every path has a recorded
    // pre-transition or target descriptor; no contents or hashes are exposed.
    for map in [&record.before, &record.after] {
        if map.len() > record.paths.len() || map.iter().any(|(path, descriptor)| {
            !record.paths.contains(path) || descriptor["binary"] != false || hex(&descriptor["hash"]).is_err()
        }) { return Err(Unsupported); }
    }
    if record.paths.iter().any(|path| !record.before.contains_key(path) && !record.after.contains_key(path)) {
        return Err(Unsupported);
    }
    // Both original and native writers commit an ordered prefix and persist
    // pending before publishing the next file. Anything after that marker
    // was never admitted by this journal.
    let paths = record.paths.into_iter().enumerate().map(|(index, path)| {
        let state = if index < record.completed.len() {
            "Recorded completed"
        } else if record.pending.as_ref() == Some(&path) {
            "Pending · outcome unknown"
        } else {
            "Unattempted"
        };
        SavedRestorePath { path, state }
    }).collect();
    Ok(SavedRestoreOperation { id: record.id, status: record.status, paths })
}
pub struct OrdinaryCheckpointReview {
    source: Source,
    id: String,
    saved: Value,
    folder: String,
    pub revision: String,
    pub paths: Vec<SavedCheckpointPath>,
}
pub struct CheckpointApplied {
    pub files: usize,
    pub backup_id: String,
}
fn map_files(files: &Value) -> Result<&serde_json::Map<String, Value>> {
    files
        .as_object()
        .filter(|m| m.len() <= 4096)
        .ok_or(Unsupported)
}
fn hex(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
        .ok_or(Unsupported)
}
fn hash(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
fn revision(files: &Value) -> Result<String> {
    let map = map_files(files)?;
    let mut names: Vec<_> = map.keys().collect();
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let mut digest = Sha256::new();
    for name in names {
        if !path_allowed(name) {
            return Err(Unsupported);
        }
        digest.update(name.as_bytes());
        digest.update([0]);
        digest.update(hex(&map[name]["hash"])?.as_bytes());
        digest.update([0]);
    }
    Ok(format!("{:x}", digest.finalize()))
}
fn path_allowed(path: &str) -> bool {
    path.len() <= 1024
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|s| !s.is_empty() && !matches!(s, "." | "..") && !s.eq_ignore_ascii_case(".git"))
}
fn metadata(db: &Connection, task: &str, id: &str) -> Result<Value> {
    let raw:String=db.query_row("SELECT json FROM checkpoints WHERE id=?1 AND task_id=?2 AND revision=json_extract(json,'$.revision') AND length(CAST(json AS BLOB))<=?3",params![id,task,MEMBERS_LIMIT],|r|r.get(0)).optional()?.ok_or(Stale)?;
    let row = parse(&raw)?;
    if row["id"] != id || row["taskId"] != task || row["revision"] != revision(&row["files"])? {
        return Err(Stale);
    }
    Ok(row)
}
fn idle(roots: &OrdinarySourceRoots, db: &Connection, raw: &Rows) -> Result<()> {
    let a = parse(&raw.app)?;
    let t = parse(&raw.task)?;
    if a["busy"] != false
        || a["preview"]["status"] != "stopped"
        || !a["runtime"]["pending"].is_null()
        || !a["runtime"]["sessionId"].is_null()
        || a["runtime"]["permissionVerified"] == true
        || t["archived"] == true
        || !t["reviewContract"].is_null()
        || !t["nativeSession"].is_null()
        || t["goal"]["driver"]["armed"] == true
        || t["check"]["status"] == "running"
        || t["validationRun"]["status"] == "running"
        || t["promptQueue"]
            .as_array()
            .is_some_and(|q| !q.is_empty() && t["queuePaused"] != true)
        || !a["tasks"]
            .as_array()
            .is_some_and(|items| items.iter().all(|v| v["runtimeBusy"] != true))
        || !navigation::ledger_idle(db)?
    {
        return Err(Unsupported);
    }
    navigation::no_pending_session_open(roots)?;
    Ok(())
}
fn change_paths(before: &Value, after: &Value) -> Result<Vec<SavedCheckpointPath>> {
    let current = map_files(before)?;
    let saved = map_files(after)?;
    let mut names = current.keys().chain(saved.keys()).collect::<Vec<_>>();
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    names.dedup();
    let mut paths = Vec::new();
    for name in names {
        let a = current.get(name);
        let b = saved.get(name);
        if a.map(|v| &v["hash"]) == b.map(|v| &v["hash"]) {
            continue;
        }
        if !path_allowed(name) {
            return Err(Unsupported);
        }
        let change = match (a, b) {
            (None, _) => "Create",
            (_, None) => "Delete",
            _ => "Replace",
        };
        let restorable = [a, b].into_iter().flatten().all(|f| f["binary"] == false);
        paths.push(SavedCheckpointPath {
            path: name.clone(),
            change: change.into(),
            restorable,
        });
    }
    Ok(paths)
}
fn bounded_text(
    roots: &OrdinarySourceRoots,
    v: Option<&Value>,
    deadline: Instant,
) -> Result<Option<Vec<u8>>> {
    let Some(v) = v else {
        return Ok(None);
    };
    if v["binary"] != false {
        return Err(Unsupported);
    }
    let hash = hex(&v["hash"])?;
    let content = if let Some(object) = v["object"].as_str() {
        if object != hash {
            return Err(Stale);
        }
        let size = v["size"]
            .as_u64()
            .filter(|n| *n <= 2 * 1024 * 1024)
            .ok_or(Unsupported)?;
        let dir = open_relative(
            &roots.handles.directories[0].file,
            "source-objects",
            false,
            false,
        )?;
        check_directory(&dir)?;
        let file = nt_open_shared(Some(&dir), hash, false, true, Some(1))?;
        check_regular(&file, file_identity(&file)?)?;
        if file.metadata().map_err(|_| Stale)?.len() != size {
            return Err(Stale);
        }
        use std::io::Read;
        let mut bytes = Vec::with_capacity(size as usize);
        file.take(size + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Stale)?;
        if bytes.len() != size as usize {
            return Err(Stale);
        }
        bytes
    } else {
        v["text"]
            .as_str()
            .filter(|s| s.len() <= 2 * 1024 * 1024)
            .ok_or(Unsupported)?
            .as_bytes()
            .to_vec()
    };
    if Instant::now() >= deadline
        || format!("{:x}", Sha256::digest(&content)) != hash
        || content.contains(&0)
        || std::str::from_utf8(&content).is_err()
    {
        return Err(Stale);
    }
    Ok(Some(content))
}
impl OrdinaryCheckpointReview {
    pub fn list(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<SavedCheckpointList> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (_, _, _, list) = read_closed_db(&roots, deadline, |db| {
            let (_, root) = history_tools::selected(db, project, task)?;
            let workspace = roots.hold_project_workspace(&root)?;
            let mut stmt=db.prepare("SELECT id,json_extract(json,'$.title'),json_extract(json,'$.createdAt') FROM checkpoints WHERE task_id=?1 AND json_extract(json,'$.id')=id AND json_extract(json,'$.taskId')=task_id ORDER BY rowid DESC LIMIT 101")?;
            let checkpoints = stmt
                .query_map([task], |r| {
                    Ok(SavedCheckpointEntry {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        created: r.get(2)?,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            if checkpoints
                .iter()
                .any(|e| !valid_id(&e.id) || e.title.len() > 4096 || e.created.len() > 64)
            {
                return Err(Unsupported);
            }
            let mut stmt=db.prepare("SELECT CASE WHEN length(CAST(id AS BLOB))<=512 THEN id END,CASE WHEN length(CAST(json AS BLOB))<=?2 THEN json END
                FROM restore_operations WHERE task_id=?1 ORDER BY rowid DESC LIMIT 5")?;
            let mut rows = stmt.query(params![task, MEMBERS_LIMIT])?;
            let mut operations = Vec::new();
            let mut operation_details = Vec::new();
            while let Some(row) = rows.next()? {
                if Instant::now() >= deadline { return Err(Unsupported); }
                let id: Option<String> = row.get(0)?;
                let raw: Option<String> = row.get(1)?;
                let Some(details) = id.as_deref().zip(raw.as_deref()).and_then(|(id, raw)| restore_operation(id, raw).ok()) else {
                    operations.push("Unverified restore operation · details unavailable".into());
                    continue;
                };
                let done = details.paths.iter().filter(|p| p.state == "Recorded completed").count();
                let pending = details.paths.iter().find(|p| p.state == "Pending · outcome unknown");
                operations.push(format!("{} · {done}/{} files{}", details.status, details.paths.len(),
                    pending.map(|path| format!(" · pending {}", path.path)).unwrap_or_default()));
                operation_details.push(details);
            }
            roots.check_project_workspace(&workspace)?;
            Ok(SavedCheckpointList {
                checkpoints,
                operations,
                operation_details,
            })
        })?;
        Ok(list)
    }
    pub fn load(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        id: &str,
        deadline: Instant,
    ) -> Result<Self> {
        if ![project, task, id].iter().all(|s| valid_id(s)) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, (raw, folder, saved)) = read_closed_db(&roots, deadline, |db| {
            let (_, folder) = history_tools::selected(db, project, task)?;
            let raw = rows(db, project, task)?;
            idle(&roots, db, &raw)?;
            if db.query_row("SELECT EXISTS(SELECT 1 FROM restore_operations WHERE task_id=? AND json_extract(json,'$.status') IS NOT 'completed')",[task],|r|r.get::<_,bool>(0))?{return Err(Unsupported);}
            Ok((raw, folder, metadata(db, task, id)?))
        })?;
        let workspace = Arc::new(roots.hold_project_workspace(&folder)?);
        let (revision, paths) =
            context::reviewer_snapshot(&roots, &folder, deadline, None, |live, rev, verify| {
                let paths = change_paths(live, &saved["files"])?;
                verify()?;
                Ok((rev.to_owned(), paths))
            })?;
        let source = Source {
            transaction:None,
            scheduled: None,
            roots,
            workspace,
            file,
            stamp,
            epoch,
            rows: raw,
            project: project.into(),
            task: task.into(),
        };
        source.current(deadline)?;
        Ok(Self {
            source,
            id: id.into(),
            folder,
            saved,
            revision,
            paths,
        })
    }
    pub fn folder(&self) -> &str {
        &self.folder
    }
}

mod accept {
    use super::*;
    include!("closed_checkpoint_accept.rs");
    include!("closed_preview_vite_source.rs");
}
pub use accept::SavedPreviewSnapshot;
include!("closed_checkpoint_text.rs");
mod apply {
    include!("closed_checkpoint_apply.rs");
}
