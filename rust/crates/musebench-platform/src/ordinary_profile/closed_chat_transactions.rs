use super::chat_leases::ChatLease;
use super::*;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError, Weak};

/// Authenticated rows of one live chat. The navigation owner must still check
/// the original receipt, run and project inside its own selection transaction.
#[derive(Clone, PartialEq, Eq)]
pub struct SavedNavigationBinding {
    pub project: String,
    pub task: String,
    pub root: String,
    pub prompt: Option<String>,
    pub session_id: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
struct Stamp(Identity, DatabaseStamp, u64);
impl Stamp {
    fn read(roots: &OrdinarySourceRoots) -> Result<Self> {
        clean(roots)?;
        let db = database_file(roots, 1)?;
        Ok(Self(
            file_identity(&db)?,
            database_stamp(&db)?,
            roots.handles.code_write_epoch.load(Ordering::Acquire),
        ))
    }
}
#[derive(Default)]
pub(in super::super) struct ChatJournal {
    members: Vec<Weak<Member>>,
    stamp: Option<Stamp>,
    previous: std::collections::VecDeque<Stamp>,
    uncertain: bool,
}
struct Member {
    roots: OrdinarySourceRoots,
    lease: ChatLease,
    binding: Mutex<SavedNavigationBinding>,
}
#[derive(Clone)]
pub(super) struct ChatTransaction(Arc<Member>);

/// Weak by design. A stale window callback cannot keep a job or its write
/// authority alive after the real owner has closed.
#[derive(Default, Clone)]
pub struct SavedChatNavigation(Arc<Mutex<Weak<Member>>>);

// Journal and member waits share the caller's deadline. UI observations use
// try_lock directly and fail closed when a binding is being changed.
fn binding_until<T>(lock: &Mutex<T>, deadline: Instant) -> Result<MutexGuard<'_, T>> {
    loop {
        if Instant::now() >= deadline { return Err(Stale); }
        match lock.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(_)) => return Err(Unknown),
            Err(TryLockError::WouldBlock) => std::thread::sleep(
                deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(3))
            ),
        }
    }
}
fn gate(roots: &OrdinarySourceRoots, deadline: Instant) -> Result<MutexGuard<'_, ChatJournal>> {
    loop {
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        match roots.handles.chat_journal.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(_)) => return Err(Unknown),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(3)),
        }
    }
}
impl ChatJournal {
    fn members(&mut self) -> Vec<Arc<Member>> {
        self.members.retain(|m| m.strong_count() > 0);
        self.members.iter().filter_map(Weak::upgrade).collect()
    }
    fn check(&mut self, roots: &OrdinarySourceRoots) -> Result<Stamp> {
        if self.uncertain {
            return Err(Unknown);
        }
        let stamp = Stamp::read(roots).inspect_err(|_e| {
            #[cfg(feature = "private-window-tests")]
            eprintln!("private chat journal stamp read: {_e:?}");
        })?;
        if self.stamp.as_ref() != Some(&stamp) {
            #[cfg(feature = "private-window-tests")]
            if let Some(previous) = &self.stamp {
                eprintln!("private chat journal stamp changed: file={}, counter={}, length={}, time={}, epoch={}",
                    previous.0 != stamp.0, previous.1.counter != stamp.1.counter, previous.1.bytes != stamp.1.bytes,
                    previous.1.modified != stamp.1.modified, previous.2 != stamp.2);
            }
            self.uncertain = true;
            return Err(Stale);
        }
        Ok(stamp)
    }
    fn bindings(&mut self, deadline: Instant) -> Result<Vec<SavedNavigationBinding>> {
        self.members()
            .iter()
            .map(|m| binding_until(&m.binding, deadline).map(|b| b.clone()))
            .collect()
    }
}

