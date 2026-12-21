// Match the field order of the original JSON.stringify record revision. Missing
// metadata keys are omitted, while explicit null fields participate in the hash.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RevisionFields<'a> {
    body: &'a str,
    role: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    turn_id: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    capture_truncated: Option<&'a Value>,
}

struct StoredMessage<'a> {
    id: &'a str,
    role: &'a str,
    text: &'a str,
    info: Value,
    revision: String,
}
fn stored_message<'row>(
    row: &'row Row<'_>,
    budget: &mut usize,
) -> Result<StoredMessage<'row>, ReadError> {
    stored_message_for_history(row,budget,false)
}
fn stored_message_for_history<'row>(row:&'row Row<'_>,budget:&mut usize,allow_nul:bool)->Result<StoredMessage<'row>,ReadError>{
    use sha2::{Digest, Sha256};
    let field = |idx| {
        row.get_ref(idx)?
            .as_str()
            .map_err(|_| ReadError::Compatibility)
    };
    let (id, role, text, metadata) = (field(1)?, field(2)?, field(3)?, field(4)?);
    *budget = budget
        .checked_sub(text.len() + metadata.len())
        .ok_or(ReadError::Compatibility)?;
    let info: Value = serde_json::from_str(metadata).map_err(|_| ReadError::Compatibility)?;
    if info["id"].as_str() != Some(id)
        || info["role"].as_str() != Some(role)
        || !matches!(role, "user" | "assistant" | "system")
        || !allow_nul && text.contains('\0')
        || text.encode_utf16().count() > 1_048_576
    {
        return Err(ReadError::Compatibility);
    }
    for key in ["at", "turnId"] {
        if !info[key].is_null() && info[key].as_str().is_none_or(|s| s.len() > 1024) {
            return Err(ReadError::Compatibility);
        }
    }
    if !info["captureTruncated"].is_null() && !info["captureTruncated"].is_boolean() {
        return Err(ReadError::Compatibility);
    }
    let fields = RevisionFields {
        body: text,
        role,
        at: info.get("at"),
        turn_id: info.get("turnId"),
        capture_truncated: info.get("captureTruncated"),
    };
    let mut hasher = Sha256::new();
    serde_json::to_writer(&mut hasher, &fields).map_err(|_| ReadError::Compatibility)?;
    let revision = format!("{:x}", hasher.finalize());
    Ok(StoredMessage {
        id,
        role,
        text,
        info,
        revision,
    })
}

// A projected handoff message can open only the exact matching authoritative
// history row. The same revision algorithm is used by the history body reader.
pub(super) fn verified_handoff_history_anchor(
    db: &Connection, task: &str, projected: &Value,
) -> Result<(String, String, String), ReadError> {
    check_table(db, "chat_history", HISTORY_DDL)?;
    let id = projected["id"].as_str().ok_or(ReadError::Stale)?;
    let role = projected["role"].as_str().filter(|r| matches!(*r, "user" | "assistant"))
        .ok_or(ReadError::Stale)?;
    let mut statement = db.prepare(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=? AND message_id=?"
    ))?;
    let mut rows = statement.query(params![task, id])?;
    let row = rows.next()?.ok_or(ReadError::Stale)?;
    let item = stored_message(row, &mut (5 * 1024 * 1024))?;
    if item.id != id || item.role != role || projected["text"].as_str() != Some(item.text)
        || ["at", "turnId", "captureTruncated"].iter().any(|k| projected[*k] != item.info[*k]) {
        return Err(ReadError::Stale);
    }
    let anchor = (id.to_owned(), role.to_owned(), item.revision);
    if rows.next()?.is_some() { return Err(ReadError::Stale); }
    Ok(anchor)
}

fn task_message(row: &Row<'_>, budget: &mut usize) -> Result<Value, ReadError> {
    let StoredMessage {
        id,
        role,
        text,
        info,
        revision,
    } = stored_message(row, budget)?;
    let mut end = text.len().min(8192);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut record = json!({"id":id,"role":role,"at":info["at"],"turnId":info["turnId"],"captureTruncated":info["captureTruncated"]});
    if !info["images"].is_null() {
        let list = info["images"].as_array().ok_or(ReadError::Compatibility)?;
        let mut images = Vec::new();
        for image in list.iter().take(20) {
            if !image.is_object() {
                return Err(ReadError::Compatibility);
            }
            let mut item = json!({});
            for key in ["id", "name", "mime"] {
                let original = image[key].as_str().unwrap_or("");
                let mut n = original.len().min(if key == "mime" { 100 } else { 200 });
                while !original.is_char_boundary(n) {
                    n -= 1;
                }
                item[key] = json!(&original[..n]);
            }
            images.push(item);
        }
        record["images"] = Value::Array(images);
    }
    Ok(
        json!({"record":record,"textPreview":&text[..end],"previewIncomplete":end<text.len(),"recordRevision":revision}),
    )
}

