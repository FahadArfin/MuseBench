use super::*;

#[derive(Clone, Copy)]
pub(crate) enum DraftAttachmentKind {
    File,
    Image,
    Browser,
}

impl DraftAttachmentKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Image => "image",
            Self::Browser => "browser",
        }
    }
}

pub(crate) struct DraftAttachmentRemoval {
    pub owner: Target,
    pub selection: String,
    pub revision: musebench_core::protocol::Revision,
    pub kind: DraftAttachmentKind,
    pub index: usize,
}

pub(crate) struct DraftAttachmentTicket(Receiver<Result<(), HostError>>);

impl DraftAttachmentTicket {
    pub(crate) fn poll(&self) -> Option<Result<(), HostError>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}

impl OrdinaryCodeActor {
    pub(crate) fn remove_draft_attachment(
        &self,
        removal: DraftAttachmentRemoval,
    ) -> Result<DraftAttachmentTicket, HostError> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::RemoveDraftAttachment(removal, reply))
            .map_err(|_| HostError::Rejected)?;
        Ok(DraftAttachmentTicket(rx))
    }
}

impl Lane {
    pub(super) fn remove_draft_attachment(
        &mut self,
        removal: DraftAttachmentRemoval,
        deadline: Instant,
    ) -> Result<(), HostError> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let request_id = format!("draft-attachment-{}", self.sequence);
        let frame = Zeroizing::new(encode_frame(&json!({
            "protocol": 1,
            "kind": "ordinary-draft-attachment-remove",
            "generation": self.generation,
            "requestId": request_id,
            "params": {
                "owner": removal.owner,
                "selection": removal.selection,
                "draftRevision": removal.revision.0.to_string(),
                "kind": removal.kind.as_str(),
                "index": removal.index
            }
        }))?);
        self.diagnostic.stage = "draft-attachment.write";
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = self.receive(deadline)?;
        if raw["protocol"] != 1
            || raw["kind"] != "ordinary-draft-attachment-response"
            || raw["method"] != "code.draft.attachment.remove"
            || raw["generation"] != self.generation
            || raw["requestId"] != request_id
            || raw.as_object().is_none_or(|object| object.len() != 6)
            || raw["result"]
                .as_object()
                .is_none_or(|object| object.len() != 1)
        {
            return Err(HostError::UnknownOutcome);
        }
        match raw["result"]["outcome"].as_str() {
            Some("applied") => Ok(()),
            Some("rejected") => Err(HostError::Rejected),
            _ => Err(HostError::UnknownOutcome),
        }
    }
}
