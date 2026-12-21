//! Private read-only imported history. No task selection or import-preview grant.
use super::*;
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedRead {
    pub search_request_id: String,
    pub id: String,
    pub cursor: Option<String>,
}
#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportedPage {
    pub search_request_id: String,
    pub id: String,
    pub revision: musebench_core::protocol::Revision,
    pub title: String,
    pub coverage: String,
    pub total: u64,
    pub messages: Vec<ImportedMessage>,
    pub next_cursor: Option<String>,
    pub text_page: bool,
    pub excerpt: Option<String>,
}
#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportedMessage {
    pub role: String,
    pub at: Option<String>,
    pub text: String,
    pub truncated: bool,
    pub offset: u64,
    pub text_length: u64,
    pub capture_truncated: bool,
    pub text_cursor: Option<String>,
    pub excerpt_cursor: String,
}
pub struct ImportedTicket(Receiver<Result<Option<ImportedPage>, HostError>>);
impl ImportedTicket {
    pub fn poll(&self) -> Option<Result<Option<ImportedPage>, HostError>> {
        match self.0.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}
impl OrdinaryCodeActor {
    pub fn read_imported(&self, request: ImportedRead) -> Result<ImportedTicket, HostError> {
        if request.search_request_id.is_empty()
            || request.search_request_id.len() > 200
            || !musebench_core::protocol::valid_identifier(&request.id)
            || request
                .cursor
                .as_ref()
                .is_some_and(|s| s.is_empty() || s.len() > 100)
        {
            return Err(HostError::Rejected);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::ImportedRead(request, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(ImportedTicket(rx))
    }
}
impl Lane {
    pub(super) fn read_imported(
        &mut self,
        request: ImportedRead,
        deadline: Instant,
    ) -> Result<Option<ImportedPage>, HostError> {
        self.diagnostic.stage="imported.preconditions";
        if self.late_work.is_some() || self.shutting_down {
            return Ok(None);
        }
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let request_id = format!("ordinary-imported-{}", self.sequence);
        let before = self.last_revision;
        self.diagnostic.stage="imported.encode";
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":"ordinary-imported-native-read","generation":self.generation,"requestId":request_id,"params":request}),
        )?);
        self.diagnostic.stage="imported.write";
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        // Timeout stops this actual actor and joins its owned source; no unjoined retry.
        let mut raw = self.receive(deadline)?;
        if raw["kind"] == "ordinary-imported-page-read" {
            if raw["protocol"] != 1 || raw["generation"] != self.generation || raw["requestId"] != request_id
                || raw.as_object().is_none_or(|o|o.len()!=5) {
                return Err(HostError::UnknownOutcome);
            }
            let source: musebench_platform::ordinary_profile::ImportedPageSource =
                serde_json::from_value(raw["params"].clone()).map_err(|_|HostError::UnknownOutcome)?;
            if request.cursor.is_none() && (source.before.is_some() || source.message_id.is_some() || source.offset!=0)
                || request.cursor.is_some() && source.before.is_none() && source.message_id.is_none() {
                return Err(HostError::UnknownOutcome);
            }
            let limit = deadline.min(Instant::now() + Duration::from_secs(2));
            let value = match self.worker.read_imported_page(&request.id, &source, limit) {
                Ok(Some(page)) => page,
                Ok(None) => Value::Null,
                Err(musebench_platform::process::ProcessError::Rejected) => json!("stale"),
                Err(_) => return Err(HostError::UnknownOutcome),
            };
            let reply=Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-imported-page-result",
                "generation":self.generation,"requestId":request_id,"result":value}))?);
            self.worker.write_frame(&reply,deadline).map_err(|_|HostError::UnknownOutcome)?;
            raw=self.receive(deadline)?;
        }
        self.diagnostic.stage="imported.response-envelope";
        if raw["protocol"] != 1
            || raw["kind"] != "ordinary-imported-response"
            || raw["generation"] != self.generation
            || raw["requestId"] != request_id
            || raw.as_object().is_none_or(|o| o.len() != 5)
        {
            return Err(HostError::UnknownOutcome);
        }
        if raw.get("error").is_some() || self.last_revision != before {
            return Ok(None);
        }
        self.diagnostic.stage="imported.response-size";
        if serde_json::to_vec(&raw["result"])
            .map_err(|_| HostError::UnknownOutcome)?
            .len()
            > 32768
        {
            return Err(HostError::UnknownOutcome);
        }
        self.diagnostic.stage="imported.response-decode";
        let page: ImportedPage =
            serde_json::from_value(raw["result"].clone()).map_err(|_| HostError::UnknownOutcome)?;
        self.diagnostic.stage="imported.response-binding";
        if page.search_request_id != request.search_request_id
            || page.id != request.id
            || page.coverage != "imported"
            || before.is_some_and(|r| page.revision < r)
            || page.title.len() > 4096
            || page.total > 1_000_000
            || (page.text_page && (page.messages.len() != 1 || page.next_cursor.is_some()))
            || page.excerpt.as_ref().is_some_and(|excerpt| {
                !page.text_page
                    || excerpt.len() > 8192
                    || page.messages.first().is_none_or(|m| {
                        *excerpt
                            != format!(
                                "Imported conversation excerpt ({}; {}):\n{}",
                                page.title,
                                m.at.as_deref().unwrap_or("date unavailable"),
                                m.text
                            )
                    })
            })
            || page.messages.len() > 10
            || page.messages.len() as u64 > page.total
            || page.next_cursor.as_ref().is_some_and(|s| s.len() != 36)
            || page.messages.iter().any(|m| {
                !matches!(m.role.as_str(), "user" | "assistant" | "system")
                    || m.text.len() > 2048
                    || m.excerpt_cursor.len() != 36
                    || m.text_length > 1_048_576
                    || m.offset > m.text_length
                    || m.offset
                        .saturating_add(m.text.encode_utf16().count() as u64)
                        > m.text_length
                    || m.truncated
                        != (m.offset + (m.text.encode_utf16().count() as u64) < m.text_length)
                    || m.text_cursor.is_some() != m.truncated
                    || m.text_cursor.as_ref().is_some_and(|s| s.len() != 36)
                    || m.at.as_ref().is_some_and(|s| s.len() > 128)
            })
        {
            return Err(HostError::UnknownOutcome);
        }
        self.diagnostic.stage="imported.complete";
        Ok(Some(page))
    }
}
