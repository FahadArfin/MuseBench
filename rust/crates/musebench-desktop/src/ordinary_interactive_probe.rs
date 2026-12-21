use super::*;
use musebench_platform::{
    process::{MspCapabilityReceipt, ProcessError},
    windows_services::VerifiedMuseExecutable,
};
use std::sync::Arc;

pub(super) struct Request {
    image: Arc<VerifiedMuseExecutable>,
    target: Target,
    selection: String,
}

impl OrdinaryCodeActor {
    pub(crate) fn check_reviewed_interactive_host(
        &self,
        image: Arc<VerifiedMuseExecutable>,
        target: Target,
        selection: String,
    ) -> Result<Receiver<Result<MspCapabilityReceipt, HostError>>, HostError> {
        if target.task_id.is_none() || !image.is_current_for(&selection) {
            return Err(HostError::Stale);
        }
        let (reply, ticket) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::InteractiveProbe(
                Request {
                    image,
                    target,
                    selection,
                },
                reply,
            ))
            .map_err(|_| HostError::Rejected)?;
        Ok(ticket)
    }
}

impl Lane {
    fn active_probe_root(
        &mut self,
        request: &Request,
        deadline: Instant,
    ) -> Result<String, HostError> {
        let task = request.target.task_id.as_deref().ok_or(HostError::Stale)?;
        let response = self.call(
            OrdinaryCodeOperation::CodeSnapshot(OrdinaryCodeSnapshotParams {}),
            deadline,
            None,
        )?;
        let Some(OrdinaryCodeResult::CodeSnapshot(OrdinaryCodeData::Inline(snapshot))) =
            response.result
        else {
            return Err(HostError::Stale);
        };
        if snapshot.selection != request.selection
            || !snapshot.active.as_ref().is_some_and(|t| {
                t.project_id == request.target.project_id && t.task_id == request.target.task_id
            })
        {
            return Err(HostError::Stale);
        }
        self.worker
            .selected_probe_root(&request.target.project_id, task, deadline)
            .map_err(classify)?
            .ok_or(HostError::Stale)
    }

    pub(super) fn probe_interactive_host(
        &mut self,
        request: Request,
    ) -> Result<MspCapabilityReceipt, HostError> {
        let deadline = Instant::now() + Duration::from_secs(16);
        let root = self.active_probe_root(&request, deadline)?;
        let result = self
            .worker
            .read_explicit_msp_capabilities(
                &request.image,
                &request.selection,
                &root,
                true,
                deadline,
            )
            .map_err(classify)?;
        if !request.image.is_current_for(&request.selection)
            || self.active_probe_root(&request, deadline)? != root
        {
            return Err(HostError::Stale);
        }
        Ok(result)
    }
}

fn classify(error: ProcessError) -> HostError {
    match error {
        ProcessError::Disconnected | ProcessError::CleanupUnknown => HostError::UnknownOutcome,
        _ => HostError::Rejected,
    }
}
