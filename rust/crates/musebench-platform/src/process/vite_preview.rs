//! A one-use review of a direct Vite development server. Project scripts are
//! declarations only. The supervisor owns a fixed argv and never receives a
//! command line from package.json, a package manager or a shell.
use super::{
    broker_bootstrap::muse_version_job::{run_vite_preview, DirectNodeExit},
    goal_validation::package_scripts,
    GoalCheckOutcome, GoalCheckStatus, GoalValidationReview, ProcessError,
};
use crate::{
    ordinary_profile::{OrdinaryModelWorkspace, OrdinaryProfile, OrdinarySourceRoots, SavedPreviewSnapshot},
    windows_services::{HeldGoalInput, VerifiedGoalNode},
};
use serde::{de::{Error, MapAccess, Visitor}, Deserialize, Deserializer};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    sync::{atomic::{AtomicBool, Ordering}, Arc},
    time::{Duration, Instant},
};

const REJECTED: ProcessError = ProcessError::Rejected;
const MANIFEST_LIMIT: u64 = 1024 * 1024;

// Reject duplicate script and bin keys, including escaped spellings. The
// derived readers reject duplicate scripts/name/bin at the package level.
fn unique_fields<'de, D: Deserializer<'de>>(d: D) -> Result<Value, D::Error> {
    struct Fields;
    impl<'de> Visitor<'de> for Fields {
        type Value = Value;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an unambiguous package object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
            let mut fields = serde_json::Map::new();
            while let Some((key, value)) = map.next_entry::<String, Value>()? {
                if fields.insert(key, value).is_some() {
                    return Err(A::Error::custom("duplicate package key"));
                }
            }
            Ok(Value::Object(fields))
        }
    }
    d.deserialize_map(Fields)
}

fn package_object<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, ProcessError> {
    // A derived struct would otherwise accept a positional JSON array.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(REJECTED);
    }
    serde_json::from_slice(bytes).map_err(|_| REJECTED)
}

#[derive(Deserialize)]
struct ProjectPackage {
    #[serde(deserialize_with = "unique_fields")]
    scripts: Value,
}
#[derive(Deserialize)]
struct VitePackage {
    name: String,
    #[serde(deserialize_with = "unique_fields")]
    bin: Value,
}

type Fingerprints = [([u8; 32], u64); 4];
struct PreviewInputs([HeldGoalInput; 4]);
impl PreviewInputs {
    fn open(
        cwd: &Path, snapshot: &SavedPreviewSnapshot, scripts: &Value, deadline: Instant,
    ) -> Result<Self, ProcessError> {
        let open = |path: &Path, limit| {
            let input = HeldGoalInput::open(path, limit, deadline).map_err(|_| REJECTED)?;
            if input.size == 0 { return Err(REJECTED); }
            Ok(input)
        };
        let mut project = open(&cwd.join("package.json"), MANIFEST_LIMIT)?;
        let bytes = project.read_all().map_err(|_| REJECTED)?;
        if !snapshot.verify_resource("package.json", &bytes)
            || !VitePreviewReview::matches_scripts(&bytes, scripts)
        {
            return Err(REJECTED);
        }
        // Never follow a .bin shim, hoist to an ancestor or use a path from
        // the package. The reviewed executable code remains project-owned.
        let vite = cwd.join("node_modules").join("vite");
        let mut manifest = open(&vite.join("package.json"), MANIFEST_LIMIT)?;
        let data = manifest.read_all().map_err(|_| REJECTED)?;
        let package: VitePackage = package_object(&data)?;
        if package.name != "vite"
            || !matches!(package.bin["vite"].as_str(), Some("bin/vite.js" | "./bin/vite.js"))
        {
            return Err(REJECTED);
        }
        let entry = open(&vite.join("bin").join("vite.js"), 16 * 1024 * 1024)?;
        let cli = open(&vite.join("dist").join("node").join("cli.js"), 16 * 1024 * 1024)?;
        Ok(Self([project, manifest, entry, cli]))
    }

