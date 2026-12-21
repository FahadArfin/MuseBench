//! Thin UI adapter for the one reviewed HostHandle. No actor, mailbox, store or detached request task.
use crate::host_service::HostHandle;
use musebench_bridge::HostError;
use musebench_core::{code_protocol::*, code_state::*};
use std::collections::BTreeMap;
pub struct CodeCommand {
    pub selection_epoch: u64,
    pub target: Option<Target>,
    pub operation: CodeOperation,
}
pub struct CodeServiceHandle {
    host: HostHandle,
    generation: String,
    pending: BTreeMap<String, CodeTicket>,
    closing: bool,
}
impl CodeServiceHandle {
    pub(crate) fn measurement_history_baseline(&self) -> Result<Option<crate::host_service::MeasurementHistorySnapshot>, HostError> {
        if self.closing { return Err(HostError::UnknownOutcome); }
        self.host.measurement_history_baseline()
    }
    pub(crate) fn measurement_history_causal_snapshot(&self) -> Result<Option<crate::host_service::MeasurementHistorySnapshot>, HostError> {
        if self.closing { return Err(HostError::UnknownOutcome); }
        self.host.measurement_history_causal_snapshot()
    }
    pub(crate) fn measurement_history_stage(&self) -> &'static str { if self.closing { "closing" } else { self.host.measurement_history_stage() } }
    pub(crate) fn request_measurement_history_refresh(&self) -> Result<u64, HostError> {
        if self.closing {return Err(HostError::Rejected);} self.host.request_measurement_history_refresh()
    }
    pub(crate) fn measurement_history_refresh(&self,token:u64) -> Result<Option<crate::host_service::MeasurementHistorySnapshot>, HostError> {
        if self.closing {return Err(HostError::UnknownOutcome);} self.host.measurement_history_refresh(token)
    }
    pub fn new(host: HostHandle, generation: String) -> Self {
        Self {
            host,
            generation,
            pending: BTreeMap::new(),
            closing: false,
        }
    }
    pub fn is_ready(&self) -> bool {
        !self.closing && self.host.is_ready()
    }
    /// Actor termination is not a confirmed process-cleanup receipt.
    pub fn is_closed(&self) -> bool {
        self.host.is_closed()
    }
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }
    pub fn pending_tickets(&self) -> impl Iterator<Item = &CodeTicket> {
        self.pending.values()
    }
    pub fn begin_close(&mut self) {
        self.closing = true;
    }
    /// Reopen this local facade only after its own receipts have been consumed.
    /// The view must also validate its retained unknown-outcome state.
    pub fn resume_close(&mut self) -> bool {
        if !self.closing || !self.pending.is_empty() || !self.host.is_ready() {
            return false;
        }
        self.closing = false;
        true
    }
    pub fn send(&mut self, command: CodeCommand) -> Result<(), HostError> {
        if self.closing || self.pending.len() >= 32 {
            return Err(HostError::Rejected);
        }
        let method = command.operation.method();
        let tasks_query = match &command.operation {
            CodeOperation::CodeTasksPage(params) => Some(CodeTasksQuery {
                project_id: params.project_id.clone(),
                include_archived: params.include_archived,
            }),
            _ => None,
        };
        // HostHandle reserves the single global count/byte budget BEFORE enqueue. Only IDs/typed target metadata live here.
        let id = self.host.submit(command.operation)?;
        self.pending.insert(
            id.clone(),
            CodeTicket {
                id,
                generation: self.generation.clone(),
                selection_epoch: command.selection_epoch,
                target: command.target,
                method,
                tasks_query,
            },
        );
        Ok(())
    }
    pub fn poll(&mut self) -> Vec<CodeEvent> {
        self.poll_owned(None)
    }
    #[cfg(test)]
    pub(crate) fn poll_holding_for_test(&mut self, held_id: Option<&str>) -> Vec<CodeEvent> {
        self.poll_owned(held_id)
    }
    fn poll_owned(&mut self, held_id: Option<&str>) -> Vec<CodeEvent> {
        let mut events = vec![];
        let ids: Vec<_> = self.pending.keys().cloned().collect();
        for id in ids {
            if held_id == Some(id.as_str()) {
                continue;
            }
            if let Some(result) = self.host.take_response(&id) {
                let ticket = self.pending.remove(&id).expect("owned outstanding ID");
                events.push(CodeEvent::Completed {
                    ticket,
                    result: result.map(Box::new).map_err(|error| match error {
                        HostError::Rejected => CodeFailure::Rejected,
                        HostError::Conflict => CodeFailure::Conflict,
                        HostError::Stale => CodeFailure::Stale,
                        HostError::Disconnected => CodeFailure::Disconnected,
                        HostError::UnknownOutcome => CodeFailure::Unknown,
                    }),
                });
            }
        }
        if let Some(event) = self.host.take_invalidation() {
            events.push(CodeEvent::Invalidated {
                generation: self.generation.clone(),
                revision: event.revision,
            });
        }
        events
    }
}
