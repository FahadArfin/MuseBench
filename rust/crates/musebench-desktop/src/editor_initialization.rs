//! Foreground-only scheduling policy for one native editor initialization.
//! Native cleanup is an independent receipt: dropping a future proves nothing.
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

pub(crate) const INITIALIZATION_BUDGET_MS: u64 = 15_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CleanupState {
    Pending,
    Settled,
    Unknown,
}
pub(crate) trait InitializationCleanup {
    fn cancel(&self);
    fn cleanup_state(&self) -> CleanupState;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InitializationState {
    Pending,
    Ready,
    Failed,
    TimedOut,
    Cancelled,
}
pub(crate) enum InitializationPoll<T, E> {
    Pending,
    Ready(T),
    Failed(E),
    TimedOut,
    Cancelled,
    Finished,
}

type InitializationFuture<T, E> = Pin<Box<dyn Future<Output = Result<T, E>>>>;

pub(crate) struct InitializationTask<T, E, L: InitializationCleanup> {
    future: Option<InitializationFuture<T, E>>,
    lease: L,
    state: InitializationState,
}
impl<T, E, L: InitializationCleanup> InitializationTask<T, E, L> {
    pub(crate) fn new(future: impl Future<Output = Result<T, E>> + 'static, lease: L) -> Self {
        Self {
            future: Some(Box::pin(future)),
            lease,
            state: InitializationState::Pending,
        }
    }
    pub(crate) fn state(&self) -> InitializationState {
        self.state
    }
    pub(crate) fn close_state(&self) -> CleanupState {
        if self.state == InitializationState::Pending {
            CleanupState::Pending
        } else {
            self.lease.cleanup_state()
        }
    }
    pub(crate) fn cancel(&mut self) {
        if self.state == InitializationState::Pending {
            self.stop(InitializationState::Cancelled);
        }
    }
    pub(crate) fn reject_ready(&mut self) {
        if self.state == InitializationState::Ready {
            self.stop(InitializationState::Failed);
        }
    }
    fn stop(&mut self, state: InitializationState) {
        // Callbacks observe cancellation before dropping a receiver/buffered owner.
        self.state = state;
        self.lease.cancel();
        drop(self.future.take());
    }
    /// The caller's existing foreground timer polls this without a nested pump.
    /// Check the clock both sides of the poll: same-tick late readiness is rejected.
    pub(crate) fn poll(
        &mut self,
        mut elapsed_ms: impl FnMut() -> u64,
        close: bool,
    ) -> InitializationPoll<T, E> {
        if self.state != InitializationState::Pending {
            return InitializationPoll::Finished;
        }
        if close {
            self.stop(InitializationState::Cancelled);
            return InitializationPoll::Cancelled;
        }
        if elapsed_ms() >= INITIALIZATION_BUDGET_MS {
            self.stop(InitializationState::TimedOut);
            return InitializationPoll::TimedOut;
        }
        // The destination polls every 16ms even while hidden. Native callbacks
        // may wake this no-op waker; readiness is consumed on the next UI tick.
        let mut context = Context::from_waker(Waker::noop());
        let result = self
            .future
            .as_mut()
            .expect("pending initialization owns future")
            .as_mut()
            .poll(&mut context);
        if elapsed_ms() >= INITIALIZATION_BUDGET_MS {
            self.stop(InitializationState::TimedOut);
            drop(result);
            return InitializationPoll::TimedOut;
        }
        match result {
            Poll::Pending => InitializationPoll::Pending,
            Poll::Ready(Ok(value)) => {
                self.state = InitializationState::Ready;
                drop(self.future.take());
                InitializationPoll::Ready(value)
            }
            Poll::Ready(Err(error)) => {
                self.stop(InitializationState::Failed);
                InitializationPoll::Failed(error)
            }
        }
    }
}
impl<T, E, L: InitializationCleanup> Drop for InitializationTask<T, E, L> {
    fn drop(&mut self) {
        // Entity loss cannot leave the native request active without cancellation.
        // Callback-owned dependency leases keep exact native/profile ownership.
        self.cancel();
    }
}
