//! UI intent only: actual process-cleanup evidence comes from the owning actor.
//! No persistence confirmation, profile release, or replacement permission.
#[derive(Default)]
pub(super) struct StoppedClose {
    cleanup: Option<bool>,
    pub(super) reviewing: bool,
}
impl StoppedClose {
    pub(super) fn observe(&mut self, cleanup: bool) {
        // A second notification cannot upgrade an unknown terminal outcome.
        self.cleanup = Some(self.cleanup.unwrap_or(true) && cleanup);
        self.reviewing = false;
    }
    pub(super) fn request_review(&mut self) { self.reviewing = true; }
    pub(super) fn cancel_review(&mut self) { self.reviewing = false; }
    pub(super) fn can_exit(&self, other_owner_or_ticket: bool) -> bool {
        self.cleanup == Some(true) && self.reviewing && !other_owner_or_ticket
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_and_unconfirmed_cleanup_never_allow_discard_exit() {
        let mut close = StoppedClose::default();
        close.request_review();
        assert!(!close.can_exit(false));
        close.observe(false);
        close.request_review();
        assert!(!close.can_exit(false));
    }

    #[test]
    fn cleanup_is_not_a_save_or_automatic_exit() {
        let mut close = StoppedClose::default();
        close.observe(true);
        assert!(!close.can_exit(false));
        close.request_review();
        assert!(close.can_exit(false));
        close.cancel_review();
        assert!(!close.can_exit(false));
    }

    #[test]
    fn other_owners_and_unsettled_tickets_still_block_explicit_exit() {
        let mut close = StoppedClose::default();
        close.observe(true);
        close.request_review();
        assert!(!close.can_exit(true));
        assert!(close.can_exit(false));
    }

    #[test]
    fn stop_cannot_upgrade_an_unknown_cleanup_or_reuse_old_confirmation() {
        let mut close = StoppedClose::default();
        close.observe(false);
        close.request_review();
        close.observe(true);
        assert!(!close.can_exit(false));
        close.request_review();
        assert!(!close.can_exit(false));
    }
}
