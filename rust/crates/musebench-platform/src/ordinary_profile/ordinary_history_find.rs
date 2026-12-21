use super::*;
use musebench_core::{
    history_find::{excerpt, LiteralQuery},
    ordinary_code_protocol::{
        OrdinaryCodeHistoryFindParams, OrdinaryCodeHistoryFindParamsDirection,
    },
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub(super) enum ReadError {
    Compatibility,
    Stale,
}
impl From<rusqlite::Error> for ReadError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Compatibility
    }
}

pub(super) const HISTORY_DDL: &str = "CREATE TABLE chat_history(seq INTEGER PRIMARY KEY AUTOINCREMENT,task_id TEXT NOT NULL,message_id TEXT NOT NULL,role TEXT NOT NULL,text TEXT NOT NULL,metadata TEXT NOT NULL,UNIQUE(task_id,message_id))";
// Keep corrupt historical rows out of SQLite's result buffer before conversion.
pub(super) const MESSAGE_COLUMNS: &str = "seq,message_id,role,CASE WHEN length(CAST(text AS BLOB))<=4194304 THEN text END,CASE WHEN length(CAST(metadata AS BLOB))<=1048576 THEN metadata END";
// Imported portable rows may carry both projected archive details and
// inline archived files. Keep the original history cap for all other rows.
const IMPORT_MESSAGE_COLUMNS: &str = "seq,message_id,role,CASE WHEN length(CAST(text AS BLOB))<=4194304 THEN text END,
    CASE WHEN length(CAST(metadata AS BLOB))<=1048576 THEN metadata
    WHEN length(CAST(metadata AS BLOB))<=2097152 THEN
        CASE WHEN json_valid(metadata) THEN
            CASE WHEN json_type(metadata,'$.archiveDetails')='object' THEN metadata END
        END
    END";

pub(super) fn check_table(db: &Connection, name: &str, ddl: &str) -> Result<(), ReadError> {
    let actual: Option<String> = db
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name=?",
            [name],
            |r| r.get(0),
        )
        .optional()?;
    if actual.as_deref() == Some(ddl) {
        Ok(())
    } else {
        Err(ReadError::Compatibility)
    }
}

struct Scan<'a> {
    query: LiteralQuery,
    task: &'a str,
    forward: bool,
    remaining_bytes: usize,
    remaining_rows: usize,
    native_excerpt: bool,
    message_revision: Option<String>,
    deadline: Instant,
}

impl Scan<'_> {
    fn row(&mut self, row: &Row<'_>, cursor: Option<usize>, charge: bool) -> Result<Option<Value>, ReadError> {
        if Instant::now() >= self.deadline {
            return Err(ReadError::Compatibility);
        }
        if charge {
            self.remaining_rows = self.remaining_rows.checked_sub(1).ok_or(ReadError::Compatibility)?;
        }
        let text = row
            .get_ref(3)?
            .as_str()
            .map_err(|_| ReadError::Compatibility)?;
        let metadata = row
            .get_ref(4)?
            .as_str()
            .map_err(|_| ReadError::Compatibility)?;
        if charge {
            self.remaining_bytes = self.remaining_bytes.checked_sub(text.len() + metadata.len())
                .ok_or(ReadError::Compatibility)?;
        }
        // Embedded NUL and oversized legacy rows use the original Node SQLite
        // reader, whose conversion of a TEXT column differs from rusqlite.
        if !self.native_excerpt && text.contains('\0') || text.len() > 4 * 1024 * 1024 || metadata.len() > 1024 * 1024 {
            return Err(ReadError::Compatibility);
        }
        let text=if self.native_excerpt{text.split_once('\0').map_or(text,|(s,_)|s)}else{text};
        let Some((offset, length)) = self
            .query
            .find(text, self.forward, cursor)
            .ok_or(ReadError::Stale)?
        else {
            return Ok(None);
        };
        let (start,text,units)=if self.native_excerpt {
            let start=offset.saturating_sub(300);
            let units:Vec<_>=text.encode_utf16().skip(start).take(1200).collect();
            (start,String::from_utf16_lossy(&units),Some(units))
        } else {
            let(start,shown)=excerpt(text,offset).ok_or(ReadError::Compatibility)?;
            (start,shown,None)
        };
        let id: String = row.get(1)?;
        let role: String = row.get(2)?;
        let metadata: Value =
            serde_json::from_str(metadata).map_err(|_| ReadError::Compatibility)?;
        let truncated = match metadata.get("captureTruncated") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(flag)) => *flag,
            _ => return Err(ReadError::Compatibility),
        };
        if !matches!(role.as_str(), "user" | "assistant") {
            return Err(ReadError::Compatibility);
        }
        let mut hit=json!({"messageId":id,"role":role,"offset":offset,"length":length,
            "excerptOffset":start,"excerpt":text,"captureTruncated":truncated});
        if let Some(units)=units{hit["excerptUnits"]=json!(units);}
        if self.native_excerpt {
            // Bind the native jump to the exact row in this search snapshot. A
            // legacy row that cannot be paged is still searchable as an excerpt.
            let mut budget = 5 * 1024 * 1024;
            self.message_revision = stored_message_for_history(row, &mut budget, true)
                .ok()
                .map(|m| m.revision);
        }
        Ok(Some(hit))
    }

    fn range(
        &mut self,
        db: &Connection,
        sequence: Option<i64>,
        wrap: bool,
    ) -> Result<Option<Value>, ReadError> {
        let boundary = match (sequence, self.forward, wrap) {
            (None, _, _) => "",
            (_, true, false) => " AND seq > ?2",
            (_, true, true) => " AND seq < ?2",
            (_, false, false) => " AND seq < ?2",
            (_, false, true) => " AND seq > ?2",
        };
        let order = if self.forward { "ASC" } else { "DESC" };
        let mut sql = db.prepare(&format!("SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=?1 AND role!='system'{boundary} ORDER BY seq {order}"))?;
        let mut rows = if let Some(seq) = sequence {
            sql.query(params![self.task, seq])?
        } else {
            sql.query([self.task])?
        };
        while let Some(row) = rows.next()? {
            if let Some(hit) = self.row(row, None, true)? {
                return Ok(Some(hit));
            }
        }
        Ok(None)
    }
}

