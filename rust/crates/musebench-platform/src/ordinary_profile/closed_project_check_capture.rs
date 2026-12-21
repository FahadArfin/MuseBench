use super::*;

pub(super) fn owner(project: &str, task: &str, id: &str, revision: &str) -> Result<Value> {
    let (pid, created) = crate::process::check_host_identity().map_err(|_| Unsupported)?;
    Ok(
        json!({"version":1,"owner":"musebench-gpui-project-check","projectId":project,"taskId":task,"checkId":id,"revision":revision,"pid":pid,"created":created.to_string()}),
    )
}

pub(super) struct Capture {
    pub(super) stamp: DatabaseStamp,
    pub(super) epoch: u64,
    pub(super) body: String,
}
impl Capture {
    pub(super) fn new(stamp: DatabaseStamp, epoch: u64) -> Self {
        Self {
            stamp,
            epoch,
            body: String::new(),
        }
    }
    pub(super) fn publish(
        &mut self,
        review: &SavedWorktreeSetup,
        roots: &OrdinarySourceRoots,
        checkout: &CommandRoot,
        task: &str,
        id: &str,
        bytes: &[u8],
        deadline: Instant,
    ) -> Result<()> {
        if bytes.len() > 131072 {
            return Err(Unsupported);
        }
        let mut end = bytes.len();
        // A trailing partial UTF-8 sequence belongs to the next pipe read.
        for suffix in 1..=3.min(bytes.len()) {
            if std::str::from_utf8(&bytes[bytes.len() - suffix..])
                .is_err_and(|e| e.valid_up_to() == 0 && e.error_len().is_none())
            {
                end = bytes.len() - suffix;
                break;
            }
        }
        let next = String::from_utf8_lossy(&bytes[..end]);
        if next == self.body {
            return Ok(());
        }
        let proof = owner(&review.project, task, id, &review.revision)?;
        let (_, epoch) = commit_closed(
            roots,
            review.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                exec_turn::save_selected_check(db, &review.project, task, |t| {
                    let check = &mut t["check"];
                    if check["nativeCheckOwner"] != proof
                        || check["id"] != id
                        || check["status"] != "running"
                        || check["log"] != project_check_record::tail(&self.body, 65536)
                    {
                        return Err(Stale);
                    }
                    if db.execute("UPDATE captured_outputs SET body=?3,received=?4 WHERE task_id=?1 AND id=?2 AND status='running' AND body=?5 AND received=?6 AND capture_truncated=0 AND source_truncated=0",params![task,id,next.as_ref(),next.encode_utf16().count() as i64,self.body,self.body.encode_utf16().count() as i64])?!=1{return Err(Stale);}
                    check["log"] = json!(project_check_record::tail(&next, 65536));
                    Ok(())
                })
            },
            || checkout.verify(roots),
        )?;
        let (file, stamp, seen, ()) = read_closed_db(roots, deadline, |_| Ok(()))?;
        if file != review.file || seen != epoch {
            return Err(Unknown);
        }
        self.stamp = stamp;
        self.epoch = epoch;
        self.body = next.into_owned();
        Ok(())
    }
}

