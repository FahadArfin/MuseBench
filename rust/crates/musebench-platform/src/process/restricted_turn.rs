//! Original independent read-only planning / tool-free prediction. No shell,
//! project trust, session resume, network tools, arbitrary arguments or approvals.
use super::*;
use crate::process::RestrictedTurnOwner;
use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, Ordering},
};

#[path = "restricted_chat.rs"]
mod restricted_chat;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RestrictedTurnMode {
    ChatNoShell,
    IndependentReview,
    Plan,
    Prediction,
}
pub struct RestrictedTurnRequest<'a> {
    pub mode: RestrictedTurnMode,
    /// The source controller supplies the reviewed text after assembling conversation context.
    pub text: &'a str,
    pub reasoning: &'a str,
    pub budget: Option<&'a str>,
    pub model: Option<&'a str>,
    pub catalog_loaded: bool,
}
pub enum RestrictedTurnEvent<'a> {
    Dispatched,
    Record(&'a [u8]),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RestrictedTurnFault {
    Rejected,
    ModelUnavailable,
    Cancelled,
    Deadline,
    InvalidOutput,
    Authentication,
    Billing,
    ProcessFailed,
    CleanupUnknown,
}
#[derive(Debug)]
pub struct RestrictedTurnOutcome {
    pub dispatched: bool,
    pub exit_code: Option<u32>,
    pub fault: Option<RestrictedTurnFault>,
    pub cleanup_confirmed: bool,
}
const PLAN_PREFIX:&str="Plan the requested work and explain your proposed changes. This native run is read-only: only read_file and local source search are available. Inspect source when useful, then return a plan. Workspace writes, shell commands, web tools, workflows and extensions are unavailable. Do not claim to have implemented or tested changes.\n\n";
fn source_trim(v: &str) -> &str {
    v.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}
impl RestrictedTurnRequest<'_> {
    pub(in crate::process) fn matches_plan_input(&self, input: &str) -> bool {
        matches!(self.mode, RestrictedTurnMode::Plan)
            && input.strip_prefix(PLAN_PREFIX) == Some(source_trim(self.text))
    }

    fn prepare(&self) -> Result<(Zeroizing<String>, u8, Duration), RestrictedTurnFault> {
        use RestrictedTurnFault::Rejected;
        let text = source_trim(self.text);
        if text.is_empty()
            || self.text.encode_utf16().count() > 64000
            || text.contains('\0')
            || !matches!(
                self.reasoning,
                "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
            )
        {
            return Err(Rejected);
        }
        if let Some(model) = self.model {
            if model.len() > 200
                || !model
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                || !model
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
            {
                return Err(Rejected);
            }
        }
        let (steps, minutes) = match self.budget {
            None | Some("extended") => (32, 15),
            Some("standard") => (8, 3),
            Some("deep") => (96, 45),
            _ => return Err(Rejected),
        };
        Ok(match self.mode {
            RestrictedTurnMode::ChatNoShell => (
                Zeroizing::new(format!("{}{text}", restricted_chat::PREFIX)),
                steps,
                Duration::from_secs(minutes * 60),
            ),
            RestrictedTurnMode::Plan => (
                Zeroizing::new(format!("{PLAN_PREFIX}{text}")),
                steps,
                Duration::from_secs(minutes * 60),
            ),
            RestrictedTurnMode::IndependentReview if self.budget == Some("standard") =>
                (Zeroizing::new(text.to_owned()), steps, Duration::from_secs(minutes*60)),
            RestrictedTurnMode::IndependentReview => return Err(Rejected),
            RestrictedTurnMode::Prediction => {
                (Zeroizing::new(text.to_owned()), 1, Duration::from_secs(15))
            }
        })
    }
}

