use super::*;
use musebench_core::protocol::Revision;
use serde::Deserialize;

pub(crate) const PAGE_SIZE: usize = 16;

#[derive(Clone)]
pub(crate) struct DraftFileBinding {
    pub owner: Target,
    pub selection: String,
    pub revision: Revision,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DraftFileRow {
    pub path: String,
    pub hash: String,
    pub bytes: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DraftFilePage {
    pub rows: Vec<DraftFileRow>,
    pub has_more: bool,
    pub review_id: String,
}

#[derive(Clone)]
pub(crate) enum DraftFileAction {
    List {
        offset: usize,
        query: String,
    },
    Attach {
        row: DraftFileRow,
        review_id: String,
    },
}

impl DraftFileAction {
    pub(crate) fn valid_query(query: &str) -> bool {
        query.encode_utf16().count() <= 200 && !query.chars().any(unsafe_text)
    }
}

pub(crate) enum DraftFileOutcome {
    Listed(DraftFilePage),
    Attached,
    Rejected(&'static str),
}

pub(crate) struct DraftFileTicket(Receiver<Result<DraftFileOutcome, HostError>>);

impl DraftFileTicket {
    pub(crate) fn poll(&self) -> Option<Result<DraftFileOutcome, HostError>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}

impl OrdinaryCodeActor {
    pub(crate) fn draft_files(
        &self,
        binding: DraftFileBinding,
        action: DraftFileAction,
    ) -> Result<DraftFileTicket, HostError> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::DraftFiles(binding, action, reply))
            .map_err(|_| HostError::Rejected)?;
        Ok(DraftFileTicket(rx))
    }
}

fn unsafe_text(character: char) -> bool {
    character.is_control()
        || matches!(character, '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

fn valid_review_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                lower_hex(byte)
            }
        })
}

fn valid_row(row: &DraftFileRow) -> bool {
    let path = &row.path;
    !path.is_empty()
        && path.encode_utf16().count() <= 1024
        && !path
            .chars()
            .any(|character| unsafe_text(character) || matches!(character, ':' | '\\'))
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && row.hash.len() == 64
        && row.hash.bytes().all(lower_hex)
        && row.bytes <= 96000
}

impl Lane {
    pub(super) fn draft_files(
        &mut self,
        binding: DraftFileBinding,
        action: DraftFileAction,
        deadline: Instant,
    ) -> Result<DraftFileOutcome, HostError> {
        let mut params = json!({
            "owner": binding.owner,
            "selection": binding.selection,
            "draftRevision": binding.revision.0.to_string(),
        });
        let (kind, method) = match action {
            DraftFileAction::List { offset, query }
                if offset < 4096
                    && offset % PAGE_SIZE == 0
                    && DraftFileAction::valid_query(&query) =>
            {
                params["offset"] = json!(offset);
                params["query"] = json!(query);
                ("ordinary-draft-files-list", "code.draft.files.list")
            }
            DraftFileAction::Attach { row, review_id }
                if valid_row(&row) && valid_review_id(&review_id) =>
            {
                params["file"] = json!({"path":row.path,"hash":row.hash});
                params["reviewId"] = json!(review_id);
                ("ordinary-draft-file-attach", "code.draft.files.attach")
            }
            _ => return Err(HostError::Rejected),
        };
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let request_id = format!("draft-files-{}", self.sequence);
        let frame = Zeroizing::new(encode_frame(&json!({
            "protocol":1,"kind":kind,"generation":self.generation,"requestId":request_id,"params":params
        }))?);
        self.diagnostic.stage = "draft-files.write";
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = self.receive(deadline)?;
        if raw["protocol"] != 1
            || raw["kind"] != "ordinary-draft-files-response"
            || raw["method"] != method
            || raw["generation"] != self.generation
            || raw["requestId"] != request_id
            || raw.as_object().is_none_or(|object| object.len() != 6)
        {
            return Err(HostError::UnknownOutcome);
        }
        let mut result = raw["result"]
            .as_object()
            .cloned()
            .ok_or(HostError::UnknownOutcome)?;
        let outcome = result.remove("outcome").ok_or(HostError::UnknownOutcome)?;
        match outcome.as_str() {
            Some("applied") if method == "code.draft.files.attach" && result.is_empty() => {
                Ok(DraftFileOutcome::Attached)
            }
            Some("rejected") if result.len() == 1 => {
                let message = match result.get("code").and_then(Value::as_str) {
                    Some("capacity") => "The project or draft exceeds the context file limit.",
                    Some("changed") => "A context file changed or is missing. Browse again.",
                    Some("duplicate") => "That file is already attached.",
                    Some("stale") => "The draft or the reviewed choices changed. Browse again.",
                    Some("unavailable") => "Project files are unavailable in this workspace.",
                    _ => return Err(HostError::UnknownOutcome),
                };
                Ok(DraftFileOutcome::Rejected(message))
            }
            Some("listed") if method == "code.draft.files.list" => {
                let page: DraftFilePage = serde_json::from_value(Value::Object(result))
                    .map_err(|_| HostError::UnknownOutcome)?;
                let mut paths = std::collections::HashSet::new();
                if !valid_review_id(&page.review_id)
                    || page.rows.len() > PAGE_SIZE
                    || page.has_more && page.rows.len() != PAGE_SIZE
                    || page
                        .rows
                        .iter()
                        .any(|row| !valid_row(row) || !paths.insert(row.path.as_str()))
                {
                    return Err(HostError::UnknownOutcome);
                }
                Ok(DraftFileOutcome::Listed(page))
            }
            _ => Err(HostError::UnknownOutcome),
        }
    }
}
