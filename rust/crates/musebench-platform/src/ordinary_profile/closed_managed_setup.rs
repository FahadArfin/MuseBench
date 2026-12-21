use super::*;
use crate::process::{GoalCheckStatus, GoalValidationReview, ManagedTerminalInput};
use crate::windows_services::VerifiedGoalNode;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub struct SavedWorktreeSetup {
    profile: Arc<OrdinaryProfile>,
    project: String,
    task: Option<String>,
    record: Value,
    head: String,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    title: String,
    revision: String,
    declared: GoalValidationReview,
    names: Vec<String>,
    location: String,
    scope: RunScope,
}
enum RunScope {
    Setup,
    Single,
    Validation,
    Named(NamedAuthority),
}
struct NamedAuthority {
    details: Value,
    _folders: Vec<File>,
    verify: Box<dyn Fn(Instant) -> bool + Send + Sync>,
}
struct CommandRoot {
    workspace: OrdinaryModelWorkspace,
    link: Option<managed_checkout::ManagedCheckout>,
}
impl CommandRoot {
    fn verify(&self, roots: &OrdinarySourceRoots) -> Result<()> {
        roots.check_project_workspace(&self.workspace)?;
        if let Some(link) = &self.link {
            link.verify(roots)?;
        }
        Ok(())
    }
}
pub struct SavedWorktreeSetupResult {
    pub task_id: String,
    pub check_id: String,
    pub status: String,
    pub log: String,
}

