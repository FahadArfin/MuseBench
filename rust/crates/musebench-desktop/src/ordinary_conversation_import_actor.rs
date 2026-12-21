use super::*;
use crate::{
    code_platform::{inspect_file, CodeAssetKind},
    native_file_io::CHUNK_BYTES,
    platform_runtime::FileGrantCapability,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use musebench_platform::services::FilePurpose;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

pub(crate) enum ImportAction {
    Prepare {
        selection: String,
        target: Option<Target>,
        file: File,
        grant: FileGrantCapability,
    },
    Search {
        id: String,
        query: String,
        cursor: Option<String>,
    },
    Message {
        id: String,
        item: String,
        index: u64,
        offset: u64,
    },
    Confirm {
        id: String,
        items: Vec<String>,
    },
    Discard {
        id: String,
    },
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportMessage {
    pub phase: String,
    pub id: String,
    pub item: String,
    pub index: u64,
    pub offset: u64,
    pub total: u64,
    pub length: u64,
    pub text: String,
    pub role: String,
}
pub(crate) struct ImportTicket(Receiver<Result<Value, HostError>>);
impl ImportTicket {
    pub(crate) fn poll(&self) -> Option<Result<Value, HostError>> {
        match self.0.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}
impl OrdinaryCodeActor {
    pub(crate) fn import_conversation(
        &self,
        action: ImportAction,
    ) -> Result<ImportTicket, HostError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::ConversationImport(action, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(ImportTicket(rx))
    }
}
pub(super) struct ImportOwner {
    file: File,
    grant: FileGrantCapability,
    id: String,
    hash: String,
    length: u64,
    total: u64,
    selection: String,
    target: Option<Target>,
    seen: std::collections::BTreeMap<String, u64>,
}
fn conversation_count(preview: &OrdinaryCodeImportPreview) -> Option<u64> {
    let count = match &preview.conversations {
        OrdinaryCodeData::Inline(rows) => rows.len() as u64,
        OrdinaryCodeData::Reference(reference) if matches!(reference.encoding, ContentEncoding::Json) =>
            reference.records?,
        _ => return None,
    };
    (count <= 2000).then_some(count)
}

pub(super) fn mutation_result_bound(request: &OrdinaryCodeRequest, response: &OrdinaryCodeResponse) -> bool {
    use OrdinaryCodeData::Inline;
    match (&request.operation, &response.result) {
        (OrdinaryCodeOperation::CodeImportPrepare(_), Some(OrdinaryCodeResult::CodeImportPrepare(receipt))) =>
            matches!(&receipt.value, Some(Inline(preview)) if
                musebench_core::protocol::valid_identifier(&preview.token)
                && preview.simulation != Some(true) && conversation_count(preview).is_some()),
        (OrdinaryCodeOperation::CodeImportConfirm(params), Some(OrdinaryCodeResult::CodeImportConfirm(receipt))) => {
            let Some(Inline(saved)) = &receipt.value else { return false };
            let Inline(ids) = &saved.ids else { return false };
            let mut distinct = std::collections::BTreeSet::new();
            saved.imported.checked_add(saved.skipped) == Some(params.ids.len() as u64)
                && ids.len() as u64 == saved.imported
                && ids.iter().all(|id| id.starts_with("import:") && musebench_core::protocol::valid_identifier(id) && distinct.insert(id))
                && saved.preview.token == params.token && saved.preview.simulation != Some(true)
                && conversation_count(&saved.preview).is_some()
        }
        (OrdinaryCodeOperation::CodeImportDiscard(params), Some(OrdinaryCodeResult::CodeImportDiscard(receipt))) =>
            matches!(&receipt.value, Some(Inline(value)) if value.discarded && value.token == params.token),
        _ => false,
    }
}
pub(super) fn preview_result_bound(request: &OrdinaryCodeRequest, response: &OrdinaryCodeResponse) -> bool {
    use OrdinaryCodeData::Inline;
    match (&request.operation, &response.result) {
        (OrdinaryCodeOperation::CodeImportSearch(params), Some(OrdinaryCodeResult::CodeImportSearch(Inline(page)))) => {
            let mut ids = std::collections::BTreeSet::new();
            page.items.len() <= params.page_size.unwrap_or(20) as usize
                && page.next_cursor.as_ref().is_none_or(|cursor| !page.items.is_empty()
                    && !cursor.is_empty() && cursor.len() <= 4096 && Some(cursor) != params.cursor.as_ref())
                && page.items.iter().all(|item| {
                    let Inline(row) = item else { return false };
                    ids.insert(&row.id) && (1..=50_000).contains(&row.message_count)
                        && row.text_bytes <= 16 * 1024 * 1024
                        && row.title.encode_utf16().count() <= 200
                        && row.snippet.as_ref().is_none_or(|v| matches!(v, Inline(s) if s.encode_utf16().count() <= 180))
                })
        }
        (OrdinaryCodeOperation::CodeImportRead(params), Some(OrdinaryCodeResult::CodeImportRead(Inline(page)))) => {
            let Inline(messages) = &page.messages else { return false };
            let [message] = messages.as_slice() else { return false };
            let Inline(text) = &message.text else { return false };
            let count = text.encode_utf16().count() as u64;
            page.coverage == "import-preview" && page.before.is_none() && (1..=50_000).contains(&page.total)
                && params.message_id.as_ref() == Some(&message.id) && params.offset == Some(message.offset)
                && message.text_length <= 1_048_576 && (1..=3072).contains(&count)
                && message.offset.checked_add(count).is_some_and(|end| end <= message.text_length)
                && matches!(message.role.as_str(), "user" | "assistant")
                && matches!(&message.files, Inline(files) if files.is_empty())
                && matches!(&message.images, Inline(images) if images.is_empty())
        }
        _ => false,
    }
}

fn checked_hash(file: &mut File, length: u64) -> Result<String, HostError> {
    if file.metadata().map_err(|_| HostError::Rejected)?.len() != length {
        return Err(HostError::Rejected);
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| HostError::Rejected)?;
    let mut hash = Sha256::new();
    let mut buf = Zeroizing::new([0u8; CHUNK_BYTES]);
    let mut count = 0u64;
    loop {
        let n = file.read(&mut *buf).map_err(|_| HostError::Rejected)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > length {
            return Err(HostError::Rejected);
        }
        hash.update(&buf[..n]);
    }
    if count != length || file.metadata().map_err(|_| HostError::Rejected)?.len() != length {
        return Err(HostError::Rejected);
    }
    Ok(format!("{:x}", hash.finalize()))
}
impl Lane {
    fn discard_public_preview(&mut self, target: &Target, selection: &str, token: &str, deadline: Instant) -> Result<(), HostError> {
        let response = self.call(OrdinaryCodeOperation::CodeImportDiscard(OrdinaryCodeImportDiscardParams {
            target: OrdinaryCodeImportDiscardParamsTarget {project_id: target.project_id.clone(), task_id: target.task_id.clone()},
            expected: OrdinaryCodeImportDiscardParamsExpected {selection: selection.to_owned()},
            token: token.to_owned(),
        }), deadline, None)?;
        match response.result {
            Some(OrdinaryCodeResult::CodeImportDiscard(receipt)) if matches!(receipt.outcome, OrdinaryCodeOutcome::Applied) => Ok(()),
            _ => Err(HostError::Rejected),
        }
    }
    fn conversation_wire(&mut self, params: Value, deadline: Instant) -> Result<Value, HostError> {
        self.file_channel("ordinary-conversation-import", params, deadline)
    }
    pub(super) fn file_channel(&mut self, kind: &'static str, params: Value, deadline: Instant) -> Result<Value, HostError> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let request_id = format!("{kind}-{}", self.sequence);
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":kind,"generation":self.generation,"requestId":request_id,"params":params}),
        )?);
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = self.receive(deadline)?;
        if raw["protocol"] != 1
            || raw["kind"] != format!("{kind}-response")
            || raw["generation"] != self.generation
            || raw["requestId"] != request_id
            || raw.as_object().is_none_or(|o| o.len() != 5)
        {
            return Err(HostError::UnknownOutcome);
        }
        if let Some(error) = raw.get("error") {
            let review_refused = kind == "ordinary-work-office-import"
                && error == &json!({"code":"rejected"});
            return Err(if error == &json!({"code":"unavailable"}) || review_refused {
                HostError::Rejected
            } else {
                HostError::UnknownOutcome
            });
        }
        raw.get("result").cloned().ok_or(HostError::UnknownOutcome)
    }
    pub(super) fn conversation_import(
        &mut self,
        action: ImportAction,
        owner: &mut Option<ImportOwner>,
        deadline: Instant,
    ) -> Result<Value, HostError> {
        match action {
            ImportAction::Prepare {
                selection,
                target,
                mut file,
                grant,
            } => {
                if owner.is_some()
                    || grant.purpose() != FilePurpose::CodeConversation
                    || !grant.is_current()
                {
                    return Err(HostError::Rejected);
                }
                let name = inspect_file(&mut file, CodeAssetKind::Conversation)
                    .map_err(|_| HostError::Rejected)?;
                let length = file.metadata().map_err(|_| HostError::Rejected)?.len();
                if length == 0 || length > CodeAssetKind::Conversation.max_bytes() {
                    return Err(HostError::Rejected);
                }
                let hash = checked_hash(&mut file, length)?;
                if !grant.is_current() {
                    return Err(HostError::Rejected);
                }
                let begin=self.conversation_wire(json!({"phase":"begin","selection":selection,"name":name,"bytes":length,"sha256":hash}),Instant::now()+Duration::from_secs(60))?;
                let transfer = begin["transferId"]
                    .as_str()
                    .filter(|_| begin["phase"] == "begun")
                    .ok_or(HostError::UnknownOutcome)?
                    .to_owned();
                file.seek(SeekFrom::Start(0))
                    .map_err(|_| HostError::Rejected)?;
                let mut offset = 0u64;
                let mut buffer = Zeroizing::new([0u8; CHUNK_BYTES]);
                let mut digest = Sha256::new();
                while offset < length {
                    if !grant.is_current() {
                        return Err(HostError::Rejected);
                    }
                    let n = file.read(&mut *buffer).map_err(|_| HostError::Rejected)?;
                    if n == 0 || offset + n as u64 > length {
                        return Err(HostError::Rejected);
                    }
                    digest.update(&buffer[..n]);
                    let response=self.conversation_wire(json!({"phase":"chunk","transferId":transfer,"offset":offset,"data":STANDARD.encode(&buffer[..n])}),Instant::now()+Duration::from_secs(60))?;
                    offset += n as u64;
                    if response["phase"] != "chunk" || response["offset"].as_u64() != Some(offset) {
                        return Err(HostError::UnknownOutcome);
                    }
                }
                if format!("{:x}", digest.finalize()) != hash || !grant.is_current() {
                    return Err(HostError::Rejected);
                }
                let deadline = Instant::now() + Duration::from_secs(60);
                let preview = if let Some(target) = &target {
                    let response = self.call(OrdinaryCodeOperation::CodeImportPrepare(OrdinaryCodeImportPrepareParams {
                        target: OrdinaryCodeImportPrepareParamsTarget {project_id: target.project_id.clone(), task_id: target.task_id.clone()},
                        expected: OrdinaryCodeImportPrepareParamsExpected {selection: selection.clone()},
                        source_capability: transfer,
                    }), deadline, None)?;
                    let Some(OrdinaryCodeResult::CodeImportPrepare(receipt)) = response.result else {return Err(HostError::Rejected)};
                    let Some(OrdinaryCodeData::Inline(value)) = receipt.value else {return Err(HostError::Rejected)};
                    if value.source_digest != hash {return Err(HostError::UnknownOutcome)}
                    let total = conversation_count(&value).ok_or(HostError::UnknownOutcome)?;
                    json!({"phase":"preview","id":value.token,"total":total,"skipped":value.skipped_conversations,"textBytes":value.text_bytes})
                } else {
                    self.conversation_wire(json!({"phase":"prepare","transferId":transfer}), deadline)?
                };
                if !grant.is_current() { return Err(HostError::Rejected); }
                let id = preview["id"]
                    .as_str()
                    .filter(|_| preview["phase"] == "preview")
                    .ok_or(HostError::UnknownOutcome)?
                    .to_owned();
                let total = preview["total"].as_u64().filter(|n| *n <= 2000)
                    .ok_or(HostError::UnknownOutcome)?;
                *owner = Some(ImportOwner {
                    file,
                    grant,
                    id,
                    hash,
                    length,
                    total,
                    selection,
                    target,
                    seen: Default::default(),
                });
                Ok(preview)
            }
            ImportAction::Search { id, query, cursor } => {
                let stage = owner.as_mut().filter(|o| o.id == id && o.grant.is_current())
                    .ok_or(HostError::Rejected)?;
                let response = self.call(OrdinaryCodeOperation::CodeImportSearch(OrdinaryCodeImportSearchParams {
                    token: id, query, cursor, page_size: Some(20),
                }), deadline, None)?;
                let Some(OrdinaryCodeResult::CodeImportSearch(OrdinaryCodeData::Inline(page))) = response.result else {
                    return Err(HostError::Rejected);
                };
                if !stage.grant.is_current() {
                    return Err(HostError::Rejected);
                }
                for entry in &page.items {
                    let OrdinaryCodeData::Inline(row) = entry else { return Err(HostError::UnknownOutcome); };
                    if row.id.parse::<u64>().ok().filter(|i| *i < stage.total && i.to_string() == row.id).is_none()
                        || stage.seen.insert(row.id.clone(), row.message_count).is_some_and(|old| old != row.message_count) {
                        return Err(HostError::UnknownOutcome);
                    }
                }
                Ok(json!({"phase":"search","rows":page.items,"nextCursor":page.next_cursor}))
            }
            ImportAction::Message { id, item, index, offset } => {
                let stage = owner.as_ref().filter(|o| o.id == id && o.grant.is_current())
                    .ok_or(HostError::Rejected)?;
                let total = *stage.seen.get(&item).filter(|count| index < **count).ok_or(HostError::Rejected)?;
                if offset >= 1_048_576 { return Err(HostError::Rejected); }
                let response = self.call(OrdinaryCodeOperation::CodeImportRead(OrdinaryCodeImportReadParams {
                    token: id.clone(), id: item.clone(), message_id: Some(format!("m{index}")),
                    offset: Some(offset), limit: Some(1), before: None,
                }), deadline, None)?;
                let Some(OrdinaryCodeResult::CodeImportRead(OrdinaryCodeData::Inline(page))) = response.result else {
                    return Err(HostError::Rejected);
                };
                let OrdinaryCodeData::Inline(messages) = page.messages else { return Err(HostError::UnknownOutcome); };
                let [message] = messages.as_slice() else { return Err(HostError::UnknownOutcome); };
                if page.total != total || !stage.grant.is_current() { return Err(HostError::UnknownOutcome); }
                Ok(json!({"phase":"message","id":id,"item":item,"index":index,"total":total,"offset":offset,
                    "length":message.text_length,"text":message.text,"role":message.role}))
            }
            ImportAction::Confirm { id, items } => {
                let Some(mut saved) = owner.take() else {
                    return Err(HostError::Rejected);
                };
                if saved.id != id
                    || !saved.grant.is_current()
                    || checked_hash(&mut saved.file, saved.length)? != saved.hash
                    || !saved.grant.is_current()
                    || items.is_empty() || items.len() > 100
                    || items.iter().collect::<std::collections::BTreeSet<_>>().len() != items.len()
                    || items.iter().any(|item| !saved.seen.contains_key(item))
                {
                    return Err(HostError::Rejected);
                }
                if let Some(target) = &saved.target {
                    let response = self.call(OrdinaryCodeOperation::CodeImportConfirm(OrdinaryCodeImportConfirmParams {
                        target: OrdinaryCodeImportConfirmParamsTarget {project_id: target.project_id.clone(), task_id: target.task_id.clone()},
                        expected: OrdinaryCodeImportConfirmParamsExpected {selection: saved.selection.clone()},
                        token: id.clone(), ids: items,
                    }), deadline, None)?;
                    let Some(OrdinaryCodeResult::CodeImportConfirm(receipt)) = response.result else {return Err(HostError::Rejected)};
                    let Some(OrdinaryCodeData::Inline(value)) = receipt.value else {return Err(HostError::Rejected)};
                    if value.preview.source_digest != saved.hash || conversation_count(&value.preview) != Some(saved.total) {
                        return Err(HostError::UnknownOutcome);
                    }
                    let cleanup = self.discard_public_preview(target, &saved.selection, &id, deadline).is_ok();
                    return Ok(json!({"phase":"confirmed","imported":value.imported,"skipped":value.skipped,"cleanupConfirmed":cleanup}));
                }
                self.conversation_wire(json!({"phase":"confirm","id":id,"ids":items}), deadline)
            }
            ImportAction::Discard { id } => {
                let saved = owner.take().filter(|o| o.id == id).ok_or(HostError::Rejected)?;
                if let Some(target) = &saved.target {
                    self.discard_public_preview(target, &saved.selection, &id, deadline)?;
                    return Ok(json!({"phase":"discarded"}));
                }
                self.conversation_wire(json!({"phase":"discard","id":id}), deadline)
            }
        }
    }
}
