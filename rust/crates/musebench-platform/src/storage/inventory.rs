//! Bounded internal SQL generated only from the closed table enum and inspected schema.
use super::lease::{Result, StorageError};
use base64::{engine::general_purpose::STANDARD, Engine};
use musebench_core::storage::{
    ControllerTable, SchemaInventory, SchemaObject, SqlRow, SqlValue, StoreId, TableCount,
    MAX_RESPONSE_BYTES,
};
use rusqlite::{types::ValueRef, Connection};
use sha2::{Digest, Sha256};

pub(super) fn sql<T>(value: rusqlite::Result<T>) -> Result<T> {
    value.map_err(|e| match e {
        rusqlite::Error::SqliteFailure(e, _)
            if matches!(
                e.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            ) =>
        {
            StorageError("BUSY")
        }
        _ => StorageError("CORRUPT"),
    })
}
pub(super) fn name(table: ControllerTable) -> String {
    serde_json::to_value(table)
        .expect("closed enum")
        .as_str()
        .expect("string enum")
        .into()
}
fn allowed(name: &str) -> bool {
    serde_json::from_value::<ControllerTable>(serde_json::Value::String(name.into())).is_ok()
}
fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}
// Exact definitions from the original controller factories. Existing-store
// qualification and new-store initialization share this source of truth.
pub(crate) const SUPPORTED_DDL: &[&str] = &[
    "CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL)",
    "CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)",
    "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)",
    "CREATE TABLE baselines(task_id TEXT PRIMARY KEY,revision TEXT NOT NULL,json TEXT NOT NULL)",
    "CREATE TABLE checkpoints(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL)",
    "CREATE TABLE restore_operations(id TEXT PRIMARY KEY, task_id TEXT NOT NULL, json TEXT NOT NULL)",
    "CREATE TABLE code_drafts(draft_key TEXT PRIMARY KEY NOT NULL,json TEXT NOT NULL)",
    "CREATE TABLE history_coverage(task_id TEXT PRIMARY KEY,coverage TEXT NOT NULL)",
    "CREATE TABLE chat_history(seq INTEGER PRIMARY KEY AUTOINCREMENT,task_id TEXT NOT NULL,message_id TEXT NOT NULL,role TEXT NOT NULL,text TEXT NOT NULL,metadata TEXT NOT NULL,UNIQUE(task_id,message_id))",
    "CREATE INDEX history_task_sequence ON chat_history(task_id,seq)",
    "CREATE TABLE history_terms(task_id TEXT NOT NULL,term TEXT NOT NULL,message_id TEXT NOT NULL,PRIMARY KEY(task_id,term,message_id))",
    "CREATE INDEX history_message_terms ON history_terms(task_id,message_id)",
    "CREATE TABLE history_images(task_id TEXT NOT NULL,message_id TEXT NOT NULL,image_id TEXT NOT NULL,PRIMARY KEY(task_id,message_id,image_id))",
    "CREATE INDEX history_image_owner ON history_images(task_id,image_id)",
    "CREATE TRIGGER history_images_delete AFTER DELETE ON chat_history BEGIN DELETE FROM history_images WHERE task_id=old.task_id AND message_id=old.message_id; END",
    "CREATE TRIGGER history_delete AFTER DELETE ON chat_history BEGIN DELETE FROM history_terms WHERE task_id=old.task_id AND message_id=old.message_id; END",
    "CREATE TABLE saved_prompts(id TEXT PRIMARY KEY,owner_key TEXT NOT NULL,json TEXT NOT NULL)",
    "CREATE INDEX saved_prompts_owner ON saved_prompts(owner_key)",
    "CREATE TABLE captured_outputs(seq INTEGER PRIMARY KEY AUTOINCREMENT,task_id TEXT NOT NULL,id TEXT NOT NULL,label TEXT NOT NULL,body TEXT NOT NULL DEFAULT '',received INTEGER NOT NULL DEFAULT 0,capture_truncated INTEGER NOT NULL DEFAULT 0,source_truncated INTEGER NOT NULL DEFAULT 0,status TEXT NOT NULL,UNIQUE(task_id,id))",
    "CREATE TABLE execution_receipts(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,json TEXT NOT NULL)",
    "CREATE INDEX execution_receipts_task ON execution_receipts(task_id)",
    "CREATE TABLE activity_inbox(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,source TEXT NOT NULL,source_id TEXT NOT NULL,kind TEXT NOT NULL,at TEXT NOT NULL,read_at TEXT)",
    "CREATE INDEX activity_inbox_task ON activity_inbox(task_id)",
    "CREATE TABLE analytics_chats(task_id TEXT PRIMARY KEY,title TEXT NOT NULL)",
    "CREATE TABLE analytics_events(task_id TEXT NOT NULL,event_id TEXT NOT NULL,kind TEXT NOT NULL,at TEXT NOT NULL,label TEXT NOT NULL,PRIMARY KEY(task_id,event_id,kind))",
    "CREATE INDEX analytics_time ON analytics_events(at)",
    "CREATE TABLE run_changes(task_id TEXT NOT NULL,run_id TEXT NOT NULL,json TEXT NOT NULL,PRIMARY KEY(task_id,run_id))",
    "CREATE TABLE imported_chats(id TEXT PRIMARY KEY,fingerprint TEXT NOT NULL UNIQUE,title TEXT NOT NULL,provenance TEXT NOT NULL,created_at TEXT NOT NULL)",
    "CREATE TABLE code_schedules(id TEXT PRIMARY KEY,json TEXT NOT NULL)",
    "CREATE TABLE sqlite_sequence(name,seq)",
];
fn supported(object: &SchemaObject) -> bool {
    match object.sql.as_deref() {
        Some(ddl) => SUPPORTED_DDL.contains(&ddl),
        None => {
            object.object_type == "index"
                && allowed(&object.table_name)
                && object
                    .name
                    .starts_with(&format!("sqlite_autoindex_{}_", object.table_name))
        }
    }
}
pub(super) fn inventory(db: &Connection) -> Result<SchemaInventory> {
    let mut statement =
        sql(db.prepare("SELECT type,name,tbl_name,sql FROM sqlite_schema ORDER BY name"))?;
    let mut rows = sql(statement.query([]))?;
    let mut objects = Vec::new();
    while let Some(row) = sql(rows.next())? {
        objects.push(SchemaObject {
            object_type: sql(row.get(0))?,
            name: sql(row.get(1))?,
            table_name: sql(row.get(2))?,
            sql: sql(row.get(3))?,
        });
        if objects.len() > 4096 {
            return Err(StorageError("INVALID"));
        }
    }
    let encoded = serde_json::to_vec(&objects).map_err(|_| StorageError("INVALID"))?;
    if encoded.len() > MAX_RESPONSE_BYTES {
        return Err(StorageError("INVALID"));
    }
    let mut unsupported_objects = Vec::new();
    let mut tables = Vec::new();
    for object in &objects {
        let virtual_table = object
            .sql
            .as_ref()
            .is_some_and(|s| s.to_ascii_uppercase().starts_with("CREATE VIRTUAL TABLE"));
        if (!allowed(&object.table_name) && object.table_name != "sqlite_sequence")
            || virtual_table
            || !matches!(object.object_type.as_str(), "table" | "index" | "trigger")
            || !supported(object)
        {
            unsupported_objects.push(object.name.clone());
        }
        if object.object_type == "table" && !virtual_table {
            let count: i64 = sql(db.query_row(
                &format!("SELECT count(*) FROM {}", quote(&object.name)),
                [],
                |r| r.get(0),
            ))?;
            tables.push(TableCount {
                name: object.name.clone(),
                row_count: count.to_string(),
            });
        }
    }
    let result = SchemaInventory {
        schema_version: 1,
        store_id: StoreId::Controller,
        sqlite_version: rusqlite::version().into(),
        journal_mode: sql(db.query_row("PRAGMA journal_mode", [], |r| r.get(0)))?,
        user_version: sql(db.query_row("PRAGMA user_version", [], |r| r.get(0)))?,
        ddl_fingerprint: format!("{:x}", Sha256::digest(&encoded)),
        objects,
        tables,
        unsupported_objects,
    };
    if serde_json::to_vec(&result)
        .map_err(|_| StorageError("INVALID"))?
        .len()
        > MAX_RESPONSE_BYTES
    {
        return Err(StorageError("INVALID"));
    }
    Ok(result)
}
/// Writer support is stronger than a caller-provided fingerprint: the only mutated
/// table has the exact retained Node definition, with no extra executable objects.
pub(super) fn require_writer(inventory: &SchemaInventory, expected: &str) -> Result<()> {
    if expected != inventory.ddl_fingerprint {
        return Err(StorageError("CONFLICT"));
    }
    if !inventory.unsupported_objects.is_empty() {
        return Err(StorageError("UNSUPPORTED"));
    }
    let objects: Vec<_> = inventory
        .objects
        .iter()
        .filter(|o| o.table_name == "code_drafts")
        .collect();
    if objects.len()!=2 || !objects.iter().any(|o|o.object_type=="table"&&o.name=="code_drafts"&&o.sql.as_deref()==Some("CREATE TABLE code_drafts(draft_key TEXT PRIMARY KEY NOT NULL,json TEXT NOT NULL)")) || !objects.iter().any(|o|o.object_type=="index"&&o.name=="sqlite_autoindex_code_drafts_1"&&o.sql.is_none()) {
        return Err(StorageError("UNSUPPORTED"));
    }
    Ok(())
}
fn cell(value: ValueRef<'_>) -> Result<SqlValue> {
    Ok(match value {
        ValueRef::Null => SqlValue::Null,
        ValueRef::Integer(value) => SqlValue::Integer {
            value: value.to_string(),
        },
        ValueRef::Real(value) if value.is_finite() => SqlValue::Real { value },
        ValueRef::Text(bytes) => SqlValue::Text {
            value: std::str::from_utf8(bytes)
                .map_err(|_| StorageError("CORRUPT"))?
                .into(),
        },
        ValueRef::Blob(bytes) => SqlValue::Blob {
            value: STANDARD.encode(bytes),
        },
        _ => return Err(StorageError("INVALID")),
    })
}
pub(super) fn page(
    db: &Connection,
    table: ControllerTable,
    offset: i64,
    limit: u16,
) -> Result<(Vec<SqlRow>, bool)> {
    let table = name(table);
    let info = inventory(db)?;
    if !info.objects.iter().any(|o| {
        o.object_type == "table"
            && o.name == table
            && !o
                .sql
                .as_ref()
                .is_some_and(|s| s.to_ascii_uppercase().starts_with("CREATE VIRTUAL TABLE"))
    }) {
        return Err(StorageError("UNSUPPORTED"));
    }
    let mut statement = sql(db.prepare(&format!("PRAGMA table_xinfo({})", quote(&table))))?;
    let columns = sql(statement.query_map([], |r| {
        Ok((
            r.get::<_, String>(1)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
        ))
    }))?
    .collect::<rusqlite::Result<Vec<_>>>();
    let columns: Vec<_> = sql(columns)?.into_iter().filter(|c| c.2 != 1).collect();
    if columns.is_empty() || columns.len() > 512 {
        return Err(StorageError("UNSUPPORTED"));
    }
    let mut list = sql(db.prepare("PRAGMA table_list"))?;
    let without_rowid = sql(list.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(4)?,
        ))
    }))?
    .collect::<rusqlite::Result<Vec<_>>>();
    let without_rowid = sql(without_rowid)?
        .iter()
        .any(|(schema, name, wr)| schema == "main" && name == &table && *wr == 1);
    let (rowid, order) = if without_rowid {
        let mut pk: Vec<_> = columns.iter().filter(|c| c.1 > 0).collect();
        pk.sort_by_key(|c| c.1);
        if pk.is_empty() {
            return Err(StorageError("UNSUPPORTED"));
        }
        (
            "NULL".into(),
            pk.iter().map(|c| quote(&c.0)).collect::<Vec<_>>().join(","),
        )
    } else {
        let id = ["_rowid_", "rowid", "oid"]
            .into_iter()
            .find(|id| !columns.iter().any(|c| c.0.eq_ignore_ascii_case(id)))
            .ok_or(StorageError("UNSUPPORTED"))?;
        (quote(id), quote(id))
    };
    let size = columns
        .iter()
        .map(|c| format!("coalesce(length(CAST({} AS BLOB)),0)", quote(&c.0)))
        .collect::<Vec<_>>()
        .join("+");
    let oversized = format!("({size})>{MAX_RESPONSE_BYTES}");
    let projection = columns
        .iter()
        .map(|c| format!("CASE WHEN {oversized} THEN NULL ELSE {} END", quote(&c.0)))
        .collect::<Vec<_>>()
        .join(",");
    let query = format!(
        "SELECT {rowid},{oversized},{projection} FROM {} ORDER BY {order} LIMIT ? OFFSET ?",
        quote(&table)
    );
    let mut statement = sql(db.prepare(&query))?;
    let mut query = sql(statement.query(rusqlite::params![i64::from(limit) + 1, offset]))?;
    let mut rows = Vec::new();
    let mut more = false;
    let mut bytes = 128;
    while let Some(row) = sql(query.next())? {
        if rows.len() == usize::from(limit) {
            more = true;
            break;
        }
        if sql(row.get::<_, i64>(1))? != 0 {
            return Err(StorageError("INVALID"));
        }
        let values = (0..columns.len())
            .map(|i| cell(sql(row.get_ref(i + 2))?))
            .collect::<Result<Vec<_>>>()?;
        let row = SqlRow {
            rowid: sql(row.get::<_, Option<i64>>(0))?.map(|id| id.to_string()),
            values,
        };
        let length = serde_json::to_vec(&row)
            .map_err(|_| StorageError("INVALID"))?
            .len()
            + 1;
        if length + 128 > MAX_RESPONSE_BYTES {
            return Err(StorageError("INVALID"));
        }
        if bytes + length > MAX_RESPONSE_BYTES {
            more = true;
            break;
        }
        bytes += length;
        rows.push(row);
    }
    Ok((rows, more))
}
/// Exact source DDL qualification for immutable profile copies. This grants no write authority.
pub(super) fn qualify_snapshot(db: &Connection, store: StoreId) -> Result<bool> {
    if store != StoreId::SpacesHub {
        let info = inventory(db)?;
        return Ok(info.unsupported_objects.is_empty()
            && ["app", "projects", "tasks", "baselines", "checkpoints"]
                .iter()
                .all(|name| info.tables.iter().any(|table| table.name == *name)));
    }
    const DDL: &[&str] = &[
        "CREATE TABLE spaces(id TEXT PRIMARY KEY,name TEXT NOT NULL,description TEXT NOT NULL,created_at TEXT NOT NULL)",
        "CREATE TABLE members(id TEXT PRIMARY KEY,space_id TEXT NOT NULL REFERENCES spaces(id),name TEXT NOT NULL,role TEXT NOT NULL CHECK(role IN ('owner','editor','commenter','viewer')),token_hash TEXT NOT NULL UNIQUE,joined_at TEXT NOT NULL,revoked_at TEXT)",
        "CREATE INDEX members_space ON members(space_id)",
        "CREATE TABLE invites(id TEXT PRIMARY KEY,space_id TEXT NOT NULL REFERENCES spaces(id),role TEXT NOT NULL CHECK(role IN ('editor','commenter','viewer')),secret_hash TEXT NOT NULL UNIQUE,expires_at TEXT NOT NULL,created_at TEXT NOT NULL,used_at TEXT,revoked_at TEXT)",
        "CREATE INDEX invites_space ON invites(space_id)",
        "CREATE TABLE owner_setups(space_id TEXT PRIMARY KEY REFERENCES spaces(id),member_id TEXT NOT NULL UNIQUE REFERENCES members(id),secret_hash TEXT NOT NULL UNIQUE,expires_at TEXT NOT NULL,used_at TEXT)",
        "CREATE TABLE pages(id TEXT PRIMARY KEY,space_id TEXT NOT NULL REFERENCES spaces(id),title TEXT NOT NULL,type TEXT NOT NULL CHECK(type IN ('note','artifact')),body TEXT,artifact TEXT,revision INTEGER NOT NULL,updated_at TEXT NOT NULL,updated_by TEXT NOT NULL REFERENCES members(id))",
        "CREATE INDEX pages_space ON pages(space_id)",
        "CREATE TABLE revisions(page_id TEXT NOT NULL REFERENCES pages(id),revision INTEGER NOT NULL,title TEXT NOT NULL,type TEXT NOT NULL,body TEXT,artifact TEXT,by TEXT NOT NULL REFERENCES members(id),at TEXT NOT NULL,PRIMARY KEY(page_id,revision))",
        "CREATE TABLE comments(id TEXT PRIMARY KEY,page_id TEXT NOT NULL REFERENCES pages(id),text TEXT NOT NULL,by TEXT NOT NULL REFERENCES members(id),created_at TEXT NOT NULL,resolved INTEGER NOT NULL DEFAULT 0)",
        "CREATE INDEX comments_page ON comments(page_id)",
    ];
    let mut statement =
        sql(db.prepare("SELECT type,name,tbl_name,sql FROM sqlite_schema ORDER BY name"))?;
    let objects = sql(statement.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    }))?;
    let mut found = std::collections::HashSet::new();
    for row in objects {
        let (kind, name, table, ddl) = sql(row)?;
        match ddl {
            Some(ddl) if DDL.contains(&ddl.as_str()) => {
                found.insert(ddl);
            }
            None if kind == "index"
                && [
                    "spaces",
                    "members",
                    "invites",
                    "owner_setups",
                    "pages",
                    "revisions",
                    "comments",
                ]
                .contains(&table.as_str())
                && name.starts_with(&format!("sqlite_autoindex_{table}_")) => {}
            _ => return Ok(false),
        }
    }
    Ok(found.len() == DDL.len())
}
