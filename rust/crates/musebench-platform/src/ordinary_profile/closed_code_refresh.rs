use super::*;

/// A review of the app-level controller message only. Runtime, check and
/// delivery outcomes have their own recovery actions and cannot be dismissed here.
pub struct SavedControllerError {
    roots: OrdinarySourceRoots,
    workspace: OrdinaryModelWorkspace,
    project: String,
    task: Option<String>,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    app: [u8; 32],
    message: String,
}

pub struct SavedErrorDismissal {
    before: Arc<SavedControllerError>,
    stamp: DatabaseStamp,
    epoch: u64,
    app: [u8; 32],
}

impl SavedErrorDismissal {
    /// Advance only a draft bound to the exact database revision we edited.
    /// The editor keeps its current input, selection, attachments and notices.
    pub fn update_composer(self, composer: &mut OrdinarySavedComposer) {
        let old = &self.before;
        if !composer.poisoned
            && old.project == composer.project
            && old.task.as_deref() == Some(composer.task.as_str())
            && old.file == composer.file
            && old.stamp == composer.stamp
            && old.epoch == composer.epoch
            && old.app == composer.basis.app
        {
            composer.stamp = self.stamp;
            composer.epoch = self.epoch;
            composer.basis.app = self.app;
        }
    }
}

fn error_owner(db: &Connection, project: &str, task: Option<&str>) -> Result<(String, Value)> {
    let (raw, app) = navigation_owner(db, Some(project), task, true, &[])?;
    if !ledger_idle(db)?
        || app["task"].is_null() != task.is_none()
        || task.is_some_and(|id| {
            app["task"]["projectId"] != project || app["tasks"].as_array().is_none_or(|rows| {
                let mut matches = rows.iter().filter(|row| row["id"] == id);
                matches.next().is_none_or(|row| row["projectId"] != project || row["archived"] == true)
                    || matches.next().is_some()
            })
        })
        || app["task"]["archived"] == true
        || app["task"]["goal"]["driver"]["armed"] == true
        || matches!(app["runtime"]["status"].as_str(), Some("uncertain" | "unknown" | "blocked"))
        || app["runtime"]["cleanup"] == "unknown"
    {
        return Err(Unsupported);
    }
    Ok((raw, app))
}

