use super::*;
use crate::ordinary_profile::{PendingForkLeave, PendingNativeFork};
use musebench_core::msp_fork::{ForkChild, ForkSource};
use std::fmt;
#[derive(Clone)]
pub struct ReviewedInteractiveFork {
    pub(super) actor: Arc<()>,
    pub(super) project: String,
    pub(super) task: String,
    pub(super) opening: String,
    pub(super) source: Arc<ForkSource>,
}
impl fmt::Debug for ReviewedInteractiveFork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReviewedInteractiveFork")
            .finish_non_exhaustive()
    }
}
impl ReviewedInteractiveFork {
    pub fn project_id(&self) -> &str {
        &self.project
    }
    pub fn task_id(&self) -> &str {
        &self.task
    }
    pub fn session_id(&self) -> &str {
        self.source.session()
    }
    pub fn opening_command(&self) -> &str {
        &self.opening
    }
    pub fn completed_turns(&self) -> &[String] {
        self.source.completed_turns()
    }
    fn same(&self, r: &Self) -> bool {
        Arc::ptr_eq(&self.actor, &r.actor)
            && self.project == r.project
            && self.task == r.task
            && self.opening == r.opening
            && self.source == r.source
    }
}
#[derive(Clone, Debug)]
pub struct InteractiveForkCreated {
    pub(super) review: ReviewedInteractiveFork,
    pub(super) command: String,
    pub(super) cut: Option<String>,
    pub(super) child: Option<ForkChild>,
    pub(super) reported: Option<String>,
    pub(super) status: &'static str,
    pub(super) seal: Arc<()>,
}
impl InteractiveForkCreated {
    pub fn matches_fork(&self, p: &PendingNativeFork) -> bool {
        self.review.same(p.reviewed_target())
            && self.command == p.command_id()
            && self.cut.as_deref() == p.last_turn_id()
            && p.actor_owner().matches_actor(&self.review.actor)
    }
    pub fn status(&self) -> &'static str {
        self.status
    }
    pub fn command_id(&self) -> &str {
        &self.command
    }
    pub fn child_session_id(&self) -> Option<&str> {
        self.reported.as_deref()
    }
    pub fn cut_cursor(&self) -> Option<&str> {
        self.child.as_ref().map(ForkChild::cut_cursor)
    }
}
#[derive(Clone, Debug)]
pub struct InteractiveForkRelease {
    pub(super) created: InteractiveForkCreated,
    pub(super) command: String,
    pub(super) cursor: Option<String>,
}
impl InteractiveForkRelease {
    pub fn matches_leave(&self, p: &PendingForkLeave) -> bool {
        Arc::ptr_eq(&self.created.seal, &p.created().seal)
            && self.created.command == p.fork_command_id()
            && self.command == p.command_id()
            && p.actor_owner().matches_actor(&self.created.review.actor)
    }
    pub fn status(&self) -> &'static str {
        if self.cursor.is_some() {
            "released"
        } else {
            "unknown"
        }
    }
    pub fn command_id(&self) -> &str {
        &self.command
    }
    pub fn view_cursor(&self) -> Option<&str> {
        self.cursor.as_deref()
    }
}
pub(super) enum ForkOperation {
    Review(SyncSender<Result<ReviewedInteractiveFork, ProcessError>>),
    Create {
        token: ChildDispatchToken,
        receipt: InteractiveForkCreated,
        reply: SyncSender<Result<InteractiveForkCreated, ProcessError>>,
    },
    Leave {
        token: ChildDispatchToken,
        receipt: InteractiveForkRelease,
        reply: SyncSender<Result<InteractiveForkRelease, ProcessError>>,
    },
}
impl ForkOperation {
    pub(super) fn reject(self, reason: ProcessError) {
        match self {
            Self::Review(r) => {
                let _ = r.try_send(Err(reason));
            }
            Self::Create { reply: r, .. } => {
                let _ = r.try_send(Err(reason));
            }
            Self::Leave { reply: r, .. } => {
                let _ = r.try_send(Err(reason));
            }
        }
    }
}
impl InteractiveMspSession {
    pub fn review_fork(&self, deadline: Instant) -> Result<ReviewedInteractiveFork, ProcessError> {
        self.request(
            deadline,
            |reply| Operation::Fork(ForkOperation::Review(reply)),
            || Err(ProcessError::Disconnected),
        )
    }
    pub fn owns_fork_review(&self, r: &ReviewedInteractiveFork) -> bool {
        Arc::ptr_eq(&self.shared.actor, &r.actor)
            && self.opened.project == r.project
            && self.opened.task == r.task
            && self.opened.session_id == r.session_id()
            && self.opened.command_id == r.opening
    }
    pub fn fork_admitted(
        &self,
        p: &PendingNativeFork,
        deadline: Instant,
    ) -> Result<InteractiveForkCreated, ProcessError> {
        bounded(deadline)?;
        let review = p.reviewed_target();
        if !self.owns_fork_review(review)
            || !p.actor_owner().matches_actor(&self.shared.actor)
            || !review.source.supports_cut(p.last_turn_id())
            || !musebench_core::msp_open::valid_command_id(p.command_id())
        {
            return Err(ProcessError::Rejected);
        }
        let token = p
            .take_dispatch_token()
            .map_err(|_| ProcessError::Rejected)?;
        let receipt = InteractiveForkCreated {
            review: review.clone(),
            command: p.command_id().into(),
            cut: p.last_turn_id().map(str::to_owned),
            child: None,
            reported: None,
            status: "unknown",
            seal: Arc::new(()),
        };
        self.request(
            deadline,
            |reply| {
                Operation::Fork(ForkOperation::Create {
                    token,
                    receipt: receipt.clone(),
                    reply,
                })
            },
            || Ok(receipt.clone()),
        )
    }
    pub fn leave_fork_admitted(
        &self,
        p: &PendingForkLeave,
        deadline: Instant,
    ) -> Result<InteractiveForkRelease, ProcessError> {
        bounded(deadline)?;
        let create = p.created();
        if !self.owns_fork_review(&create.review)
            || !p.actor_owner().matches_actor(&self.shared.actor)
            || create.status != "verified"
            || create.child.is_none()
            || create.command != p.fork_command_id()
            || create.command == p.command_id()
            || !musebench_core::msp_open::valid_command_id(p.command_id())
        {
            return Err(ProcessError::Rejected);
        }
        let token = p
            .take_dispatch_token()
            .map_err(|_| ProcessError::Rejected)?;
        let receipt = InteractiveForkRelease {
            created: create.clone(),
            command: p.command_id().into(),
            cursor: None,
        };
        self.request(
            deadline,
            |reply| {
                Operation::Fork(ForkOperation::Leave {
                    token,
                    receipt: receipt.clone(),
                    reply,
                })
            },
            || Ok(receipt.clone()),
        )
    }
}