fn find(
    db: &Connection,
    input: &OrdinaryCodeHistoryFindParams,
    deadline: Instant,
) -> Result<Value, ReadError> {
    find_with_excerpt(db,input,deadline,false)
}

pub(super) fn find_saved_history(db:&Connection,input:&OrdinaryCodeHistoryFindParams,deadline:Instant)->Result<Value,super::closed_code_composer::ColdComposerError>{
    use super::closed_code_composer::ColdComposerError as Error;
    find_with_excerpt(db,input,deadline,true).map_err(|e|match e{ReadError::Stale=>Error::Stale,ReadError::Compatibility=>Error::Unsupported})
}

fn find_with_excerpt(db:&Connection,input:&OrdinaryCodeHistoryFindParams,deadline:Instant,native_excerpt:bool)->Result<Value,ReadError>{
    find_with_limits(db, input, deadline, native_excerpt, 24 * 1024 * 1024, 25000)
}

fn find_with_limits(db: &Connection, input: &OrdinaryCodeHistoryFindParams, deadline: Instant,
    native_excerpt: bool, remaining_bytes: usize, remaining_rows: usize) -> Result<Value, ReadError> {
    let query = LiteralQuery::new(&input.query).ok_or(ReadError::Compatibility)?;
    let mut scan = Scan {
        query,
        task: &input.task_id,
        forward: matches!(input.direction, OrdinaryCodeHistoryFindParamsDirection::V0),
        remaining_bytes,
        remaining_rows,
        native_excerpt,
        message_revision: None,
        deadline,
    };
    let coverage: Option<String> = db
        .query_row(
            "SELECT coverage FROM history_coverage WHERE task_id=?",
            [&input.task_id],
            |r| r.get(0),
        )
        .optional()?;
    let coverage = coverage.as_deref().unwrap_or("app-received");
    let result = |hit: Option<Value>, wrapped, scan: &Scan<'_>| {
        let mut result = json!({"hit":hit,"coverage":coverage,"wrapped":wrapped});
        // This local field is outside the original hit. The public MSP wire
        // projection emits only hit, coverage and wrapped.
        if let Some(revision) = &scan.message_revision {
            result["messageRevision"] = json!(revision);
        }
        result
    };
    let mut sequence = None;
    let mut cursor_wrap = None;
    if let Some(cursor) = &input.cursor {
        let mut lookup = db.prepare(&format!("SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=? AND message_id=? AND role!='system'"))?;
        let mut rows = lookup.query(params![input.task_id, cursor.message_id])?;
        let row = rows.next()?.ok_or(ReadError::Stale)?;
        sequence = Some(row.get::<_, i64>(0)?);
        if let Some(hit) = scan.row(
            row,
            Some(usize::try_from(cursor.offset).map_err(|_| ReadError::Stale)?),
            true,
        )? {
            return Ok(result(Some(hit), false, &scan));
        }
        // This row was already charged. Save the wrap candidate while its
        // snapshot is available, rather than charging the same bytes twice.
        cursor_wrap = scan.row(row, None, false)?;
    }
    let next = scan.range(db, sequence, false)?;
    if next.is_some() || sequence.is_none() {
        return Ok(result(next, false, &scan));
    }
    let wrapped = scan.range(db, sequence, true)?.or(cursor_wrap);
    let has_hit = wrapped.is_some();
    Ok(result(wrapped, has_hit, &scan))
}

