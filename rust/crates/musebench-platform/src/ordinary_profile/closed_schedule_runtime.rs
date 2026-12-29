use super::occurrence::{current_row, iso, millis, update};
use super::*;
use crate::process::{OrdinaryWorker, SavedScheduleProcess, SavedTurnError};
use crate::windows_services::VerifiedMuseExecutable;
use std::sync::{
    atomic::{AtomicBool, AtomicU64},
    Mutex,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedScheduleStatus {
    Waiting,
    Skipped,
    Completed,
    Failed,
    Stopped,
    TimedOut,
    Paused,
    Uncertain,
}

struct ProfileSlot {
    profile: Arc<OrdinaryProfile>,
    released: AtomicBool,
}
impl ProfileSlot {
    fn release(&self) {
        if !self.released.swap(true, Ordering::AcqRel) {
            self.profile
                .schedule_runtime_in_use
                .store(false, Ordering::Release);
        }
    }
}
impl Drop for ProfileSlot {
    fn drop(&mut self) {
        self.release();
    }
}

/// The grant belongs to this profile lock, this exact saved row revision, and
/// the image the user selected. No enabled row starts on ordinary profile open.
pub struct SavedScheduleRuntime {
    page: Arc<OrdinarySavedSchedules>,
    index: usize,
    authority: SavedScheduleProcess,
    revision: AtomicU64,
    slot: ProfileSlot,
    operation: Mutex<()>,
    paused: Arc<AtomicBool>,
    cancel: AtomicBool,
    active: Mutex<Option<String>>,
}
impl OrdinarySavedSchedules {
    pub fn armable(&self, index: usize) -> bool {
        self.rows.get(index).is_some_and(|r| {
            !r.template
                && !r.interrupted
                && !r.spec.full_access
                && r.spec.run_options.approval == "ask"
                && r.attempts < u64::from(r.max_runs)
                && r.next_millis.is_some_and(|due| {
                    r.enabled
                        || r.interval_minutes > 0
                        || std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .is_ok_and(|now| i128::from(due) > now.as_millis() as i128)
                })
        })
    }
    pub fn arm(
        self: &Arc<Self>,
        index: usize,
        image: Arc<VerifiedMuseExecutable>,
        selection_id: &str,
        deadline: Instant,
    ) -> Result<Arc<SavedScheduleRuntime>> {
        self.arm_with_readiness_failure(index, image, selection_id, deadline, |_| {})
    }

    /// Reports a fixed stage only when an actual readiness probe fails.
    /// The existing arming result, authority and durable dispatch rules remain
    /// the sole source of truth for whether the schedule has been enabled.
    pub fn arm_with_readiness_failure(
        self: &Arc<Self>,
        index: usize,
        image: Arc<VerifiedMuseExecutable>,
        selection_id: &str,
        deadline: Instant,
        readiness_failed: impl FnMut(&'static str),
    ) -> Result<Arc<SavedScheduleRuntime>> {
        self.arm_with_readiness_progress(index, image, selection_id, deadline, readiness_failed, |_| {})
    }

    pub fn arm_with_readiness_progress(
        self: &Arc<Self>,
        index: usize,
        image: Arc<VerifiedMuseExecutable>,
        selection_id: &str,
        deadline: Instant,
        readiness_failed: impl FnMut(&'static str),
        progress: impl FnMut(&'static str),
    ) -> Result<Arc<SavedScheduleRuntime>> {
        if !self.armable(index) {
            return Err(Unsupported);
        }
        let row = &self.rows[index];
        self.roots
            .profile
            .schedule_runtime_in_use
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Stale)?;
        let slot = ProfileSlot {
            profile: self.roots.profile.clone(),
            released: AtomicBool::new(false),
        };
        let authority = SavedScheduleProcess::acquire(
            self.roots.profile.clone(),
            &row.id,
            &self.project,
            &self.root,
            &row.spec,
            image,
            selection_id,
            deadline,
            readiness_failed,
            progress,
        )
        .map_err(|err| match err {
            SavedTurnError::Unconfirmed => Unknown,
            SavedTurnError::Stale => Stale,
            SavedTurnError::Invalid => Unsupported,
        })?;
        let ((revision, expected), _) = commit_closed(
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
                let (raw, mut v) = current_row(self, index, db)?;
                if row.digest != <[u8; 32]>::from(Sha256::digest(raw.as_bytes()))
                    || !v["active"].is_null()
                {
                    return Err(Stale);
                }
                let previous = counter(&v, "revision")?;
                // Resuming an already-enabled original schedule only binds the local
                // process grant. Its pending occurrence still belongs to the scheduler.
                if v["enabled"] == true {
                    return Ok((previous, raw));
                }
                let revision = previous.checked_add(1).ok_or(Unsupported)?;
                let due = millis(db, v["nextAt"].as_str().ok_or(Unsupported)?)?;
                let now = millis(db, "now")?;
                if due <= now {
                    if row.interval_minutes == 0 {
                        return Err(Unsupported);
                    }
                    advance(db, &mut v, due, now, row.interval_minutes)?;
                }
                v["revision"] = json!(revision);
                v["enabled"] = json!(true);
                v["reason"] = Value::Null;
                Ok((revision, update(db, &row.id, &raw, &v)?))
            },
            || {
                if authority.valid() {
                    Ok(())
                } else {
                    Err(Stale)
                }
            },
        )?;
        verify_post(self, index, deadline, &expected)?;
        Ok(Arc::new(SavedScheduleRuntime {
            page: self.clone(),
            index,
            authority,
            revision: AtomicU64::new(revision),
            slot,
            operation: Mutex::new(()),
            paused: Arc::new(AtomicBool::new(false)),
            cancel: AtomicBool::new(false),
            active: Mutex::new(None),
        }))
    }
}

fn counter(v: &Value, key: &str) -> Result<u64> {
    v[key]
        .as_u64()
        .filter(|n| *n < 9_007_199_254_740_991)
        .ok_or(Unsupported)
}
fn advance(db: &Connection, v: &mut Value, due: i64, now: i64, interval: u32) -> Result<()> {
    if interval == 0 {
        v["nextAt"] = Value::Null;
        v["enabled"] = json!(false);
        return Ok(());
    }
    let step = i64::from(interval) * 60000;
    let next = due
        .checked_add(
            (now.saturating_sub(due).max(0) / step + 1)
                .checked_mul(step)
                .ok_or(Unsupported)?,
        )
        .ok_or(Unsupported)?;
    v["nextAt"] = json!(iso(db, next)?);
    Ok(())
}
fn append(v: &mut Value, run: Value) -> Result<()> {
    let n = counter(v, "outcomes")? + 1;
    let list = v["history"].as_array_mut().ok_or(Unsupported)?;
    list.insert(0, run);
    list.truncate(30);
    v["outcomes"] = json!(n);
    v["historyTruncated"] = json!(n > 30);
    Ok(())
}
fn verify_post(
    page: &OrdinarySavedSchedules,
    index: usize,
    deadline: Instant,
    expected: &str,
) -> Result<()> {
    let (file, _, _, actual) = read_closed_db(&page.roots, deadline, |db| {
        current_row(page, index, db).map(|r| r.0)
    })
    .map_err(|_| Unknown)?;
    if file != page.file || actual != expected {
        Err(Unknown)
    } else {
        Ok(())
    }
}
fn available(db: &Connection, roots: &OrdinarySourceRoots) -> Result<bool> {
    Ok(super::super::navigation::no_pending_session_open(roots).is_ok() && super::super::navigation::ledger_idle(db)?
       && db.query_row("SELECT COALESCE(json_extract(json,'$.busy')=0 AND json_extract(json,'$.preview.status')='stopped'
        AND json_extract(json,'$.runtime.permissionVerified') IS NOT 1 AND json_extract(json,'$.runtime.pending') IS NULL
        AND json_extract(json,'$.runtime.sessionId') IS NULL AND coalesce(json_extract(json,'$.runtime.cleanup'),'') NOT IN ('pending','unconfirmed')
        AND coalesce(json_extract(json,'$.task.validationRun.status'),'')<>'running'
        AND NOT EXISTS (SELECT 1 FROM json_each(app.json,'$.tasks') t WHERE json_extract(t.value,'$.runtimeBusy')=1),0)
        FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=?1",[MEMBERS_LIMIT],|r|r.get::<_,bool>(0))?)
}
enum Decision {
    Status(SavedScheduleStatus),
    Claim(SavedScheduleOccurrence),
}

impl SavedScheduleRuntime {
    pub fn id(&self) -> &str {
        &self.page.rows[self.index].id
    }
    pub fn title(&self) -> &str {
        &self.page.rows[self.index].title
    }
    pub fn finished(&self) -> bool {
        self.slot.released.load(Ordering::Acquire)
    }
    fn finish_authority(&self) {
        self.paused.store(true, Ordering::Release);
        self.authority.disable();
        self.slot.release();
    }
    pub fn running(&self) -> bool {
        self.active.lock().map_or(true, |guard| guard.is_some())
    }
    pub fn current_run(&self) -> Option<String> {
        self.active.lock().ok()?.clone()
    }
    pub fn stop_run(&self, expected: &str) -> bool {
        let Ok(guard) = self.active.lock() else {
            return false;
        };
        if guard.as_deref() != Some(expected) {
            return false;
        }
        self.cancel.store(true, Ordering::Release);
        true
    }
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    /// Fence future admission before requesting cancellation of the active run.
    /// Call `pause` afterwards to persist and verify the paused state.
    pub fn stop_and_fence(&self) {
        self.paused.store(true, Ordering::Release);
        self.cancel.store(true, Ordering::Release);
    }
    fn checked(&self, db: &Connection) -> Result<(String, Value)> {
        let pair = current_row(&self.page, self.index, db)?;
        if counter(&pair.1, "revision")? != self.revision.load(Ordering::Acquire) {
            return Err(Stale);
        }
        Ok(pair)
    }
    fn mutate<T>(&self, f: impl FnOnce(&Connection, &mut Value) -> Result<T>) -> Result<T> {
        let deadline = Instant::now() + Duration::from_secs(8);
        let (file, stamp, epoch, ()) = read_closed_db(&self.page.roots, deadline, |_| Ok(()))?;
        if file != self.page.file {
            return Err(Stale);
        }
        let ((result, expected), _) = commit_closed(
            &self.page.roots,
            file,
            &stamp,
            epoch,
            deadline,
            |db| {
                let (raw, mut v) = self.checked(db)?;
                let output = f(db, &mut v)?;
                let expected = update(db, self.id(), &raw, &v)?;
                Ok((output, expected))
            },
            || {
                self.page
                    .roots
                    .check_project_workspace(&self.page.workspace)
                    .map_err(Into::into)
            },
        )?;
        verify_post(&self.page, self.index, deadline, &expected)?;
        Ok(result)
    }
    /// Stop future admission before waiting for this occurrence's write epoch.
    /// Its already admitted chat and cleanup can finish with their original fence.
    pub fn pause(&self) -> Result<()> {
        self.paused.store(true, Ordering::Release);
        let _owner = self.operation.lock().map_err(|_| Unknown)?;
        if self.slot.released.load(Ordering::Acquire) {
            return Ok(());
        }
        self.authority.disable();
        let revision = self.mutate(|_, v| {
            let current = counter(v, "revision")?;
            if v["enabled"] == false && !v["reason"].is_null() {
                return Ok(current);
            }
            v["enabled"] = json!(false);
            v["reason"] = json!("Paused. A current run continues until stopped.");
            v["revision"] = json!(current + 1);
            Ok(current + 1)
        })?;
        self.revision.store(revision, Ordering::Release);
        self.slot.release();
        Ok(())
    }
    fn claim_due(&self, db: &Connection, row: &mut Value) -> Result<Decision> {
        if self.cancel.load(Ordering::Acquire)
            || self.paused.load(Ordering::Acquire)
            || !self.authority.valid()
            || !row["active"].is_null()
            || row["enabled"] != true
        {
            return Err(Stale);
        }
        let spec = &self.page.rows[self.index].spec;
        let now = millis(db, "now")?;
        let due_at = row["nextAt"].as_str().ok_or(Unsupported)?.to_owned();
        let due = millis(db, &due_at)?;
        if due > now {
            return Err(Stale);
        }
        let timestamp = iso(db, now)?;
        let reason = if now - due > 60_000 {
            Some("Missed while the app or computer was unavailable.")
        } else if !available(db, &self.page.roots)? {
            Some("Another task, check or pending command is using this workspace.")
        } else {
            None
        };
        let run_id = journal::uuid(db)?;
        if let Some(reason) = reason {
            let run = json!({"id": run_id, "taskId": null, "status": "skipped", "dueAt": due_at,
                "startedAt": null, "endedAt": timestamp, "reason": reason});
            append(row, run)?;
            advance(db, row, due, now, spec.interval_minutes)?;
            return Ok(Decision::Status(SavedScheduleStatus::Skipped));
        }
        let attempts = counter(row, "attempts")?;
        if attempts >= u64::from(spec.max_runs) {
            row["enabled"] = json!(false);
            row["reason"] = json!("Attempt limit reached.");
            return Ok(Decision::Status(SavedScheduleStatus::Paused));
        }
        let minutes = match spec.run_options.budget.as_str() {
            "standard" => 3,
            "extended" => 15,
            "deep" => 45,
            _ => return Err(Unsupported),
        };
        let deadline_ms = now + minutes * 60_000;
        row["active"] = json!({"id": run_id, "taskId": null, "status": "starting", "dueAt": due_at,
            "startedAt": timestamp, "endedAt": null, "reason": null, "deadlineAt": deadline_ms, "spec": spec});
        row["attempts"] = json!(attempts + 1);
        advance(db, row, due, now, spec.interval_minutes)?;
        if attempts + 1 >= u64::from(spec.max_runs) {
            row["enabled"] = json!(false);
        }
        let next = if row["enabled"] == true {
            row["nextAt"].as_str().map(|s| millis(db, s)).transpose()?
        } else {
            None
        };
        let overlaps = Arc::new(super::occurrence::Overlaps::new(
            next,
            spec.interval_minutes,
            self.paused.clone(),
        ));
        Ok(Decision::Claim(SavedScheduleOccurrence {
            overlaps,
            page: self.page.clone(),
            index: self.index,
            run: run_id,
            due: due_at,
            deadline_ms,
        }))
    }
    fn settle(
        &self,
        db: &Connection,
        row: &mut Value,
        occurrence: &SavedScheduleOccurrence,
        result: &std::result::Result<crate::ordinary_profile::SavedExecResult, SavedTurnError>,
    ) -> Result<SavedScheduleStatus> {
        let mut run = row["active"].clone();
        if run["id"] != occurrence.run
            || run["dueAt"] != occurrence.due
            || run["spec"] != row["spec"]
            || run["deadlineAt"] != occurrence.deadline_ms
        {
            return Err(Stale);
        }
        let now = millis(db, "now")?;
        let (status, reason) = match result {
            Ok(r) if r.cleanup_confirmed && r.result == "completed" && r.acceptance == "accepted" => ("completed", None),
            Ok(r) if r.cleanup_confirmed && r.result == "cancelled" && r.acceptance == "accepted" => {
                if now >= occurrence.deadline_ms { ("timed-out", Some("Scheduled run reached its deadline.")) }
                else { ("stopped", Some("Scheduled run stopped.")) }
            }
            Ok(r) if r.cleanup_confirmed && matches!(r.result.as_str(), "failed" | "rejected") =>
                ("failed", Some("The scheduled run failed.")),
            Err(SavedTurnError::Invalid | SavedTurnError::Stale) if run["taskId"].is_null() =>
                ("failed", Some("The scheduled run could not start.")),
            _ => ("uncertain", Some("The scheduled outcome could not be confirmed. Review it before enabling future work.")),
        };
        run.as_object_mut().ok_or(Unsupported)?.remove("spec");
        run["status"] = json!(status);
        run["endedAt"] = json!(iso(db, now)?);
        run["reason"] = json!(reason);
        for (due, observed) in occurrence.overlaps.observations()? {
            let next_at = iso(db, due)?;
            if row["nextAt"] != next_at || row["enabled"] != true {
                return Err(Stale);
            }
            append(
                row,
                json!({"id": journal::uuid(db)?, "taskId":null, "status":"skipped", "dueAt":next_at,
                "startedAt":null,"endedAt":iso(db,observed)?,"reason":"Previous scheduled run is still active."}),
            )?;
            advance(db, row, due, observed, occurrence.spec().interval_minutes)?;
        }
        append(row, run)?;
        row["active"] = Value::Null;
        if status != "completed" {
            row["enabled"] = json!(false);
            row["reason"] = json!(reason);
        } else if counter(row, "attempts")? >= u64::from(occurrence.spec().max_runs) {
            row["reason"] = json!("Attempt limit reached.");
        }
        Ok(match status {
            "completed" => SavedScheduleStatus::Completed,
            "failed" => SavedScheduleStatus::Failed,
            "stopped" => SavedScheduleStatus::Stopped,
            "timed-out" => SavedScheduleStatus::TimedOut,
            _ => SavedScheduleStatus::Uncertain,
        })
    }
    pub fn tick(&self) -> Result<SavedScheduleStatus> {
        let _owner = match self.operation.try_lock() {
            Ok(lock) => lock,
            Err(std::sync::TryLockError::WouldBlock) => return Ok(SavedScheduleStatus::Waiting),
            Err(_) => return Err(Unknown),
        };
        if self.paused.load(Ordering::Acquire) {
            return Ok(SavedScheduleStatus::Paused);
        }
        if self.cancel.load(Ordering::Acquire) {
            return Err(Stale);
        }
        if !self.authority.valid() {
            self.paused.store(true, Ordering::Release);
            return Err(Stale);
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        let (file, _, _, status) = read_closed_db(&self.page.roots, deadline, |db| {
            let (_, v) = self.checked(db)?;
            if !v["active"].is_null() {
                return Ok(Some(SavedScheduleStatus::Uncertain));
            }
            if v["enabled"] != true {
                return Ok(Some(SavedScheduleStatus::Paused));
            }
            let due = millis(db, v["nextAt"].as_str().ok_or(Unsupported)?)?;
            Ok((due > millis(db, "now")?).then_some(SavedScheduleStatus::Waiting))
        })?;
        if file != self.page.file {
            return Err(Stale);
        }
        if let Some(status) = status {
            if status == SavedScheduleStatus::Paused {
                self.finish_authority();
            }
            return Ok(status);
        }
        let (decision, enabled) = self.mutate(|db, row| {
            let decision = self.claim_due(db, row)?;
            Ok((decision, row["enabled"] == true))
        })?;
        let occurrence = match decision {
            Decision::Status(s) => {
                if !enabled {
                    self.finish_authority();
                }
                return Ok(s);
            }
            Decision::Claim(v) => v,
        };
        struct Active<'a> {
            owner: &'a SavedScheduleRuntime,
            completed: bool,
        }
        impl Drop for Active<'_> {
            fn drop(&mut self) {
                if let Ok(mut id) = self.owner.active.lock() {
                    *id = None;
                    if self.completed {
                        self.owner.cancel.store(false, Ordering::Release);
                    }
                }
            }
        }
        *self.active.lock().map_err(|_| Unknown)? = Some(occurrence.run.clone());
        let mut active = Active {
            owner: self,
            completed: false,
        };
        let result = OrdinaryWorker::run_scheduled_chat(&occurrence, &self.authority, &self.cancel);
        let (status, enabled) = self
            .mutate(|db, row| {
                let status = self.settle(db, row, &occurrence, &result)?;
                Ok((status, row["enabled"] == true))
            })
            .map_err(|_| Unknown)?;
        active.completed = status == SavedScheduleStatus::Completed;
        if !enabled {
            self.finish_authority();
        }
        Ok(status)
    }
}
