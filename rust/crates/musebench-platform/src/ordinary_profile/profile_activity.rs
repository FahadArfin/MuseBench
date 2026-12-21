impl OrdinarySourceRoots {
    pub(crate) fn read_profile_activity(
        &self,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        let mut folders = ProjectReadLeases::new(self);
        let result=self.with_bootstrap_db(deadline,|db|{
            check_table(db,"app","CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL)")?;
            check_table(db,"projects","CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            let shape:Option<(i64,i64)>=db.query_row(
                "SELECT json_array_length(json,'$.projects'),json_array_length(json,'$.tasks') FROM app WHERE id=1
                AND json_type(json,'$.projects')='array' AND json_type(json,'$.tasks')='array' AND length(CAST(json AS BLOB))<=16777216",
                [],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            let Some((project_count,0..=8192))=shape else{return Err(ReadError::Compatibility);};
            let project_count=usize::try_from(project_count).map_err(|_|ReadError::Compatibility)?;
            let paged=project_count>SIDEBAR_PAGE_SIZE;

            // Original ProfilePage ranks all saved chats, including archived
            // ones, and breaks ties using the persisted order of the projects.
            let mut project_query=db.prepare("WITH counts AS MATERIALIZED (
                 SELECT json_extract(t.value,'$.projectId') AS id,count(*) AS chats FROM app a,json_each(a.json,'$.tasks') t
                 WHERE a.id=1 GROUP BY json_extract(t.value,'$.projectId')
               )
               SELECT p.id,json_extract(j.value,'$.name'),json_extract(j.value,'$.root'),
                   json_extract(p.json,'$.id'),json_extract(p.json,'$.root'),COUNT(*) OVER(PARTITION BY p.id)
               FROM app a,json_each(a.json,'$.projects') j
               LEFT JOIN projects p ON p.id=json_extract(j.value,'$.id') LEFT JOIN counts c ON c.id=p.id
               WHERE a.id=1 ORDER BY CASE WHEN ?1 THEN coalesce(c.chats,0) ELSE 0 END DESC,CAST(j.key AS INTEGER)")?;
            let mut rows=project_query.query([paged])?;
            let mut projects=Vec::new();
            while let Some(row)=rows.next()?{
                let id:String=row.get(0)?;let name:String=row.get(1)?;let root:String=row.get(2)?;
                if Instant::now()>=deadline||id.is_empty()||id.len()>800||name.is_empty()||name.len()>2048
                    ||row.get::<_,Option<String>>(3)?.as_deref()!=Some(&id)||row.get::<_,Option<String>>(4)?.as_deref()!=Some(&root)
                    ||row.get::<_,i64>(5)?!=1{return Err(ReadError::Compatibility);}
                folders.observe(&id,&root)?;
                if !paged||projects.len()<6{
                    folders.keep_visible(&id);
                    projects.push(json!({"id":id,"name":name}));
                }
            }
            let mut tasks=Vec::new();
            let mut task_query=db.prepare("SELECT json_extract(o.value,'$.projectId'), json_extract(o.value,'$.createdAt'),
                        json_type(o.value,'$.pinned')='true', json_type(o.value,'$.archived')='true'
                 FROM app, json_each(app.json,'$.tasks') o WHERE app.id=1 ORDER BY CAST(o.key AS INTEGER)")?;
            let mut rows=task_query.query([])?;
            while let Some(row)=rows.next()?{
                let project:Option<String>=row.get(0)?;let created:Option<String>=row.get(1)?;
                if Instant::now()>=deadline || project.as_ref().is_some_and(|s|s.len()>800)
                    || created.as_ref().is_some_and(|s|s.len()>128) {return Err(ReadError::Compatibility);}
                tasks.push(json!({"projectId":project, "createdAt":created,"pinned":row.get::<_,Option<bool>>(2)?.unwrap_or(false),"archived":row.get::<_,Option<bool>>(3)?.unwrap_or(false)}));
            }
            let mut source=json!({"projects":projects,"tasks":tasks});
            // Optional usage must never prevent loading the chat calendar. Bound the
            // underlying task JSON before extracting receipts from the same snapshot.
            let usage = (|| -> Option<(u64,usize)> {
                let mut query=db.prepare("SELECT DISTINCT t.id,length(CAST(t.json AS BLOB))
                    FROM app a,json_each(a.json,'$.tasks') j JOIN tasks t ON t.id=json_extract(j.value,'$.id')
                    WHERE a.id=1").ok()?;
                let mut bytes=0u64;
                let mut count=0;
                let mut total=0u64;
                let mut lookup=db.prepare("SELECT json_extract(json,'$.nativeUsage') FROM tasks
                    WHERE id=?1 AND json_extract(json,'$.id')=?1 AND json_type(json,'$.nativeUsage')='object'
                    AND length(CAST(json_extract(json,'$.nativeUsage') AS BLOB))<=65536").ok()?;
                let mut records=query.query([]).ok()?;
                while let Some(record)=records.next().ok()? {
                    let id:String=record.get(0).ok()?;
                    let size=u64::try_from(record.get::<_,i64>(1).ok()?).ok()?;
                    bytes=bytes.checked_add(size)?;
                    if size>16777216 || bytes>134217728 || Instant::now()>=deadline {return None;}
                    let raw:Option<String>=lookup.query_row([id],|r|r.get(0)).optional().ok()?;
                    let Some(receipt)=raw.and_then(|s|serde_json::from_str(&s).ok())
                        .and_then(|v|saved_history::saved_reports::saved_usage(&v)) else {continue;};
                    total=total.checked_add(receipt["inputTokens"].as_u64()?)?
                        .checked_add(receipt["outputTokens"].as_u64()?)?;
                    count+=1;
                }
                (count>0).then_some((total,count))
            })();
            if let Some((total,count))=usage {
                source["reportedTokens"]=json!(total);
                source["reportCount"]=json!(count);
            }
            if paged{source["projectCount"]=json!(project_count);}
            Ok(source)
        })?;
        if result.is_some() {
            folders.finish(deadline)?;
        }
        Ok(result)
    }
}
