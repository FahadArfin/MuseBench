// SQLite replay for an explicitly authorized, retained Sites controller file.
// The caller owns the disposable copy (or separately reviewed live checkpoint)
// and keeps its directory and main-file identity pinned across every call.
use super::*;
use rusqlite::{config::DbConfig, types::ValueRef, Connection, OpenFlags, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::OpenOptions,
    io::{Read, Seek, SeekFrom},
    os::windows::fs::OpenOptionsExt,
    time::{Duration, Instant},
};

const LIMIT: u64 = 128 * 1024 * 1024;
const ROW_LIMIT: usize = 8 * 1024 * 1024;
const BAD: ProfileError = ProfileError::IdentityChanged;

fn sql<T>(result: rusqlite::Result<T>) -> Result<T, ProfileError> {
    result.map_err(|_| BAD)
}
fn require(condition: bool) -> Result<(), ProfileError> {
    if condition { Ok(()) } else { Err(BAD) }
}
fn check(deadline: Instant) -> Result<(), ProfileError> {
    require(Instant::now() < deadline)
}
fn regular_file(path: &Path) -> Result<File, ProfileError> {
    let file = OpenOptions::new().read(true).share_mode(7)
        .custom_flags(0x00200000).open(path).map_err(|_|BAD)?;
    check_regular(&file, file_identity(&file)?)?;
    Ok(file)
}
// Runs on the recovery worker against pinned, size-limited regular files.
// Check cancellation by deadline between reads. A synchronous Windows file
// operation can still stall in the OS; this is not an interruptible I/O bound.
fn read_exact(file: &mut File, offset: u64, bytes: &mut [u8], deadline: Instant) -> Result<(), ProfileError> {
    check(deadline)?;
    file.seek(SeekFrom::Start(offset)).and_then(|_|file.read_exact(bytes)).map_err(|_|BAD)?;
    check(deadline)
}
fn be(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[..4].try_into().expect("fixed SQLite word"))
}
fn checksum(bytes: &[u8], big: bool, mut pair: [u32; 2]) -> [u32; 2] {
    for words in bytes.chunks_exact(8) {
        let read = |word: &[u8]| {
            if big { be(word) } else { u32::from_le_bytes(word[..4].try_into().expect("fixed SQLite word")) }
        };
        pair[0] = pair[0].wrapping_add(read(words)).wrapping_add(pair[1]);
        pair[1] = pair[1].wrapping_add(read(&words[4..])).wrapping_add(pair[0]);
    }
    pair
}
fn matches_checksum(bytes: &[u8], pair: [u32; 2]) -> bool {
    pair == [be(bytes), be(&bytes[4..])]
}

