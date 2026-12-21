//! Host-private app-control DTOs. This namespace conveys no authentication grant;
//! the existing Node HTTP host admits callers before it constructs these requests.
use serde::{Deserialize, Serialize};

pub const CAPTURE_CHUNK_BYTES: usize = 64 * 1024;
pub const PUBLIC_RESULT_BYTES: usize = 4 * 1024 * 1024;
pub const APP_CONTROL_METHODS: &[&str] = &[
    "appControl.semantic.call",
    "appControl.capture.readChunk",
    "appControl.capture.release",
];
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}
fn capture_size(n: usize) -> bool {
    n > 0 && n <= PUBLIC_RESULT_BYTES && n.div_ceil(3) * 4 + 100 <= PUBLIC_RESULT_BYTES
}

// Validation runs during deserialization, not only when callers remember to call it.
macro_rules! checked_dto {
    ($name:ident, $raw:ident, $raw_name:literal, {$($field:ident: $ty:ty),* $(,)?}) => {
        #[derive(Clone, Debug, Serialize, Deserialize)]
        #[serde(rename_all="camelCase", try_from=$raw_name)]
        pub struct $name { $(pub $field: $ty),* }
        #[derive(Deserialize)]
        #[serde(rename_all="camelCase", deny_unknown_fields)]
        struct $raw { $($field: $ty),* }
        impl TryFrom<$raw> for $name {
            type Error = &'static str;
            fn try_from(raw: $raw) -> Result<Self, Self::Error> {
                let value = Self {$($field:raw.$field),*}; value.validate()?; Ok(value)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SemanticOperation {
    InspectUi,
    Navigate,
    Screenshot,
    Diagnostics,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmptyArgs {}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum NavigationTarget {
    Code,
    CodeSchedules,
    Bot,
    Chat,
    Ideas,
    Goals,
    Search,
    Feed,
    Library,
    Work,
    Settings,
    Customize,
    CloseDialog,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavigationArgs {
    pub target: NavigationTarget,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SemanticArgs {
    Navigation(NavigationArgs),
    Empty(EmptyArgs),
}
checked_dto!(SemanticRequest, RawSemanticRequest, "RawSemanticRequest", {
    request_id: String, window_generation: String, expected_revision: u64,
    deadline_ms: u64, operation: SemanticOperation, args: SemanticArgs,
});
impl SemanticRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !identifier(&self.request_id)
            || !identifier(&self.window_generation)
            || self.expected_revision > MAX_SAFE_INTEGER
            || self.deadline_ms == 0
            || self.deadline_ms > MAX_SAFE_INTEGER
        {
            return Err("invalid semantic request ownership or bounds");
        }
        match (&self.operation, &self.args) {
            (SemanticOperation::Navigate, SemanticArgs::Navigation(args)) => {
                if let Some(section) = &args.section {
                    let sections: &[&str] = match args.target {
                        NavigationTarget::Settings => &[
                            "customize",
                            "connectors",
                            "plugins",
                            "mcp",
                            "hooks",
                            "connections",
                            "general",
                            "notifications",
                            "voice",
                            "shortcuts",
                            "code",
                            "memory",
                            "skills",
                            "connection",
                            "mobile",
                            "control",
                            "desktop",
                            "account",
                            "billing",
                            "data",
                            "updates",
                            "about",
                        ],
                        NavigationTarget::Customize => {
                            &["skills", "connectors", "plugins", "mcp", "hooks"]
                        }
                        _ => &[],
                    };
                    if !sections.contains(&section.as_str()) {
                        return Err("invalid navigation section");
                    }
                }
                Ok(())
            }
            (
                SemanticOperation::InspectUi
                | SemanticOperation::Screenshot
                | SemanticOperation::Diagnostics,
                SemanticArgs::Empty(_),
            ) => Ok(()),
            _ => Err("operation arguments do not match"),
        }
    }
    /// The window owner calls this at dispatch, never relying on caller admission alone.
    pub fn admit(&self, generation: &str, revision: u64, now_ms: u64) -> Result<(), &'static str> {
        self.validate()?;
        if self.window_generation != generation
            || self.expected_revision != revision
            || now_ms >= self.deadline_ms
        {
            return Err("semantic request expired");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum CaptureMime {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
}
checked_dto!(CaptureDescriptor, RawCaptureDescriptor, "RawCaptureDescriptor", {handle: String, mime_type: CaptureMime, byte_length: usize});
impl CaptureDescriptor {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !identifier(&self.handle) || !capture_size(self.byte_length) {
            return Err("invalid capture descriptor");
        }
        Ok(())
    }
}
checked_dto!(CaptureOwner, RawCaptureOwner, "RawCaptureOwner", {request_id: String, window_generation: String, handle: String});
impl CaptureOwner {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !identifier(&self.request_id)
            || !identifier(&self.window_generation)
            || !identifier(&self.handle)
        {
            return Err("invalid capture owner");
        }
        Ok(())
    }
}
checked_dto!(CaptureChunkRequest, RawCaptureChunkRequest, "RawCaptureChunkRequest", {request_id: String, window_generation: String, handle: String, offset: usize, max_bytes: usize});
impl CaptureChunkRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        CaptureOwner {
            request_id: self.request_id.clone(),
            window_generation: self.window_generation.clone(),
            handle: self.handle.clone(),
        }
        .validate()?;
        if self.offset >= PUBLIC_RESULT_BYTES
            || self.max_bytes == 0
            || self.max_bytes > CAPTURE_CHUNK_BYTES
        {
            return Err("invalid capture read bounds");
        }
        Ok(())
    }
}
checked_dto!(CaptureChunk, RawCaptureChunk, "RawCaptureChunk", {request_id: String, window_generation: String, handle: String, offset: usize, data: String, done: bool});
pub(crate) fn canonical_base64_size(s: &str, maximum: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.is_empty()
        || !bytes.len().is_multiple_of(4)
        || bytes.len() > maximum.div_ceil(3) * 4
    {
        return None;
    }
    let padding = bytes.iter().rev().take_while(|b| **b == b'=').count();
    if padding > 2 {
        return None;
    }
    let payload = &bytes[..bytes.len() - padding];
    let digit = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    for b in payload {
        digit(*b)?;
    }
    let last = digit(*payload.last()?)?;
    if (padding == 2 && last & 15 != 0) || (padding == 1 && last & 3 != 0) {
        return None;
    }
    Some(bytes.len() / 4 * 3 - padding)
}
impl CaptureChunk {
    pub fn validate(&self) -> Result<(), &'static str> {
        CaptureOwner {
            request_id: self.request_id.clone(),
            window_generation: self.window_generation.clone(),
            handle: self.handle.clone(),
        }
        .validate()?;
        let count = canonical_base64_size(&self.data, CAPTURE_CHUNK_BYTES).ok_or("invalid capture base64")?;
        if count == 0
            || count > CAPTURE_CHUNK_BYTES
            || self.offset >= PUBLIC_RESULT_BYTES
            || self
                .offset
                .checked_add(count)
                .is_none_or(|end| end > PUBLIC_RESULT_BYTES)
        {
            return Err("invalid capture chunk bounds");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
pub enum AppControlRequest {
    #[serde(rename = "appControl.semantic.call")]
    Semantic(SemanticRequest),
    #[serde(rename = "appControl.capture.readChunk")]
    CaptureRead(CaptureChunkRequest),
    #[serde(rename = "appControl.capture.release")]
    CaptureRelease(CaptureOwner),
}
