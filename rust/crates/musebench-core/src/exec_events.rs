//! Validate pinned Muse exec output independently of process and stream ownership.
//! A process supervisor supplies complete lines and a confirmed exit code.
#[path = "exec_activity.rs"]
mod activity;
use activity::Activity;
use serde_json::json;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecError {
    Malformed,
    Capacity,
    WrongOwner,
    Interactive,
    Incomplete,
}

fn label(v: &Value) -> Result<&str, ExecError> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 1024)
        .ok_or(ExecError::Malformed)
}

fn output_length(v: &Value) -> Result<usize, ExecError> {
    let count = v
        .as_str()
        .ok_or(ExecError::Malformed)?
        .encode_utf16()
        .count();
    if count > 200_000 {
        return Err(ExecError::Capacity);
    }
    Ok(count)
}

fn safe_integer(v: &Value) -> Option<u64> {
    let n = v.as_f64()?;
    (n >= 0. && n <= 9_007_199_254_740_991. && n.fract() == 0.).then_some(n as u64)
}

fn decision_required(name: &str, kind: &str, policy: Option<&str>) -> bool {
    let request = |field: &str| {
        let lower = field.to_ascii_lowercase();
        ["approval", "permission"].iter().any(|word| {
            lower.match_indices(word).any(|(i, _)| {
                let suffix = &lower[i + word.len()..];
                suffix.strip_prefix(['.', '_', '/']).is_some_and(|tail| {
                    ["request", "required", "pending", "prompt"]
                        .iter()
                        .any(|v| tail.starts_with(v))
                })
            })
        })
    };
    request(name)
        || request(kind)
        || policy.is_some_and(|s| {
            let policy = s.to_ascii_lowercase();
            ["prompt", "ask", "approval_required"].iter().any(|term| {
                policy
                    .strip_prefix(term)
                    .is_some_and(|end| end.is_empty() || end.starts_with([':', '_']))
            })
        })
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Purpose {
    #[default]
    Echo,
    Plan,
    ChatNoShell,
    Prediction,
}

impl Purpose {
    fn permits_tool(self, tool: &str) -> bool {
        match self {
            Self::Plan => matches!(tool, "read_file" | "search"),
            Self::ChatNoShell => {
                matches!(tool, "read_file" | "search" | "write_file" | "web_search")
            }
            _ => false,
        }
    }
}

#[derive(Default)]
struct SingleRun {
    purpose: Purpose,
    expected_model: Option<String>,
    input_accepted: bool,
    text: String,
    reason: Option<String>,
    terminal: Option<String>,
    usage: Option<Value>,
    activity: Activity,
    session: Option<String>,
    command: Option<String>,
    run: Option<String>,
    model: Option<String>,
    started: bool,
    output: usize,
    sequences: [u64; 2],
    ids: HashSet<String>,
}

impl SingleRun {
    fn accept(&mut self, record: Value) -> Result<(), ExecError> {
        let p = &record["payload"];
        if !record.is_object()
            || !p.is_object()
            || safe_integer(&record["schema_version"]) != Some(1)
            || safe_integer(&record["payload_schema_version"]) != Some(1)
            || safe_integer(&record["recorded_at"]).is_none()
            || !matches!(record["durability"].as_str(), Some("durable" | "ephemeral"))
        {
            return Err(ExecError::Malformed);
        }
        let cause = record.get("causation_id").ok_or(ExecError::Malformed)?;
        if !cause.is_null() {
            label(cause)?;
        }
        let record_type = label(&record["record_type"])?;
        let id = label(&record["id"])?;
        if self.ids.len() >= 20_000 {
            return Err(ExecError::Capacity);
        }
        if !self.ids.insert(id.into()) {
            return Err(ExecError::Malformed);
        }
        let event = label(&record["payload_type"])?;
        let kind = label(&p["kind"])?;
        let stream = &record["stream"];
        let session = label(&stream["id"])?;
        let index = match stream["kind"].as_str() {
            Some("session") => 0,
            Some("exec.usage") if event == "run.usage" => 1,
            _ => return Err(ExecError::Malformed),
        };
        self.sequences[index] += 1;
        if safe_integer(&record["sequence"]) != Some(self.sequences[index]) {
            return Err(ExecError::Malformed);
        }
        if self
            .session
            .as_ref()
            .map_or(event != "runtime.command.accepted" || index != 0, |s| {
                s != session
            })
            || self.terminal.is_some() && event != "run.usage"
        {
            return Err(ExecError::WrongOwner);
        }
        let command = p.get("command_id").map(label).transpose()?;
        if command.is_some() && self.command.is_some() && command != self.command.as_deref() {
            return Err(ExecError::WrongOwner);
        }
        if decision_required(event, kind, p["event"]["policy_decision"].as_str()) {
            return Err(ExecError::Interactive);
        }
        let expected = match event {
            "runtime.command.accepted" => Some("command_accepted"),
            "session.run.linked" => Some("session_run_linked"),
            "run.lifecycle.started" => Some("run_started"),
            "run.model.configured" => Some("run_model_configured"),
            "run.output.delta" => Some("run_output_delta"),
            "run.usage" => Some("run_usage"),
            name if name.starts_with("run.terminal.") => Some("run_terminal"),
            "turn.input.user" if self.purpose != Purpose::Echo => Some("turn_input_user"),
            _ => None,
        };
        if expected.is_some_and(|v| v != kind)
            || kind == "run_terminal" && !event.starts_with("run.terminal.")
        {
            return Err(ExecError::Malformed);
        }
        if event == "runtime.command.accepted" {
            if self.command.is_some() || p["command_kind"] != "turn.submit" {
                return Err(ExecError::WrongOwner);
            }
            self.command = Some(command.ok_or(ExecError::Malformed)?.into());
            self.session = Some(session.into());
            return Ok(());
        }
        if event == "session.run.linked" {
            if self.run.is_some()
                || command != self.command.as_deref()
                || p["run_stream"]["kind"] != "run"
            {
                return Err(ExecError::WrongOwner);
            }
            self.run = Some(label(&p["run_stream"]["id"])?.into());
            return Ok(());
        }
        if p.get("run_stream").is_some() || expected.is_some() || event.starts_with("run.terminal.")
        {
            if self.run.is_none()
                || p["run_stream"]["kind"] != "run"
                || p["run_stream"]["id"].as_str() != self.run.as_deref()
                || command != self.command.as_deref()
            {
                return Err(ExecError::WrongOwner);
            }
        }
        match event {
            "run.lifecycle.started" if !self.started => self.started = true,
            "run.lifecycle.started" => return Err(ExecError::Malformed),
            "run.model.configured" => {
                let model = label(&p["model_id"])?;
                let provider = if self.purpose == Purpose::Echo {
                    "echo"
                } else {
                    "meta"
                };
                if p["provider_id"] != provider
                    || self.model.as_ref().is_some_and(|m| m != model)
                    || self.expected_model.as_ref().is_some_and(|m| m != model)
                {
                    return Err(ExecError::WrongOwner);
                }
                self.model = Some(model.into());
            }
            "run.output.delta" => {
                if !self.started {
                    return Err(ExecError::Malformed);
                }
                self.output += output_length(&p["text"])?;
                if self.output > 200_000 {
                    return Err(ExecError::Capacity);
                }
                if self.purpose != Purpose::Echo {
                    self.text.push_str(p["text"].as_str().ok_or(ExecError::Malformed)?);
                }
            }
            "turn.input.user" if self.purpose != Purpose::Echo => self.input_accepted = true,
            "run.usage" if self.purpose != Purpose::Echo => self.usage = activity::usage(p),
            e if e.starts_with("run.terminal.") => {
                let terminal = e
                    .strip_prefix("run.terminal.")
                    .ok_or(ExecError::Malformed)?;
                if !matches!(terminal, "completed" | "failed" | "cancelled")
                    || record_type != "event"
                    || record["durability"] != "durable"
                    || p["terminal"] != terminal
                    || terminal == "completed" && !self.started
                    || self.purpose == Purpose::Echo && terminal != "completed"
                {
                    return Err(ExecError::Incomplete);
                }
                output_length(&p["text"])?;
                if !p["reason"].is_null() {
                    output_length(&p["reason"])?;
                }
                if self.purpose != Purpose::Echo {
                    self.text = p["text"].as_str().ok_or(ExecError::Malformed)?.into();
                    self.reason = p["reason"].as_str().map(str::to_owned);
                }
                self.terminal = Some(terminal.to_owned());
            }
            e if e.starts_with("userInput/") => return Err(ExecError::Interactive),
            e if e.starts_with("tool.") => {
                if e != "tool.result"
                    || !p["correlation_facts"]["tool_name"]
                        .as_str()
                        .is_some_and(|name| self.purpose.permits_tool(name))
                    || self.run.is_none()
                    || command != self.command.as_deref()
                    || p["run_stream"]["id"].as_str() != self.run.as_deref()
                {
                    return Err(ExecError::Incomplete);
                }
            }
            _ => (),
        }
        if self.purpose != Purpose::Echo && event.starts_with("task.lifecycle.") {
            self.activity.accept(
                event,
                p,
                self.command.as_deref(),
                self.run.as_deref(),
                self.purpose,
            )?;
        }
        Ok(())
    }
}

pub fn verify_echo(stdout: &[u8]) -> Result<(), ExecError> {
    if stdout.len() > 1024 * 1024 {
        return Err(ExecError::Capacity);
    }
    let text = std::str::from_utf8(stdout).map_err(|_| ExecError::Malformed)?;
    let mut state = SingleRun::default();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        if line.encode_utf16().count() > 512 * 1024 {
            return Err(ExecError::Capacity);
        }
        state.accept(serde_json::from_str(line).map_err(|_| ExecError::Malformed)?)?;
    }
    if state.terminal.as_deref() == Some("completed") {
        Ok(())
    } else {
        Err(ExecError::Incomplete)
    }
}

