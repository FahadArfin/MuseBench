//! Shared admission and retained-byte accounting for every protocol-2 lane.
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

pub const MAX_RESERVATIONS: usize = 32;
pub const MAX_RETAINED_BYTES: usize = 8 * 1024 * 1024;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetFull;
// Windows x64 provides native 64-bit atomics. Keep all accounting in one word:
// bytes [0, 24), count [24, 30), closed [30]. No thread owns this state or can
// strand a lock while paused. CAS retries are lock-free, not wait-free.
const BYTE_BITS: u32 = 24;
const BYTE_MASK: u64 = (1 << BYTE_BITS) - 1;
const COUNT_ONE: u64 = 1 << BYTE_BITS;
const COUNT_MASK: u64 = 0x3f << BYTE_BITS;
const CLOSED: u64 = 1 << 30;
const _: () = assert!(MAX_RETAINED_BYTES as u64 <= BYTE_MASK);
const _: () = assert!(MAX_RESERVATIONS as u64 <= COUNT_MASK >> BYTE_BITS);

#[derive(Default)]
pub struct SharedBudget {
    state: AtomicU64,
}
pub struct Reservation {
    budget: Arc<SharedBudget>,
    bytes: usize,
}
impl SharedBudget {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    pub fn try_reserve(self: &Arc<Self>, bytes: usize) -> Result<Reservation, BudgetFull> {
        self.reserve(bytes, false)
    }
    /// A callback and its one sequential derived operation are admitted together.
    /// Neither half can strand the other behind a subsequently full budget.
    pub(crate) fn try_reserve_pair(
        self: &Arc<Self>,
        first: usize,
        second: usize,
    ) -> Result<(Reservation, Reservation), BudgetFull> {
        let bytes = first
            .checked_add(second)
            .filter(|n| *n <= MAX_RETAINED_BYTES)
            .ok_or(BudgetFull)?;
        let mut state = self.state.load(Ordering::Acquire);
        loop {
            let count = (state & COUNT_MASK) >> BYTE_BITS;
            let retained = (state & BYTE_MASK) as usize;
            if state & CLOSED != 0
                || count + 2 > MAX_RESERVATIONS as u64
                || bytes > MAX_RETAINED_BYTES - retained
            {
                return Err(BudgetFull);
            }
            match self.state.compare_exchange_weak(
                state,
                state + 2 * COUNT_ONE + bytes as u64,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Ok((
                        Reservation {
                            budget: self.clone(),
                            bytes: first,
                        },
                        Reservation {
                            budget: self.clone(),
                            bytes: second,
                        },
                    ));
                }
                Err(current) => state = current,
            }
        }
    }
    /// Existing authenticated platform session teardown only. This never clears
    /// CLOSED and still competes for the same 32 reservations and 8 MiB.
    pub(crate) fn try_reserve_cleanup(
        self: &Arc<Self>,
        bytes: usize,
    ) -> Result<Reservation, BudgetFull> {
        self.reserve(bytes, true)
    }
    fn reserve(self: &Arc<Self>, bytes: usize, cleanup: bool) -> Result<Reservation, BudgetFull> {
        // Reject before narrowing usize or adding to the packed word.
        if bytes > MAX_RETAINED_BYTES {
            return Err(BudgetFull);
        }
        let mut state = self.state.load(Ordering::Acquire);
        loop {
            let count = (state & COUNT_MASK) >> BYTE_BITS;
            let retained = (state & BYTE_MASK) as usize;
            if (!cleanup && state & CLOSED != 0)
                || count >= MAX_RESERVATIONS as u64
                || bytes > MAX_RETAINED_BYTES - retained
            {
                return Err(BudgetFull);
            }
            // Checked bounds prevent a carry between packed fields. Admission
            // linearizes here, so a concurrent close cannot be overwritten.
            match self.state.compare_exchange_weak(
                state,
                state + COUNT_ONE + bytes as u64,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Ok(Reservation {
                        budget: self.clone(),
                        bytes,
                    });
                }
                Err(current) => state = current,
            }
        }
    }
    #[cfg(test)]
    pub fn snapshot(&self) -> (usize, usize) {
        let state = self.state.load(Ordering::Acquire);
        (
            ((state & COUNT_MASK) >> BYTE_BITS) as usize,
            (state & BYTE_MASK) as usize,
        )
    }
    pub fn is_closed(&self) -> bool {
        self.state.load(Ordering::Acquire) & CLOSED != 0
    }
    pub fn close(&self) {
        self.state.fetch_or(CLOSED, Ordering::AcqRel);
    }
}
impl Reservation {
    pub fn resize(&mut self, bytes: usize) -> Result<(), BudgetFull> {
        if bytes > MAX_RETAINED_BYTES {
            return Err(BudgetFull);
        }
        if bytes <= self.bytes {
            // Exclusive ownership guarantees these bytes remain accounted for
            // until this subtraction; no borrow into count or closed is possible.
            self.budget
                .state
                .fetch_sub((self.bytes - bytes) as u64, Ordering::AcqRel);
        } else {
            let growth = bytes - self.bytes;
            let mut state = self.budget.state.load(Ordering::Acquire);
            loop {
                let retained = (state & BYTE_MASK) as usize;
                if growth > MAX_RETAINED_BYTES - retained {
                    return Err(BudgetFull);
                }
                // Existing reservations may grow as well as shrink after close.
                match self.budget.state.compare_exchange_weak(
                    state,
                    state + growth as u64,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => break,
                    Err(current) => state = current,
                }
            }
        }
        self.bytes = bytes;
        Ok(())
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        // Reservation is neither Clone nor Copy. Its unique owner releases both
        // fields exactly once, including when a retained reply is abandoned.
        self.budget
            .state
            .fetch_sub(COUNT_ONE + self.bytes as u64, Ordering::AcqRel);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{mpsc, Barrier},
        thread,
        time::Duration,
    };
    #[test]
    fn closed_cleanup_and_callback_pairs_share_unchanged_atomic_limits() {
        let budget = SharedBudget::new();
        let held: Vec<_> = (0..31).map(|_| budget.try_reserve(1).unwrap()).collect();
        assert!(budget.try_reserve_pair(1, 1).is_err());
        assert_eq!(budget.snapshot(), (31, 31));
        budget.close();
        assert!(budget.try_reserve(0).is_err());
        assert!(budget.try_reserve_pair(0, 0).is_err());
        let cleanup = budget.try_reserve_cleanup(MAX_RETAINED_BYTES - 31).unwrap();
        assert_eq!(budget.snapshot(), (32, MAX_RETAINED_BYTES));
        assert!(budget.try_reserve_cleanup(0).is_err());
        drop(cleanup);
        drop(held);
        assert_eq!(budget.snapshot(), (0, 0));
        assert!(budget.is_closed());
    }
    #[test]
    fn cleanup_racing_close_never_exceeds_count_or_bytes_or_reopens_admission() {
        let budget = SharedBudget::new();
        let start = Arc::new(Barrier::new(5));
        let mut workers = Vec::new();
        for _ in 0..4 {
            let budget = budget.clone();
            let start = start.clone();
            workers.push(thread::spawn(move || {
                start.wait();
                budget.close();
                (0..16)
                    .filter_map(|_| budget.try_reserve_cleanup(256 * 1024).ok())
                    .collect::<Vec<_>>()
            }));
        }
        start.wait();
        let held: Vec<_> = workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect();
        assert_eq!(held.len(), 32);
        assert_eq!(budget.snapshot(), (32, MAX_RETAINED_BYTES));
        assert!(budget.try_reserve(0).is_err());
        drop(held);
        assert_eq!(budget.snapshot(), (0, 0));
        assert!(budget.is_closed());
    }

