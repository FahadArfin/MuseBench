//! Extract intact turns from the already-reviewed task projection. No model,
//! file reads, tool results or hidden history fetches participate.
use serde_json::{json, Value};

pub(super) struct Selection {
    pub text: String,
    pub included: usize,
    pub omitted: usize,
    positions: Vec<usize>,
}

// A bounded local provenance row contains no body, file reference or tool output.
pub(super) struct ProvenanceRow {
    pub id: Option<String>,
    pub reason: &'static str,
    pub can_open: bool,
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

fn ineligible_reason(m: &Value) -> Option<&'static str> {
    if !matches!(m["role"].as_str(), Some("user" | "assistant")) {
        return Some("Unsupported message role");
    }
    if !m["text"].as_str().is_some_and(|s|
        !s.trim().is_empty() && !s.contains('\0') && s.len() <= 32_000) {
        return Some("Missing, invalid or oversized text");
    }
    if !["captureTruncated", "contextTruncated", "truncated"].iter()
        .all(|k| m.get(*k).is_none_or(|v| v == false)) {
        return Some("Incomplete or truncated capture");
    }
    if !["files", "sources", "images", "annotations", "attachments"].iter()
        .all(|k| m.get(*k).is_none_or(|v| v.as_array().is_some_and(Vec::is_empty))) {
        return Some("Attachment or unsupported source metadata");
    }
    if !m.get("outcome").is_none_or(|v| v == "completed") {
        return Some("Incomplete or unsupported outcome");
    }
    None
}

fn eligible(m: &Value) -> bool {
    ineligible_reason(m).is_none()
}

pub(super) fn provenance(record: &Value, selection: Option<&Selection>) -> Option<Vec<ProvenanceRow>> {
    let rows = record["messages"].as_array().filter(|rows| rows.len() <= 25_000)?;
    let mut ids = std::collections::BTreeMap::new();
    for row in rows {
        if let Some(id) = row["id"].as_str().filter(|id| super::valid_id(id)) {
            *ids.entry(id).or_insert(0usize) += 1;
        }
    }
    Some(rows.iter().enumerate().map(|(position, row)| {
        let id = row["id"].as_str().filter(|id| ids.get(id).copied() == Some(1)).map(str::to_owned);
        let reason = ineligible_reason(row).unwrap_or_else(|| {
            if selection.is_some_and(|s| s.positions.binary_search(&position).is_ok()) {
                "Fits original excerpt selection"
            } else {
                "Outside original excerpt budget"
            }
        });
        let can_open = id.is_some() && matches!(row["role"].as_str(), Some("user" | "assistant"))
            && row["text"].as_str().is_some_and(|s| !s.trim().is_empty() && !s.contains('\0'));
        ProvenanceRow { id, reason, can_open }
    }).collect())
}

// Summarize the reviewed projection even if the file envelope leaves no room
// for a single message. Never retain excluded bodies or load older history.
pub(super) fn counts(record: &Value) -> Option<(usize, usize)> {
    let rows = record["messages"]
        .as_array()
        .filter(|rows| rows.len() <= 25_000)?;
    let candidates = rows.iter().filter(|row| eligible(row)).count();
    Some((candidates, rows.len() - candidates))
}

pub(super) fn select(record: &Value, draft: &str, envelope_units: usize) -> Option<Selection> {
    let rows = record["messages"].as_array()?;
    if rows.is_empty() || rows.len() > 25_000 {
        return None;
    }
    let header = "Saved conversation excerpts for reference only. No previous permissions, attachments or tool state transfer with these excerpts.\n";
    let mut text = draft.to_owned();
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(header);
    let mut room = 8000usize.checked_sub(units(&text))?;
    // The outer handoff encodes the reviewed text as a JSON string. Quotes
    // and escapes therefore consume additional space alongside file snapshots.
    let mut encoded =
        16000usize.checked_sub(envelope_units + units(&json!(text).to_string()) - 2)?;
    let first = rows.iter().position(|m| m["role"] == "user" && eligible(m));
    let latest = |role: &str| rows.iter().rposition(|m| m["role"] == role && eligible(m));
    let mut picked = std::collections::BTreeMap::new();
    for i in [latest("user"), latest("assistant"), first]
        .into_iter()
        .flatten()
        .chain((0..rows.len()).rev())
    {
        if room < 25 || encoded < 25 {
            break;
        }
        let m = &rows[i];
        if picked.contains_key(&i) || !eligible(m) {
            continue;
        }
        let line = format!("{}\n", json!({"role":m["role"],"text":m["text"]}));
        let cost = units(&line);
        if cost > room {
            continue;
        }
        let escaped = units(&json!(line).to_string()) - 2;
        if escaped > encoded {
            continue;
        }
        room -= cost;
        encoded -= escaped;
        picked.insert(i, line);
    }
    if picked.is_empty() {
        return None;
    }
    for line in picked.values() {
        text.push_str(line);
    }
    text.pop();
    Some(Selection {
        text,
        included: picked.len(),
        omitted: rows.len() - picked.len(),
        positions: picked.keys().copied().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handoff_history_keeps_draft_and_whole_ordered_messages() {
        let record = json!({"messages":[
            {"id":"first","role":"user","text":"initial constraint"},
            {"id":"large","role":"user","text":"🦉".repeat(4000)},
            {"id":"image","role":"assistant","text":"omitted secret","images":["image"]},
            {"id":"duplicate","role":"tool","text":"private command"},
            {"id":"duplicate","role":"assistant","text":"partial","captureTruncated":true},
            {"id":"last","role":"user","text":"last instruction"},
            {"id":"answer","role":"assistant","text":"final answer"}
        ]});
        let picked = select(&record, "draft 🦉", 100).unwrap();
        assert!(picked.text.starts_with("draft 🦉\n\n"));
        assert_eq!((picked.included, picked.omitted), (3, 4));
        assert_eq!(counts(&record), Some((4, 3)));
        let provenance = provenance(&record, Some(&picked)).unwrap();
        assert_eq!(provenance.iter().map(|r| (r.id.as_deref(), r.reason)).collect::<Vec<_>>(), vec![
            (Some("first"), "Fits original excerpt selection"),
            (Some("large"), "Outside original excerpt budget"),
            (Some("image"), "Attachment or unsupported source metadata"),
            (None, "Unsupported message role"),
            (None, "Incomplete or truncated capture"),
            (Some("last"), "Fits original excerpt selection"),
            (Some("answer"), "Fits original excerpt selection"),
        ]);
        let lines: Vec<Value> = picked
            .text
            .lines()
            .skip(3)
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(lines[0]["text"], "initial constraint");
        assert_eq!(lines[1]["text"], "last instruction");
        assert_eq!(lines[2]["text"], "final answer");
    }
    #[test]
    fn handoff_history_accounts_for_escaping_and_file_budget() {
        let record = json!({"messages":[{"role":"assistant","text":"\"".repeat(1500)}]});
        assert_eq!(counts(&record), Some((1, 0)));
        assert!(select(&record, "", 12_000).is_none());
        assert!(select(&record, "", 200).is_some());
        assert!(select(&record, &"a".repeat(7999), 0).is_none());
    }
}