/// Per-turn evidence for the bounded, sessionless exec modes.
/// The launcher owns argv, pinned identities, cancellation and process cleanup.
#[derive(Clone, Copy)]
pub enum RestrictedMode {
    Plan,
    Prediction,
    ChatNoShell,
}

pub struct RestrictedTurnFold {
    run: SingleRun,
    bytes: usize,
    failure: Option<ExecError>,
}

impl RestrictedTurnFold {
    pub fn new(mode: RestrictedMode, expected_model: Option<&str>) -> Self {
        Self {
            run: SingleRun {
                purpose: match mode {
                    RestrictedMode::Plan => Purpose::Plan,
                    RestrictedMode::Prediction => Purpose::Prediction,
                    RestrictedMode::ChatNoShell => Purpose::ChatNoShell,
                },
                expected_model: expected_model.map(str::to_owned),
                ..Default::default()
            },
            bytes: 0,
            failure: None,
        }
    }

    /// An error retires this fold, even if a caller supplies later valid records.
    pub fn accept(&mut self, line: &[u8]) -> Result<(), ExecError> {
        if let Some(error) = self.failure {
            return Err(error);
        }
        let result = self.accept_line(line);
        if let Err(error) = result {
            self.failure = Some(error);
        }
        result
    }

    fn accept_line(&mut self, line: &[u8]) -> Result<(), ExecError> {
        self.bytes = self
            .bytes
            .checked_add(line.len())
            .ok_or(ExecError::Capacity)?;
        if self.bytes > 4 * 1024 * 1024 {
            return Err(ExecError::Capacity);
        }
        let text = std::str::from_utf8(line).map_err(|_| ExecError::Malformed)?;
        if text.encode_utf16().count() > 512 * 1024 {
            return Err(ExecError::Capacity);
        }
        if !text.trim().is_empty() {
            self.run
                .accept(serde_json::from_str(text).map_err(|_| ExecError::Malformed)?)?;
        }
        Ok(())
    }

