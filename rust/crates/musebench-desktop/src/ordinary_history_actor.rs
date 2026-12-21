use super::*;

struct BodyGrant {
    reference: String,
    task: String,
    message: String,
}

#[derive(Default)]
pub(super) struct IssuedBodies(VecDeque<BodyGrant>);

impl IssuedBodies {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
    fn lookup(&self, reference: &str) -> Option<&BodyGrant> {
        self.0.iter().rev().find(|g| g.reference == reference)
    }
}

impl Lane {
    pub(super) fn remember_message_bodies(
        &mut self,
        request: &OrdinaryCodeRequest,
        response: &OrdinaryCodeResponse,
    ) {
        if let (
            OrdinaryCodeOperation::HistoryRead(input),
            Some(OrdinaryCodeResult::HistoryRead(OrdinaryCodeData::Inline(page))),
        ) = (&request.operation, &response.result)
        {
            for message in &page.messages {
                if message.body_ref.len() > 4096 || message.id.len() > 200 {
                    continue;
                }
                self.history_bodies
                    .0
                    .retain(|g| g.reference != message.body_ref);
                if self.history_bodies.0.len() >= 512 {
                    self.history_bodies.0.pop_front();
                }
                self.history_bodies.0.push_back(BodyGrant {
                    reference: message.body_ref.clone(),
                    task: input.task_id.clone(),
                    message: message.id.clone(),
                });
            }
        }
    }

    pub(super) fn history_reader_kind(
        &self,
        request: &OrdinaryCodeRequest,
    ) -> Option<&'static str> {
        match &request.operation {
            OrdinaryCodeOperation::CodeSnapshot(_) => Some("ordinary-code-snapshot"),
            OrdinaryCodeOperation::CodeDiscoveryInspect(_) => Some("ordinary-discovery-packages"),
            OrdinaryCodeOperation::CodeHistoryFind(_) => Some("ordinary-history-find"),
            OrdinaryCodeOperation::HistoryRead(_) => Some("ordinary-task-page"),
            OrdinaryCodeOperation::CodeChatsSearch(_) => Some("ordinary-chat-search"),
            OrdinaryCodeOperation::CodePromptsRead(_) => Some("ordinary-draft-shelf"),
            OrdinaryCodeOperation::CodeDraftSave(p) if p.text_only == Some(true) => Some("ordinary-draft-plan"),
            OrdinaryCodeOperation::MessageTextRead(p)
                if self.history_bodies.lookup(&p.body_ref).is_some() =>
            {
                Some("ordinary-message-body")
            }
            _ => None,
        }
    }

    pub(super) fn finish_history_read(
        &mut self,
        request: &OrdinaryCodeRequest,
        kind: Option<&str>,
        raw: Value,
        deadline: Instant,
    ) -> Result<Value, HostError> {
        if !matches!(
            raw["kind"].as_str(),
            Some(
                "ordinary-code-snapshot-read" | "ordinary-history-find-read"
                    | "ordinary-task-page-read"
                    | "ordinary-message-body-read"
                    | "ordinary-chat-search-read"
                    | "ordinary-draft-shelf-read"
                    | "ordinary-draft-plan-read"
                    | "ordinary-discovery-packages-read"
            )
        ) {
            return Ok(raw);
        }
        let kind = kind.ok_or(HostError::UnknownOutcome)?;
        if raw["kind"] != format!("{kind}-read")
            || raw["protocol"] != 1
            || raw["generation"] != self.generation
            || raw["requestId"] != request.request_id
        {
            return Err(HostError::UnknownOutcome);
        }
        let fields = raw.as_object().ok_or(HostError::UnknownOutcome)?.len();
        let limit = deadline.min(Instant::now() + Duration::from_secs(2));
        let mut held_packages = None;
        let read = match &request.operation {
            OrdinaryCodeOperation::CodeSnapshot(_) if fields == 5 => self.worker.read_code_snapshot(&raw["params"],limit),
            OrdinaryCodeOperation::CodeDiscoveryInspect(_) if fields == 4 => {
                self.worker.discovery_packages(limit).map(|(value, lease)| {
                    held_packages = Some(lease);
                    Some(value)
                })
            }
            OrdinaryCodeOperation::CodeHistoryFind(p) if fields == 4 => {
                self.worker.find_history(p, limit)
            }
            OrdinaryCodeOperation::HistoryRead(p) if fields == 5 => {
                let source = serde_json::from_value(raw["params"].clone())
                    .map_err(|_| HostError::UnknownOutcome)?;
                self.worker.read_task_page(p, &source, limit)
            }
            OrdinaryCodeOperation::CodeDraftSave(p) if fields == 5 && p.text_only == Some(true) => {
                self.worker.prepare_draft(p, &raw["params"], limit)
            }
            OrdinaryCodeOperation::CodePromptsRead(p) if fields == 4 => {
                self.worker.read_prompt_shelf(p, limit)
            }
            OrdinaryCodeOperation::CodeChatsSearch(p) if fields == 5 => {
                let source = serde_json::from_value(raw["params"].clone())
                    .map_err(|_| HostError::UnknownOutcome)?;
                self.worker.search_saved_chats(p, &source, limit)
            }
            OrdinaryCodeOperation::MessageTextRead(p) if fields == 5 => {
                let source: musebench_platform::ordinary_profile::MessageBodySource =
                    serde_json::from_value(raw["params"].clone())
                        .map_err(|_| HostError::UnknownOutcome)?;
                let grant = self.history_bodies.lookup(&p.body_ref);
                match grant {
                    Some(g)
                        if source.message_id == g.message
                            && (p.cursor.is_some() || source.offset == 0) =>
                    {
                        self.worker.read_message_body(&g.task, &source, limit)
                    }
                    _ => Err(musebench_platform::process::ProcessError::Rejected),
                }
            }
            _ => return Err(HostError::UnknownOutcome),
        };
        let result = match read {
            Ok(Some(value)) => value,
            Ok(None) => Value::Null,
            Err(musebench_platform::process::ProcessError::Rejected) => json!("stale"),
            Err(_) => return Err(HostError::UnknownOutcome),
        };
        let reply = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":format!("{kind}-result"),
            "generation":self.generation,"requestId":request.request_id,"result":result}),
        )?);
        self.worker
            .write_frame(&reply, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let response = self.receive(deadline)?;
        if let Some(lease) = held_packages {
            lease.verify(deadline).map_err(|_| HostError::Rejected)?;
        }
        Ok(response)
    }
}
