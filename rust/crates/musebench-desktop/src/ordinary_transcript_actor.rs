use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use musebench_core::chat_transcript;
use sha2::{Digest, Sha256};

pub(crate) struct TranscriptTicket(Receiver<Result<Zeroizing<Vec<u8>>, HostError>>);

impl TranscriptTicket {
    pub(crate) fn poll(&self) -> Option<Result<Zeroizing<Vec<u8>>, HostError>> {
        match self.0.try_recv() {
            Ok(value) => Some(value),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}

impl OrdinaryCodeActor {
    pub(crate) fn read_transcript(
        &self,
        project: String,
        task: String,
        selection: String,
    ) -> Result<TranscriptTicket, HostError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::Transcript(project, task, selection, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(TranscriptTicket(rx))
    }
}

impl Lane {
    pub(super) fn read_transcript(
        &mut self,
        project: String,
        task: String,
        selection: String,
    ) -> Result<Zeroizing<Vec<u8>>, HostError> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut request = |params| self.file_channel("ordinary-chat-transcript", params, deadline);
        let begin = request(
            json!({"phase":"begin","projectId":project,"taskId":task,"selection":selection}),
        )?;
        if begin["format"] != "task-text-v1" {
            return Err(HostError::Rejected);
        }
        let id = begin["id"]
            .as_str()
            .filter(|s| s.len() == 36)
            .ok_or(HostError::Rejected)?;
        let total = begin["bytes"]
            .as_u64()
            .filter(|n| (8..=chat_transcript::SOURCE_LIMIT as u64).contains(n))
            .ok_or(HostError::Rejected)? as usize;
        let expected = begin["sha256"]
            .as_str()
            .filter(|s| s.len() == 64)
            .ok_or(HostError::Rejected)?;
        let mut body = Zeroizing::new(Vec::with_capacity(total));
        while body.len() < total {
            let page = request(json!({"phase":"read","id":id,"offset":body.len()}))?;
            let encoded = page["data"]
                .as_str()
                .filter(|s| s.len() <= 32768)
                .ok_or(HostError::Rejected)?;
            let bytes = Zeroizing::new(STANDARD.decode(encoded).map_err(|_| HostError::Rejected)?);
            if page["offset"].as_u64() != Some(body.len() as u64)
                || bytes.len() != (total - body.len()).min(24576)
            {
                return Err(HostError::Rejected);
            }
            body.extend_from_slice(&bytes);
        }
        if format!("{:x}", Sha256::digest(&*body)) != expected
            || request(json!({"phase":"finish","id":id}))? != json!({"finished":true})
        {
            return Err(HostError::Rejected);
        }
        let mut markdown = Zeroizing::new(Vec::new());
        chat_transcript::render(&body, &mut markdown).ok_or(HostError::Rejected)?;
        Ok(markdown)
    }
}
