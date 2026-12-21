//! One reviewed goal continuation over the restricted ordinary Code protocol.
use super::*;
use crate::ordinary_profile::restricted_wire::{Request, RestrictedWire};
use serde_json::Value;

pub(super) const DRIVER_METHOD: &str = "code.goal.continue";
pub(super) const GRANT: &str = "code.ordinary.restricted.goal-continue.v1";

/// Single-use endpoint attached to an already reviewed goal, connection and
/// validation owner. The caller must set cancellation on transport loss and
/// retain this endpoint until `request_with_reply` returns after cleanup.
pub struct ReviewedGoalEndpoint {
    wire: RestrictedWire,
    reviewed: Option<SavedGoalContinuation>,
    terminal: Option<Result<SavedGoalOutcome, SavedTurnError>>,
    #[cfg(test)]
    started_task: Option<Value>,
}

impl ReviewedGoalEndpoint {
    fn new(mut reviewed: SavedGoalContinuation) -> Result<Self, SavedTurnError> {
        let wire = reviewed.wire.take().ok_or(SavedTurnError::Invalid)?;
        Ok(Self {
            wire,
            reviewed: Some(reviewed),
            terminal: None,
            #[cfg(test)]
            started_task: None,
        })
    }

    pub fn generation(&self) -> &str {
        &self.wire.generation
    }

    pub fn params(&self) -> &Value {
        &self.wire.params
    }

    pub fn take_terminal(&mut self) -> Option<Result<SavedGoalOutcome, SavedTurnError>> {
        self.terminal.take()
    }

    /// Emits the committed-start response before awaiting the terminal result.
    /// `emit` must be bounded and nonblocking; false cancels the owned run.
    /// The transport must also set `cancel` if its client disconnects later.
    pub fn request_with_reply(
        &mut self,
        frame: &Value,
        cancel: &AtomicBool,
        progress: &mut impl FnMut(String),
        emit: &mut impl FnMut(&Value) -> bool,
    ) -> Result<(), crate::process::ProcessError> {
        if let Request::Reply(reply) = self.wire.admit(frame)? {
            if !emit(&reply) {
                cancel.store(true, Ordering::Release);
            }
            return Ok(());
        }
        let Some(reviewed) = self.reviewed.take() else {
            let reply = self.wire.failure(
                frame,
                "rejected",
                "stale",
                "This reviewed continuation was already used.",
            )?;
            if !emit(&reply) {
                cancel.store(true, Ordering::Release);
            }
            return Ok(());
        };
        let (profile, project, task, _) = reviewed.review.scope();
        #[cfg(test)]
        let project = project.to_owned();
        let task = task.to_owned();
        #[cfg(not(test))]
        let _ = (profile, project);
        let (rounds, _) = reviewed.review.budget();
        let mut issued = false;
        let mut start_error = None;
        #[cfg(test)]
        let mut observed_task = None;
        let terminal = reviewed.run_issued(cancel, progress, |value, epoch| {
            #[cfg(test)]
            {
                observed_task = SavedGoalReview::read_goal_task(
                    profile,
                    &project,
                    &task,
                    Instant::now() + Duration::from_secs(8),
                )
                .ok();
            }
            issued = true;
            let valid = epoch > 0
                && value.as_object().is_some_and(|o| o.len() == 5)
                && value["taskId"] == task
                && value["armed"] == true
                && value["maxRounds"] == rounds
                && value["driverId"].as_str().is_some_and(|s| !s.is_empty())
                && value["deadline"].as_u64().is_some_and(|d| d > 0);
            let reply = if valid {
                self.wire.applied(frame, epoch, value)
            } else {
                self.wire.failure(
                    frame,
                    "unknown",
                    "unknown",
                    "The committed continuation could not be verified. Review the saved goal.",
                )
            };
            match reply {
                Ok(reply) => {
                    if !emit(&reply) {
                        cancel.store(true, Ordering::Release);
                    }
                }
                Err(error) => {
                    start_error = Some(error);
                    cancel.store(true, Ordering::Release);
                }
            }
            if !valid {
                cancel.store(true, Ordering::Release);
            }
        });
        #[cfg(test)]
        {
            self.started_task = observed_task;
        }
        let result = if !issued
            && matches!(
                &terminal,
                Err(SavedTurnError::Invalid | SavedTurnError::Stale)
            ) {
            self.wire.failure(
                frame,
                "rejected",
                "stale",
                "The reviewed goal or its selected owner changed before acceptance.",
            )
        } else if !issued {
            self.wire.failure(
                frame,
                "unknown",
                "unknown",
                "The continuation could not be confirmed. Review the saved goal before retrying.",
            )
        } else {
            self.terminal = Some(terminal);
            return start_error.map_or(Ok(()), Err);
        };
        self.terminal = Some(terminal);
        let reply = result?;
        if !emit(&reply) {
            cancel.store(true, Ordering::Release);
        }
        Ok(())
    }
}

