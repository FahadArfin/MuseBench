// A bounded user-prompt search in the same retained task snapshot used by
// ordinary saved history. Return only the selected candidate excerpt.
const RECALL_SCAN_ROWS:usize=25_000;
const RECALL_SCAN_BYTES:usize=24*1024*1024;
const RECALL_PROMPT_UNITS:usize=16_000;

fn prompt_search_excerpt(text:&str,offset:usize,length:usize)->Option<(String,bool)> {
    let units:Vec<u16>=text.encode_utf16().collect();
    let mut start=offset.saturating_sub(300);
    let mut end=offset.checked_add(length)?.checked_add(300)?.min(units.len());
    if units.get(start).is_some_and(|unit|(0xdc00..=0xdfff).contains(unit)) {
        start=start.checked_sub(1)?;
    }
    if end<units.len() && units.get(end).is_some_and(|unit|(0xdc00..=0xdfff).contains(unit)) {
        end+=1;
    }
    Some((String::from_utf16(units.get(start..end)?).ok()?,start>0 || end<units.len()))
}

fn prompt_digest_field(digest:&mut Sha256,text:&str) {
    digest.update((text.len() as u64).to_le_bytes());
    digest.update(text.as_bytes());
}

fn saved_prompt_search(
    db:&Connection,project:&str,task:&str,query:&str,index:usize,expected_source:Option<&str>,
    deadline:Instant,
)->Result<Value,ReadError> {
    use musebench_core::history_find::LiteralQuery;
    valid_member(db,task)?;
    check_table(db,"history_coverage","CREATE TABLE history_coverage(task_id TEXT PRIMARY KEY,coverage TEXT NOT NULL)")?;
    let selected:bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM app WHERE id=1
         AND length(CAST(json AS BLOB))<=16777216
         AND json_extract(json,'$.activeProject.id')=?1
         AND json_extract(json,'$.task.projectId')=?1
         AND json_extract(json,'$.task.id')=?2)",
        params![project,task],|row|row.get(0))?;
    if !selected{return Err(ReadError::Stale);}
    let query=if query.is_empty() { None } else { Some(LiteralQuery::new(query).ok_or(ReadError::Compatibility)?) };
    let coverage:Option<String>=db.query_row("SELECT coverage FROM history_coverage WHERE task_id=?",
        [task],|row|row.get(0)).optional()?;
    let coverage=coverage.as_deref().unwrap_or("app-received");
    if !matches!(coverage,"app-received"|"retained-legacy"){return Err(ReadError::Compatibility);}
    let mut digest=Sha256::new();
    for value in ["recall-user-prompts-v1",project,task,coverage] {prompt_digest_field(&mut digest,value);}
    let mut stmt=db.prepare(
        "SELECT seq,CASE WHEN length(CAST(message_id AS BLOB))<=800 THEN message_id END,role,
         CASE WHEN length(CAST(text AS BLOB))<=4194304 THEN text END,
         CASE WHEN length(CAST(metadata AS BLOB))<=1048576 THEN metadata END
         FROM chat_history WHERE task_id=? AND role='user' ORDER BY seq DESC LIMIT 25001")?;
    let mut rows=stmt.query([task])?;
    let mut budget=RECALL_SCAN_BYTES;
    let mut scanned=0usize;
    let mut total=0usize;
    let mut hit=Value::Null;
    while let Some(row)=rows.next()? {
        scanned+=1;
        if scanned>RECALL_SCAN_ROWS || Instant::now()>=deadline {return Err(ReadError::Compatibility);}
        let message=stored_message_for_history(row,&mut budget,true)?;
        if message.role!="user" || message.id.is_empty() || message.id.len()>800
            || message.id.chars().any(char::is_control) {return Err(ReadError::Compatibility);}
        let sequence:i64=row.get(0)?;
        digest.update(sequence.to_le_bytes());
        prompt_digest_field(&mut digest,message.id);
        prompt_digest_field(&mut digest,message.text);
        let metadata=row.get_ref(4)?.as_str().map_err(|_|ReadError::Compatibility)?;
        prompt_digest_field(&mut digest,metadata);
        let units=message.text.encode_utf16().count();
        if message.info["captureTruncated"]==true || !(1..=RECALL_PROMPT_UNITS).contains(&units)
            || message.text.trim().is_empty() || message.text.contains('\0') {continue;}
        if query.as_ref().is_some_and(|query| !query.contains(message.text)){continue;}
        if total==index {
            let (offset,length)=match &query {
                Some(query)=>query.occurrence(message.text,0).ok_or(ReadError::Compatibility)?,
                None=>(0,0),
            };
            let (excerpt,shortened)=prompt_search_excerpt(message.text,offset,length).ok_or(ReadError::Compatibility)?;
            hit=json!({"id":message.id,"revision":message.revision,"units":units,
                "excerpt":excerpt,"excerptShortened":shortened});
        }
        total+=1;
    }
    if Instant::now()>=deadline{return Err(ReadError::Compatibility);}
    let source=format!("{:x}",digest.finalize());
    if expected_source.is_some_and(|expected|expected!=source)
        || index>=total && !(index==0 && total==0)
        || total>0 && hit.is_null() {return Err(ReadError::Stale);}
    Ok(json!({"sourceRevision":source,"coverage":coverage,"index":index,"total":total,"hit":hit}))
}

