//! Host-owned document epochs and reclaimable one-use replies.
use std::sync::{Arc, Mutex, MutexGuard, TryLockError, Weak};

// Native event handlers and the STA worker share these locks. Owner critical
// sections touch only the epoch and at most 64 weak references. Reply sections
// move values without running their destructors. OS work and reclamation occur
// after releasing both locks. Poll never waits for a contended lock. Blocking
// mutation and cleanup still depend on thread scheduling and value destruction.
fn lock_owner(owner: &Mutex<OwnerState>) -> MutexGuard<'_, OwnerState> {
    match owner.lock() {
        Ok(guard) => guard,
        Err(error) => {
            let mut guard = error.into_inner();
            guard.revoked = true;
            guard
        }
    }
}

fn lock_reply<T>(cell: &Mutex<ReplyState<T>>) -> MutexGuard<'_, ReplyState<T>> {
    match cell.lock() {
        Ok(guard) => guard,
        Err(error) => {
            let mut guard = error.into_inner();
            guard.cancelled = true;
            guard
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiveError {
    Revoked,
    Disconnected,
}
trait Reclaim: Send + Sync {
    fn reclaim(&self);
}
struct OwnerState {
    epoch: u64,
    revoked: bool,
    replies: Vec<Weak<dyn Reclaim>>,
}
impl OwnerState {
    fn take_replies(&mut self) -> Vec<Arc<dyn Reclaim>> {
        self.replies.drain(..).filter_map(|reply| reply.upgrade()).collect()
    }
    fn reclaim(&mut self) {
        for reply in self.take_replies() {
            reply.reclaim();
        }
    }
}
impl Drop for OwnerState {
    fn drop(&mut self) {
        self.reclaim();
    }
}
#[derive(Clone)]
pub struct EpochOwner(Arc<Mutex<OwnerState>>);
#[derive(Clone)]
pub struct EpochToken {
    owner: Weak<Mutex<OwnerState>>,
    epoch: u64,
}
impl EpochToken {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn is_current(&self) -> bool {
        self.owner.upgrade().is_some_and(|owner| {
            let owner = lock_owner(&owner);
            !owner.revoked && owner.epoch == self.epoch
        })
    }
}
impl Default for EpochOwner {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(OwnerState {
            epoch: 0,
            revoked: false,
            replies: vec![],
        })))
    }
}
impl EpochOwner {
    pub fn token(&self) -> EpochToken {
        EpochToken {
            owner: Arc::downgrade(&self.0),
            epoch: self.epoch(),
        }
    }
    pub fn epoch(&self) -> u64 {
        lock_owner(&self.0).epoch
    }
    pub fn revoked(&self) -> bool {
        lock_owner(&self.0).revoked
    }
    pub fn is_current(&self, token: &EpochToken) -> bool {
        Weak::ptr_eq(&token.owner, &Arc::downgrade(&self.0)) && token.is_current()
    }
    pub fn advance(&self, epoch: u64) -> bool {
        let mut owner = lock_owner(&self.0);
        if owner.revoked || epoch < owner.epoch {
            return false;
        }
        let replies = if owner.epoch != epoch {
            owner.epoch = epoch;
            owner.take_replies()
        } else {
            Vec::new()
        };
        drop(owner);
        for reply in replies { reply.reclaim(); }
        true
    }
    pub fn revoke(&self) {
        let mut owner = lock_owner(&self.0);
        owner.revoked = true;
        let replies = owner.take_replies();
        drop(owner);
        for reply in replies { reply.reclaim(); }
    }
    pub fn reply<T: Send + 'static>(
        &self,
        token: &EpochToken,
    ) -> Option<(ReplySender<T>, ReplyReceiver<T>)> {
        if !self.is_current(token) {
            return None;
        }
        let mut owner = lock_owner(&self.0);
        if owner.revoked || owner.epoch != token.epoch {
            return None;
        }
        owner.replies.retain(|reply| reply.strong_count() > 0);
        if owner.replies.len() >= 64 {
            return None;
        }
        let cell = Arc::new(Mutex::new(ReplyState {
            value: None,
            complete: false,
            cancelled: false,
        }));
        let erased: Arc<dyn Reclaim> = cell.clone();
        owner.replies.push(Arc::downgrade(&erased));
        Some((
            ReplySender {
                cell: cell.clone(),
                token: token.clone(),
            },
            ReplyReceiver {
                cell,
                token: token.clone(),
            },
        ))
    }
}
struct ReplyState<T> {
    value: Option<T>,
    complete: bool,
    cancelled: bool,
}
impl<T: Send> Reclaim for Mutex<ReplyState<T>> {
    fn reclaim(&self) {
        let value = {
            let mut reply = lock_reply(self);
            reply.cancelled = true;
            reply.value.take()
        };
        // A user-owned value may reenter the runtime when dropped.
        drop(value);
    }
}
pub struct ReplySender<T: Send + 'static> {
    cell: Arc<Mutex<ReplyState<T>>>,
    token: EpochToken,
}
pub struct ReplyReceiver<T: Send + 'static> {
    cell: Arc<Mutex<ReplyState<T>>>,
    token: EpochToken,
}
impl<T: Send + 'static> ReplySender<T> {
    pub fn complete(self, value: T) -> bool {
        let Some(owner) = self.token.owner.upgrade() else {
            return false;
        };
        let owner = lock_owner(&owner);
        if owner.revoked || owner.epoch != self.token.epoch {
            return false;
        }
        let mut cell = lock_reply(&self.cell);
        if cell.cancelled || cell.complete {
            return false;
        }
        cell.value = Some(value);
        cell.complete = true;
        true
    }
}
impl<T: Send + 'static> Drop for ReplySender<T> {
    fn drop(&mut self) {
        lock_reply(&self.cell).complete = true;
    }
}
impl<T: Send + 'static> ReplyReceiver<T> {
    pub fn poll(&self) -> Result<Option<T>, ReceiveError> {
        let Some(owner) = self.token.owner.upgrade() else {
            return Err(ReceiveError::Revoked);
        };
        let owner = match owner.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Poisoned(error)) => {
                error.into_inner().revoked = true;
                return Err(ReceiveError::Revoked);
            }
        };
        if owner.revoked || owner.epoch != self.token.epoch {
            return Err(ReceiveError::Revoked);
        }
        let mut cell = match self.cell.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Poisoned(error)) => {
                error.into_inner().cancelled = true;
                return Err(ReceiveError::Revoked);
            }
        };
        if cell.cancelled {
            return Err(ReceiveError::Revoked);
        }
        if let Some(value) = cell.value.take() {
            return Ok(Some(value));
        }
        if cell.complete {
            Err(ReceiveError::Disconnected)
        } else {
            Ok(None)
        }
    }
}
impl<T: Send + 'static> Drop for ReplyReceiver<T> {
    fn drop(&mut self) {
        self.cell.reclaim();
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModalTicket {
    pub serial: u64,
    pub epoch: u64,
}
#[derive(Default)]
pub struct RuntimeFence {
    serial: u64,
    pending: Option<ModalTicket>,
    revoked: bool,
}
impl RuntimeFence {
    pub fn begin(&mut self, epoch: u64) -> Option<ModalTicket> {
        if self.revoked || self.pending.is_some() {
            return None;
        }
        self.serial = self.serial.checked_add(1)?;
        let ticket = ModalTicket {
            serial: self.serial,
            epoch,
        };
        self.pending = Some(ticket);
        Some(ticket)
    }
    pub fn finish(&mut self, ticket: ModalTicket, epoch: u64) -> bool {
        if self.pending != Some(ticket) {
            return false;
        }
        self.pending = None;
        !self.revoked && ticket.epoch == epoch
    }
    pub fn revoke(&mut self) {
        self.revoked = true;
    }
    pub fn admits(&self) -> bool {
        !self.revoked
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[::core::prelude::v1::test]
    fn reply_poll_never_waits_for_owner_or_cell() {
        let owner = EpochOwner::default();
        let (_sender, receiver) = owner.reply::<u8>(&owner.token()).unwrap();
        {
            let _guard = owner.0.lock().unwrap();
            assert_eq!(receiver.poll(), Ok(None));
        }
        {
            let _guard = receiver.cell.lock().unwrap();
            assert_eq!(receiver.poll(), Ok(None));
        }
        assert_eq!(receiver.poll(), Ok(None));
    }

    #[::core::prelude::v1::test]
    fn poisoned_reply_and_owner_fail_closed_and_reclaim() {
        let owner = EpochOwner::default();
        let (sender, receiver) = owner.reply::<Resource>(&owner.token()).unwrap();
        let cell = receiver.cell.clone();
        assert!(std::thread::spawn(move || {
            let _guard = cell.lock().unwrap();
            panic!("synthetic reply poison");
        }).join().is_err());
        let drops = Arc::new(AtomicUsize::new(0));
        assert!(!sender.complete(Resource(drops.clone())));
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert!(matches!(receiver.poll(), Err(ReceiveError::Revoked)));
        drop(receiver);
        let token = owner.token();
        let state = owner.0.clone();
        assert!(std::thread::spawn(move || {
            let _guard = state.lock().unwrap();
            panic!("synthetic owner poison");
        }).join().is_err());
        assert!(!token.is_current());
        assert!(!owner.advance(1));
        assert!(owner.reply::<u8>(&token).is_none());
        owner.revoke();
    }
    struct Resource(Arc<AtomicUsize>);
    impl Drop for Resource {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    #[test]
    fn reclaim_allows_value_destructor_to_reenter_owner() {
        struct Reenter(EpochOwner);
        impl Drop for Reenter {
            fn drop(&mut self) { let _ = self.0.revoked(); }
        }
        let owner = EpochOwner::default();
        let (producer, receiver) = owner.reply(&owner.token()).unwrap();
        assert!(producer.complete(Reenter(owner.clone())));
        let (done, result) = std::sync::mpsc::channel();
        std::thread::spawn(move || { owner.revoke(); let _ = done.send(()); });
        assert!(result.recv_timeout(std::time::Duration::from_secs(2)).is_ok());
        assert!(matches!(receiver.poll(), Err(ReceiveError::Revoked)));
    }
    #[test]
    fn navigation_before_consumption_rejects_originating_epoch() {
        let owner = EpochOwner::default();
        assert!(owner.advance(7));
        let grant = owner.token();
        assert!(owner.is_current(&grant));
        assert!(owner.advance(8));
        assert!(!owner.is_current(&grant));
        assert!(owner.reply::<u8>(&grant).is_none());
        assert!(!owner.advance(7));
    }
    #[test]
    fn navigation_between_admission_and_publication_drops_late_resource() {
        let owner = EpochOwner::default();
        let epoch = owner.token();
        let (producer, pending) = owner.reply(&epoch).unwrap();
        owner.advance(1);
        let drops = Arc::new(AtomicUsize::new(0));
        assert!(!producer.complete(Resource(drops.clone())));
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert!(matches!(pending.poll(), Err(ReceiveError::Revoked)));
    }
    #[test]
    fn navigation_before_poll_reclaims_already_queued_resource() {
        let owner = EpochOwner::default();
        let epoch = owner.token();
        let (producer, pending) = owner.reply(&epoch).unwrap();
        let drops = Arc::new(AtomicUsize::new(0));
        assert!(producer.complete(Resource(drops.clone())));
        owner.advance(1);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert!(matches!(pending.poll(), Err(ReceiveError::Revoked)));
    }
    #[test]
    fn revoke_reclaims_unpolled_result_even_when_receiver_is_retained() {
        let owner = EpochOwner::default();
        let (producer, pending) = owner.reply(&owner.token()).unwrap();
        let drops = Arc::new(AtomicUsize::new(0));
        producer.complete(Resource(drops.clone()));
        owner.revoke();
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert!(matches!(pending.poll(), Err(ReceiveError::Revoked)));
    }
    #[test]
    fn successful_transfer_moves_cleanup_responsibility_to_domain() {
        let owner = EpochOwner::default();
        let (producer, pending) = owner.reply(&owner.token()).unwrap();
        let drops = Arc::new(AtomicUsize::new(0));
        producer.complete(Resource(drops.clone()));
        let claimed = pending.poll().unwrap().unwrap();
        owner.revoke();
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        drop(claimed);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn foreign_owner_epoch_cannot_authorize_a_reply() {
        let a = EpochOwner::default();
        let b = EpochOwner::default();
        assert!(b.reply::<u8>(&a.token()).is_none());
    }
    #[test]
    fn modal_restoration_requires_same_epoch_and_only_one_completion() {
        let mut state = RuntimeFence::default();
        let ticket = state.begin(7).unwrap();
        assert!(state.begin(7).is_none());
        assert!(!state.finish(
            ModalTicket {
                serial: ticket.serial + 1,
                epoch: 7
            },
            7
        ));
        assert!(state.pending());
        assert!(state.finish(ticket, 7));
        assert!(!state.finish(ticket, 7));
        let next = state.begin(7).unwrap();
        assert!(!state.finish(next, 8));
        assert!(!state.pending());
    }
    #[test]
    fn revoked_window_rejects_late_modal_completion_and_new_actions() {
        let mut state = RuntimeFence::default();
        let ticket = state.begin(3).unwrap();
        state.revoke();
        assert!(!state.admits());
        assert!(state.begin(3).is_none());
        assert!(!state.finish(ticket, 3));
    }
    #[cfg(windows)]
    #[test]
    fn revoked_owner_releases_actual_unpolled_exclusive_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!(
            "muse-platform-reply-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let file_path = root.join("synthetic.txt");
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&file_path)
            .unwrap();
        let owner = EpochOwner::default();
        let (producer, pending) = owner.reply(&owner.token()).unwrap();
        producer.complete(file);
        assert!(std::fs::remove_file(&file_path).is_err());
        owner.revoke();
        let removed = std::fs::remove_file(&file_path);
        drop(pending);
        if removed.is_err() {
            let _ = std::fs::remove_file(&file_path);
        }
        std::fs::remove_dir(&root).unwrap();
        assert!(
            removed.is_ok(),
            "revoked runtime must reclaim file while unpolled Pending survives"
        );
    }
}
