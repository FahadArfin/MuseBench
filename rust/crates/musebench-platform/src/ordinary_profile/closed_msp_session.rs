use super::*;
use crate::process::InteractiveMspOpened;
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    time::{SystemTime, UNIX_EPOCH},
};

include!("closed_msp_parallel.rs");

fn intent_lock_error<T>(error: std::sync::TryLockError<T>) -> ColdComposerError {
    match error {
        std::sync::TryLockError::WouldBlock => Stale,
        std::sync::TryLockError::Poisoned(_) => Unknown,
    }
}

// Preserve uncertain ownership while keeping ordinary admission refusal stale.
fn admission_error(error: ColdComposerError) -> ColdComposerError {
    if error == Unknown { Unknown } else { Stale }
}

#[cfg(test)]
mod admission_error_tests {
    use super::*;

    #[test]
    fn busy_intent_ownership_refuses_without_waiting() {
        let intent = std::sync::Mutex::new(());
        let _held = intent.lock().unwrap();
        assert_eq!(intent.try_lock().map(|_| ()).map_err(intent_lock_error), Err(Stale));
    }

    #[test]
    fn admission_preserves_unknown_ownership() {
        assert_eq!(admission_error(Unknown), Unknown);
        assert_eq!(admission_error(Stale), Stale);
        assert_eq!(admission_error(Unsupported), Stale);
    }
}

const PENDING: &str = "ordinary-msp-open-pending.json";
const RECEIPT_LIMIT: u64 = 16384;
fn digest(bytes: &str) -> String {
    format!("{:x}", Sha256::digest(bytes.as_bytes()))
}
fn command_uuid_v7() -> Result<String> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Unsupported)?
        .as_millis();
    if millis >= 1 << 48 {
        return Err(Unsupported);
    }
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| Unsupported)?;
    bytes[..6].copy_from_slice(&(millis as u64).to_be_bytes()[2..]);
    bytes[6] = bytes[6] & 0xf | 0x70;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex = hex(&bytes);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}
