//! Safe, inert metadata for the MuseBench portable conversation format.
//! References use only message-local indexes. Paths and raw source records
//! never survive the ZIP reader.
use super::{attachments::leaf, Attachment, ARCHIVE_MESSAGE_ATTACHMENTS, ARCHIVE_MESSAGE_IMAGES, MESSAGE_ATTACHMENTS};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(super) const INVALID: &str = "The MuseBench archive has inconsistent details or exceeds 1 MiB of details on one message.";
pub const ARCHIVE_MESSAGE_DETAIL_BYTES: usize = 1024 * 1024;
pub const CHAT_DETAILS: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveSource {
    pub coverage: String,
    pub request_origin: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub message_count: usize,
    pub excluded_system_messages: usize,
    pub truncated_captures: usize,
    pub attachment_count: usize,
    pub annotation_count: usize,
    pub withheld_for_privacy: usize,
    pub unavailable_references: usize,
    pub part: usize,
    pub parts: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImageComment {
    pub text: String,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArchivedReference {
    pub name: String,
    pub sha256: String,
    pub size: Option<usize>,
    pub mime: Option<String>,
    pub comments: Vec<ImageComment>,
    pub file: Option<usize>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveDetails {
    pub ordinal: usize,
    pub initial_request: bool,
    pub content_withheld: bool,
    pub outcome: Option<String>,
    pub references: Vec<ArchivedReference>,
    pub notes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ArchiveSource>,
    /// Inert provenance supplied by a previous selected-part export.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_archive_source: Option<ArchiveSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_archive_ordinal: Option<usize>,
}

fn bounded(s: &str, n: usize) -> bool {
    !s.trim().is_empty() && !s.contains('\0') && s.encode_utf16().count() <= n
}

// The writer retains legacy local dates and sub-millisecond precision too.
// Do not round them or replace a local timestamp with an assumed UTC instant.
pub fn valid_archive_date(s: &str) -> bool {
    (10..=48).contains(&s.len()) && s.bytes().all(|b|
        b.is_ascii_digit() || matches!(b, b'T' | b'Z' | b'-' | b'+' | b':' | b'.'))
}

pub(super) fn archive_date(value: &Value) -> Result<Option<String>, String> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) if valid_archive_date(s) => Ok(Some(s.clone())),
        _ => Err(INVALID.into()),
    }
}

impl ArchiveSource {
    pub(super) fn read(row: &Value) -> Result<Self, String> {
        let count = |key: &str| row[key].as_u64().and_then(|n| usize::try_from(n).ok()).ok_or(INVALID);
        let source = Self {
            coverage: row["coverage"].as_str().ok_or(INVALID)?.to_owned(),
            request_origin: row["requestOrigin"].as_str().ok_or(INVALID)?.to_owned(),
            created_at: archive_date(&row["createdAt"])?,
            updated_at: archive_date(&row["updatedAt"])?,
            truncated_captures: count("truncatedCaptures")?,
            attachment_count: count("attachmentCount")?,
            annotation_count: count("annotationCount")?,
            message_count: count("messageCount")?,
            excluded_system_messages: count("excludedSystemMessages")?,
            withheld_for_privacy: count("withheldForPrivacy")?,
            unavailable_references: count("unavailableReferences")?,
            part: 1, parts: 1,
        };
        if !source.valid() || row["messages"].as_array().map(Vec::len) != Some(source.message_count) {
            return Err(INVALID.into());
        }
        Ok(source)
    }

    /// Validate an untrusted original source summary against the complete
    /// local excerpt it claims to describe. Excerpts may be proper subsets of
    /// an original part, but may never invent counts or cross its outer range.
    pub fn validates_retained_excerpt(&self, local: &Self, first: usize) -> bool {
        self.valid() && local.valid()
            && self.coverage == local.coverage && self.request_origin == local.request_origin
            && self.created_at == local.created_at && self.updated_at == local.updated_at
            && self.message_count >= local.message_count
            && self.excluded_system_messages >= local.excluded_system_messages
            && self.truncated_captures >= local.truncated_captures
            && self.attachment_count >= local.attachment_count
            && self.annotation_count >= local.annotation_count
            && self.withheld_for_privacy >= local.withheld_for_privacy
            && self.unavailable_references >= local.unavailable_references
            && first >= self.part
            && first.checked_add(local.message_count - 1).is_some_and(|last|
                last <= self.message_count - (self.parts - self.part))
    }

    fn valid(&self) -> bool {
        matches!(self.coverage.as_str(), "app-received" | "retained-legacy")
            && matches!(self.request_origin.as_str(), "initial" | "history" | "placeholder")
            && (1..=25_001).contains(&self.message_count) && self.excluded_system_messages <= 25_000
            && self.message_count + self.excluded_system_messages <= 25_001
            && self.withheld_for_privacy <= 2_000_000 && self.unavailable_references <= 2_000_000
            && self.truncated_captures <= self.message_count
            && self.attachment_count <= self.message_count * 20
            && self.annotation_count <= self.message_count * (20 + 20 * 40)
            && (1..=self.message_count.min(super::CONVERSATIONS)).contains(&self.parts)
            && (1..=self.parts).contains(&self.part)
            && [&self.created_at, &self.updated_at].iter().all(|date|
                date.as_deref().is_none_or(valid_archive_date))
    }
}