    #[test]
    fn retained_reservations_are_shared_across_lanes_and_released_only_on_consumption() {
        let budget = SharedBudget::new();
        let mut reservations = Vec::new();
        for _ in 0..32 {
            reservations.push(budget.try_reserve(100).unwrap());
        }
        assert!(budget.try_reserve(1).is_err());
        reservations[0].resize(200).unwrap();
        assert_eq!(budget.snapshot(), (32, 3300));
        reservations.pop();
        assert_eq!(budget.snapshot(), (31, 3200));
        assert!(budget.try_reserve(1).is_ok());
    }

    #[test]
    fn retained_bytes_and_reverse_reservations_cannot_overcommit() {
        let budget = SharedBudget::new();
        let mut code = budget.try_reserve(4 * 1024 * 1024).unwrap();
        let reverse = budget.try_reserve(4 * 1024 * 1024).unwrap();
        assert!(code.resize(4 * 1024 * 1024 + 1).is_err());
        assert!(budget.try_reserve(1).is_err());
        assert_eq!(budget.snapshot(), (2, 8 * 1024 * 1024));
        drop(reverse);
        assert!(code.resize(8 * 1024 * 1024).is_ok());
        budget.close();
        assert!(budget.try_reserve(0).is_err());
        // Retained terminal results can shrink even after admission closes.
        code.resize(64).unwrap();
        assert_eq!(budget.snapshot(), (1, 64));
        drop(code);
        assert_eq!(budget.snapshot(), (0, 0));
    }