struct SelectedCheck {
    app_raw: String,
    task_raw: String,
    task: Value,
    root: String,
}
fn selected_check(db: &Connection, project: &str, task: &str) -> Result<SelectedCheck> {
    current_schema(db)?;
    let (app_raw,raw,project_row):(String,String,String)=db.query_row(
        "SELECT a.json,t.json,p.json FROM app a JOIN tasks t ON t.id=?1 JOIN projects p ON p.id=?2
         WHERE a.id=1 AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(t.json AS BLOB))<=?3 AND length(CAST(p.json AS BLOB))<=?3",
        params![task,project,MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(Stale)?;
    let app = json_value(&app_raw)?;
    let t = json_value(&raw)?;
    let p = json_value(&project_row)?;
    let check = &t["check"];
    let marker = &check["nativeCheckOwner"];
    let (id, revision, pid, started) = validated_owner(marker, project, task)?;
    if t["id"] != task
        || t["projectId"] != project
        || p["id"] != project
        || app["task"] != t
        || !OrdinarySourceRoots::selected_project_matches(&app["activeProject"], &p)
        || check["id"] != id
        || check["revision"] != revision
        || check["status"] != "running"
        || !check["exitCode"].is_null()
        || !crate::process::check_host_has_exited(pid, started).map_err(|_| Unsupported)?
        || t["checkReceipts"]
            .as_array()
            .is_some_and(|items| items.iter().any(|v| v["id"] == id))
    {
        return Err(Stale);
    }
    let command = check["command"]
        .as_str()
        .filter(|s| s.starts_with("Direct Node ("))
        .ok_or(Stale)?;
    let label = String::from_utf16_lossy(&command.encode_utf16().take(200).collect::<Vec<_>>());
    let validation = &t["validationRun"];
    if validation["status"] == "running" {
        let index = validation["index"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or(Stale)?;
        let scripts = validation["scripts"]
            .as_array()
            .filter(|rows| rows.len() <= 8)
            .ok_or(Stale)?;
        if validation["revision"] != revision || scripts.get(index) != Some(&check["script"]) {
            return Err(Stale);
        }
    }
    let (body,received):(String,i64)=db.query_row("SELECT body,received FROM captured_outputs WHERE task_id=?1 AND id=?2 AND label=?3 AND status='running' AND length(CAST(body AS BLOB))<=524288 AND source_truncated=0 AND capture_truncated=0",params![task,id,label],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(Stale)?;
    if received != body.encode_utf16().count() as i64
        || check["log"] != project_check_record::tail(&body, 65536)
    {
        return Err(Stale);
    }
    Ok(SelectedCheck {
        app_raw,
        task_raw: raw,
        task: t,
        root: p["root"].as_str().ok_or(Stale)?.to_owned(),
    })
}

mod wal {
    include!("closed_project_check_wal.rs");
}

pub(super) fn recover(
    roots: &OrdinarySourceRoots,
    project: &str,
    task: &str,
    deadline: Instant,
) -> Result<bool> {
    let sample = || {
        read_closed_db(roots, deadline, |db| {
            let marker:Option<String>=db.query_row("SELECT json_extract(t.json,'$.check.nativeCheckOwner') FROM tasks t JOIN app a ON a.id=1 WHERE t.id=?2 AND json_extract(t.json,'$.projectId')=?1 AND json_extract(a.json,'$.activeProject.id')=?1 AND json_extract(a.json,'$.task.id')=?2 AND json_extract(t.json,'$.check.status')='running' AND length(CAST(t.json AS BLOB))<=?3",params![project,task,MEMBERS_LIMIT],|r|r.get(0)).optional()?.flatten();
            Ok(marker)
        })
    };
    let (file, stamp, epoch, raw) = match sample() {
        Err(Unsupported) => {
            wal::checkpoint(roots, project, task, deadline)?;
            sample()?
        }
        other => other?,
    };
    let Some(raw) = raw else { return Ok(false) };
    if raw.len() > 8192 {
        return Err(Unsupported);
    }
    let marker = json_value(&raw)?;
    let (id, _, pid, started) = validated_owner(&marker, project, task)?;
    if !crate::process::check_host_has_exited(pid, started).map_err(|_| Unsupported)? {
        return Ok(false);
    }
    let _exclusive = exec_turn::offline_slot(roots)?;
    commit_closed(
        roots,
        file,
        &stamp,
        epoch,
        deadline,
        |db| {
            let source = selected_check(db, project, task)?;
            let mut t = source.task;
            if t["check"]["nativeCheckOwner"] != marker {
                return Err(Stale);
            }
            if db.execute("UPDATE captured_outputs SET status='interrupted' WHERE task_id=?1 AND id=?2 AND status='running'",params![task,id])?!=1{return Err(Stale);}
            t["check"]
                .as_object_mut()
                .ok_or(Stale)?
                .remove("nativeCheckOwner");
            t["check"]["nativeInterruption"] = marker.clone();
            t["check"]["status"] = json!("cancelled");
            t["check"]["endedAt"] = db
                .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
                    r.get::<_, String>(0)
                })?
                .into();
            if t["validationRun"]["status"] == "running" {
                t["validationRun"]["status"] = json!("cancelled");
            }
            // Only the original active check and validation projection change. Other
            // drafts, task timestamps, app errors and committed WAL rows stay intact.
            let task_json = t.to_string();
            if db.execute(
                "UPDATE tasks SET json=? WHERE id=? AND json=?",
                params![task_json, task, source.task_raw],
            )? != 1
                || db.execute(
                    "UPDATE app SET json=json_set(json,'$.task',json(?1)) WHERE id=1 AND json=?2",
                    params![task_json, source.app_raw],
                )? != 1
            {
                return Err(Stale);
            }
            Ok(())
        },
        || no_pending_session_open(roots),
    )?;
    Ok(true)
}

fn validated_owner<'a>(
    marker: &'a Value,
    project: &str,
    task: &str,
) -> Result<(&'a str, &'a str, u32, u64)> {
    let id = marker["checkId"]
        .as_str()
        .filter(|id| id.len() == 36)
        .ok_or(Stale)?;
    let rev = marker["revision"]
        .as_str()
        .filter(|r| r.len() == 64 && r.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or(Stale)?;
    let pid = marker["pid"]
        .as_u64()
        .and_then(|p| u32::try_from(p).ok())
        .ok_or(Stale)?;
    let started = marker["created"]
        .as_str()
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or(Stale)?;
    if marker
        != &json!({"version":1,"owner":"musebench-gpui-project-check","projectId":project,"taskId":task,"checkId":id,"revision":rev,"pid":pid,"created":started.to_string()})
    {
        return Err(Stale);
    }
    if pid == 0 || started == 0 {
        return Err(Stale);
    }
    Ok((id, rev, pid, started))
}

pub(in super::super) fn recovered_direct_check(db: &Connection, t: &Value) -> bool {
    let check = &t["check"];
    let proof = &check["nativeInterruption"];
    if !proof.is_object()
        || proof["checkId"] != check["id"]
        || proof["revision"] != check["revision"]
        || !check["cleanupConfirmed"].is_null()
        || !check["exitCode"].is_null()
        || !check["nativeCheckOwner"].is_null()
        || !(check["status"] == "cancelled"
            || check["status"] == "stale" && t["revision"] != check["revision"])
    {
        return false;
    }
    let Some((id, task)) = check["id"]
        .as_str()
        .filter(|s| valid_id(s))
        .zip(t["id"].as_str().filter(|s| valid_id(s)))
    else {
        return false;
    };
    let Some(project) = t["projectId"].as_str() else {
        return false;
    };
    if validated_owner(proof, project, task).is_err() || check["endedAt"].as_str().is_none() {
        return false;
    }
    let Some(command) = check["command"]
        .as_str()
        .filter(|s| s.starts_with("Direct Node ("))
    else {
        return false;
    };
    let label = String::from_utf16_lossy(&command.encode_utf16().take(200).collect::<Vec<_>>());
    // Recovery proved the prior host had exited before saving this marker. Original
    // retention may subsequently expire the captured text while keeping its row.
    db.query_row("SELECT EXISTS(SELECT 1 FROM captured_outputs WHERE task_id=?1 AND id=?2 AND label=?3 AND (status='interrupted' OR status='expired' AND body='') AND source_truncated=0 AND capture_truncated=0)",params![task,id,label],|r|r.get(0)).unwrap_or(false)
}