impl SavedControllerError {
    pub fn review(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<Option<Self>> {
        if !valid_id(project) || task.is_some_and(|id| !valid_id(id)) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        no_pending_session_open(&roots)?;
        let (file, stamp, epoch, (raw, app)) =
            read_closed_db(&roots, deadline, |db| error_owner(db, project, task))?;
        if app["error"].is_null() {
            return Ok(None);
        }
        let message = app["error"].as_str().filter(|s| {
            !s.trim().is_empty() && s.len() <= 4096 && !s.contains('\0')
        }).ok_or(Unsupported)?;
        let workspace = roots.hold_project_workspace(
            app["activeProject"]["root"].as_str().ok_or(Unsupported)?,
        )?;
        Ok(Some(Self {
            roots,
            workspace,
            project: project.to_owned(),
            task: task.map(str::to_owned),
            file,
            stamp,
            epoch,
            app: Sha256::digest(raw.as_bytes()).into(),
            message: message.to_owned(),
        }))
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn dismiss(self: Arc<Self>, deadline: Instant) -> Result<SavedErrorDismissal> {
        let verify = || -> Result<()> {
            no_pending_session_open(&self.roots)?;
            Ok(self.roots.check_project_workspace(&self.workspace)?)
        };
        verify()?;
        let (expected, epoch) = commit_closed(
            &self.roots, self.file, &self.stamp, self.epoch, deadline,
            |db| {
                let (raw, mut app) = error_owner(db, &self.project, self.task.as_deref())?;
                let digest: [u8; 32] = Sha256::digest(raw.as_bytes()).into();
                if digest != self.app || app["error"].as_str() != Some(self.message.as_str()) {
                    return Err(Stale);
                }
                // SQLite retains the original JSON values, including numbers that
                // cannot be round-tripped through a floating point representation.
                let after: String = db.query_row(
                    "SELECT json_replace(?1, '$.error', NULL)
                       WHERE 1=(SELECT count(*) FROM json_each(?1) WHERE key='error')",
                    [&raw], |row| row.get(0),
                )?;
                app["error"] = Value::Null;
                if after.len() > MEMBERS_LIMIT as usize || json_value(&after)? != app
                    || db.execute("UPDATE app SET json=?1 WHERE id=1 AND json=?2", params![after,raw])? != 1
                {
                    return Err(Stale);
                }
                Ok(after)
            },
            verify,
        )?;
        let (file, stamp, current, (actual, _)) = read_closed_db(&self.roots, deadline, |db| {
            error_owner(db, &self.project, self.task.as_deref())
        }).map_err(|_| Unknown)?;
        if self.file != file || current != epoch || actual != expected || verify().is_err() {
            return Err(Unknown);
        }
        Ok(SavedErrorDismissal {
            before: self,
            stamp,
            epoch,
            app: Sha256::digest(actual.as_bytes()).into(),
        })
    }
}

pub struct SavedCodeRefresh {
    roots: OrdinarySourceRoots,
    project: String,
    task: Option<String>,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    app: String,
    capture: source::SourceCapture,
}
pub struct SavedSourceChange {
    pub path: String,
    pub status: String,
    pub additions: usize,
    pub deletions: usize,
    pub binary: bool,
    pub approximate: bool,
    before_hash: Option<String>,
    after_hash: Option<String>,
}
pub struct SavedRefreshResult {
    roots: OrdinarySourceRoots,
    project: String,
    task: Option<String>,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    pub revision: String,
    pub changes: Vec<SavedSourceChange>,
    review_directory: Option<(u64, u64)>,
    review_baseline: Option<String>,
    pub scripts: usize,
    pub check_stale: bool,
}

impl SavedRefreshResult {
    /// In-memory identity only. No path from a note can become a filesystem target.
    pub fn review_note_identity(&self, index: usize) -> Option<((u64, u64), &str, Option<&str>, Option<&str>)> {
        let change = self.changes.get(index)?;
        let baseline = self.review_baseline.as_deref().filter(|v| !v.is_empty())?;
        let before = change.before_hash.as_deref();
        let after = change.after_hash.as_deref();
        if before.is_none() && after.is_none() { return None; }
        Some((self.review_directory?, baseline, before, after))
    }
}

impl SavedCodeRefresh {
    pub fn review(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<Self> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        no_pending_session_open(&roots)?;
        let (file, stamp, epoch, target) =
            read_closed_db(&roots, deadline, |db| refresh_target(db, project, task))?;
        let app = json_value(&target.app)?;
        if app["task"]["archived"] == true
            || app["task"]["goal"]["driver"]["armed"] == true
            || app["task"]["validationRun"]["status"] == "running"
            || matches!(
                app["task"]["check"]["status"].as_str(),
                Some("running" | "unknown")
            )
        {
            return Err(Unsupported);
        }
        let capture = source::SourceCapture::open_for_navigation(
            &roots,
            target.project["root"].as_str().ok_or(Unsupported)?,
            deadline,
            true,
        )?;
        Ok(Self {
            roots,
            project: project.into(),
            task: task.map(str::to_owned),
            file,
            stamp,
            epoch,
            app: target.app,
            capture,
        })
    }
    pub fn apply(self, deadline: Instant) -> Result<SavedRefreshResult> {
        let verify = || -> Result<()> {
            no_pending_session_open(&self.roots)?;
            self.capture.verify(&self.roots, deadline)
        };
        verify()?;
        let (expected, epoch) = commit_closed(
            &self.roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                let target = refresh_target(db, &self.project, self.task.as_deref())?;
                if target.app != self.app {
                    return Err(Stale);
                }
                let old = json_value(&target.app)?;
                if let Some(task) = self.task.as_deref() {
                    let mut t = old["task"].clone();
                    let changed = t["revision"] != self.capture.revision;
                    managed_setup::apply_snapshot(db, &mut t, &self.capture, deadline)?;
                    if changed && t["check"].is_object() {
                        t["check"]["status"] = json!("stale");
                    }
                    if t != old["task"] {
                        exec_turn::save_selected_check(db, &self.project, task, |current| {
                            if current != &old["task"] {
                                return Err(Stale);
                            }
                            *current = t;
                            Ok(())
                        })?;
                    }
                }
                let app: String =
                    db.query_row("SELECT json FROM app WHERE id=1", [], |r| r.get(0))?;
                let mut a = json_value(&app)?;
                // On a cold original profile the saved selection and the project catalogue
                // are distinct objects. refreshScripts updates the selected object only.
                // The ordinary bound refresh intentionally leaves remote and branch metadata alone.
                if a["activeProject"]["scripts"] != self.capture.scripts || !a["error"].is_null() {
                    a["activeProject"]["scripts"] = self.capture.scripts.clone();
                    a["error"] = Value::Null;
                    let after = a.to_string();
                    if after.len() > MEMBERS_LIMIT as usize
                        || db.execute(
                            "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
                            params![after, app],
                        )? != 1
                    {
                        return Err(Stale);
                    }
                    return Ok(after);
                }
                Ok(app)
            },
            verify,
        )?;
        let (file, stamp, current, actual) = read_closed_db(&self.roots, deadline, |db| {
            Ok(refresh_target(db, &self.project, self.task.as_deref())?.app)
        })
        .map_err(|_| Unknown)?;
        if file != self.file || epoch != current || expected != actual || verify().is_err() {
            return Err(Unknown);
        }
        let a = json_value(&actual)?;
        let changes = a["task"]["changes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                Ok(SavedSourceChange {
                    binary: c["binary"].as_bool().ok_or(Unsupported)?,
                    approximate: c["approximate"] == true,
                    before_hash: c["beforeHash"].as_str().map(str::to_owned),
                    after_hash: c["afterHash"].as_str().map(str::to_owned),
                    path: c["path"].as_str().ok_or(Unsupported)?.into(),
                    status: c["status"].as_str().ok_or(Unsupported)?.into(),
                    additions: c["additions"].as_u64().ok_or(Unsupported)? as usize,
                    deletions: c["deletions"].as_u64().ok_or(Unsupported)? as usize,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let review_directory = self.capture.review_directory(&self.roots);
        Ok(SavedRefreshResult {
            review_directory,
            review_baseline: a["task"]["baselineRevision"].as_str().map(str::to_owned),
            roots: self.roots,
            project: self.project,
            task: self.task,
            file,
            stamp,
            epoch,
            revision: self.capture.revision.clone(),
            changes,
            scripts: self.capture.scripts.as_object().ok_or(Unsupported)?.len(),
            check_stale: a["task"]["check"]["status"] == "stale",
        })
    }
}

include!("closed_code_refresh_diff.rs");
include!("closed_guided_review_recovery.rs");