impl OrdinarySourceRoots {
    pub(crate) fn read_task_page(
        &self,
        input: &musebench_core::ordinary_code_protocol::OrdinaryHistoryReadParams,
        source: &crate::ordinary_profile::TaskPageSource,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        let limit = input.page_size.unwrap_or(50);
        if !(1..=100).contains(&limit)
            || source.before.is_some() && source.anchor.is_some()
            || input.cursor.is_some() != (source.before.is_some() || source.anchor.is_some())
        {
            return Err(ProfileError::IdentityChanged);
        }
        self.read_history_snapshot(deadline,|db|{
            let task=&input.task_id;
            let coverage=task_coverage(db,task,&source.project_id)?;
            let total:i64=db.query_row("SELECT count(*) FROM chat_history WHERE task_id=?",[task],|r|r.get(0))?;
            let pivot=if let Some(id)=source.before.as_ref().or(source.anchor.as_ref()) {
                db.query_row("SELECT seq FROM chat_history WHERE task_id=? AND message_id=?",params![task,id],|r|r.get::<_,i64>(0)).optional()?.ok_or(ReadError::Stale)?
            } else {9_007_199_254_740_991};
            let mut budget=24*1024*1024;
            let mut wire_bytes=0usize;
            let mut select=|predicate:&str,count:u64,descending:bool|->Result<(Vec<Value>,bool),ReadError>{
                let order=if descending {"DESC"}else{"ASC"};
                let mut statement=db.prepare(&format!("SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=?1 AND seq{predicate}?2 ORDER BY seq {order} LIMIT ?3"))?;
                let mut rows=statement.query(params![task,pivot,i64::try_from(count+1).map_err(|_|ReadError::Compatibility)?])?;
                let mut values=Vec::new();let mut more=false;
                while let Some(row)=rows.next()? {
                    if values.len() as u64==count {more=true;break;}
                    if Instant::now()>=deadline {return Err(ReadError::Compatibility);}
                    let value=task_message(row,&mut budget)?;
                    wire_bytes+=serde_json::to_vec(&value).map_err(|_|ReadError::Compatibility)?.len();
                    if wire_bytes>768*1024 {return Err(ReadError::Compatibility);}
                    values.push(value);
                }
                if descending {values.reverse();}
                Ok((values,more))
            };
            let (messages,more)=if source.anchor.is_some() {
                let (mut previous,_)=select("<",7,true)?;
                let (anchor,_)=select("=",1,false)?;
                if anchor.len()!=1 {return Err(ReadError::Stale);}
                previous.extend(anchor);
                previous.extend(select(">",7,false)?.0);
                (previous,false)
            }else{select("<",limit,true)?};
            Ok(json!({"messages":messages,"more":more,"total":total,"coverage":coverage}))
        })
    }
}

fn task_coverage(db: &Connection, task: &str, project: &str) -> Result<String, ReadError> {
    check_table(
        db,
        "tasks",
        "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)",
    )?;
    check_table(
        db,
        "history_coverage",
        "CREATE TABLE history_coverage(task_id TEXT PRIMARY KEY,coverage TEXT NOT NULL)",
    )?;
    let belongs: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks WHERE id=? AND json_extract(json,'$.projectId')=?)",
        params![task, project],
        |r| r.get(0),
    )?;
    if !belongs {
        return Err(ReadError::Stale);
    }
    let coverage: Option<String> = db
        .query_row(
            "SELECT coverage FROM history_coverage WHERE task_id=?",
            [task],
            |r| r.get(0),
        )
        .optional()?;
    Ok(coverage.unwrap_or_else(|| "app-received".to_owned()))
}

impl OrdinarySourceRoots {
    pub(crate) fn read_message_body(
        &self,
        task: &str,
        source: &crate::ordinary_profile::MessageBodySource,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        if source.offset > 1_048_576 || source.record_revision.len() != 64 {
            return Err(ProfileError::IdentityChanged);
        }
        self.read_history_snapshot(deadline, |db| {
            let coverage = task_coverage(db, task, &source.project_id)?;
            let mut stmt = db.prepare(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=? AND message_id=?"
            ))?;
            let mut rows = stmt.query(params![task, source.message_id])?;
            let row = rows.next()?.ok_or(ReadError::Stale)?;
            let item = stored_message(row, &mut (5 * 1024 * 1024))?;
            if item.revision != source.record_revision {
                return Err(ReadError::Stale);
            }
            let (mut start, mut units) = (0, 0);
            while units < source.offset {
                let ch = item.text[start..].chars().next().ok_or(ReadError::Stale)?;
                units += ch.len_utf16();
                start += ch.len_utf8();
            }
            if units != source.offset {
                return Err(ReadError::Stale);
            }
            let mut end = item.text.len().min(start + 65536);
            while !item.text.is_char_boundary(end) {
                end -= 1;
            }
            let chunk = &item.text[start..end];
            let next = (end < item.text.len()).then(|| units + chunk.encode_utf16().count());
            Ok(
                json!({"text":chunk,"nextOffset":next,"recordRevision":item.revision,
                "captureTruncated":item.info["captureTruncated"]==true,"coverage":coverage}),
            )
        })
    }
}
