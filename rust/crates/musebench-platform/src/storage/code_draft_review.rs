//! Aggregate-only comparison of the authoritative controller draft table.
use rusqlite::{types::ValueRef, Connection};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

pub(super) const DDL: &str =
    "CREATE TABLE code_drafts(draft_key TEXT PRIMARY KEY NOT NULL,json TEXT NOT NULL)";
const MAX_ROWS: usize = 10000;
const MAX_ROW_BYTES: usize = 128 * 1024;
const MAX_TOTAL_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, PartialEq)]
pub(super) struct Draft {
    content: Value,
    updated_at: Value,
}
pub(super) type Rows = BTreeMap<String, Draft>;
impl Draft {
    pub(super) fn text(&self) -> Option<&str> {
        self.content["text"].as_str()
    }

    // A reviewed combination is new content. Neither branch's edit time
    // describes it. Use the normal parser including its UTF-16 limit.
    pub(super) fn combined_text(&self, text: &str) -> Option<Self> {
        if !self.text_only() { return None; }
        let mut content = self.content.clone();
        content["text"] = json!(text);
        draft(&serde_json::to_vec(&content).ok()?)
    }

    pub(super) fn text_only(&self) -> bool {
        ["files", "images", "annotations"].iter().all(|key| self.content[*key].as_array().is_some_and(Vec::is_empty))
    }
    pub(super) fn stored(&self) -> Value {
        let mut value = self.content.clone();
        if !self.updated_at.is_null() { value["updatedAt"] = self.updated_at.clone(); }
        value
    }
}


fn draft(bytes: &[u8]) -> Option<Draft> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let fields = value.as_object()?;
    if fields.keys().any(|key| {
        !matches!(
            key.as_str(),
            "text" | "files" | "images" | "annotations" | "mode" | "updatedAt"
        )
    }) {
        return None;
    }
    let text = fields.get("text")?.as_str()?;
    if text.encode_utf16().count() > 16000 {
        return None;
    }
    let mode = fields
        .get("mode")
        .map(Value::as_str)
        .unwrap_or(Some("chat"))?;
    if !matches!(mode, "chat" | "plan") {
        return None;
    }
    let empty = json!([]);
    let mut arrays = Vec::new();
    for key in ["files", "images", "annotations"] {
        let v = fields.get(key).unwrap_or(&empty);
        v.as_array()?;
        arrays.push(v.clone());
    }
    let updated_at = match fields.get("updatedAt") {
        Some(Value::String(v)) if v.len() <= 128 => Value::String(v.clone()),
        None => Value::Null,
        _ => return None,
    };
    Some(Draft {
        content: json!({"text":text,"files":arrays[0],"images":arrays[1],"annotations":arrays[2],"mode":mode}),
        updated_at,
    })
}

// The caller already holds/authenticates the image and qualifies its complete
// schema. Never open a pathname here. Limits are independent of table totals.
pub(super) fn read(db: &Connection, deadline: Instant) -> Option<Rows> {
    let ddl: String = db
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='code_drafts'",
            [],
            |row| row.get(0),
        )
        .ok()?;
    if ddl != DDL || Instant::now() >= deadline {
        return None;
    }
    let mut statement = db
        .prepare("SELECT draft_key,json FROM code_drafts LIMIT 10001")
        .ok()?;
    let mut cursor = statement.query([]).ok()?;
    let mut rows = Rows::new();
    let mut total = 0usize;
    while let Some(row) = cursor.next().ok()? {
        if rows.len() >= MAX_ROWS || Instant::now() >= deadline {
            return None;
        }
        let (ValueRef::Text(key), ValueRef::Text(bytes)) =
            (row.get_ref(0).ok()?, row.get_ref(1).ok()?)
        else {
            return None;
        };
        total = total.checked_add(key.len())?.checked_add(bytes.len())?;
        if key.is_empty()
            || key.len() > 4096
            || key.contains(&0)
            || bytes.len() > MAX_ROW_BYTES
            || total > MAX_TOTAL_BYTES
        {
            return None;
        }
        let key = std::str::from_utf8(key).ok()?.to_owned();
        if rows.insert(key, draft(bytes)?).is_some() {
            return None;
        }
    }
    (Instant::now() < deadline).then_some(rows)
}

pub(super) const UNAVAILABLE: &str = "Saved Code draft comparison unavailable: all three bounded, supported authoritative draft tables are required. Legacy drafts, unknown fields, malformed rows, size limits or unreadable sides are not treated as equal.";

