//! Author a revision of the selected plain-text paragraph without re-creating its block.
use super::{json::js_stringify, validate_work_document};
use crate::protocol::valid_identifier;
use serde_json::Value;

pub struct ParagraphChange<'a> {
    pub block_id: &'a str,
    pub original: &'a str,
    pub text: &'a str,
}

pub fn author_snapshot(
    bytes: &[u8],
    item: &str,
    previous: u64,
    revision: u64,
    updated_at: &str,
    edit: &ParagraphChange<'_>,
) -> Option<Vec<u8>> {
    const LIMIT: usize = 16 * 1024 * 1024;
    if bytes.len() > LIMIT
        || revision <= previous
        || revision > 9_007_199_254_740_991
        || !valid_identifier(edit.block_id)
        || [edit.text, edit.original]
            .into_iter()
            .any(|s| s.len() > 4000 || s.chars().any(char::is_control))
    {
        return None;
    }
    let mut doc: Value = serde_json::from_slice(bytes).ok()?;
    if doc["id"] != item
        || doc["kind"] != "document"
        || doc["revision"].as_f64() != Some(previous as f64)
    {
        return None;
    }
    // The save may follow a concurrent writer. Validate the actual immutable
    // preimage and its identity again, not the displayed page alone.
    validate_work_document(&doc).ok()?;
    let block = doc["data"]["blocks"]
        .as_array_mut()?
        .iter_mut()
        .find(|b| b["id"] == edit.block_id)?;
    if block["type"] != "paragraph" {
        return None;
    }
    let [run] = block["runs"].as_array_mut()?.as_mut_slice() else {
        return None;
    };
    if run["text"] != edit.original {
        return None;
    }
    run["text"] = Value::String(edit.text.into());
    doc["revision"] = Value::from(revision);
    doc["updatedAt"] = Value::String(updated_at.into());
    validate_work_document(&doc).ok()?;
    let output = js_stringify(&doc).ok()?.into_bytes();
    (output.len() <= LIMIT).then_some(output)
}