impl OrdinarySourceRoots {
    pub(crate) fn find_history(
        &self,
        input: &OrdinaryCodeHistoryFindParams,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        self.read_history_snapshot(deadline, |db| {
            check_table(db, "tasks", "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            check_table(db, "history_coverage","CREATE TABLE history_coverage(task_id TEXT PRIMARY KEY,coverage TEXT NOT NULL)")?;
            let belongs: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=? AND json_extract(json,'$.projectId')=?)",
                params![input.task_id,input.project_id], |r| r.get(0))?;
            if !belongs { return Err(ReadError::Stale); }
            find(db, input, deadline)
        })
    }

    fn read_history_snapshot(
        &self,
        deadline: Instant,
        read: impl FnOnce(&Connection) -> Result<Value, ReadError>,
    ) -> Result<Option<Value>, ProfileError> {
        self.read_controller_snapshot(deadline,|db|{
            check_table(db,"chat_history",HISTORY_DDL)?;
            read(db)
        })
    }

    fn read_controller_snapshot<T>(
        &self,
        deadline: Instant,
        read: impl FnOnce(&Connection) -> Result<T, ReadError>,
    ) -> Result<Option<T>, ProfileError> {
        let _reader = self.handles.database_access.read(deadline)?;
        self.revalidate()?;
        let directory = &self.handles.directories[0].file;
        let mut files = Vec::new();
        // The existing controller owns this live WAL connection. Deny replacement
        // while allowing the original SQLite writer to use its existing handles.
        for name in [
            "musebench.sqlite",
            "musebench.sqlite-wal",
            "musebench.sqlite-shm",
        ] {
            let file = match open_relative(directory, name, false, true) {
                Ok(file) => file,
                Err(ProfileError::MissingEntry) => return Ok(None),
                Err(error) => return Err(error),
            };
            let id = file_identity(&file)?;
            check_regular(&file, id)?;
            files.push((name, file, id));
        }
        let path = normalized_path(&files[0].1, 0)?;
        let mut db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|_| ProfileError::IdentityChanged)?;
        db.busy_timeout(Duration::from_millis(250))
            .map_err(|_| ProfileError::IdentityChanged)?;
        db.progress_handler(2000, Some(move || Instant::now() >= deadline)).map_err(|_| ProfileError::IdentityChanged)?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; BEGIN")
            .map_err(|_| ProfileError::IdentityChanged)?;
        let result = read(&db);
        db.close().map_err(|_| ProfileError::IdentityChanged)?;
        for (name, file, id) in &files {
            check_regular(file, *id)?;
            check_regular(&open_relative(directory, name, false, true)?, *id)?;
        }
        self.revalidate()?;
        match result {
            Ok(value) => Ok(Some(value)),
            Err(ReadError::Compatibility) => Ok(None),
            Err(ReadError::Stale) => Err(ProfileError::IdentityChanged),
        }
    }
}


#[cfg(test)]
#[test]
fn history_wrap_counts_cursor_row_once_within_byte_and_row_budgets() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(HISTORY_DDL).unwrap();
    db.execute_batch("CREATE TABLE history_coverage(task_id TEXT PRIMARY KEY,coverage TEXT NOT NULL)").unwrap();
    for (id, text) in [("one", "hit......."), ("two", ".........."), ("three", "..........")] {
        db.execute("INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES('t',?1,'user',?2,'{}')", params![id, text]).unwrap();
    }
    for direction in ["next", "previous"] {
        let input: OrdinaryCodeHistoryFindParams = serde_json::from_value(json!({
            "projectId":"p", "taskId":"t", "query":"hit", "direction":direction,
            "cursor":{"messageId":"one", "offset":0}
        })).unwrap();
        let result = find_with_limits(&db, &input, Instant::now() + Duration::from_secs(2), false, 36, 3).unwrap();
        assert_eq!(result["hit"]["messageId"], "one");
        assert_eq!(result["wrapped"], true);
    }
}
