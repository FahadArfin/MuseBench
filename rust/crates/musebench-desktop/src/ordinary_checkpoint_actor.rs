use super::*;
use crate::platform_runtime::FileGrantCapability;
use base64::{engine::general_purpose::STANDARD, Engine};
use musebench_platform::windows_services::{
    checkpoint_file::CheckpointFileWrite, ProjectDirectory,
};

pub(crate) struct CheckpointRestore {
    pub directory: ProjectDirectory,
    pub grant: FileGrantCapability,
    pub params: Value,
    pub files: std::collections::BTreeMap<String, (Option<String>, Option<String>)>,
}
pub(super) struct CheckpointQuarantine {
    directory: std::sync::Arc<ProjectDirectory>,
    owners: Vec<CheckpointFileWrite>,
    grant: FileGrantCapability,
}
pub(crate) struct CheckpointTicket(Receiver<Result<Value, HostError>>);
impl CheckpointTicket {
    pub(crate) fn poll(&self) -> Option<Result<Value, HostError>> {
        match self.0.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}
impl OrdinaryCodeActor {
    pub(crate) fn checkpoint_restore(
        &self,
        input: CheckpointRestore,
    ) -> Result<CheckpointTicket, HostError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::CheckpointRestore(input, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(CheckpointTicket(rx))
    }
}
fn digest(value: &str) -> Result<[u8; 32], HostError> {
    if value.len() != 64 {
        return Err(HostError::Rejected);
    }
    let mut result = [0; 32];
    for (i, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        let h = std::str::from_utf8(pair).map_err(|_| HostError::Rejected)?;
        result[i] = u8::from_str_radix(h, 16).map_err(|_| HostError::Rejected)?;
    }
    Ok(result)
}
impl Lane {
    pub(super) fn restore_checkpoint(
        &mut self,
        input: CheckpointRestore,
        deadline: Instant,
    ) -> Result<Value, HostError> {
        if self.checkpoint_quarantine.is_some() {
            return Err(HostError::Rejected);
        }
        let CheckpointRestore {
            directory,
            grant,
            params,
            files,
        } = input;
        let task = params["taskId"]
            .as_str()
            .ok_or(HostError::Rejected)?
            .to_owned();
        let checkpoint = params["id"].as_str().ok_or(HostError::Rejected)?.to_owned();
        if !grant.is_current() || directory.revalidate().is_err() {
            return Err(HostError::Rejected);
        }
        let (volume, index) = directory.identity();
        let source = directory
            .source_path()
            .map_err(|_| HostError::Rejected)?
            .to_str()
            .ok_or(HostError::Rejected)?
            .to_owned();
        self.sequence = self.sequence.checked_add(1).ok_or(HostError::Rejected)?;
        let registration = format!("checkpoint-directory-{}", self.sequence);
        self.sequence = self.sequence.checked_add(1).ok_or(HostError::Rejected)?;
        let id = format!("checkpoint-restore-{}", self.sequence);
        let paths: Vec<_> = files.keys().cloned().collect();
        if paths.is_empty() || paths.len() > 100 || params["paths"] != json!(paths) {
            return Err(HostError::Rejected);
        }
        let operation = OrdinaryCodeOperation::CodeCheckpointRestore(
            serde_json::from_value(params.clone()).map_err(|_| HostError::Rejected)?,
        );
        let request = OrdinaryCodeRequest::new(self.generation.clone(), id.clone(), operation)
            .map_err(|_| HostError::Rejected)?;
        request
            .validate_for_scope(&self.generation, ORDINARY_CODE_SCOPE)
            .map_err(|_| HostError::Rejected)?;
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":"ordinary-checkpoint-directory","generation":self.generation,"requestId":registration,"restoreRequest":request,"params":{"target":params["target"],"selection":params["expected"]["selection"],"path":source,"volume":volume.to_string(),"index":index.to_string()}}),
        )?);
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let registered = self.receive(deadline)?;
        if registered["protocol"] != 1
            || registered["kind"] != "ordinary-checkpoint-directory-response"
            || registered["generation"] != self.generation
            || registered["requestId"] != registration
        {
            return Err(HostError::UnknownOutcome);
        }
        registered["result"]["capability"]
            .as_str()
            .ok_or(HostError::Rejected)?;
        let frame = Zeroizing::new(encode_frame(&request)?);
        self.checkpoint_quarantine = Some(CheckpointQuarantine {
            directory: std::sync::Arc::new(directory),
            owners: Vec::new(),
            grant,
        });
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let mut buffer = Zeroizing::new(Vec::<u8>::new());
        let mut total = None;
        let mut sequence = 0u64;
        let mut published = 0usize;
        let mut operation_id: Option<String> = None;
        let result = (|| -> Result<Value, HostError> {
            loop {
                let raw = self.receive(deadline)?;
                self.diagnostic.stage = "checkpoint.correlation";
                if raw["generation"] != self.generation || raw["requestId"] != id {
                    return Err(HostError::UnknownOutcome);
                }
                if raw["kind"] == "ordinary-checkpoint-publication" {
                    self.diagnostic.stage = "checkpoint.publication-protocol";
                    if raw["protocol"] != 1 {
                        return Err(HostError::UnknownOutcome);
                    }
                    let path = paths.get(published).ok_or(HostError::UnknownOutcome)?;
                    let (before, after) = &files[path];
                    sequence += 1;
                    self.diagnostic.stage = "checkpoint.publication-sequence";
                    if raw["sequence"].as_u64() != Some(sequence) {
                        return Err(HostError::UnknownOutcome);
                    }
                    self.diagnostic.stage = "checkpoint.grant-epoch";
                    if self
                        .checkpoint_quarantine
                        .as_ref()
                        .is_none_or(|q| !q.grant.is_current())
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    let p = &raw["params"];
                    self.diagnostic.stage = "checkpoint.publication-phase";
                    let ok = match p["phase"].as_str() {
                        Some("begin") if total.is_none() => {
                            self.diagnostic.stage = "checkpoint.begin-length";
                            let n = p["byteLength"]
                                .as_u64()
                                .filter(|v| *v <= 16 * 1024 * 1024)
                                .ok_or(HostError::UnknownOutcome)?
                                as usize;
                            self.diagnostic.stage = "checkpoint.begin-hashes";
                            if p["path"].as_str() != Some(path.as_str())
                                || p.get("beforeHash") != Some(&json!(before))
                                || p.get("afterHash") != Some(&json!(after))
                                || p["operationId"]
                                    .as_str()
                                    .is_none_or(|v| v.is_empty() || v.len() > 200)
                            {
                                return Err(HostError::UnknownOutcome);
                            }
                            let op = p["operationId"].as_str().ok_or(HostError::UnknownOutcome)?;
                            if operation_id
                                .as_deref()
                                .is_some_and(|previous| previous != op)
                            {
                                return Err(HostError::UnknownOutcome);
                            }
                            operation_id.get_or_insert_with(|| op.to_owned());
                            total = Some(n);
                            true
                        }
                        Some("chunk") if total.is_some() => {
                            self.diagnostic.stage = "checkpoint.chunk";
                            let offset = usize::try_from(
                                p["offset"].as_u64().ok_or(HostError::UnknownOutcome)?,
                            ).map_err(|_| HostError::UnknownOutcome)?;
                            let encoded = p["data"].as_str().ok_or(HostError::UnknownOutcome)?;
                            // Bound the encoded input before base64 allocates its output.
                            if encoded.len() > 4 * 32768usize.div_ceil(3) {
                                return Err(HostError::UnknownOutcome);
                            }
                            let data = STANDARD
                                .decode(encoded)
                                .map_err(|_| HostError::UnknownOutcome)?;
                            if offset != buffer.len()
                                || data.is_empty()
                                || data.len() > 32768
                                || offset.checked_add(data.len()).is_none_or(|end| total.is_none_or(|limit| end > limit))
                            {
                                return Err(HostError::UnknownOutcome);
                            }
                            buffer.extend_from_slice(&data);
                            true
                        }
                        Some("commit") if total == Some(buffer.len()) => {
                            let quarantine = self
                                .checkpoint_quarantine
                                .as_mut()
                                .ok_or(HostError::UnknownOutcome)?;
                            self.diagnostic.stage = "checkpoint.held-open";
                            let owner = CheckpointFileWrite::prepare_transition_after_pending(
                                quarantine.directory.clone(),
                                path,
                                before.as_deref().map(digest).transpose()?,
                                after.as_deref().map(digest).transpose()?,
                                std::mem::take(&mut *buffer),
                            )
                            .map_err(|failure| {
                                self.diagnostic.stage = failure.stage();
                                HostError::UnknownOutcome
                            })?;
                            self.diagnostic.stage = "checkpoint.held-publish";
                            quarantine.owners.push(owner);
                            quarantine
                                .owners
                                .last_mut()
                                .unwrap()
                                .publish_after_pending()
                                .map_err(|failure| {
                                    self.diagnostic.stage = failure.stage();
                                    HostError::UnknownOutcome
                                })?;
                            published += 1;
                            total = None;
                            true
                        }
                        _ => return Err(HostError::UnknownOutcome),
                    };
                    self.diagnostic.stage = "checkpoint.publication-ack";
                    let reply = Zeroizing::new(encode_frame(
                        &json!({"protocol":1,"kind":"ordinary-checkpoint-publication-result","generation":self.generation,"requestId":id,"sequence":sequence,"applied":ok}),
                    )?);
                    self.worker
                        .write_frame(&reply, deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                    continue;
                }
                self.diagnostic.stage = "checkpoint.result";
                let response = OrdinaryCodeResponse::from_value(raw.clone())
                    .map_err(|_| HostError::UnknownOutcome)?;
                response
                    .validate_for_scope(&self.generation, ORDINARY_CODE_SCOPE)
                    .map_err(|_| HostError::UnknownOutcome)?;
                if response.method != OrdinaryCodeMethod::CodeCheckpointRestore
                    || response.request_id != id
                    || raw["result"]["operationId"] != id
                    || raw["result"]["target"] != params["target"]
                {
                    return Err(HostError::UnknownOutcome);
                }
                if published == 0 && total.is_none() && raw["result"]["outcome"] == "rejected" {
                    return Err(HostError::Rejected);
                }
                if published != paths.len()
                    || total.is_some()
                    || self
                        .checkpoint_quarantine
                        .as_ref()
                        .is_none_or(|q| !q.grant.is_current())
                    || raw["result"]["outcome"] != "applied"
                    || raw["result"]["value"]["paths"] != json!(paths)
                    || raw["result"]["value"]["taskId"] != task
                    || raw["result"]["value"]["checkpointId"] != checkpoint
                    || raw["result"]["value"]["revision"]
                        .as_str()
                        .is_none_or(|v| v.is_empty())
                {
                    return Err(HostError::UnknownOutcome);
                }
                return Ok(raw["result"].clone());
            }
        })();
        if result.is_ok() || matches!(result, Err(HostError::Rejected)) {
            self.checkpoint_quarantine = None;
        }
        result
    }
}