// Only SQLite applies pages. Require complete checksum-valid frames in the
// native clean-open controller's WAL and compare its last committed frame with
// SQLite's checkpoint result. Unknown torn tails or old-cycle frames remain
// blocked; do not silently discard them.
fn committed_frames(path: &Path, deadline: Instant) -> Result<i64, ProfileError> {
    let mut main = regular_file(path)?;
    let len = main.metadata().map_err(|_|BAD)?.len();
    require((512..=LIMIT).contains(&len))?;
    let mut header = [0u8; 100];
    read_exact(&mut main, 0, &mut header, deadline)?;
    require(&header[..16] == b"SQLite format 3\0" && header[18..20] == [2, 2])?;
    let size = match u16::from_be_bytes([header[16],header[17]]) {
        1 => 65536,
        n => usize::from(n),
    };
    require((512..=65536).contains(&size) && size.is_power_of_two() && len % size as u64 == 0)?;
    let wal_path = path.with_extension("sqlite-wal");
    let mut wal = match std::fs::symlink_metadata(&wal_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Ok(_) => regular_file(&wal_path)?,
        Err(_) => return Err(BAD),
    };
    let length = wal.metadata().map_err(|_|BAD)?.len();
    require(length <= LIMIT && len.checked_add(length).is_some_and(|n|n <= LIMIT * 2))?;
    if length == 0 { return Ok(0); }
    let stride = 24 + size;
    require(length >= 32 && (length - 32) % stride as u64 == 0)?;
    let mut wal_header = [0u8;32];
    read_exact(&mut wal, 0, &mut wal_header, deadline)?;
    let magic = be(&wal_header);
    require(matches!(magic, 0x377f0682 | 0x377f0683)
        && be(&wal_header[4..]) == 3_007_000 && be(&wal_header[8..]) as usize == size)?;
    let big = magic == 0x377f0683;
    let mut sum = checksum(&wal_header[..24], big, [0,0]);
    require(matches_checksum(&wal_header[24..],sum))?;
    let mut frame = zeroize::Zeroizing::new(vec![0;stride]);
    let max_page = LIMIT / size as u64;
    let mut committed = 0;
    for index in 0..(length-32)/stride as u64 {
        check(deadline)?;
        read_exact(&mut wal, 32+index*stride as u64, &mut frame, deadline)?;
        let page = u64::from(be(&frame[..]));
        let pages = u64::from(be(&frame[4..]));
        require(page > 0 && page <= max_page && pages <= max_page
            && frame[8..16] == wal_header[16..24])?;
        sum = checksum(&frame[..8],big,sum);
        sum = checksum(&frame[24..],big,sum);
        require(matches_checksum(&frame[16..24],sum))?;
        if pages != 0 { committed = index + 1; }
    }
    i64::try_from(committed).map_err(|_|BAD)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReplayBoundary {
    BeforeOpen,
    BeforeCheckpoint,
    IdentityOnly,
}

fn no_rollback_journal(path: &Path) -> Result<(), ProfileError> {
    require(matches!(std::fs::symlink_metadata(path.with_extension("sqlite-journal")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound))
}

pub(super) struct RecoveredSitesDatabase {
    pub(super) bytes: Vec<u8>,
    pub(super) sha256: String,
}

/// The validation callback runs in SQLite's actual recovered view while
/// query-only and exclusively locked. The callback must compare the reviewed
/// association and logical digest before a live checkpoint is allowed.
pub(super) fn replay<T>(
    path: &Path, verify_copy: impl Fn(ReplayBoundary) -> Result<(),ProfileError>,
    deadline: Instant, validate: impl FnOnce(&Connection)->Result<T,ProfileError>,
) -> Result<(RecoveredSitesDatabase,T),ProfileError> {
    verify_copy(ReplayBoundary::BeforeOpen)?;
    no_rollback_journal(path)?;
    check(deadline)?;
    let frames = committed_frames(path, deadline)?;
    // Recheck exact reviewed source bytes after reading the WAL frame
    // sequence, at the final admission point before SQLite opens it.
    verify_copy(ReplayBoundary::BeforeOpen)?;
    no_rollback_journal(path)?;
    let mut db = sql(Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX))?;
    sql(db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,true))?;
    sql(db.busy_timeout(Duration::ZERO))?;
    sql(db.progress_handler(1000,Some(move || Instant::now() >= deadline)))?;
    sql(db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA synchronous=FULL;PRAGMA locking_mode=EXCLUSIVE;BEGIN EXCLUSIVE;PRAGMA query_only=ON"))?;
    require(sql(db.query_row("PRAGMA journal_mode",[],|r|r.get::<_,String>(0)))? == "wal")?;
    let pages = sql(db.query_row("PRAGMA page_count",[],|r|r.get::<_,i64>(0)))?;
    let size = sql(db.query_row("PRAGMA page_size",[],|r|r.get::<_,i64>(0)))?;
    require(pages > 0 && size > 0 && pages.checked_mul(size).is_some_and(|n|n <= LIMIT as i64))?;
    sql(super::ordinary_sites_generation_db::schema(&db))?;
    require(sql(db.query_row("PRAGMA integrity_check(1)",[],|r|r.get::<_,String>(0)))? == "ok")?;
    let result = validate(&db)?;
    // SQLite has the exclusive transaction now. The file owner must still
    // establish the exact reviewed main/WAL bytes and journal absence before
    // any explicit checkpoint can change them. SHM may have been rebuilt.
    verify_copy(ReplayBoundary::BeforeCheckpoint)?;
    no_rollback_journal(path)?;
    check(deadline)?;
    sql(db.execute_batch("PRAGMA query_only=OFF;COMMIT"))?;
    let (busy, log, checkpointed): (i64,i64,i64) = sql(db.query_row(
        "PRAGMA wal_checkpoint(FULL)",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
    ))?;
    require(busy == 0 && log == checkpointed && (log == frames || (frames == 0 && log == -1)))?;
    let (busy, log, checkpointed): (i64,i64,i64) = sql(db.query_row(
        "PRAGMA wal_checkpoint(TRUNCATE)",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
    ))?;
    require(busy == 0 && log == checkpointed && matches!(log,0|-1))?;
    verify_copy(ReplayBoundary::IdentityOnly)?;
    check(deadline)?;
    sql(db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,false))?;
    db.close().map_err(|_|BAD)?;
    verify_copy(ReplayBoundary::IdentityOnly)?;
    for suffix in ["sqlite-wal","sqlite-shm","sqlite-journal"] {
        require(matches!(std::fs::symlink_metadata(path.with_extension(suffix)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound))?;
    }
    let mut main = regular_file(path)?;
    let len = main.metadata().map_err(|_|BAD)?.len();
    require((512..=LIMIT).contains(&len))?;
    let mut bytes = Vec::with_capacity(len as usize);
    (&mut main).take(LIMIT+1).read_to_end(&mut bytes).map_err(|_|BAD)?;
    require(bytes.len() as u64 == len && bytes.get(18..20) == Some(&[2,2]))?;
    check(deadline)?;
    verify_copy(ReplayBoundary::IdentityOnly)?;
    let sha256 = format!("{:x}",Sha256::digest(&bytes));
    Ok((RecoveredSitesDatabase {bytes,sha256},result))
}

pub(super) struct RecoveryAssociation {
    pub(super) site_id: String,
    pub(super) project_id: String,
    pub(super) task_id: String,
    pub(super) title: String,
    pub(super) root: String,
    pub(super) package: Vec<u8>,
    pub(super) registered: bool,
    pub(super) witness: bool,
    pub(super) workspace_published: bool,
}

#[derive(Clone,Debug,PartialEq,Eq)]
pub(super) struct RecoveryState {
    pub(super) pending: Option<(String,String)>,
    pub(super) committed_witnesses: Vec<String>,
    pub(super) absent_witnesses: Vec<String>,
    pub(super) logical_digest: String,
}

fn parse(raw: String) -> Result<Value,ProfileError> {
    require(raw.len() <= ROW_LIMIT)?;
    serde_json::from_str(&raw).map_err(|_|BAD)
}
fn record(db: &Connection, table: &str, id: &str) -> Result<Option<Value>,ProfileError> {
    let sql_text = match table {
        "projects" => "SELECT CASE WHEN length(CAST(json AS BLOB))<=?2 THEN json END FROM projects WHERE id=?1",
        "tasks" => "SELECT CASE WHEN length(CAST(json AS BLOB))<=?2 THEN json END FROM tasks WHERE id=?1",
        _ => return Err(BAD),
    };
    use rusqlite::OptionalExtension;
    let raw = sql(db.query_row(sql_text,params![id,ROW_LIMIT as i64],|r|r.get::<_,Option<String>>(0)).optional())?;
    match raw {
        None => Ok(None),
        Some(Some(raw)) => checked_json(db,raw).map(Some),
        // A present but oversized or NULL record is not an absent record.
        Some(None) => Err(BAD),
    }
}

#[cfg(test)]
mod record_limit_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn present_oversized_record_is_not_reported_absent() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE projects (id TEXT, json TEXT); CREATE TABLE tasks (id TEXT, json TEXT)").unwrap();
        for table in ["projects", "tasks"] {
            db.execute(&format!("INSERT INTO {table} VALUES (?1, ?2)"), params!["large", "x".repeat(ROW_LIMIT + 1)]).unwrap();
            db.execute(&format!("INSERT INTO {table} VALUES ('valid', '{{}}'), ('null', NULL), ('malformed', 'not json')"), []).unwrap();
            assert!(record(&db, table, "missing").unwrap().is_none());
            assert!(record(&db, table, "large").is_err());
            assert!(record(&db, table, "null").is_err());
            assert!(record(&db, table, "malformed").is_err());
            assert!(record(&db, table, "valid").unwrap().is_some());
        }
    }
}
fn checked_json(db: &Connection, raw: String) -> Result<Value,ProfileError> {
    require(raw.len() <= ROW_LIMIT)?;
    require(sql(db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM json_tree(?1) WHERE typeof(key)='text' GROUP BY parent,key HAVING count(*)>1)",
        [&raw],|r|r.get::<_,bool>(0)
    ))?)?;
    parse(raw)
}
fn hash_id(id: &str) -> bool {
    id.len()==64 && id.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn baseline(db: &Connection, a:&RecoveryAssociation, task:&Value, deadline:Instant) -> Result<(),ProfileError> {
    let (revision,raw):(String,String)=sql(db.query_row(
        "SELECT revision,json FROM baselines WHERE task_id=?1 AND length(CAST(json AS BLOB))<=?2",
        params![a.task_id,ROW_LIMIT as i64],|r|Ok((r.get(0)?,r.get(1)?))
    ))?;
    require(task["baselineRevision"] == revision && hash_id(&revision))?;
    let value=checked_json(db,raw)?;
    let files=value.as_object().filter(|v|!v.is_empty() && v.len()<=4096).ok_or(BAD)?;
    let mut paths:Vec<_>=files.keys().collect();
    paths.sort_by(|a,b|a.encode_utf16().cmp(b.encode_utf16()));
    let mut hasher=Sha256::new();
    for path in paths {
        check(deadline)?;
        let hash=files[path]["hash"].as_str().filter(|s|hash_id(s)).ok_or(BAD)?;
        require(!path.is_empty() && !path.contains('\0') && !path.split(['\\','/']).any(|p|matches!(p,"."|"..")))?;
        hasher.update(path.as_bytes()); hasher.update([0]);
        hasher.update(hash.as_bytes()); hasher.update([0]);
    }
    require(format!("{:x}",hasher.finalize())==revision)?;
    let package=files.get("package.json").ok_or(BAD)?;
    let digest=format!("{:x}",Sha256::digest(&a.package));
    let package_text=std::str::from_utf8(&a.package).map_err(|_|BAD)?;
    require(!a.package.is_empty() && a.package.len()<=4096 && package["binary"]==false
        && package["hash"]==digest
        && package.get("size").is_none_or(|s|s.as_u64()==Some(a.package.len() as u64))
        && package.get("object").is_none_or(|s|s==&Value::String(digest.clone()))
        && package.get("text").is_none_or(|s|s.as_str()==Some(package_text))
        && (package.get("object").is_some() || package.get("text").is_some()))?;
    if a.witness {
        require(files.len()==1 && task["revision"]==revision)?;
    }
    Ok(())
}

fn visible_history(db:&Connection,a:&RecoveryAssociation,task:&Value,deadline:Instant)->Result<(),ProfileError>{
    let coverage=sql(db.query_row("SELECT coverage FROM history_coverage WHERE task_id=?1",[&a.task_id],|r|r.get::<_,String>(0)))?;
    require(matches!(coverage.as_str(),"app-received"|"retained-legacy"))?;
    let visible=task["messages"].as_array().filter(|v|v.len()<=150).ok_or(BAD)?;
    let mut ids=BTreeSet::new();
    for message in visible {
        check(deadline)?;
        let id=message["id"].as_str().filter(|s|!s.is_empty() && !s.contains('\0')).ok_or(BAD)?;
        let role=message["role"].as_str().filter(|s|matches!(*s,"user"|"assistant"|"system")).ok_or(BAD)?;
        let preview=message["text"].as_str().ok_or(BAD)?;
        require(ids.insert(id))?;
        let (saved_role,body,raw):(String,String,String)=sql(db.query_row(
            "SELECT role,text,metadata FROM chat_history WHERE task_id=?1 AND message_id=?2 AND length(CAST(text AS BLOB))<=?3 AND length(CAST(metadata AS BLOB))<=?3",
            params![a.task_id,id,ROW_LIMIT as i64],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
        ))?;
        let metadata=checked_json(db,raw)?;
        require(saved_role==role && metadata["id"]==id && metadata["role"]==role
            && metadata["at"]==message["at"]
            && (body==preview || (message["contextTruncated"]==true || message["captureTruncated"]==true)
                && body.starts_with(preview)))?;
    }
    if a.witness {
        require(visible.len()==2 && visible.iter().zip([
            super::ordinary_sites_generation_db::WELCOME,super::ordinary_sites_generation_db::PLAN,
        ]).all(|(m,text)|m["role"]=="system" && m["text"]==text))?;
        require(sql(db.query_row("SELECT count(*) FROM chat_history WHERE task_id=?1",[&a.task_id],|r|r.get::<_,i64>(0)))?==2)?;
    }
    Ok(())
}

fn feed(hash:&mut Sha256, bytes:&[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}
fn logical_digest(db:&Connection,deadline:Instant)->Result<String,ProfileError>{
    let mut schema=sql(db.prepare("SELECT name,sql FROM sqlite_schema WHERE type='table' ORDER BY name LIMIT 64"))?;
    let tables=sql(sql(schema.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?))))?.collect::<rusqlite::Result<Vec<_>>>())?;
    require(!tables.is_empty() && tables.len()<64)?;
    let mut hash=Sha256::new();
    let mut total=0u64;
    let mut count=0usize;
    for (table,ddl) in tables {
        check(deadline)?;
        require(table.bytes().all(|b|b.is_ascii_alphanumeric() || b==b'_'))?;
        feed(&mut hash,table.as_bytes()); feed(&mut hash,ddl.as_deref().unwrap_or("").as_bytes());
        let mut stmt=sql(db.prepare(&format!("SELECT rowid,* FROM \"{table}\" ORDER BY rowid")))?;
        let columns=stmt.column_count();
        for name in stmt.column_names() { feed(&mut hash,name.as_bytes()); }
        let mut rows=sql(stmt.query([]))?;
        while let Some(row)=sql(rows.next())? {
            check(deadline)?;
            count=count.checked_add(1).ok_or(BAD)?;
            require(count<=500_000)?;
            hash.update([0xff]);
            for index in 0..columns {
                match sql(row.get_ref(index))? {
                    ValueRef::Null => hash.update([0]),
                    ValueRef::Integer(n) => {hash.update([1]);hash.update(n.to_le_bytes());}
                    ValueRef::Real(n) => {hash.update([2]);hash.update(n.to_bits().to_le_bytes());}
                    ValueRef::Text(value)|ValueRef::Blob(value) => {
                        require(value.len()<=ROW_LIMIT)?;
                        total=total.checked_add(value.len() as u64).ok_or(BAD)?;
                        require(total<=LIMIT)?;
                        hash.update([if matches!(sql(row.get_ref(index))?,ValueRef::Text(_)){3}else{4}]);
                        feed(&mut hash,value);
                    }
                }
            }
        }
        hash.update([0xfe]);
    }
    Ok(format!("{:x}",hash.finalize()))
}