pub(super) fn compare(
    base: Option<&Rows>,
    original: Option<&Rows>,
    candidate: Option<&Rows>,
) -> String {
    let (Some(base), Some(original), Some(candidate)) = (base, original, candidate) else {
        return UNAVAILABLE.into();
    };
    let keys: BTreeSet<_> = base
        .keys()
        .chain(original.keys())
        .chain(candidate.keys())
        .collect();
    let (mut unchanged, mut left_only, mut right_only, mut same, mut different) = (0, 0, 0, 0, 0);
    let (mut added, mut removed, mut content_conflicts, mut same_row_changes) = (0, 0, 0, 0);
    for key in &keys {
        let (b, l, r) = (base.get(*key), original.get(*key), candidate.get(*key));
        match (l == b, r == b) {
            (true, true) => unchanged += 1,
            (false, true) => left_only += 1,
            (true, false) => right_only += 1,
            (false, false) if l == r => same += 1,
            (false, false) => different += 1,
        }
        if b.is_none() {
            added += 1;
        }
        if b.is_some() && (l.is_none() || r.is_none()) {
            removed += 1;
        }
        if let (Some(b), Some(l), Some(r)) = (b, l, r) {
            if b != l || b != r {
                same_row_changes += 1;
            }
            if l.content != b.content && r.content != b.content && l.content != r.content {
                content_conflicts += 1;
            }
        }
    }
    format!("Saved Code drafts by stable key ({} keys): {unchanged} unchanged on both sides, {left_only} changed only in the original, {right_only} changed only in the candidate, {same} changed identically, {different} changed differently on both sides. {same_row_changes} existing rows retained on all three sides changed durable fields; {content_conflicts} of those have different content edits on both branches. {added} keys were added since the snapshot on either side; {removed} snapshot keys are absent on at least one side. Membership counts overlap the change categories. Compared stored text, ordered files/images/annotations, mode and updatedAt; JSON object field order is ignored. Missing optional arrays/mode use source defaults. Attachment targets and owner references are not verified; no draft content, identifiers, merge or restore advice is exposed.",keys.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    fn load(values: &[(&str, &str)]) -> Rows {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(DDL).unwrap();
        for (key, value) in values {
            db.execute("INSERT INTO code_drafts VALUES(?,?)", [key, value])
                .unwrap();
        }
        read(&db, Instant::now() + Duration::from_secs(2)).unwrap()
    }
    #[test]
    fn equal_totals_find_same_row_branch_edits_without_content_leak() {
        let base = load(&[("PRIVATE-ID", r#"{"text":"PRIVATE-BASE","mode":"chat"}"#)]);
        let left = load(&[("PRIVATE-ID", r#"{"text":"PRIVATE-LEFT","mode":"chat"}"#)]);
        let right = load(&[("PRIVATE-ID", r#"{"text":"PRIVATE-RIGHT","mode":"chat"}"#)]);
        let report = compare(Some(&base), Some(&left), Some(&right));
        assert!(report.contains("1 changed differently on both sides"));
        assert!(report.contains("1 of those have different content edits"));
        assert!(!report.contains("PRIVATE"));
    }
    #[test]
    fn object_order_defaults_and_durable_timestamp_are_distinct() {
        let a = load(&[("k", r#"{"text":"x","files":[{"path":"a","kind":"file"}]}"#)]);
        let b = load(&[(
            "k",
            r#"{"mode":"chat","images":[],"annotations":[],"files":[{"kind":"file","path":"a"}],"text":"x"}"#,
        )]);
        assert!(compare(Some(&a), Some(&b), Some(&a)).contains("1 unchanged on both sides"));
        let c = load(&[(
            "k",
            r#"{"text":"x","files":[{"path":"a","kind":"file"}],"updatedAt":"later"}"#,
        )]);
        assert!(compare(Some(&a), Some(&b), Some(&c)).contains("1 changed only in the candidate"));
        let ordered = draft(br#"{"text":"","files":[{"a":1},{"b":2}]}"#).unwrap();
        let reversed = draft(br#"{"text":"","files":[{"b":2},{"a":1}]}"#).unwrap();
        assert!(ordered.content != reversed.content);
    }
    #[test]
    fn additions_deletions_and_unavailable_are_not_equal() {
        let base = load(&[("a", r#"{"text":"old"}"#)]);
        let left = load(&[]);
        let right = load(&[("a", r#"{"text":"edited"}"#), ("b", r#"{"text":"new"}"#)]);
        let report = compare(Some(&base), Some(&left), Some(&right));
        assert!(report.contains("1 changed differently on both sides"));
        assert!(report.contains("1 keys were added"));
        assert!(report.contains("1 snapshot keys are absent"));
        assert_eq!(compare(None, Some(&left), Some(&right)), UNAVAILABLE);
    }
    #[test]
    fn unknown_fields_types_deadline_and_row_caps_are_unavailable() {
        for value in [
            r#"{"text":"x","future":1}"#,
            r#"{"text":"x","files":null}"#,
            r#"{"text":7}"#,
        ] {
            assert!(draft(value.as_bytes()).is_none());
        }
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(DDL).unwrap();
        assert!(read(&db, Instant::now()).is_none());
        db.execute(
            "INSERT INTO code_drafts VALUES('k',?)",
            [format!("{{\"text\":\"{}\"}}", "a".repeat(MAX_ROW_BYTES))],
        )
        .unwrap();
        assert!(read(&db, Instant::now() + Duration::from_secs(2)).is_none());
    }
    #[test]
    fn identical_edits_and_original_only_changes_are_counted_read_only() {
        let base = load(&[("a", r#"{"text":"old"}"#), ("b", r#"{"text":"old"}"#)]);
        let left = load(&[("a", r#"{"text":"new"}"#), ("b", r#"{"text":"new"}"#)]);
        let right = load(&[("a", r#"{"text":"new"}"#), ("b", r#"{"text":"old"}"#)]);
        let report = compare(Some(&base), Some(&left), Some(&right));
        assert!(report.contains("1 changed only in the original"));
        assert!(report.contains("1 changed identically"));
        let db = Connection::open_in_memory().unwrap();
        assert!(read(&db, Instant::now() + Duration::from_secs(2)).is_none());
        db.execute_batch(DDL).unwrap();
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        let changes = db.total_changes();
        assert!(read(&db, Instant::now() + Duration::from_secs(2))
            .unwrap()
            .is_empty());
        assert_eq!(changes, db.total_changes());
    }
}