impl OrdinarySourceRoots {
    pub(crate) fn search_saved_prompts(
        &self,project:&str,task:&str,query:&str,index:usize,expected_source:Option<&str>,deadline:Instant,
    )->Result<Option<Value>,ProfileError> {
        if project.is_empty() || project.len()>800 || task.is_empty() || task.len()>800
            || query.contains('\0') || query.encode_utf16().count()>500
            || index>=RECALL_SCAN_ROWS
            || expected_source.is_some_and(|revision|revision.len()!=64
                || !revision.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
            || expected_source.is_none() && index!=0
        {return Err(ProfileError::InvalidRequest);}
        self.read_bootstrap_task_db(task,deadline,|db|
            saved_prompt_search(db,project,task,query,index,expected_source,deadline))
    }
}

#[cfg(test)]
mod saved_prompt_search_tests {
    use super::*;

    #[test]
    fn saved_prompt_search_binds_complete_user_matches_and_snapshot() {
        let db=Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL);
            CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL);
            CREATE TABLE history_coverage(task_id TEXT PRIMARY KEY,coverage TEXT NOT NULL);").unwrap();
        db.execute_batch(HISTORY_DDL).unwrap();
        let task=json!({"id":"task","projectId":"project"});
        let app=json!({"activeProject":{"id":"project"},"task":task.clone(),
            "tasks":[task.clone()],"projects":[{"id":"project"}]});
        db.execute("INSERT INTO app VALUES(1,?1)",[app.to_string()]).unwrap();
        db.execute("INSERT INTO tasks VALUES('task',?1)",[task.to_string()]).unwrap();
        db.execute("INSERT INTO history_coverage VALUES('task','retained-legacy')",[]).unwrap();
        let long=format!("{}🌙 Tail Needle", "a".repeat(12_200));
        for (id,role,text,truncated) in [
            ("old","user",long.as_str(),false),
            ("assistant","assistant","Needle",false),
            ("incomplete","user","Needle",true),
            ("latest","user","newest NEEDLE",false),
            ("nul","user","Needle\0hidden",false),
        ]{
            let metadata=json!({"id":id,"role":role,"captureTruncated":truncated});
            db.execute("INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES('task',?1,?2,?3,?4)",
                params![id,role,text,metadata.to_string()]).unwrap();
        }
        let deadline=||Instant::now()+Duration::from_secs(5);
        let browse=saved_prompt_search(&db,"project","task","",0,None,deadline()).unwrap();
        assert_eq!(browse["total"],2);
        assert_eq!(browse["hit"]["id"],"latest");
        let older=saved_prompt_search(&db,"project","task","",1,browse["sourceRevision"].as_str(),deadline()).unwrap();
        assert_eq!(older["hit"]["id"],"old");
        let first=saved_prompt_search(&db,"project","task","needle",0,None,deadline()).unwrap();
        assert_eq!(first["total"],2);
        assert_eq!(first["hit"]["id"],"latest");
        assert_eq!(first["coverage"],"retained-legacy");
        let source=first["sourceRevision"].as_str().unwrap();
        let older=saved_prompt_search(&db,"project","task","needle",1,Some(source),deadline()).unwrap();
        assert_eq!(older["hit"]["id"],"old");
        assert_eq!(older["hit"]["excerptShortened"],true);
        assert!(older["hit"]["excerpt"].as_str().unwrap().contains("🌙 Tail Needle"));
        assert!(saved_prompt_search(&db,"other","task","needle",0,None,deadline()).is_err());
        db.execute("UPDATE chat_history SET text='changed Needle' WHERE message_id='old'",[]).unwrap();
        assert!(saved_prompt_search(&db,"project","task","needle",1,Some(source),deadline()).is_err());
    }
}
