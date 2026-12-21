//! Literal retained-service operations. Credentials and provider operations have no DTO.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
pub const RETAINED_FRAME_BYTES: usize = 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RetainedService {
    Sites,
    Spaces,
    Mobile,
}
impl RetainedService {
    pub fn id(self) -> &'static str {
        match self {
            Self::Sites => "sites",
            Self::Spaces => "spaces",
            Self::Mobile => "mobile",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RetainedStatus {
    Completed,
    Denied,
    Stale,
    Unknown,
    Unavailable,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetainedContext {
    pub scope_id: String,
    pub generation: String,
    pub revision: u64,
    pub selection: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum SitesCommand {
    Create {
        title: String,
        description: String,
        template: String,
    },
    Select {
        id: String,
    },
    SaveFile {
        path: String,
        text: String,
    },
    SaveVersion {
        label: String,
    },
    Update {
        title: String,
        description: String,
        slug: String,
    },
    ClearError,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SpacesCommand {
    Create {
        name: String,
        description: String,
        display_name: String,
    },
    Select {
        id: String,
    },
    Refresh,
    OpenPage {
        page_id: String,
    },
    SavePage {
        #[serde(skip_serializing_if = "Option::is_none")]
        page_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        expected_revision: Option<u64>,
        title: String,
        body: String,
    },
    Comment {
        page_id: String,
        text: String,
    },
    ResolveComment {
        page_id: String,
        comment_id: String,
        resolved: bool,
    },
    RestorePage {
        page_id: String,
        revision: u64,
        expected_revision: u64,
    },
    RevokeInvite {
        invite_id: String,
    },
    RemoveMember {
        member_id: String,
    },
    ClearError,
    ClearInvitation,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum MobileCommand {
    Status,
    Stop,
    Revoke { id: String },
}
#[derive(Clone, Debug)]
pub enum RetainedCommand {
    Sites(SitesCommand),
    Spaces(SpacesCommand),
    Mobile(MobileCommand),
}
impl RetainedCommand {
    pub fn service(&self) -> RetainedService {
        match self {
            Self::Sites(_) => RetainedService::Sites,
            Self::Spaces(_) => RetainedService::Spaces,
            Self::Mobile(_) => RetainedService::Mobile,
        }
    }
    fn value(&self) -> Value {
        match self {
            Self::Sites(v) => json!(v),
            Self::Spaces(v) => json!(v),
            Self::Mobile(v) => json!(v),
        }
    }
}
#[derive(Clone, Debug)]
pub enum RetainedRequest {
    Snapshot {
        service: RetainedService,
    },
    Command {
        context: RetainedContext,
        input: RetainedCommand,
    },
    ReadFile {
        context: RetainedContext,
        path: String,
    },
    Preview {
        context: RetainedContext,
    },
    PreviewManifest {
        context: RetainedContext,
        id: String,
        index: usize,
    },
    PreviewChunk {
        context: RetainedContext,
        id: String,
        index: usize,
        offset: usize,
    },
    TextRead {
        context: RetainedContext,
        path: String,
    },
    TextReadChunk {
        context: RetainedContext,
        id: String,
        offset: usize,
    },
    TextWrite {
        context: RetainedContext,
        path: String,
        base_hash: String,
        sha256: String,
        bytes: usize,
    },
    TextWriteChunk {
        context: RetainedContext,
        id: String,
        offset: usize,
        body: String,
    },
    TextCommit {
        context: RetainedContext,
        id: String,
    },
    Close {
        request_id: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetainedSnapshot {
    pub status: RetainedStatus,
    pub service: RetainedService,
    pub context: RetainedContext,
    pub state: Value,
    pub capabilities: Value,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetainedFile {
    pub status: RetainedStatus,
    pub service: RetainedService,
    pub context: RetainedContext,
    pub file: Value,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetainedPreview {
    pub status: RetainedStatus,
    pub service: RetainedService,
    pub context: RetainedContext,
    pub preview: PreviewBundle,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewBundle {
    pub offset: usize,
    #[serde(rename = "totalResources")]
    pub total_resources: usize,
    pub id: String,
    #[serde(rename = "expiresAt")]
    pub expires_at: u64,
    pub hash: String,
    pub url: String,
    pub resources: Vec<PreviewResource>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewResource {
    pub url: String,
    pub headers: std::collections::BTreeMap<String, String>,
    pub bytes: usize,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetainedPreviewChunk {
    pub status: RetainedStatus,
    pub service: RetainedService,
    pub context: RetainedContext,
    pub chunk: PreviewChunk,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewChunk {
    pub id: String,
    pub index: usize,
    pub offset: usize,
    pub body: String,
    pub done: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextTransfer {
    pub id: String,
    pub path: String,
    pub base_hash: String,
    pub sha256: String,
    pub bytes: usize,
    pub offset: usize,
    pub expires_at: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetainedText {
    pub status: RetainedStatus,
    pub service: RetainedService,
    pub context: RetainedContext,
    pub text: TextTransfer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetainedClose {
    pub owner_id: String,
    pub persisted: bool,
    pub dirty: bool,
    pub busy: bool,
    pub confirmed: bool,
    pub unknown: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RetainedReply {
    Snapshot(RetainedSnapshot),
    File(RetainedFile),
    Preview(RetainedPreview),
    PreviewChunk(RetainedPreviewChunk),
    Text(RetainedText),
    Close(RetainedClose),
    Outcome { status: RetainedStatus },
}
fn id(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 200
        && !v.contains("..")
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_:./-".contains(&b))
}
pub fn method_params(request: &RetainedRequest, generation: &str) -> Option<(&'static str, Value)> {
    let valid = |c: &RetainedContext| {
        id(&c.scope_id)
            && c.generation == generation
            && c.revision <= 9_007_199_254_740_991
            && c.selection.as_ref().is_none_or(|s| id(s))
    };
    match request {
        RetainedRequest::Snapshot { service } => Some(("snapshot", json!({"service":service}))),
        RetainedRequest::Command { context, input } if valid(context) => Some((
            "command",
            json!({"service":input.service(),"context":context,"input":input.value()}),
        )),
        RetainedRequest::ReadFile { context, path } if valid(context) && path.len() <= 512 => {
            Some((
                "readFile",
                json!({"service":"sites","context":context,"path":path}),
            ))
        }
        RetainedRequest::Preview { context } if valid(context) => {
            Some(("preview", json!({"service":"sites","context":context})))
        }
        RetainedRequest::PreviewManifest {
            context,
            id: token,
            index,
        } if valid(context) && id(token) && *index < 200 => Some((
            "previewManifest",
            json!({"service":"sites","context":context,"id":token,"index":index}),
        )),
        RetainedRequest::PreviewChunk {
            context,
            id: token,
            index,
            offset,
        } if valid(context) && id(token) && *index < 200 && *offset <= 5 * 1024 * 1024 => Some((
            "previewChunk",
            json!({"service":"sites","context":context,"id":token,"index":index,"offset":offset}),
        )),
        RetainedRequest::TextRead { context, path } if valid(context) && path.len() <= 512 => {
            Some((
                "textRead",
                json!({"service":"sites","context":context,"path":path}),
            ))
        }
        RetainedRequest::TextReadChunk {
            context,
            id: token,
            offset,
        } if valid(context) && id(token) && *offset <= 5242880 => Some((
            "textReadChunk",
            json!({"service":"sites","context":context,"id":token,"offset":offset}),
        )),
        RetainedRequest::TextWrite {
            context,
            path,
            base_hash,
            sha256,
            bytes,
        } if valid(context)
            && path.len() <= 512
            && base_hash.len() == 64
            && sha256.len() == 64
            && *bytes <= 5242880 =>
        {
            Some((
                "textWrite",
                json!({"service":"sites","context":context,"path":path,"baseHash":base_hash,"sha256":sha256,"bytes":bytes}),
            ))
        }
        RetainedRequest::TextWriteChunk {
            context,
            id: token,
            offset,
            body,
        } if valid(context) && id(token) && *offset <= 5242880 && body.len() <= 43692 => Some((
            "textWriteChunk",
            json!({"service":"sites","context":context,"id":token,"offset":offset,"body":body}),
        )),
        RetainedRequest::TextCommit { context, id: token } if valid(context) && id(token) => {
            Some((
                "textCommit",
                json!({"service":"sites","context":context,"id":token}),
            ))
        }
        RetainedRequest::Close { request_id } if id(request_id) => {
            Some(("close", json!({"requestId":request_id})))
        }
        _ => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credential_and_provider_commands_have_no_wire_variant() {
        assert!(
            serde_json::from_value::<SitesCommand>(json!({"type":"publish","versionId":"x"}))
                .is_err()
        );
        assert!(serde_json::from_value::<SpacesCommand>(
            json!({"type":"join","invitation":"secret","displayName":"x"})
        )
        .is_err());
        assert!(serde_json::from_value::<MobileCommand>(
            json!({"type":"pair","address":"127.0.0.1"})
        )
        .is_err());
    }
    #[test]
    fn generation_is_required_at_admission() {
        let c = RetainedContext {
            scope_id: "project".into(),
            generation: "host".into(),
            revision: 1,
            selection: None,
        };
        let req = RetainedRequest::ReadFile {
            context: c,
            path: "index.html".into(),
        };
        assert!(method_params(&req, "other").is_none());
        assert_eq!(method_params(&req, "host").unwrap().0, "readFile");
    }
}
