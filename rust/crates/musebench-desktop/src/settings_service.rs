//! Settings leaf mailbox on the one inherited-pipe actor and shared 32/8 MiB budget.
use crate::{
    settings::{SettingsBinding, SettingsTransport},
    shared_budget::{Reservation, SharedBudget},
};
use musebench_core::{
    settings::{SettingsContext, SettingsReply, SettingsRequest, SettingsStatus},
    settings_protocol::{method_params, SETTINGS_FRAME_BYTES},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock, Weak,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsTicket {
    pub generation: String,
    pub id: u64,
}
pub struct SettingsCommand {
    pub wire_id: String,
    pub ticket: SettingsTicket,
    pub method: &'static str,
    pub params: Value,
}
struct Pending {
    reservation: Reservation,
    dispatched: bool,
    mutation: bool,
    method: &'static str,
    expected_revision: Option<u64>,
    completion: Option<Result<SettingsReply, SettingsStatus>>,
}
struct State {
    budget: Arc<SharedBudget>,
    consumers: Weak<()>,
    generation: String,
    namespace: u64,
    next: u64,
    closed: bool,
    fenced: bool,
    unknown: bool,
    close_id: Option<String>,
    close_ticket: Option<u64>,
    commands: VecDeque<SettingsCommand>,
    pending: BTreeMap<u64, Pending>,
}
#[derive(Clone)]
pub struct SettingsServiceHandle {
    state: Arc<Mutex<State>>,
    // Attached once before work admission. Observation must not depend on the
    // actor's unrelated mailbox lock; the authority retains its own guards.
    platform_authority: Arc<OnceLock<crate::native_platform_scope::NativeSettingsAuthority>>,
    _lifetime: Arc<()>,
    generation: String,
}
pub struct SettingsServiceEndpoint {
    state: Arc<Mutex<State>>,
}

pub fn channel_with_budget(
    generation: String,
    budget: Arc<SharedBudget>,
) -> (SettingsServiceHandle, SettingsServiceEndpoint) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let namespace = NEXT.fetch_add(1, Ordering::Relaxed);
    assert!(namespace != u64::MAX, "settings channel identity exhausted");
    let lifetime = Arc::new(());
    let state = Arc::new(Mutex::new(State {
        budget,
        consumers: Arc::downgrade(&lifetime),
        generation: generation.clone(),
        namespace,
        next: 0,
        closed: false,
        fenced: false,
        unknown: false,
        close_id: None,
        close_ticket: None,
        commands: VecDeque::new(),
        pending: BTreeMap::new(),
    }));
    (
        SettingsServiceHandle {
            state: state.clone(),
            platform_authority: Arc::new(OnceLock::new()),
            _lifetime: lifetime,
            generation,
        },
        SettingsServiceEndpoint { state },
    )
}
impl SettingsServiceHandle {
    pub fn set_platform_authority(
        &self,
        authority: crate::native_platform_scope::NativeSettingsAuthority,
    ) -> Result<(), SettingsStatus> {
        let state = self
            .state
            .try_lock()
            .map_err(|_| SettingsStatus::Unavailable)?;
        if self.platform_authority.get().is_some() || !state.pending.is_empty() {
            return Err(SettingsStatus::Denied);
        }
        self.platform_authority
            .set(authority)
            .map_err(|_| SettingsStatus::Denied)
    }
    pub fn generation(&self) -> &str {
        &self.generation
    }
    /// Caller owns a real native scope closure. This does not launch or discover a host.
    pub fn binding(&self, scope: Rc<dyn Fn() -> SettingsContext>) -> SettingsBinding {
        SettingsBinding {
            scope,
            transport: Rc::new(self.clone()),
        }
    }
    pub fn submit_request(
        &self,
        request: SettingsRequest,
    ) -> Result<SettingsTicket, SettingsStatus> {
        let (method, params) =
            method_params(&request, &self.generation).ok_or(SettingsStatus::Denied)?;
        let mut state = self
            .state
            .try_lock()
            .map_err(|_| SettingsStatus::Unavailable)?;
        if state.closed || state.fenced {
            return Err(SettingsStatus::Unavailable);
        }
        if state.unknown && method != "snapshot" && method != "close" {
            return Err(SettingsStatus::Unknown);
        }
        if let SettingsRequest::Close { request_id } = &request {
            if let Some(id) = &state.close_id {
                if id == request_id {
                    return state
                        .close_ticket
                        .map(|ticket| SettingsTicket {
                            generation: self.generation.clone(),
                            id: ticket,
                        })
                        .ok_or(SettingsStatus::Unknown);
                }
                return Err(SettingsStatus::Unknown);
            }
        } else if state.close_id.is_some() {
            return Err(SettingsStatus::Unavailable);
        }
        state.next = state
            .next
            .checked_add(1)
            .ok_or(SettingsStatus::Unavailable)?;
        let ticket = SettingsTicket {
            generation: self.generation.clone(),
            id: state.next,
        };
        let command = SettingsCommand {
            wire_id: format!("settings-{}-{}", state.namespace, ticket.id),
            ticket: ticket.clone(),
            method,
            params,
        };
        let bytes = serde_json::to_vec(&envelope(&command))
            .map_err(|_| SettingsStatus::Denied)?
            .len()
            + 4;
        if bytes > SETTINGS_FRAME_BYTES + 4 {
            return Err(SettingsStatus::Denied);
        }
        let reservation = state
            .budget
            .try_reserve(bytes)
            .map_err(|_| SettingsStatus::Unavailable)?;
        let expected_revision = match &request {
            SettingsRequest::Command { context, .. } | SettingsRequest::Secure { context, .. } => {
                Some(context.expected_revision)
            }
            _ => None,
        };
        if let SettingsRequest::Close { request_id } = request {
            state.close_id = Some(request_id);
            state.close_ticket = Some(ticket.id);
        }
        state.pending.insert(
            ticket.id,
            Pending {
                reservation,
                dispatched: false,
                mutation: method != "snapshot",
                method,
                expected_revision,
                completion: None,
            },
        );
        state.commands.push_back(command);
        Ok(ticket)
    }
    pub fn poll_result(&self, ticket: u64) -> Option<Result<SettingsReply, SettingsStatus>> {
        let mut state = self.state.try_lock().ok()?;
        let pending = state.pending.get(&ticket)?;
        pending.completion.as_ref()?;
        state.pending.remove(&ticket)?.completion
    }
}
impl SettingsTransport for SettingsServiceHandle {
    fn observe_scope(&self, context: &SettingsContext) -> Result<(), SettingsStatus> {
        if let Some(authority) = self.platform_authority.get() {
            authority.observe(context)?;
        }
        Ok(())
    }
    fn submit(&self, request: SettingsRequest) -> Result<u64, SettingsStatus> {
        self.submit_request(request).map(|t| t.id)
    }
    fn poll(&self, ticket: u64) -> Option<Result<SettingsReply, SettingsStatus>> {
        self.poll_result(ticket)
    }
}
impl SettingsServiceEndpoint {
    pub fn fence_admission(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.fenced = true;
        }
    }
    pub fn resume_admission(&self) {
        if let Ok(mut state) = self.state.lock() {
            if !state.closed {
                state.fenced = false;
            }
        }
    }
    pub fn is_drained(&self) -> bool {
        self.state.try_lock().is_ok_and(|state| {
            state.commands.is_empty() && state.pending.values().all(|p| p.completion.is_some())
        })
    }
    pub fn is_retired(&self) -> bool {
        self.state.try_lock().is_ok_and(|mut state| {
            if state.consumers.strong_count() == 0 {
                state.commands.clear();
                state
                    .pending
                    .retain(|_, p| p.dispatched && p.completion.is_none());
            }
            state.consumers.strong_count() == 0
                && state.commands.is_empty()
                && state.pending.is_empty()
        })
    }
    pub fn try_recv(&self) -> Option<SettingsCommand> {
        let mut state = self.state.try_lock().ok()?;
        if state.closed {
            return None;
        }
        if state.consumers.strong_count() == 0 {
            state.commands.clear();
            state
                .pending
                .retain(|_, p| p.dispatched && p.completion.is_none());
            return None;
        }
        let command = state.commands.pop_front()?;
        state.pending.get_mut(&command.ticket.id)?.dispatched = true;
        Some(command)
    }
    pub fn complete_framed(
        &self,
        ticket: SettingsTicket,
        result: Result<Value, SettingsStatus>,
        frame_bytes: Option<usize>,
    ) -> Result<(), SettingsStatus> {
        // The pipe actor validates and encodes potentially large replies without
        // holding the admission mutex. Close or a competing completion can win
        // while this work runs, so the ticket is checked again before publishing.
        let (method, mutation, expected_revision) = {
            let state = self.state.lock().map_err(|_| SettingsStatus::Unknown)?;
            if ticket.generation != state.generation {
                return Err(SettingsStatus::Stale);
            }
            let pending = state.pending.get(&ticket.id).ok_or(SettingsStatus::Stale)?;
            if !pending.dispatched || pending.completion.is_some() {
                return Err(SettingsStatus::Stale);
            }
            (pending.method, pending.mutation, pending.expected_revision)
        };
        let invalid = if mutation {
            SettingsStatus::Unknown
        } else {
            SettingsStatus::Unavailable
        };
        let parsed = result.and_then(|value| {
            let reply = serde_json::from_value::<SettingsReply>(value).map_err(|_| invalid)?;
            let valid = match (&reply, method) {
                (SettingsReply::Snapshot(_), "snapshot") => true,
                (SettingsReply::Outcome(outcome), "snapshot") => {
                    outcome.status != SettingsStatus::Completed
                }
                (SettingsReply::Outcome(outcome), "command" | "secure") => {
                    outcome.status != SettingsStatus::Completed
                        || expected_revision.is_some_and(|expected| {
                            outcome.revision.is_some_and(|actual| actual > expected)
                        })
                }
                (SettingsReply::Close(receipt), "close") => receipt.owner_id == "settings",
                _ => false,
            };
            if valid {
                Ok(reply)
            } else {
                Err(invalid)
            }
        });
        let bytes = match &parsed {
            Ok(reply) => {
                serde_json::to_vec(reply)
                    .map(|encoded| encoded.len() + 4)
                    .unwrap_or(SETTINGS_FRAME_BYTES + 5)
            }
            Err(_) => 64,
        };
        let mut state = self.state.lock().map_err(|_| SettingsStatus::Unknown)?;
        if ticket.generation != state.generation {
            return Err(SettingsStatus::Stale);
        }
        let pending = state.pending.get_mut(&ticket.id).ok_or(SettingsStatus::Stale)?;
        if !pending.dispatched || pending.completion.is_some() {
            return Err(SettingsStatus::Stale);
        }
        let oversized = bytes > SETTINGS_FRAME_BYTES + 4
            || frame_bytes.is_some_and(|n| n > SETTINGS_FRAME_BYTES + 4);
        let poisoned = if oversized
            || pending
                .reservation
                .resize(frame_bytes.unwrap_or(bytes).max(bytes))
                .is_err()
        {
            let _ = pending.reservation.resize(64);
            pending.completion = Some(Err(if pending.mutation {
                SettingsStatus::Unknown
            } else {
                SettingsStatus::Unavailable
            }));
            true
        } else {
            pending.completion = Some(parsed);
            false
        };
        let terminal_unknown = pending
            .completion
            .as_ref()
            .is_some_and(|result| match result {
                Err(SettingsStatus::Unknown) => true,
                Ok(SettingsReply::Outcome(outcome)) => outcome.status == SettingsStatus::Unknown,
                Ok(SettingsReply::Close(receipt)) => receipt.unknown || !receipt.confirmed,
                _ => false,
            });
        state.unknown |= terminal_unknown;
        if poisoned {
            state.budget.close();
            Err(SettingsStatus::Unknown)
        } else {
            Ok(())
        }
    }
    pub fn close(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.closed = true;
            state.commands.clear();
            for pending in state.pending.values_mut() {
                if pending.completion.is_none() {
                    pending.completion = Some(Err(if pending.dispatched && pending.mutation {
                        SettingsStatus::Unknown
                    } else {
                        SettingsStatus::Unavailable
                    }));
                    let _ = pending.reservation.resize(64);
                }
            }
        }
    }
}
impl Drop for SettingsServiceEndpoint {
    fn drop(&mut self) {
        self.close();
    }
}
pub fn envelope(command: &SettingsCommand) -> Value {
    json!({"protocol":2,"generation":command.ticket.generation,"kind":"settings.native.request","domain":"settings","requestId":command.wire_id,"method":command.method,"params":command.params})
}

