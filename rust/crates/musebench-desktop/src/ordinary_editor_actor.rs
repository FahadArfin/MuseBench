use super::*;
use crate::editor_service::{
    EditorCommand, EditorOperation, EditorServiceEndpoint, EditorServiceError,
};
use musebench_core::editor::EditorCapability;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) struct EditorLane {
    endpoint: EditorServiceEndpoint,
    item_id: String,
    library_revision: musebench_core::protocol::Revision,
    document_revision: u64,
    editable: bool,
    kind: &'static str,
    flush_id: Option<String>,
    flush_completed: bool,
    pending_flush: Option<EditorCommand>,
    flush_deadline: Option<Instant>,
    busy: Arc<AtomicBool>,
    binding: Option<EditorCapability>,
    closed: bool,
}
impl EditorLane {
    pub(super) fn new(
        endpoint: EditorServiceEndpoint,
        item_id: String,
        library_revision: musebench_core::protocol::Revision,
        document_revision: u64,
        editable: bool,
        kind: &'static str,
        busy: Arc<AtomicBool>,
    ) -> Self {
        Self {
            endpoint,
            item_id,
            library_revision,
            document_revision,
            editable,
            kind,
            flush_id: None,
            flush_completed: false,
            pending_flush: None,
            flush_deadline: None,
            busy,
            binding: None,
            closed: false,
        }
    }
    pub(super) fn retired(&self) -> bool {
        self.closed && self.endpoint.is_retired()
    }
    pub(super) fn has_source(&self) -> bool {
        self.binding.is_some()
    }
    pub(super) fn poll(&mut self, lane: &mut Lane) -> Result<(), HostError> {
        if self.pending_flush.is_some()
            && self
                .flush_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
        {
            let command = self.pending_flush.take().unwrap();
            self.endpoint
                .complete_framed(command.ticket, Err(EditorServiceError::Unknown), None)
                .map_err(|_| HostError::UnknownOutcome)?;
            return Err(HostError::UnknownOutcome);
        }
        let ready_flush = self.flush_completed && self.pending_flush.is_some();
        let next = if ready_flush {
            self.pending_flush.take()
        } else {
            self.endpoint.try_recv()
        };
        let Some(command) = next else {
            if self.endpoint.is_retired() && !self.closed {
                if let Some(binding) = self.binding.as_ref() {
                    let command = EditorCommand {
                        wire_id: String::new(),
                        ticket: crate::editor_service::EditorTicket {
                            generation: lane.generation.clone(),
                            id: 0,
                        },
                        operation: EditorOperation::Revoke {
                            view_id: binding.view_id.clone(),
                        },
                    };
                    if !matches!(self.dispatch(lane, &command), Ok(Ok(_))) {
                        return Err(HostError::UnknownOutcome);
                    }
                } else {
                    self.closed = true;
                }
            }
            return Ok(());
        };
        if let EditorOperation::FlushAwait { flush_id, .. } = &command.operation {
            if self.editable
                && self.flush_id.as_deref() == Some(flush_id.as_str())
                && !self.flush_completed
            {
                if self.pending_flush.is_some() {
                    return Err(HostError::UnknownOutcome);
                }
                self.pending_flush = Some(command);
                return Ok(());
            }
        }
        let completed_flush = matches!(&command.operation, EditorOperation::Dispatch { request, .. }
            if request.method == "editor.flush.completed" && self.flush_id.as_deref() == request.params["flushId"].as_str());
        let result = self.dispatch(lane, &command);
        if completed_flush
            && matches!(&result, Ok(Ok(value)) if value["reply"]["acknowledged"] == true)
        {
            self.flush_completed = true;
        }
        let failed = result.is_err();
        let completion = match result {
            Ok(value) => value,
            Err(_) => Err(EditorServiceError::Unknown),
        };
        self.endpoint
            .complete_framed(command.ticket, completion, None)
            .map_err(|_| HostError::UnknownOutcome)?;
        if failed {
            return Err(HostError::UnknownOutcome);
        }
        Ok(())
    }
    fn source_matches(&self, source: &crate::editor_service::CallbackSource) -> bool {
        !self.closed
            && self.binding.as_ref().is_some_and(|binding| {
                serde_json::to_value(source).ok().is_some_and(|value| {
                    value["generation"] == binding.generation
                        && value["viewId"] == binding.view_id
                        && value["navigationEpoch"] == binding.navigation_epoch
                        && value["url"] == musebench_core::editor::EDITOR_DOCUMENT_URL
                        && value["topFrame"] == true
                })
            })
    }
    fn media_frame(
        &self,
        lane: &mut Lane,
        operation: &str,
        params: Value,
        deadline: Instant,
    ) -> Result<Value, HostError> {
        lane.sequence = lane
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let id = format!("ordinary-editor-media-{}", lane.sequence);
        let kind = format!("ordinary-work-editor-{operation}");
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":kind,"generation":lane.generation,"requestId":id,"params":params}),
        )?);
        lane.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = lane.receive(deadline)?;
        if raw.as_object().is_none_or(|o| o.len() != 5)
            || raw["protocol"] != 1
            || raw["kind"] != format!("{kind}-response")
            || raw["generation"] != lane.generation
            || raw["requestId"] != id
        {
            return Err(HostError::UnknownOutcome);
        }
        if let Some(error) = raw.get("error") {
            return if error == &json!({"code":"unavailable"})
                || error == &json!({"code":"rejected"})
            {
                Err(HostError::Rejected)
            } else {
                Err(HostError::UnknownOutcome)
            };
        }
        raw.get("result").cloned().ok_or(HostError::UnknownOutcome)
    }
    fn load_media(&self, lane: &mut Lane, candidate: &Value) -> Result<(), HostError> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use sha2::{Digest, Sha256};
        use std::io::{Seek, Write};
        let fields = candidate
            .as_object()
            .filter(|o| o.len() == 4)
            .ok_or(HostError::UnknownOutcome)?;
        let asset = fields
            .get("assetId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.encode_utf16().count() <= 128)
            .ok_or(HostError::UnknownOutcome)?;
        let hash = fields
            .get("sha256")
            .and_then(Value::as_str)
            .filter(|v| {
                v.len() == 64
                    && v.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
            .ok_or(HostError::UnknownOutcome)?;
        let bytes = fields
            .get("bytes")
            .and_then(Value::as_u64)
            .filter(|n| *n > 512 * 1024 && *n <= 8 * 1024 * 1024)
            .ok_or(HostError::UnknownOutcome)?;
        let mime = match fields.get("mediaType").and_then(Value::as_str) {
            Some("video/mp4") => "video/mp4",
            Some("video/webm") => "video/webm",
            Some("audio/wav") => "audio/wav",
            Some("audio/ogg") => "audio/ogg",
            Some("audio/mpeg") => "audio/mpeg",
            _ => return Err(HostError::UnknownOutcome),
        };
        let binding = self.binding.as_ref().ok_or(HostError::UnknownOutcome)?;
        let cancel = self.endpoint.media_cancel();
        if cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(120);
        let open=match self.media_frame(lane,"mediaOpen",json!({"viewId":binding.view_id,"navigationEpoch":binding.navigation_epoch,"documentRevision":self.document_revision,"assetId":asset}),deadline){Ok(value)=>value,Err(HostError::Rejected)=>return Ok(()),Err(error)=>return Err(error)};
        if open.as_object().is_none_or(|o| o.len() != 5)
            || open["assetId"] != asset
            || open["mediaType"] != mime
            || open["sha256"] != hash
            || open["bytes"] != bytes
        {
            return Err(HostError::UnknownOutcome);
        }
        let id = open["transferId"]
            .as_str()
            .filter(|id| musebench_core::protocol::valid_identifier(id))
            .ok_or(HostError::UnknownOutcome)?
            .to_owned();
        let mut spool = lane
            .worker
            .create_timeline_media_spool()
            .map_err(|_| HostError::UnknownOutcome)?;
        let mut offset = 0u64;
        let mut digest = Sha256::new();
        let mut first = Vec::new();
        let transfer = (|| -> Result<(), HostError> {
            while offset < bytes {
                if cancel.load(Ordering::Acquire) {
                    return Err(HostError::Rejected);
                }
                let length = (bytes - offset).min(32768);
                let part=self.media_frame(lane,"mediaRead",json!({"viewId":binding.view_id,"navigationEpoch":binding.navigation_epoch,"transferId":id,"offset":offset,"length":length}),deadline)?;
                if part.as_object().is_none_or(|o| o.len() != 3)
                    || part["transferId"] != id
                    || part["offset"] != offset
                {
                    return Err(HostError::UnknownOutcome);
                }
                let text = part["data"]
                    .as_str()
                    .filter(|s| s.len() <= 44000)
                    .ok_or(HostError::UnknownOutcome)?;
                let mut chunk = STANDARD
                    .decode(text)
                    .map_err(|_| HostError::UnknownOutcome)?;
                if chunk.len() != length as usize || STANDARD.encode(&chunk) != text {
                    return Err(HostError::UnknownOutcome);
                }
                if offset == 0 {
                    first.extend_from_slice(&chunk[..chunk.len().min(16)]);
                }
                digest.update(&chunk);
                spool
                    .write_all(&chunk)
                    .map_err(|_| HostError::UnknownOutcome)?;
                chunk.fill(0);
                offset += length;
            }
            Ok(())
        })();
        let closed=self.media_frame(lane,"mediaClose",json!({"viewId":binding.view_id,"navigationEpoch":binding.navigation_epoch,"transferId":id}),Instant::now()+TIMEOUT);
        if matches!(&transfer, Err(HostError::Rejected))
            && (matches!(&closed, Err(HostError::Rejected))
                || matches!(&closed,Ok(value) if value==&json!({"released":true})))
        {
            return Ok(());
        }
        if transfer.is_err()
            || closed.as_ref().is_err()
            || closed.ok() != Some(json!({"released":true}))
        {
            return if cancel.load(Ordering::Acquire) {
                Ok(())
            } else {
                Err(HostError::UnknownOutcome)
            };
        }
        if format!("{:x}", digest.finalize()) != hash
            || !crate::editor_runtime::ordinary_media_signature(mime, &first)
        {
            return Err(HostError::UnknownOutcome);
        }
        spool
            .flush()
            .and_then(|_| spool.sync_all())
            .and_then(|_| spool.rewind())
            .map_err(|_| HostError::UnknownOutcome)?;
        let mut readback = Sha256::new();
        let mut buffer = [0u8; 32768];
        let mut seen = 0u64;
        loop {
            use std::io::Read;
            let n = spool
                .read(&mut buffer)
                .map_err(|_| HostError::UnknownOutcome)?;
            if n == 0 {
                break;
            }
            seen = seen
                .checked_add(n as u64)
                .filter(|n| *n <= bytes)
                .ok_or(HostError::UnknownOutcome)?;
            readback.update(&buffer[..n]);
        }
        buffer.fill(0);
        if seen != bytes || format!("{:x}", readback.finalize()) != hash {
            return Err(HostError::UnknownOutcome);
        }
        spool.rewind().map_err(|_| HostError::UnknownOutcome)?;
        if cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        match self
            .endpoint
            .install_media(crate::editor_service::EditorMedia {
                asset_id: asset.into(),
                hash: hash.into(),
                mime,
                revision: self.document_revision,
                file: Arc::new(spool),
                bytes,
                revoked: Arc::new(AtomicBool::new(false)),
                used: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            }) {
            Ok(()) => Ok(()),
            Err(_) if cancel.load(Ordering::Acquire) => Ok(()),
            Err(_) => Err(HostError::UnknownOutcome),
        }
    }
    fn dispatch(
        &mut self,
        lane: &mut Lane,
        command: &EditorCommand,
    ) -> Result<Result<Value, EditorServiceError>, HostError> {
        let (operation, params) = match &command.operation {
            EditorOperation::Register {
                view_id,
                navigation_epoch,
                item_id,
                methods,
                commands,
            } if !self.closed
                && self.binding.is_none()
                && item_id == &self.item_id
                && *navigation_epoch == 1
                && commands.is_empty()
                && ((self.editable
                    && methods
                        .iter()
                        .map(String::as_str)
                        .eq(crate::editor_runtime::ORDINARY_EDIT_METHODS.iter().copied()))
                    || (!self.editable
                        && methods.len() == 2
                        && methods.iter().any(|m| m == "work.document.read")
                        && methods.iter().any(|m| m == "work.document.readChunk"))) =>
            {
                (
                    "open",
                    if self.editable {
                        json!({"itemId":item_id,"libraryRevision":self.library_revision,"documentRevision":self.document_revision,"viewId":view_id,"navigationEpoch":navigation_epoch,"presentation":"editable"})
                    } else {
                        json!({"itemId":item_id,"libraryRevision":self.library_revision,"documentRevision":self.document_revision,"viewId":view_id,"navigationEpoch":navigation_epoch})
                    },
                )
            }
            EditorOperation::Dispatch { source, request }
                if !self.closed
                    && self.binding.as_ref().is_some_and(|binding| {
                        let source = serde_json::to_value(source).ok();
                        let source = source.as_ref();
                        source.is_some_and(|s| {
                            s["generation"] == binding.generation
                                && s["viewId"] == binding.view_id
                                && s["navigationEpoch"] == binding.navigation_epoch
                                && s["url"] == musebench_core::editor::EDITOR_DOCUMENT_URL
                                && s["topFrame"] == true
                        }) && request.generation == binding.generation
                            && request.view_id == binding.view_id
                            && request.navigation_epoch == binding.navigation_epoch
                            && request.item_id == binding.item_id
                            && request.token == binding.token
                            && match request.method.as_str() {
                                "work.document.read" => {
                                    request.params.as_object().is_some_and(|p| {
                                        p.len() == 1
                                            && p.get("itemId") == Some(&json!(binding.item_id))
                                    })
                                }
                                "work.document.readChunk" => {
                                    request.params.as_object().is_some_and(|p| {
                                        p.len() == 2
                                            && p.contains_key("handle")
                                            && p.contains_key("cursor")
                                    })
                                }
                                method if self.editable => {
                                    binding.methods.iter().any(|allowed| allowed == method)
                                }
                                _ => false,
                            }
                    }) =>
            {
                let binding = self.binding.as_ref().unwrap();
                (
                    "request",
                    json!({"viewId":binding.view_id,"navigationEpoch":binding.navigation_epoch,"request":request}),
                )
            }
            EditorOperation::FlushBegin { source, timeout_ms }
                if self.editable && self.source_matches(source) && self.flush_id.is_none() =>
            {
                let binding = self.binding.as_ref().unwrap();
                (
                    "flushBegin",
                    json!({"viewId":binding.view_id,"navigationEpoch":binding.navigation_epoch,"timeoutMs":timeout_ms}),
                )
            }
            EditorOperation::FlushAwait { source, flush_id }
                if self.editable
                    && self.source_matches(source)
                    && self.flush_completed
                    && self.flush_id.as_deref() == Some(flush_id.as_str()) =>
            {
                let binding = self.binding.as_ref().unwrap();
                (
                    "flushAwait",
                    json!({"viewId":binding.view_id,"navigationEpoch":binding.navigation_epoch,"flushId":flush_id}),
                )
            }
            EditorOperation::Lifecycle { source }
                if self.editable && self.source_matches(source) =>
            {
                let binding = self.binding.as_ref().unwrap();
                (
                    "lifecycle",
                    json!({"viewId":binding.view_id,"navigationEpoch":binding.navigation_epoch}),
                )
            }
            EditorOperation::Assets {
                source,
                document_revision,
            } if !self.closed
                && *document_revision == self.document_revision
                && self.binding.as_ref().is_some_and(|binding| {
                    serde_json::to_value(source).ok().is_some_and(|value| {
                        value["generation"] == binding.generation
                            && value["viewId"] == binding.view_id
                            && value["navigationEpoch"] == binding.navigation_epoch
                            && value["url"] == musebench_core::editor::EDITOR_DOCUMENT_URL
                            && value["topFrame"] == true
                    })
                }) =>
            {
                let binding = self.binding.as_ref().unwrap();
                (
                    "assets",
                    json!({"viewId":binding.view_id,"navigationEpoch":binding.navigation_epoch,"documentRevision":document_revision}),
                )
            }
            EditorOperation::Revoke { view_id }
                if !self.closed && self.binding.as_ref().is_some_and(|b| &b.view_id == view_id) =>
            {
                let binding = self.binding.as_ref().unwrap();
                (
                    "close",
                    json!({"viewId":binding.view_id,"navigationEpoch":binding.navigation_epoch}),
                )
            }
            _ => return Ok(Err(EditorServiceError::Denied)),
        };
        lane.sequence = lane
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let request_id = format!("ordinary-editor-{}", lane.sequence);
        let kind = format!("ordinary-work-editor-{operation}");
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":kind,"generation":lane.generation,"requestId":request_id,"params":params}),
        )?);
        let mutation = self.editable
            && matches!(&command.operation,
            EditorOperation::Dispatch { request, .. }
                if matches!(request.method.as_str(), "work.document.commit" | "work.document.transfer.commit"));
        let mut lease = if mutation {
            Some(
                lane.worker
                    .acquire_work_write(&self.item_id)
                    .map_err(|_| HostError::Rejected)?,
            )
        } else {
            None
        };
        let deadline = Instant::now() + TIMEOUT;
        let mut count = 0usize;
        let mut revision = None;
        let received = (|| -> Result<Value, HostError> {
            lane.worker
                .write_frame(&frame, deadline)
                .map_err(|_| HostError::UnknownOutcome)?;
            loop {
                let raw = lane.receive(deadline)?;
                if raw["kind"] != "ordinary-work-publication" {
                    return Ok(raw);
                }
                let lease = lease.as_mut().ok_or(HostError::UnknownOutcome)?;
                if Instant::now() >= deadline
                    || raw["protocol"] != 1
                    || raw["generation"] != lane.generation
                    || raw["requestId"] != request_id
                    || raw.as_object().is_none_or(|o| o.len() != 6)
                    || raw["sequence"].as_u64() != Some((count + 1) as u64)
                    || count >= 5
                {
                    return Err(HostError::UnknownOutcome);
                }
                lane.worker
                    .verify_work_source(lease, &self.item_id)
                    .map_err(|_| HostError::UnknownOutcome)?;
                let staged: super::work_rename::StagedFile =
                    serde_json::from_value(raw["params"].clone())
                        .map_err(|_| HostError::UnknownOutcome)?;
                let outcome = staged.publish(
                    count,
                    &self.item_id,
                    self.document_revision,
                    revision,
                    lease,
                );
                let reply = Zeroizing::new(encode_frame(
                    &json!({"protocol":1,"kind":"ordinary-work-publication-result",
                    "generation":lane.generation,"requestId":request_id,"sequence":count+1,"applied":outcome.is_ok()}),
                )?);
                lane.worker
                    .write_frame(&reply, deadline)
                    .map_err(|_| HostError::UnknownOutcome)?;
                revision = Some(outcome?);
                count += 1;
            }
        })();
        let raw = match received {
            Ok(raw) => raw,
            Err(error) => {
                if let Some(lease) = lease.as_mut() {
                    lease.fence_unknown();
                }
                return Err(error);
            }
        };
        if raw["protocol"] != 1
            || raw["kind"] != format!("{kind}-response")
            || raw["generation"] != lane.generation
            || raw["requestId"] != request_id
            || raw.as_object().is_none_or(|o| o.len() != 5)
        {
            if let Some(lease) = lease.as_mut() {
                lease.fence_unknown();
            }
            return Err(HostError::UnknownOutcome);
        }
        if let Some(error) = raw.get("error") {
            if error.as_object().is_none_or(|o| o.len() != 1) {
                if let Some(lease) = lease.as_mut() {
                    lease.fence_unknown();
                }
                return Err(HostError::UnknownOutcome);
            }
            if mutation {
                if count == 0 && error["code"] == "rejected" {
                    return Ok(Err(EditorServiceError::Rejected));
                }
                if let Some(lease) = lease.as_mut() {
                    lease.fence_unknown();
                }
                return Err(HostError::UnknownOutcome);
            }
            if error["code"] != "unavailable" {
                return Err(HostError::UnknownOutcome);
            }
            if operation == "open" {
                self.closed = true;
            }
            return Ok(Err(EditorServiceError::Unavailable));
        }
        let mut result = match raw.get("result") {
            Some(value) => value.clone(),
            None => {
                if let Some(lease) = lease.as_mut() {
                    lease.fence_unknown();
                }
                return Err(HostError::UnknownOutcome);
            }
        };
        if mutation {
            let checked = (|| -> Result<(musebench_core::protocol::Revision, u64), HostError> {
                let publication = result
                    .get("publication")
                    .and_then(Value::as_object)
                    .filter(|o| o.len() == 5)
                    .ok_or(HostError::UnknownOutcome)?;
                if result.as_object().is_none_or(|o| o.len() != 2)
                    || count != 5
                    || publication.get("itemId") != Some(&json!(self.item_id))
                    || publication.get("previousLibraryRevision")
                        != Some(&json!(self.library_revision))
                    || publication.get("previousRevision") != Some(&json!(self.document_revision))
                    || publication.get("documentRevision").and_then(Value::as_u64) != revision
                {
                    return Err(HostError::UnknownOutcome);
                }
                let next: musebench_core::protocol::Revision = serde_json::from_value(
                    publication
                        .get("libraryRevision")
                        .cloned()
                        .ok_or(HostError::UnknownOutcome)?,
                )
                .map_err(|_| HostError::UnknownOutcome)?;
                let doc = revision.ok_or(HostError::UnknownOutcome)?;
                let reply_revision = result["reply"]["document"]["revision"]
                    .as_u64()
                    .or_else(|| result["reply"]["revision"].as_u64());
                if next.0 <= self.library_revision.0
                    || doc <= self.document_revision
                    || reply_revision != Some(doc)
                {
                    return Err(HostError::UnknownOutcome);
                }
                Ok((next, doc))
            })();
            let (next, doc) = match checked {
                Ok(value) => value,
                Err(error) => {
                    lease.as_mut().unwrap().fence_unknown();
                    return Err(error);
                }
            };
            lease
                .take()
                .unwrap()
                .finish_after_source_ack()
                .map_err(|_| HostError::UnknownOutcome)?;
            self.library_revision = next;
            self.document_revision = doc;
        }
        match operation {
            "open" => {
                if result.as_object().is_none_or(|o| o.len() != 1) {
                    return Err(HostError::UnknownOutcome);
                }
                let mut binding = result
                    .get("binding")
                    .and_then(Value::as_object)
                    .cloned()
                    .ok_or(HostError::UnknownOutcome)?;
                if binding.remove("kind") != Some(json!(self.kind))
                    || if self.editable {
                        binding.contains_key("presentation")
                    } else {
                        binding.remove("presentation") != Some(json!("read-only"))
                    }
                {
                    return Err(HostError::UnknownOutcome);
                }
                let binding: EditorCapability = serde_json::from_value(Value::Object(binding))
                    .map_err(|_| HostError::UnknownOutcome)?;
                if binding.validate().is_err()
                    || binding.generation != lane.generation
                    || binding.item_id != self.item_id
                    || binding.navigation_epoch != 1
                    || params["viewId"] != binding.view_id
                    || binding.commands.len() != 0
                    || if self.editable {
                        !binding
                            .methods
                            .iter()
                            .map(String::as_str)
                            .eq(crate::editor_runtime::ORDINARY_EDIT_METHODS.iter().copied())
                    } else {
                        binding.methods.len() != 2
                            || !binding.methods.iter().any(|m| m == "work.document.read")
                            || !binding
                                .methods
                                .iter()
                                .any(|m| m == "work.document.readChunk")
                    }
                {
                    return Err(HostError::UnknownOutcome);
                }
                self.binding = Some(binding);
            }
            "request" => {
                if result.as_object().is_none_or(|o| {
                    o.len() != if mutation { 2 } else { 1 } || !o.contains_key("reply")
                }) {
                    return Err(HostError::UnknownOutcome);
                }
            }
            "flushBegin" => {
                let id = result["flushId"]
                    .as_str()
                    .filter(|id| musebench_core::protocol::valid_identifier(id))
                    .ok_or(HostError::UnknownOutcome)?;
                if result.as_object().is_none_or(|o| o.len() != 1) {
                    return Err(HostError::UnknownOutcome);
                }
                self.flush_id = Some(id.to_owned());
                let timeout = match &command.operation {
                    EditorOperation::FlushBegin { timeout_ms, .. } => *timeout_ms,
                    _ => return Err(HostError::UnknownOutcome),
                };
                self.flush_deadline =
                    Some(Instant::now() + std::time::Duration::from_millis(timeout));
            }
            "flushAwait" | "lifecycle" => {}
            "assets" => {
                if self.kind == "video" {
                    let large = result
                        .as_object_mut()
                        .and_then(|object| object.remove("largeMedia"))
                        .ok_or(HostError::UnknownOutcome)?;
                    let candidates = large
                        .as_array()
                        .filter(|items| items.len() <= 1)
                        .ok_or(HostError::UnknownOutcome)?;
                    self.endpoint.reset_media();
                    if let Some(candidate) = candidates.first() {
                        self.load_media(lane, candidate)?;
                    }
                }
                let binding = self.binding.as_ref().ok_or(HostError::UnknownOutcome)?;
                if result.as_object().is_none_or(|o| o.len() != 6)
                    || result["generation"] != binding.generation
                    || result["viewId"] != binding.view_id
                    || result["navigationEpoch"] != binding.navigation_epoch
                    || result["itemId"] != binding.item_id
                    || result["documentRevision"] != self.document_revision
                    || result["images"]
                        .as_array()
                        .is_none_or(|images| images.len() > 16)
                {
                    return Err(HostError::UnknownOutcome);
                }
            }
            "close" => {
                if result != json!({"revoked":true}) {
                    return Err(HostError::UnknownOutcome);
                }
                self.binding = None;
                self.closed = true;
            }
            _ => unreachable!(),
        }
        Ok(Ok(result))
    }
}
impl Drop for EditorLane {
    fn drop(&mut self) {
        self.endpoint.close();
        self.busy.store(false, Ordering::Release);
    }
}
