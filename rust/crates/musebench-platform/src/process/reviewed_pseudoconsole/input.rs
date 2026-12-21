//! Single-session input queue and blocking pipe writer. No process launch.
use std::{collections::VecDeque, ffi::c_void, fs::File, io::{self, Write}, os::windows::io::AsRawHandle,
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicUsize, Ordering}}, thread::{self, JoinHandle}, time::{Duration, Instant}};
use zeroize::Zeroizing;
const MAX_ITEM: usize = 4096;
const MAX_QUEUED: usize = 8192;
const MAX_ITEMS: usize = 16;
const MAX_TOTAL: usize = 65536;
#[link(name="kernel32")]
unsafe extern "system" { fn CancelSynchronousIo(thread: *mut c_void) -> i32; }
struct State { revoked: bool, total: usize, queued: usize, pending: VecDeque<Zeroizing<Vec<u8>>> }
pub(super) struct InputQueue {
    state: Mutex<State>,
    revoked: AtomicBool,
}
impl InputQueue {
    pub(super) fn new() -> Self {
        Self { state: Mutex::new(State { revoked:false, total:0, queued:0, pending:VecDeque::new() }),
            revoked: AtomicBool::new(false) }
    }
    // The UI and shutdown path must never wait behind the writer's authority
    // callback. Contention defers input; a poisoned queue permanently closes.
    fn try_state(&self) -> Option<std::sync::MutexGuard<'_, State>> {
        match self.state.try_lock() {
            Ok(s) => Some(s),
            Err(std::sync::TryLockError::WouldBlock) => None,
            Err(std::sync::TryLockError::Poisoned(_)) => {
                self.revoked.store(true, Ordering::Release); None
            }
        }
    }
    pub(super) fn enqueue(&self, bytes:&[u8], current:impl FnOnce()->bool)->bool {
        if bytes.is_empty() || bytes.len()>MAX_ITEM || self.closed() || !current() { return false; }
        let Some(mut s)=self.try_state() else { return false; };
        if self.closed() || s.revoked || s.pending.len()>=MAX_ITEMS
            || bytes.len()>MAX_QUEUED-s.queued || bytes.len()>MAX_TOTAL-s.total { return false; }
        s.pending.push_back(Zeroizing::new(bytes.to_vec())); s.queued+=bytes.len(); s.total+=bytes.len(); true
    }
    pub(super) fn revoke(&self) {
        // Publish revocation before attempting cleanup. A stalled authority
        // callback cannot delay stop or the start of its join deadline.
        self.revoked.store(true, Ordering::Release);
        if let Some(mut s)=self.try_state() {
            s.revoked=true; s.pending.clear(); s.queued=0;
        }
    }
    /// The authority check remains serialized with pull. Revocation is also
    /// checked after the callback, before transferring ownership to the writer.
    fn pull(&self, current:impl FnOnce()->bool)->Option<Zeroizing<Vec<u8>>> {
        let mut s=self.try_state()?;
        if self.closed() || s.revoked || !current() || self.closed() {
            self.revoked.store(true, Ordering::Release);
            s.revoked=true; s.pending.clear(); s.queued=0; return None;
        }
        let item=s.pending.pop_front()?; s.queued-=item.len(); Some(item)
    }
    fn closed(&self)->bool { self.revoked.load(Ordering::Acquire) }
}