fn uuid_v7(value: &str) -> bool {
    value.len() == 36
        && value.as_bytes()[14] == b'7'
        && matches!(value.as_bytes()[19], b'8' | b'9' | b'a' | b'b')
        && value.bytes().enumerate().all(|(n, b)| {
            if matches!(n, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}
fn valid_session(id: &str) -> bool {
    !id.is_empty() && id.encode_utf16().count() <= 200 && !id.chars().any(char::is_control)
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Link {
    id: String,
    root: String,
    transport: String,
    seeded: bool,
    status: String,
    full_access: bool,
    workspace_tools: bool,
}
#[derive(Clone, PartialEq, Eq)]
struct Basis {
    projection: String,
    app: String,
    task: String,
    root: String,
    updated: String,
    prior: Option<Link>,
    retained: Vec<restoration::RetainedTurn>,
    unacknowledged: Option<String>,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Intent {
    version: u8,
    command: String,
    project: String,
    task: String,
    root: String,
    prior: Option<String>,
    database: [u64; 2],
    workspace: [u64; 2],
    app_sha: String,
    task_sha: String,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Proof {
    version: u8,
    command: String,
    session: String,
    app_sha: String,
    task_sha: String,
}
#[derive(Clone)]
pub(in crate::ordinary_profile::native) struct OwnedBytes {
    id: Identity,
    bytes: Vec<u8>,
}

fn marker(roots: &OrdinarySourceRoots, leaf: &str) -> Result<Option<OwnedBytes>> {
    roots.revalidate()?;
    let file = match open_relative(&roots.profile.chain.last().file, leaf, false, true) {
        Ok(file) => file,
        Err(ProfileError::MissingEntry) => return Ok(None),
        Err(_) => return Err(Unknown),
    };
    let id = file_identity(&file)?;
    check_regular(&file, id)?;
    let len = file.metadata().map_err(|_| Unknown)?.len();
    if len == 0 || len > RECEIPT_LIMIT {
        return Err(Unknown);
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(len + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Unknown)?;
    if bytes.len() as u64 != len {
        return Err(Unknown);
    }
    Ok(Some(OwnedBytes { id, bytes }))
}
fn publish(roots: &OrdinarySourceRoots, leaf: &str, record: &impl Serialize) -> Result<OwnedBytes> {
    roots.revalidate()?;
    let bytes = serde_json::to_vec(record).map_err(|_| Unsupported)?;
    if bytes.len() > RECEIPT_LIMIT as usize {
        return Err(Unsupported);
    }
    let temp = format!(".msp-{}.tmp", command_uuid_v7()?);
    let file = nt_open_shared_inner(
        Some(&roots.profile.chain.last().file),
        &temp,
        true,
        true,
        Some(1),
        true,
    )?;
    let mut publication_attempted = false;
    let result: Result<_> = (|| {
        // The new handle must also be cleaned up when identity checks fail.
        let id = file_identity(&file)?;
        check_regular(&file, id)?;
        let mut output = &file;
        output.write_all(&bytes).map_err(|_| Unknown)?;
        output.sync_all().map_err(|_| Unknown)?;
        roots.revalidate()?;
        publication_attempted = true;
        fresh_controller::rename_new(&file, leaf).map_err(|_| Unknown)?;
        Ok(id)
    })();
    // After a rename attempt, the handle may refer to the published marker.
    if result.is_err() && !publication_attempted && mark_delete_on_close(&file).is_err() {
        return Err(Unknown);
    }
    let id = result?;
    drop(file);
    let receipt = marker(roots, leaf)?.ok_or(Unknown)?;
    if receipt.id != id || receipt.bytes != bytes {
        return Err(Unknown);
    }
    Ok(receipt)
}
fn retire(roots: &OrdinarySourceRoots, leaf: &str, expected: &OwnedBytes) -> Result<()> {
    roots.revalidate()?;
    let file = open_relative_for_delete(&roots.profile.chain.last().file, leaf, true)
        .map_err(|_| Unknown)?;
    check_regular(&file, expected.id).map_err(|_| Unknown)?;
    if file.metadata().map_err(|_| Unknown)?.len() != expected.bytes.len() as u64 {
        return Err(Unknown);
    }
    let mut bytes = Vec::new();
    (&file)
        .take(RECEIPT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Unknown)?;
    if bytes != expected.bytes {
        return Err(Unknown);
    }
    mark_delete_on_close(&file).map_err(|_| Unknown)?;
    drop(file);
    if marker(roots, leaf)?.is_some() {
        return Err(Unknown);
    }
    Ok(())
}
fn proof_name(command: &str) -> Result<String> {
    if !uuid_v7(command) {
        return Err(Unknown);
    }
    Ok(format!("ordinary-msp-{command}-confirmed.json"))
}

#[derive(Clone, Copy)]
enum SessionKind { Msp, OpeningMsp, RetainedMsp, ExecRecovery, RestrictedExec }

fn snapshot(db: &Connection, project: &str, task: &str) -> Result<Basis> {
    snapshot_with(db, project, task, SessionKind::Msp)
}
fn snapshot_with(db: &Connection, project: &str, task: &str, kind: SessionKind) -> Result<Basis> {
    snapshot_for(db, project, task, kind, &[])
}
fn snapshot_for(db: &Connection, project: &str, task: &str, kind: SessionKind, owners: &[SavedNavigationBinding]) -> Result<Basis> {
    current_schema(db)?;
    let (app,raw,project_json):(String,String,String)=db.query_row(
        "SELECT a.json,t.json,p.json FROM app a, tasks t, projects p WHERE a.id=1 AND t.id=?1 AND p.id=?2
         AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(t.json AS BLOB))<=?3 AND length(CAST(p.json AS BLOB))<=?3",
        params![task,project,MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(Stale)?;
    let parse = |v: &str| serde_json::from_str::<Value>(v).map_err(|_| Unsupported);
    let a = parse(&app)?;
    let t = parse(&raw)?;
    let p = parse(&project_json)?;
    if t["id"] != task
        || t["projectId"] != project
        || p["id"] != project
        || (!matches!(kind,SessionKind::RetainedMsp) || a["task"]["id"] == task) && a["task"] != t
        || (!matches!(kind,SessionKind::RetainedMsp) || a["activeProject"]["id"] == project) &&
            !OrdinarySourceRoots::selected_project_matches(&a["activeProject"],&p)
    {
        return Err(Stale);
    }
    let root = p["root"].as_str().ok_or(Unsupported)?;
    if !a["projects"]
        .as_array()
        .is_some_and(|items| items.iter().filter(|v| v["id"] == project).eq([&p]))
    {
        return Err(Stale);
    }
    let summaries = a["tasks"].as_array().ok_or(Unsupported)?;
    let mut matching = summaries.iter().filter(|v| v["id"] == task);
    let summary = matching.next().ok_or(Stale)?;
    if matching.next().is_some()
        || summary["updatedAt"] != t["updatedAt"]
        || summary["projectId"] != project
    {
        return Err(Stale);
    }
    let idle = t["mode"] == "muse"
        && t["archived"] != true
        && a["busy"] == false
        && a["preview"]["status"] == "stopped"
        && a["runtime"]["permissionVerified"] != true
        && a["runtime"]["pending"].is_null()
        && a["runtime"]["sessionId"].is_null()
        && !matches!(
            a["runtime"]["cleanup"].as_str(),
            Some("pending" | "unconfirmed")
        )
        && !summaries.iter().any(|v| v["runtimeBusy"] == true && !owners.iter().any(|o|
            v["id"] == o.task && v["projectId"] == o.project && (o.prompt.is_some() || o.session_id.is_some())))
        && t["goal"]["driver"]["armed"] != true
        && t["check"]["status"] != "running"
        && t["validationRun"]["status"] != "running"
        && t["runs"].as_array().is_none_or(|rs| {
            rs.iter().all(|r| {
                !matches!(
                    r["status"].as_str(),
                    Some("running" | "starting" | "pending")
                )
            })
        })
        && t["promptQueue"].as_array().is_none_or(|q| {
            q.is_empty()
                || t["queuePaused"] == true && t["queueHold"] == true
                    && (steering::queue_safe(&t, q) || primary::records::verified_queue_dispatch(db, &t))
        });
    if !idle {
        return Err(Unsupported);
    }
    let compatible:bool=db.query_row("SELECT 1=(SELECT count(*) FROM history_coverage WHERE task_id=?1 AND coverage IN ('app-received','retained-legacy'))
        AND NOT EXISTS(SELECT 1 FROM json_each(?2,'$.tasks') s LEFT JOIN tasks x ON x.id=json_extract(s.value,'$.id')
        WHERE x.id IS NULL OR json_extract(s.value,'$.updatedAt') IS NOT json_extract(x.json,'$.updatedAt')
        OR strftime('%Y-%m-%dT%H:%M:%fZ',json_extract(s.value,'$.updatedAt')) IS NOT json_extract(s.value,'$.updatedAt'))",
        params![task,app],|r|r.get(0))?;
    if !compatible {
        return Err(Unsupported);
    }
    let prior = if matches!(kind, SessionKind::ExecRecovery) {
        exec_link::check(db, &a, &t, root)?;
        None
    } else if t["nativeSession"].is_null() {
        None
    } else {
        let link =
            serde_json::from_value::<Link>(t["nativeSession"].clone()).map_err(|_| Unsupported)?;
        if !valid_session(&link.id)
            || link.root != root
            || link.transport != "msp"
            || !link.full_access
            || link.workspace_tools
            || !matches!(link.status.as_str(), "ready" | "running" | "needs-recovery")
        {
            return Err(Unsupported);
        }
        Some(link)
    };
    let (retained,unacknowledged) = restoration::retained(db, &t, prior.as_ref())?;
    Ok(Basis {
        unacknowledged,
        projection: retained_projection(&a,&p,&t,summary)?,
        retained,
        app,
        task: raw,
        root: root.into(),
        updated: t["updatedAt"].as_str().ok_or(Unsupported)?.into(),
        prior,
    })
}

struct Source {
    kind: SessionKind,
    roots: OrdinarySourceRoots,
    workspace: Arc<OrdinaryModelWorkspace>,
    transaction: Option<Arc<ChatTransaction>>,
    project: String,
    task: String,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    basis: Basis,
}
impl Source {
    fn update(
        &mut self,
        field: &str,
        value: &Value,
        deadline: Instant,
        record: impl FnOnce(&Basis) -> Result<()>,
    ) -> Result<()> {
        self.edit(
            deadline,
            |_, old| {
                if !matches!(field, "nativeSession" | "childControlReceipts") {
                    return Err(Unsupported);
                }
                if old[field] != *value {
                    old[field] = value.clone();
                }
                Ok(())
            },
            record,
        )
    }
    fn edit(
        &mut self,
        deadline: Instant,
        apply: impl FnOnce(&Connection, &mut Value) -> Result<()>,
        record: impl FnOnce(&Basis) -> Result<()>,
    ) -> Result<()> {
        self.edit_with_app(deadline, |db, t, _| apply(db, t), record)
    }
    fn edit_with_app(
        &mut self,
        deadline: Instant,
        apply: impl FnOnce(&Connection, &mut Value, &mut Value) -> Result<()>,
        record: impl FnOnce(&Basis) -> Result<()>,
    ) -> Result<()> {
        if let Some(tx) = self.transaction.clone() {
            let roots=self.roots.clone();
            tx.with_write(&roots, deadline, |owners| self.edit_at(deadline, owners, apply, record))
        } else {
            self.edit_at(deadline, &[], apply, record)
        }
    }
    fn edit_at(
        &mut self,
        deadline: Instant,
        owners: &[SavedNavigationBinding],
        apply: impl FnOnce(&Connection, &mut Value, &mut Value) -> Result<()>,
        record: impl FnOnce(&Basis) -> Result<()>,
    ) -> Result<()> {
        let (stamp, epoch, basis) = self.checked_state(deadline, owners)?;
        let before = &basis;
        let read = |db: &Connection| snapshot_for(db, &self.project, &self.task, self.kind, owners);
        let (after, expected_epoch) = commit_closed(
            &self.roots,
            self.file,
            &stamp,
            epoch,
            deadline,
            |db| {
                if read(db)? != *before {
                    return Err(Stale);
                }
                let old: Value = serde_json::from_str(&before.task).map_err(|_| Unsupported)?;
                let mut changed = old.clone();
                let mut app: Value = serde_json::from_str(&before.app).map_err(|_| Unsupported)?;
                apply(db, &mut changed, &mut app)?;
                if changed != old {
                    let raw:String=db.query_row("SELECT json_set(?1,'$.updatedAt',max(strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ',?2,'+0.001 seconds')))",
                        params![changed.to_string(),before.updated],|r|r.get(0))?;
                    if db.execute(
                        "UPDATE tasks SET json=?1 WHERE id=?2 AND json=?3",
                        params![raw, self.task, before.task],
                    )? != 1
                    {
                        return Err(Stale);
                    }
                    db.execute("INSERT INTO analytics_chats(task_id,title) VALUES(?1,?2) ON CONFLICT(task_id) DO UPDATE SET title=excluded.title WHERE title!=excluded.title",params![self.task,old["title"].as_str().ok_or(Unsupported)?])?;
                    // The selected task mirror and its error belong to the current chat.
                    if app["task"]["id"] == self.task {
                        app["task"] = serde_json::from_str(&raw).map_err(|_| Unknown)?;
                        app["error"] = Value::Null;
                    }
                    let post:String=db.query_row("SELECT json_set(?1,'$.tasks',json(
                    (SELECT json_group_array(json(s)) FROM (SELECT CASE WHEN t.id=?3 THEN json_set(s.value,'$.updatedAt',json_extract(?2,'$.updatedAt')) ELSE s.value END s
                     FROM json_each(?1,'$.tasks') s JOIN tasks t ON t.id=json_extract(s.value,'$.id') ORDER BY json_extract(t.json,'$.updatedAt') DESC,t.rowid DESC))))",
                     params![app.to_string(),raw,self.task],|r|r.get(0))?;
                    if post.len() > MEMBERS_LIMIT as usize
                        || db.execute(
                            "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
                            params![post, before.app],
                        )? != 1
                    {
                        return Err(Stale);
                    }
                }
                if changed == old && app != serde_json::from_str::<Value>(&before.app).map_err(|_| Unsupported)? {
                    let post = app.to_string();
                    if post.len() > MEMBERS_LIMIT as usize || db.execute("UPDATE app SET json=?1 WHERE id=1 AND json=?2", params![post,before.app])? != 1 { return Err(Stale); }
                }
                let after = read(db)?;
                record(&after)?;
                Ok(after)
            },
            || Ok(self.roots.check_project_workspace(&self.workspace)?),
        )?;
        let (file, stamp, epoch, actual) =
            read_closed_db(&self.roots, deadline, read).map_err(|_| Unknown)?;
        if self.file != file
            || epoch != expected_epoch
            || actual != after
            || self.roots.check_project_workspace(&self.workspace).is_err()
        {
            return Err(Unknown);
        }
        self.stamp = stamp;
        self.epoch = epoch;
        self.basis = actual;
        Ok(())
    }
}

pub(super) fn session_slot(roots: &OrdinarySourceRoots, create: bool) -> Result<File> {
    roots.revalidate()?;
    let dir = &roots.profile.chain.last().file;
    let leaf = "ordinary-msp-live.lock";
    let file = match nt_open_shared(Some(dir), leaf, false, true, Some(0)) {
        Ok(f) => f,
        Err(ProfileError::MissingEntry) if create => {
            nt_open_shared(Some(dir), leaf, true, true, Some(0))?
        }
        Err(_) => return Err(Stale),
    };
    check_regular(&file, file_identity(&file)?)?;
    if file.metadata().map_err(|_| Stale)?.len() != 0 {
        return Err(Unknown);
    }
    Ok(file)
}
pub struct OrdinaryMspReview {
    source: Source,
}
impl Basis {
    fn idle_extension_scope(&self) -> bool {
        self.unacknowledged.is_none() && self.prior.as_ref().is_none_or(|link| {
            link.status == "ready" && link.transport == "msp" && link.full_access && !link.workspace_tools
        })
    }
}
// Private review binding, deliberately independent of the serializable
// configuration. A saved session needs a new review bound to that exact ID.
pub(in crate::ordinary_profile::native) struct ExtensionOpening {
    prior: Option<String>,
    roots: OrdinarySourceRoots,
    workspace: Arc<OrdinaryModelWorkspace>,
    project: String,
    task: String,
    root: String,
    database: Identity,
    projection: String,
    task_sha: String,
}

impl ExtensionOpening {
    pub(in crate::ordinary_profile::native) fn verify(
        &self,
        roots: &OrdinarySourceRoots,
        workspace: &OrdinaryModelWorkspace,
        project: &str,
        task: &str,
    ) -> Result<()> {
        if !Arc::ptr_eq(&roots.profile, &self.roots.profile)
            || !Arc::ptr_eq(&roots.handles, &self.roots.handles)
            || roots.work_controller.is_some() || project != self.project || task != self.task
            || workspace.cwd != self.workspace.cwd
        {
            return Err(Stale);
        }
        roots.check_project_workspace(&self.workspace)?;
        roots.check_model_workspace(workspace)?;
        let directory = file_identity(&self.workspace.held.last().ok_or(Stale)?.file)?;
        if file_identity(&workspace.held.last().ok_or(Stale)?.file)? != directory {
            return Err(Stale);
        }
        // A matching file on its own cannot authorize a launch after a crash.
        // The process-local admission also has to own this exact intent.
        let owner = roots.handles.msp_open_intent.try_lock().map_err(intent_lock_error)?.upgrade().ok_or(Stale)?;
        let pending = marker(roots, PENDING)?.ok_or(Stale)?;
        if pending.id != owner.id || pending.bytes != owner.bytes { return Err(Stale); }
        let intent: Intent = serde_json::from_slice(&pending.bytes).map_err(|_| Unknown)?;
          if intent.version != 2 || intent.prior != self.prior
            || intent.project != self.project || intent.task != self.task
            || intent.root != self.root || intent.database != id_pair(self.database)
            || intent.workspace != id_pair(directory) || intent.app_sha != self.projection
            || intent.task_sha != self.task_sha
            || marker(roots, &proof_name(&intent.command)?)?.is_some()
        {
            return Err(Stale);
        }
        Ok(())
    }
}

pub struct OrdinaryMspAdmission {
    source: Source,
    intent: Intent,
    owned: Arc<OwnedBytes>,
    _opening_slot: File,
    opening: Arc<()>,
    issued: std::sync::atomic::AtomicBool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MspPendingStatus {
    pub command_id: String,
    pub saved_session_id: Option<String>,
    pub confirmed_session_id: Option<String>,
}
pub struct OrdinaryMspSession {
    access_grant_ids: BTreeSet<String>,
    fork_grant_state: public_fork::ForkGrantState,
    compact_grant_ids: BTreeSet<String>,
    steer_grant_state: public_steering::SteeringState,
    inspection_state: inspection::InspectionState,
    child_grant_state: public_child::ChildGrantState,
    input_grant_state: public_input::InputGrantState,
    model_state: models::ModelsState,
    find_cursors: std::sync::Mutex<code_read::FindCursors>,
    source: Source,
    id: String,
    opening_command: String,
    child_commands: child_receipts::ChildCommands,
    restored_turn: Option<restoration::RetainedTurn>,
    recovery: bool,
    resumed_sequence:u64,
    usage_sequence:u64,
    late_report:Option<(String,String)>,
    completed_resumed:Option<restoration::RetainedTurn>,
}

fn id_pair(id: Identity) -> [u64; 2] {
    [id.volume, id.file]
}
struct PendingRecord {
    status: MspPendingStatus,
    pending: OwnedBytes,
    proof: Option<(String, OwnedBytes)>,
    committed: bool,
}
impl Source {
    fn load(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Self> {
        Self::load_with(profile, project, task, deadline, SessionKind::Msp)
    }
    fn load_with(profile: Arc<OrdinaryProfile>, project: &str, task: &str, deadline: Instant, kind: SessionKind) -> Result<Self> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let read = |owners: &[SavedNavigationBinding]| read_closed_db(&roots, deadline, |db| snapshot_for(db, project, task, kind, owners));
        let (file, stamp, epoch, basis) = if matches!(kind,SessionKind::Msp|SessionKind::RestrictedExec) {
            ChatTransaction::inspect(&roots, deadline, read)?
        } else {
            read(&[])?
        };
        let workspace = roots.hold_project_workspace(&basis.root)?;
        roots.check_project_workspace(&workspace)?;
        Ok(Self {
            kind,
            roots,
            workspace: Arc::new(workspace),
            transaction: None,
            project: project.into(),
            task: task.into(),
            file,
            stamp,
            epoch,
            basis,
        })
    }
    fn pending(&self) -> Result<Option<PendingRecord>> {
        let Some(pending) = marker(&self.roots, PENDING)? else {
            return Ok(None);
        };
        let intent: Intent = serde_json::from_slice(&pending.bytes).map_err(|_| Unknown)?;
        if !matches!(intent.version,1|2)
            || intent.project != self.project
            || intent.task != self.task
            || intent.root != self.basis.root
            || intent.database != id_pair(self.file)
            || intent.workspace
                != id_pair(file_identity(
                    &self.workspace.held.last().ok_or(Stale)?.file,
                )?)
            || intent.prior.as_deref().is_some_and(|id| !valid_session(id))
        {
            return Err(Unknown);
        }
        let leaf = proof_name(&intent.command)?;
        let proof = marker(&self.roots, &leaf)?;
        let confirmed = proof
            .as_ref()
            .map(|v| serde_json::from_slice::<Proof>(&v.bytes))
            .transpose()
            .map_err(|_| Unknown)?;
        if confirmed.as_ref().is_some_and(|v| {
            v.version != intent.version
                || v.command != intent.command
                || !valid_session(&v.session)
                || intent.prior.as_ref().is_some_and(|id| id != &v.session)
        }) {
            return Err(Unknown);
        }
        let app_sha = if intent.version==1 { digest(&self.basis.app) } else { self.basis.projection.clone() };
        let task_sha = digest(&self.basis.task);
        let saved = self.basis.prior.as_ref().map(|s| &s.id);
        let committed = confirmed.as_ref().is_some_and(|v| {
            saved == Some(&v.session) && v.app_sha == app_sha && v.task_sha == task_sha
        });
        let previous = saved == intent.prior.as_ref()
            && intent.app_sha == app_sha
            && intent.task_sha == task_sha;
        if !committed && !previous {
            return Err(Unknown);
        }
        let status = MspPendingStatus {
            command_id: intent.command,
            saved_session_id: intent.prior,
            confirmed_session_id: confirmed.map(|v| v.session),
        };
        Ok(Some(PendingRecord {
            status,
            pending,
            proof: proof.map(|p| (leaf, p)),
            committed,
        }))
    }
}
impl OrdinaryMspReview {
    /// An unresolved or active saved turn cannot receive new tool authority.
    pub fn can_review_extensions(&self) -> bool {
        matches!(self.source.kind, SessionKind::Msp) && self.source.basis.idle_extension_scope()
    }

    /// Read the original project configuration before any process opens. The
    /// resulting non-cloneable grant contains the commands and MCP definitions
    /// shown for this one opening, even on a resume.
    pub fn review_session_extensions(
        &self,
        until: Instant,
    ) -> Result<Option<crate::ordinary_profile::ReviewedSessionExtensions>> {
        let source = &self.source;
        if Instant::now() >= until || !self.can_review_extensions()
            || source.roots.work_controller.is_some()
        {
            return Err(Unsupported);
        }
        source.current(until)?;
        if marker(&source.roots, PENDING)?.is_some() { return Err(Stale); }
        let opening = ExtensionOpening {
            prior: source.basis.prior.as_ref().map(|link| link.id.clone()),
            roots: source.roots.clone(),
            workspace: source.workspace.clone(),
            project: source.project.clone(),
            task: source.task.clone(),
            root: source.basis.root.clone(),
            database: source.file,
            projection: source.basis.projection.clone(),
            task_sha: digest(&source.basis.task),
        };
        let review = crate::ordinary_profile::ReviewedSessionExtensions::read(
            &source.roots, &source.workspace, opening,
        ).map_err(|error| match error {
            ProfileError::InvalidRequest => Unsupported,
            _ => Stale,
        })?;
        source.current(until)?;
        if Instant::now() >= until || marker(&source.roots, PENDING)?.is_some() {
            return Err(Stale);
        }
        Ok(review)
    }

    pub fn pending_status(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Option<MspPendingStatus>> {
        let source = Source::load(profile, project, task, deadline)?;
        if marker(&source.roots, PENDING)?.is_none() {
            return Ok(None);
        }
        let _slot = session_slot(&source.roots, false)?;
        source.current(deadline)?;
        Ok(source.pending()?.map(|r| r.status))
    }
    pub fn load(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Self> {
        Self::load_checked_source(Source::load(profile,project,task,deadline)?,deadline)
    }
    pub(crate) fn load_restricted(profile:Arc<OrdinaryProfile>,project:&str,task:&str,deadline:Instant)->Result<Self>{
        Self::load_checked_source(Source::load_with(profile,project,task,deadline,SessionKind::RestrictedExec)?,deadline)
    }
    fn load_checked_source(source:Source,deadline:Instant)->Result<Self>{
        let _slot = session_slot(&source.roots, true)?;
        let _workspace = if matches!(source.kind,SessionKind::Msp) {
            Some(source.acquire_chat().map_err(admission_error)?)
        } else { None };
        source.current(deadline)?;
        if let Some(pending) = source.pending()? {
            if !pending.committed {
                return Err(Unknown);
            }
            let (leaf, proof) = pending.proof.ok_or(Unknown)?;
            retire(&source.roots, PENDING, &pending.pending)?;
            retire(&source.roots, &leaf, &proof)?;
        }
        Ok(Self { source })
    }
    pub fn saved_session_id(&self) -> Option<&str> {
        self.source.basis.prior.as_ref().map(|s| s.id.as_str())
    }
    pub fn workspace_root(&self) -> &str {
        &self.source.basis.root
    }
    pub fn prepare(self, deadline: Instant) -> Result<OrdinaryMspAdmission> {
        let mut source = self.source;
        let slot = session_slot(&source.roots, true)?;
        source.attach_chat(deadline).map_err(admission_error)?;
        source.current(deadline)?;
        if marker(&source.roots, PENDING)?.is_some() {
            return Err(Unknown);
        }
        source.kind=SessionKind::OpeningMsp;
        let intent = Intent {
            version: 2,
            command: command_uuid_v7()?,
            project: source.project.clone(),
            task: source.task.clone(),
            root: source.basis.root.clone(),
            prior: source.basis.prior.as_ref().map(|s| s.id.clone()),
            database: id_pair(source.file),
            workspace: id_pair(file_identity(
                &source.workspace.held.last().ok_or(Stale)?.file,
            )?),
            app_sha: source.basis.projection.clone(),
            task_sha: digest(&source.basis.task),
        };
        let owned = source.transaction.as_ref().ok_or(Stale)?.with_read(&source.roots, deadline, |owners|{
            source.checked_state(deadline,owners)?;
            let mut current=source.roots.handles.msp_open_intent.try_lock().map_err(intent_lock_error)?;
            let owned=Arc::new(publish(&source.roots,PENDING,&intent)?);
            *current=Arc::downgrade(&owned);
            Ok(owned)
        })?;
        Ok(OrdinaryMspAdmission {
            source,
            intent,
            owned,
            _opening_slot: slot,
            opening: Arc::new(()),
            issued: false.into(),
        })
    }
}
impl OrdinaryMspAdmission {
    pub(crate) fn profile(&self) -> Arc<OrdinaryProfile> {
        self.source.roots.profile.clone()
    }
    pub(crate) fn project(&self) -> &str {
        &self.source.project
    }
    pub(crate) fn task(&self) -> &str {
        &self.source.task
    }
    /// Only one process may attempt this durable UUID, including concurrent callers.
    pub(crate) fn claim_opening(&self) -> Result<()> {
        self.issued
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .map(|_| ())
            .map_err(|_| Stale)
    }
    pub(crate) fn opening_fence(&self) -> impl Fn(Instant) -> Result<()> + Send + Sync + 'static {
        let alive = Arc::downgrade(&self.opening);
        let profile = self.profile();
        let project = self.project().to_owned();
        let task = self.task().to_owned();
        let file = self.source.file;
        let tx = self.source.transaction.as_ref().map(Arc::downgrade);
        let owned = self.owned.as_ref().clone();
        let workspace = self.intent.workspace;
        let app_sha = self.intent.app_sha.clone();
        let task_sha = self.intent.task_sha.clone();
        move |deadline| {
            if alive.strong_count() == 0 {
                return Err(Stale);
            }
            let tx = tx.as_ref().and_then(std::sync::Weak::upgrade).ok_or(Stale)?;
            let roots=OrdinarySourceRoots::prepare(profile.clone())?;
            tx.with_read(&roots,deadline,|owners|{
                let (actual,_,_,basis)=read_closed_db(&roots,deadline,|db|snapshot_for(db,&project,&task,SessionKind::OpeningMsp,owners))?;
                let held=roots.hold_project_workspace(&basis.root)?;
                let id=file_identity(&held.held.last().ok_or(Stale)?.file)?;
                if id_pair(id)!=workspace || actual!=file || basis.projection!=app_sha ||
                    digest(&basis.task)!=task_sha || marker(&roots,PENDING)?.is_none_or(|v|v.id!=owned.id||v.bytes!=owned.bytes)
                    || alive.strong_count()==0 {return Err(Stale);}
                Ok(())
            })
        }
    }
    pub fn command_id(&self) -> &str {
        &self.intent.command
    }
    pub(crate) fn accepts_extension_review(&self) -> bool {
        self.source.basis.idle_extension_scope()
            && self.intent.prior.as_deref() == self.source.basis.prior.as_ref().map(|link| link.id.as_str())
    }
    pub fn saved_session_id(&self) -> Option<&str> {
        self.intent.prior.as_deref()
    }
    pub fn workspace_root(&self) -> &str {
        &self.source.basis.root
    }
    pub fn assert_current(&self, deadline: Instant) -> Result<()> {
        self.source.current(deadline)?;
        if marker(&self.source.roots, PENDING)?
            .is_none_or(|r| r.id != self.owned.id || r.bytes != self.owned.bytes)
        {
            return Err(Unknown);
        }
        Ok(())
    }
    /// The transport owner calls this only for a proven never-sent or definitively
    /// rejected opening. Dropping the admission preserves the pending command.
    pub fn finish_unsent_or_rejected(self, deadline: Instant) -> Result<()> {
        if Instant::now() >= deadline {
            return Err(Unknown);
        }
        if marker(&self.source.roots, &proof_name(&self.intent.command)?)?.is_some() {
            return Err(Unknown);
        }
        retire(&self.source.roots, PENDING, &self.owned)
    }
    pub fn confirm(
        self,
        opened: &InteractiveMspOpened,
        deadline: Instant,
    ) -> Result<OrdinaryMspSession> {
        if !opened.verified_binding()
            || opened.project != self.intent.project
            || opened.task != self.intent.task
            || opened.command_id != self.intent.command
            || opened.resumed != self.intent.prior.is_some()
            || opened.seeded != self.source.basis.prior.as_ref().is_some_and(|s| s.seeded)
            || !(opened.status == "idle" && opened.active_turn_id().is_none()
                || opened.status == "running"
                    && opened.resumed
                    && self.intent.prior.is_some()
                    && opened.active_turn_id().is_some_and(valid_session))
        {
            return Err(Unknown);
        }
        self.confirm_open(
            &opened.session_id,
            opened.seeded,
            opened.active_turn_id(),
            opened.restoring_requests(),
            deadline,
        )
    }
    #[cfg(test)]
    fn commit_idle(
        &mut self,
        id: &str,
        seeded: bool,
        deadline: Instant,
    ) -> Result<(String, OwnedBytes)> {
        self.commit_open(id, seeded, None, false, false, deadline)
    }
    fn commit_open(
        &mut self,
        id: &str,
        seeded: bool,
        owner: Option<&restoration::RetainedTurn>,
        recovery: bool,
        waiting: bool,
        deadline: Instant,
    ) -> Result<(String, OwnedBytes)> {
        if !valid_session(id) || self.intent.prior.as_ref().is_some_and(|s| s != id) {
            return Err(Unknown);
        }
        self.assert_current(deadline).map_err(|_| Unknown)?;
        let seeded = seeded || self.source.basis.prior.as_ref().is_some_and(|s| s.seeded);
        let stored = Link {
            id: id.to_owned(),
            root: self.source.basis.root.clone(),
            transport: "msp".into(),
            full_access: true,
            workspace_tools: false,
            status: if recovery {
                "needs-recovery"
            } else if owner.is_some() {
                "running"
            } else {
                "ready"
            }
            .into(),
            seeded,
        };
        let roots = self.source.roots.clone();
        let command = &self.intent.command;
        let leaf = proof_name(command)?;
        let mut proof = None;
        let tx=self.source.transaction.clone().ok_or(Unknown)?;
        let prior=self.source.basis.prior.clone();
        let missing=primary::records::unmatched_accepted(&self.source.basis,owner)?;
        self.source
            .edit(
                deadline,
                |db, task| {
                    primary::records::interrupt_orphan(db,task,prior.as_ref())?;
                    if let Some(old)=&missing{ primary::records::interrupt_accepted(db,task,old,id)?; }
                    task["nativeSession"] = serde_json::to_value(stored).map_err(|_| Unknown)?;
                    pending::interrupt_saved(task)?;
                    steering::interrupt_saved(task)?;
                    native_fork::interrupt_saved(task)?;
                    compaction::interrupt_saved(task)?;
                    if recovery {
                        task["queuePaused"] = json!(true);
                        task["queueHold"] = json!(true);
                    }
                    if let Some(owner) = owner {
                        restoration::mark_running(db, task, owner, waiting)?;
                    }
                    Ok(())
                },
                |after| {
                    let evidence = Proof {
                        version: self.intent.version,
                        command: command.clone(),
                        session: id.to_owned(),
                        app_sha: after.projection.clone(),
                        task_sha: digest(&after.task),
                    };
                    proof = Some(publish(&roots, &leaf, &evidence)?);
                    tx.bind(Some(id),owner.map(|turn|turn.prompt.as_str()))?;
                    Ok(())
                },
            )
            .map_err(|_| Unknown)?;
        Ok((leaf, proof.ok_or(Unknown)?))
    }
    #[cfg(test)]
    fn confirm_idle(self, id: &str, seeded: bool, deadline: Instant) -> Result<OrdinaryMspSession> {
        self.confirm_open(id, seeded, None, false, deadline)
    }
    fn confirm_open(
        mut self,
        id: &str,
        seeded: bool,
        active: Option<&str>,
        waiting: bool,
        deadline: Instant,
    ) -> Result<OrdinaryMspSession> {
        let restored_turn = active
            .and_then(|turn| self.source.basis.retained.iter().find(|r| r.turn == turn))
            .cloned();
        let recovery = self.source.basis.unacknowledged.is_some() || active.is_some() && restored_turn.is_none()
            || primary::records::unmatched_accepted(&self.source.basis,restored_turn.as_ref())?.is_some();
        let (leaf, proof) = self.commit_open(
            id,
            seeded,
            restored_turn.as_ref(),
            recovery,
            waiting,
            deadline,
        )?;
        retire(&self.source.roots, PENDING, &self.owned)?;
        retire(&self.source.roots, &leaf, &proof)?;
        self.source.kind=SessionKind::RetainedMsp;
        Ok(OrdinaryMspSession {
            access_grant_ids: Default::default(),
            fork_grant_state: Default::default(),
            compact_grant_ids: Default::default(),
            steer_grant_state: Default::default(),
            inspection_state: Default::default(),
            child_grant_state: Default::default(),
            input_grant_state: Default::default(),
            model_state: Default::default(),
            find_cursors: Default::default(),
            source: self.source,
            id: id.into(),
            opening_command: self.intent.command,
            child_commands: Default::default(),
            resumed_sequence:0,
            usage_sequence:0,
            late_report:None,
            completed_resumed:None,
            restored_turn,
            recovery,
        })
    }
}
impl OrdinaryMspSession {
    pub fn project_id(&self) -> &str {
        &self.source.project
    }
    pub fn task_id(&self) -> &str {
        &self.source.task
    }
    pub fn session_id(&self) -> &str {
        &self.id
    }
    pub fn workspace_root(&self) -> &str {
        &self.source.basis.root
    }
    pub fn assert_current(&self, deadline: Instant) -> Result<()> {
        let source=&self.source;
        source.transaction.as_ref().ok_or(Stale)?.with_read(&source.roots,deadline,|owners|{
            allow_other_open(&source.roots,&source.project,&source.task,owners)?;
            source.checked_state(deadline,owners).map(|_|())
        })
    }
    fn task_record(&self) -> Result<Value> {
        serde_json::from_str(&self.source.basis.task).map_err(|_| Unsupported)
    }
    fn set_child_receipts(
        &mut self,
        expected: &Value,
        replacement: &Value,
        deadline: Instant,
    ) -> Result<()> {
        self.assert_current(deadline)?;
        if self.task_record()?["childControlReceipts"] != *expected {
            return Err(Stale);
        }
        self.source
            .update("childControlReceipts", replacement, deadline, |_| Ok(()))
    }
}

mod primary { include!("closed_msp_primary.rs"); mod recent_queue {include!("closed_msp_recent_queue.rs");} mod queue_claim {include!("closed_msp_queue_claim.rs");} mod queue_send {include!("closed_msp_queue_send.rs");} pub use recent_queue::PrimaryQueueReview; pub use queue_send::PrimaryQueueTurnReview; }
pub use primary::{PendingInteractiveTurn,PrimaryDraftReview,PrimaryTurnReview,PrimaryModelOptions,PrimaryFilePage,PrimaryQueueReview,PrimaryQueueTurnReview};
mod public_access { include!("closed_msp_access.rs"); }
pub use public_access::{ConfirmedRuntimeAccess, RetainedAccess};
mod public_recovery {include!("closed_msp_recover_grant.rs");}
pub use public_recovery::RetainedMspRecovery;
#[cfg(test)] pub(crate) fn public_recovery_fixture(p:Arc<OrdinaryProfile>,project:&str,task:&str){ public_recovery::original_fixture(p,project,task); }
mod public_fork {include!("closed_msp_fork_grant.rs");}
pub use public_fork::RetainedChatFork;
mod public_compaction {include!("closed_msp_compact_grant.rs");}
pub use public_compaction::RetainedCompaction;
mod public_steering {include!("closed_msp_steer_grant.rs");}
pub use public_steering::RetainedSteering;
mod inspection {include!("closed_msp_inspection.rs");}
pub use inspection::RetainedChildInspection;
mod public_child {include!("closed_msp_child_grant.rs");}
pub use public_child::RetainedChildControl;
mod public_input { include!("closed_msp_input_grant.rs"); }
pub use public_input::RetainedCodeInput;
pub(super) mod retained_grant { include!("closed_msp_grant.rs"); }
mod content {include!("closed_msp_content.rs");}
mod models { include!("closed_msp_models.rs"); }
pub use models::RetainedCodeModels;
mod code_read { include!("closed_msp_code_read.rs"); }
pub use code_read::RetainedCodeRead;
mod compaction {include!("closed_msp_compaction.rs");}
mod usage {include!("closed_msp_context_usage.rs");}
mod recent {include!("closed_msp_recent_context.rs");}
pub use recent::{SavedOfflineRecentContext, SavedRecentContextChange, SavedRecentContextReview};
#[cfg(test)]
pub(crate) use recent::fixture as recent_fixture;
#[cfg(test)]
pub(crate) use recent::queue_fixture as recent_queue_fixture;
pub use compaction::PendingCompaction;
#[cfg(test)]
pub(crate) use compaction::fixture as compaction_fixture;
mod native_fork {include!("closed_msp_fork.rs");}
pub use native_fork::{NativeForkReview,SavedForkCut,SavedNativeForkReceipt,PendingNativeFork,PendingForkLeave};
mod steering {
    include!("closed_msp_steering.rs");
}
#[cfg(test)]
pub(crate) use steering::fixture as steering_fixture;
pub use steering::{
    PendingSteering, SavedSteeringReceipt, SteeringQueueHead, SteeringReview, SteeringSource,
};
mod restoration {
    include!("closed_msp_restoration.rs");
}
mod pending {
    include!("closed_msp_pending.rs");
}
#[cfg(test)]
pub(crate) use pending::fixture as pending_fixture;
#[cfg(test)]
mod work_commands_test {
    include!("closed_msp_work_test.rs");
}
pub use pending::PendingInteractiveResponse;
#[cfg(test)]
pub(crate) use work_commands_test::fixture as work_commands_fixture;
mod child_receipts {
    include!("closed_msp_child_receipts.rs");
}
pub(crate) use child_receipts::{ChildDispatchLease, ChildDispatchToken};
pub use child_receipts::{PendingChildResult, SavedChildReceipt};

#[cfg(test)]
pub(crate) fn original_fixture(profile: Arc<OrdinaryProfile>, project: &str, task: &str, history_oracle: &[u8]) {
    let until = || Instant::now() + Duration::from_secs(10);
    let review = || OrdinaryMspReview::load(profile.clone(), project, task, until());
    let first = review().unwrap();
    assert!(first.saved_session_id().is_none());
    let racing = review().unwrap();
    let admission = first.prepare(until()).unwrap();
    assert!(uuid_v7(admission.command_id()));
    admission.claim_opening().unwrap();
    assert_eq!(admission.claim_opening(), Err(Stale));
    let current = admission.opening_fence();
    current(until()).unwrap();
    assert!(matches!(racing.prepare(until()), Err(Stale)));
    assert!(matches!(review(), Err(Stale)));
    admission.finish_unsent_or_rejected(until()).unwrap();
    assert_eq!(current(until()), Err(Stale));
    let mut written = review().unwrap().prepare(until()).unwrap();
    let id = "owned-parent";
    let written_command = written.command_id().to_owned();
    written.commit_idle(id, true, until()).unwrap();
    drop(written); // Interruption immediately after SQLite COMMIT, before marker retirement.
    let pending = OrdinaryMspReview::pending_status(profile.clone(), project, task, until())
        .unwrap()
        .unwrap();
    assert_eq!(pending.command_id, written_command);
    assert_eq!(pending.saved_session_id, None);
    assert_eq!(pending.confirmed_session_id.as_deref(), Some(id));
    let recovered = review().unwrap();
    assert_eq!(recovered.saved_session_id(), Some(id));
    let confirmed = recovered.prepare(until()).unwrap();
    let command = confirmed.command_id().to_owned();
    crate::process::with_inert_interactive(project, task, "ack-then-lost", &command, |peer| {
        let mut session = confirmed.confirm(peer.opened(), until()).unwrap();
        session.assert_current(until()).unwrap();
        code_read::fixture(&session, peer, history_oracle);
        public_access::fixture(&mut session,peer);
        models::fixture(&mut session,peer);
        inspection::fixture(&mut session,peer);
        assert!(matches!(review(), Err(Stale)));
        child_receipts::fixture_child_ledger(&mut session, peer, until);
    });
}
#[cfg(test)]
pub(crate) fn unknown_fixture(profile: Arc<OrdinaryProfile>, project: &str, task: &str) {
    let until = || Instant::now() + Duration::from_secs(8);
    let open = || OrdinaryMspReview::load(profile.clone(), project, task, until());
    let admission = open().unwrap().prepare(until()).unwrap();
    assert!(matches!(
        admission.confirm_idle("different-session", false, until()),
        Err(Unknown)
    ));
    assert!(matches!(open(), Err(Unknown)));
    let status = OrdinaryMspReview::pending_status(profile.clone(), project, task, until())
        .unwrap()
        .unwrap();
    assert_eq!(status.saved_session_id.as_deref(), Some("owned-parent"));
    assert!(status.confirmed_session_id.is_none());
    assert!(uuid_v7(&status.command_id));
}

// Open a disposable native SQLite profile with the inert retained peer.
#[cfg(test)]
pub(crate) fn native_receipt_recovery_fixture(profile: Arc<OrdinaryProfile>, project: &str, task: &str) {
    let until = || Instant::now() + Duration::from_secs(15);
    let admission = OrdinaryMspReview::load(profile.clone(), project, task, until())
        .unwrap().prepare(until()).unwrap();
    admission.claim_opening().unwrap();
    drop(admission.confirm_idle("owned-parent", true, until()).unwrap());

    let admission = OrdinaryMspReview::load(profile, project, task, until())
        .unwrap().prepare(until()).unwrap();
    admission.claim_opening().unwrap();
    let command = admission.command_id().to_owned();
    crate::process::with_inert_interactive(project, task, "ack-then-lost", &command, |peer| {
        let mut saved = admission.confirm(peer.opened(), until()).unwrap();
        child_receipts::persisted_restart_fence_fixture(&mut saved, until());
        // This peer publishes the result target after the parent closes.
        let closing = saved.begin_child_control(peer, "parent-item", 7, crate::process::InteractiveChildAction::Close, until()).unwrap();
        let reply = peer.control_admitted(&closing, until()).unwrap();
        saved.finish_child_control(&closing, &reply, until()).unwrap();
        let deadline = until();
        while peer.reviewed_child("public-result", 7, deadline).is_err() {
            assert!(Instant::now() < deadline, "result target was not published");
            std::thread::sleep(Duration::from_millis(15));
        }
        public_child::fixture_post_admission_failure(&mut saved, peer);
    });
}

mod exec_link { include!("closed_exec_link.rs"); }
pub use exec_link::{SavedExecLinkReview, ExecLinkRecovery};

mod fresh_link { use super::*; include!("closed_msp_fresh_link.rs"); }

mod observed_run { include!("closed_msp_observed_run.rs"); }
mod late_reports { include!("closed_msp_late_report.rs"); }
