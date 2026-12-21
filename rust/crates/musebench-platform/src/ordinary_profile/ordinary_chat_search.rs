const IMPORT_TABLE: &str = "CREATE TABLE imported_chats(id TEXT PRIMARY KEY,fingerprint TEXT NOT NULL UNIQUE,title TEXT NOT NULL,provenance TEXT NOT NULL,created_at TEXT NOT NULL)";

struct SearchBudget {
    rows: usize,
    bytes: usize,
    output: usize,
    deadline: Instant,
}

impl SearchBudget {
    fn consume(&mut self, bytes: usize) -> Result<(), ReadError> {
        self.rows = self.rows.checked_sub(1).ok_or(ReadError::Compatibility)?;
        self.bytes = self
            .bytes
            .checked_sub(bytes)
            .ok_or(ReadError::Compatibility)?;
        if Instant::now() >= self.deadline {
            return Err(ReadError::Compatibility);
        }
        Ok(())
    }
    fn emit(&mut self, value: &Value) -> Result<(), ReadError> {
        self.output = self
            .output
            .checked_sub(
                serde_json::to_vec(value)
                    .map_err(|_| ReadError::Compatibility)?
                    .len()
                    + 2,
            )
            .ok_or(ReadError::Compatibility)?;
        Ok(())
    }
}

// The source index only narrows candidates, then checks every newer partial
// match. A newest-first read yields the same winning row without creating a
// custom function or trusting the persisted token index.
fn search_messages(
    db: &Connection,
    task: &str,
    needle: &LiteralQuery,
    include_system: bool,
    native: bool,
    budget: &mut SearchBudget,
) -> Result<(bool, Option<Value>), ReadError> {
    let roles = if include_system {
        ""
    } else {
        " AND role!='system'"
    };
    // include_system is used only for imported copies. Their archive
    // metadata is bounded independently of live task history.
    let columns = if include_system { IMPORT_MESSAGE_COLUMNS } else { MESSAGE_COLUMNS };
    let mut stmt = db.prepare(&format!(
        "SELECT {columns} FROM chat_history WHERE task_id=?1{roles} ORDER BY seq DESC"
    ))?;
    let mut rows = stmt.query([task])?;
    let mut matched = false;
    while let Some(row) = rows.next()? {
        let field = |i| {
            row.get_ref(i)?
                .as_str()
                .map_err(|_| ReadError::Compatibility)
        };
        let (id, role, text, meta) = (field(1)?, field(2)?, field(3)?, field(4)?);
        budget.consume(text.len() + meta.len())?;
        if text.contains('\0') {
            return Err(ReadError::Compatibility);
        }
        let Some((found, length)) = needle.find(text, true, None).flatten() else {
            continue;
        };
        matched = true;
        if role == "system" {
            continue;
        }
        let mut offset = found.saturating_sub(50);
        let mut units: Vec<_> = text.encode_utf16().skip(offset).take(240).collect();
        // A native snippet can shrink by one unit on either end. Keep the
        // original wire projection exact for the compatibility controller.
        if native {
            if matches!(units.first().copied(), Some(0xdc00..=0xdfff)) { units.remove(0); offset += 1; }
            if matches!(units.last().copied(), Some(0xd800..=0xdbff)) { units.pop(); }
        }
        let snippet = String::from_utf16(&units).map_err(|_| ReadError::Compatibility)?;
        let metadata: Value = serde_json::from_str(meta).map_err(|_| ReadError::Compatibility)?;
        let mut hit = json!({"messageId":id,"offset":offset,"snippet":snippet});
        if native {
            let mut capacity = 5 * 1024 * 1024;
            if let Ok(message) = stored_message_for_history(row, &mut capacity, false) {
                let matched: Vec<_> = text.encode_utf16().skip(found).take(length).collect();
                hit["matchText"] = json!(String::from_utf16(&matched).map_err(|_| ReadError::Compatibility)?);
                hit["matchOffset"] = json!(found);
                hit["messageRevision"] = json!(message.revision);
            }
        }
        if let Some(at) = metadata.get("at") {
            hit["at"] = at.clone();
        }
        return Ok((true, Some(hit)));
    }
    Ok((matched, None))
}