pub(super) struct InputWriter { completed:Arc<AtomicUsize>, stop:Arc<AtomicBool>, queue:Arc<InputQueue>, worker:Option<JoinHandle<()>>, joined:Option<bool> }
impl InputWriter {
    /// The authority callback must fail closed on lost session, owner or focus.
    /// It must not acquire locks in an order that can deadlock enqueue/revoke.
    pub(super) fn start(mut pipe:File, queue:Arc<InputQueue>, current:impl Fn()->bool+Send+'static)->io::Result<Self> {
        let stop=Arc::new(AtomicBool::new(false)); let stopped=stop.clone(); let source=queue.clone();
        let completed=Arc::new(AtomicUsize::new(0)); let acknowledgements=completed.clone();
        let worker=thread::Builder::new().name("reviewed-conpty-writer".into()).spawn(move || {
            while !stopped.load(Ordering::Acquire) && !source.closed() {
                let Some(item)=source.pull(&current) else { if source.closed() { break; } thread::sleep(Duration::from_millis(5)); continue; };
                let mut offset=0;
                while offset<item.len() && !stopped.load(Ordering::Acquire) {
                    // Recheck before each potentially blocking write. Revocation
                    // can race this call; only a confirmed join ends uncertainty.
                    if source.closed() || !current() { source.revoke(); break; }
                    match pipe.write(&item[offset..]) {
                        Ok(0)=>{ source.revoke(); break; },
                        Ok(n)=>offset+=n,
                        Err(e) if e.kind()==io::ErrorKind::Interrupted && !stopped.load(Ordering::Acquire)=>continue,
                        Err(_)=>{ source.revoke(); break; }
                    }
                }
                if offset == item.len() { acknowledgements.fetch_add(1, Ordering::Release); }
            }
            source.revoke();
        })?;
        Ok(Self { completed, stop, queue, worker:Some(worker), joined:None })
    }
    /// Retries cancellation until deadline; false leaves the handle owned and
    /// cleanup unknown. The caller must retain and retry, never assume a cancel
    /// request or timeout stopped an in-flight write.
    pub(super) fn stop(&mut self, timeout:Duration)->bool {
        self.queue.revoke(); self.stop.store(true,Ordering::Release);
        let Some(deadline)=Instant::now().checked_add(timeout) else { return false; };
        loop {
            let Some(worker)=self.worker.as_ref() else { return self.joined.unwrap_or(false); };
            if worker.is_finished() { let joined=self.worker.take().is_some_and(|w|w.join().is_ok()); self.joined=Some(joined); return joined; }
            unsafe { CancelSynchronousIo(worker.as_raw_handle()); }
            if Instant::now()>=deadline { return false; }
            thread::sleep(Duration::from_millis(5).min(deadline.saturating_duration_since(Instant::now())));
        }
    }
}
/// Single-line mailbox adapter. This never creates a process or interprets text.
pub(in crate::process) struct ConsoleWriter { queue:Arc<InputQueue>, writer:InputWriter, inflight:bool, seen:usize }
impl ConsoleWriter {
    pub(in crate::process) fn start(pipe:File, live:impl Fn()->bool+Send+'static)->io::Result<Self> {
        let queue=Arc::new(InputQueue::new());
        let writer=InputWriter::start(pipe,queue.clone(),live)?;
        Ok(Self { queue, writer, inflight:false, seen:0 })
    }
    pub(in crate::process) fn pump(&mut self, input:&crate::process::ManagedTerminalInput, current:impl FnOnce()->bool)->io::Result<()> {
        let completed=self.writer.completed.load(Ordering::Acquire);
        if completed < self.seen || completed > self.seen+usize::from(self.inflight) {
            return Err(io::Error::other("console acknowledgement invalid"));
        }
        if self.queue.closed() {
            // Final acknowledgement is harvested after the writer joins.
            return Err(io::Error::other("console input stopped"));
        }
        let ack=completed>self.seen;
        if ack { self.seen=completed; self.inflight=false; }
        let queue=&self.queue; let inflight=&mut self.inflight;
        if !input.console_poll(current, |bytes| {
            if *inflight { return false; }
            let sent=queue.enqueue(bytes, || true); if sent { *inflight=true; } sent
        }, ack) { self.queue.revoke(); return Err(io::Error::other("console input revoked")); }
        Ok(())
    }
    /// Call only after a confirmed writer join and before input.finish().
    /// A completed pipe write is not proof that the child consumed the line.
    pub(in crate::process) fn harvest(&mut self, input:&crate::process::ManagedTerminalInput)->io::Result<()> {
        let completed=self.writer.completed.load(Ordering::Acquire);
        if completed < self.seen || completed > self.seen+usize::from(self.inflight) {
            return Err(io::Error::other("console acknowledgement invalid"));
        }
        if completed > self.seen {
            if !input.console_acknowledge() { return Err(io::Error::other("console acknowledgement stale")); }
            self.seen=completed; self.inflight=false;
        }
        // A joined worker can have stopped after pulling only part of a line.
        // Do not turn that unacknowledged write into a successful command result.
        if self.inflight { return Err(io::Error::other("console input unfinished")); }
        Ok(())
    }
    pub(in crate::process) fn stop(&mut self, timeout:Duration)->bool { self.writer.stop(timeout) }
    pub(in crate::process) fn cleanup_unprovable(&self)->bool { self.writer.joined == Some(false) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn revoked_and_stale_queues_never_release_pending() {
        let q=InputQueue::new(); assert!(q.enqueue(b"private",||true));
        assert!(q.pull(||false).is_none()); assert!(!q.enqueue(b"x",||true));
        let q=InputQueue::new(); assert!(q.enqueue(b"x",||true)); q.revoke(); assert!(q.pull(||true).is_none());
    }
    #[test] fn stalled_authority_cannot_block_revocation_or_release_input() {
        use std::sync::mpsc;
        let q=Arc::new(InputQueue::new());
        assert!(q.enqueue(b"private", || true));
        let (entered_tx,entered_rx)=mpsc::channel();
        let (release_tx,release_rx)=mpsc::channel();
        let reader=q.clone();
        let pulling=thread::spawn(move || reader.pull(|| {
            entered_tx.send(()).unwrap(); release_rx.recv().unwrap(); true
        }).is_some());
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let (done_tx,done_rx)=mpsc::channel();
        let stopping=q.clone();
        let revoker=thread::spawn(move || {
            stopping.revoke();
            done_tx.send((stopping.closed(), stopping.enqueue(b"late", || true))).unwrap();
        });
        let prompt=done_rx.recv_timeout(Duration::from_secs(2));
        release_tx.send(()).unwrap();
        assert_eq!(prompt.unwrap(), (true,false));
        revoker.join().unwrap();
        assert!(!pulling.join().unwrap());
    }
    #[test] fn bounds_and_order() {
        let q=InputQueue::new(); assert!(!q.enqueue(&[],||true)); assert!(!q.enqueue(&vec![0;MAX_ITEM+1],||true));
        for _ in 0..MAX_ITEMS { assert!(q.enqueue(b"x",||true)); }
        assert!(!q.enqueue(b"y",||true)); assert_eq!(&q.pull(||true).unwrap()[..],b"x");
    }
}
