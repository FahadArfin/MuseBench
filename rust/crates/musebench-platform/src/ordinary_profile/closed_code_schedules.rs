use super::*;
mod history { include!("closed_schedule_history.rs"); }
mod history_recovery { include!("closed_schedule_history_recovery.rs"); }
mod edit { include!("closed_schedule_edit.rs"); }
mod occurrence { include!("closed_schedule_occurrence.rs"); }
pub use occurrence::SavedScheduleOccurrence;
mod runtime { include!("closed_schedule_runtime.rs"); }
pub use runtime::{SavedScheduleRuntime, SavedScheduleStatus};
pub use history::SavedScheduleHistory;
use musebench_core::schedules_protocol::{ScheduleSpec, valid_schedule_spec};

pub struct SavedScheduleRow {
    id: String,
    digest: [u8; 32],
    spec: ScheduleSpec,
    pub title: String,
    pub enabled: bool,
    pub reason: Option<String>,
    pub template: bool,
    pub interrupted: bool,
    pub attempts: u64,
    pub max_runs: u32,
    pub interval_minutes: u32,
    pub next_at: Option<String>,
    next_millis: Option<i64>,
    pub recent: Vec<(String, Option<String>)>,
    pub more_history: bool,
    pub uncertain_runs: usize,
}

impl SavedScheduleRow {
    pub fn id(&self) -> &str {
        &self.id
    }
}

pub struct OrdinarySavedSchedules {
    pub timezone: Option<String>,
    roots: OrdinarySourceRoots,
    workspace: OrdinaryModelWorkspace,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    project: String,
    task: Option<String>,
    root: String,
    app_digest: [u8; 32],
    rows: Vec<SavedScheduleRow>,
    pub withheld: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SavedScheduleChange {
    Pause,
    Remove,
    ReviewInterruption,
}

fn selection(db: &Connection, project: &str, task: Option<&str>) -> Result<(String, [u8; 32])> {
    current_schema(db)?;
    let (root, app, derived): (String, String, Option<String>) = db.query_row(
        "SELECT json_extract(p.json,'$.root'),a.json,CASE WHEN json_extract(a.json,'$.activeProject')<>json(p.json) THEN p.json END FROM app a JOIN projects p ON p.id=?1
         WHERE a.id=1 AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(p.json AS BLOB))<=524288
           AND p.id=json_extract(p.json,'$.id') AND json_extract(a.json,'$.activeProject.id')=p.id
           AND json_extract(a.json,'$.task.id') IS ?2 AND (?2 IS NULL OR EXISTS
              (SELECT 1 FROM tasks t WHERE t.id=?2 AND json_extract(t.json,'$.projectId')=p.id
               AND json_extract(a.json,'$.task')=json(t.json)))
           AND 1=(SELECT count(*) FROM json_each(a.json,'$.projects') s WHERE json_extract(s.value,'$.id')=p.id
                   AND json(s.value)=json(p.json))",
        params![project, task, MEMBERS_LIMIT], |r| Ok((r.get(0)?, r.get(1)?,r.get(2)?)),
    ).optional()?.ok_or(Stale)?;
    if let Some(project_raw)=derived {if !OrdinarySourceRoots::selected_project_matches(&serde_json::from_str::<Value>(&app).map_err(|_|Unsupported)?["activeProject"],&serde_json::from_str::<Value>(&project_raw).map_err(|_|Unsupported)?){return Err(Stale);}}
    Ok((root, Sha256::digest(app.as_bytes()).into()))
}

struct FolderIdentity {
    original_desktop: String,
    original_node: Option<String>,
}
impl FolderIdentity {
    fn matches(&self, stored: &Value) -> bool {
        stored.as_str().is_some_and(|hash| {
            hash == self.original_desktop || self.original_node.as_deref() == Some(hash)
        })
    }
}

