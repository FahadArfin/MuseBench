//! One consumer per connection. The reader never waits for a UI drain.
//! The final close has its own slot so a congested chat still settles.
use super::{InteractiveClose, InteractiveMspEvent};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, Weak},
    task::{Context, Poll, Waker},
};

const CAPACITY: usize = 32;

#[derive(Default)]
struct Queue {
    pending: VecDeque<InteractiveMspEvent>,
    terminal: Option<InteractiveClose>,
    closed: bool,
    listener: Option<Waker>,
}

#[derive(Clone)]
pub(super) struct EventSender(Weak<Mutex<Queue>>);
pub(super) struct EventReceiver(Arc<Mutex<Queue>>);

pub(super) fn event_channel() -> (EventSender, EventReceiver) {
    let queue = Arc::new(Mutex::new(Queue::default()));
    (EventSender(Arc::downgrade(&queue)), EventReceiver(queue))
}

// Every queue belongs to one held peer. Only complete, replaceable snapshots
// qualify; accepted/terminal turn transitions and operation receipts remain
// ordered barriers. Never move a newer snapshot across such a barrier.
fn snapshot(event: &InteractiveMspEvent) -> bool {
    match event {
        InteractiveMspEvent::Children(_) | InteractiveMspEvent::Pending(_)
        | InteractiveMspEvent::Compaction(_) => true,
        _ => false,
    }
}
fn same_snapshot(old: &InteractiveMspEvent, new: &InteractiveMspEvent) -> bool {
    match (old, new) {
        (InteractiveMspEvent::Children(_), InteractiveMspEvent::Children(_))
        | (InteractiveMspEvent::Pending(_), InteractiveMspEvent::Pending(_)) => true,
        (InteractiveMspEvent::Compaction(a), InteractiveMspEvent::Compaction(b)) => a.session() == b.session(),
        _ => false,
    }
}

impl EventSender {
    pub(super) fn try_send(&self, event: InteractiveMspEvent) -> Result<(), ()> {
        let queue = self.0.upgrade().ok_or(())?;
        let listener = {
            let mut state = queue.lock().unwrap();
            if state.closed {
                return Err(());
            }
            match event {
                InteractiveMspEvent::Closed(close) => {
                    state.closed = true;
                    state.terminal = Some(close);
                }
                _ => {
                    if snapshot(&event) {
                        if let Some(index) = state.pending.iter().rposition(|old| !snapshot(old))
                            .map_or_else(|| state.pending.iter().position(|old| same_snapshot(old, &event)),
                                |barrier| state.pending.iter().enumerate().skip(barrier + 1)
                                    .find_map(|(i, old)| same_snapshot(old, &event).then_some(i)))
                        {
                            state.pending.remove(index);
                        }
                    }
                    if state.pending.len() >= CAPACITY { return Err(()); }
                    state.pending.push_back(event);
                },
            }
            state.listener.take()
        };
        if let Some(waker) = listener {
            waker.wake();
        }
        Ok(())
    }
}

impl EventReceiver {
    pub(super) fn pop(&self) -> Option<InteractiveMspEvent> {
        let mut state = self.0.lock().unwrap();
        state
            .pending
            .pop_front()
            .or_else(|| state.terminal.take().map(InteractiveMspEvent::Closed))
    }

    pub(super) fn poll_ready(&self, cx: &mut Context<'_>) -> Poll<()> {
        // Test and register under the same lock to cover the drain-to-sleep race.
        let mut state = self.0.lock().unwrap();
        if !state.pending.is_empty() || state.terminal.is_some() {
            return Poll::Ready(());
        }
        if state
            .listener
            .as_ref()
            .is_none_or(|old| !old.will_wake(cx.waker()))
        {
            let previous = state.listener.replace(cx.waker().clone());
            drop(state);
            drop(previous);
        }
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        task::Wake,
    };

    #[derive(Default)]
    struct Counter(AtomicUsize);
    impl Wake for Counter {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn update() -> InteractiveMspEvent {
        InteractiveMspEvent::Children(Vec::new())
    }
    fn receipt() -> InteractiveMspEvent {
        use super::super::{ChildControlInput, InteractiveChildAction, InteractiveReadResult, InteractiveReadStatus};
        let action = InteractiveChildAction::ReadResult;
        InteractiveMspEvent::ReadResult(InteractiveReadResult {
            action, session_id:"session".into(), item_id:"item".into(), revision:1,
            command_id:"command".into(), status:InteractiveReadStatus::Accepted,
            actor:Arc::new(()), issued:Arc::new(("session".into(),"item".into(),1,"command".into(),ChildControlInput::Action(action))),
            owned_turn:None, observed:InteractiveReadStatus::Accepted,
        })
    }
    fn close() -> InteractiveMspEvent {
        InteractiveMspEvent::Closed(InteractiveClose {
            clean_exit: false,
            cleanup_confirmed: false,
            failure: Some(super::super::ProcessError::CleanupUnknown),
        })
    }

