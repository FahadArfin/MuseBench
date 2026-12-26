//! Explicit, one-response, tool-free mode for the pinned 1.5.5 Windows image.
//! No shell or sandbox flags are relaxed. Meta's empty preset removes built-in
//! tools. ExecConfig independently excludes configured MCP, plugins and hooks.
use super::{exec_readiness_job, restricted_turn::push_arg, Path, ProcessError};
use serde_json::Value;

#[cfg(test)]
#[path = "chat_only_test.rs"]
mod tests;

const PROBE: &str = "Reply with MUSEBENCH_FORMAT_PROBE_ONLY";
const REPLY: &str = "echo: Reply with MUSEBENCH_FORMAT_PROBE_ONLY";

pub(super) fn valid_sandbox_result(exit: u32, output: &str, app: &Path) -> bool {
    match exit {
        0 => exec_readiness_job::sandbox_ready(output),
        1 => setup_required(output, app),
        _ => false,
    }
}

pub(super) fn setup_required(output: &str, app: &Path) -> bool {
    let Some(path) = app.to_str() else {
        return false;
    };
    let fields = [
        ("backend", "windows_elevated"),
        ("status", "setup_required"),
        ("reason", "sandbox users are not ready"),
        ("runner_path", path.strip_prefix(r"\\?\").unwrap_or(path)),
        ("runner_trusted", "true"),
        ("runner_version_matches", "true"),
        ("sandbox_users_ready", "false"),
        ("capabilities_ready", "false"),
        ("restricted_network_required", "true"),
        ("wfp_ready", "false"),
    ];
    let mut seen = [false; 10];
    for line in output.lines() {
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        if key == "diagnostic"
            && (value.starts_with("sandbox_users_missing:")
                || value.starts_with("setup_credentials_unavailable:"))
        {
            continue;
        }
        let Some(index) = fields.iter().position(|(field, _)| *field == key) else {
            return false;
        };
        let value = if key == "runner_path" {
            value.strip_prefix(r"\\?\").unwrap_or(value)
        } else {
            value
        };
        if seen[index] || fields[index].1 != value {
            return false;
        }
        seen[index] = true;
    }
    seen.into_iter().all(|value| value)
}

/// One argv builder prevents the offline proof and actual model launch from
/// silently diverging on permissions. The caller adds the selected model,
/// reasoning and the exact reviewed prompt only for the Meta invocation.
pub(super) fn arguments(cwd: &Path, meta: bool) -> Result<String, ProcessError> {
    let cwd = cwd.to_str().ok_or(ProcessError::Rejected)?;
    let cwd = cwd.strip_prefix(r"\\?\").unwrap_or(cwd);
    if cwd.as_bytes().get(1..3) != Some(b":\\")
        || !cwd.as_bytes()[0].is_ascii_alphabetic()
        || cwd.contains('"')
        || cwd.ends_with('\\')
        || cwd.chars().any(char::is_control)
    {
        return Err(ProcessError::Rejected);
    }
    let mut args = String::new();
    for arg in [
        "exec",
        "--provider",
        if meta { "meta" } else { "echo" },
        "--json",
        "--preset",
        "empty",
        "--workspace",
        cwd,
        "--permission-profile",
        ":read-only",
        "--no-session-log",
        "--disable-shell",
        "--disable-write",
        "--contributor-mode",
        "off",
        "-c",
        "run.toolset=[]",
        "--disable-web-tools",
        "--disable-reminders",
        "--disable-request-user-input",
        "--no-foreign-personal-context",
        "--max-tool-output-bytes",
        "65536",
        "-c",
        "hooks={}",
        "-c",
        "managed_hooks_path=null",
        "--max-model-steps",
        "1",
    ] {
        push_arg(&mut args, arg);
    }
    if !meta {
        push_arg(&mut args, "--");
        push_arg(&mut args, PROBE);
    }
    Ok(args)
}

pub(super) fn verify_echo(output: &[u8]) -> bool {
    if musebench_core::exec_events::verify_echo(output).is_err() {
        return false;
    }
    let mut guard = Response::new(PROBE, true);
    for line in output
        .split(|c| *c == b'\n')
        .filter(|line| !line.is_empty())
    {
        if guard.accept(line).is_err() {
            return false;
        }
    }
    guard.finished()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Command,
    Link,
    Model,
    Input,
    Start,
    Task,
    Proposed,
    Accepted,
    Schedule,
    Intent,
    Started,
    Streaming,
    Completed,
    Terminal,
}

/// Additional allowlist before RestrictedTurnFold sees an event. That fold
/// separately checks frame schema, sequence, session, command and run ownership.
/// Only the single provider-response task can ever reach output publication.
pub(super) struct Response<'a> {
    phase: Phase,
    prompt: &'a str,
    echo: bool,
    task: Option<String>,
    delta: bool,
    usage: bool,
}

impl<'a> Response<'a> {
    pub(super) fn meta(prompt: &'a str) -> Self {
        Self::new(prompt, false)
    }
    fn new(prompt: &'a str, echo: bool) -> Self {
        Self {
            phase: Phase::Command,
            prompt,
            echo,
            task: None,
            delta: false,
            usage: false,
        }
    }
    pub(super) fn finished(&self) -> bool {
        self.phase == Phase::Terminal && (!self.echo || self.delta && self.usage)
    }

    pub(super) fn has_records(&self) -> bool {
        self.phase != Phase::Command
    }

    pub(super) fn accept(&mut self, line: &[u8]) -> Result<(), ()> {
        use Phase::*;
        let frame: Value = serde_json::from_slice(line).map_err(|_| ())?;
        let name = frame["payload_type"].as_str().ok_or(())?;
        let payload = &frame["payload"];
        let kind = payload["kind"].as_str().ok_or(())?;
        let event = &payload["event"];
        let operation = if self.echo {
            "model.unknown.response"
        } else {
            "model.meta.response"
        };
        let (record, durability) = match name {
            "runtime.command.accepted" => ("reconciliation", "durable"),
            "turn.input.user" | "run.output.delta" | "run.usage" => ("status", "ephemeral"),
            _ => ("event", "durable"),
        };
        if frame["record_type"] != record
            || frame["durability"] != durability
            || frame["stream"]["kind"]
                != if name == "run.usage" {
                    "exec.usage"
                } else {
                    "session"
                }
        {
            return Err(());
        }
        if name.starts_with("task.") {
            let task = payload["task_id"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .ok_or(())?;
            if payload["task_stream"]["id"] != task || payload["task_stream"]["kind"] != "task" {
                return Err(());
            }
            if name != "task.stream.linked"
                && (kind != "task_lifecycle"
                    || self.task.as_deref() != Some(task)
                    || event["task_id"] != task
                    || name.strip_prefix("task.lifecycle.") != event["kind"].as_str()
                    || event.get("task_kind").is_some_and(|v| v != operation)
                    || event.get("operation").is_some_and(|v| v != operation)
                    || event
                        .get("policy_decision")
                        .is_some_and(|v| v != "not_applicable")
                    || !event["parent_task_id"].is_null())
            {
                return Err(());
            }
        }
        self.phase = match (self.phase, name) {
            (Command, "runtime.command.accepted") => Link,
            (Link, "session.run.linked") => {
                if self.echo {
                    Input
                } else {
                    Model
                }
            }
            (Model, "run.model.configured") if payload["provider_id"] == "meta" => Input,
            (Input, "turn.input.user")
                if kind == "turn_input_user" && payload["prompt"] == self.prompt =>
            {
                Start
            }
            (Start, "run.lifecycle.started") if payload["prompt"] == self.prompt => Task,
            (Task, "task.stream.linked") if kind == "task_stream_linked" => {
                self.task = Some(payload["task_id"].as_str().ok_or(())?.to_owned());
                Proposed
            }
            (Proposed, "task.lifecycle.proposed") if event["task_kind"] == operation => Accepted,
            (Accepted, "task.lifecycle.accepted") => {
                if self.echo {
                    Intent
                } else {
                    Schedule
                }
            }
            (Schedule, "task.lifecycle.scheduled") => Intent,
            (Intent, "task.lifecycle.side_effect_intent")
                if event["operation"] == operation
                    && event["policy_decision"] == "not_applicable" =>
            {
                Started
            }
            (Started, "task.lifecycle.started") => Streaming,
            (Streaming, "task.lifecycle.status") if !self.echo => Streaming,
            (Streaming, "run.output.delta") => {
                if self.echo && (self.delta || payload["text"] != REPLY) {
                    return Err(());
                }
                self.delta = true;
                Streaming
            }
            (Streaming, "task.lifecycle.completed") => Completed,
            (Completed | Terminal, "run.usage")
                if !self.usage
                    && payload["calls"] == 1
                    && payload["completed_calls"] == 1
                    && payload["failed_calls"] == 0
                    && payload["cancelled_calls"] == 0
                    && payload["children"]["models"]
                        .as_array()
                        .is_some_and(Vec::is_empty) =>
            {
                self.usage = true;
                self.phase
            }
            (Completed, "run.terminal.completed") if !self.echo || payload["text"] == REPLY => {
                Terminal
            }
            _ => return Err(()),
        };
        Ok(())
    }
}
