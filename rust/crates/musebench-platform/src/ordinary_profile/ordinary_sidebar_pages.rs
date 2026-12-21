const SIDEBAR_PAGE_SIZE: usize = 100;

struct SidebarTaskPage {
    ids: Vec<Value>,
    start: usize,
    total: usize,
    revision: String,
}

#[cfg(test)]
#[test]
fn task_continuation_requires_reviewed_revision() {
    let db = Connection::open_in_memory().unwrap();
    assert!(matches!(sidebar_task_page(&db, "project", None, false, SIDEBAR_PAGE_SIZE, None, Instant::now()), Err(ReadError::Stale)));
}
impl SidebarTaskPage {
    fn metadata(&self, project: &str) -> Value {
        json!({"projectId":project,"start":self.start,"total":self.total,"revision":self.revision})
    }
}

/// Scan only the selected project's ordered identifiers and timestamps. Up to
/// two pages of identities are retained while locating a selected chat.
/// Task transcripts and other rows are read only for the final visible page.
fn sidebar_task_page(
    db: &Connection,
    project: &str,
    anchor: Option<&str>,
    required_anchor: bool,
    offset: usize,
    revision: Option<&str>,
    deadline: Instant,
) -> Result<SidebarTaskPage, ReadError> {
    use sha2::{Digest, Sha256};
    if !offset.is_multiple_of(SIDEBAR_PAGE_SIZE)
        || anchor.is_some() && offset != 0
        || offset > 0 && revision.is_none()
        || revision.is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(ReadError::Stale);
    }
    let mut query=db.prepare("WITH ranks(id,position) AS MATERIALIZED (
          SELECT ord.value,MAX(CAST(ord.key AS INTEGER))
          FROM app,json_each(app.json,'$.sidebarOrder') section,json_each(CASE WHEN section.type='array' THEN section.value ELSE '[]' END) ord
          WHERE app.id=1 AND section.key='project:'||?1 AND section.type='array' AND ord.type='text'
          GROUP BY ord.value
        ), members AS MATERIALIZED (
          SELECT json_extract(row.value,'$.id') id,coalesce(json_extract(row.value,'$.updatedAt'),'') stamp, CAST(row.key AS INTEGER) ordinal
          FROM app,json_each(app.json,'$.tasks') row WHERE app.id=1 AND json_extract(row.value,'$.projectId')=?1
            AND coalesce(json_extract(row.value,'$.archived'),0)<>1
        )
        SELECT members.id,stamp,COUNT(*) OVER(PARTITION BY members.id)
        FROM members LEFT JOIN ranks ON ranks.id=members.id
        ORDER BY ranks.position IS NULL,ranks.position,stamp DESC,ordinal")?;
    let mut rows = query.query([project])?;
    let mut hash = Sha256::new();
    // A page also belongs to the retained folder and the persisted selection
    // that was current when this list was presented.
    let binding:(Option<String>,Option<String>,Option<String>)=db.query_row(
        "SELECT json_extract(p.json,'$.root'),json_extract(a.json,'$.activeProject.id'),json_extract(a.json,'$.task.id')
         FROM app a LEFT JOIN projects p ON p.id=?1 WHERE a.id=1",
        [project],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    for part in [Some(project),binding.0.as_deref(),binding.1.as_deref(),binding.2.as_deref()] {
        match part {
            Some(s)=>{hash.update([1]);hash.update((s.len() as u64).to_le_bytes()); hash.update(s.as_bytes());}
            None=>hash.update([0]),
        }
    }
    let mut first = Vec::new();
    let mut window = Vec::new();
    let mut total = 0usize;
    let mut start = offset;
    let mut anchored = false;
    while let Some(row) = rows.next()? {
        if Instant::now() >= deadline {
            return Err(ReadError::Compatibility);
        }
        let id: String = row.get(0)?;
        let stamp: String = row.get(1)?;
        if id.is_empty()
            || id.len() > 800
            || id.contains('\0')
            || stamp.len() > 256
            || row.get::<_, i64>(2)? != 1
        {
            return Err(ReadError::Stale);
        }
        for s in [&id, &stamp] {
            hash.update((s.len() as u64).to_le_bytes());
            hash.update(s.as_bytes());
        }
        let page = total - total % SIDEBAR_PAGE_SIZE;
        if anchor.is_some() {
            if total < SIDEBAR_PAGE_SIZE {
                first.push(Value::String(id.clone()));
            }
            if !anchored && total.is_multiple_of(SIDEBAR_PAGE_SIZE) {
                window.clear();
            }
            if !anchored || page == start {
                window.push(Value::String(id.clone()));
            }
            if Some(id.as_str()) == anchor {
                anchored = true;
                start = page;
            }
        } else if page == start {
            window.push(Value::String(id));
        }
        total += 1;
    }
    let actual = format!("{:x}", hash.finalize());
    if revision.is_some_and(|v| v != actual)
        || offset > 0 && offset >= total
        || required_anchor && !anchored
    {
        return Err(ReadError::Stale);
    }
    if anchor.is_some() && !anchored {
        start = 0;
        window = first;
    }
    Ok(SidebarTaskPage {
        ids: window,
        start,
        total,
        revision: actual,
    })
}

impl OrdinarySourceRoots {
    pub(crate) fn read_bootstrap_task_page(
        &self,
        project: &str,
        anchor: Option<&str>,
        offset: usize,
        revision: Option<&str>,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        if project.is_empty()
            || project.len() > 800
            || project.contains('\0')
            || anchor.is_some_and(|s| s.is_empty() || s.len() > 800)
        {
            return Err(ProfileError::InvalidRequest);
        }
        self.read_bootstrap_project_db(project,deadline,|db|{
            check_table(db,"tasks","CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            let page=sidebar_task_page(db,project,anchor,anchor.is_some(),offset,revision,deadline)?;
            let rows=snapshot_task_rows(db,&page.ids,Some(project),deadline,&mut (384*1024))?;
            Ok(json!({"tasks":rows,"chatPage":page.metadata(project)}))
        })
    }
}
