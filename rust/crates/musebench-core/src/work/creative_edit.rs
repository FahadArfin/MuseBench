//! Author selected fields on an immutable creative document revision.
use super::{
    document_create::valid_title, json::js_stringify, limits::MAX_DOCUMENT_BYTES,
    validate_work_document,
};
use crate::protocol::valid_identifier;
use serde_json::Value;
#[path = "creative_controls.rs"]
pub mod controls;
#[path = "creative_insert.rs"]
pub mod insert;

#[path="creative_image_placement.rs"]
pub mod image_placement;

pub enum CreativeChange<'a> {
    PlaceImage(&'a image_placement::Place),
    Manage(&'a controls::Action),
    AddText {
        surface: &'a str,
    },
    FirstCaption,
    Caption {
        id: &'a str,
        before: &'a str,
        after: &'a str,
    },
    Rename {
        before: &'a str,
        after: &'a str,
    },
    ObjectText {
        surface: &'a str,
        node: &'a str,
        before: &'a str,
        after: &'a str,
    },
    Notes {
        slide: &'a str,
        before: &'a str,
        after: &'a str,
    },
}
pub fn simple_text(text: &str) -> bool {
    text.len() <= 4000 && !text.chars().any(char::is_control)
}
pub fn caption_text(text: &str) -> bool {
    text.encode_utf16().count() <= 10000 && multiline_text(text)
}
pub fn multiline_text(text: &str) -> bool {
    text.encode_utf16().count() <= super::limits::MAX_TEXT_LENGTH
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}
pub fn surfaces(kind: &str) -> Option<&'static str> {
    match kind {
        "slides" => Some("slides"),
        "image" | "design" => Some("artboards"),
        "motion" => Some("scenes"),
        _ => None,
    }
}
pub fn editable_node(node: &Value) -> bool {
    node["type"] == "text"
        && node["hidden"] != true
        && node["locked"] != true
        && node["opacity"].as_f64() != Some(0.)
        && node["id"].as_str().is_some_and(valid_identifier)
        && node["text"].as_str().is_some_and(multiline_text)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorError {
    InvalidEdit,
    Paste(controls::layout::PasteError),
}

pub fn author(
    bytes: &[u8],
    id: &str,
    kind: &str,
    previous: u64,
    revision: u64,
    stamp: &str,
    change: &CreativeChange,
    new_ids: Vec<String>,
) -> Option<Vec<u8>> {
    author_detailed(bytes, id, kind, previous, revision, stamp, change, new_ids).ok()
}
pub fn author_detailed(
    bytes: &[u8],
    id: &str,
    kind: &str,
    previous: u64,
    revision: u64,
    stamp: &str,
    change: &CreativeChange,
    new_ids: Vec<String>,
) -> Result<Vec<u8>, AuthorError> {
    let mut paste_error = None;
    let result = author_inner(bytes, id, kind, previous, revision, stamp, change, new_ids, &mut paste_error);
    result.ok_or_else(|| paste_error.map_or(AuthorError::InvalidEdit, AuthorError::Paste))
}

fn author_inner(
    bytes: &[u8],
    id: &str,
    kind: &str,
    previous: u64,
    revision: u64,
    stamp: &str,
    change: &CreativeChange,
    new_ids: Vec<String>,
    paste_error: &mut Option<controls::layout::PasteError>,
) -> Option<Vec<u8>> {
    if bytes.len() > MAX_DOCUMENT_BYTES || revision <= previous || revision > 9_007_199_254_740_991
    {
        return None;
    }
    let mut doc: Value = serde_json::from_slice(bytes).ok()?;
    if doc["id"] != id || doc["kind"] != kind || doc["revision"].as_u64() != Some(previous) {
        return None;
    }
    validate_work_document(&doc).ok()?;
    let mut new_ids = new_ids;
    if let CreativeChange::Manage(controls::Action::Document(controls::document::Change::Rich(edit))) = change {
        // List item IDs precede the continuation. Author its final identity
        // before handing the immutable ID sequence to the edit operation.
        if edit.is_split() {
            let fresh = new_ids.last_mut()?;
            if let Some(bound) = super::word_layout::for_split(&doc, edit.id(), fresh) {
                *fresh = bound;
            }
        }
    }
    match change {
        CreativeChange::PlaceImage(change) => change.apply(&mut doc,new_ids)?,
        CreativeChange::Manage(controls::Action::Board {
            surface,
            change: controls::layout::BoardChange::Paste(clipboard),
        }) => clipboard.insert_into(&mut doc, surface, new_ids).map_err(|error| *paste_error = Some(error)).ok()?,
        CreativeChange::Manage(controls::Action::Storyboard(change))=>change.apply(&mut doc,new_ids)?,
        CreativeChange::Manage(controls::Action::Timeline(change))=>change.apply(&mut doc,new_ids)?,
        CreativeChange::Manage(controls::Action::Image { surface, id, change }) => {
            change.apply_image(&mut doc, surface, id)?;
        }
        CreativeChange::Manage(action) => controls::apply(kind, &mut doc["data"], action, new_ids)?,
        CreativeChange::AddText { surface } => {
            insert::text_node(kind, &mut doc["data"], surface, new_ids.first()?)?;
        }
        CreativeChange::FirstCaption => {
            if kind != "video" {
                return None;
            }
            insert::first_caption(&mut doc["data"], new_ids.first()?)?;
        }
        CreativeChange::Caption { id, before, after } => {
            if kind != "video" || before == after || !caption_text(after) {
                return None;
            }
            let cue = doc["data"]["captions"]
                .as_array_mut()?
                .iter_mut()
                .find(|c| c["id"] == *id)?;
            if cue["text"] != *before {
                return None;
            }
            cue["text"] = Value::String((*after).into());
        }
        CreativeChange::Rename { before, after } => {
            if doc["title"] != *before || before == after || !valid_title(after) {
                return None;
            }
            doc["title"] = Value::String((*after).into());
        }
        CreativeChange::ObjectText {
            surface,
            node,
            before,
            after,
        } => {
            if !multiline_text(after) || before == after {
                return None;
            }
            let current = doc["data"][surfaces(kind)?]
                .as_array_mut()?
                .iter_mut()
                .find(|s| s["id"] == *surface)?;
            let selected = current["nodes"]
                .as_array_mut()?
                .iter_mut()
                .find(|n| n["id"] == *node)?;
            if !editable_node(selected) || selected["text"] != *before {
                return None;
            }
            selected["text"] = Value::String((*after).into());
        }
        CreativeChange::Notes {
            slide,
            before,
            after,
        } => {
            if kind != "slides" || !multiline_text(after) || before == after {
                return None;
            }
            let current = doc["data"]["slides"]
                .as_array_mut()?
                .iter_mut()
                .find(|s| s["id"] == *slide)?;
            if current["notes"] != *before {
                return None;
            }
            current["notes"] = Value::String((*after).into());
        }
    }
    doc["updatedAt"] = stamp.into();
    doc["revision"] = revision.into();
    validate_work_document(&doc).ok()?;
    let bytes = js_stringify(&doc).ok()?.into_bytes();
    (bytes.len() <= MAX_DOCUMENT_BYTES && serde_json::from_slice::<Value>(&bytes).ok()? == doc)
        .then_some(bytes)
}
