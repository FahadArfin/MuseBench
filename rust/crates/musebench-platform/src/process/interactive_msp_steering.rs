use super::*;
use crate::ordinary_profile::PendingSteering;
use std::fmt;

/// Identifies this live pipe, including when another profile copied the same saved session.
#[derive(Clone, Debug)]
pub(crate) struct InteractiveTurnOwner(Arc<()>);
impl InteractiveTurnOwner {
    pub(crate) fn same(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
    pub(super) fn actor(&self) -> Arc<()> { self.0.clone() }
    pub(super) fn matches_actor(&self, actor: &Arc<()>) -> bool {
        Arc::ptr_eq(&self.0, actor)
    }
}

#[derive(Clone)]
pub struct InteractiveSteeringReceipt {
    owner: InteractiveTurnOwner,
    project: String,
    task: String,
    opening: String,
    session: String,
    turn: String,
    command: String,
    text: Arc<str>,
    pictures: Arc<[(String, String)]>,
    status: InteractiveReadStatus,
}
impl fmt::Debug for InteractiveSteeringReceipt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InteractiveSteeringReceipt")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}
impl InteractiveSteeringReceipt {
    pub fn status(&self) -> InteractiveReadStatus {
        self.status.clone()
    }
    pub fn command_id(&self) -> &str {
        &self.command
    }
    pub fn matches_steering(&self, p: &PendingSteering) -> bool {
        Arc::ptr_eq(&self.owner.0, &p.actor_owner().0)
            && self.project == p.project_id()
            && self.task == p.task_id()
            && self.opening == p.opening_command()
            && self.session == p.session_id()
            && self.turn == p.turn_id()
            && self.command == p.command_id()
            && self.text.as_ref() == p.wire_text()
            && Arc::ptr_eq(&self.pictures, p.pictures())
    }
    pub(super) fn session(&self) -> &str {
        &self.session
    }
    pub(super) fn turn(&self) -> &str {
        &self.turn
    }
    pub(super) fn text(&self) -> &str {
        &self.text
    }
    pub(super) fn pictures(&self) -> &[(String, String)] {
        &self.pictures
    }
    pub(super) fn observed(&mut self, status: InteractiveReadStatus) {
        self.status = status;
    }
}
impl InteractiveMspSession {
    pub(crate) fn turn_owner(&self) -> InteractiveTurnOwner {
        InteractiveTurnOwner(self.shared.actor.clone())
    }
    pub fn steer_admitted(
        &self,
        p: &PendingSteering,
        deadline: Instant,
    ) -> Result<InteractiveSteeringReceipt, ProcessError> {
        if !Arc::ptr_eq(&self.shared.actor, &p.actor_owner().0)
            || self.opened.project != p.project_id()
            || self.opened.task != p.task_id()
            || self.opened.command_id != p.opening_command()
            || self.opened.session_id != p.session_id()
            || self.pending_requests(deadline)?.active_turn_id.as_deref() != Some(p.turn_id())
            || !musebench_core::msp_open::valid_command_id(p.command_id())
        {
            return Err(ProcessError::Rejected);
        }
        let token = p
            .take_dispatch_token()
            .map_err(|_| ProcessError::Rejected)?;
        let receipt = InteractiveSteeringReceipt {
            owner: self.turn_owner(),
            project: p.project_id().into(),
            task: p.task_id().into(),
            opening: p.opening_command().into(),
            session: p.session_id().into(),
            turn: p.turn_id().into(),
            command: p.command_id().into(),
            text: Arc::from(p.wire_text()),
            pictures: p.pictures().clone(),
            status: InteractiveReadStatus::Unconfirmed,
        };
        self.request(
            deadline,
            |reply| Operation::Steer {
                token: Some(token),
                receipt: receipt.clone(),
                reply,
            },
            || Ok(receipt.clone()),
        )
    }
}
