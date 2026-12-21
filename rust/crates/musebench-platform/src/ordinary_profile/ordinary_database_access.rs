use super::ProfileError;
use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError};
use std::time::{Duration, Instant};

// A native immutable reader denies write sharing on the original file. A live
// reader pins the WAL and its index. Both must leave before our closed writer
// opens SQLite, and neither may enter before that writer has closed it.
#[derive(Default)]
pub(super) struct DatabaseAccess {
    lock: RwLock<()>,
    waiting_writers: AtomicUsize,
}

thread_local! { static HELD: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) }; }

pub(super) enum Lease<'a> {
    Read {
        key: usize,
        _held: RwLockReadGuard<'a, ()>,
    },
    Write {
        key: usize,
        _held: RwLockWriteGuard<'a, ()>,
    },
    NestedRead,
}
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if let Self::Read { key, .. } | Self::Write { key, .. } = self {
            HELD.with_borrow_mut(|held| held.retain(|id| *id != *key));
        }
    }
}

impl DatabaseAccess {
    pub(super) fn read(&self, deadline: Instant) -> Result<Lease<'_>, ProfileError> {
        let key = self as *const Self as usize;
        if HELD.with_borrow(|held| held.contains(&key)) {
            return Ok(Lease::NestedRead);
        }
        self.acquire(deadline, || {
            if self.waiting_writers.load(Ordering::Acquire) != 0 {
                return Err(TryLockError::WouldBlock);
            }
            self.lock
                .try_read()
                .map(|guard| Lease::Read { key, _held: guard })
        })
    }
    pub(super) fn write(&self, deadline: Instant) -> Result<Lease<'_>, ProfileError> {
        let key = self as *const Self as usize;
        self.waiting_writers.fetch_add(1, Ordering::AcqRel);
        let lease = self.acquire(deadline, || {
            self.lock
                .try_write()
                .map(|guard| Lease::Write { key, _held: guard })
        });
        self.waiting_writers.fetch_sub(1, Ordering::AcqRel);
        lease
    }
    fn acquire<'a, G>(
        &'a self,
        deadline: Instant,
        try_lock: impl Fn() -> Result<Lease<'a>, TryLockError<G>>,
    ) -> Result<Lease<'a>, ProfileError> {
        let key = self as *const Self as usize;
        if HELD.with_borrow(|held| held.contains(&key)) {
            return Err(ProfileError::InvalidRequest);
        }
        while Instant::now() < deadline {
            match try_lock() {
                Ok(lease) => {
                    HELD.with_borrow_mut(|held| held.push(key));
                    return Ok(lease);
                }
                Err(TryLockError::Poisoned(_)) => return Err(ProfileError::IdentityChanged),
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        Err(ProfileError::InvalidRequest)
    }
}