    #[test]
    fn concurrent_lanes_share_all_32_slots_until_receipts_are_consumed() {
        let budget = SharedBudget::new();
        let start = Arc::new(Barrier::new(5));
        let (tx, rx) = mpsc::channel();
        let mut workers = Vec::new();
        for _ in 0..4 {
            let budget = budget.clone();
            let start = start.clone();
            let tx = tx.clone();
            workers.push(thread::spawn(move || {
                start.wait();
                let receipts: Vec<_> = (0..12)
                    .filter_map(|_| budget.try_reserve(128).ok())
                    .collect();
                tx.send(receipts).unwrap();
            }));
        }
        drop(tx);
        start.wait();
        let mut receipts = Vec::new();
        for _ in 0..4 {
            receipts.extend(rx.recv_timeout(Duration::from_secs(2)).unwrap());
        }
        for worker in workers {
            worker.join().unwrap();
        }
        // Workers have finished, but their returned receipts still own permits.
        assert_eq!(receipts.len(), 32);
        assert_eq!(budget.snapshot(), (32, 4096));
        assert!(budget.try_reserve(0).is_err());
        drop(receipts.pop());
        assert_eq!(budget.snapshot(), (31, 3968));
        let replacement = budget.try_reserve(128).unwrap();
        assert_eq!(budget.snapshot(), (32, 4096));
        drop(replacement);
        drop(receipts);
        assert_eq!(budget.snapshot(), (0, 0));
    }

    #[test]
    fn concurrent_byte_admission_and_failed_growth_preserve_live_accounting() {
        let budget = SharedBudget::new();
        let start = Arc::new(Barrier::new(5));
        let mut workers = Vec::new();
        for _ in 0..4 {
            let budget = budget.clone();
            let start = start.clone();
            workers.push(thread::spawn(move || {
                start.wait();
                budget.try_reserve(3 * 1024 * 1024).ok()
            }));
        }
        start.wait();
        let mut receipts: Vec<_> = workers
            .into_iter()
            .filter_map(|worker| worker.join().unwrap())
            .collect();
        assert_eq!(receipts.len(), 2);
        assert_eq!(budget.snapshot(), (2, 6 * 1024 * 1024));
        for receipt in &mut receipts {
            assert!(receipt.resize(6 * 1024 * 1024).is_err());
            assert_eq!(budget.snapshot(), (2, 6 * 1024 * 1024));
        }
        drop(receipts.pop());
        receipts[0].resize(8 * 1024 * 1024).unwrap();
        assert_eq!(budget.snapshot(), (1, 8 * 1024 * 1024));
        assert!(budget.try_reserve(1).is_err());
        drop(receipts);
        assert_eq!(budget.snapshot(), (0, 0));
    }

    #[test]
    fn competing_growth_keeps_the_failed_receipts_original_bytes() {
        let budget = SharedBudget::new();
        let first = budget.try_reserve(1024 * 1024).unwrap();
        let second = budget.try_reserve(1024 * 1024).unwrap();
        let start = Arc::new(Barrier::new(3));
        let mut workers = Vec::new();
        for mut receipt in [first, second] {
            let start = start.clone();
            workers.push(thread::spawn(move || {
                start.wait();
                let grew = receipt.resize(6 * 1024 * 1024).is_ok();
                (receipt, grew)
            }));
        }
        start.wait();
        let mut results: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        assert_eq!(results.iter().filter(|(_, grew)| *grew).count(), 1);
        assert_eq!(budget.snapshot(), (2, 7 * 1024 * 1024));
        let winner = results.iter().position(|(_, grew)| *grew).unwrap();
        drop(results.remove(winner));
        assert_eq!(budget.snapshot(), (1, 1024 * 1024));
        results[0].0.resize(8 * 1024 * 1024).unwrap();
        assert_eq!(budget.snapshot(), (1, 8 * 1024 * 1024));
        drop(results);
        assert_eq!(budget.snapshot(), (0, 0));
    }

    #[test]
    fn snapshots_never_mix_count_and_bytes_during_concurrent_admission_and_drop() {
        let budget = SharedBudget::new();
        let start = Arc::new(Barrier::new(5));
        let mut workers = Vec::new();
        for _ in 0..4 {
            let budget = budget.clone();
            let start = start.clone();
            workers.push(thread::spawn(move || {
                start.wait();
                for _ in 0..256 {
                    let receipt = budget.try_reserve(257).unwrap();
                    thread::yield_now();
                    drop(receipt);
                }
            }));
        }
        start.wait();
        for _ in 0..4096 {
            let (count, bytes) = budget.snapshot();
            assert!(count <= 4);
            assert_eq!(bytes, count * 257);
            thread::yield_now();
        }
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(budget.snapshot(), (0, 0));
    }

