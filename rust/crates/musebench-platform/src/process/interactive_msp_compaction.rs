use super::*;
use crate::ordinary_profile::PendingCompaction;
use musebench_core::msp_handshake::CompactionView;

/// A snapshot produced by the actual held peer. The window can display it but
/// cannot manufacture an eligible terminal turn or any recorded outcome.
#[derive(Clone, Debug)]
pub struct InteractiveCompaction {
    actor: Arc<()>,
    session: String,
    view: CompactionView,
}
impl InteractiveCompaction {
    pub(super) fn observed(shared: &Shared, session: &str, view: CompactionView) -> Self {
        Self {
            actor: shared.actor.clone(),
            session: session.to_owned(),
            view,
        }
    }
    pub fn view(&self) -> &CompactionView {
        &self.view
    }
    pub fn session(&self) -> &str {
        &self.session
    }
    pub(crate) fn from_peer(&self, peer: &InteractiveMspSession) -> bool {
        Arc::ptr_eq(&self.actor, &peer.shared.actor) && self.session == peer.opened.session_id
    }
}
impl InteractiveMspSession {
    pub fn compact_admitted(
        &self,
        p: &PendingCompaction,
        deadline: Instant,
    ) -> Result<InteractiveCompaction, ProcessError> {
        if !p.target().from_peer(self)
            || self.opened.active_turn_id() != Some(p.turn())
            || self.opened.command_id != p.opening()
            || self.opened.task != p.task()
            || self.opened.project != p.project()
        {
            return Err(ProcessError::Rejected);
        }
        let token = p.claim().map_err(|_| ProcessError::Rejected)?;
        self.request(
            deadline,
            |reply| Operation::Compact {
                token: Some(token),
                session: self.opened.session_id.clone(),
                turn: p.turn().into(),
                command: p.command().into(),
                reply,
            },
            || Err(ProcessError::Disconnected),
        )
    }
}