impl ArchiveDetails {
    pub(super) fn read(row: &Value, ordinal: usize) -> Result<Self, String> {
        if row["ordinal"].as_u64() != Some(ordinal as u64)
            || !matches!(row["role"].as_str(), Some("user" | "assistant"))
            || !row["text"].is_string()
            || (!row["outcome"].is_null() && !row["outcome"].is_string())
            || (row["initialRequest"] == true && (ordinal != 1 || row["role"] != "user"))
            || !row["files"].is_null() || !row["images"].is_null()
            || ["captureTruncated", "contentWithheld", "initialRequest"].iter()
                .any(|key| !row[*key].is_null() && !row[*key].is_boolean())
        { return Err(INVALID.into()); }
        let mut notes = Vec::new();
        if !row["annotations"].is_null() {
            for item in row["annotations"].as_array().filter(|a| a.len() <= 20).ok_or(INVALID)? {
                notes.push(item["note"].as_str().filter(|s| bounded(s, 4000)).ok_or(INVALID)?.to_owned());
            }
        }
        let mut references = Vec::new();
        if !row["attachments"].is_null() {
            for item in row["attachments"].as_array().filter(|a| a.len() <= 20).ok_or(INVALID)? {
                let comments = if item["annotation"].is_null() { Vec::new() } else {
                    let records = item["annotation"]["comments"].as_array().filter(|a| a.len() <= 40).ok_or(INVALID)?;
                    serde_json::from_value(Value::Array(records.clone())).map_err(|_| INVALID)?
                };
                let size = item["size"].as_u64().and_then(|n| usize::try_from(n).ok());
                let path = item["archivePath"].as_str().ok_or(INVALID)?;
                if (!item["available"].is_null() && !item["available"].is_boolean())
                    || (!item["mime"].is_null() && !item["mime"].is_string())
                    || (!item["size"].is_null() && size.is_none())
                    || if item["available"] == false {
                        size.is_some() || !path.is_empty()
                    } else {
                        size.is_none() || path.is_empty() || !item["mime"].is_string()
                    }
                { return Err(INVALID.into()); }
                references.push(ArchivedReference {
                    name: item["name"].as_str().ok_or(INVALID)?.to_owned(),
                    sha256: item["sha256"].as_str().ok_or(INVALID)?.to_owned(),
                    size, comments, mime: item["mime"].as_str().map(str::to_owned), file: None,
                });
            }
        }
        let retained_archive_ordinal = match row.get("retainedArchiveOrdinal") {
            None => None,
            Some(value) => Some(value.as_u64().and_then(|n| usize::try_from(n).ok())
                .filter(|n| (1..=25_001).contains(n)).ok_or(INVALID)?),
        };
        Ok(Self {
            ordinal, initial_request: row["initialRequest"] == true,
            content_withheld: row["contentWithheld"] == true,
            outcome: row["outcome"].as_str().map(str::to_owned),
            references, notes, source: None, retained_archive_source: None, retained_archive_ordinal,
        })
    }

    /// Validate again from the local row. A persisted index can never name a
    /// file on another message, let alone a path in a live project.
    pub fn checked_size(&self, files: &[Attachment]) -> Option<usize> {
        if !(1..=25_001).contains(&self.ordinal) || self.references.len() > 20
            || self.notes.len() > 20 || files.len() > ARCHIVE_MESSAGE_ATTACHMENTS
            || files.iter().filter(|a| a.archive_image_mime().is_some()).count() > ARCHIVE_MESSAGE_IMAGES
            || files.iter().filter(|a| a.archive_image_mime().is_none()).count() > MESSAGE_ATTACHMENTS
            || self.notes.iter().any(|s| !bounded(s, 4000))
            || self.outcome.as_deref().is_some_and(|v| !matches!(v,
                "completed" | "failed" | "cancelled" | "interrupted" | "stopped" | "error" | "success"))
            || self.source.as_ref().is_some_and(|s| !s.valid() || s.message_count < self.ordinal)
            || self.retained_archive_ordinal.is_some_and(|n|
                !(1..=25_001).contains(&n) || n < self.ordinal || self.initial_request && n != 1)
            || self.source.is_some() && self.retained_archive_ordinal.is_some() != self.retained_archive_source.is_some()
            || self.retained_archive_source.as_ref().is_some_and(|original| {
                let Some(local) = self.source.as_ref() else { return true; };
                let Some(first) = self.retained_archive_ordinal.and_then(|n| n.checked_sub(self.ordinal - 1)) else { return true; };
                !original.validates_retained_excerpt(local, first)
            })
        { return None; }
        let mut seen = [None; ARCHIVE_MESSAGE_ATTACHMENTS];
        for r in &self.references {
            if !leaf(&r.name) || r.sha256.len() != 64
                || !r.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                || r.size.is_some_and(|size| size > 8 * 1024 * 1024)
                || r.mime.as_deref().is_some_and(|v| !matches!(v,
                    "text/plain" | "image/jpeg" | "image/png" | "image/webp"))
                || (r.size.is_some() && r.mime.is_none())
                || (!r.comments.is_empty() && !matches!(r.mime.as_deref(),
                    Some("image/jpeg" | "image/png" | "image/webp")))
                || r.comments.len() > 40 || r.comments.iter().any(|c|
                    !bounded(&c.text, 1000) || !(0.0..=1.0).contains(&c.x) || !(0.0..=1.0).contains(&c.y))
            { return None; }
            if let Some(i) = r.file {
                let file = files.get(i)?;
                if file.sha256() != r.sha256 || r.size != Some(file.bytes().len()) { return None; }
                // One archive member can have several names. Only the first
                // name is used by the byte viewer. Preserve every reference.
                let mime = r.mime.as_deref()?;
                if file.archive_image_mime().is_some_and(|external| external != mime) { return None; }
                if let Some(prior) = seen[i] {
                    if prior != mime { return None; }
                } else {
                    if file.name() != r.name { return None; }
                    seen[i] = Some(mime);
                }
            }
        }
        if seen[..files.len()].contains(&None) { return None; }
        let bytes = serde_json::to_vec(self).ok()?.len();
        (bytes <= ARCHIVE_MESSAGE_DETAIL_BYTES).then_some(bytes)
    }
}