impl SavedGoalContinuation {
    /// Transfers the reviewed, single-use authority to one correlated endpoint.
    pub fn into_endpoint(self) -> Result<ReviewedGoalEndpoint, SavedTurnError> {
        ReviewedGoalEndpoint::new(self)
    }
}

#[cfg(test)]
fn fixture_line(reader: &mut impl std::io::BufRead) -> Result<Option<Vec<u8>>, SavedTurnError> {
    use std::io::{BufRead, Read};
    let mut bytes = Vec::new();
    let n = reader.take(32770).read_until(b'\n', &mut bytes)
        .map_err(|_| SavedTurnError::Unconfirmed)?;
    if n == 0 { return Ok(None); }
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
        if bytes.last() == Some(&b'\r') { bytes.pop(); }
    }
    if bytes.len() > 32768 { return Err(SavedTurnError::Invalid); }
    Ok(Some(bytes))
}

#[cfg(test)]
#[test]
fn goal_fixture_lines_are_bounded_before_allocation() {
    let mut exact = std::io::Cursor::new([vec![b'a'; 32768], b"\r\n".to_vec()].concat());
    assert_eq!(fixture_line(&mut exact).unwrap().unwrap().len(), 32768);
    let mut long = std::io::Cursor::new(vec![b'a'; 32770]);
    assert!(matches!(fixture_line(&mut long), Err(SavedTurnError::Invalid)));
    assert_eq!(long.position(), 32770);
}