    #[test]
    fn close_racing_admission_preserves_the_winning_permit_and_never_reopens() {
        for _ in 0..64 {
            let budget = SharedBudget::new();
            let start = Arc::new(Barrier::new(3));
            let admitting_budget = budget.clone();
            let admitting_start = start.clone();
            let admission = thread::spawn(move || {
                admitting_start.wait();
                admitting_budget.try_reserve(17).ok()
            });
            let closing_budget = budget.clone();
            let closing_start = start.clone();
            let closing = thread::spawn(move || {
                closing_start.wait();
                closing_budget.close();
            });
            start.wait();
            let receipt = admission.join().unwrap();
            closing.join().unwrap();
            assert!(budget.is_closed());
            assert!(budget.try_reserve(0).is_err());
            let expected = if receipt.is_some() { (1, 17) } else { (0, 0) };
            assert_eq!(budget.snapshot(), expected);
            budget.close();
            assert_eq!(budget.snapshot(), expected);
            drop(receipt);
            assert_eq!(budget.snapshot(), (0, 0));
            assert!(budget.is_closed());
        }
    }

    #[test]
    fn close_preserves_receipts_while_their_owners_finish_growing_and_shrinking() {
        let budget = SharedBudget::new();
        let mut receipt = budget.try_reserve(7).unwrap();
        budget.close();
        assert_eq!(budget.snapshot(), (1, 7));
        receipt.resize(8192).unwrap();
        assert_eq!(budget.snapshot(), (1, 8192));
        receipt.resize(64).unwrap();
        receipt.resize(0).unwrap();
        receipt.resize(0).unwrap();
        assert_eq!(budget.snapshot(), (1, 0));
        assert!(budget.try_reserve(0).is_err());
        drop(receipt);
        assert_eq!(budget.snapshot(), (0, 0));
        assert!(budget.is_closed());
    }

    #[test]
    fn oversized_requests_cannot_overflow_or_change_existing_reservations() {
        let budget = SharedBudget::new();
        let mut receipt = budget.try_reserve(1).unwrap();
        for bytes in [8 * 1024 * 1024 + 1, usize::MAX] {
            assert!(budget.try_reserve(bytes).is_err());
            assert!(receipt.resize(bytes).is_err());
            assert_eq!(budget.snapshot(), (1, 1));
        }
        drop(receipt);
        assert_eq!(budget.snapshot(), (0, 0));
    }

    #[test]
    fn repeatedly_dropped_receipts_release_exactly_their_current_bytes_once() {
        let budget = SharedBudget::new();
        let sentinel = budget.try_reserve(19).unwrap();
        for _ in 0..512 {
            let mut receipt = budget.try_reserve(0).unwrap();
            receipt.resize(4096).unwrap();
            receipt.resize(13).unwrap();
            receipt.resize(8192).unwrap();
            assert_eq!(budget.snapshot(), (2, 8211));
            drop(receipt);
            assert_eq!(budget.snapshot(), (1, 19));
        }
        drop(sentinel);
        assert_eq!(budget.snapshot(), (0, 0));
    }

    #[test]
    fn a_paused_receipt_owner_does_not_prevent_other_budget_operations() {
        let budget = SharedBudget::new();
        let owner_budget = budget.clone();
        let (ready_tx, ready_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let owner = thread::spawn(move || {
            let receipt = owner_budget.try_reserve(7).unwrap();
            ready_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            drop(receipt);
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let operating_budget = budget.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let operations = thread::spawn(move || {
            let mut receipt = operating_budget.try_reserve(11).unwrap();
            receipt.resize(23).unwrap();
            assert_eq!(operating_budget.snapshot(), (2, 30));
            assert!(!operating_budget.is_closed());
            operating_budget.close();
            assert!(operating_budget.is_closed());
            drop(receipt);
            assert_eq!(operating_budget.snapshot(), (1, 7));
            done_tx.send(()).unwrap();
        });
        let completed = done_rx.recv_timeout(Duration::from_secs(2)).is_ok();
        // Always let the parked owner go, even if the progress assertion fails.
        release_tx.send(()).unwrap();
        owner.join().unwrap();
        operations.join().unwrap();
        assert!(
            completed,
            "budget operations waited for the paused receipt owner"
        );
        assert_eq!(budget.snapshot(), (0, 0));
    }
}