// Node 22.14's libuv 1.49.2 reads the last 8 bytes of
// FILE_STAT_BASIC_INFORMATION for st_dev. The Windows SDK puts the high
// half of FileId128 there. Retrieve the same path record, checking its
// identity and birth time against the directory we already hold.
fn pinned_node_device(path: &Path, inode: u64, birth: u64) -> Option<u64> {
    use std::ffi::{c_char, c_void};
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    type ByName = unsafe extern "system" fn(*const u16, i32, *mut c_void, u32) -> i32;
    let module = unsafe { GetModuleHandleW(windows::core::w!("kernelbase.dll").as_ptr()) };
    if module.is_null() {
        return None;
    }
    let f = unsafe { GetProcAddress(module, c"GetFileInformationByName".as_ptr()) };
    if f.is_null() {
        return None;
    } // On older Windows both engines use the held-volume serial.
    // SAFETY: f was resolved from the process-loaded kernelbase module.
    // The synchronous call stays on this thread. name and the aligned
    // 104-byte record remain live through the call and are never retained.
    // The returned identity is checked against the held directory below.
    let by_name: ByName = unsafe { std::mem::transmute(f) };
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // WinSDK minwinbase.h FileStatBasicByNameInfo = 3; winnt.h layout is 104 bytes.
    let mut record = [0u64; 13];
    if unsafe {
        by_name(
            name.as_ptr(),
            3,
            record.as_mut_ptr().cast(),
            std::mem::size_of_val(&record) as u32,
        )
    } == 0
        || record[0] != inode
        || record[1] != birth
        || record[7] as u32 & 0x400 != 0
    {
        return None;
    }
    Some(record[12])
}

fn folder_identity(
    roots: &OrdinarySourceRoots,
    workspace: &OrdinaryModelWorkspace,
    root: &str,
) -> Result<FolderIdentity> {
    roots.check_project_workspace(workspace)?;
    let display = workspace.cwd.to_str().ok_or(Unsupported)?;
    let directory = if let Some(leaf) = workspace.held.last() {
        leaf
    } else {
        roots.handles.directories[1..=2]
            .iter()
            .find(|d| normalized_path(&d.file, 0).ok().as_deref() == Some(display))
            .ok_or(Stale)?
    };
    // The original requires the exact canonical name as well as libuv's device,
    // inode and birthtimeNs, all read from the same retained directory handle.
    if root != display.strip_prefix(r"\\?\").ok_or(Unsupported)? {
        return Err(Stale);
    }
    let id = file_identity(&directory.file)?;
    if id.file == 0 {
        return Err(Unsupported);
    }
    let ticks = directory
        .file
        .metadata()
        .map_err(|_| Stale)?
        .creation_time();
    let ns = (i128::from(ticks) - 116_444_736_000_000_000i128) * 100;
    let digest = |device: u64| {
        let input = json!([device.to_string(), id.file.to_string(), ns.to_string()]);
        format!("{:x}", Sha256::digest(input.to_string().as_bytes()))
    };
    Ok(FolderIdentity {
        original_desktop: digest(id.volume),
        original_node: pinned_node_device(&workspace.cwd, id.file, ticks).map(digest),
    })
}

fn instant(db: &Connection, value: &Value) -> Result<Option<String>> {
    if value.is_null() {
        return Ok(None);
    }
    let text = value
        .as_str()
        .filter(|s| s.len() == 24 && s.ends_with('Z'))
        .ok_or(Unsupported)?;
    let valid: bool = db.query_row(
        "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1) IS ?1",
        [text],
        |r| r.get(0),
    )?;
    if !valid {
        return Err(Unsupported);
    }
    Ok(Some(text.into()))
}

// An unbound row is never a runtime grant. The sole exception for display,
// removal and an explicit first save is an inert template from the mapped
// project. A renamed or replaced ordinary schedule still fails closed.
fn imported_template(
    db: &Connection,
    id: &str,
    project: &str,
    root: &str,
    value: &Value,
) -> Result<bool> {
    if !id.strip_prefix("template-").is_some_and(|s| s.len() == 64
        && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
        || value["id"] != id || value["root"] != root || value["spec"]["projectId"] != project
        || value.get("rootIdentity") != Some(&Value::Null)
        || value.get("nextAt") != Some(&Value::Null)
        || value.get("active") != Some(&Value::Null)
        || value["enabled"] != false || value["attempts"] != 0
        || value["outcomes"] != 0 || value["historyTruncated"] != false
        || !value["history"].as_array().is_some_and(Vec::is_empty)
        || value["spec"]["fullAccess"] != false
        || value["spec"]["runOptions"]["approval"] != "ask"
        || value["spec"]["runOptions"].get("model").is_some()
    {
        return Ok(false);
    }
    let suffix = format!(r"\projects\musebench-native-workspaces\recovered-{:x}", Sha256::digest(project.as_bytes()));
    if !root.ends_with(&suffix) {
        return Ok(false);
    }
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM projects p WHERE p.id=?1
         AND json_extract(p.json,'$.root')=?2
         AND json_extract(p.json,'$.localMigration.mode')='detached-code-conversations-and-drafts-v1'
         AND json_type(p.json,'$.localMigration.pausedScheduleTemplateIds')='array'
         AND 1=(SELECT count(*) FROM json_each(p.json,'$.localMigration.pausedScheduleTemplateIds') WHERE value=?3))",
        params![project, root, id], |r| r.get(0),
    )?)
}

