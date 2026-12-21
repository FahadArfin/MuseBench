// Private UI-thread mailbox. Only the registered editor owner polls the service.
// This slot stores one exact observer receipt; it has no wire/page capability.
use std::{cell::RefCell, rc::Rc};
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Scope {
    pub generation: String,
    pub view_id: String,
    pub epoch: u64,
}
struct State<P> {
    scope: Scope,
    expected: Option<u64>,
    retired: Option<u64>,
    receipt: Option<P>,
    closed: bool,
    unknown: bool,
}
pub(crate) struct ReceiptMailbox<P> {
    state: Rc<RefCell<State<P>>>,
}
impl<P> Clone for ReceiptMailbox<P> {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
        }
    }
}
impl<P> ReceiptMailbox<P> {
    pub fn new(scope: Scope) -> Result<Self, &'static str> {
        let identity = |value: &str| {
            !value.is_empty()
                && value.len() <= 128
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        };
        if !identity(&scope.generation)
            || !identity(&scope.view_id)
            || scope.epoch == 0
            || scope.epoch > 9_007_199_254_740_991
        {
            return Err("Observer mailbox scope invalid");
        }
        Ok(Self {
            state: Rc::new(RefCell::new(State {
                scope,
                expected: None,
                retired: None,
                receipt: None,
                closed: false,
                unknown: false,
            })),
        })
    }
    pub fn can_admit(&self) -> bool {
        let state = self.state.borrow();
        !state.closed && !state.unknown && state.expected.is_none() && state.receipt.is_none()
    }
    pub fn admit(&self, generation: &str, id: u64) -> Result<(), &'static str> {
        if !self.can_admit() {
            return Err("Observer read already pending or closed");
        }
        let mut state = self.state.borrow_mut();
        if generation != state.scope.generation
            || id == 0
            || state.retired.is_some_and(|old| id <= old)
        {
            state.unknown = true;
            return Err("Observer ticket is stale or foreign");
        }
        state.expected = Some(id);
        Ok(())
    }
    pub fn route(
        &self,
        current: Option<&Scope>,
        generation: &str,
        id: u64,
        payload: P,
    ) -> Result<Option<P>, &'static str> {
        let mut state = self.state.borrow_mut();
        if state.expected != Some(id) && state.retired != Some(id) {
            return Ok(Some(payload));
        }
        if state.closed
            || state.unknown
            || current != Some(&state.scope)
            || generation != state.scope.generation
            || state.expected != Some(id)
            || state.receipt.is_some()
        {
            state.unknown = true;
            return Err("Observer receipt is stale, duplicated, or revoked");
        }
        state.receipt = Some(payload);
        Ok(None)
    }
    pub fn take(&self) -> Result<Option<P>, &'static str> {
        let mut state = self.state.borrow_mut();
        if state.unknown {
            return Err("Observer mailbox outcome unknown");
        }
        if let Some(receipt) = state.receipt.take() {
            state.retired = state.expected.take();
            Ok(Some(receipt))
        } else {
            Ok(None)
        }
    }
    pub fn pending(&self) -> bool {
        let state = self.state.borrow();
        state.expected.is_some() || state.receipt.is_some()
    }
    pub fn unknown(&self) -> bool {
        self.state.borrow().unknown
    }
    pub fn settled(&self) -> bool {
        let state = self.state.borrow();
        !state.unknown && state.expected.is_none() && state.receipt.is_none()
    }
    pub fn close(&self) {
        let mut state = self.state.borrow_mut();
        state.closed = true;
        if state.expected.is_some() || state.receipt.is_some() {
            state.unknown = true;
        }
    }
    pub fn owner_closed(&self) {
        let mut state = self.state.borrow_mut();
        state.closed = true;
        state.unknown = true;
    }
    pub fn fail(&self) {
        self.state.borrow_mut().unknown = true;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn scope() -> Scope {
        Scope {
            generation: "actual-generation".into(),
            view_id: "actual-view".into(),
            epoch: 4,
        }
    }
    fn mailbox() -> ReceiptMailbox<&'static str> {
        ReceiptMailbox::new(scope()).unwrap()
    }
    #[test]
    fn only_owner_pump_routes_observer_receipt_without_consuming_ui_replies() {
        let box_ = mailbox();
        box_.admit("actual-generation", 11).unwrap();
        assert_eq!(
            box_.route(Some(&scope()), "actual-generation", 10, "ui reply")
                .unwrap(),
            Some("ui reply")
        );
        assert!(box_.take().unwrap().is_none());
        assert!(box_.pending());
        assert_eq!(
            box_.route(Some(&scope()), "actual-generation", 11, "observer reply")
                .unwrap(),
            None
        );
        assert_eq!(box_.take().unwrap(), Some("observer reply"));
        assert!(!box_.pending());
        assert!(box_.settled());
    }
    #[test]
    fn stale_generation_view_epoch_and_revoked_source_never_prove_read() {
        for wrong in [
            None,
            Some(Scope {
                generation: "foreign".into(),
                ..scope()
            }),
            Some(Scope {
                view_id: "foreign".into(),
                ..scope()
            }),
            Some(Scope {
                epoch: 5,
                ..scope()
            }),
        ] {
            let box_ = mailbox();
            box_.admit("actual-generation", 11).unwrap();
            assert!(box_
                .route(wrong.as_ref(), "actual-generation", 11, "stale")
                .is_err());
            assert!(box_.take().is_err());
            assert!(!box_.settled());
        }
        let box_ = mailbox();
        box_.admit("actual-generation", 11).unwrap();
        assert!(box_
            .route(Some(&scope()), "old-generation", 11, "foreign generation")
            .is_err());
        assert!(box_.take().is_err());
    }
    #[test]
    fn unknown_ticket_is_returned_to_original_owner_for_its_existing_rejection() {
        let box_ = mailbox();
        box_.admit("actual-generation", 11).unwrap();
        assert_eq!(
            box_.route(Some(&scope()), "actual-generation", 999, "unknown")
                .unwrap(),
            Some("unknown")
        );
        assert!(box_.pending());
        assert!(box_.take().unwrap().is_none());
    }
    #[test]
    fn one_pending_one_receipt_bound_and_duplicate_delivery_remain_unknown() {
        let box_ = mailbox();
        box_.admit("actual-generation", 11).unwrap();
        assert!(box_.admit("actual-generation", 12).is_err());
        box_.route(Some(&scope()), "actual-generation", 11, "first")
            .unwrap();
        assert!(box_
            .route(Some(&scope()), "actual-generation", 11, "duplicate")
            .is_err());
        assert!(box_.take().is_err());
        assert!(!box_.settled());
    }
    #[test]
    fn consumed_receipt_replay_is_not_reinterpreted_as_an_owner_reply() {
        let box_ = mailbox();
        box_.admit("actual-generation", 11).unwrap();
        box_.route(Some(&scope()), "actual-generation", 11, "first")
            .unwrap();
        assert_eq!(box_.take().unwrap(), Some("first"));
        assert!(box_
            .route(Some(&scope()), "actual-generation", 11, "late replay")
            .is_err());
        assert!(!box_.settled());
    }
    #[test]
    fn closing_or_abandoning_pending_read_never_claims_a_clean_mailbox() {
        let box_ = mailbox();
        box_.admit("actual-generation", 11).unwrap();
        box_.close();
        assert!(box_.take().is_err());
        assert!(!box_.settled());
        assert!(box_.admit("actual-generation", 12).is_err());
        let clean = mailbox();
        clean.close();
        assert!(clean.settled());
        assert!(clean.admit("actual-generation", 12).is_err());
    }
    #[test]
    fn cloned_receivers_share_exact_bounded_slot_without_a_second_service_poll() {
        let owner = mailbox();
        let receiver = owner.clone();
        receiver.admit("actual-generation", 11).unwrap();
        owner
            .route(Some(&scope()), "actual-generation", 11, "real reply")
            .unwrap();
        assert_eq!(receiver.take().unwrap(), Some("real reply"));
        assert!(owner.settled());
    }
    #[test]
    fn owner_loss_with_pending_read_is_immediately_terminal() {
        let box_ = mailbox();
        box_.admit("actual-generation", 11).unwrap();
        box_.owner_closed();
        assert!(box_.take().is_err());
        assert!(!box_.settled());
        assert!(box_.admit("actual-generation", 12).is_err());
    }
    #[test]
    fn owner_loss_with_buffered_receipt_cannot_release_snapshot() {
        let box_ = mailbox();
        box_.admit("actual-generation", 11).unwrap();
        box_.route(Some(&scope()), "actual-generation", 11, "buffered")
            .unwrap();
        box_.owner_closed();
        assert!(box_.take().is_err());
        assert!(!box_.settled());
    }
    #[test]
    fn owner_loss_when_idle_cannot_admit_later_read() {
        let box_ = mailbox();
        box_.owner_closed();
        assert!(box_.take().is_err());
        assert!(!box_.settled());
        assert!(box_.admit("actual-generation", 11).is_err());
    }
}