fn check_journal_status(status: GoalCheckStatus, code: Option<u32>, interactive: bool) -> (&'static str, &'static str) {
    match status {
        GoalCheckStatus::Passed if interactive => ("stale", "rootExit"),
        GoalCheckStatus::Passed => ("passed", "rootExit"),
        GoalCheckStatus::Failed => ("failed", "rootExit"),
        GoalCheckStatus::Stale => ("stale", if code.is_some() { "rootExit" } else { "stop" }),
        GoalCheckStatus::Stopped => ("cancelled", "stop"),
        GoalCheckStatus::TimedOut => ("failed", "stop"),
    }
}
fn interactive_check_note(refused: bool, status: GoalCheckStatus) -> &'static str {
    if refused {
        "Console command was not started because cleanup capacity or its worker was unavailable. No process was created for this attempt."
    } else if status == GoalCheckStatus::TimedOut {
        "Interactive command timed out. Input and output were not saved."
    } else {
        "Interactive command. Input and output were not saved. Run without input for validation."
    }
}
impl SavedWorktreeSetup {
    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        choice: &SavedWorktreeChoice,
        script: &str,
        node: Arc<VerifiedGoalNode>,
        selection: &str,
        deadline: Instant,
    ) -> Result<Self> {
        if !choice.selected_checkout() || choice.archived() || choice.incomplete() {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile.clone())?;
        let (file, stamp, epoch, p) = read_closed_db(&roots, deadline, |db| {
            initial(&roots, db, project, task, choice.original())
        })?;
        if !choice.matches_selection(project, task, file, &stamp, epoch) {
            return Err(Stale);
        }
        let checkout = managed_checkout::ManagedCheckout::open(&roots, choice.path())?;
        if checkout.record() != choice.original() || checkout.head != choice.commit() {
            return Err(Stale);
        }
        let src =
            source::SourceCapture::open_for_navigation(&roots, choice.path(), deadline, true)?;
        if !src.scripts.get(script).is_some_and(Value::is_string) || p["scripts"] != src.scripts {
            return Err(Unsupported);
        }
        let declared = GoalValidationReview::capture_setup(
            profile.clone(),
            project,
            task,
            choice.id(),
            node,
            selection,
            script,
            deadline,
        )
        .map_err(|_| Unsupported)?;
        let title = format!("Set up {}", p["name"].as_str().ok_or(Unsupported)?);
        let review = Self {
            profile,
            project: project.into(),
            task: task.map(str::to_owned),
            record: choice.original().clone(),
            head: choice.commit().into(),
            file,
            stamp,
            epoch,
            title,
            revision: src.revision.clone(),
            declared,
            names: vec![script.into()],
            location: choice.path().into(),
            scope: RunScope::Setup,
        };
        let root = CommandRoot {
            workspace: roots.hold_project_workspace(choice.path())?,
            link: Some(checkout),
        };
        review.check(&roots, &root, deadline)?;
        Ok(review)
    }
    pub fn operation(&self) -> &'static str {
        match self.scope {
            RunScope::Setup => "worktree setup",
            RunScope::Single => "project check",
            RunScope::Validation => "validation profile",
            RunScope::Named(_) => "saved project action",
        }
    }
    pub fn timeout_seconds(&self) -> u64 {
        if let RunScope::Named(a) = &self.scope {
            a.details["timeoutSeconds"].as_u64().unwrap_or(60)
        } else {
            60
        }
    }
    pub fn action_details(&self) -> Option<&Value> {
        if let RunScope::Named(a) = &self.scope {
            Some(&a.details)
        } else {
            None
        }
    }
    pub fn declaration(&self) -> &Value {
        self.declared.declaration()
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn branch(&self) -> &str {
        self.record["branch"].as_str().unwrap_or(&self.location)
    }
    pub fn creates_chat(&self) -> bool {
        self.task.is_none()
    }
    fn check(
        &self,
        roots: &OrdinarySourceRoots,
        checkout: &CommandRoot,
        deadline: Instant,
    ) -> Result<()> {
        self.check_at(roots,checkout,&self.stamp,self.epoch,deadline)
    }
    fn check_at(&self,roots:&OrdinarySourceRoots,checkout:&CommandRoot,stamp:&DatabaseStamp,epoch:u64,deadline:Instant)->Result<()>{
        let file = database_file(roots, 1)?;
        if Instant::now() >= deadline
            || file_identity(&file)? != self.file
            || &database_stamp(&file)? != stamp
            || roots.handles.code_write_epoch.load(Ordering::Acquire) != epoch
            || checkout
                .link
                .as_ref()
                .is_some_and(|link| link.record() != &self.record || link.head != self.head)
        {
            return Err(Stale);
        }
        no_pending_session_open(roots)?;
        checkout.verify(roots)
    }
    fn refresh(
        &mut self,
        roots: &OrdinarySourceRoots,
        task: &str,
        expected: Option<&str>,
        deadline: Instant,
    ) -> Result<()> {
        let (file, stamp, epoch, ()) = read_closed_db(roots, deadline, |db| {
            let current:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM app a JOIN tasks t ON t.id=?2 WHERE a.id=1 AND json_extract(a.json,'$.activeProject.id')=?1 AND json_extract(a.json,'$.task.id')=?2 AND json_extract(t.json,'$.projectId')=?1 AND json(json_extract(a.json,'$.task'))=json(t.json) AND (?3 IS NULL OR json_extract(t.json,'$.check.id')=?3))",
                params![self.project,task,expected],|r|r.get(0))?;
            if !current {
                return Err(Stale);
            }
            Ok(())
        })?;
        if file != self.file {
            return Err(Stale);
        }
        self.stamp = stamp;
        self.epoch = epoch;
        Ok(())
    }
    pub fn run(self, cancel: &AtomicBool, limit: Duration) -> Result<SavedWorktreeSetupResult> {
        self.run_observed(cancel, limit, |_, _, _| {})
    }
    /// Cumulative output from the reviewed Job only. Live updates follow successful
    /// capture writes. The last update of each step includes any unterminated line.
    pub fn run_observed(
        self,
        cancel: &AtomicBool,
        limit: Duration,
        observe: impl Fn(usize, &str, bool),
    ) -> Result<SavedWorktreeSetupResult> {
        self.run_owned(cancel, limit, None, observe)
    }

    pub fn supports_terminal_input(&self) -> bool {
        self.task.is_some() && self.names.len() == 1
            && matches!(&self.scope, RunScope::Single | RunScope::Named(_))
    }

    /// No validation sequences, setup scripts, or shared input across commands.
    pub fn run_interactive(
        self,
        cancel: &AtomicBool,
        limit: Duration,
        terminal: &ManagedTerminalInput,
        observe: impl Fn(usize, &str, bool),
    ) -> Result<SavedWorktreeSetupResult> {
        if !self.supports_terminal_input() || !terminal.claim() { return Err(Unsupported); }
        let result = self.run_owned(cancel, limit, Some(terminal), observe);
        terminal.finish();
        result
    }

    fn run_owned(
        mut self,
        cancel: &AtomicBool,
        limit: Duration,
        input: Option<&ManagedTerminalInput>,
        observe: impl Fn(usize, &str, bool),
    ) -> Result<SavedWorktreeSetupResult> {
        let check_budget = limit.min(Duration::from_secs(self.timeout_seconds().min(600)));
        if check_budget < Duration::from_millis(100) {
            return Err(Unsupported);
        }
        let until = || Instant::now() + Duration::from_secs(15);
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        let _exclusive = exec_turn::offline_slot(&roots)?;
        let location = self.location.clone();
        let checkout = CommandRoot {
            workspace: roots.hold_project_workspace(&location)?,
            link: if self.record.is_null() {
                None
            } else {
                Some(managed_checkout::ManagedCheckout::open(&roots, &location)?)
            },
        };
        if let RunScope::Named(a) = &self.scope {
            if !(a.verify)(until()) {
                return Err(Stale);
            }
        }
        self.check(&roots, &checkout, until())?;
        if cancel.load(Ordering::Acquire) {
            return Err(Stale);
        }
        self.declared.verify(until()).map_err(|_| Stale)?;
        let before = source::SourceCapture::open_for_navigation(&roots, &location, until(), true)?;
        if before.revision != self.revision {
            return Err(Stale);
        }
        let task = if let Some(id) = &self.task {
            id.clone()
        } else {
            let id = OrdinarySavedNavigation::apply_checked(
                self.profile.clone(),
                Some(&self.project),
                None,
                &self.project,
                Operation::Create(&self.title, ChatMode::Manual, None),
                Some((self.file, &self.stamp, self.epoch)),
                until(),
            )?
            .ok_or(Unknown)?;
            self.refresh(&roots, &id, None, until())
                .map_err(|_| Unknown)?;
            self.declared
                .bind_new_setup_task(&id, until())
                .map_err(|_| Unknown)?;
            self.task = Some(id.clone());
            id
        };
        drop(before);
        let mut last = None;
        for index in 0..self.names.len() {
            if cancel.load(Ordering::Acquire) && index > 0 {
                self.finish_sequence(&roots, &checkout, &task, "cancelled", until())?;
                if let Some(v) = last.as_mut() {
                    let v: &mut SavedWorktreeSetupResult = v;
                    v.status = "cancelled".into();
                }
                break;
            }
            let result = match self.run_one(
                &roots,
                &checkout,
                &location,
                &task,
                index,
                cancel,
                check_budget,
                input,
                &observe,
            ) {
                Ok(r) => r,
                Err(e) if index > 0 => {
                    self.finish_sequence(&roots, &checkout, &task, "failed", until())
                        .map_err(|_| Unknown)?;
                    return Err(e);
                }
                Err(e) => return Err(e),
            };
            let ended = result.status != "passed";
            last = Some(result);
            if ended {
                break;
            }
        }
        last.ok_or(Unsupported)
    }
    fn finish_sequence(
        &mut self,
        roots: &OrdinarySourceRoots,
        checkout: &CommandRoot,
        task: &str,
        status: &str,
        deadline: Instant,
    ) -> Result<()> {
        commit_closed(
            roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                exec_turn::save_selected_check(db, &self.project, task, |t| {
                    if !matches!(self.scope, RunScope::Validation)
                        || t["validationRun"]["status"] != "running"
                    {
                        return Err(Stale);
                    }
                    t["validationRun"]["status"] = json!(status);
                    Ok(())
                })
            },
            || checkout.verify(roots),
        )?;
        Ok(())
    }
    fn run_one(
        &mut self,
        roots: &OrdinarySourceRoots,
        checkout: &CommandRoot,
        location: &str,
        task: &str,
        index: usize,
        cancel: &AtomicBool,
        check_budget: Duration,
        input: Option<&ManagedTerminalInput>,
        observe: &dyn Fn(usize, &str, bool),
    ) -> Result<SavedWorktreeSetupResult> {
        let until = || Instant::now() + Duration::from_secs(15);
        self.check(roots, checkout, until())?;
        self.declared.verify(until()).map_err(|_| Stale)?;
        if let RunScope::Named(a) = &self.scope {
            if !(a.verify)(until()) {
                return Err(Stale);
            }
        }
        let before = source::SourceCapture::open_for_navigation(roots, location, until(), true)?;
        if before.revision != self.revision {
            return Err(Stale);
        }
        let command = self.declared.declaration()["scripts"][index]["command"]
            .as_str()
            .ok_or(Unsupported)?
            .to_owned();
        let (id, _) = commit_closed(
            roots,
            self.file,
            &self.stamp,
            self.epoch,
            until(),
            |db| {
                if index == 0 {
                    initial(roots, db, &self.project, Some(task), &self.record)?;
                }
                let id = journal::uuid(db)?;
                exec_turn::save_selected_check(db, &self.project, task, |t| {
                    if t["archived"] == true || !t["reviewContract"].is_null() {
                        return Err(Unsupported);
                    }
                    if matches!(self.scope, RunScope::Validation) {
                        if index == 0 {
                            t["validationRun"] = json!({"scripts":self.names,"revision":self.revision,"index":0,"status":"running"});
                        } else if t["validationRun"]["status"] != "running"
                            || t["validationRun"]["revision"] != self.revision
                            || t["validationRun"]["index"].as_u64() != Some((index - 1) as u64)
                        {
                            return Err(Stale);
                        }
                        t["validationRun"]["index"] = json!(index);
                    }
                    apply_snapshot(db, t, &before, until())?;
                    project_check_record::begin(
                        db,
                        t,
                        &id,
                        &self.names[index],
                        &command,
                        &self.revision,
                    )?;
                    t["check"]["nativeCheckOwner"]=check_capture::owner(&self.project,task,&id,&self.revision)?;
                    if let RunScope::Named(a) = &self.scope {
                        t["queuePaused"] = json!(true);
                        t["queueHold"] =
                            json!(t["promptQueue"].as_array().is_some_and(|q| !q.is_empty()));
                        t["check"]["action"] = a.details.clone();
                    }
                    Ok(())
                })?;
                Ok(id)
            },
            || {
                checkout.verify(roots)?;
                before.verify(roots, until())
            },
        )?;
        drop(before);
        self.refresh(roots, task, Some(&id), until())
            .map_err(|_| Unknown)?;
        let deadline = Instant::now() + check_budget;
        let capture=std::cell::RefCell::new(check_capture::Capture::new(self.stamp.clone(),self.epoch));
        let result = self.declared.run_script_observed(index,cancel,deadline,input,|| {
            let live=capture.borrow();
            self.check_at(roots,checkout,&live.stamp,live.epoch,deadline).is_ok()
                && match &self.scope { RunScope::Named(a)=>(a.verify)(deadline), _=>true }
        }, |bytes| {
            if input.is_some() {
                // A child may echo arbitrary parts of its input. Only send this
                // snapshot to the local filter, never to the saved output writer.
                observe(index, &String::from_utf8_lossy(bytes), false);
                return true;
            }
            let mut live = capture.borrow_mut();
            if live.publish(self, roots, checkout, task, &id, bytes, deadline).is_err() {
                return false;
            }
            observe(index, &live.body, false);
            true
        });
        let capture=capture.into_inner();
        self.stamp=capture.stamp;
        self.epoch=capture.epoch;
        // Keep the original check when a process or write outcome cannot be proved.
        // There is no automatic retry; only this command can settle its own ID.
        let console_admission_refused = matches!(&result, Ok(out) if out.console_admission_refused);
        let (mut status, code, log, captured, clean, reason) = match result {
            Ok(out) => {
                // Interactive success cannot stand in for an unattended check.
                let (status, reason) = check_journal_status(out.status, out.exit_code, input.is_some());
                let (log,captured)=if input.is_some() {
                    observe(index, &out.log, true);
                    let note = interactive_check_note(out.console_admission_refused, out.status);
                    (note.to_owned(), note.to_owned())
                } else if out.status==GoalCheckStatus::TimedOut {
                    let kind=if matches!(self.scope,RunScope::Named(_)){"Action"}else{"Check"};
                    let prefix=format!("{}\n[MuseBench] {kind} stopped after {} ms timeout.",out.log,check_budget.as_millis());
                    (format!("{prefix}\nProject command timed out."),format!("{prefix}\n[MuseBench] Project command timed out."))
                }else{(out.log.clone(),out.log)};
                (status,out.exit_code,log,captured,out.cleanup_confirmed,reason)
            }
            Err(error) => (
                "unknown",
                None,
                format!("{}\nThe project command did not produce a confirmed result. {error}.",capture.body),
                format!("{}\nThe project command did not produce a confirmed result. {error}.",capture.body),
                false,
                "unknown",
            ),
        };
        // Like the original cancelCheck, Stop settles the receipt against the
        // reviewed revision. A later refresh must still discover edits made
        // before cancellation and mark the displayed check stale.
        let after = if clean && status != "cancelled" {
            source::SourceCapture::open_for_navigation(roots, location, until(), true).ok()
        } else {
            None
        };
        if !clean {
            status = "unknown";
        } else if matches!(status, "passed" | "failed")
            && after.as_ref().is_none_or(|v| v.revision != self.revision)
        {
            status = "stale";
        }
        let result = SavedWorktreeSetupResult {
            task_id: task.into(),
            check_id: id.clone(),
            status: if console_admission_refused {
                "not started".into()
            } else if input.is_some() && status == "stale" && code == Some(0) {
                "completed interactively without validation credit".into()
            } else { status.into() },
            log: log.clone(),
        };
        commit_closed(
            roots,
            self.file,
            &self.stamp,
            self.epoch,
            until(),
            |db| {
                exec_turn::save_selected_check(db, &self.project, task, |t| {
                    if t["check"]["id"] != id || t["check"]["status"] != "running" {
                        return Err(Stale);
                    }
                    if let Some(snapshot) = &after {
                        apply_snapshot(db, t, snapshot, until())?;
                    }
                    project_check_record::end(db, t, &id, status, code, &log, &captured, clean, Some(reason))?;
                    if matches!(self.scope, RunScope::Validation)
                        && (status != "passed" || index + 1 == self.names.len())
                    {
                        t["validationRun"]["status"] = json!(status);
                    }
                    Ok(())
                })
            },
            || {
                checkout.verify(roots)?;
                if let Some(snapshot) = &after {
                    snapshot.verify(roots, until())?;
                }
                Ok(())
            },
        )
        .map_err(|_| Unknown)?;
        self.refresh(roots, task, Some(&id), until())
            .map_err(|_| Unknown)?;
        if input.is_none() { observe(index, &result.log, true); }
        Ok(result)
    }
}
fn initial(
    roots: &OrdinarySourceRoots,
    db: &Connection,
    project: &str,
    task: Option<&str>,
    record: &Value,
) -> Result<Value> {
    no_pending_session_open(roots)?;
    let target = refresh_target(db,project,task)?;
    let a = json_value(&target.app)?;
    if !(if record.is_null() {
        target.project["worktree"].is_null()
    } else {
        managed_checkout::registered_project(&target.project, record)
    }) || a["task"]["archived"] == true
        || !a["task"]["reviewContract"].is_null()
        || a["task"]["goal"]["driver"]["armed"] == true
        || a["task"]["validationRun"]["status"] == "running"
        || matches!(
            a["task"]["check"]["status"].as_str(),
            Some("running" | "unknown")
        )
    {
        return Err(Unsupported);
    }
    let unresolved:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE json_extract(json,'$.check.status') IN ('running','unknown') OR json_extract(json,'$.goal.driver.armed')=1)",[],|r|r.get(0))?;
    if unresolved {
        return Err(Unsupported);
    }
    Ok(a["activeProject"].clone())
}