#[derive(PartialEq)]
pub(super) struct TurnCommand<'a> {
    mode: RestrictedTurnMode,
    sites_generation: bool,
    pub(super) chat_only: bool,
    reasoning: &'a str,
    model: Option<&'a str>,
    steps: u8,
    prompt: &'a str,
    file: Option<&'a Path>,
    pub(super) exit_code: Cell<Option<u32>>,
    pub(super) diagnostic: Cell<RestrictedTurnFault>,
}
pub(super) fn push_arg(out: &mut String, arg: &str) {
    // Windows CRT rule: double runs of backslashes before a quote or the final delimiter.
    if !out.is_empty() {
        out.push(' ');
    }
    out.push('"');
    let mut slashes = 0;
    for ch in arg.chars() {
        if ch == '\\' {
            slashes += 1;
            continue;
        }
        if ch == '"' {
            out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
        } else {
            out.extend(std::iter::repeat_n('\\', slashes));
        }
        slashes = 0;
        out.push(ch);
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
}
impl TurnCommand<'_> {
    pub(super) fn is_saved_chat(&self) -> bool {
        self.mode == RestrictedTurnMode::ChatNoShell && !self.sites_generation
    }

    pub(super) fn arguments(&self, cwd: &Path) -> Result<String, ProcessError> {
        if self.chat_only {
            if !self.is_saved_chat() || self.steps != 1 {
                return Err(ProcessError::Rejected);
            }
            let mut args = chat_only::arguments(cwd, true)?;
            push_arg(&mut args, "--reasoning-effort");
            push_arg(&mut args, self.reasoning);
            if let Some(model) = self.model {
                push_arg(&mut args, "--model");
                push_arg(&mut args, model);
            }
            if let Some(file) = self.file {
                push_arg(&mut args, "--prompt-file");
                push_arg(&mut args, file.to_str().ok_or(ProcessError::Rejected)?);
            } else {
                push_arg(&mut args, "--");
                push_arg(&mut args, self.prompt);
            }
            return Ok(args);
        }
        let cwd = cwd.to_str().ok_or(ProcessError::Rejected)?;
        let cwd = cwd.strip_prefix(r"\\?\").unwrap_or(cwd);
        if self.sites_generation {
            return restricted_chat::sites_arguments(self, cwd);
        }
        let tools = match self.mode {
            RestrictedTurnMode::ChatNoShell => return restricted_chat::arguments(self, cwd),
            RestrictedTurnMode::Plan | RestrictedTurnMode::IndependentReview => r#"run.toolset=["read_file","search"]"#,
            RestrictedTurnMode::Prediction => "run.toolset=[]",
        };
        let mut args = String::new();
        for arg in [
            "exec",
            "--provider",
            "meta",
            "--json",
            "--workspace",
            cwd,
            "--max-tool-output-bytes",
            "65536",
            "--reasoning-effort",
            self.reasoning,
        ] {
            push_arg(&mut args, arg);
        }
        if let Some(id) = self.model {
            push_arg(&mut args, "--model");
            push_arg(&mut args, id);
        }
        push_arg(&mut args, "--max-model-steps");
        push_arg(&mut args, &self.steps.to_string());
        if let Some(file) = self.file {
            push_arg(&mut args, "--prompt-file");
            push_arg(&mut args, file.to_str().ok_or(ProcessError::Rejected)?);
        }
        for arg in [
            "--permission-profile",
            ":read-only",
            "--contributor-mode",
            "off",
            "--disable-write",
            "--disable-shell",
            "--disable-web-tools",
            "--disable-reminders",
            "--disable-request-user-input",
            "--no-foreign-personal-context",
            "--no-session-log",
            "-c",
            "hooks={}",
            "-c",
            "managed_hooks_path=null",
            "-c",
            tools,
        ] {
            push_arg(&mut args, arg);
        }
        if self.file.is_none() {
            push_arg(&mut args, "--");
            push_arg(&mut args, self.prompt);
        }
        Ok(args)
    }
}

fn valid_model(catalog: &serde_json::Value, request: &RestrictedTurnRequest<'_>) -> bool {
    catalog["models"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find(|r| match request.model {
                Some(id) => r["id"] == id,
                None => r["isDefault"] == true,
            })
        })
        .is_some_and(|row| {
            row["efforts"]
                .as_array()
                .is_some_and(|efforts| efforts.iter().any(|v| v == request.reasoning))
        })
}

