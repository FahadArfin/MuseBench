fn included_chat(archived: bool, pinned: bool, include_archived: bool, pinned_only: bool) -> bool {
    (!archived || include_archived) && (!pinned_only || pinned)
}

#[cfg(test)]
#[test]
fn pinned_filter_respects_archive_scope() {
    assert!(included_chat(false, true, false, true));
    assert!(!included_chat(false, false, true, true));
    assert!(!included_chat(true, true, false, true));
    assert!(included_chat(true, true, true, true));
    assert!(included_chat(false, false, false, false));
}

impl OrdinarySourceRoots {
    // Project history and imported copies have separate ownership and search.
    pub(crate) fn search_bootstrap_project_chats(
        &self,
        query: &str,
        include_archived: bool,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        let mut page=self.search_chat_catalog(query,include_archived,None,None,0,None,false,false,deadline)?;
        if let Some(map)=page.as_mut().and_then(Value::as_object_mut) {
            map.remove("start");
            map.remove("revision");
            for row in map.get_mut("items").and_then(Value::as_array_mut).into_iter().flatten() {
                if let Some(item) = row.as_object_mut() {
                    for key in ["messageRevision", "matchText", "matchOffset"] { item.remove(key); }
                }
            }
        }
        Ok(page)
    }
    pub(crate) fn search_chat_page(
        &self, query:&str, include_archived:bool, scope:Option<&str>, exact:Option<&str>,
        start:usize, expected:Option<&str>, pinned_only:bool, deadline:Instant,
    ) -> Result<Option<Value>,ProfileError>{
        self.search_chat_catalog(query, include_archived, scope, exact, start, expected,
            cfg!(feature = "standalone-image") && exact.is_none(), pinned_only, deadline)
    }
    fn search_chat_catalog(
        &self, query:&str, include_archived:bool, scope:Option<&str>, exact:Option<&str>,
        start:usize, expected:Option<&str>, unarchived_review:bool, pinned_only:bool, deadline:Instant,
    ) -> Result<Option<Value>,ProfileError>{
        use sha2::{Digest,Sha256};
        if query.contains('\0') || query.encode_utf16().count() > 200
            || start>25000 || start%100!=0 || start!=0 && expected.is_none()
            || exact.is_some() && (start!=0 || scope.is_none() && (!query.is_empty() || exact.is_none_or(|id|
                !(1..=200).contains(&id.len()) || !id.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-')))))
            || [scope,exact].into_iter().flatten().any(|s|s.is_empty()||s.contains('\0')||s.len()>800) {
            return Err(ProfileError::InvalidRequest);
        }
        let query =
            query.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace());
        let needle = if exact.is_some(){None}else{LiteralQuery::new(query)};
        let mut order=Sha256::new();
        order.update([include_archived as u8]);
        if pinned_only { order.update(b"pinned-only-v1"); }
        for value in [query,scope.unwrap_or_default(),exact.unwrap_or_default()] {
            order.update((value.len() as u64).to_le_bytes());
            order.update(value.as_bytes());
        }
        let mut leases=ProjectReadLeases::new(self);
        let result=self.with_bootstrap_db(deadline,|db|{
            check_table(db,"app","CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL)")?;
            check_table(db,"projects","CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            check_table(db,"tasks","CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            check_table(db,"chat_history",HISTORY_DDL)?;
            let mut stmt=db.prepare("WITH registered AS MATERIALIZED (
                    SELECT json_extract(j.value,'$.id') id,json_extract(j.value,'$.root') root,count(*) members
                    FROM app a,json_each(a.json,'$.projects') j WHERE a.id=1 GROUP BY json_extract(j.value,'$.id')
                ) SELECT t.id,p.id,json_extract(t.json,'$.title'),json_extract(p.json,'$.name'),json_extract(t.json,'$.updatedAt'),
                    coalesce(json_extract(t.json,'$.pinned'),0),coalesce(json_extract(t.json,'$.archived'),0),
                    json_extract(s.value,'$.title') IS json_extract(t.json,'$.title')
                    AND json_extract(s.value,'$.updatedAt') IS json_extract(t.json,'$.updatedAt')
                    AND coalesce(json_extract(s.value,'$.pinned'),0)=coalesce(json_extract(t.json,'$.pinned'),0)
                    AND coalesce(json_extract(s.value,'$.archived'),0)=coalesce(json_extract(t.json,'$.archived'),0)
                    AND json_extract(s.value,'$.projectId')=json_extract(t.json,'$.projectId')
                    AND json_extract(t.json,'$.id')=t.id AND json_extract(p.json,'$.id')=p.id
                    AND u.members=1 AND u.root=json_extract(p.json,'$.root'),u.root,
                    coalesce(json_type(s.value,'$.archived')='false'
                      AND json_type(s.value,'$.pinned')='false'
                      AND json_extract(s.value,'$.archivedAt') IS NULL
                      AND json_type(s.value,'$.runtimeBusy')='false'
                      AND json_extract(a.json,'$.task.id') IS NOT t.id,0)
                FROM app a,json_each(a.json,'$.tasks') s LEFT JOIN tasks t ON t.id=json_extract(s.value,'$.id') AND length(CAST(t.json AS BLOB))<=16777216
                LEFT JOIN projects p ON p.id=json_extract(s.value,'$.projectId') AND length(CAST(p.json AS BLOB))<=524288 LEFT JOIN registered u ON u.id=p.id WHERE a.id=1 AND length(CAST(a.json AS BLOB))<=16777216
                AND (?1 IS NULL OR json_extract(s.value,'$.projectId')=?1)
                AND (?2 IS NULL OR json_extract(s.value,'$.id')=?2)
                ORDER BY coalesce(json_extract(t.json,'$.pinned'),0) DESC,json_extract(t.json,'$.updatedAt') DESC,t.rowid DESC LIMIT 25001")?;
            let mut rows=stmt.query([scope,exact])?;
            let mut budget=SearchBudget{rows:25000,bytes:24*1024*1024,output:320*1024,deadline};
            let mut matches=Vec::new();
            let deletion_source = std::cell::OnceCell::new();
            let mut seen=std::collections::BTreeSet::new();
            let mut total=0usize;
            while let Some(row)=rows.next()? {
                let (id,project,title,name,updated,pinned,archived):(String,String,String,String,String,bool,bool)=
                    (row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?,row.get(6)?);
                if !row.get::<_,bool>(7)? || !seen.insert(id.clone()) {return Err(ReadError::Stale);}
                if seen.len()>25000||id.len()>800||project.len()>800||title.len()>4096||name.len()>4096||updated.len()>128{return Err(ReadError::Compatibility);}
                budget.consume(id.len()+title.len()+name.len())?;
                if !included_chat(archived, pinned, include_archived, pinned_only) {continue;}
                let root:String=row.get(8)?;leases.observe(&project,&root)?;
                let mut hit=None;
                if let Some(q)=&needle {
                    // Compare metadata even for chats without retained messages.
                    hit=search_messages(db,&id,q,false,true,&mut budget)?.1;
                    if hit.is_none()&&!q.contains(&title)&&!q.contains(&name){continue;}
                }
                total+=1;
                for value in [&id,&project,&root,&title,&name,&updated] {
                    order.update((value.len() as u64).to_le_bytes());
                    order.update(value.as_bytes());
                }
                order.update([pinned as u8,archived as u8]);
                if let Some(item)=&hit { order.update(Sha256::digest(item.to_string().as_bytes())); }
                if total<=start || matches.len()>=100 {continue;}
                leases.keep_visible(&project);
                let mut entry=json!({"id":id,"projectId":project,"title":title,"projectName":name,"updatedAt":updated,"archived":archived,"pinned":pinned,
                    "snippet":if needle.as_ref().is_none_or(|q|q.contains(&title)){&title}else{&name}});
                if let Some(hit)=hit {for (k,v) in hit.as_object().ok_or(ReadError::Compatibility)?{entry[k]=v.clone();}}
                // The exact-row rename route and the compatibility list cannot
                // supply a review token for an unarchived chat.
                if !pinned && (archived || unarchived_review && row.get::<_, bool>(9)?) {
                    use super::closed_code_composer::ArchivedChatRemovalReview;
                    let source = deletion_source.get_or_init(|| ArchivedChatRemovalReview::catalog_source(self));
                    let folder = leases.observed.get(&project).ok_or(ReadError::Stale)?.1;
                    if let Some(revision) = source.as_ref().and_then(|source|
                        ArchivedChatRemovalReview::catalog_revision(db, source, folder, &project, &id, archived))
                    {
                        entry["deletionRevision"] = json!(revision);
                    }
                }
                budget.emit(&entry)?;matches.push(entry);
            }
            let revision=format!("{:x}",order.finalize());
            if expected.is_some_and(|r|r!=revision) || start>0 && start>=total {return Err(ReadError::Stale);}
            Ok(json!({"items":matches,"total":total,"start":start,"revision":revision}))
        })?;
        if result.is_some(){leases.finish(deadline)?;}
        Ok(result)
    }
}
