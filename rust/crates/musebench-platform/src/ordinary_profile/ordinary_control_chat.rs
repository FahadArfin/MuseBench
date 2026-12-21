include!("ordinary_control_status.rs");

// Read the selected original chat through its retained profile and SQLite snapshot.
// Only the explicitly shared message fields leave this boundary.
impl OrdinarySourceRoots {
    pub(super) fn control_chat_page(
        &self,
        project: &str,
        request: &super::ordinary_control_relay::ControlChatRequest,
        deadline: Instant,
    ) -> Result<Option<String>, ProfileError> {
        use serde_json::value::{to_raw_value, RawValue};
        use std::collections::BTreeMap;

        self.read_bootstrap_project_db(project, deadline, |db| {
            let sidebar = persisted_sidebar(db, deadline)?;
            let task = &request.task_id;
            if sidebar["active"]["projectId"].as_str() != Some(project) || sidebar["active"]["taskId"].as_str() != Some(task) {
                return Err(ReadError::Stale);
            }
            check_table(db, "chat_history", HISTORY_DDL)?;
            let total: i64 = db.query_row("SELECT count(*) FROM chat_history WHERE task_id=?", [task], |r|r.get(0))?;
            let end = match request.before.as_deref() {
                Some(id) => db.query_row("SELECT seq FROM chat_history WHERE task_id=? AND message_id=?", params![task,id], |r|r.get(0)).optional()?.ok_or(ReadError::Stale)?,
                None => 9_007_199_254_740_991i64,
            };
            let mut stmt = db.prepare(&format!("SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=? AND seq<? ORDER BY seq DESC LIMIT ?"))?;
            let mut rows = stmt.query(params![task,end,u32::from(request.limit)+1])?;
            let mut messages: Vec<BTreeMap<&str,Box<RawValue>>> = Vec::new();
            let mut first = None;
            let mut before = None;
            while let Some(row) = rows.next()? {
                if Instant::now() >= deadline { return Err(ReadError::Stale); }
                if messages.len() == usize::from(request.limit) { before = first; break; }
                let id: String = row.get(1)?;
                let role: String = row.get(2)?;
                let text = row.get_ref(3)?.as_str().map_err(|_| ReadError::Compatibility)?;
                let metadata: Value = serde_json::from_str(row.get_ref(4)?.as_str().map_err(|_|ReadError::Compatibility)?).map_err(|_|ReadError::Compatibility)?;
                if metadata["id"] != id || metadata["role"] != role || !matches!(role.as_str(),"user"|"assistant"|"system") {
                    return Err(ReadError::Compatibility);
                }
                let mut record = BTreeMap::new();
                record.insert("id", to_raw_value(&id).map_err(|_|ReadError::Compatibility)?);
                record.insert("role", to_raw_value(&role).map_err(|_|ReadError::Compatibility)?);
                if let Some(at) = metadata.get("at") {
                    if !at.is_null() && at.as_str().is_none_or(|s| s.len() > 1024) { return Err(ReadError::Compatibility); }
                    record.insert("at",to_raw_value(at).map_err(|_|ReadError::Compatibility)?);
                }
                let (wire,truncated) = control_chat_excerpt(text).ok_or(ReadError::Compatibility)?;
                record.insert("text",wire);
                record.insert("truncated",to_raw_value(&truncated).map_err(|_|ReadError::Compatibility)?);
                first=Some(id);
                messages.push(record);
            }
            messages.reverse();
            #[derive(serde::Serialize)]
            #[serde(rename_all="camelCase")]
            struct Page<'a> {
                task_id: &'a str,
                before: Option<String>,
                total: i64,
                messages: Vec<BTreeMap<&'static str,Box<RawValue>>>,
            }
            serde_json::to_string(&Page{task_id:task,before,total,messages}).map_err(|_|ReadError::Compatibility)
        })
    }
}

fn control_chat_excerpt(text: &str) -> Option<(Box<serde_json::value::RawValue>, bool)> {
    use std::fmt::Write;
    // The original Node SQLite text reader stops at an embedded NUL.
    let original_text = text.split_once('\0').map_or(text, |(prefix, _)| prefix);
    let mut units = original_text
        .encode_utf16()
        .map(|u| if u < 32 || u == 127 { 32 } else { u });
    let mut prefix: Vec<u16> = units.by_ref().take(3000).collect();
    let truncated = units.next().is_some();
    // A JavaScript slice may end between the two halves of an emoji.
    let trailing = prefix
        .last()
        .copied()
        .filter(|u| (0xd800..=0xdbff).contains(u));
    if trailing.is_some() {
        prefix.pop();
    }
    let mut encoded = serde_json::to_string(&String::from_utf16(&prefix).ok()?).ok()?;
    if let Some(last) = trailing {
        encoded.pop();
        write!(encoded, "\\u{last:04x}\"").ok()?;
    }
    Some((
        serde_json::value::RawValue::from_string(encoded).ok()?,
        truncated,
    ))
}