pub(super) fn apply_snapshot(
    db: &Connection,
    t: &mut Value,
    src: &source::SourceCapture,
    deadline: Instant,
) -> Result<()> {
    let task = t["id"].as_str().ok_or(Stale)?;
    let (revision,raw):(String,String)=db.query_row("SELECT revision,json FROM baselines WHERE task_id=? AND length(CAST(json AS BLOB))<=2097152",[task],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(Unsupported)?;
    if t["baselineRevision"] != revision {
        return Err(Stale);
    }
    t["changes"] = snapshot_changes(
        &json_value(&raw)?,
        &revision,
        &src.files_json,
        &src.revision,
        deadline,
    )?;
    if t["revision"] != src.revision {
        t["revision"] = json!(src.revision);
        t["acceptedRevision"] = Value::Null;
        t["previewRevision"] = Value::Null;
    }
    Ok(())
}

mod check_capture {include!("closed_project_check_capture.rs");}
pub(super) use check_capture::recovered_direct_check;
mod project_checks {
    include!("closed_project_checks.rs");
}
pub use project_checks::SavedProjectChecks;

#[cfg(test)]
mod console_admission_tests {
    use super::*;
    #[test]
    fn refused_console_admission_settles_original_check_without_unknown() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE captured_outputs(task_id TEXT,id TEXT,status TEXT,body TEXT,received INTEGER);
            CREATE TABLE activity_inbox(id TEXT,task_id TEXT,kind TEXT,subject TEXT,event TEXT,created TEXT,seen TEXT);
            INSERT INTO captured_outputs VALUES('task','check','running','',0);").unwrap();
        let mut task = json!({"id":"task", "check":{"id":"check","status":"running","nativeCheckOwner":{}}, "checkReceipts":[]});
        let (status, reason) = check_journal_status(GoalCheckStatus::Stopped, None, true);
        let note = interactive_check_note(true, GoalCheckStatus::Stopped);
        project_check_record::end(&db, &mut task, "check", status, None, note, note, true, Some(reason)).unwrap();
        assert_eq!(task["check"]["status"], "cancelled");
        assert_eq!(task["check"]["cleanupConfirmed"], true);
        assert!(task["check"].get("nativeCheckOwner").is_none());
        assert!(task["check"]["log"].as_str().unwrap().contains("No process was created"));
        let saved: (String, String) = db.query_row("SELECT status,body FROM captured_outputs WHERE task_id='task' AND id='check'", [], |row| Ok((row.get(0)?,row.get(1)?))).unwrap();
        assert_eq!(saved.0, "cancelled");
        assert_eq!(saved.1, note);
    }
}