    #[test]
    fn stream_queue_delivers_terminal_once_after_backpressure() {
        let (send, receive) = event_channel();
        let wake = Arc::new(Counter::default());
        let waker = Waker::from(wake.clone());
        let mut cx = Context::from_waker(&waker);
        assert!(receive.poll_ready(&mut cx).is_pending());
        // Populate with nonreplaceable events to exercise full-queue handling.
        for _ in 0..CAPACITY { send.try_send(receipt()).unwrap(); }
        assert!(send.try_send(update()).is_err());
        send.try_send(close()).unwrap();
        assert!(send.try_send(close()).is_err());
        assert!(send.try_send(update()).is_err());
        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
        for _ in 0..CAPACITY {
            assert!(receive.poll_ready(&mut cx).is_ready());
            assert!(matches!(
                receive.pop(),
                Some(InteractiveMspEvent::ReadResult(_))
            ));
        }
        assert!(receive.poll_ready(&mut cx).is_ready());
        assert!(
            matches!(receive.pop(), Some(InteractiveMspEvent::Closed(c)) if !c.cleanup_confirmed && !c.clean_exit)
        );
        assert!(receive.pop().is_none());
        assert!(receive.poll_ready(&mut cx).is_pending());
    }

    #[test]
    fn snapshots_coalesce_without_crossing_ordered_barriers() {
        let (send, receive) = event_channel();
        for _ in 0..(CAPACITY * 8) { send.try_send(update()).unwrap(); }
        assert_eq!(receive.0.lock().unwrap().pending.len(), 1);
        // A nonreplaceable event models a receipt barrier. The later state
        // must stay after it instead of overwriting the earlier snapshot.
        send.try_send(receipt()).unwrap();
        for _ in 0..(CAPACITY * 8) { send.try_send(update()).unwrap(); }
        send.try_send(close()).unwrap();
        assert!(matches!(receive.pop(), Some(InteractiveMspEvent::Children(_))));
        assert!(matches!(receive.pop(), Some(InteractiveMspEvent::ReadResult(_))));
        assert!(matches!(receive.pop(), Some(InteractiveMspEvent::Children(_))));
        assert!(matches!(receive.pop(), Some(InteractiveMspEvent::Closed(_))));
        assert!(receive.pop().is_none());
    }

    #[test]
    fn compaction_coalesces_only_within_the_same_session() {
        use super::super::{InteractiveCompaction, Shared};
        use musebench_core::msp_handshake::CompactionView;
        let shared = Shared::new();
        let event = |session: &str, turn: &str| InteractiveMspEvent::Compaction(
            InteractiveCompaction::observed(&shared, session, CompactionView {
                terminal_turn: Some(turn.into()), ..Default::default()
            })
        );
        let (send, receive) = event_channel();
        send.try_send(event("a", "old")).unwrap();
        send.try_send(event("b", "other")).unwrap();
        send.try_send(event("a", "new")).unwrap();
        assert!(matches!(receive.pop(), Some(InteractiveMspEvent::Compaction(v)) if v.session() == "b" && v.view().terminal_turn.as_deref() == Some("other")));
        assert!(matches!(receive.pop(), Some(InteractiveMspEvent::Compaction(v)) if v.session() == "a" && v.view().terminal_turn.as_deref() == Some("new")));
        assert!(receive.pop().is_none());
    }

    #[test]
    fn stream_queue_one_wakeup_per_burst_per_owner() {
        let lanes: Vec<_> = (0..4)
            .map(|_| {
                let (send, receive) = event_channel();
                let wake = Arc::new(Counter::default());
                let waker = Waker::from(wake.clone());
                assert!(
                    receive
                        .poll_ready(&mut Context::from_waker(&waker))
                        .is_pending()
                );
                (send, receive, wake)
            })
            .collect();
        for (i, (send, receive, wake)) in lanes.iter().enumerate() {
            let sender = send.clone();
            std::thread::spawn(move || {
                // Exercise a burst of ordered events, which must all survive
                // even though the listener is notified only once.
                for _ in 0..3 {
                    sender.try_send(receipt()).unwrap();
                }
            })
            .join()
            .unwrap();
            assert_eq!(wake.0.load(Ordering::SeqCst), 1);
            assert!(
                lanes
                    .iter()
                    .skip(i + 1)
                    .all(|(_, _, n)| n.0.load(Ordering::SeqCst) == 0)
            );
            let waker = Waker::from(wake.clone());
            for _ in 0..3 {
                assert!(matches!(receive.pop(), Some(InteractiveMspEvent::ReadResult(_))));
            }
            assert!(receive.pop().is_none());
            send.try_send(update()).unwrap();
            assert!(
                receive
                    .poll_ready(&mut Context::from_waker(&waker))
                    .is_ready()
            );
            receive.pop().unwrap();
            assert!(
                receive
                    .poll_ready(&mut Context::from_waker(&waker))
                    .is_pending()
            );
            send.try_send(close()).unwrap();
            assert_eq!(wake.0.load(Ordering::SeqCst), 2);
        }
        let (send, receive) = event_channel();
        drop(receive);
        assert!(send.try_send(update()).is_err());
    }
}
