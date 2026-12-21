//! Trusted editor admission policy. Callback provenance is deliberately not deserializable.
//! The native view constructs EditorSource from WebView2 events; page JSON never supplies it.
use crate::work_protocol::WorkRequest;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const EDITOR_DOCUMENT_URL: &str = "https://musebench-editor.localhost/index.html";
pub const EDITOR_FRAME_BYTES: usize = 1024 * 1024;
pub const EDITOR_METHODS: &[&str] = &[
    "editor.context.brands",
    "editor.context.prepareBrand",
    "editor.context.presenterDisplays",
    "editor.context.presenterOpen",
    "editor.context.presenterSlide",
    "editor.context.presenterClose",
    "editor.context.presenterRevoke",
    "work.document.read",
    "work.document.readChunk",
    "work.document.commit",
    "work.document.transfer.begin",
    "work.document.transfer.chunk",
    "work.document.transfer.commit",
    "work.document.transfer.cancel",
    "work.item.command",
    "work.assets.command",
    "work.jobs.command",
    "editor.dirty.changed",
    "editor.selection.changed",
    "editor.flush.completed",
    "editor.draft.begin",
    "editor.draft.chunk",
    "editor.draft.finish",
    "editor.draft.cancel",
    "editor.draft.list",
    "editor.draft.readChunk",
];
pub const EDITOR_CONTEXT_METHODS: &[&str] = &[
    "editor.context.brands",
    "editor.context.prepareBrand",
    "editor.context.presenterDisplays",
    "editor.context.presenterOpen",
    "editor.context.presenterSlide",
    "editor.context.presenterClose",
    "editor.context.presenterRevoke",
];
fn validate_context(method: &str, params: &Value) -> Result<(), &'static str> {
    let fields: &[&str] = match method {
        "editor.context.brands"
        | "editor.context.presenterDisplays"
        | "editor.context.presenterRevoke" => &[],
        "editor.context.prepareBrand" => &[
            "nonce",
            "brandId",
            "revision",
            "editSequence",
            "documentSha256",
        ],
        "editor.context.presenterOpen" => &[
            "revision",
            "editSequence",
            "documentSha256",
            "displayId",
            "index",
        ],
        "editor.context.presenterSlide" => &[
            "nonce",
            "revision",
            "editSequence",
            "documentSha256",
            "index",
        ],
        "editor.context.presenterClose" => &["nonce", "revision", "editSequence", "documentSha256"],
        _ => return Err("unknown editor context method"),
    };
    let object = params.as_object().ok_or("invalid editor context fields")?;
    if object.len() != fields.len() || fields.iter().any(|key| !object.contains_key(*key)) {
        return Err("invalid editor context fields");
    }
    for key in ["revision", "editSequence", "index"] {
        if object
            .get(key)
            .is_some_and(|v| v.as_u64().is_none_or(|n| n > 9_007_199_254_740_991))
        {
            return Err("invalid editor context sequence");
        }
    }
    if object
        .get("nonce")
        .is_some_and(|v| !v.as_str().is_some_and(identity))
        || object.get("brandId").is_some_and(|v| {
            !v.as_str()
                .is_some_and(|s| !s.is_empty() && s.chars().count() <= 100)
        })
        || object.get("displayId").is_some_and(|v| {
            v.as_i64()
                .is_none_or(|n| n.unsigned_abs() > 9_007_199_254_740_991)
        })
        || object.get("documentSha256").is_some_and(|v| {
            !v.as_str().is_some_and(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        })
    {
        return Err("invalid editor context identity");
    }
    Ok(())
}
pub const EDITOR_LIFECYCLE_METHODS: &[&str] = &[
    "editor.dirty.changed",
    "editor.selection.changed",
    "editor.flush.completed",
    "editor.draft.begin",
    "editor.draft.chunk",
    "editor.draft.finish",
    "editor.draft.cancel",
    "editor.draft.list",
    "editor.draft.readChunk",
];
pub const EDITOR_COMMANDS: &[&str] = &[
    "versions",
    "checkpoint",
    "restore",
    "sources",
    "mediaDerivative",
    "mediaDerivatives",
    "propose",
    "proposals",
    "applyProposal",
    "discardProposal",
    "stopProposal",
    "assets",
    "exportCapabilities",
    "export",
    "present",
    "presenterSlide",
    "closePresenter",
];

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EditorCapability {
    pub generation: String,
    pub view_id: String,
    pub navigation_epoch: u64,
    pub item_id: String,
    pub methods: Vec<String>,
    pub commands: Vec<String>,
    pub token: String,
}

