//! Private bridge from one retained owner to the fixed measurement exchange.
//! No production owner, route, or native identity admission is installed here.
use super::{
    measurement_bootstrap::{self, Channel, ParentGate, Ready},
    ProcessError,
};
use std::{
    cell::{Cell, RefCell},
    panic::{catch_unwind, AssertUnwindSafe},
    time::Instant,
};

/// The concrete production implementation must borrow its original retained
/// root/helper/Job/profile/package/channel and quarantine the entire owner on
/// unknown. A PID, record, callback or synthetic implementation is no proof.
/// Every operation uses the original pre-spawn deadline. Fence must mark the
/// same owner unavailable even when its deadline has already expired; a failed
/// fence cannot release that owner or be reported as confirmed cleanup.
pub(super) trait RetainedMeasurementOwner {
    fn write(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), ProcessError>;
    fn read(&mut self, deadline: Instant) -> Result<Option<Vec<u8>>, ProcessError>;
    fn commit_if_idle(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), ProcessError>;
    fn verify_before_commit(
        &mut self,
        ready: &Ready,
        deadline: Instant,
    ) -> Result<(), ProcessError>;
    fn fence(&mut self, deadline: Instant) -> Result<(), ProcessError>;
}
struct State<'a, O: RetainedMeasurementOwner> {
    owner: RefCell<&'a mut O>,
    deadline: Instant,
    fence_attempted: Cell<bool>,
}
impl<O: RetainedMeasurementOwner> State<'_, O> {
    fn call<T>(
        &self,
        deadline: Instant,
        f: impl FnOnce(&mut O) -> Result<T, ProcessError>,
    ) -> Result<T, ()> {
        if deadline != self.deadline || Instant::now() >= self.deadline {
            return Err(());
        }
        let mut owner = self.owner.try_borrow_mut().map_err(|_| ())?;
        f(&mut **owner).map_err(|_| ())
    }
    fn fence_once(&self) {
        if self.fence_attempted.get() {
            return;
        }
        // Borrow failures remain retryable by the outer guard; never silently
        // mark an unperformed fence as completed.
        let Ok(mut owner) = self.owner.try_borrow_mut() else {
            return;
        };
        self.fence_attempted.set(true);
        // A panic during cleanup cannot abort a concurrent unwind. The owner
        // remains the caller's object and its fence contract requires sticky
        // quarantine even when cleanup is unknown.
        let _ = catch_unwind(AssertUnwindSafe(|| owner.fence(self.deadline)));
    }
}
struct OwnedChannel<'a, 'b, O: RetainedMeasurementOwner> {
    state: &'a State<'b, O>,
}
impl<O: RetainedMeasurementOwner> Channel for OwnedChannel<'_, '_, O> {
    fn write(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), ()> {
        self.state.call(deadline, |o| o.write(bytes, deadline))
    }
    fn read(&mut self, deadline: Instant) -> Result<Option<Vec<u8>>, ()> {
        self.state.call(deadline, |o| o.read(deadline))
    }
    fn commit_if_idle(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), ()> {
        self.state
            .call(deadline, |o| o.commit_if_idle(bytes, deadline))
    }
    fn fence(&mut self) {
        self.state.fence_once();
    }
}
struct OwnedGate<'a, 'b, O: RetainedMeasurementOwner> {
    state: &'a State<'b, O>,
}
impl<O: RetainedMeasurementOwner> ParentGate for OwnedGate<'_, '_, O> {
    fn verify_before_commit(&mut self, ready: &Ready, deadline: Instant) -> Result<(), ()> {
        self.state
            .call(deadline, |o| o.verify_before_commit(ready, deadline))
    }
}
struct FenceOnDrop<'a, 'b, O: RetainedMeasurementOwner> {
    state: &'a State<'b, O>,
    armed: bool,
}
impl<O: RetainedMeasurementOwner> Drop for FenceOnDrop<'_, '_, O> {
    fn drop(&mut self) {
        if self.armed {
            self.state.fence_once();
        }
    }
}
/// Borrows exactly one owner for the complete exchange. A successful result is
/// only protocol data; real admission requires the concrete retained owner gate.
/// Every error is conservative unknown; the caller retains the original owner.
pub(super) fn exchange<O: RetainedMeasurementOwner>(
    owner: &mut O,
    raw: &mut [u8],
    generation: &str,
    child_pid: u32,
    deadline: Instant,
) -> Result<measurement_bootstrap::Ready, ProcessError> {
    let state = State {
        owner: RefCell::new(owner),
        deadline,
        fence_attempted: Cell::new(false),
    };
    let mut guard = FenceOnDrop {
        state: &state,
        armed: true,
    };
    let mut channel = OwnedChannel { state: &state };
    let mut gate = OwnedGate { state: &state };
    let result = measurement_bootstrap::exchange(
        &mut channel,
        &mut gate,
        raw,
        generation,
        child_pid,
        deadline,
    );
    if result.is_ok() {
        guard.armed = false;
    }
    result.map_err(|_| ProcessError::CleanupUnknown)
}