fn parse_row(db: &Connection, id: &str, raw: &str, value: &Value) -> Result<SavedScheduleRow> {
    let spec: ScheduleSpec =
        serde_json::from_value(value["spec"].clone()).map_err(|_| Unsupported)?;
    if !valid_schedule_spec(&spec)
        || instant(db, &value["spec"]["startAt"])?.is_none()
        || spec.start_at.as_str() < "1970"
        || !valid_id(id)
        || value["id"] != id
        || !value["revision"]
            .as_u64()
            .is_some_and(|r| (1..9_007_199_254_740_991).contains(&r))
    {
        return Err(Unsupported);
    }
    let attempts = value["attempts"]
        .as_u64()
        .filter(|n| *n <= 100)
        .ok_or(Unsupported)?;
    let history = value["history"]
        .as_array()
        .filter(|a| a.len() <= 30)
        .ok_or(Unsupported)?;
    let active = &value["active"];
    let interrupted = !active.is_null();
    if interrupted
        && (!matches!(
            active["status"].as_str(),
            Some("starting" | "running" | "waiting")
        ) || !active["id"].as_str().is_some_and(valid_id)
            || instant(db, &active["dueAt"])?.is_none()
            || !value["outcomes"]
                .as_u64()
                .is_some_and(|n| n >= history.len() as u64 && n < 9_007_199_254_740_991))
    {
        return Err(Unsupported);
    }
    let mut recent = Vec::new();
    for run in history.iter().take(3) {
        let status = run["status"]
            .as_str()
            .filter(|s| {
                matches!(
                    *s,
                    "completed" | "failed" | "stopped" | "uncertain" | "timed-out" | "skipped"
                )
            })
            .ok_or(Unsupported)?;
        recent.push((status.into(), instant(db, &run["dueAt"])?));
    }
    let next_at = instant(db, &value["nextAt"])?;
    let next_millis = next_at.as_deref().map(|date| occurrence::millis(db,date)).transpose()?;
    Ok(SavedScheduleRow {
        id: id.into(),
        digest: Sha256::digest(raw.as_bytes()).into(),
        title: spec
            .title
            .trim()
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect(),
        attempts,
        max_runs: spec.max_runs,
        interval_minutes: spec.interval_minutes,
        enabled: value["enabled"].as_bool().ok_or(Unsupported)?,
        template: value["rootIdentity"].is_null(),
        reason: value["reason"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 500)
            .map(|s| {
                s.chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect()
            }),
        interrupted,
        next_at,
        next_millis,
        recent,
        uncertain_runs: history.iter().filter(|run| run["status"] == "uncertain").count(),
        more_history: history.len() > 3 || value["historyTruncated"] == true,
        spec,
    })
}