#[cfg(test)]
impl SavedGoalContinuation {
    pub(crate) fn original_public_fixture(
        self,
        cancel: &AtomicBool,
        mut progress: impl FnMut(String),
    ) -> Result<SavedGoalOutcome, SavedTurnError> {
        let (profile, project, task, _) = self.review.scope();
        let project = project.to_owned();
        let task = task.to_owned();
        let before = SavedGoalReview::read_goal_task(
            profile,
            &project,
            &task,
            Instant::now() + Duration::from_secs(8),
        )
        .map_err(|_| SavedTurnError::Stale)?;
        let mut service = self.into_endpoint()?;
        let generation = service.wire.generation.clone();
        let params = service.wire.params.to_string();
        use std::io::{BufReader, Write};
        use std::process::{Command, Stdio};
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../test/fixtures/native-goal-wire-client.mjs");
        let mut child = Command::new("node")
            .arg(script)
            .args([&generation, &params])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| SavedTurnError::Invalid)?;
        let mut input = child.stdin.take().ok_or(SavedTurnError::Invalid)?;
        let output = child.stdout.take().ok_or(SavedTurnError::Invalid)?;
        // Fixture-only watchdog. Read on an owned thread so an inherited
        // stdout handle cannot block the test owner indefinitely.
        let (lines_tx, lines_rx) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut output = BufReader::new(output);
            loop {
                let line = fixture_line(&mut output);
                let terminal = !matches!(&line, Ok(Some(_)));
                if lines_tx.send(line).is_err() || terminal {
                    break;
                }
            }
        });
        let child = std::sync::Mutex::new(child);
        let done = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(30);
        let outcome = std::thread::scope(|scope| {
            struct Finish<'a>(&'a AtomicBool);
            impl Drop for Finish<'_> {
                fn drop(&mut self) { self.0.store(true, Ordering::Release); }
            }
            let _finish = Finish(&done);
            scope.spawn(|| {
                while !done.load(Ordering::Acquire) {
                    let exited = child.lock().ok()
                        .and_then(|mut c| c.try_wait().ok()).flatten().is_some();
                    if exited || Instant::now() >= deadline || cancel.load(Ordering::Acquire) {
                        cancel.store(true, Ordering::Release);
                        if !exited {
                            if let Ok(mut c) = child.lock() { let _ = c.kill(); }
                        }
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
            let mut count = 0;
            loop {
                let line = lines_rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .map_err(|_| SavedTurnError::Unconfirmed)??;
                let Some(line) = line else { break };
                if count >= 4 { return Err(SavedTurnError::Invalid); }
                let frame: Value =
                    serde_json::from_slice(&line).map_err(|_| SavedTurnError::Invalid)?;
                let mut emit = |reply: &Value| {
                    serde_json::to_writer(&mut input, reply).is_ok()
                        && writeln!(input).is_ok() && input.flush().is_ok()
                };
                if frame == serde_json::json!({"fixture":"observed-source"}) {
                    if !emit(&serde_json::json!({"before":before,"after":service.started_task})) {
                        cancel.store(true, Ordering::Release);
                        return Err(SavedTurnError::Unconfirmed);
                    }
                } else {
                    service.request_with_reply(&frame, cancel, &mut progress, &mut emit)
                        .map_err(|_| SavedTurnError::Unconfirmed)?;
                }
                count += 1;
            }
            done.store(true, Ordering::Release);
            drop(input);
            loop {
                let status = child.lock().map_err(|_| SavedTurnError::Unconfirmed)?
                    .try_wait().map_err(|_| SavedTurnError::Unconfirmed)?;
                if let Some(status) = status {
                    return if status.success() && count == 4 {
                        Ok(())
                    } else { Err(SavedTurnError::Unconfirmed) };
                }
                if Instant::now() >= deadline { return Err(SavedTurnError::Unconfirmed); }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        drop(lines_rx);
        if outcome.is_err() {
            cancel.store(true, Ordering::Release);
            if let Ok(mut child) = child.lock() {
                let _ = child.kill();
                // A failed kill is unconfirmed. Never wait while holding the
                // mutex or claim successful cleanup on this path.
                let _ = child.try_wait();
            }
        }
        outcome?;
        service.terminal.take().ok_or(SavedTurnError::Unconfirmed)?
    }
}

/// GUI calls follow the same hello and correlated one-use request as the public
/// client. The committed-start receipt and the terminal result are distinct.
pub(super) fn run(
    reviewed: SavedGoalContinuation,
    cancel: &AtomicBool,
    mut progress: impl FnMut(String),
) -> Result<SavedGoalOutcome, SavedTurnError> {
    let mut service = reviewed.into_endpoint()?;
    let hello = service
        .wire
        .hello_request()
        .map_err(|_| SavedTurnError::Invalid)?;
    let mut accepted = Value::Null;
    service
        .request_with_reply(&hello, cancel, &mut progress, &mut |value| {
            accepted = value.clone();
            true
        })
        .map_err(|_| SavedTurnError::Unconfirmed)?;
    if accepted["result"]["capabilities"]["grant"] != GRANT {
        return Err(SavedTurnError::Invalid);
    }
    let request = service
        .wire
        .submission()
        .map_err(|_| SavedTurnError::Invalid)?;
    let mut response = Value::Null;
    service
        .request_with_reply(&request, cancel, &mut progress, &mut |value| {
            response = value.clone();
            true
        })
        .map_err(|_| SavedTurnError::Unconfirmed)?;
    if response["result"]["outcome"] != "applied" {
        return match response["result"]["outcome"].as_str() {
            Some("rejected") => Err(SavedTurnError::Stale),
            _ => Err(SavedTurnError::Unconfirmed),
        };
    }
    let terminal = service
        .terminal
        .take()
        .ok_or(SavedTurnError::Unconfirmed)??;
    if response["result"]["value"]["driverId"] != terminal.driver_id {
        return Err(SavedTurnError::Unconfirmed);
    }
    Ok(terminal)
}
