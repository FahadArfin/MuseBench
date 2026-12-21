// Keep stored draft JSON intact. The source owner uses its original ordering for
// attachment reviews and checks the currently displayed composer in its queue.
fn shelf_entry(row: &rusqlite::Row<'_>) -> Result<(String, String), ReadError> {
    // Check SQLite's borrowed values before allocating owned strings.
    let id = row.get_ref(0)?.as_str().map_err(|_| ReadError::Compatibility)?;
    let raw = row.get_ref(1)?.as_str().map_err(|_| ReadError::Compatibility)?;
    if id.len() > 200 || raw.len() > 524_288 { return Err(ReadError::Compatibility); }
    Ok((id.to_owned(), raw.to_owned()))
}

#[cfg(test)]
#[test]
fn shelf_entry_rejects_oversized_id_and_payload() {
    let db = Connection::open_in_memory().unwrap();
    let mut query = db.prepare("SELECT ?1, ?2").unwrap();
    let mut rows = query.query(params!["x".repeat(201), "{} "]).unwrap();
    assert!(shelf_entry(rows.next().unwrap().unwrap()).is_err());
    drop(rows);
    let mut rows = query.query(params!["ok", "x".repeat(524_289)]).unwrap();
    assert!(shelf_entry(rows.next().unwrap().unwrap()).is_err());
    drop(rows);
    let mut rows = query.query(params!["ok", "{}"] ).unwrap();
    assert_eq!(shelf_entry(rows.next().unwrap().unwrap()).unwrap(), ("ok".into(), "{}".into()));
}

impl OrdinarySourceRoots {
    pub(crate) fn read_prompt_shelf(
        &self,
        input: &musebench_core::ordinary_code_protocol::OrdinaryCodePromptsReadParams,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        self.read_controller_snapshot(deadline,|db|{
            check_table(db,"projects","CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            check_table(db,"saved_prompts","CREATE TABLE saved_prompts(id TEXT PRIMARY KEY,owner_key TEXT NOT NULL,json TEXT NOT NULL)")?;
            check_table(db,"code_drafts","CREATE TABLE code_drafts(draft_key TEXT PRIMARY KEY NOT NULL,json TEXT NOT NULL)")?;
            let project:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?)",[&input.project_id],|r|r.get(0))?;
            if !project{return Err(ReadError::Stale);}
            if let Some(task)=&input.task_id{
                check_table(db,"tasks","CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
                let belongs:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=? AND json_extract(json,'$.projectId')=?)",
                    params![task,input.project_id],|r|r.get(0))?;
                if !belongs{return Err(ReadError::Stale);}
            }
            let key=format!("{}:{}",input.project_id,input.task_id.as_deref().unwrap_or("new"));
            let draft:Option<String>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json END FROM code_drafts WHERE draft_key=?",
                [&key],|r|r.get(0)).optional()?;
            let mut bytes=draft.as_ref().map_or(0,|s|s.len());
            let mut stmt=db.prepare("SELECT id,CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json END FROM saved_prompts WHERE owner_key=? ORDER BY rowid DESC LIMIT 21")?;
            let mut rows=stmt.query([&key])?;
            let mut entries=Vec::new();
            while let Some(row)=rows.next()?{
                let (id,raw)=shelf_entry(row)?;
                bytes+=raw.len()+id.len();
                if entries.len()==20||bytes>512*1024||Instant::now()>=deadline{return Err(ReadError::Compatibility);}
                entries.push((id,raw));
            }
            let shelf=json!({"draft":draft,"entries":entries});
            if serde_json::to_vec(&shelf).map_err(|_|ReadError::Compatibility)?.len()>768*1024{return Err(ReadError::Compatibility);}
            Ok(shelf)
        })
    }
}
