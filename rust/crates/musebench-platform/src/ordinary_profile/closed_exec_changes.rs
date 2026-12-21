// Original run-change projection from two already-verified source snapshots.
use super::*;
use std::collections::BTreeSet;

const FILE_LIMIT: usize = 128 * 1024;
const TEXT_LIMIT: usize = 1024 * 1024;
const DIFF_LIMIT: usize = 100;
pub(super) fn baseline(files: &Value) -> Result<Value> {
    let mut output = serde_json::Map::new();
    let mut used = 0usize;
    for (name, file) in files.as_object().ok_or(Unsupported)? {
        let hash = file["hash"].as_str().ok_or(Unsupported)?;
        let binary = file["binary"].as_bool().ok_or(Unsupported)?;
        let mut row = json!({"hash":hash,"binary":binary});
        if let Some(object) = file.get("object").and_then(Value::as_str) {
            row["object"] = json!(object);
            row["size"] = json!(file["size"].as_u64().ok_or(Unsupported)?);
        }
        if !binary {
            if let Some(text) = file.get("text").and_then(Value::as_str) {
                let size = text.len();
                if size <= FILE_LIMIT && used + size <= TEXT_LIMIT {
                    used += size;
                    row["text"] = json!(text);
                }
            } else if file.get("text").is_some() {
                return Err(Unsupported);
            }
        }
        output.insert(name.clone(), row);
    }
    Ok(Value::Object(output))
}
fn file_hash<'a>(files: &'a Value, name: &str) -> Result<Option<&'a str>> {
    match files.get(name) {
        None => Ok(None),
        Some(file) => file["hash"].as_str().map(Some).ok_or(Unsupported),
    }
}
/// Produces the unchanged and changed fields written by original run_changes.
/// Timestamps, task ID, run ID, root, and status belong to the caller.
pub(super) fn changes(before: &Value, after: &Value) -> Result<Value> {
    let before_base = baseline(before)?;
    let after_base = baseline(after)?;
    let mut names = BTreeSet::new();
    for name in before_base
        .as_object()
        .ok_or(Unsupported)?
        .keys()
        .chain(after.as_object().ok_or(Unsupported)?.keys())
    {
        names.insert(name.clone());
    }
    let mut names: Vec<_> = names.into_iter().collect();
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let mut changed = Vec::new();
    for name in names {
        if file_hash(&before_base, &name)? != file_hash(after, &name)? {
            changed.push(name);
        }
    }
    let mut revision_rows = Vec::new();
    let mut captured = Vec::new();
    let mut rows = Vec::new();
    let mut used = 0usize;
    for name in &changed {
        let a = before_base.get(name);
        let b = after.get(name);
        let ah = file_hash(&before_base, name)?;
        let bh = file_hash(after, name)?;
        let status = if a.is_none() {
            "added"
        } else if b.is_none() {
            "deleted"
        } else {
            "modified"
        };
        revision_rows.push(json!([name, ah, bh]));
        captured.push(json!({"path":name,"status":status}));
        if rows.len() >= DIFF_LIMIT {
            continue;
        }
        let binary =
            a.is_some_and(|v| v["binary"] == true) || b.is_some_and(|v| v["binary"] == true);
        let left = a.and_then(|v| v.get("text")).and_then(Value::as_str);
        let right = b.and_then(|v| v.get("text")).and_then(Value::as_str);
        let bytes = left.unwrap_or("").len() + right.unwrap_or("").len();
        let omitted = !binary
            && (a.is_some() && left.is_none()
                || b.is_some() && right.is_none_or(|t| t.len() > FILE_LIMIT)
                || bytes + used > TEXT_LIMIT);
        if !omitted && !binary {
            used += bytes;
        }
        let left = if omitted || binary {
            ""
        } else {
            left.unwrap_or("")
        };
        let right = if omitted || binary {
            ""
        } else {
            right.unwrap_or("")
        };
        let (additions, deletions, approximate) = counts(left, right);
        rows.push(json!({"path":name,"status":status,"beforeHash":ah,"afterHash":bh,"before":left,"after":right,"binary":binary,"omitted":omitted,"additions":additions,"deletions":deletions,"approximate":approximate}));
    }
    let encoded = serde_json::to_string(&revision_rows).map_err(|_| Unsupported)?;
    let revision = format!("{:x}", Sha256::digest(encoded.as_bytes()));
    Ok(
        json!({"revision":revision,"files":rows,"capturedFiles":captured,"beforeFiles":before_base,"afterFiles":after_base,"omittedFiles":changed.len().saturating_sub(DIFF_LIMIT),"reviewed":{}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_changes_keep_original_counts_and_unicode_line_endings() {
        let a = json!({"file":{"hash":"a","binary":false,"text":"one\nα\nlast"}});
        let b = json!({"file":{"hash":"b","binary":false,"text":"one\nβ\nlast"},"new":{"hash":"c","binary":false,"text":"added\n"}});
        let value = changes(&a, &b).unwrap();
        assert_eq!(value["files"][0]["additions"], 1);
        assert_eq!(value["files"][0]["deletions"], 1);
        assert_eq!(value["files"][1]["status"], "added");
        assert_eq!(value["files"][1]["additions"], 1);
        assert_eq!(value["capturedFiles"].as_array().unwrap().len(), 2);
    }
}
