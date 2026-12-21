//! Initial source-format files for an ordinary blank Work document.
use super::{WorkContext, create_work_document, json::js_stringify, saved_library};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub struct CreatedDocument {
    pub package: Vec<u8>,
    pub snapshot: Vec<u8>,
    pub pointer: Vec<u8>,
    pub manifest: Vec<u8>,
    pub digest: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BlankKind {
    Document,
    Slides,
    Image,
    Design,
    Motion,
    Video,
}
impl BlankKind {
    pub const ALL: [Self; 6] = [
        Self::Document,
        Self::Slides,
        Self::Image,
        Self::Design,
        Self::Motion,
        Self::Video,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Slides => "slides",
            Self::Image => "image",
            Self::Design => "design",
            Self::Motion => "motion",
            Self::Video => "video",
        }
    }
    pub fn noun(self) -> &'static str {
        if self == Self::Slides {
            "presentation"
        } else {
            self.key()
        }
    }
    pub fn default_title(self) -> String {
        format!("Untitled {}", self.noun())
    }
}

pub fn blank(
    previous: &[u8],
    kind: BlankKind,
    title: &str,
    item: &str,
    content_ids: Vec<String>,
    project: &str,
    task: &str,
    stamp: &str,
) -> Option<CreatedDocument> {
    let catalog = saved_library::manifest(previous)?;
    if catalog.items.len() >= 1000
        || catalog.items.iter().any(|row| row.id == item)
        || !valid_title(title)
    {
        return None;
    }
    let package = js_stringify(&json!({
        "name":format!("musebench-work-{item}"),"private":true,"scripts":{}
    }))
    .ok()?
    .into_bytes();
    let mut context = WorkContext {
        now: stamp.to_owned(),
        ids: content_ids,
        next_id: 0,
    };
    let document = create_work_document(
        kind.key(),
        Some(&json!({"id":item,"title":title})),
        &mut context,
    )
    .ok()?;
    let snapshot = js_stringify(&document).ok()?.into_bytes();
    let digest = format!("{:x}", Sha256::digest(&snapshot));
    let pointer = js_stringify(&json!({
        "version":1, "itemId":item, "head":0, "history":[{"revision":0,
            "file":format!("r0-{digest}.json"),"hash":&digest,"bytes":snapshot.len(),
            "title":title,"createdAt":stamp,"origin":"user"}]
    }))
    .ok()?
    .into_bytes();
    let mut manifest: Value = serde_json::from_slice(previous).ok()?;
    manifest["items"].as_array_mut()?.push(json!({
        "item":{"id":item,"title":title,"team":"marketing","kind":kind.key(),
            "projectId":project,"taskId":task,"createdAt":stamp,"updatedAt":stamp,
            "sources":[],"demo":false,"documentVersion":2,"documentRevision":0},
        "prompts":{},"artifactUpdatedAt":null
    }));
    manifest["activeId"] = item.into();
    let encoded = js_stringify(&manifest).ok()?.into_bytes();
    if encoded.len() > 8 * 1024 * 1024
        || serde_json::from_slice::<Value>(&encoded).ok()? != manifest
    {
        return None;
    }
    Some(CreatedDocument {
        package,
        snapshot,
        pointer,
        manifest: encoded,
        digest,
    })
}
pub fn valid_title(title: &str) -> bool {
    let js_whitespace = |c: char| c == '\u{feff}' || c != '\u{0085}' && c.is_whitespace();
    !title.is_empty()
        && title.encode_utf16().count() <= 240
        && title.trim_matches(js_whitespace) == title
        && !title.bytes().any(|b| b < 32)
}