impl OrdinarySourceRoots {
    pub(crate) fn search_saved_chats(
        &self,
        input: &musebench_core::ordinary_code_protocol::OrdinaryCodeChatsSearchParams,
        source: &crate::ordinary_profile::ChatSearchSource,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        if source.tasks.len() > 1000 {
            return Ok(None);
        }
        self.read_history_snapshot(deadline,|db|{
            check_table(db,"tasks","CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            check_table(db,"imported_chats",IMPORT_TABLE)?;
            let query=input.query.trim_matches(|c:char| c=='\u{feff}' || c!='\u{85}' && c.is_whitespace());
            let needle=LiteralQuery::new(query);
            let mut budget=SearchBudget{rows:25000,bytes:24*1024*1024,output:640*1024,deadline};
            let mut hits=Vec::new();
            if let Some(needle)=&needle{
                let mut owner=db.prepare("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=? AND json_extract(json,'$.projectId')=?)")?;
                for (task,project) in &source.tasks {
                    if task.len()>200||project.len()>200{return Err(ReadError::Compatibility);}
                    if !owner.query_row(params![task,project],|r|r.get::<_,bool>(0))? {return Err(ReadError::Compatibility);}
                    if let (_,Some(hit))=search_messages(db,task,needle,false,false,&mut budget)? {
                        let entry=json!([task,hit]);budget.emit(&entry)?;hits.push(entry);
                    }
                }
            }
            let mut stmt=db.prepare("SELECT id,CASE WHEN length(CAST(title AS BLOB))<=65536 THEN title END,CASE WHEN length(CAST(provenance AS BLOB))<=65536 THEN provenance END,created_at FROM imported_chats ORDER BY created_at DESC,id")?;
            let mut rows=stmt.query([])?;
            let mut imported=Vec::new();
            while let Some(row)=rows.next()?{
                let field=|idx|row.get_ref(idx)?.as_str().map_err(|_|ReadError::Compatibility);
                let (id,title,json_meta,at)=(field(0)?,field(1)?,field(2)?,field(3)?);
                budget.consume(id.len()+title.len()+json_meta.len()+at.len())?;
                if id.len()>200||title.contains('\0')||at.len()>128{return Err(ReadError::Compatibility);}
                let hit=if let Some(needle)=&needle{
                    let (matched,hit)=search_messages(db,id,needle,true,false,&mut budget)?;
                    if !matched && needle.find(title,true,None).flatten().is_none(){continue;}
                    hit
                }else{None};
                let meta:Value=serde_json::from_str(json_meta).map_err(|_|ReadError::Compatibility)?;
                let format=meta["format"].as_str().ok_or(ReadError::Compatibility)?;
                if !meta["messageCount"].is_u64(){return Err(ReadError::Compatibility);}
                let mut provenance=json!({});
                for key in ["format","sourceName","sourceDigest","importedAt","messageCount","omittedMessages","omittedBlocks","simulation"]{
                    if let Some(value)=meta.get(key){provenance[key]=value.clone();}
                }
                let mut entry=json!({"id":id,"projectId":"","projectName":format!("Imported · {format}"),"title":title,
                    "createdAt":at,"updatedAt":at,"mode":"manual","acceptedRevision":Value::Null,"messageCount":meta["messageCount"],
                    "pinned":false,"archived":false,"imported":provenance,"snippet":title});
                if let Some(hit)=hit {for (key,value) in hit.as_object().ok_or(ReadError::Compatibility)? {entry[key]=value.clone();}}
                budget.emit(&entry)?;imported.push(entry);
            }
            Ok(json!({"hits":hits,"imported":imported}))
        })
    }
}

