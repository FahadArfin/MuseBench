//! One explicitly reviewed original direct-Node validation declaration.
//! This module never resolves commands through PATH or invokes a shell.
use super::GoalValidationFailure as Failure;
use super::{broker_bootstrap::muse_version_job::{run_goal_check, DirectNodeExit}, ProcessError};
use crate::ordinary_profile::{
    CliEnvironment, OrdinaryModelWorkspace, OrdinaryProfile, OrdinarySourceRoots,
};
use crate::windows_services::{HeldGoalInput, VerifiedGoalNode};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalCheckStatus {
    Passed,
    Failed,
    Stale,
    Stopped,
    TimedOut,
}
#[derive(Debug)]
pub struct GoalCheckOutcome {
    pub script: String,
    pub status: GoalCheckStatus,
    pub exit_code: Option<u32>,
    pub log: String,
    pub cleanup_confirmed: bool,
    /// The console attempt was refused before any process was created.
    pub console_admission_refused: bool,
}
struct Script {
    name: String,
    command: String,
    args: Vec<String>,
}
#[derive(PartialEq, Eq)]
struct Fingerprint {
    path: PathBuf,
    size: u64,
    hash: [u8; 32],
}
struct Inputs {
    fingerprints: Vec<Fingerprint>,
    _held: Vec<HeldGoalInput>,
    package: Value,
}

pub struct GoalValidationReview {
    roots: OrdinarySourceRoots,
    workspace: OrdinaryModelWorkspace,
    action_workspace: Option<OrdinaryModelWorkspace>,
    manifest_action: bool,
    environment: CliEnvironment,
    node: Arc<VerifiedGoalNode>,
    selection: String,
    project: String,
    task: Option<String>,
    selected: Value,
    setup: Option<String>,
    scripts: Vec<Script>,
    fingerprints: Vec<Fingerprint>,
    public: Value,
    active: AtomicBool,
    fenced: AtomicBool,
}