pub(super) fn validate_recovered(
    db:&Connection, associations:&[RecoveryAssociation], deadline:Instant,
)->Result<RecoveryState,ProfileError>{
    check(deadline)?;
    sql(super::ordinary_sites_generation_db::schema(db))?;
    require(associations.len()<=201)?;
    let raw=sql(db.query_row("SELECT json FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=?1",[ROW_LIMIT as i64],|r|r.get::<_,String>(0)))?;
    let app=checked_json(db,raw)?;
    require(app["busy"]==false && app["preview"]["status"]=="stopped"
        && app["runtime"]["status"]=="unavailable" && app["runtime"]["sessionId"].is_null())?;
    let projects=app["projects"].as_array().ok_or(BAD)?;
    let tasks=app["tasks"].as_array().ok_or(BAD)?;
    let mut expected_projects=BTreeSet::new();
    let mut expected_tasks=BTreeMap::new();
    let mut site_ids=BTreeSet::new();
    let mut all_projects=BTreeSet::new();
    let mut all_tasks=BTreeSet::new();
    let mut committed_witnesses=Vec::new();
    let mut absent_witnesses=Vec::new();
    let mut active_runs=BTreeSet::new();
    for a in associations {
        check(deadline)?;
        require(work_item_uuid(&a.site_id) && work_item_uuid(&a.project_id) && work_item_uuid(&a.task_id)
            && site_ids.insert(a.site_id.as_str()) && all_projects.insert(a.project_id.as_str())
            && all_tasks.insert(a.task_id.as_str()) && (a.registered || a.witness))?;
        match (record(db,"projects",&a.project_id)?,record(db,"tasks",&a.task_id)?) {
            (None,None) if !a.registered && a.witness => {
                absent_witnesses.push(a.site_id.clone());
            }
            (Some(project),Some(task)) => {
                require(a.workspace_published && project["id"]==a.project_id && task["id"]==a.task_id
                    && task["projectId"]==a.project_id && task["mode"]=="muse"
                    && project["root"].as_str().is_some_and(|root|same_path(root,&a.root))
                    && task["nativeSession"].is_null()
                    && (task["promptQueue"].is_null() || task["promptQueue"].as_array().is_some_and(Vec::is_empty)))?;
                require(projects.iter().filter(|p|p["id"]==a.project_id).eq([&project])
                    && tasks.iter().filter(|t|t["id"]==a.task_id && t["projectId"]==a.project_id).count()==1)?;
                baseline(db,a,&task,deadline)?;
                visible_history(db,a,&task,deadline)?;
                let runs=task["runs"].as_array().filter(|v|v.len()<=40).ok_or(BAD)?;
                for run in runs {
                    if matches!(run["status"].as_str(),Some("queued"|"working"|"waiting")) {
                        let id=run["id"].as_str().filter(|s|work_item_uuid(s)).ok_or(BAD)?;
                        require(run["promptId"]==id && active_runs.insert((a.task_id.clone(),id.to_owned())))?;
                    }
                }
                if a.witness {
                    let title:String=a.title.chars().scan(0,|units,c|{*units+=c.len_utf16();(*units<=100).then_some(c)}).collect();
                    require(!a.registered && project["name"]==format!("musebench-site-{}",a.site_id)
                        && project["demo"]==false && project["scripts"]==serde_json::json!({}) && project["repositoryUrl"].is_null() && project["branch"].is_null()
                        && task["title"]==title && task["request"]==a.title && task["requestOrigin"]=="initial"
                        && runs.is_empty() && task["promptQueue"]==serde_json::json!([]) && task["runtimeComplete"]==false && task["acceptedRevision"].is_null()
                        && app["activeProject"]==project && app["task"]==task)?;
                    require(sql(db.query_row("SELECT NOT EXISTS(SELECT 1 FROM execution_receipts WHERE task_id=?1) AND NOT EXISTS(SELECT 1 FROM run_changes WHERE task_id=?1)",[&a.task_id],|r|r.get::<_,bool>(0)))?)?;
                    committed_witnesses.push(a.site_id.clone());
                }
                require(expected_projects.insert(a.project_id.as_str()) && expected_tasks.insert(a.task_id.as_str(),(a,task)).is_none())?;
            }
            _=>return Err(BAD),
        }
    }
    require(committed_witnesses.len()<=1 && projects.len()==expected_projects.len() && tasks.len()==expected_tasks.len())?;
    let (project_count,task_count):(i64,i64)=sql(db.query_row(
        "SELECT (SELECT count(*) FROM projects),(SELECT count(*) FROM tasks)",[],|r|Ok((r.get(0)?,r.get(1)?))
    ))?;
    require(project_count==expected_projects.len() as i64 && task_count==expected_tasks.len() as i64)?;
    if app["task"].is_null() {
        require(app["activeProject"].is_null() || projects.contains(&app["activeProject"]))?;
    } else {
        let id=app["task"]["id"].as_str().ok_or(BAD)?;
        let (a,task)=expected_tasks.get(id).ok_or(BAD)?;
        require(&app["task"]==task && projects.contains(&app["activeProject"])
            && app["activeProject"]["id"]==a.project_id)?;
    }
    for table in ["baselines","chat_history","history_coverage","run_changes","checkpoints","restore_operations","captured_outputs","analytics_chats","analytics_events","activity_inbox"] {
        let unknown=sql(db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} r WHERE NOT EXISTS(SELECT 1 FROM tasks t WHERE t.id=r.task_id))"),[],|r|r.get::<_,bool>(0)))?;
        require(!unknown)?;
    }
    for table in ["history_terms","history_images"] {
        require(!sql(db.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} r WHERE NOT EXISTS(SELECT 1 FROM chat_history h WHERE h.task_id=r.task_id AND h.message_id=r.message_id))"),
            [],|r|r.get::<_,bool>(0)
        ))?)?;
    }
    let mut owner_keys=BTreeSet::new();
    for project in &expected_projects { owner_keys.insert(format!("{project}:new")); }
    for (_, (a,_)) in &expected_tasks { owner_keys.insert(format!("{}:{}",a.project_id,a.task_id)); }
    for (table,column) in [("code_drafts","draft_key"),("saved_prompts","owner_key")] {
        let mut stmt=sql(db.prepare(&format!("SELECT CASE WHEN length(CAST({column} AS BLOB))<=512 THEN {column} END FROM {table} LIMIT 100001")))?;
        let mut rows=sql(stmt.query([]))?;
        let mut count=0;
        while let Some(row)=sql(rows.next())? {
            check(deadline)?;
            count+=1; require(count<=100000)?;
            let key:String=sql(row.get(0))?;
            require(owner_keys.contains(&key))?;
        }
    }
    // The Sites generator has no scheduling, imported library or live
    // provider authority. An unexpected operational store is not admitted.
    require(sql(db.query_row("SELECT NOT EXISTS(SELECT 1 FROM code_schedules) AND NOT EXISTS(SELECT 1 FROM imported_chats)",[],|r|r.get::<_,bool>(0)))?)?;
    let mut pending=None;
    let mut receipts=sql(db.prepare("SELECT CASE WHEN length(CAST(id AS BLOB))<=512 THEN id END,CASE WHEN length(CAST(task_id AS BLOB))<=512 THEN task_id END,CASE WHEN length(CAST(json AS BLOB))<=8388608 THEN json END FROM execution_receipts ORDER BY rowid LIMIT 100001"))?;
    let mut rows=sql(receipts.query([]))?;
    let mut count=0;
    while let Some(row)=sql(rows.next())? {
        check(deadline)?;
        count+=1;require(count<=100000)?;
        let id:String=sql(row.get(0))?;
        let task_id:String=sql(row.get(1))?;
        let raw:String=sql(row.get(2))?;
        let receipt=checked_json(db,raw)?;
        let (a,task)=expected_tasks.get(task_id.as_str()).ok_or(BAD)?;
        require(receipt["id"]==id && receipt["taskId"]==task_id)?;
        if receipt["phase"]=="settled" {continue;}
        require(receipt["phase"]=="dispatched" && receipt["owner"]=="musebench-gpui-sites-generation"
            && receipt["projectId"]==a.project_id && receipt["nativeSessionId"].is_null()
            && receipt["processId"].is_null() && receipt["runId"].is_null()
            && app["task"]==*task && active_runs.remove(&(task_id.clone(),id.clone())))?;
        let reviewed=sql(super::ordinary_sites_generation_db::review_interrupted(db,&a.project_id,&a.task_id,task))?.ok_or(BAD)?;
        require(reviewed.0==id && reviewed.1==receipt && pending.is_none() && !a.witness)?;
        pending=Some((a.site_id.clone(),id));
    }
    require(active_runs.is_empty())?;
    Ok(RecoveryState{pending,committed_witnesses,absent_witnesses,logical_digest:logical_digest(db,deadline)?})
}