    fn fingerprints(&self) -> Fingerprints {
        self.0.each_ref().map(|file| (file.digest, file.size))
    }
    fn current(&self) -> bool {
        self.0.iter().all(|file| file.revalidate().is_ok())
    }
}

pub struct VitePreviewReview {
    roots: OrdinarySourceRoots,
    workspace: OrdinaryModelWorkspace,
    snapshot: SavedPreviewSnapshot,
    location: String,
    script: String,
    command: String,
    scripts: Value,
    node: Arc<VerifiedGoalNode>,
    selection: String,
    inputs: Fingerprints,
    consumed: AtomicBool,
}

impl VitePreviewReview {
    pub(crate) fn supports(name: &str, command: &str) -> bool {
        GoalValidationReview::valid_script_name(name) && matches!(command, "vite" | "vite --strictPort")
    }

    pub(crate) fn matches_scripts(bytes: &[u8], expected: &Value) -> bool {
        let Ok(package) = package_object::<ProjectPackage>(bytes) else { return false };
        package_scripts(&json!({"scripts": package.scripts})).is_ok_and(|scripts| &scripts == expected)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn capture(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str, revision: &str,
        script: &str, node: Arc<VerifiedGoalNode>, selection: &str, deadline: Instant,
    ) -> Result<Self, ProcessError> {
        if !GoalValidationReview::valid_script_name(script) || !node.is_current_for(selection)
            || revision.len() != 64 || Instant::now() >= deadline
        {
            return Err(REJECTED);
        }
        let snapshot = SavedPreviewSnapshot::inspect(profile.clone(), project, task, deadline)
            .map_err(|_| REJECTED)?;
        if snapshot.revision != revision || !snapshot.matches_owner(project, task)
            || !snapshot.vite_scripts().iter().any(|name| name == script)
        {
            return Err(REJECTED);
        }
        let roots = OrdinarySourceRoots::prepare(profile).map_err(|_| REJECTED)?;
        let declaration = roots.project_script_declaration(project, Some(task), None, deadline)
            .map_err(|_| REJECTED)?.ok_or(REJECTED)?;
        let location = declaration["root"].as_str().ok_or(REJECTED)?.to_owned();
        let scripts = declaration["scripts"].clone();
        let command = scripts.get(script).and_then(Value::as_str)
            .filter(|cmd| Self::supports(script, cmd)).ok_or(REJECTED)?.to_owned();
        let workspace = roots.goal_validation_workspace(&location).map_err(|_| REJECTED)?;
        let inputs = PreviewInputs::open(&workspace.cwd, &snapshot, &scripts, deadline)?;
        snapshot.check_vite_owner(&location, deadline).map_err(|_| REJECTED)?;
        if !node.is_current_for(selection) || node.committed_application_path().is_err()
            || !inputs.current() || Instant::now() >= deadline
        {
            return Err(REJECTED);
        }
        Ok(Self {
            roots, workspace, snapshot, location, script: script.to_owned(), command, scripts,
            node, selection: selection.into(), inputs: inputs.fingerprints(),
            consumed: AtomicBool::new(false),
        })
    }

    pub fn location(&self) -> &str { &self.location }
    pub fn command(&self) -> &str { &self.command }

    fn outcome(&self, exit: DirectNodeExit, output: &[u8]) -> GoalCheckOutcome {
        let console_admission_refused = matches!(exit, DirectNodeExit::NotStarted);
        let (status, exit_code) = match exit {
            DirectNodeExit::Exited(0) => (GoalCheckStatus::Passed, Some(0)),
            DirectNodeExit::Exited(code) => (GoalCheckStatus::Failed, Some(code)),
            DirectNodeExit::TimedOut => (GoalCheckStatus::TimedOut, None),
            DirectNodeExit::Stopped => (GoalCheckStatus::Stopped, None),
            DirectNodeExit::Aborted | DirectNodeExit::OutputLimit | DirectNodeExit::NotStarted => (GoalCheckStatus::Stale, None),
        };
        GoalCheckOutcome {
            script: self.script.clone(), status, exit_code,
            log: String::from_utf8_lossy(output).into_owned(), cleanup_confirmed: true, console_admission_refused,
        }
    }

    /// The PID is reported while the child is still suspended. The callback
    /// must return promptly. Only the viewer can establish listener readiness.
    pub fn run(
        &self, port: u16, cancel: &AtomicBool, deadline: Instant,
        started: impl Fn(u32) -> bool, observed: impl Fn(&[u8]) -> bool,
    ) -> Result<GoalCheckOutcome, ProcessError> {
        self.run_owned(port, cancel, deadline, |owner| owner.running_pid().is_some_and(&started), observed)
    }

    /// The viewer keeps this identity through listener checks and local requests.
    pub fn run_owned(
        &self, port: u16, cancel: &AtomicBool, deadline: Instant,
        started: impl Fn(super::ViteProcess) -> bool, observed: impl Fn(&[u8]) -> bool,
    ) -> Result<GoalCheckOutcome, ProcessError> {
        if self.consumed.swap(true, Ordering::AcqRel) || port < 1024 {
            return Err(REJECTED);
        }
        if cancel.load(Ordering::Acquire) {
            return Ok(self.outcome(DirectNodeExit::Stopped, &[]));
        }
        let launch_until = deadline.min(Instant::now() + Duration::from_secs(60));
        if !self.node.is_current_for(&self.selection) || Instant::now() >= launch_until {
            return Err(REJECTED);
        }
        self.snapshot.check_vite_owner(&self.location, launch_until).map_err(|_| REJECTED)?;
        let path = self.node.committed_application_path().map_err(|_| REJECTED)?;
        let inputs = PreviewInputs::open(&self.workspace.cwd, &self.snapshot, &self.scripts, launch_until)?;
        if inputs.fingerprints() != self.inputs || self.scripts[&self.script] != self.command {
            return Err(REJECTED);
        }
        let checkout = self.snapshot.hold_vite_checkout(launch_until).map_err(|_| REJECTED)?;
        let checkout = RefCell::new(Some(checkout));
        let environment = self.roots.unbilled_cli_environment().map_err(|_| REJECTED)?;
        let admitted = Cell::new(false);
        let resumed = Cell::new(false);
        let refresh = Cell::new(Instant::now());
        let recheck = || {
            if !self.node.owns_selection(&self.selection) { return false; }
            if resumed.get() {
                // The supervisor has returned from its final suspended-child
                // recheck. Let project edits resume, retaining the entry inputs.
                drop(checkout.borrow_mut().take());
                if Instant::now() < refresh.get() { return true; }
            } else {
                if cancel.load(Ordering::Acquire) || Instant::now() >= launch_until
                    || !self.node.is_current_for(&self.selection)
                    || !checkout.borrow().as_ref().is_some_and(|verify| verify())
                {
                    return false;
                }
                resumed.set(admitted.get());
            }
            refresh.set(Instant::now() + Duration::from_millis(500));
            self.node.committed_application_path().is_ok()
                && self.roots.check_goal_validation_workspace(&self.workspace).is_ok()
                && environment.revalidate().is_ok() && inputs.current()
        };
        // The launcher pins a verbatim Windows path. Vite treats the '?' in
        // that spelling as a URL query when normalizing module addresses.
        // Pass a local drive spelling only after proving the same directory.
        let pinned = self.workspace.cwd.to_str().ok_or(REJECTED)?;
        let plain = pinned.strip_prefix(r"\\?\").unwrap_or(pinned);
        let cwd = Path::new(plain);
        if !plain.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            || plain.as_bytes().get(1..3) != Some(b":\\")
            || std::fs::canonicalize(cwd).map_err(|_| REJECTED)? != self.workspace.cwd
        {
            return Err(REJECTED);
        }
        let (exit, output) = run_vite_preview(
            self.node.held_image(), path, &environment, cwd, port,
            deadline, cancel, recheck,
            |owner| !admitted.replace(true) && started(owner),
            observed,
        )?;
        Ok(self.outcome(exit, &output))
    }
}