fn valid_name(s: &str) -> bool {
    s.len() <= 100 && script_key(s)
}
fn script_key(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && (b[0].is_ascii_alphanumeric() || b[0] == b'_')
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"_:.-".contains(c))
}
fn direct_script(command: &str) -> Option<Vec<String>> {
    if command.len() > 8192 {
        return None;
    }
    let rest = command.strip_prefix("node ")?;
    let words: Vec<_> = rest.split(' ').collect();
    let test = words.first() == Some(&"--test");
    let files = if test { &words[1..] } else { &words[..] };
    if files.is_empty() || !test && files.len() != 1 {
        return None;
    }
    for name in files {
        if matches!(*name, ".js" | ".mjs" | ".cjs")
            || name.starts_with(['-', '/'])
            || name.split('/').any(|p| p.is_empty() || p == "..")
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
            || !(name.ends_with(".js") || name.ends_with(".mjs") || name.ends_with(".cjs"))
        {
            return None;
        }
    }
    Some(words.into_iter().map(str::to_owned).collect())
}
fn inputs(
    root: &Path,
    folder: &Path,
    scripts: &[Script],
    optional_package: bool,
    deadline: Instant,
) -> Result<Inputs, ProcessError> {
    let mut held = Vec::new();
    let mut fingerprints = Vec::new();
    let package_path = root.join("package.json");
    let missing = matches!(std::fs::symlink_metadata(&package_path),Err(e) if e.kind()==std::io::ErrorKind::NotFound);
    let package = if optional_package && missing {
        json!({})
    } else {
        let mut pkg = HeldGoalInput::open(&package_path, 1024 * 1024, deadline)
            .map_err(|e| ProcessError::GoalValidation(Failure::Input(e)))?;
        let value = serde_json::from_slice(&pkg.read_all().map_err(|e| ProcessError::GoalValidation(Failure::Input(e)))?)
            .map_err(|_| ProcessError::GoalValidation(Failure::InvalidPackage))?;
        fingerprints.push(Fingerprint {
            path: PathBuf::from("package.json"),
            size: pkg.size,
            hash: pkg.digest,
        });
        held.push(pkg);
        value
    };
    let mut names = BTreeSet::new();
    for script in scripts {
        for file in script.args.iter().filter(|a| a.as_str() != "--test") {
            if !names.insert(file.clone()) {
                continue;
            }
            let path = PathBuf::from(file);
            let input = HeldGoalInput::open(&folder.join(&path), 16 * 1024 * 1024, deadline)
                .map_err(|e| ProcessError::GoalValidation(Failure::Input(e)))?;
            fingerprints.push(Fingerprint {
                path,
                size: input.size,
                hash: input.digest,
            });
            held.push(input);
        }
    }
    Ok(Inputs {
        fingerprints,
        _held: held,
        package,
    })
}
pub(super) fn package_scripts(package: &Value) -> Result<Value, ProcessError> {
    let source = match package.get("scripts") {
        None | Some(Value::Null) => return Ok(json!({})),
        Some(Value::Object(map)) => map,
        _ => return Err(ProcessError::GoalValidation(Failure::InvalidPackage)),
    };
    let mut map = serde_json::Map::new();
    for (name, value) in source {
        if script_key(name) && value.is_string() {
            map.insert(name.clone(), value.clone());
        }
    }
    Ok(Value::Object(map))
}
impl GoalValidationReview {
    pub(crate) fn valid_script_name(name: &str) -> bool {
        valid_name(name)
    }
    pub(crate) fn supports_setup(name: &str, command: &str) -> bool {
        valid_name(name) && direct_script(command).is_some()
    }
    pub fn capture(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        node: Arc<VerifiedGoalNode>,
        selection: &str,
        names: &[String],
        deadline: Instant,
    ) -> Result<Self, ProcessError> {
        Self::capture_scripts(
            profile,
            project,
            Some(task),
            node,
            selection,
            names,
            None,
            true,
            None,
            deadline,
        )
    }
    pub(crate) fn capture_setup(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        worktree: &str,
        node: Arc<VerifiedGoalNode>,
        selection: &str,
        name: &str,
        deadline: Instant,
    ) -> Result<Self, ProcessError> {
        Self::capture_scripts(
            profile,
            project,
            task,
            node,
            selection,
            &[name.to_owned()],
            Some(worktree),
            false,
            None,
            deadline,
        )
    }
    pub(crate) fn capture_scripts(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        node: Arc<VerifiedGoalNode>,
        selection: &str,
        names: &[String],
        setup: Option<&str>,
        require_profile: bool,
        named: Option<(&str, &Path)>,
        deadline: Instant,
    ) -> Result<Self, ProcessError> {
        if names.is_empty()
            || names.len() > 8
            || (named.is_none() && names.iter().any(|n| !valid_name(n)))
            || names.iter().collect::<BTreeSet<_>>().len() != names.len()
            || !node.is_current_for(selection)
            || Instant::now() >= deadline
        {
            return Err(ProcessError::Rejected);
        }
        let roots = OrdinarySourceRoots::prepare(profile)
            .map_err(|e| ProcessError::GoalValidation(Failure::Workspace(e)))?;
        let selected = roots
            .project_script_declaration(project, task, setup, deadline)
            .map_err(|e| ProcessError::GoalValidation(Failure::Declaration(e)))?
            .ok_or(ProcessError::GoalValidation(Failure::DeclarationMissing))?;
        if require_profile && selected["validationScripts"] != json!(names) {
            return Err(ProcessError::Rejected);
        }
        let root = selected["root"].as_str().ok_or(ProcessError::Rejected)?;
        let workspace = roots
            .goal_validation_workspace(root)
            .map_err(|e| ProcessError::GoalValidation(Failure::Workspace(e)))?;
        let listed = selected["scripts"]
            .as_object()
            .ok_or(ProcessError::Rejected)?;
        let mut scripts = Vec::new();
        for name in names {
            let command = if let Some((command, _)) = named {
                if names.len() != 1 {
                    return Err(ProcessError::Rejected);
                }
                command
            } else {
                listed
                    .get(name)
                    .and_then(Value::as_str)
                    .ok_or(ProcessError::Rejected)?
            };
            scripts.push(Script {
                name: name.clone(),
                command: command.into(),
                args: direct_script(command).ok_or(ProcessError::Rejected)?,
            });
        }
        let action_workspace = if let Some((_, folder)) = named {
            if !folder.starts_with(Path::new(root))
                || folder
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(ProcessError::Rejected);
            }
            Some(
                roots
                    .goal_validation_workspace(folder.to_str().ok_or(ProcessError::GoalValidation(Failure::InvalidDeclaration))?)
                    .map_err(|e| ProcessError::GoalValidation(Failure::Workspace(e)))?,
            )
        } else {
            None
        };
        let command_root = action_workspace.as_ref().unwrap_or(&workspace);
        if !command_root.cwd.starts_with(&workspace.cwd){return Err(ProcessError::Rejected);}
        let input = inputs(
            &workspace.cwd,
            &command_root.cwd,
            &scripts,
            named.is_some(),
            deadline,
        )?;
        if package_scripts(&input.package)? != selected["scripts"] {
            return Err(ProcessError::Rejected);
        }
        let environment = roots
            .cli_environment()
            .map_err(|e| ProcessError::GoalValidation(Failure::Environment(e)))?;
        let public = json!({"projectId":project,"taskId":task,"root":root,"node":node.display_path(),"nodeSha256":"33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b",
            "scripts":scripts.iter().map(|s|json!({"name":s.name,"command":s.command,"argv":s.args})).collect::<Vec<_>>()});
        let review = Self {
            roots,
            workspace,
            action_workspace,
            manifest_action: named.is_some(),
            environment,
            node,
            selection: selection.into(),
            project: project.into(),
            task: task.map(str::to_owned),
            setup: setup.map(str::to_owned),
            selected,
            scripts,
            fingerprints: input.fingerprints,
            public,
            active: AtomicBool::new(false),
            fenced: AtomicBool::new(false),
        };
        review.verify(deadline)?;
        Ok(review)
    }
    pub(crate) fn bind_new_setup_task(
        &mut self,
        task: &str,
        deadline: Instant,
    ) -> Result<(), ProcessError> {
        if self.setup.is_none() || self.task.is_some() || task.is_empty() {
            return Err(ProcessError::Rejected);
        }
        self.task = Some(task.to_owned());
        self.selected["taskId"] = json!(task);
        self.public["taskId"] = json!(task);
        self.verify(deadline)
    }
    pub fn declaration(&self) -> &Value {
        &self.public
    }
    fn hold(&self, deadline: Instant) -> Result<Inputs, ProcessError> {
        if Instant::now() >= deadline {
            return Err(ProcessError::GoalValidation(Failure::Deadline));
        }
        if self.fenced.load(Ordering::Acquire) || !self.node.owns_selection(&self.selection) {
            return Err(ProcessError::GoalValidation(Failure::SelectionChanged));
        }
        self.node
            .committed_application_path()
            .map_err(|e| ProcessError::GoalValidation(Failure::Executable(e)))?;
        self.roots
            .check_goal_validation_workspace(&self.workspace)
            .map_err(|e| ProcessError::GoalValidation(Failure::Workspace(e)))?;
        if self
            .roots
            .project_script_declaration(
                &self.project,
                self.task.as_deref(),
                self.setup.as_deref(),
                deadline,
            )
            .map_err(|e| ProcessError::GoalValidation(Failure::Declaration(e)))?
            .as_ref()
            != Some(&self.selected)
        {
            return Err(ProcessError::GoalValidation(Failure::DeclarationChanged));
        }
        let folder = self.action_workspace.as_ref().unwrap_or(&self.workspace);
        self.roots
            .check_goal_validation_workspace(folder)
            .map_err(|e| ProcessError::GoalValidation(Failure::Workspace(e)))?;
        let inputs = inputs(
            &self.workspace.cwd,
            &folder.cwd,
            &self.scripts,
            self.manifest_action,
            deadline,
        )?;
        if inputs.fingerprints != self.fingerprints
            || package_scripts(&inputs.package)? != self.selected["scripts"]
        {
            return Err(ProcessError::GoalValidation(Failure::InputsChanged));
        }
        self.environment
            .revalidate()
            .map_err(|e| ProcessError::GoalValidation(Failure::Environment(e)))?;
        Ok(inputs)
    }
    pub fn verify(&self, deadline: Instant) -> Result<(), ProcessError> {
        self.hold(deadline).map(|_| ())
    }
    pub fn run_script(
        &self,
        index: usize,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<GoalCheckOutcome, ProcessError> {
        self.run_script_checked(index, cancel, deadline, || true)
    }
    pub(crate) fn run_script_checked(
        &self,
        index: usize,
        cancel: &AtomicBool,
        deadline: Instant,
        current: impl Fn() -> bool,
    ) -> Result<GoalCheckOutcome, ProcessError> {
        self.run_script_observed(index,cancel,deadline,None,current,|_|true)
    }
    pub(crate) fn run_script_observed(&self,index:usize,cancel:&AtomicBool,deadline:Instant,input:Option<&super::ManagedTerminalInput>,current:impl Fn()->bool,observed:impl Fn(&[u8])->bool)->Result<GoalCheckOutcome,ProcessError> {
        if !current() {
            return Err(ProcessError::Rejected);
        }
        let script = self.scripts.get(index).ok_or(ProcessError::Rejected)?;
        if self
            .active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(ProcessError::GoalValidation(Failure::Busy));
        }
        struct Guard<'a>(&'a AtomicBool);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release)
            }
        }
        let _guard = Guard(&self.active);
        let held = self.hold(deadline)?;
        if cancel.load(Ordering::Acquire) {
            self.fenced.store(true, Ordering::Release);
            return Ok(GoalCheckOutcome {
                script: script.name.clone(),
                status: GoalCheckStatus::Stopped,
                exit_code: None,
                log: String::new(),
                cleanup_confirmed: true,
                console_admission_refused: false,
            });
        }
        let path = self
            .node
            .committed_application_path()
            .map_err(|e| ProcessError::GoalValidation(Failure::Executable(e)))?;
        let args = script.args.join(" ");
        let valid = || {
            current()
                && self.node.owns_selection(&self.selection)
                && self.node.committed_application_path().is_ok()
                && self
                    .roots
                    .check_goal_validation_workspace(&self.workspace)
                    .is_ok()
                && self
                    .action_workspace
                    .as_ref()
                    .is_none_or(|w| self.roots.check_goal_validation_workspace(w).is_ok())
                && held._held.iter().all(|f| f.revalidate().is_ok())
        };
        let result = run_goal_check(
            self.node.held_image(),
            path,
            &self.environment,
            &self
                .action_workspace
                .as_ref()
                .unwrap_or(&self.workspace)
                .cwd,
            &args,
            input,
            deadline,
            cancel,
            valid,
            observed,
        );
        match result {
            Ok((exit,out)) => {
                let console_admission_refused = matches!(exit, DirectNodeExit::NotStarted);
                let (status,exit_code,note)=match exit{
                    DirectNodeExit::Exited(code)=>{
                        // The run is over and Job cleanup is already proved.
                        // A failed final review loses validation credit while
                        // preserving the captured exit code and output.
                        if !current() || self.verify(deadline).is_err() {
                            self.fenced.store(true,Ordering::Release);
                            (GoalCheckStatus::Stale,Some(code),Some("The reviewed inputs or selection could not be confirmed after the command exited. Review the current source before running again."))
                        } else {
                            (if code==0{GoalCheckStatus::Passed}else{GoalCheckStatus::Failed},Some(code),None)
                        }
                    }
                    DirectNodeExit::Stopped=>{
                        self.fenced.store(true,Ordering::Release);
                        (GoalCheckStatus::Stopped,None,None)
                    }
                    DirectNodeExit::TimedOut=>(GoalCheckStatus::TimedOut,None,None),
                    DirectNodeExit::NotStarted=>{
                        self.fenced.store(true,Ordering::Release);
                        (GoalCheckStatus::Stopped,None,Some("Console command was not started because cleanup capacity or its worker was unavailable. No process was created for this attempt."))
                    }
                    DirectNodeExit::OutputLimit=>{
                        self.fenced.store(true,Ordering::Release);
                        (GoalCheckStatus::Stale,None,Some("Console output exceeded its limit. The owned process tree and console have closed; output is incomplete and cannot pass validation."))
                    }
                    DirectNodeExit::Aborted=>{
                        self.fenced.store(true,Ordering::Release);
                        (GoalCheckStatus::Stale,None,Some("The runner stopped before a complete result was available. Its owned process tree has exited. Review the source and captured output before trying again."))
                    }
                };
                let mut log=String::from_utf8_lossy(&out).into_owned();
                if let Some(note)=note { log.push_str("\n[MuseBench] "); log.push_str(note); }
                Ok(GoalCheckOutcome{script:script.name.clone(),status,exit_code,
                    log,cleanup_confirmed:true,console_admission_refused})
            }
            Err(e) => {
                self.fenced.store(true, Ordering::Release);
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_node_declarations_reject_shell_flags_and_unreviewed_paths() {
        assert_eq!(
            direct_script("node scripts/check.mjs"),
            Some(vec!["scripts/check.mjs".into()])
        );
        assert_eq!(
            direct_script("node --test a.js test/b.cjs"),
            Some(vec!["--test".into(), "a.js".into(), "test/b.cjs".into()])
        );
        for text in [
            "npm test",
            "node a.js b.js",
            "node --require x.js",
            "node ../x.js",
            "node /x.js",
            "node x.js && echo x",
            "node --test a.js  b.js",
            "node --test",
            "node .js",
            "node --test .mjs .cjs",
        ] {
            assert!(direct_script(text).is_none(), "{text}");
        }
    }
}