impl OrdinarySavedSchedules {
    pub fn rows(&self) -> &[SavedScheduleRow] {
        &self.rows
    }
    pub fn open(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project) || task.is_some_and(|t| !valid_id(t)) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, (root, app_digest, workspace, mut rows, withheld)) =
            read_closed_db(&roots, deadline, |db| {
                let (root, app_digest) = selection(db, project, task)?;
                let workspace = roots.hold_project_workspace(&root)?;
                let folder = folder_identity(&roots, &workspace, &root)?;
                let mut stmt=db.prepare("WITH source AS MATERIALIZED (SELECT id,json FROM code_schedules ORDER BY rowid LIMIT 50)
                SELECT id,json FROM source WHERE CASE WHEN length(CAST(json AS BLOB))<=262144 AND json_valid(json)
                    THEN json_extract(json,'$.spec.projectId')=?1 ELSE 0 END")?;
                let mut records = stmt.query([project])?;
                let mut rows = Vec::new();
                let mut withheld = 0;
                while let Some(record) = records.next()? {
                    let id: String = record.get(0)?;
                    let raw: String = record.get(1)?;
                    let value: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
                    if value["root"] == root && (folder.matches(&value["rootIdentity"])
                        || imported_template(db, &id, project, &root, &value)?)
                    {
                        if let Ok(row) = parse_row(db, &id, &raw, &value) {
                            rows.push(row);
                            continue;
                        }
                    }
                    withheld += 1;
                }
                roots.check_project_workspace(&workspace)?;
                Ok((root, app_digest, workspace, rows, withheld))
            })?;
        rows.sort_by_key(|r| r.title.to_lowercase());
        Ok(Self {
            timezone: crate::windows_icu::local_timezone(),
            roots,
            workspace,
            file,
            stamp,
            epoch,
            project: project.into(),
            task: task.map(str::to_owned),
            root,
            app_digest,
            rows,
            withheld,
        })
    }
    pub fn change(
        &self,
        index: usize,
        action: SavedScheduleChange,
        deadline: Instant,
    ) -> Result<()> {
        let row = self.rows.get(index).ok_or(Stale)?;
        if row.interrupted != (action == SavedScheduleChange::ReviewInterruption)
            || action == SavedScheduleChange::Pause && !row.enabled
        {
            return Err(Unsupported);
        }
        let _recovery_slot = if action == SavedScheduleChange::ReviewInterruption {
            Some(super::exec_turn::scheduled_recovery_slot(&self.roots)?)
        } else { None };
        let folder = folder_identity(&self.roots, &self.workspace, &self.root)?;
        let load = |db: &Connection| -> Result<Option<String>> {
            db.query_row(
                "SELECT json FROM code_schedules WHERE id=? AND length(CAST(json AS BLOB))<=262144",
                [&row.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
        };
        let (expected, next_epoch) = commit_closed(
            &self.roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                if selection(db, &self.project, self.task.as_deref())?
                    != (self.root.clone(), self.app_digest)
                {
                    return Err(Stale);
                }
                let raw = load(db)?.ok_or(Stale)?;
                let value: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
                if row.digest != <[u8; 32]>::from(Sha256::digest(raw.as_bytes()))
                    || !(folder.matches(&value["rootIdentity"])
                        || (row.template && action == SavedScheduleChange::Remove
                            && imported_template(db, &row.id, &self.project, &self.root, &value)?))
                {
                    return Err(Stale);
                }
                if action == SavedScheduleChange::Remove {
                    if db.execute(
                        "DELETE FROM code_schedules WHERE id=? AND json=?",
                        params![row.id, raw],
                    )? != 1
                    {
                        return Err(Stale);
                    }
                    return Ok(None);
                }
                let next: String = if action == SavedScheduleChange::Pause {
                    db.query_row("SELECT json_set(?1,'$.enabled',json('false'),'$.reason','Paused. A current run continues until stopped.',
                    '$.revision',json_extract(?1,'$.revision')+1)",[&raw],|r|r.get(0))?
                } else {
                    // Original interrupted-run recovery preserves the run identifier and history,
                    // drops the saved execution spec and records that this request cannot be replayed.
                    super::exec_turn::recover_schedule_in_transaction(db, &self.project, &row.id, &value["active"])?;
                    let mut active = value["active"].clone();
                    let run = active.as_object_mut().ok_or(Unsupported)?;
                    run.remove("spec");
                    let stamp: String =
                        db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
                            r.get(0)
                        })?;
                    run.insert("status".into(), json!("uncertain"));
                    run.insert("endedAt".into(), json!(stamp));
                    run.insert("reason".into(),json!("MuseBench restarted before the outcome was confirmed. This request will not be replayed."));
                    let mut history = vec![active];
                    history.extend(
                        value["history"]
                            .as_array()
                            .ok_or(Unsupported)?
                            .iter()
                            .take(29)
                            .cloned(),
                    );
                    let outcomes = value["outcomes"].as_u64().ok_or(Unsupported)? + 1;
                    db.query_row("SELECT json_set(?1,'$.enabled',json('false'),'$.active',NULL,'$.history',json(?2),
                    '$.outcomes',?3,'$.historyTruncated',json(?4),'$.reason','Review the interrupted run before enabling future work.',
                    '$.revision',json_extract(?1,'$.revision')+1)",
                    params![raw,json!(history).to_string(),i64::try_from(outcomes).map_err(|_| Unsupported)?,if outcomes>30{"true"}else{"false"}],|r|r.get(0))?
                };
                if next.len() > 262144
                    || db.execute(
                        "UPDATE code_schedules SET json=? WHERE id=? AND json=?",
                        params![next, row.id, raw],
                    )? != 1
                {
                    return Err(Stale);
                }
                Ok(Some(next))
            },
            || Ok(self.roots.check_project_workspace(&self.workspace)?),
        )?;
        let (file, _, epoch, actual) =
            read_closed_db(&self.roots, deadline, load).map_err(|_| Unknown)?;
        if file != self.file
            || epoch != next_epoch
            || actual != expected
            || self.roots.check_project_workspace(&self.workspace).is_err()
        {
            return Err(Unknown);
        }
        Ok(())
    }
}
