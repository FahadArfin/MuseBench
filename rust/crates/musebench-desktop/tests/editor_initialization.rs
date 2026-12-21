//! Pure production initialization scheduler tests. No COM/GPU or native success is simulated.
#[path = "../src/editor_initialization.rs"]
mod editor_initialization;
use editor_initialization::{
    CleanupState, InitializationCleanup, InitializationPoll, InitializationState,
    InitializationTask,
};
use std::{
    cell::{Cell, RefCell},
    future::Future,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll},
};

#[derive(Clone)]
struct Lease {
    log: Rc<RefCell<Vec<&'static str>>>,
    state: Rc<Cell<CleanupState>>,
}
impl Lease {
    fn new() -> Self {
        Self {
            log: Rc::new(RefCell::new(vec![])),
            state: Rc::new(Cell::new(CleanupState::Pending)),
        }
    }
}
impl InitializationCleanup for Lease {
    fn cancel(&self) {
        self.log.borrow_mut().push("cancel");
    }
    fn cleanup_state(&self) -> CleanupState {
        self.state.get()
    }
}
struct HeldPending(Rc<RefCell<Vec<&'static str>>>);
impl Future for HeldPending {
    type Output = Result<u32, &'static str>;
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Pending
    }
}
impl Drop for HeldPending {
    fn drop(&mut self) {
        self.0.borrow_mut().push("future-drop");
    }
}
struct NativeResult(Rc<RefCell<Vec<&'static str>>>);
impl Drop for NativeResult {
    fn drop(&mut self) {
        self.0.borrow_mut().push("native-result-drop");
    }
}

#[test]
fn readiness_before_budget_transfers_exactly_once_and_never_cancels() {
    let lease = Lease::new();
    let mut task = InitializationTask::new(
        std::future::ready(Ok::<_, &'static str>(41u32)),
        lease.clone(),
    );
    assert!(matches!(
        task.poll(|| 14_999, false),
        InitializationPoll::Ready(41)
    ));
    assert_eq!(task.state(), InitializationState::Ready);
    assert!(matches!(
        task.poll(|| 15_001, true),
        InitializationPoll::Finished
    ));
    assert!(lease.log.borrow().is_empty());
}
#[test]
fn exact_deadline_cancels_before_dropping_pending_future_and_never_retries() {
    let lease = Lease::new();
    let mut task = InitializationTask::new(HeldPending(lease.log.clone()), lease.clone());
    assert!(matches!(
        task.poll(|| 14_999, false),
        InitializationPoll::Pending
    ));
    assert!(matches!(
        task.poll(|| 15_000, false),
        InitializationPoll::TimedOut
    ));
    assert_eq!(&*lease.log.borrow(), &["cancel", "future-drop"]);
    assert!(matches!(
        task.poll(|| 15_001, false),
        InitializationPoll::Finished
    ));
    assert_eq!(&*lease.log.borrow(), &["cancel", "future-drop"]);
    assert_eq!(task.close_state(), CleanupState::Pending);
}
#[test]
fn ready_result_crossing_deadline_is_disposed_after_cancel_instead_of_exposed() {
    let lease = Lease::new();
    let value = NativeResult(lease.log.clone());
    let mut task = InitializationTask::new(
        std::future::ready(Ok::<_, &'static str>(value)),
        lease.clone(),
    );
    let clock_calls = Cell::new(0);
    assert!(matches!(
        task.poll(
            || {
                let n = clock_calls.get();
                clock_calls.set(n + 1);
                if n == 0 {
                    14_999
                } else {
                    15_000
                }
            },
            false
        ),
        InitializationPoll::TimedOut
    ));
    assert_eq!(&*lease.log.borrow(), &["cancel", "native-result-drop"]);
    assert_eq!(task.state(), InitializationState::TimedOut);
}
#[test]
fn close_admission_cancels_once_before_any_native_result_can_be_published() {
    let lease = Lease::new();
    let mut task = InitializationTask::new(
        std::future::ready(Ok::<_, &'static str>(NativeResult(lease.log.clone()))),
        lease.clone(),
    );
    assert!(matches!(
        task.poll(|| 1, true),
        InitializationPoll::Cancelled
    ));
    assert_eq!(&*lease.log.borrow(), &["cancel", "native-result-drop"]);
    assert!(matches!(
        task.poll(|| 2, false),
        InitializationPoll::Finished
    ));
}
#[test]
fn real_cleanup_receipt_controls_close_after_future_has_gone() {
    let lease = Lease::new();
    let mut task = InitializationTask::new(HeldPending(lease.log.clone()), lease.clone());
    assert_eq!(task.close_state(), CleanupState::Pending);
    task.cancel();
    assert_eq!(task.close_state(), CleanupState::Pending);
    lease.state.set(CleanupState::Unknown);
    assert_eq!(task.close_state(), CleanupState::Unknown);
    lease.state.set(CleanupState::Settled);
    assert_eq!(task.close_state(), CleanupState::Settled);
}
#[test]
fn native_failure_is_reported_once_and_cannot_imply_successful_cleanup() {
    let lease = Lease::new();
    let mut task = InitializationTask::<u32, _, _>::new(
        std::future::ready(Err("native_hresult")),
        lease.clone(),
    );
    assert!(matches!(
        task.poll(|| 1, false),
        InitializationPoll::Failed("native_hresult")
    ));
    assert_eq!(task.state(), InitializationState::Failed);
    assert_eq!(task.close_state(), CleanupState::Pending);
    assert_eq!(&*lease.log.borrow(), &["cancel"]);
    assert!(matches!(
        task.poll(|| 2, false),
        InitializationPoll::Finished
    ));
}
#[test]
fn pending_future_does_not_prevent_the_caller_from_making_progress() {
    let lease = Lease::new();
    let mut task = InitializationTask::new(HeldPending(lease.log.clone()), lease.clone());
    let mut frames = 0;
    for n in 0..100 {
        assert!(matches!(
            task.poll(|| n * 16, false),
            InitializationPoll::Pending
        ));
        frames += 1;
    }
    assert_eq!(frames, 100);
    assert!(lease.log.borrow().is_empty());
    task.cancel();
}
#[test]
fn failed_adoption_revokes_ready_authority_and_stays_gated_on_real_cleanup() {
    let lease = Lease::new();
    let mut task =
        InitializationTask::new(std::future::ready(Ok::<_, &'static str>(1)), lease.clone());
    assert!(matches!(
        task.poll(|| 1, false),
        InitializationPoll::Ready(1)
    ));
    task.reject_ready();
    assert_eq!(task.state(), InitializationState::Failed);
    assert_eq!(task.close_state(), CleanupState::Pending);
    assert_eq!(&*lease.log.borrow(), &["cancel"]);
}
