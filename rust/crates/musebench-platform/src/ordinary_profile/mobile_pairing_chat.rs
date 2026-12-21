use super::*;
use crate::ordinary_profile::native::ordinary_history_find::{
    HISTORY_DDL, MESSAGE_COLUMNS, ReadError, check_table, mobile_code_state::inventory,
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::json;

const PAGE_ROWS: usize = 30;
const CURSOR_PREFIX: &str = "mbch1_";

// Keep the original message IDs, including runtime: and input: IDs. Android's
// URL validator only accepts a short ASCII token in the separate before field.
fn cursor(task: &str, seq: i64, id: &str) -> String {
    if companion_id(id) && !id.starts_with(CURSOR_PREFIX) {
        return id.to_owned();
    }
    let digest = Sha256::new()
        .chain_update(seq.to_be_bytes())
        .chain_update(task.as_bytes())
        .chain_update([0])
        .chain_update(id.as_bytes())
        .finalize();
    format!("{CURSOR_PREFIX}{seq}_{digest:x}")
}

fn boundary(db: &Connection, task: &str, before: Option<&str>) -> Result<i64, ReadError> {
    let Some(before) = before else {
        return Ok(9_007_199_254_740_991); // Number.MAX_SAFE_INTEGER in chat-history.mjs
    };
    let Some(token) = before.strip_prefix(CURSOR_PREFIX) else {
        return db
            .query_row(
                "SELECT seq FROM chat_history WHERE task_id=? AND message_id=?",
                params![task, before],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(ReadError::Stale);
    };
    let seq: i64 = token
        .split_once('_')
        .and_then(|(n, _)| n.parse().ok())
        .ok_or(ReadError::Stale)?;
    let id: String = db
        .query_row(
            "SELECT message_id FROM chat_history WHERE task_id=? AND seq=?
             AND length(CAST(message_id AS BLOB)) BETWEEN 1 AND 800",
            params![task, seq],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(ReadError::Stale)?;
    if cursor(task, seq, &id) != before {
        return Err(ReadError::Stale);
    }
    Ok(seq)
}

fn excerpt(body: &str) -> (String, bool) {
    // Node SQLite stops at NUL. The history store supplies 12,000 UTF-16
    // units, then the mobile service removes controls and takes up to 8,000.
    // Its truncation flag describes the original length before cleaning.
    let mut visible = Vec::new();
    let mut length = 0;
    for unit in body.encode_utf16().take_while(|&u| u != 0).take(12_000) {
        length += 1;
        if visible.len() < 8_000 && matches!(unit, 9 | 10 | 13 | 32..) {
            visible.push(unit);
        }
    }
    (String::from_utf16_lossy(&visible), length > 8_000)
}

fn message(row: &Row<'_>, id: &str) -> Result<Option<Value>, ReadError> {
    let field = |index| row.get_ref(index)?.as_str().map_err(|_| ReadError::Compatibility);
    let role = field(2)?;
    if !matches!(role, "user" | "assistant" | "system") {
        return Ok(None);
    }
    let metadata: Value = serde_json::from_str(field(4)?).map_err(|_| ReadError::Compatibility)?;
    if metadata["id"] != id || metadata["role"] != role {
        return Err(ReadError::Compatibility);
    }
    let (text, truncated) = excerpt(field(3)?);
    let mut item = json!({"id":id, "role":role, "text":text, "truncated":truncated});
    if let Some(at) = metadata.get("at") {
        if !at.is_null() && at.as_str().is_none_or(|s| s.len() > 1024) {
            return Err(ReadError::Compatibility);
        }
        item["at"] = at.clone();
    }
    Ok(Some(item))
}

pub(super) fn read(
    profile: Arc<OrdinaryProfile>,
    task: &str,
    before: Option<&str>,
    deadline: Instant,
) -> Result<Value, MobileDevicesError> {
    if !companion_id(task) || before.is_some_and(|id| !companion_id(id)) {
        return Err(MobileDevicesError::Invalid);
    }
    let roots = OrdinarySourceRoots::prepare(profile).map_err(|_| MobileDevicesError::Unavailable)?;
    roots
        .read_bootstrap_task_db(task, deadline, |db| {
            // Use the same nonarchived Muse list as /v1/state, in the same
            // SQLite snapshot as the cursor, total and history rows.
            let state = inventory(db, deadline)?;
            let chat = state["chats"]
                .as_array()
                .and_then(|chats| chats.iter().find(|c| c["id"] == task))
                .ok_or(ReadError::Stale)?;
            check_table(db, "chat_history", HISTORY_DDL)?;
            let end = boundary(db, task, before)?;
            let total: i64 = db.query_row(
                "SELECT count(*) FROM chat_history WHERE task_id=?",
                [task],
                |row| row.get(0),
            )?;
            let mut statement = db.prepare(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM chat_history
                 WHERE task_id=? AND seq<? ORDER BY seq DESC LIMIT ?"
            ))?;
            let mut rows = statement.query(params![task, end, (PAGE_ROWS + 1) as i64])?;
            let mut messages = Vec::with_capacity(PAGE_ROWS);
            let mut next = None;
            // The page boundary counts stored rows, including skipped roles.
            for index in 1..=PAGE_ROWS {
                let Some(row) = rows.next()? else { break };
                if Instant::now() >= deadline {
                    return Err(ReadError::Stale);
                }
                let id = row.get_ref(1)?.as_str().map_err(|_| ReadError::Compatibility)?;
                if id.is_empty() || id.len() > 800 || id.contains('\0') {
                    return Err(ReadError::Compatibility);
                }
                if let Some(item) = message(row, id)? {
                    messages.push(item);
                }
                if index == PAGE_ROWS {
                    let anchor = cursor(task, row.get(0)?, id);
                    if rows.next()?.is_some() {
                        next = Some(anchor);
                    }
                }
            }
            messages.reverse();
            Ok(json!({
                "taskId":task, "projectId":chat["projectId"], "title":chat["title"], "before":next, "total":total,
                "messages":messages, "selected":state["selectedTaskId"] == task, "status":"idle"
            }))
        })
        .map_err(|_| MobileDevicesError::Unavailable)?
        .filter(|_| Instant::now() < deadline)
        .ok_or(MobileDevicesError::Unavailable)
}
