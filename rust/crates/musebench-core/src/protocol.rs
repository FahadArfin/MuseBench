//! Portable, allowlisted fixture protocol. Revisions never pass through f64.
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const PROTOCOL: u8 = 1;
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
pub const MAX_QUEUE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_IN_FLIGHT: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Revision(pub u64);
impl Serialize for Revision {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}
impl<'de> Deserialize<'de> for Revision {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        if s.is_empty()
            || s.len() > 20
            || (s.len() > 1 && s.starts_with('0'))
            || !s.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(serde::de::Error::custom("invalid decimal u64 revision"));
        }
        s.parse().map(Self).map_err(serde::de::Error::custom)
    }
}
pub fn valid_identifier(s: &str) -> bool {
    !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(|c| c <= '\u{1f}')
}
pub fn valid_cursor(cursor: &Option<String>) -> bool {
    cursor
        .as_ref()
        .is_none_or(|s| !s.is_empty() && s.len() <= 4096)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Empty {}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryRead {
    pub task_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u8>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MessageTextRead {
    pub body_ref: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftSave {
    pub project_id: String,
    pub task_id: Option<String>,
    pub text: String,
    pub expected_draft_revision: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateAck {
    pub revision: Revision,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Shutdown {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
pub enum HostRequest {
    #[serde(rename = "hello")]
    Hello(Hello),
    #[serde(rename = "snapshot.read")]
    SnapshotRead(Empty),
    #[serde(rename = "history.read")]
    HistoryRead(HistoryRead),
    #[serde(rename = "messageText.read")]
    MessageTextRead(MessageTextRead),
    #[serde(rename = "draft.save")]
    DraftSave(DraftSave),
    #[serde(rename = "state.ack")]
    StateAck(StateAck),
    #[serde(rename = "shutdown")]
    Shutdown(Shutdown),
}
impl HostRequest {
    pub fn is_mutation(&self) -> bool {
        matches!(self, Self::DraftSave(_) | Self::Shutdown(_))
    }
    pub fn validate(&self) -> bool {
        match self {
            Self::Hello(h) => {
                h.capabilities.len() <= 3
                    && h.capabilities
                        .iter()
                        .all(|s| ["fixture", "history", "drafts"].contains(&s.as_str()))
            }
            Self::HistoryRead(h) => {
                valid_identifier(&h.task_id)
                    && valid_cursor(&h.cursor)
                    && h.page_size.is_none_or(|n| (1..=100).contains(&n))
            }
            Self::MessageTextRead(m) => {
                !m.body_ref.is_empty() && m.body_ref.len() <= 4096 && valid_cursor(&m.cursor)
            }
            Self::DraftSave(d) => {
                valid_identifier(&d.project_id)
                    && d.task_id.as_ref().is_none_or(|s| valid_identifier(s))
                    && d.text.encode_utf16().count() <= 16000
                    && valid_identifier(&d.expected_draft_revision)
            }
            Self::Shutdown(s) => s.reason.as_ref().is_none_or(|s| s.len() <= 200),
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskSummary {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub status: String,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftSummary {
    pub project_id: String,
    pub task_id: Option<String>,
    pub text: String,
    pub mode: String,
    pub draft_revision: String,
    pub has_attachments: bool,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Snapshot {
    pub revision: Revision,
    pub projects: Vec<ProjectSummary>,
    pub tasks: Vec<TaskSummary>,
    pub active_project_id: Option<String>,
    pub active_task_id: Option<String>,
    pub drafts: Vec<DraftSummary>,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AttachmentSummary {
    pub id: String,
    pub name: String,
    pub mime: String,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MessagePreview {
    pub id: String,
    pub role: String,
    pub at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    pub text_preview: String,
    pub preview_incomplete: bool,
    pub capture_truncated: bool,
    pub body_ref: String,
    pub attachments: Vec<AttachmentSummary>,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryPage {
    pub messages: Vec<MessagePreview>,
    pub next_cursor: Option<String>,
    pub coverage: String,
    pub total: u64,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextChunk {
    pub text: String,
    pub record_revision: String,
    pub next_cursor: Option<String>,
    pub capture_truncated: bool,
    pub coverage: String,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftReceipt {
    pub project_id: String,
    pub task_id: Option<String>,
    pub durable: bool,
    pub draft_revision: String,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AckReceipt {
    pub acknowledged_revision: Revision,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShutdownReceipt {
    pub persistence_drained: bool,
    pub termination: String,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Capabilities {
    pub fixture: bool,
    pub history: bool,
    pub drafts: bool,
    pub real_providers: bool,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HelloReceipt {
    pub protocol: u8,
    pub generation: String,
    pub methods: Vec<String>,
    pub capabilities: Capabilities,
}
#[derive(Debug, Clone)]
pub enum HostResponse {
    Hello(HelloReceipt),
    Snapshot(Snapshot),
    History(HistoryPage),
    Text(TextChunk),
    Draft(DraftReceipt),
    Ack(AckReceipt),
    Shutdown(ShutdownReceipt),
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Invalidation {
    pub revision: Revision,
    pub changed_task_ids: Vec<String>,
    pub resync: bool,
}