    /// Only complete, identity-checked records contribute to this received text.
    pub fn received_text(&self) -> &str { &self.run.text }

    pub fn observed(&self) -> Option<Value> {
        let r = &self.run;
        Some(
            json!({"nativeSessionId":r.session.as_ref()?,"commandId":r.command.as_ref()?,
            "runId":r.run.as_ref()?,"inputAccepted":r.input_accepted}),
        )
    }

    /// The caller must have observed ordinary root exit and reaped all descendants.
    pub fn finish(mut self, exit_code: u32) -> Result<Value, ExecError> {
        if let Some(error) = self.failure {
            return Err(error);
        }
        let r = &mut self.run;
        let terminal = r.terminal.as_deref().ok_or(ExecError::Incomplete)?;
        if (terminal == "completed") != (exit_code == 0)
            || terminal == "completed" && r.model.is_none()
        {
            return Err(ExecError::Incomplete);
        }
        Ok(
            json!({"nativeSessionId":r.session.as_ref().ok_or(ExecError::Incomplete)?,
            "commandId":r.command.as_ref().ok_or(ExecError::Incomplete)?,
            "runId":r.run.as_ref().ok_or(ExecError::Incomplete)?,
            "inputAccepted":r.input_accepted,"modelId":r.model,"providerId":r.model.as_ref().map(|_|"meta"),
            "text":r.text,"reason":r.reason,"terminal":terminal,"usage":r.usage,
            "activity":r.activity.finish(terminal),"exitCode":exit_code,"cleanup":"confirmed"}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn echo_accepts_only_the_correlated_completed_run() {
        let frame = |index, event, body| {
            json!({"schema_version":1,"payload_schema_version":1,"id":format!("e{index}"),
            "stream":{"kind":"session","id":"s"},"sequence":index,"recorded_at":index,"record_type":"event",
            "durability":"durable","causation_id":"cmd","payload_type":event,"payload":body})
        };
        let linked = json!({"kind":"run","id":"run"});
        let rows = vec![
            frame(
                1,
                "runtime.command.accepted",
                json!({"kind":"command_accepted","command_kind":"turn.submit","command_id":"cmd"}),
            ),
            frame(
                2,
                "session.run.linked",
                json!({"kind":"session_run_linked","command_id":"cmd","run_stream":linked}),
            ),
            frame(
                3,
                "run.model.configured",
                json!({"kind":"run_model_configured","command_id":"cmd","run_stream":linked,"provider_id":"echo","model_id":"echo"}),
            ),
            frame(
                4,
                "run.lifecycle.started",
                json!({"kind":"run_started","command_id":"cmd","run_stream":linked}),
            ),
            frame(
                5,
                "run.terminal.completed",
                json!({"kind":"run_terminal","command_id":"cmd","run_stream":linked,"terminal":"completed","text":"fixture ✓"}),
            ),
        ];
        let verify = |events: &[Value]| {
            verify_echo(
                events
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\r\n")
                    .as_bytes(),
            )
        };
        assert_eq!(verify(&rows), Ok(()));
        assert_eq!(verify(&rows[..4]), Err(ExecError::Incomplete));
        let mut other = rows.clone();
        other[2]["payload"]["provider_id"] = json!("meta");
        assert_eq!(verify(&other), Err(ExecError::WrongOwner));
        other = rows.clone();
        other[4]["payload"]["event"] = json!({"policy_decision":"ask:human"});
        assert_eq!(verify(&other), Err(ExecError::Interactive));
        other = rows.clone();
        other[4]["stream"]["id"] = json!("other-session");
        assert_eq!(verify(&other), Err(ExecError::WrongOwner));
        other = rows;
        other[4]["sequence"] = json!(7);
        assert_eq!(verify(&other), Err(ExecError::Malformed));
    }
}
#[cfg(test)]
mod restricted_tests {
    use super::*;
    // The fixture keeps the event shapes of the pinned CLI. This subset has
    // neither external tools nor a retained conversation.
    fn records() -> Vec<Value> {
        let mut rows = Vec::new();
        let captured = include_str!("../../../../test/fixtures/native-mcp-startup.jsonl");
        for line in captured.lines() {
            let mut row: Value = serde_json::from_str(line).unwrap();
            let event = row["payload_type"].as_str().unwrap();
            if rows.len() > 5
                && !matches!(
                    event,
                    "run.usage" | "run.output.delta" | "run.terminal.completed"
                )
            {
                continue;
            }
            if matches!(event, "task.stream.linked" | "task.lifecycle.proposed") {
                continue;
            }
            if event.starts_with("task.lifecycle.") {
                continue;
            }
            let session = row["stream"]["kind"] == "session";
            row["sequence"] = json!(
                rows.iter()
                    .filter(|r: &&Value| (r["stream"]["kind"] == "session") == session)
                    .count()
                    + 1
            );
            rows.push(row);
        }
        rows
    }
    fn feed(rows: &[Value], model: Option<&str>) -> Result<Value, ExecError> {
        let mut f = RestrictedTurnFold::new(RestrictedMode::Plan, model);
        for row in rows {
            f.accept(row.to_string().as_bytes())?;
        }
        f.finish(0)
    }
    #[test]
    fn restricted_chat_accepts_only_owned_file_and_search_results() {
        let mut rows = records();
        rows.retain(|r| r["payload_type"] != "tool.result");
        let tool: Value = include_str!("../../../../test/fixtures/native-mcp-startup.jsonl")
            .lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap())
            .find(|r| r["payload_type"] == "tool.result")
            .unwrap();
        let index = rows
            .iter()
            .position(|r| r["payload_type"] == "run.terminal.completed")
            .unwrap();
        rows.insert(index, tool);
        for i in 0..rows.len() {
            let stream = rows[i]["stream"]["kind"].clone();
            rows[i]["sequence"] = json!(
                1 + rows[..i]
                    .iter()
                    .filter(|r| r["stream"]["kind"] == stream)
                    .count()
            );
        }
        let feed = |mode, rows: &[Value]| -> Result<Value, ExecError> {
            let mut fold = RestrictedTurnFold::new(mode, None);
            for row in rows {
                fold.accept(row.to_string().as_bytes())?;
            }
            fold.finish(0)
        };
        for tool in ["write_file", "web_search", "read_file", "search"] {
            rows[index]["payload"]["correlation_facts"]["tool_name"] = json!(tool);
            assert_eq!(
                feed(RestrictedMode::ChatNoShell, &rows).unwrap()["terminal"],
                "completed"
            );
            assert_eq!(
                feed(RestrictedMode::Plan, &rows).is_ok(),
                matches!(tool, "read_file" | "search")
            );
        }
        rows[index]["payload"]["correlation_facts"]["tool_name"] = json!("shell");
        assert!(feed(RestrictedMode::ChatNoShell, &rows).is_err());
        rows[index]["payload_type"] = json!("approval.request");
        assert_eq!(
            feed(RestrictedMode::ChatNoShell, &rows),
            Err(ExecError::Interactive)
        );
        rows[index]["payload_type"] = json!("tool.result");
        rows[index]["payload"]["correlation_facts"]["tool_name"] = json!("write_file");
        rows[index]["payload"]["command_id"] = json!("other-command");
        assert_eq!(
            feed(RestrictedMode::ChatNoShell, &rows),
            Err(ExecError::WrongOwner)
        );
    }

    #[test]
    fn restricted_turn_keeps_actual_meta_identity_and_admission() {
        let mut rows = records();
        rows.retain(|r| r["payload_type"] != "tool.result");
        for i in 0..rows.len() {
            let stream = rows[i]["stream"]["kind"].clone();
            rows[i]["sequence"] = json!(
                rows[..i]
                    .iter()
                    .filter(|r| r["stream"]["kind"] == stream)
                    .count()
                    + 1
            );
        }
        let output = feed(&rows, None).unwrap();
        assert_eq!(output["terminal"], "completed");
        assert_eq!(output["inputAccepted"], true);
        assert_eq!(output["providerId"], "meta");
        assert_eq!(
            output["text"],
            rows.iter()
                .find(|r| r["payload_type"] == "run.terminal.completed")
                .unwrap()["payload"]["text"]
        );
        assert_eq!(feed(&rows, Some("unselected")), Err(ExecError::WrongOwner));
        let mut rejected = RestrictedTurnFold::new(RestrictedMode::Prediction, None);
        for row in &rows[..4] {
            rejected.accept(row.to_string().as_bytes()).unwrap();
        }
        assert!(rejected.accept(rows[1].to_string().as_bytes()).is_err());
        assert!(rejected.finish(0).is_err());
    }
}