/// Host-owned facts, constructed only in the native callback adapter. No Deserialize.
#[derive(Clone)]
pub struct EditorSource {
    pub generation: String,
    pub view_id: String,
    pub navigation_epoch: u64,
    pub url: String,
    pub top_frame: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EditorRequest {
    pub generation: String,
    pub view_id: String,
    pub navigation_epoch: u64,
    pub item_id: String,
    pub token: String,
    pub request_id: String,
    pub method: String,
    pub params: Value,
}
fn identity(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn valid_epoch(value: u64) -> bool {
    value > 0 && value <= 9_007_199_254_740_991
}
fn work_identity(value: &str) -> bool {
    crate::work::document::id(&Value::String(value.into()), "editor.id", None).is_ok()
}

#[derive(Deserialize)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
enum EditorLifecycle {
    #[serde(rename = "editor.dirty.changed")]
    Dirty(DirtyChanged),
    #[serde(rename = "editor.selection.changed")]
    Selection(SelectionChanged),
    #[serde(rename = "editor.flush.completed")]
    Flush(FlushCompleted),
    #[serde(rename = "editor.draft.begin")]
    DraftBegin(DraftBegin),
    #[serde(rename = "editor.draft.chunk")]
    DraftChunk(DraftChunk),
    #[serde(rename = "editor.draft.finish")]
    DraftFinish(DraftHandle),
    #[serde(rename = "editor.draft.cancel")]
    DraftCancel(DraftHandle),
    #[serde(rename = "editor.draft.list")]
    DraftList(DraftList),
    #[serde(rename = "editor.draft.readChunk")]
    DraftRead(DraftRead),
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DraftBegin {
    kind: String,
    base_revision: u64,
    edit_sequence: u64,
    total_bytes: u64,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DraftChunk {
    handle: String,
    cursor: u64,
    text: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftHandle {
    handle: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftList {
    kind: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DraftRead {
    draft_id: String,
    cursor: u64,
}
fn editor_kind(kind: &str) -> bool {
    ["design", "image", "slides", "document", "video", "motion"].contains(&kind)
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DirtyChanged {
    edit_sequence: u64,
    dirty: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SelectionChanged {
    edit_sequence: u64,
    surface_id: Value,
    node_ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FlushCompleted {
    flush_id: String,
    edit_sequence: u64,
    revision: u64,
}
impl EditorLifecycle {
    fn validate(&self) -> Result<(), &'static str> {
        let sequence = match self {
            Self::DraftBegin(p) => {
                if !editor_kind(&p.kind)
                    || p.base_revision > 9_007_199_254_740_991
                    || p.edit_sequence == 0
                    || p.total_bytes == 0
                    || p.total_bytes > 8 * 1024 * 1024
                    || p.sha256.len() != 64
                    || !p
                        .sha256
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                {
                    return Err("invalid editor draft reservation");
                }
                p.edit_sequence
            }
            Self::DraftChunk(p) => {
                if !identity(&p.handle)
                    || p.cursor > 9_007_199_254_740_991
                    || p.text.is_empty()
                    || p.text.len() > 64 * 1024
                {
                    return Err("invalid editor draft chunk");
                }
                0
            }
            Self::DraftFinish(p) | Self::DraftCancel(p) => {
                if !identity(&p.handle) {
                    return Err("invalid editor draft handle");
                }
                0
            }
            Self::DraftList(p) => {
                if !editor_kind(&p.kind) {
                    return Err("invalid editor draft kind");
                }
                0
            }
            Self::DraftRead(p) => {
                if !identity(&p.draft_id) || p.cursor > 9_007_199_254_740_991 {
                    return Err("invalid editor recovery cursor");
                }
                0
            }
            Self::Dirty(p) => {
                // Both boolean states are valid; the sole-writer adapter owns persistence proof.
                let _ = p.dirty;
                p.edit_sequence
            }
            Self::Selection(p) => {
                if p.node_ids.len() > 2000
                    || p.node_ids.iter().any(|id| !work_identity(id))
                    || p.node_ids.iter().collect::<HashSet<_>>().len() != p.node_ids.len()
                    || if p.surface_id.is_null() {
                        !p.node_ids.is_empty()
                    } else {
                        !p.surface_id.as_str().is_some_and(work_identity)
                    }
                {
                    return Err("invalid editor selection");
                }
                p.edit_sequence
            }
            Self::Flush(p) => {
                if !identity(&p.flush_id) || p.revision > 9_007_199_254_740_991 {
                    return Err("invalid editor flush receipt");
                }
                p.edit_sequence
            }
        };
        if sequence > 9_007_199_254_740_991 {
            return Err("invalid editor edit sequence");
        }
        Ok(())
    }
}
impl EditorCapability {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !identity(&self.generation)
            || !identity(&self.view_id)
            || !work_identity(&self.item_id)
            || !valid_epoch(self.navigation_epoch)
            || self.token.len() != 43
            || !identity(&self.token)
            || self
                .methods
                .iter()
                .any(|m| !EDITOR_METHODS.contains(&m.as_str()))
            || self
                .commands
                .iter()
                .any(|c| !EDITOR_COMMANDS.contains(&c.as_str()))
        {
            return Err("invalid editor capability");
        }
        Ok(())
    }
}

/// Bounded receipts remain until revoke; never evict a receipt and permit mutation replay.
pub struct EditorPolicy {
    capability: Option<EditorCapability>,
    seen: HashSet<String>,
    pending: HashMap<String, usize>,
    pending_bytes: usize,
}
impl EditorPolicy {
    pub fn new(capability: EditorCapability) -> Result<Self, &'static str> {
        capability.validate()?;
        Ok(Self {
            capability: Some(capability),
            seen: HashSet::new(),
            pending: HashMap::new(),
            pending_bytes: 0,
        })
    }
    pub fn revoke(&mut self) {
        self.capability = None;
        self.seen.clear();
        self.pending.clear();
        self.pending_bytes = 0;
    }
    pub fn authorize(
        &mut self,
        source: &EditorSource,
        raw: &str,
    ) -> Result<EditorRequest, &'static str> {
        if raw.len() > EDITOR_FRAME_BYTES {
            return Err("editor frame exceeds budget");
        }
        let request: EditorRequest =
            serde_json::from_str(raw).map_err(|_| "invalid editor envelope")?;
        let cap = self.capability.as_ref().ok_or("editor grant revoked")?;
        if !source.top_frame
            || source.url != EDITOR_DOCUMENT_URL
            || source.generation != cap.generation
            || source.view_id != cap.view_id
            || source.navigation_epoch != cap.navigation_epoch
            || request.generation != cap.generation
            || request.view_id != cap.view_id
            || request.navigation_epoch != cap.navigation_epoch
            || request.item_id != cap.item_id
            || request.token != cap.token
            || !identity(&request.request_id)
            || !cap.methods.contains(&request.method)
            || request
                .params
                .get("itemId")
                .is_some_and(|id| id.as_str() != Some(cap.item_id.as_str()))
        {
            return Err("editor source or scope denied");
        }
        if let Some(command) = request.params.get("type") {
            if !command
                .as_str()
                .is_some_and(|c| cap.commands.iter().any(|allowed| allowed == c))
            {
                return Err("editor command denied");
            }
        }
        let body = serde_json::json!({"method":request.method,"params":request.params});
        if EDITOR_CONTEXT_METHODS.contains(&request.method.as_str()) {
            validate_context(&request.method, &request.params)?;
        } else if EDITOR_LIFECYCLE_METHODS.contains(&request.method.as_str()) {
            let lifecycle: EditorLifecycle =
                serde_json::from_value(body).map_err(|_| "invalid editor lifecycle request")?;
            lifecycle.validate()?;
        } else {
            let work: WorkRequest =
                serde_json::from_value(body).map_err(|_| "invalid editor Work request")?;
            work.validate()?;
        }
        if self.seen.contains(&request.request_id)
            || self.seen.len() >= 4096
            || self.pending.len() >= 32
            || self.pending_bytes + raw.len() > 8 * 1024 * 1024
        {
            return Err("editor receipt budget exhausted or request replayed");
        }
        self.seen.insert(request.request_id.clone());
        self.pending.insert(request.request_id.clone(), raw.len());
        self.pending_bytes += raw.len();
        Ok(request)
    }
    /// Must be called only after the reply is delivered or definitively discarded.
    pub fn finish(&mut self, request_id: &str) -> bool {
        if let Some(bytes) = self.pending.remove(request_id) {
            self.pending_bytes -= bytes;
            true
        } else {
            false
        }
    }
    pub fn pending(&self, request_id: &str) -> bool {
        self.capability.is_some() && self.pending.contains_key(request_id)
    }
}

#[cfg(test)]
mod context_tests {
    use super::*;
    #[test]
    fn contextual_frames_are_finite_and_reject_forged_path_or_sequence() {
        let valid = serde_json::json!({"nonce":"preview-1","brandId":"brand","revision":0,"editSequence":1,"documentSha256":"a".repeat(64)});
        assert!(validate_context("editor.context.prepareBrand", &valid).is_ok());
        let mut forged = valid.clone();
        forged["path"] = serde_json::json!("C:/private");
        assert!(validate_context("editor.context.prepareBrand", &forged).is_err());
        let mut stale = valid;
        stale["editSequence"] = serde_json::json!(-1);
        assert!(validate_context("editor.context.prepareBrand", &stale).is_err());
        assert!(validate_context("editor.context.eval", &serde_json::json!({})).is_err());
    }
}
