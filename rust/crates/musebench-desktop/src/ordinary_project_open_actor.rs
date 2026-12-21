use super::*;
use crate::platform_runtime::FileGrantCapability;
use musebench_platform::{services::FilePurpose, windows_services::ProjectDirectory};

pub(crate) struct ProjectOpen {
    pub target: Option<Target>,
    pub selection: String,
    pub directory: ProjectDirectory,
    pub grant: FileGrantCapability,
}
pub(super) type HeldProject = Option<(ProjectDirectory, FileGrantCapability)>;
impl OrdinaryCodeActor {
    pub(crate) fn open_project_directory(
        &self,
        value: ProjectOpen,
    ) -> Result<OrdinaryTicket, HostError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::ProjectOpen(value, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(OrdinaryTicket(rx))
    }
}
impl Lane {
    pub(super) fn project_open(
        &mut self,
        value: ProjectOpen,
        held: &mut HeldProject,
        deadline: Instant,
    ) -> Result<OrdinaryCodeResponse, HostError> {
        if held.is_some()
            || value.grant.purpose() != FilePurpose::ProjectOpen
            || !value.grant.is_current()
        {
            return Err(HostError::Rejected);
        }
        let path = value
            .directory
            .source_path()
            .map_err(|_| HostError::Rejected)?
            .to_str()
            .ok_or(HostError::Rejected)?
            .to_owned();
        let (volume, index) = value.directory.identity();
        let params = json!({"target":value.target,"selection":value.selection,"path":path,"volume":volume.to_string(),"index":index.to_string()});
        *held = Some((value.directory, value.grant));
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let id = format!("project-directory-{}", self.sequence);
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":"ordinary-project-directory","generation":self.generation,"requestId":id,"params":params}),
        )?);
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = self.receive(deadline)?;
        if raw["protocol"] != 1
            || raw["kind"] != "ordinary-project-directory-response"
            || raw["generation"] != self.generation
            || raw["requestId"] != id
            || raw.as_object().is_none_or(|v| v.len() != 5)
        {
            return Err(HostError::UnknownOutcome);
        }
        if raw.get("error") == Some(&json!({"code":"unavailable"})) {
            *held = None;
            return Err(HostError::Rejected);
        }
        let cap = raw["result"]["capability"]
            .as_str()
            .filter(|s| musebench_core::protocol::valid_identifier(s))
            .ok_or(HostError::UnknownOutcome)?
            .to_owned();
        let (directory, grant) = held.as_ref().ok_or(HostError::UnknownOutcome)?;
        if directory.revalidate().is_err() || !grant.is_current() {
            *held = None;
            return Err(HostError::Rejected);
        }
        let operation:OrdinaryCodeOperation=serde_json::from_value(json!({"method":"code.project.open","params":{"target":params["target"],"expected":{"selection":params["selection"]},"projectCapability":cap}})).map_err(|_|HostError::Rejected)?;
        let response = self.call(operation, deadline, None)?;
        let known = matches!(response.result.as_ref(),Some(OrdinaryCodeResult::CodeProjectOpen(receipt)) if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied|OrdinaryCodeOutcome::Rejected));
        if known
            && held.as_ref().is_some_and(|(directory, grant)| {
                directory.revalidate().is_ok() && grant.is_current()
            })
        {
            *held = None;
            Ok(response)
        } else {
            Err(HostError::UnknownOutcome)
        }
    }
}
