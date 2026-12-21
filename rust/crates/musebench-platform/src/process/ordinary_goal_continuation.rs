use super::*;
use crate::ordinary_profile::{OrdinaryProfile, SavedExecResult, SavedGoalReview};
use crate::windows_services::VerifiedGoalNode;
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "ordinary_goal_wire.rs"]
mod wire;
pub use wire::ReviewedGoalEndpoint;
pub struct SavedGoalContinuation {
    wire: Option<crate::ordinary_profile::restricted_wire::RestrictedWire>,
    review: SavedGoalReview,
    checks: GoalValidationReview,
    connection: Arc<SavedRestrictedConnection>,
}
#[derive(Debug)]
pub struct SavedGoalOutcome {
    pub driver_id: String,
    pub last_prompt_id: Option<String>,
    pub reason: String,
}

impl SavedGoalContinuation {
    #[allow(clippy::too_many_arguments)]
    pub fn review(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        connection: Arc<SavedRestrictedConnection>,
        node: Arc<VerifiedGoalNode>,
        selection: &str,
        rounds: u8,
        minutes: u8,
        deadline: Instant,
    ) -> Result<Self, SavedTurnError> {
        let review =
            SavedGoalReview::load(profile.clone(), project, task, rounds, minutes, deadline)?;
        if !connection.matches_goal(&profile, project, task, &review.workspace_root) {
            return Err(SavedTurnError::Stale);
        }
        let checks = GoalValidationReview::capture(
            profile,
            project,
            task,
            node,
            selection,
            &review.scripts,
            deadline,
        )
        .map_err(|_| SavedTurnError::Invalid)?;
        let wire = crate::ordinary_profile::restricted_wire::RestrictedWire::new(
            wire::DRIVER_METHOD,
            wire::GRANT,
            project,
            task,
            serde_json::json!({"maxRounds":rounds,"minutes":minutes}),
        )
        .map_err(|_| SavedTurnError::Invalid)?;
        Ok(Self {
            wire: Some(wire),
            review,
            checks,
            connection,
        })
    }
    pub fn objective(&self) -> &str {
        &self.review.objective
    }
    pub fn declaration(&self) -> &serde_json::Value {
        self.checks.declaration()
    }
    pub fn budget(&self) -> (u8, u8) {
        self.review.budget()
    }
    pub fn run(
        self,
        cancel: &AtomicBool,
        progress: impl FnMut(String),
    ) -> Result<SavedGoalOutcome, SavedTurnError> {
        wire::run(self, cancel, progress)
    }
    pub(super) fn run_issued(
        self,
        cancel: &AtomicBool,
        mut progress: impl FnMut(String),
        started: impl FnOnce(serde_json::Value, u64),
    ) -> Result<SavedGoalOutcome, SavedTurnError> {
        let db_deadline = || Instant::now() + Duration::from_secs(8);
        let (profile, project, task, root) = self.review.scope();
        if cancel.load(Ordering::Acquire)
            || !self.connection.matches_goal(&profile, project, task, root)
        {
            return Err(SavedTurnError::Stale);
        }
        self.checks
            .verify(db_deadline())
            .map_err(|_| SavedTurnError::Stale)?;
        let mut goal = self.review.arm(db_deadline())?;
        let (receipt, epoch) = goal
            .start_receipt(db_deadline())
            .map_err(|_| SavedTurnError::Unconfirmed)?;
        started(receipt, epoch);
        let lifetime = goal.deadline();
        let stopped = || {
            if cancel.load(Ordering::Acquire) {
                Some("Paused by you")
            } else if Instant::now() >= lifetime {
                Some("Time budget reached")
            } else {
                None
            }
        };
        let mut last = None;
        let mut round = 0;
        let reason = (|| -> Result<&'static str, SavedTurnError> {
            loop {
                if let Some(reason) = stopped() {
                    return Ok(reason);
                }
                self.checks
                    .verify(db_deadline().min(lifetime))
                    .map_err(|_| SavedTurnError::Stale)?;
                round += 1;
                let (turn, post) = goal.turn(db_deadline())?;
                progress(format!("Running goal round {round}."));
                let result: SavedExecResult = self.connection.run(turn, cancel, |_| {})?;
                goal.accept_post(post, db_deadline())?;
                last = Some(result.prompt_id);
                if let Some(reason) = stopped() {
                    return Ok(reason);
                }
                if result.result != "completed"
                    || result.acceptance != "accepted"
                    || !result.cleanup_confirmed
                {
                    return Ok("Run outcome is not confirmed; inspect the session");
                }
                let rev = goal.begin_checks(db_deadline())?;
                for index in 0..goal.count() {
                    if let Some(reason) = stopped() {
                        return Ok(reason);
                    }
                    let script = &self.checks.declaration()["scripts"][index];
                    let name = script["name"].as_str().ok_or(SavedTurnError::Invalid)?;
                    let command = script["command"].as_str().ok_or(SavedTurnError::Invalid)?;
                    self.checks
                        .verify(db_deadline().min(lifetime))
                        .map_err(|_| SavedTurnError::Stale)?;
                    let id = goal.start_check(index, command, &rev, db_deadline())?;
                    progress(format!("Checking {name} after goal round {round}."));
                    let until = lifetime.min(Instant::now() + Duration::from_secs(120));
                    let selected = goal.check_fence();
                    let check = self.checks.run_script_checked(index, cancel, until, || {
                        selected() && self.connection.goal_connected()
                    });
                    let (status, code, log, cleanup) = match &check {
                        Ok(v) if v.script == name => (
                            match v.status {
                                GoalCheckStatus::Passed => "passed",
                                GoalCheckStatus::Failed | GoalCheckStatus::TimedOut => "failed",
                                GoalCheckStatus::Stale => "stale",
                                GoalCheckStatus::Stopped => "cancelled",
                            },
                            v.exit_code,
                            v.log.as_str(),
                            v.cleanup_confirmed,
                        ),
                        _ => ("unknown", None, "", false),
                    };
                    let saved =
                        goal.end_check(index, &id, status, code, log, cleanup, db_deadline())?;
                    if let Some(reason) = stopped() {
                        return Ok(reason);
                    }
                    if saved != "passed" {
                        break;
                    }
                }
                if let Some(reason) = goal.after_checks(db_deadline())? {
                    return Ok(reason);
                }
            }
        })();
        let message = match reason {
            Ok(message) => message,
            Err(SavedTurnError::Stale) => {
                stopped().unwrap_or("Validation unavailable, cancelled or stale")
            }
            Err(_) => "Run outcome is not confirmed; inspect the session",
        };
        goal.pause(message, db_deadline())
            .map_err(|_| SavedTurnError::Unconfirmed)?;
        Ok(SavedGoalOutcome {
            driver_id: goal.id().into(),
            last_prompt_id: last,
            reason: message.into(),
        })
    }
}
