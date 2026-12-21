//! Read the original Work manifest and revision pointer, retaining only public
//! library metadata. Unrecognized saved representations belong to the original reader.
use super::document::{js_whitespace, utc_timestamp};
use serde_json::Value;
use std::collections::HashSet;

#[path = "saved_jobs.rs"]
pub mod jobs;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkLibraryItem {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub kind: String,
    pub team: String,
    pub created_at: String,
    pub updated_at: String,
    pub demo: bool,
    pub document_revision: Option<u64>,
}
impl WorkLibraryItem {
    pub fn supports_preview(&self) -> bool {
        self.document_revision.is_some()
    }
}
pub struct WorkManifest {
    pub items: Vec<WorkLibraryItem>,
    pub active: Option<(String, String)>,
}
pub struct Head {
    pub revision: u64,
    pub sha256: String,
    pub bytes: u64,
    pub title: String,
    pub updated_at: String,
}
fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_digit() || (b'a'..=b'f').contains(&c)
            }
        })
}
fn revision(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| *n <= 9_007_199_254_740_991)
}
fn date(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| utc_timestamp(s))
}
fn string(v: &Value, max: usize) -> Option<&str> {
    v.as_str().filter(|s| s.encode_utf16().count() <= max)
}
fn source_path(s: &str) -> bool {
    s.strip_prefix("inputs/")
        .and_then(|s| s.rsplit_once('.'))
        .is_some_and(|(name, ext)| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
                && matches!(ext, "csv" | "json" | "md" | "txt" | "png" | "jpg" | "jpeg" | "webp")
        })
}
pub fn manifest(bytes: &[u8]) -> Option<WorkManifest> {
    if bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    let raw: Value = serde_json::from_slice(bytes).ok()?;
    if raw["version"] != 1 {
        return None;
    }
    let records = raw["items"].as_array().filter(|rows| rows.len() <= 1000)?;
    let mut items = Vec::with_capacity(records.len());
    let mut seen = HashSet::new();
    let mut active = None;
    for row in records {
        let item = &row["item"];
        let id = item["id"].as_str().filter(|s| uuid(s))?;
        if !seen.insert(id) {
            return None;
        }
        let project_id = item["projectId"].as_str().filter(|s| uuid(s))?;
        if raw["activeId"] == id {
            active = Some((id.to_owned(), project_id.to_owned()));
        }
        item["taskId"].as_str().filter(|s| uuid(s))?;
        let team = item["team"].as_str().filter(|s| {
            matches!(
                *s,
                "finance" | "operations" | "marketing" | "sales" | "analytics" | "engineering"
            )
        })?;
        let kind = item["kind"].as_str()?;
        let document_revision = match item.get("documentVersion") {
            Some(v)
                if *v == 2
                    && matches!(
                        kind,
                        "design" | "image" | "slides" | "document" | "video" | "motion"
                    ) =>
            {
                Some(revision(&item["documentRevision"])?)
            }
            None if matches!(kind, "dashboard" | "motion" | "document" | "slides")
                && item.get("documentRevision").is_none() =>
            {
                None
            }
            _ => return None,
        };
        let title = string(
            &item["title"],
            if document_revision.is_some() {
                240
            } else {
                160
            },
        )?;
        if title.contains('\0') || title.trim_matches(js_whitespace).is_empty() {
            return None;
        }
        let sources = item["sources"].as_array().filter(|s| s.len() <= 8)?;
        let mut ids = HashSet::new();
        for source in sources {
            let source_id = source["id"].as_str().filter(|s| uuid(s))?;
            if !ids.insert(source_id)
                || !source_path(source["path"].as_str()?)
                || source["bytes"].as_u64()? > 2 * 1024 * 1024
            {
                return None;
            }
            string(&source["name"], 120)?;
            date(&source["addedAt"])?;
        }
        items.push(WorkLibraryItem {
            id: id.into(),
            project_id: project_id.into(),
            title: title.into(),
            kind: kind.into(),
            team: team.into(),
            created_at: date(&item["createdAt"])?.into(),
            updated_at: date(&item["updatedAt"])?.into(),
            demo: item["demo"].as_bool()?,
            document_revision,
        });
    }
    items.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    Some(WorkManifest { active, items })
}
pub fn head(bytes: &[u8], id: &str) -> Option<Head> {
    if bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let raw: Value = serde_json::from_slice(bytes).ok()?;
    if raw["version"] != 1 || raw["itemId"] != id {
        return None;
    }
    let head = revision(&raw["head"])?;
    let history = raw["history"]
        .as_array()
        .filter(|h| !h.is_empty() && h.len() <= 10000)?;
    let mut last = None;
    for entry in history {
        let n = revision(&entry["revision"])?;
        if last.is_some_and(|p| p >= n) {
            return None;
        }
        last = Some(n);
        let hash = entry["hash"].as_str()?;
        if hash.len() != 64
            || !hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || entry["file"] != format!("r{n}-{hash}.json")
            || !(1..=16 * 1024 * 1024).contains(&entry["bytes"].as_u64()?)
            || !matches!(
                entry["origin"].as_str()?,
                "user" | "muse" | "import" | "restore"
            )
        {
            return None;
        }
        string(&entry["title"], 2000)?;
        date(&entry["createdAt"])?;
        if let Some(name) = entry.get("name") {
            if string(name, 120)?.trim_matches(js_whitespace).is_empty() {
                return None;
            }
        }
    }
    if last != Some(head) {
        return None;
    }
    let e = history.last()?;
    Some(Head {
        revision: head,
        sha256: e["hash"].as_str()?.into(),
        bytes: e["bytes"].as_u64()?,
        title: e["title"].as_str()?.into(),
        updated_at: e["createdAt"].as_str()?.into(),
    })
}
