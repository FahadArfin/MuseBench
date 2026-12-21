use super::*;
#[derive(Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeclarationRead {
    pub project_id: String,
    pub selection: String,
    pub revision: musebench_core::protocol::Revision,
}
#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeclarationRow {
    pub origin: String,
    pub name: String,
    pub transport: String,
}
#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeclarationPage {
    pub project_id: String,
    pub selection: String,
    pub revision: musebench_core::protocol::Revision,
    pub rows: Vec<DeclarationRow>,
    pub withheld: u64,
    pub read_only: bool,
}
pub struct DeclarationTicket(Receiver<Result<Option<DeclarationPage>, HostError>>);
impl DeclarationTicket {
    pub fn poll(&self) -> Option<Result<Option<DeclarationPage>, HostError>> {
        match self.0.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}
impl OrdinaryCodeActor {
    pub fn read_project_declarations(
        &self,
        request: DeclarationRead,
    ) -> Result<DeclarationTicket, HostError> {
        if !musebench_core::protocol::valid_identifier(&request.project_id)
            || request.selection.is_empty()
            || request.selection.encode_utf16().count() > 4096
        {
            return Err(HostError::Rejected);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::ProjectDeclarations(request, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(DeclarationTicket(rx))
    }
}
impl Lane {
    pub(super) fn project_declarations(
        &mut self,
        request: DeclarationRead,
        deadline: Instant,
    ) -> Result<Option<DeclarationPage>, HostError> {
        if self.late_work.is_some()
            || self.shutting_down
            || self.last_revision.is_some_and(|r| r > request.revision)
        {
            return Ok(None);
        }
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let request_id = format!("ordinary-project-declarations-{}", self.sequence);
        let before = self.last_revision;
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":"ordinary-project-declarations-read","generation":self.generation,"requestId":request_id,"params":request}),
        )?);
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = self.receive(deadline)?;
        if raw["protocol"] != 1
            || raw["kind"] != "ordinary-project-declarations-response"
            || raw["generation"] != self.generation
            || raw["requestId"] != request_id
            || raw.as_object().is_none_or(|v| v.len() != 5)
        {
            return Err(HostError::UnknownOutcome);
        }
        if raw.get("error").is_some() || self.last_revision != before {
            return Ok(None);
        }
        if serde_json::to_vec(&raw["result"])
            .map_err(|_| HostError::UnknownOutcome)?
            .len()
            > 16384
        {
            return Err(HostError::UnknownOutcome);
        }
        let page: DeclarationPage =
            serde_json::from_value(raw["result"].clone()).map_err(|_| HostError::UnknownOutcome)?;
        if !page.read_only
            || page.project_id != request.project_id
            || page.selection != request.selection
            || page.revision != request.revision
            || page.rows.len() > 50
            || page.withheld > 500
            || page.rows.len() as u64 + page.withheld > 500
            || page.rows.iter().any(|row| {
                !matches!(
                    row.origin.as_str(),
                    "Project MCP file" | "Project Muse settings"
                ) || !matches!(
                    row.transport.as_str(),
                    "stdio" | "streamable-http" | "unknown"
                ) || row.name.is_empty()
                    || row.name.len() > 80
                    || !row
                        .name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_. -".contains(&b))
            })
        {
            return Err(HostError::UnknownOutcome);
        }
        Ok(Some(page))
    }
}
