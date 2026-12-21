include!("ordinary_code_destinations.rs");
include!("ordinary_project_overview.rs");

/// Verify only the project directories used by this bounded result. No result
/// leaves the transaction until every selected folder and its parent handles
/// have been checked again after the SQLite reader closes.
impl OrdinarySourceRoots {
    fn read_projected_bootstrap_db<T>(
        &self,
        deadline: Instant,
        read: impl FnOnce(&Connection) -> Result<T, ReadError>,
        owners: impl FnOnce(&T, &Connection) -> Result<Vec<String>, ReadError>,
    ) -> Result<Option<T>, ProfileError> {
        use std::collections::BTreeSet;
        let mut held = Vec::new();
        let value=self.with_bootstrap_db(deadline,|db|{
            check_table(db,"app","CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL)")?;
            check_table(db,"projects","CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            let out=read(db)?;
            let ids:BTreeSet<_>=owners(&out,db)?.into_iter().collect();
            if ids.len()>SIDEBAR_PAGE_SIZE || ids.iter().any(|id|id.is_empty()||id.len()>800||id.contains('\0')){
                return Err(ReadError::Compatibility);
            }
            if !ids.is_empty(){
                let mut stmt=db.prepare("WITH requested AS MATERIALIZED (SELECT value AS id FROM json_each(?1))
                   SELECT x.id,json_extract(p.json,'$.root'),json_extract(j.value,'$.root'),json_extract(p.json,'$.id')
                   FROM app a,json_each(a.json,'$.projects') j
                   JOIN requested x ON x.id=json_extract(j.value,'$.id') LEFT JOIN projects p ON p.id=x.id
                   WHERE a.id=1 AND length(CAST(a.json AS BLOB))<=16777216")?;
                let mut rows=stmt.query([json!(ids).to_string()])?;
                let mut seen=BTreeSet::new();
                while let Some(row)=rows.next()?{
                    if Instant::now()>=deadline {return Err(ReadError::Compatibility);}
                    let id:String=row.get(0)?;let root:String=row.get(1)?;
                    if !seen.insert(id.clone())||row.get::<_,Option<String>>(2)?.as_deref()!=Some(&root)
                        ||row.get::<_,Option<String>>(3)?.as_deref()!=Some(&id){return Err(ReadError::Stale);}
                    held.push(self.open_checked_project_child(&root).map_err(|_|ReadError::Stale)?);
                }
                if seen!=ids{return Err(ReadError::Stale);}
            }
            Ok(out)
        })?;
        for workspace in held {
            Self::revalidate_project_child(&workspace)?;
        }
        self.revalidate()?;
        Ok(value)
    }
    fn read_bootstrap_project_db<T>(
        &self,
        project: &str,
        deadline: Instant,
        read: impl FnOnce(&Connection) -> Result<T, ReadError>,
    ) -> Result<Option<T>, ProfileError> {
        self.read_projected_bootstrap_db(deadline, read, |_, _| Ok(vec![project.to_owned()]))
    }
    pub(in crate::ordinary_profile) fn read_existing_project_snapshot<T>(
        &self,
        project: &str,
        deadline: Instant,
        read: impl FnOnce(&Connection) -> T,
    ) -> Result<Option<T>, ProfileError> {
        self.read_bootstrap_project_db(project, deadline, |db| Ok(read(db)))
    }
    pub(super) fn read_bootstrap_task_db<T>(
        &self,
        task: &str,
        deadline: Instant,
        read: impl FnOnce(&Connection) -> Result<T, ReadError>,
    ) -> Result<Option<T>, ProfileError> {
        self.read_projected_bootstrap_db(deadline,read,|_,db|{
            let project:String=db.query_row("SELECT json_extract(json,'$.projectId') FROM tasks WHERE id=? AND id=json_extract(json,'$.id')",
                [task],|row|row.get(0))?;
            Ok(vec![project])
        })
    }
    pub(crate) fn read_bootstrap_project_page(
        &self,
        anchor: Option<&str>,
        offset: usize,
        revision: Option<&str>,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        self.read_projected_bootstrap_db(
            deadline,
            |db| {
                let (members, meta) = sidebar_project_page(db, anchor, offset, revision, deadline)?;
                let projects: Vec<_> = members
                    .iter()
                    .map(|v| json!({"id":v["id"],"name":v["name"]}))
                    .collect();
                Ok(json!({"projects":projects,"projectPage":meta}))
            },
            sidebar_project_ids,
        )
    }
}
fn sidebar_project_ids(value: &Value, _: &Connection) -> Result<Vec<String>, ReadError> {
    value["projects"]
        .as_array()
        .ok_or(ReadError::Compatibility)?
        .iter()
        .map(|v| sidebar_id(&v["id"]))
        .collect()
}

#[cfg(test)]
#[test]
fn project_continuation_requires_reviewed_revision() {
    let db = Connection::open_in_memory().unwrap();
    assert!(matches!(sidebar_project_page(&db, None, SIDEBAR_PAGE_SIZE, None, Instant::now()), Err(ReadError::Stale)));
}

fn sidebar_project_page(
    db: &Connection,
    anchor: Option<&str>,
    offset: usize,
    revision: Option<&str>,
    deadline: Instant,
) -> Result<(Vec<Value>, Value), ReadError> {
    use sha2::{Digest, Sha256};
    if !offset.is_multiple_of(SIDEBAR_PAGE_SIZE)
        || anchor.is_some() && offset != 0
        || offset > 0 && revision.is_none()
        || anchor.is_some_and(|s| s.is_empty() || s.len() > 800)
        || revision.is_some_and(|s| s.len() != 64)
    {
        return Err(ReadError::Stale);
    }
    let (selected,task):(Option<String>,Option<String>)=db.query_row("SELECT json_extract(json,'$.activeProject.id'),json_extract(json,'$.task.id')
        FROM app WHERE id=1 AND json_type(json,'$.projects')='array' AND length(CAST(json AS BLOB))<=16777216",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let mut stmt=db.prepare("WITH ranks(id,position) AS MATERIALIZED (
         SELECT r.value,MAX(CAST(r.key AS INTEGER)) FROM app,json_each(app.json,'$.sidebarOrder.projects') r
         WHERE app.id=1 AND r.type='text' GROUP BY r.value
       ), members AS MATERIALIZED (
         SELECT json_extract(j.value,'$.id') id,json_extract(j.value,'$.root') root,CAST(j.key AS INTEGER) ordinal
         FROM app,json_each(app.json,'$.projects') j WHERE app.id=1
       )
       SELECT members.id,members.root,json_extract(p.json,'$.name'),json_extract(p.json,'$.id'),json_extract(p.json,'$.root'),
              COUNT(*) OVER(PARTITION BY members.id)
       FROM members LEFT JOIN ranks USING(id) LEFT JOIN projects p ON p.id=members.id
       ORDER BY CASE WHEN NOT EXISTS(SELECT 1 FROM ranks) AND members.id IS ?1 THEN 0 ELSE 1 END,
                ranks.position IS NULL,ranks.position,ordinal")?;
    let mut rows = stmt.query([selected.as_deref()])?;
    let mut digest = Sha256::new();
    for s in [
        selected.as_deref().unwrap_or(""),
        task.as_deref().unwrap_or(""),
    ] {
        digest.update((s.len() as u64).to_le_bytes());
        digest.update(s.as_bytes());
    }
    let mut members = Vec::new();
    let mut start = offset;
    let mut total = 0usize;
    let mut found = false;
    while let Some(row) = rows.next()? {
        if Instant::now() >= deadline {
            return Err(ReadError::Compatibility);
        }
        let id: String = row.get(0)?;
        let root: String = row.get(1)?;
        let name: String = row.get(2)?;
        if id.is_empty()
            || id.len() > 800
            || id.contains('\0')
            || name.len() > 4096
            || root.encode_utf16().count() > MAX_PATH_UNITS
            || row.get::<_, Option<String>>(3)?.as_deref() != Some(&id)
            || row.get::<_, Option<String>>(4)?.as_deref() != Some(&root)
            || row.get::<_, i64>(5)? != 1
        {
            return Err(ReadError::Stale);
        }
        for s in [&id, &root, &name] {
            digest.update((s.len() as u64).to_le_bytes());
            digest.update(s.as_bytes());
        }
        let window = total - total % SIDEBAR_PAGE_SIZE;
        if anchor.is_some() && !found && total.is_multiple_of(SIDEBAR_PAGE_SIZE) {
            members.clear();
        }
        if anchor.is_some() && !found || window == start {
            members.push(json!({"id":id,"name":name,"root":root}));
        }
        if Some(id.as_str()) == anchor {
            start = window;
            found = true;
        }
        total += 1;
    }
    let actual = format!("{:x}", digest.finalize());
    if revision.is_some_and(|v| v != actual)
        || offset > 0 && offset >= total
        || anchor.is_some() && !found
    {
        return Err(ReadError::Stale);
    }
    Ok((
        members,
        json!({"total":total,"start":start,"revision":actual}),
    ))
}