fn pipe_result<T>(result: Result<T, ProcessError>) -> Result<T, RestrictedTurnFault> {
    result.map_err(|e| {
        if e == ProcessError::CleanupUnknown {
            RestrictedTurnFault::CleanupUnknown
        } else {
            RestrictedTurnFault::Rejected
        }
    })
}
pub(super) fn stderr_fault(bytes: &[u8]) -> RestrictedTurnFault {
    let text = Zeroizing::new(String::from_utf8_lossy(bytes).to_lowercase());
    let code = |needle: &str| {
        text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|part| part == needle)
    };
    if code("402") || text.contains("billing") {
        RestrictedTurnFault::Billing
    } else if code("401")
        || code("403")
        || ["authentication", "unauthenticated", "not logged in"]
            .iter()
            .any(|s| text.contains(s))
    {
        RestrictedTurnFault::Authentication
    } else {
        RestrictedTurnFault::ProcessFailed
    }
}

fn consume_records(
    io: &mut CatalogIo<'_>,
    sink: &mut impl FnMut(RestrictedTurnEvent<'_>) -> Result<(), ()>,
) -> Result<(), ProcessError> {
    const RECORD_UNITS: usize = 512 * 1024;
    let mut offset = 0;
    let mut records = 0usize;
    loop {
        let (end, _) = io.pipes.poll()?;
        let mut consumed = 0;
        // Between polls keep only an incomplete suffix. Do not repeatedly
        // copy the remaining records for each complete NDJSON line.
        while let Some(pos) = io.pipes.out[offset..]
            .iter()
            .position(|b| *b == b'\n')
            .map(|n| offset + n)
            .or_else(|| (end && consumed < io.pipes.out.len()).then_some(io.pipes.out.len()))
        {
            let line = &io.pipes.out[consumed..pos];
            let s = std::str::from_utf8(line).map_err(|_| ProcessError::Rejected)?;
            if !source_trim(s).is_empty() {
                records += 1;
                if records % 32 == 0 {
                    io.pipes.current()?;
                }
                if records > 20_000 || s.encode_utf16().count() > RECORD_UNITS {
                    return Err(ProcessError::Rejected);
                }
                sink(RestrictedTurnEvent::Record(
                    line.strip_suffix(b"\r").unwrap_or(line),
                ))
                .map_err(|_| ProcessError::Rejected)?;
            }
            consumed = (pos + 1).min(io.pipes.out.len());
            offset = consumed;
        }
        io.pipes.delivered += consumed;
        io.pipes.out.drain(..consumed);
        offset = io.pipes.out.len();
        if offset > RECORD_UNITS * 3 {
            return Err(ProcessError::Rejected);
        }
        if end {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

impl RestrictedTurnOwner {
    fn live(&self) -> bool {
        use crate::process::ordinary_worker::TurnLifetime;
        self.state.load(Ordering::Acquire) == 1 && match &self.lifetime{
            TurnLifetime::Worker(handles)=>handles.iter().all(|h|unsafe{WaitForSingleObject(h.as_raw_handle(),0)}==258),
            TurnLifetime::Saved(valid)=>valid(),
        }
    }
    fn current(&self) -> bool {
        self.live()
            && self.config.revalidate().is_ok()
            && self.image.check_committed_identity().is_ok()
    }
    pub fn run(
        self,
        request: &RestrictedTurnRequest<'_>,
        cancelled: &AtomicBool,
        deadline: Instant,
        sink: impl FnMut(RestrictedTurnEvent<'_>) -> Result<(), ()>,
    ) -> RestrictedTurnOutcome {
        self.run_inner(request, cancelled, deadline, false, false, sink)
    }

    pub(in crate::process) fn run_saved(
        self,
        request: &RestrictedTurnRequest<'_>,
        cancelled: &AtomicBool,
        deadline: Instant,
        chat_only: bool,
        sink: impl FnMut(RestrictedTurnEvent<'_>) -> Result<(), ()>,
    ) -> RestrictedTurnOutcome {
        self.run_inner(request, cancelled, deadline, false, chat_only, sink)
    }

    fn run_inner(
        self,
        request: &RestrictedTurnRequest<'_>,
        cancelled: &AtomicBool,
        deadline: Instant,
        sites_generation: bool,
        chat_only: bool,
        mut sink: impl FnMut(RestrictedTurnEvent<'_>) -> Result<(), ()>,
    ) -> RestrictedTurnOutcome {
        use RestrictedTurnFault::*;
        let mut outcome = RestrictedTurnOutcome {
            dispatched: false,
            exit_code: None,
            fault: None,
            cleanup_confirmed: true,
        };
        let mut chain_deadline = deadline;
        let result = (|| -> Result<(), RestrictedTurnFault> {
            if self.image.saved_chat_only()
                && (sites_generation || request.mode != RestrictedTurnMode::ChatNoShell
                    || !matches!(&self.lifetime, crate::process::ordinary_worker::TurnLifetime::Saved(_)))
            {
                return Err(Rejected);
            }
            if chat_only && (!self.image.saved_chat_only() || self.config.trust_workspace()
                || !self.config.reviewed_hooks().is_empty())
            {
                return Err(Rejected);
            }
            let (mut prompt, mut steps, limit) = request.prepare()?;
            if chat_only {
                // Replace the normal tool-capable prefix, retaining the exact
                // reviewed history, settings and draft assembled by the owner.
                prompt = Zeroizing::new(format!("Chat only. No tools, file access, shell or web are available. Answer from this conversation.\n\n{}", source_trim(request.text)));
                steps = 1;
            }
            if sites_generation {
                // The complete Sites prompt was reviewed by the dedicated owner.
                prompt = Zeroizing::new(source_trim(request.text).to_owned());
            }
            let current = || !cancelled.load(Ordering::Acquire) && self.current();
            let path = self
                .image
                .committed_application_path()
                .map_err(|_| Rejected)?;
            let env = self.config.cli();
            let cwd = self.config.cwd();
            if !current() {
                return Err(Rejected);
            }
            // Source model discovery is conditional, and belongs to this
            // exact retained image, CLI billing environment and project.
            if request.model.is_some() || request.catalog_loaded {
                let ((mut handshake, catalog), _) = pipe_result(run_probe(
                    &*self.image,
                    path,
                    env,
                    cwd,
                    deadline.min(Instant::now() + Duration::from_secs(10)),
                    &current,
                    Probe::Catalog,
                    |io| io.read_model_catalog(),
                ))?;
                handshake
                    .eof()
                    .and_then(|_| handshake.finish(true))
                    .map_err(|_| Rejected)?;
                if !valid_model(&catalog.code_projection().map_err(|_| Rejected)?, request) {
                    return Err(if request.model.is_some() { ModelUnavailable } else { Rejected });
                }
            }
            for step in [ExecProbe::ManagedConfiguration, ExecProbe::Sandbox] {
                let (_, out) = pipe_result(run_probe(
                    &*self.image,
                    path,
                    env,
                    cwd,
                    deadline.min(Instant::now() + Duration::from_secs(10)),
                    &current,
                    Probe::Exec(step),
                    |_| Ok(()),
                ))?;
                let text = std::str::from_utf8(&out).map_err(|_| Rejected)?;
                let allowed = if step == ExecProbe::ManagedConfiguration {
                    exec_readiness_job::managed_absent(text)
                } else if chat_only {
                    chat_only::setup_required(text, path)
                } else {
                    exec_readiness_job::sandbox_ready(text)
                };
                if !allowed || !current() {
                    return Err(Rejected);
                }
            }
            let mut stored = if prompt.encode_utf16().count() > 8000 {
                Some(env.store_prompt(&prompt).map_err(|e| {
                    if e.cleanup_unknown {
                        CleanupUnknown
                    } else {
                        Rejected
                    }
                })?)
            } else {
                None
            };
            let command = TurnCommand {
                mode: request.mode,
                sites_generation,
                chat_only,
                reasoning: request.reasoning,
                model: request.model,
                steps,
                prompt: &prompt,
                file: stored.as_ref().map(|p| p.path.as_path()),
                exit_code: Cell::new(None),
                diagnostic: Cell::new(ProcessFailed),
            };
            chain_deadline = deadline.min(Instant::now() + limit);
            let mut invalid = false;
            let mut chat_only_without_records = false;
            let streaming = Cell::new(false);
            let last_check = Cell::new(Instant::now());
            let turn_current = || {
                if cancelled.load(Ordering::Acquire) || !self.live() {
                    return false;
                }
                if streaming.get() && last_check.get().elapsed() < Duration::from_millis(75) {
                    return true;
                }
                if !self.current() {
                    return false;
                }
                last_check.set(Instant::now());
                true
            };
            let r = run_probe(
                &*self.image,
                path,
                env,
                cwd,
                chain_deadline,
                &turn_current,
                Probe::Turn(&command),
                |io| {
                    streaming.set(true);
                    outcome.dispatched = true;
                    sink(RestrictedTurnEvent::Dispatched).map_err(|_| ProcessError::Rejected)?;
                    if chat_only {
                        let mut guard = chat_only::Response::meta(&prompt);
                        consume_records(io, &mut |event| {
                            if let RestrictedTurnEvent::Record(line) = &event {
                                guard.accept(line)?;
                            }
                            sink(event)
                        }).inspect_err(|_| invalid = true)?;
                        // A signed-out CLI can fail with only stderr. Wait for
                        // its owned exit, then expose a fixed failure category.
                        // A partial event stream still fails immediately.
                        chat_only_without_records = !guard.has_records();
                        if !guard.finished() && !chat_only_without_records {
                            invalid = true;
                            return Err(ProcessError::Rejected);
                        }
                    } else {
                        consume_records(io, &mut sink).inspect_err(|_| invalid = true)?;
                    }
                    streaming.set(false);
                    Ok(())
                },
            );
            outcome.exit_code = command.exit_code.get();
            let diagnostic = command.diagnostic.get();
            if stored.as_mut().is_some_and(|p| p.clear().is_err()) {
                return Err(CleanupUnknown);
            }
            match r {
                Err(ProcessError::CleanupUnknown) => Err(CleanupUnknown),
                Err(_) if invalid => Err(InvalidOutput),
                Err(_) => Err(Rejected),
                Ok(_) if chat_only_without_records => match (outcome.exit_code, diagnostic) {
                    (Some(code), Authentication | Billing) if code != 0 => Err(diagnostic),
                    _ => Err(InvalidOutput),
                },
                Ok(_) if outcome.exit_code == Some(0) => Ok(()),
                Ok(_) => Err(diagnostic),
            }
        })();
        outcome.fault = result.err().map(|e| {
            if e == CleanupUnknown {
                outcome.cleanup_confirmed = false;
                let _ = self
                    .state
                    .compare_exchange(1, 2, Ordering::AcqRel, Ordering::Acquire);
                CleanupUnknown
            } else if cancelled.load(Ordering::Acquire) {
                Cancelled
            } else if Instant::now() >= chain_deadline {
                Deadline
            } else if !self.current() {
                Rejected
            } else {
                e
            }
        });
        outcome
    }
}

/// Execute an already reviewed Sites workspace. The typed Sites owner owns
/// staging, source revision checks, the unconfirmed latch and draft commit.
impl crate::process::OrdinaryWorker {
    pub(crate) fn execute_sites_generation(
        config: Arc<crate::ordinary_profile::ExecConfig>,
        image: &Arc<crate::windows_services::VerifiedMuseExecutable>,
        selection: &str,
        cancel: &AtomicBool,
        deadline: Instant,
        prompt: &str,
        model: Option<&str>,
        valid: impl Fn() -> bool + Clone + Send + Sync + 'static,
        unconfirmed: &mut bool,
        diagnostic: &mut Option<&'static str>,
    ) -> Result<String, crate::process::SavedTurnError> {
        use crate::process::{ordinary_worker::TurnLifetime, SavedTurnError};
        use musebench_core::exec_events::{RestrictedMode, RestrictedTurnFold};
        use std::sync::atomic::AtomicU8;
        if *unconfirmed {
            return Err(SavedTurnError::Unconfirmed);
        }
        let current = || {
            !cancel.load(Ordering::Acquire)
                && image.is_current_for(selection)
                && valid()
                && config.revalidate().is_ok()
        };
        if !current() {
            return Err(SavedTurnError::Stale);
        }
        if source_trim(prompt).is_empty() || prompt.contains('\0') || prompt.encode_utf16().count() > 16000 {
            return Err(SavedTurnError::Invalid);
        }
        // The read-only echo checks the image, managed configuration, sandbox
        // availability and record schema without enabling shell or web tools.
        exec_readiness_job::temporary_chat_readiness_with_guidance(
            image, selection, config.cli(), config.cwd(),
            deadline.min(Instant::now() + Duration::from_secs(25)), current,
            |stage, _| *diagnostic = Some(exec_readiness_job::readiness_failure(stage)),
        ).map_err(|error| {
            if error == ProcessError::CleanupUnknown {
                *unconfirmed = true;
                SavedTurnError::Unconfirmed
            } else if !current() {
                SavedTurnError::Stale
            } else {
                SavedTurnError::Invalid
            }
        })?;
        *diagnostic = None;
        if !current() {
            return Err(SavedTurnError::Stale);
        }
        let active = valid.clone();
        let active_image = image.clone();
        let epoch = selection.to_owned();
        let owner = RestrictedTurnOwner {
            image: image.clone(),
            config: config.clone(),
            lifetime: TurnLifetime::Saved(Box::new(move || {
                active_image.is_current_for(&epoch) && active()
            })),
            state: Arc::new(AtomicU8::new(1)),
        };
        let request = RestrictedTurnRequest {
            mode: RestrictedTurnMode::ChatNoShell,
            text: prompt,
            reasoning: "high",
            budget: Some("extended"),
            model,
            catalog_loaded: true,
        };
        let mut fold = RestrictedTurnFold::new(RestrictedMode::ChatNoShell, model);
        let mut accepted = false;
        let result = owner.run_inner(&request, cancel, deadline, true, false, |event| {
            if let RestrictedTurnEvent::Record(line) = event {
                let frame: serde_json::Value = serde_json::from_slice(line).map_err(|_| ())?;
                // Chat's existing fold supports additional tools. Sites accepts
                // only the fixed file tools even if unexpected CLI records arrive.
                if frame["payload_type"] == "tool.result"
                    && !matches!(frame["payload"]["correlation_facts"]["tool_name"].as_str(),
                        Some("read_file" | "write_file"))
                {
                    return Err(());
                }
                if frame["payload_type"] == "task.lifecycle.proposed" {
                    let kind = frame["payload"]["event"]["task_kind"].as_str().ok_or(())?;
                    if !kind.starts_with("model.") && !matches!(kind, "tool.read_file" | "tool.write_file") {
                        return Err(());
                    }
                }
                fold.accept(line).map_err(|_| ())?;
                if frame["payload_type"] == "turn.input.user" {
                    if accepted || frame["payload"]["prompt"].as_str() != Some(source_trim(prompt)) {
                        return Err(());
                    }
                    accepted = true;
                }
            }
            Ok(())
        });
        if !result.cleanup_confirmed || result.fault == Some(RestrictedTurnFault::CleanupUnknown) {
            *unconfirmed = true;
            return Err(SavedTurnError::Unconfirmed);
        }
        if !current() {
            return Err(SavedTurnError::Stale);
        }
        if let Some(fault) = result.fault {
            *diagnostic = Some(match fault {
                RestrictedTurnFault::Authentication => "Muse sign-in could not be verified. Sign in to the selected CLI and review a new build.",
                RestrictedTurnFault::Billing => "Muse reported an account billing or quota problem. Check the selected account before reviewing a new build.",
                RestrictedTurnFault::Deadline => "Muse did not finish within the allowed build time.",
                RestrictedTurnFault::InvalidOutput => "Muse returned an unsupported output record or tool activity. Sites accepts only the approved file tools.",
                RestrictedTurnFault::ModelUnavailable => "The requested model or reasoning level is unavailable in the selected CLI.",
                RestrictedTurnFault::Rejected => "Muse could not admit the restricted Sites build. Check the selected CLI, model and project settings.",
                RestrictedTurnFault::Cancelled => "Muse stopped before completing the build.",
                RestrictedTurnFault::ProcessFailed => "The Muse CLI process did not complete successfully. Check the selected model and CLI.",
                RestrictedTurnFault::CleanupUnknown => return Err(SavedTurnError::Unconfirmed),
            });
            return Err(SavedTurnError::Invalid);
        }
        if !result.dispatched || !accepted {
            *diagnostic = Some("Muse did not confirm acceptance of the reviewed Sites build request.");
            return Err(SavedTurnError::Invalid);
        }
        let exit_code = result.exit_code.ok_or_else(|| {
            *diagnostic = Some("Muse did not provide a confirmed build exit status.");
            SavedTurnError::Invalid
        })?;
        let answer = fold.finish(exit_code).map_err(|_| {
            *diagnostic = Some("Muse returned an incomplete or invalid Sites build result.");
            SavedTurnError::Invalid
        })?;
        if answer["terminal"] != "completed" || answer["inputAccepted"] != true {
            *diagnostic = Some("Muse did not confirm a completed Sites build.");
            return Err(SavedTurnError::Invalid);
        }
        answer["text"].as_str().filter(|s| !s.is_empty())
            .map(str::to_owned).ok_or_else(|| {
                *diagnostic = Some("Muse returned a completed build without a usable result summary.");
                SavedTurnError::Invalid
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_chat_cli_never_starts_other_turn_kinds() {
        let cwd = Path::new(r"C:\scratch");
        let mut turn = TurnCommand {
            mode: RestrictedTurnMode::ChatNoShell,
            sites_generation: false,
            chat_only: false,
            reasoning: "high",
            model: None,
            steps: 8,
            prompt: "test",
            file: None,
            exit_code: Cell::new(None),
            diagnostic: Cell::new(RestrictedTurnFault::ProcessFailed),
        };
        for model in [None, Some("specific-model")] {
            turn.model = model;
            let args = Probe::Turn(&turn).saved_chat_arguments(cwd).unwrap();
            assert!(args.contains("--disable-shell"));
            assert!(args.contains(":ask-me"));
            assert!(!args.contains("--disable-sandbox"));
            assert_eq!(args.contains("--model"), model.is_some());
        }
        turn.sites_generation = true;
        assert!(Probe::Turn(&turn).saved_chat_arguments(cwd).is_err());
        turn.sites_generation = false;
        for mode in [RestrictedTurnMode::IndependentReview, RestrictedTurnMode::Plan, RestrictedTurnMode::Prediction] {
            turn.mode = mode;
            assert!(Probe::Turn(&turn).saved_chat_arguments(cwd).is_err());
        }
    }

    #[test]
    fn restricted_turn_validates_fresh_model_and_original_limits() {
        let mut input = RestrictedTurnRequest {
            mode: RestrictedTurnMode::Prediction,
            text: "  context  ",
            reasoning: "high",
            budget: Some("deep"),
            model: Some("model"),
            catalog_loaded: true,
        };
        let (text, steps, duration) = input.prepare().unwrap();
        assert_eq!(&*text, "context");
        assert_eq!(steps, 1);
        assert_eq!(duration, Duration::from_secs(15));
        let rows =
            serde_json::json!({"models":[{"id":"model","isDefault":true,"efforts":["high"]}]});
        assert!(valid_model(&rows, &input));
        input.reasoning = "low";
        assert!(!valid_model(&rows, &input));
        input.reasoning = "high";
        input.model = Some("model --preset=empty");
        assert!(input.prepare().is_err());
        input.model = None;
        input.mode = RestrictedTurnMode::Plan;
        let (text, steps, duration) = input.prepare().unwrap();
        assert!(text.starts_with(PLAN_PREFIX));
        assert_eq!(steps, 96);
        assert_eq!(duration, Duration::from_secs(2700));
        assert!(valid_model(&rows, &input));
        input.budget = Some("unbounded");
        assert!(input.prepare().is_err());
        fn send_owner<T: Send>() {}
        send_owner::<RestrictedTurnOwner>();
    }
    #[test]
    fn restricted_turn_observes_typed_argv_stream_outcomes_and_cancellation_on_inert_peer() {
        let node = std::process::Command::new("node")
            .args(["-p", "process.execPath"])
            .output()
            .unwrap();
        assert!(node.status.success());
        let app = std::path::PathBuf::from(std::str::from_utf8(&node.stdout).unwrap().trim());
        let image = File::open(&app).unwrap();
        let base =
            std::env::temp_dir().join(format!("musebench-restricted-turn-{}", std::process::id()));
        std::fs::create_dir(&base).unwrap();
        let cwd = base.join("project space");
        std::fs::create_dir(&cwd).unwrap();
        let env = CliEnvironment::for_fixture(&base);
        let script = cwd.join("exec");
        let input = "a \"quoted\" message with Unicode 🐈\n--ignore This\\";
        let expected = serde_json::to_string(input).unwrap();
        let fixture = r#"const fs=require('node:fs'), assert=require('node:assert/strict'), args=process.argv.slice(2);
const long=args.includes('--prompt-file'), prediction=args.includes('run.toolset=[]');
const expected=['--provider','meta','--json','--workspace',process.cwd(),'--max-tool-output-bytes','65536','--reasoning-effort','high','--max-model-steps',prediction?'1':'8'];
if(long)expected.push('--prompt-file',args[args.indexOf('--prompt-file')+1]);
expected.push('--permission-profile',':read-only','--contributor-mode','off','--disable-write','--disable-shell','--disable-web-tools','--disable-reminders','--disable-request-user-input','--no-foreign-personal-context','--no-session-log','-c','hooks={}','-c','managed_hooks_path=null','-c',prediction?'run.toolset=[]':'run.toolset=["read_file","search"]');
if(!long)expected.push('--',INPUT);
assert.deepEqual(args,expected);
if(long){
  const file=args[args.indexOf('--prompt-file')+1];
  assert.ok(file.startsWith(process.env.TEMP+'\\'));
  assert.equal(fs.readFileSync(file,'utf8'),'long 🐈'.repeat(1800));
  assert.throws(()=>fs.appendFileSync(file,'replacement'));
}
process.stdout.write('{"one":');setTimeout(()=>{process.stdout.write('1}\r\n  \r\n{"last":true}');
if(prediction){process.stderr.write('HTTP 401');process.exitCode=9;}},25);
"#;
        std::fs::write(&script, fixture.replace("INPUT", &expected)).unwrap();
        let run = |cmd: &TurnCommand<'_>,
                   current: &dyn Fn() -> bool,
                   observe: &mut dyn FnMut(&[u8]) -> Result<(), ()>| {
            run_probe(
                &image,
                &app,
                &env,
                &cwd,
                Instant::now() + Duration::from_secs(5),
                current,
                Probe::Turn(cmd),
                |io| {
                    consume_records(io, &mut |event| match event {
                        RestrictedTurnEvent::Record(s) => observe(s),
                        _ => Err(()),
                    })
                },
            )
        };
        for mode in [RestrictedTurnMode::Plan, RestrictedTurnMode::Prediction] {
            let long = "long 🐈".repeat(1800);
            let mut stored =
                (mode == RestrictedTurnMode::Prediction).then(|| env.store_prompt(&long).unwrap());
            let path = stored.as_ref().map(|p| p.path.clone());
            let cmd = TurnCommand {
                chat_only: false,
                mode,
                sites_generation: false,
                reasoning: "high",
                model: None,
                steps: if mode == RestrictedTurnMode::Plan {
                    8
                } else {
                    1
                },
                prompt: input,
                file: path.as_deref(),
                exit_code: Cell::new(None),
                diagnostic: Cell::new(RestrictedTurnFault::ProcessFailed),
            };
            let mut records = Vec::new();
            assert!(run(&cmd, &|| true, &mut |s| {
                records.push(s.to_vec());
                Ok(())
            })
            .is_ok());
            assert_eq!(
                records,
                vec![br#"{"one":1}"#.to_vec(), br#"{"last":true}"#.to_vec()]
            );
            if let Some(p) = stored.as_mut() {
                assert_eq!(cmd.exit_code.get(), Some(9));
                assert_eq!(cmd.diagnostic.get(), RestrictedTurnFault::Authentication);
                p.clear().unwrap();
                assert!(!p.path.exists());
            } else {
                assert_eq!(cmd.exit_code.get(), Some(0));
            }
        }
        std::fs::write(&script,r#"require('node:child_process').spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{stdio:'ignore',windowsHide:true});console.log('{"started":true}');setInterval(()=>{},1000);"#).unwrap();
        let cmd = TurnCommand {
            chat_only: false,
            mode: RestrictedTurnMode::Plan,
            sites_generation: false,
            reasoning: "high",
            model: None,
            steps: 8,
            prompt: input,
            file: None,
            exit_code: Cell::new(None),
            diagnostic: Cell::new(RestrictedTurnFault::ProcessFailed),
        };
        let current = Cell::new(true);
        assert!(matches!(
            run(&cmd, &|| current.get(), &mut |_| {
                current.set(false);
                Ok(())
            }),
            Err(ProcessError::Rejected)
        ));
        assert_eq!(cmd.exit_code.get(), None);
        std::fs::remove_file(script).unwrap();
        std::fs::remove_dir(cwd).unwrap();
        env.release_fixture();
        std::fs::remove_dir(base).unwrap();
    }
}
