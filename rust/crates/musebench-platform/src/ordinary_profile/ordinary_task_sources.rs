// Load only the section being reviewed, in the same transaction as its owner.
// App mirrors may lag the authoritative draft, inbox and checkpoint tables.
fn detail_draft(
    db: &Connection,
    owner: &Owner<'_>,
    digest: &mut Sha256,
) -> Result<Value, ReadError> {
    use rusqlite::OptionalExtension;
    check_table(
        db,
        "code_drafts",
        "CREATE TABLE code_drafts(draft_key TEXT PRIMARY KEY NOT NULL,json TEXT NOT NULL)",
    )?;
    if owner.project.contains(':') || owner.task.contains(':') {
        return Err(ReadError::Compatibility);
    }
    let key = format!("{}:{}", owner.project, owner.task);
    let raw:Option<Option<String>> = db.query_row(
        "SELECT CASE WHEN octet_length(json)<=1048576 THEN json END FROM code_drafts WHERE draft_key=?1",
        [key], |r|r.get(0)).optional()?;
    match raw {
        None => {
            fingerprint(digest, "absent");
            Ok(Value::Null)
        }
        Some(None) => Err(ReadError::Compatibility),
        Some(Some(text)) => {
            fingerprint(digest, &text);
            let draft: Value = serde_json::from_str(&text).map_err(|_| ReadError::Compatibility)?;
            if !owner.matches_task(&draft) {
                return Err(ReadError::Stale);
            }
            Ok(draft)
        }
    }
}

fn detail_inbox(db: &Connection, task: &str, digest: &mut Sha256) -> Result<Value, ReadError> {
    check_table(db,"activity_inbox","CREATE TABLE activity_inbox(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,source TEXT NOT NULL,source_id TEXT NOT NULL,kind TEXT NOT NULL,at TEXT NOT NULL,read_at TEXT)")?;
    // Apply the same global horizon as the native inbox before narrowing by chat.
    let mut stmt = db.prepare(
        "WITH recent AS MATERIALIZED (
        SELECT rowid AS seq FROM activity_inbox
        WHERE at>=strftime('%Y-%m-%dT%H:%M:%fZ','now','-30 days')
        ORDER BY at DESC,rowid DESC LIMIT 200)
        SELECT CASE WHEN octet_length(e.id)<=128 AND octet_length(e.source)<=64
            AND octet_length(e.kind)<=64 AND octet_length(e.at)<=64
            AND (e.read_at IS NULL OR octet_length(e.read_at)<=64)
            THEN json_object('id',e.id,'taskId',e.task_id,'source',e.source,
                'kind',e.kind,'at',e.at,'readAt',e.read_at) END
        FROM recent r JOIN activity_inbox e ON e.rowid=r.seq WHERE e.task_id=?1
        ORDER BY e.at DESC,r.seq DESC",
    )?;
    let mut rows = stmt.query([task])?;
    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
        let raw: String = row.get(0)?;
        fingerprint(digest, &raw);
        items.push(serde_json::from_str(&raw).map_err(|_| ReadError::Compatibility)?);
    }
    Ok(Value::Array(items))
}

fn detail_checkpoints(
    db: &Connection,
    task: &str,
    digest: &mut Sha256,
    deadline: Instant,
) -> Result<Value, ReadError> {
    check_table(db,"checkpoints","CREATE TABLE checkpoints(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL)")?;
    // A checkpoint can contain a file manifest. Bound the cumulative input before
    // asking SQLite to decode any JSON, then return only validated metadata.
    let size:i64=db.query_row("SELECT coalesce(sum(n),0) FROM (
        SELECT octet_length(json) AS n FROM checkpoints WHERE task_id=?1 ORDER BY rowid DESC LIMIT 1001)",
        [task], |r|r.get(0))?;
    if size > 16 * 1024 * 1024 {
        return Err(ReadError::Compatibility);
    }
    let mut stmt=db.prepare("SELECT CASE WHEN id=json_extract(json,'$.id')
        AND task_id=json_extract(json,'$.taskId') AND revision=json_extract(json,'$.revision')
        AND octet_length(id)<=800 AND octet_length(revision)<=256
        AND coalesce(octet_length(json_extract(json,'$.createdAt')),0)<=128
        THEN json_object('id',id,'taskId',task_id,'revision',revision,'createdAt',json_extract(json,'$.createdAt'),
           'projectId',json_extract(json,'$.projectId'),'root',json_extract(json,'$.root')) END
        FROM checkpoints WHERE task_id=?1 ORDER BY rowid DESC LIMIT 1001")?;
    let mut rows = stmt.query([task])?;
    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
        if Instant::now() >= deadline || items.len() >= 1000 {
            return Err(ReadError::Compatibility);
        }
        let raw: String = row.get(0)?;
        fingerprint(digest, &raw);
        items.push(serde_json::from_str(&raw).map_err(|_| ReadError::Compatibility)?);
    }
    Ok(Value::Array(items))
}

#[cfg(test)]
#[test]
fn saved_detail_sources_bind_durable_rows_without_loading_checkpoint_files() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE code_drafts(draft_key TEXT PRIMARY KEY NOT NULL,json TEXT NOT NULL);
        CREATE TABLE activity_inbox(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,source TEXT NOT NULL,source_id TEXT NOT NULL,kind TEXT NOT NULL,at TEXT NOT NULL,read_at TEXT);
        CREATE TABLE checkpoints(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL);
        INSERT INTO code_drafts VALUES('p:t',json_object('text','draft')),('p:foreign',json_object('text','other'));
        INSERT INTO activity_inbox VALUES('a','t','run','x','run_completed',strftime('%Y-%m-%dT%H:%M:%fZ','now'),NULL),
            ('b','foreign','run','x','run_completed',strftime('%Y-%m-%dT%H:%M:%fZ','now'),NULL),
            ('c','t','run','x','run_completed','2000-01-01T00:00:00.000Z',NULL);
        INSERT INTO checkpoints VALUES('c','t','rev',json_object('taskId','t','id','c','revision','rev','files','private'))").unwrap();
    let owner = Owner {
        project: "p",
        task: "t",
        root: "root",
        session: None,
    };
    let deadline = Instant::now() + std::time::Duration::from_secs(3);
    let collect = || {
        let mut digest = Sha256::new();
        let draft = detail_draft(&db, &owner, &mut digest).unwrap();
        assert_eq!(draft["text"], "draft");
        let events = detail_inbox(&db, "t", &mut digest).unwrap();
        assert_eq!(events.as_array().unwrap().len(), 1);
        assert_eq!(events[0]["id"], "a");
        let checkpoints = detail_checkpoints(&db, "t", &mut digest, deadline).unwrap();
        assert_eq!(checkpoints.as_array().unwrap().len(), 1);
        assert!(checkpoints[0].get("files").is_none());
        digest.finalize()
    };
    let before = collect();
    db.execute("UPDATE activity_inbox SET read_at=at WHERE id='b'", [])
        .unwrap();
    assert_eq!(before, collect());
    db.execute("UPDATE activity_inbox SET read_at=at WHERE id='a'", [])
        .unwrap();
    assert_ne!(before, collect());
    db.execute("UPDATE checkpoints SET revision='changed'", [])
        .unwrap();
    assert!(detail_checkpoints(&db, "t", &mut Sha256::new(), deadline).is_err());
}
