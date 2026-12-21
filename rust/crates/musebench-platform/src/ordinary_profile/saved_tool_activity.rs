const TOOL_ACTIVITY_SQL: &str = "SELECT json_extract(r.value,'$.id'),json_extract(r.value,'$.startedAt'),coalesce(json_extract(r.value,'$.truncated'),0),
                json_extract(i.value,'$.id'),json_extract(i.value,'$.title'),json_extract(i.value,'$.tool'),json_extract(i.value,'$.status'),
                json_extract(i.value,'$.subject'),json_extract(i.value,'$.detail'),json_extract(i.value,'$.output'),coalesce(json_extract(i.value,'$.truncated'),0)
                FROM tasks t, json_each(t.json,'$.runs') r, json_each(r.value,'$.activities') i
                WHERE t.id=?1 AND r.type='object' AND i.type='object' AND i.key<120 AND json_extract(i.value,'$.kind')='tool'
                AND (?3=0 OR json_extract(i.value,'$.status') IN ('failed','cancelled','interrupted'))
                ORDER BY json_extract(r.value,'$.startedAt') DESC,r.key DESC,i.key ASC LIMIT 9 OFFSET ?2";

impl OrdinarySourceRoots {
    pub(crate) fn saved_tool_activity(
        &self,
        project: &str,
        task: &str,
        offset: usize,
        revision: Option<&str>,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        match self.saved_tool_activity_status(project, task, offset, revision, deadline)? {
            Some(Some(page)) => Ok(Some(page)),
            Some(None) => Err(ProfileError::IdentityChanged),
            None => Ok(None),
        }
    }

    // Inner None is reserved for a verified selection or page-revision mismatch.
    // Outer None means no bootstrap database. Other identity failures remain errors.
    pub(crate) fn saved_tool_activity_status(
        &self, project: &str, task: &str, offset: usize, revision: Option<&str>, deadline: Instant,
    ) -> Result<Option<Option<Value>>, ProfileError> {
        self.saved_tool_activity_filtered_status(project, task, offset, revision, deadline, false)
    }

    fn saved_tool_activity_filtered_status(
        &self, project: &str, task: &str, offset: usize, revision: Option<&str>, deadline: Instant,
        failures_only: bool,
    ) -> Result<Option<Option<Value>>, ProfileError> {
        if [project, task]
            .iter()
            .any(|s| s.is_empty() || s.len() > 800)
            || offset > 24_000
            || offset % 8 != 0
            || (offset > 0 && revision.is_none())
        {
            return Err(ProfileError::InvalidRequest);
        }
        self.read_bootstrap_task_db(task,deadline,|db|{
            valid_member(db,task)?;
            let selected:Option<String>=db.query_row("SELECT json_extract(t.json,'$.updatedAt') FROM app a JOIN tasks t ON t.id=?2 WHERE a.id=1
                AND json_extract(t.json,'$.projectId')=?1 AND json_extract(a.json,'$.activeProject.id')=?1
                AND json_extract(a.json,'$.task.id')=?2 AND json_extract(a.json,'$.task.projectId')=?1
                AND json_extract(t.json,'$.updatedAt')=json_extract(a.json,'$.task.updatedAt')",
                params![project,task],|r|r.get(0)).optional()?;
            let Some(revision_now)=selected else { return Ok(None); };
            if revision.is_some_and(|old|old!=revision_now){return Ok(None);}
            // Ignore private/unknown historical fields. The text originates in the public
            // activity projection. Neither a tool subject nor its visible output grants an action.
            let mut stmt=db.prepare(TOOL_ACTIVITY_SQL)?;
            let mut rows=stmt.query(params![task,offset as i64,failures_only])?;let mut items=Vec::new();let mut more=false;
            while let Some(row)=rows.next()? {
                if Instant::now()>=deadline{return Err(ReadError::Compatibility);}
                if items.len()==8 {more=true;break;}
                let field=|n:usize,cap:usize|->Result<&str,ReadError>{
                    let field=row.get_ref(n)?;
                    if field==rusqlite::types::ValueRef::Null{return Ok("");}
                    let text=field.as_str().map_err(|_|ReadError::Compatibility)?;
                    if text.len()>cap*4 || text.encode_utf16().count()>cap{return Err(ReadError::Compatibility);}
                    Ok(text)
                };
                items.push(json!({"run":field(0,1024)?,"startedAt":field(1,100)?,"runTruncated":row.get::<_,bool>(2)?,
                    "id":field(3,1024)?,"title":field(4,160)?,"tool":field(5,160)?,"status":field(6,120)?,"subject":field(7,1200)?,
                    "detail":field(8,1000)?,"output":field(9,6000)?,"truncated":row.get::<_,bool>(10)?}));
            }
            Ok(Some(json!({"revision":revision_now,"offset":offset,"more":more,"rows":items})))
        })
    }
}

// Use the same owned database reader and selection/revision checks as the all
// activity projection; filtering happens before LIMIT/OFFSET in one read.
impl crate::process::OrdinaryWorker {
    pub fn read_failed_tool_activity(profile: Arc<OrdinaryProfile>, project: &str, task: &str,
        offset: usize, revision: Option<&str>, deadline: Instant,
    ) -> Result<Option<Value>, crate::process::SavedToolActivityError> {
        use crate::process::{ProcessError, SavedToolActivityError};
        let roots = OrdinarySourceRoots::prepare(profile)
            .map_err(|_| SavedToolActivityError::Read(ProcessError::Rejected))?;
        match roots.saved_tool_activity_filtered_status(project, task, offset, revision, deadline, true) {
            Ok(Some(Some(page))) => Ok(Some(page)),
            Ok(Some(None)) => Err(SavedToolActivityError::Stale),
            Ok(None) => Ok(None),
            Err(_) => Err(SavedToolActivityError::Read(ProcessError::Rejected)),
        }
    }
}

#[cfg(test)]
#[test]
fn filtered_tool_projection_pages_before_limiting() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)").unwrap();
    let activities: Vec<Value> = (0..20).map(|i| json!({"id":format!("tool-{i}"),"kind":"tool",
        "status":if i % 2 == 0 { "failed" } else { "completed" }})).collect();
    let task = json!({"runs":[{"id":"run","startedAt":"2026-01-01", "activities":activities}]}).to_string();
    db.execute("INSERT INTO tasks(id,json) VALUES(?1,?2)", params!["task",task]).unwrap();
    let page = |offset| {
        let mut stmt = db.prepare(TOOL_ACTIVITY_SQL).unwrap();
        let rows = stmt.query_map(params!["task",offset,true], |row| row.get::<_,String>(3)).unwrap();
        rows.collect::<Result<Vec<_>,_>>().unwrap()
    };
    let first=page(0);
    assert_eq!(first.len(),9); // The ninth item is the next-page sentinel.
    assert_eq!(first[0],"tool-0");
    let second=page(8);
    assert_eq!(second,vec!["tool-16".to_owned(),"tool-18".to_owned()]);
}