// All ordinary database writes use commit_closed. While a group is live, only
// code executing its checked operation on this thread can advance that database.
// Existing exclusive paths and other profile handles cannot inherit a permit.
thread_local! { static IN_WRITE:std::cell::Cell<Option<(usize,bool)>>=const{std::cell::Cell::new(None)}; }
struct Writing;
impl Drop for Writing {
    fn drop(&mut self) {
        IN_WRITE.with(|w| w.set(None));
    }
}
pub(super) fn guard_commit<T>(
    roots: &OrdinarySourceRoots,
    deadline: Instant,
    commit: impl FnOnce() -> Result<T>,
) -> Result<T> {
    // Work owns an independent closed database, epoch and exclusive Work writer.
    if roots.work_controller.is_some(){roots.revalidate()?;return commit()}
    let key = Arc::as_ptr(&roots.handles) as usize;
    if let Some((authorized, used)) = IN_WRITE.with(std::cell::Cell::get) {
        if authorized != key || used {
            return Err(Stale);
        }
        IN_WRITE.with(|w| w.set(Some((key, true))));
        return commit();
    }
    let mut guard = gate(roots, deadline)?;
    if !guard.members().is_empty() {
        return Err(Unsupported);
    }
    commit()
}
impl ChatTransaction {
    pub(super) fn attach(
        roots: &OrdinarySourceRoots,
        lease: ChatLease,
        root: &str,
        deadline: Instant,
    ) -> Result<Self> {
        let (project, task, _) = lease.target();
        if !lease.matches(roots, project, task) || !Path::new(root).is_absolute() {
            return Err(Stale);
        }
        let checked = roots.hold_project_workspace(root)?;
        if checked.cwd != lease.target().2 {
            return Err(Stale);
        }
        let binding = SavedNavigationBinding {
            project: project.into(),
            task: task.into(),
            root: root.into(),
            prompt: None,
            session_id: None,
        };
        let mut guard = gate(roots, deadline)?;
        let others = guard.members();
        if let Some(member) = others.first() {
            if !member.lease.same_group(&lease) {
                return Err(Stale);
            }
            guard.check(roots)?;
        } else {
            guard.previous.clear();
            guard.stamp = Some(Stamp::read(roots)?);
            guard.uncertain = false;
        }
        let member = Arc::new(Member {
            roots: roots.clone(),
            lease,
            binding: Mutex::new(binding),
        });
        guard.members.push(Arc::downgrade(&member));
        Ok(Self(member))
    }
    pub(super) fn knows_review(
        &self,
        roots: &OrdinarySourceRoots,
        file: Identity,
        stamp: &DatabaseStamp,
        epoch: u64,
        deadline: Instant,
    ) -> Result<()> {
        let mut guard = gate(roots, deadline)?;
        let expected = Stamp(file, stamp.clone(), epoch);
        if guard.check(roots)? == expected || guard.previous.contains(&expected) {
            Ok(())
        } else {
            Err(Stale)
        }
    }
    pub(super) fn bind(&self, session: Option<&str>, prompt: Option<&str>) -> Result<()> {
        if session.is_none() && prompt.is_none()
            || prompt.is_some_and(|id| !valid_id(id))
            || session.is_some_and(|id| {
                id.is_empty() || id.encode_utf16().count() > 200 || id.chars().any(char::is_control)
            })
        {
            return Err(Unsupported);
        }
        let mut b = binding_until(&self.0.binding, Instant::now() + Duration::from_millis(100))?;
        if b.session_id.is_some() && b.session_id.as_deref() != session
            || b.session_id.is_none() && b.prompt.is_some() && b.prompt.as_deref() != prompt
        {
            return Err(Stale);
        }
        b.session_id = session.map(str::to_owned);
        b.prompt = prompt.map(str::to_owned);
        Ok(())
    }
    pub(super) fn navigation(&self) -> SavedChatNavigation {
        SavedChatNavigation(Arc::new(Mutex::new(Arc::downgrade(&self.0))))
    }
    pub(super) fn publish_to(&self, grant: &SavedChatNavigation) -> Result<()> {
        let mut current = binding_until(&grant.0, Instant::now() + Duration::from_millis(100))?;
        if current.upgrade().is_some() {
            return Err(Stale);
        }
        *current = Arc::downgrade(&self.0);
        Ok(())
    }
    pub(super) fn inspect_reviewed<T>(
        roots: &OrdinarySourceRoots,
        file: Identity,
        stamp: &DatabaseStamp,
        epoch: u64,
        deadline: Instant,
        read: impl FnOnce(&[SavedNavigationBinding]) -> Result<T>,
    ) -> Result<T> {
        let mut guard = gate(roots, deadline)?;
        let expected = Stamp(file, stamp.clone(), epoch);
        let members = guard.members();
        let now = if members.is_empty() {
            Stamp::read(roots)?
        } else {
            guard.check(roots)?
        };
        if now != expected && (members.is_empty() || !guard.previous.contains(&expected)) {
            return Err(Stale);
        }
        let value = read(&guard.bindings(deadline)?)?;
        if Stamp::read(roots)? != now {
            return Err(Stale);
        }
        Ok(value)
    }
    pub(super) fn inspect<T>(
        roots: &OrdinarySourceRoots,
        deadline: Instant,
        read: impl FnOnce(&[SavedNavigationBinding]) -> Result<T>,
    ) -> Result<T> {
        let mut guard = gate(roots, deadline)?;
        let members = guard.members();
        let stamp = if members.is_empty() {
            None
        } else {
            Some(guard.check(roots)?)
        };
        let value = read(&guard.bindings(deadline)?)?;
        if stamp.is_some() {
            guard.check(roots)?;
        }
        Ok(value)
    }
    pub(super) fn with_read<T>(
        &self,
        roots: &OrdinarySourceRoots,
        deadline: Instant,
        read: impl FnOnce(&[SavedNavigationBinding]) -> Result<T>,
    ) -> Result<T> {
        if !Arc::ptr_eq(&self.0.roots.handles, &roots.handles) || !self.0.lease.current() {
            return Err(Stale);
        }
        Self::inspect(roots, deadline, read)
    }
    pub(super) fn with_write<T>(
        &self,
        roots: &OrdinarySourceRoots,
        deadline: Instant,
        apply: impl FnOnce(&[SavedNavigationBinding]) -> Result<T>,
    ) -> Result<T> {
        if !Arc::ptr_eq(&self.0.roots.handles, &roots.handles) || !self.0.lease.current() {
            return Err(Stale);
        }
        let mut guard = gate(roots, deadline)?;
        let pre = guard.check(roots)?;
        let bindings = guard.bindings(deadline)?;
        let key = Arc::as_ptr(&roots.handles) as usize;
        if IN_WRITE.with(std::cell::Cell::get).is_some() {
            return Err(Stale);
        }
        IN_WRITE.with(|w| w.set(Some((key, false))));
        let scope = Writing;
        let value = apply(&bindings);
        let published = IN_WRITE.with(std::cell::Cell::get) == Some((key, true));
        drop(scope);
        let post = match Stamp::read(roots) {
            Ok(v) => v,
            Err(_) => {
                guard.uncertain = true;
                return Err(Unknown);
            }
        };
        match value {
            Ok(v) if published && post.0 == pre.0 && pre.2.checked_add(1) == Some(post.2) => {
                if guard.previous.len() == 128 {
                    guard.previous.pop_front();
                }
                guard.previous.push_back(pre);
                guard.stamp = Some(post);
                Ok(v)
            }
            Ok(v) if post == pre => Ok(v),
            Err(e) if post == pre => Err(e),
            _ => {
                guard.uncertain = true;
                Err(Unknown)
            }
        }
    }
}
impl SavedChatNavigation {
    pub fn active_binding(&self) -> Option<SavedNavigationBinding> {
        let member = self.0.try_lock().ok()?.upgrade()?;
        let binding = member.binding.try_lock().ok()?;
        (binding.prompt.is_some() || binding.session_id.is_some()).then(|| binding.clone())
    }
    pub fn is_active(&self) -> bool {
        // A busy or poisoned lock is indeterminate. Retain the owner rather
        // than allowing navigation to omit a possibly active chat.
        let member = match self.0.try_lock() {
            Ok(weak) => weak.upgrade(),
            Err(_) => return true,
        };
        let Some(member) = member else { return false; };
        let active = match member.binding.try_lock() {
            Ok(b) => b.prompt.is_some() || b.session_id.is_some(),
            Err(_) => true,
        };
        active
    }
    pub(super) fn with_owners_write<T>(
        owners: &[Self],
        roots: &OrdinarySourceRoots,
        deadline: Instant,
        apply: impl FnOnce(&[SavedNavigationBinding]) -> Result<T>,
    ) -> Result<T> {
        if owners.is_empty() || owners.len() > 4 {
            return Err(Stale);
        }
        let held: Vec<Arc<Member>> = owners
            .iter()
            .map(|o| binding_until(&o.0, deadline)?.upgrade().ok_or(Stale))
            .collect::<Result<_>>()?;
        for (i, m) in held.iter().enumerate() {
            if !Arc::ptr_eq(&m.roots.handles, &roots.handles)
                || held[..i].iter().any(|prior| Arc::ptr_eq(prior, m))
                || !m.lease.current()
            {
                return Err(Stale);
            }
        }
        let tx = ChatTransaction(held[0].clone());
        tx.with_write(roots, deadline, |bindings| {
            let active = held[0].lease.active()?;
            if bindings.len() != held.len()
                || active.len() != bindings.len()
                || bindings.iter().any(|b| {
                    b.prompt.is_none() && b.session_id.is_none()
                        || !active.iter().any(|(p, t)| p == &b.project && t == &b.task)
                        || !held
                            .iter()
                            .any(|m| m.binding.try_lock().is_ok_and(|own| *own == *b))
                })
            {
                return Err(Stale);
            }
            apply(bindings)
        })
    }
}

#[cfg(test)]
#[test]
fn chat_binding_wait_respects_deadline_and_poison() {
    let lock = Mutex::new(7);
    let held = lock.lock().unwrap();
    assert!(matches!(binding_until(&lock, Instant::now() + Duration::from_millis(5)), Err(Stale)));
    drop(held);
    assert_eq!(*binding_until(&lock, Instant::now() + Duration::from_secs(1)).unwrap(), 7);
    let poisoned = Mutex::new(1);
    std::thread::scope(|scope| {
        let task = scope.spawn(|| { let _held = poisoned.lock().unwrap(); panic!("fixture"); });
        assert!(task.join().is_err());
    });
    assert!(matches!(binding_until(&poisoned, Instant::now() + Duration::from_secs(1)), Err(Unknown)));
}