#[cfg(test)]
mod tests {
    use super::*;
    use musebench_core::settings::{SettingsOutcome, SettingsSection};
    #[test]
    fn scope_observation_does_not_depend_on_unrelated_mailbox_lock() {
        for attached in [false, true] {
            let (handle, endpoint) = channel_with_budget("host".into(), SharedBudget::new());
            let authority = crate::native_platform_scope::NativeSettingsAuthority::default();
            if attached {
                handle.set_platform_authority(authority.clone()).unwrap();
            }
            let context = SettingsContext {
                scope_id: "project".into(),
                generation: "host".into(),
                account_generation: 0,
                expected_revision: 1,
            };
            let guard = endpoint.state.lock().unwrap();
            let observing = handle.clone();
            let captured = context.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = std::thread::spawn(move || {
                tx.send(SettingsTransport::observe_scope(&observing, &captured))
                    .unwrap();
            });
            let result = rx.recv_timeout(std::time::Duration::from_secs(1));
            drop(guard);
            worker.join().unwrap();
            assert_eq!(
                result,
                Ok(Ok(())),
                "ordinary mailbox contention must not synthesize an authority failure; attached={attached}"
            );
            if attached {
                let owner = musebench_platform::native_background::OwnerIdentity::new(
                    1, "fixture", "window",
                )
                .unwrap();
                assert!(
                    authority.issue("scope-proof", &owner, &context).is_ok(),
                    "observation must reach the real native authority rather than being skipped"
                );
                assert!(!authority.unknown());
            }
        }
    }
    #[test]
    fn authority_binding_is_once_before_work_and_shared_by_earlier_clones() {
        let (handle, _endpoint) = channel_with_budget("host".into(), SharedBudget::new());
        let clone = handle.clone();
        let authority = crate::native_platform_scope::NativeSettingsAuthority::default();
        handle.set_platform_authority(authority.clone()).unwrap();
        assert_eq!(
            clone.set_platform_authority(
                crate::native_platform_scope::NativeSettingsAuthority::default()
            ),
            Err(SettingsStatus::Denied)
        );
        let context = SettingsContext {
            scope_id: "project".into(),
            generation: "host".into(),
            account_generation: 0,
            expected_revision: 1,
        };
        SettingsTransport::observe_scope(&clone, &context).unwrap();
        let owner =
            musebench_platform::native_background::OwnerIdentity::new(1, "fixture", "window")
                .unwrap();
        assert!(authority.issue("clone-observed", &owner, &context).is_ok());
        let (busy, _endpoint) = channel_with_budget("host".into(), SharedBudget::new());
        busy.submit_request(SettingsRequest::Snapshot {
            section: SettingsSection::Appearance,
        })
        .unwrap();
        let rejected = crate::native_platform_scope::NativeSettingsAuthority::default();
        assert_eq!(
            busy.set_platform_authority(rejected.clone()),
            Err(SettingsStatus::Denied)
        );
        SettingsTransport::observe_scope(&busy, &context).unwrap();
        assert!(
            matches!(
                rejected.issue("never-bound", &owner, &context),
                Err(SettingsStatus::Stale)
            ),
            "rejected binding must not partially attach authority"
        );
    }
    #[test]
    fn genuine_authority_unknown_still_fences_scope_observation() {
        let (handle, _endpoint) = channel_with_budget("host".into(), SharedBudget::new());
        let authority = crate::native_platform_scope::NativeSettingsAuthority::default();
        handle.set_platform_authority(authority.clone()).unwrap();
        let mut context = SettingsContext {
            scope_id: "project".into(),
            generation: "host".into(),
            account_generation: 0,
            expected_revision: 1,
        };
        SettingsTransport::observe_scope(&handle, &context).unwrap();
        authority.complete("unknown-native-result", true);
        context.expected_revision = 2;
        assert_eq!(
            SettingsTransport::observe_scope(&handle, &context),
            Err(SettingsStatus::Unknown)
        );
        let owner =
            musebench_platform::native_background::OwnerIdentity::new(1, "fixture", "window")
                .unwrap();
        assert!(matches!(
            authority.issue("fenced", &owner, &context),
            Err(SettingsStatus::Unknown)
        ));
        assert!(authority.unknown());
    }
    #[test]
    fn shared_budget_is_retained_until_exact_receipt_consumption() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("host".into(), budget.clone());
        let ticket = handle
            .submit_request(SettingsRequest::Snapshot {
                section: SettingsSection::Appearance,
            })
            .unwrap();
        assert_eq!(budget.snapshot().0, 1);
        let command = endpoint.try_recv().unwrap();
        assert_eq!(command.method, "snapshot");
        endpoint
            .complete_framed(ticket.clone(), Ok(json!({"status":"unavailable"})), None)
            .unwrap();
        assert_eq!(budget.snapshot().0, 1);
        assert!(matches!(
            handle.poll_result(ticket.id),
            Some(Ok(SettingsReply::Outcome(SettingsOutcome {
                status: SettingsStatus::Unavailable,
                ..
            })))
        ));
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn malformed_mutation_latches_unknown_and_close_is_exact_once() {
        let (handle, endpoint) = channel_with_budget("host".into(), SharedBudget::new());
        let context = SettingsContext {
            scope_id: "project".into(),
            generation: "host".into(),
            account_generation: 0,
            expected_revision: 1,
        };
        let ticket = handle
            .submit_request(SettingsRequest::Command {
                context: context.clone(),
                input: musebench_core::settings::SettingsCommand::Preference {
                    key: "theme".into(),
                    value: json!("light"),
                },
            })
            .unwrap();
        endpoint.try_recv().unwrap();
        endpoint
            .complete_framed(ticket.clone(), Ok(json!({"secret":"wrong-shape"})), None)
            .unwrap();
        assert!(matches!(
            handle.poll_result(ticket.id),
            Some(Err(SettingsStatus::Unknown))
        ));
        assert!(matches!(
            handle.submit_request(SettingsRequest::Command {
                context,
                input: musebench_core::settings::SettingsCommand::Preference {
                    key: "theme".into(),
                    value: json!("dark")
                }
            }),
            Err(SettingsStatus::Unknown)
        ));
        let close = SettingsRequest::Close {
            request_id: "close-1".into(),
        };
        let first = handle.submit_request(close.clone()).unwrap();
        assert_eq!(handle.submit_request(close).unwrap(), first);
        assert!(endpoint.try_recv().is_some());
        assert!(endpoint.try_recv().is_none());
    }
    #[test]
    fn clone_drop_and_poll_do_not_wait_for_held_mailbox() {
        let (handle, endpoint) = channel_with_budget("host".into(), SharedBudget::new());
        let guard = endpoint.state.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let clone = handle.clone();
            assert!(clone.poll_result(1).is_none());
            drop(handle);
            drop(clone);
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(std::time::Duration::from_secs(1)).is_ok());
        drop(guard);
        worker.join().unwrap();
    }
    #[test]
    fn close_marks_dispatched_mutation_unknown_and_rejects_late_completion() {
        let (handle, endpoint) = channel_with_budget("host".into(), SharedBudget::new());
        let context = SettingsContext {
            scope_id: "project".into(), generation: "host".into(),
            account_generation: 0, expected_revision: 1,
        };
        let ticket = handle.submit_request(SettingsRequest::Command {
            context,
            input: musebench_core::settings::SettingsCommand::Preference {
                key: "theme".into(), value: json!("light"),
            },
        }).unwrap();
        endpoint.try_recv().unwrap();
        endpoint.close();
        assert!(matches!(handle.poll_result(ticket.id), Some(Err(SettingsStatus::Unknown))));
        assert!(matches!(endpoint.complete_framed(ticket, Ok(json!({"status":"unavailable"})), None), Err(SettingsStatus::Stale)));
        endpoint.resume_admission();
        assert!(matches!(handle.submit_request(SettingsRequest::Snapshot { section: SettingsSection::Appearance }), Err(SettingsStatus::Unavailable)));
    }

    #[test]
    fn lifecycle_fence_preserves_admitted_work_and_close_classifies_pending() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("host".into(), budget.clone());
        let context = SettingsContext {
            scope_id: "project".into(), generation: "host".into(),
            account_generation: 0, expected_revision: 1,
        };
        let mutation = handle.submit_request(SettingsRequest::Command {
            context,
            input: musebench_core::settings::SettingsCommand::Preference {
                key: "theme".into(), value: json!("light"),
            },
        }).unwrap();
        endpoint.fence_admission();
        assert!(matches!(handle.submit_request(SettingsRequest::Snapshot {
            section: SettingsSection::Appearance,
        }), Err(SettingsStatus::Unavailable)));
        assert_eq!(endpoint.try_recv().unwrap().ticket, mutation);
        endpoint.resume_admission();
        let queued = handle.submit_request(SettingsRequest::Snapshot {
            section: SettingsSection::Appearance,
        }).unwrap();
        endpoint.close();
        assert!(matches!(handle.poll_result(mutation.id), Some(Err(SettingsStatus::Unknown))));
        assert!(matches!(handle.poll_result(queued.id), Some(Err(SettingsStatus::Unavailable))));
        assert_eq!(budget.snapshot(), (0, 0));
        assert!(matches!(endpoint.complete_framed(mutation, Ok(json!({"status":"unavailable"})), None), Err(SettingsStatus::Stale)));
    }

}
