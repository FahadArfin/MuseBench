// Read only the public sidebar fields. In particular, task messages, saved prompts,
// and project filesystem contents never cross the worker boundary in this read.
impl OrdinarySourceRoots {
    pub(crate) fn interactive_msp_seeded(&self, project:&str, task:&str, root:&str, expected:Option<&str>, deadline:Instant)->Result<Option<bool>,ProfileError>{
        let value=self.read_bootstrap_project_db(project,deadline,|db|{
            check_table(db,"projects","CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            check_table(db,"tasks","CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            let seen:Option<i64>=db.query_row(
                "SELECT COALESCE(json_type(t.json,'$.nativeSession.seeded')='true',0)
                  FROM app a JOIN projects p ON p.id=?1 JOIN tasks t ON t.id=?2 AND json_extract(t.json,'$.projectId')=p.id
                  WHERE a.id=1 AND json_extract(a.json,'$.activeProject.id')=?1 AND json_extract(a.json,'$.activeProject.root')=?3
                    AND json_extract(a.json,'$.task.id')=?2 AND json_extract(t.json,'$.id')=?2
                    AND json_extract(a.json,'$.runtime.sessionId') IS NULL AND json_extract(a.json,'$.runtime.status') IN ('unavailable','disconnected')
                    AND coalesce(json_extract(a.json,'$.busy'),0)=0 AND coalesce(json_extract(t.json,'$.archived'),0)=0
                    AND json_extract(p.json,'$.id')=p.id AND json_extract(p.json,'$.root')=?3
                    AND json_extract(t.json,'$.mode')='muse' AND COALESCE(json_extract(a.json,'$.runtime.permissionVerified'),0)=0
                    AND COALESCE(json_extract(a.json,'$.runtime.liveVerified'),0)=0
                    AND EXISTS (SELECT 1 FROM json_each(a.json,'$.tasks') x WHERE json_extract(x.value,'$.id')=t.id AND json_extract(x.value,'$.projectId')=p.id)
                    AND EXISTS (SELECT 1 FROM json_each(a.json,'$.projects') x WHERE json_extract(x.value,'$.id')=p.id AND json_extract(x.value,'$.root')=?3)
                    AND ((?4 IS NULL AND coalesce(json_type(t.json,'$.nativeSession'),'null')='null'
                                      AND coalesce(json_type(a.json,'$.task.nativeSession'),'null')='null')
                      OR (?4 IS NOT NULL AND json_extract(t.json,'$.nativeSession.id')=?4
                          AND json_extract(t.json,'$.nativeSession.root')=?3 AND json_extract(t.json,'$.nativeSession.transport')='msp'
                          AND json_extract(t.json,'$.nativeSession.status') IN ('ready','running','needs-recovery') AND json_type(t.json,'$.nativeSession.fullAccess')='true'
                          AND json_type(t.json,'$.nativeSession.workspaceTools')='false'
                          AND json_extract(t.json,'$.nativeSession')=json_extract(a.json,'$.task.nativeSession')
                          AND NOT EXISTS(SELECT 1 FROM json_each(t.json,'$.nativeSession') WHERE key NOT IN('id','root','transport','status','fullAccess','workspaceTools','seeded'))))",
                params![project,task,root,expected],|r|r.get(0)).optional()?;
            Ok(json!(seen.map(|n|n==1)))
        })?;
        Ok(value.and_then(|v|v.as_bool()))
    }
    pub(crate) fn selected_probe_root(&self, project:&str, task:&str, deadline:Instant) -> Result<Option<String>,ProfileError> {
        self.probe_root_in(project, task, deadline, false)
    }
    pub(crate) fn saved_probe_root(&self, project: &str, task: &str, deadline: Instant) -> Result<Option<String>, ProfileError> {
        self.probe_root_in(project, task, deadline, true)
    }
    pub(crate) fn saved_msp_session(&self, project: &str, task: &str, root: &str, deadline: Instant) -> Result<Option<String>, ProfileError> {
        let result = self.read_bootstrap_project_db(project,deadline, |db| {
            check_table(db,"tasks","CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            let id: Option<String> = db.query_row(
                "SELECT json_extract(t.json,'$.nativeSession.id') FROM app a JOIN tasks t ON t.id=?2
                 WHERE a.id=1 AND json_extract(a.json,'$.activeProject.id')=?1
                   AND json_extract(a.json,'$.activeProject.root')=?3
                   AND json_extract(a.json,'$.task.id')=t.id AND json_extract(t.json,'$.id')=t.id
                   AND json_extract(t.json,'$.projectId')=?1 AND json_extract(t.json,'$.mode')='muse'
                   AND coalesce(json_extract(t.json,'$.archived'),0)=0 AND json_extract(a.json,'$.busy')=0
                   AND json_extract(a.json,'$.runtime.sessionId') IS NULL
                   AND json_extract(a.json,'$.runtime.status') IN ('unavailable','disconnected')
                   AND json_extract(a.json,'$.task.nativeSession')=json_extract(t.json,'$.nativeSession')
                   AND json_type(t.json,'$.nativeSession.id')='text' AND json_extract(t.json,'$.nativeSession.root')=?3
                   AND json_extract(t.json,'$.nativeSession.transport')='msp' AND json_extract(t.json,'$.nativeSession.status')='ready'
                   AND json_type(t.json,'$.nativeSession.fullAccess')='true' AND json_type(t.json,'$.nativeSession.workspaceTools')='false'
                   AND NOT EXISTS(SELECT 1 FROM json_each(t.json,'$.nativeSession') WHERE key NOT IN
                      ('id','root','transport','status','fullAccess','workspaceTools','seeded'))",
                params![project,task,root], |row| row.get(0)).optional()?;
            Ok(json!(id))
        })?;
        Ok(result.and_then(|v| v.as_str().filter(|s|!s.is_empty() && s.encode_utf16().count()<=200 && !s.chars().any(char::is_control)).map(str::to_owned)))
    }
    fn probe_root_in(&self, project: &str, task: &str, deadline: Instant, saved: bool) -> Result<Option<String>, ProfileError> {
        let read = |db: &Connection| {
            check_table(db,"projects","CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            check_table(db,"tasks","CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            check_table(db,"app","CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL)")?;
            let root:Option<String>=db.query_row(
                "SELECT json_extract(p.json,'$.root') FROM app a JOIN projects p ON p.id=?1 JOIN tasks t ON t.id=?2
                 WHERE a.id=1 AND json_extract(a.json,'$.activeProject.id')=p.id AND json_extract(a.json,'$.task.id')=t.id
                   AND json_extract(a.json,'$.activeProject.root')=json_extract(p.json,'$.root')
                   AND json_extract(p.json,'$.id')=p.id AND json_extract(t.json,'$.id')=t.id
                   AND json_extract(t.json,'$.projectId')=p.id AND json_extract(t.json,'$.mode')='muse'
                   AND coalesce(json_extract(t.json,'$.archived'),0)=0 AND json_extract(a.json,'$.busy')=0
                   AND coalesce(json_extract(a.json,'$.runtime.permissionVerified'),0)=0
                   AND coalesce(json_extract(a.json,'$.runtime.liveVerified'),0)=0
                   AND json_extract(a.json,'$.runtime.sessionId') IS NULL
                   AND json_extract(a.json,'$.runtime.status') IN ('unavailable','disconnected')
                   AND EXISTS (SELECT 1 FROM json_each(a.json,'$.tasks') x WHERE json_extract(x.value,'$.id')=t.id
                       AND json_extract(x.value,'$.projectId')=p.id)
                   AND EXISTS (SELECT 1 FROM json_each(a.json,'$.projects') x WHERE json_extract(x.value,'$.id')=p.id
                       AND json_extract(x.value,'$.root')=json_extract(p.json,'$.root'))",
                params![project,task],|r|r.get(0)).optional()?;
            Ok(json!(root))
        };
        let result = if saved { self.read_bootstrap_project_db(project,deadline, read)? } else { self.read_controller_snapshot(deadline, read)? };
        Ok(result.and_then(|v|v.as_str().map(str::to_owned)))
    }
}

fn snapshot_pick(source: &Value, keys: &[&str]) -> Value {
    let mut object = serde_json::Map::new();
    for &key in keys {
        if let Some(value) = source.get(key) {
            object.insert(key.into(), value.clone());
        }
    }
    Value::Object(object)
}

// The controller normalizes saved workflows before exposing them. Only admit
// already-canonical rows here so historical/future shapes use that same owner.
pub(super) fn supported_workflows(value: &str) -> Option<Vec<Value>> { snapshot_workflows(value).ok() }
fn legacy_sidebar_defaults(memories: Option<String>, workflows: Option<String>) -> Result<(String, Vec<Value>), ReadError> {
    let workflows = match workflows {
        Some(value) => snapshot_workflows(&value)?,
        None => {
            let defaults = super::fresh_controller::default_workflows().map_err(|_| ReadError::Compatibility)?;
            snapshot_workflows(&serde_json::to_string(&defaults).map_err(|_| ReadError::Compatibility)?)?
        }
    };
    Ok((memories.unwrap_or_default(), workflows))
}

fn snapshot_workflows(value: &str) -> Result<Vec<Value>, ReadError> {
    use musebench_core::ordinary_code_protocol::OrdinaryCodeWorkflowSaveParamsWorkflow as Workflow;
    use std::collections::BTreeSet;
    let workflows: Vec<Value> =
        serde_json::from_str(value).map_err(|_| ReadError::Compatibility)?;
    let mut ids = BTreeSet::new();
    let bounded = |s: &str, limit| !musebench_core::msp_handshake::source_trim(s).is_empty() && s.encode_utf16().count() <= limit;
    let canonical = |s: &str, limit| {
        bounded(s, limit) && musebench_core::msp_handshake::source_trim(s) == s
    };
    if workflows.len() > 30 {
        return Err(ReadError::Compatibility);
    }
    for value in &workflows {
        let w: Workflow =
            serde_json::from_value(value.clone()).map_err(|_| ReadError::Compatibility)?;
        if serde_json::to_value(&w).map_err(|_| ReadError::Compatibility)? != *value
            || !bounded(&w.id, 100)
            || !w
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            || !ids.insert(w.id)
            || !canonical(&w.title, 100)
            || w.scope.len() > 20
            || w.scope.iter().any(|s| {
                !bounded(s, 200)
                    || s.contains(['\\', ':'])
                    || s.split('/').any(|part| part.is_empty() || part == "..")
            })
            || !(1..=10).contains(&w.checks.len())
            || w.checks.iter().any(|s| !canonical(s, 500))
            || !(1..=4).contains(&w.phases.len())
        {
            return Err(ReadError::Compatibility);
        }
        for phase in w.phases {
            if !canonical(&phase.title, 100) || !canonical(&phase.instructions, 3000) {
                return Err(ReadError::Compatibility);
            }
            if let Some(checks) = phase.required_checks {
                let mut unique = BTreeSet::new();
                if !(1..=8).contains(&checks.len())
                    || checks.iter().any(|s| {
                        let mut bytes = s.bytes();
                        s.len() > 100
                            || !bytes
                                .next()
                                .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
                            || !bytes.all(|b| b.is_ascii_alphanumeric() || b"_:.-".contains(&b))
                            || !unique.insert(s)
                    })
                {
                    return Err(ReadError::Compatibility);
                }
            }
        }
    }
    Ok(workflows)
}

enum SidebarMembers {
    // Worker-provided IDs must match every public member.
    Complete,
    // Ordered IDs were read from this same held SQLite transaction.
    SelectedPage,
    LargeProjectPage,
}
fn sidebar_id(value:&Value)->Result<String,ReadError>{
    match value.as_str(){
        Some(s) if !s.is_empty()&&s.len()<=800&&!s.contains('\0')=>Ok(s.to_owned()),
        _=>Err(ReadError::Stale),
    }
}
fn snapshot_task_rows(db:&Connection,tasks:&[Value],project_for_tasks:Option<&str>,deadline:Instant,budget:&mut usize)->Result<Vec<Value>,ReadError>{
    let mut task_rows=Vec::with_capacity(tasks.len());
    // Extract only the public scalar fields. Neither older nested records nor
    // large transcripts and tool outputs are materialized in the Rust heap.
    let mut task_query=db.prepare("SELECT (SELECT json_group_object(e.key,json(CASE e.type WHEN 'true' THEN 'true' WHEN 'false' THEN 'false' ELSE json_quote(e.value) END)) FROM json_each(tasks.json) e WHERE e.key IN ('id','projectId','title','mode','createdAt','updatedAt','acceptedRevision','pinned','archived','archivedAt','runtimeComplete')) FROM tasks WHERE id=? AND length(CAST(json AS BLOB))<=16777216")?;
    for owner in tasks {
        if Instant::now() >= deadline {
            return Err(ReadError::Compatibility);
        }
        let key = sidebar_id(owner)?;
        let raw: String = task_query
            .query_row([&key], |row| row.get(0))
            .optional()?
            .ok_or(ReadError::Compatibility)?;
        if raw.len() > 524288 {
            return Err(ReadError::Compatibility);
        }
        let record: Value = serde_json::from_str(&raw).map_err(|_| ReadError::Compatibility)?;
        if record["id"] != key
            || record["projectId"].as_str() != project_for_tasks
            || record["archived"] == true
        {
            return Err(ReadError::Stale);
        }
        let mut result = snapshot_pick(
            &record,
            &[
                "id",
                "projectId",
                "title",
                "mode",
                "createdAt",
                "updatedAt",
                "acceptedRevision",
            ],
        );
        for flag in ["pinned", "archived", "runtimeComplete"] {
            result[flag] = Value::Bool(record[flag] == true);
        }
        result["archivedAt"] = record["archivedAt"].clone();
        *budget = budget
            .checked_sub(result.to_string().len())
            .ok_or(ReadError::Compatibility)?;
        task_rows.push(result);
    }
    Ok(task_rows)
}

fn snapshot_sidebar(
    db: &Connection,
    scope: &Value,
    deadline: Instant,
    membership: SidebarMembers,
) -> Result<Value, ReadError> {
    check_table(
        db,
        "app",
        "CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL)",
    )?;
    check_table(
        db,
        "projects",
        "CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)",
    )?;
    check_table(
        db,
        "tasks",
        "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)",
    )?;
    let projects = scope["projects"].as_array().ok_or(ReadError::Stale)?;
    let tasks = scope["tasks"].as_array().ok_or(ReadError::Stale)?;
    if projects.len() > 100 || tasks.len() > 100 {
        return Err(ReadError::Compatibility);
    }
    let app:Option<(Option<String>,Option<String>,Option<String>,Option<String>)>=db.query_row(
        "SELECT json_extract(json,'$.activeProject.id'), json_extract(json,'$.task.id'), json_extract(json,'$.memories'), json_extract(json,'$.workflows') FROM app WHERE id=1 AND json_type(json,'$.projects')='array' AND json_type(json,'$.tasks')='array' AND (json_type(json,'$.memories')='text' OR json_type(json,'$.memories') IS NULL) AND (json_type(json,'$.workflows')='array' OR json_type(json,'$.workflows') IS NULL) AND length(CAST(json AS BLOB))<=16777216",[],
        |row|Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?))).optional()?;
    let (project, task, memories, workflows) = app.ok_or(ReadError::Compatibility)?;
    if project.as_deref() != scope["active"]["projectId"].as_str()
        || task.as_deref() != scope["active"]["taskId"].as_str()
    {
        return Err(ReadError::Stale);
    }
    // tables can retain rows no longer present in the sidebar. Verify membership
    // against the same app revision before reading a requested ID.
    let expected_projects = projects
        .iter()
        .map(|p| sidebar_id(&p["id"]))
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    let project_for_tasks = project.as_deref();
    if project_for_tasks.is_some_and(|id| !expected_projects.contains(id)) {
        return Err(ReadError::Stale);
    }
    let expected_tasks = tasks
        .iter()
        .map(sidebar_id)
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    if expected_projects.len() != projects.len()
        || expected_tasks.len() != tasks.len()
    {
        return Err(ReadError::Stale);
    }
    if matches!(membership, SidebarMembers::Complete) {
    let actual_projects:std::collections::BTreeSet<String>=db.prepare("SELECT json_extract(p.value,'$.id') FROM app, json_each(app.json,'$.projects') p WHERE app.id=1 LIMIT 101")?
        .query_map([],|row|row.get(0))?.collect::<Result<_,_>>()?;
        if actual_projects!=expected_projects{return Err(ReadError::Stale);}

        let actual_tasks:std::collections::BTreeSet<String>=db.prepare("SELECT json_extract(t.value,'$.id') FROM app, json_each(app.json,'$.tasks') t WHERE app.id=1 AND json_extract(t.value,'$.projectId')=? AND coalesce(json_extract(t.value,'$.archived'),0)<>1 LIMIT 101")?
            .query_map([project_for_tasks],|row|row.get(0))?.collect::<Result<_,_>>()?;
        if expected_tasks != actual_tasks { return Err(ReadError::Stale); }
    }
    // Original controller supplies these defaults when the keys are absent.
    // Explicit null or another type is still rejected by the query above.
    let (memories, workflows) = legacy_sidebar_defaults(memories, workflows)?;
    if memories.encode_utf16().count() > 1500 {
        return Err(ReadError::Compatibility);
    }
    let mut project_rows = Vec::new();
    let mut budget = 384 * 1024usize;
    let mut project_query =
        db.prepare("SELECT json FROM projects WHERE id=? AND length(CAST(json AS BLOB))<=524288")?;
    let mut scripts_query =
        db.prepare("SELECT key,value,type FROM json_each(?,'$.scripts') ORDER BY id")?;
    for owner in projects {
        if Instant::now() >= deadline {
            return Err(ReadError::Compatibility);
        }
        let key = sidebar_id(&owner["id"])?;
        if matches!(membership,SidebarMembers::LargeProjectPage){
            let summary=json!({"id":key,"name":owner["name"]});
            budget=budget.checked_sub(summary.to_string().len()).ok_or(ReadError::Compatibility)?;
            project_rows.push(summary);
            continue;
        }
        let raw: String = project_query
            .query_row([&key], |row| row.get(0))
            .optional()?
            .ok_or(ReadError::Compatibility)?;
        let record: Value = serde_json::from_str(&raw).map_err(|_| ReadError::Compatibility)?;
        if record["id"] != key || record["root"] != owner["root"] {
            return Err(ReadError::Stale);
        }
        let mut result = snapshot_pick(
            &record,
            &[
                "id",
                "name",
                "demo",
                "branch",
                "repositoryUrl",
                "instructions",
                "validationScripts",
            ],
        );
        let mut scripts = Vec::new();
        let mut rows = scripts_query.query([&raw])?;
        while let Some(row) = rows.next()? {
            if row.get::<_, String>(2)? != "text" || scripts.len() >= 100 {
                return Err(ReadError::Compatibility);
            }
            scripts.push(json!({"name":row.get::<_,String>(0)?,"command":row.get::<_,String>(1)?}));
        }
        result["scripts"] = Value::Array(scripts);
        result["lessons"] = match record.get("lessons") {
            None | Some(Value::Null) => json!([]),
            Some(Value::Array(rows)) => Value::Array(
                rows.iter()
                    .map(|row| {
                        snapshot_pick(
                            row,
                            &[
                                "id",
                                "title",
                                "text",
                                "applicability",
                                "status",
                                "sourceTaskId",
                                "sourceMessageId",
                                "createdAt",
                                "updatedAt",
                            ],
                        )
                    })
                    .collect(),
            ),
            _ => return Err(ReadError::Compatibility),
        };
        budget = budget
            .checked_sub(result.to_string().len())
            .ok_or(ReadError::Compatibility)?;
        project_rows.push(result);
    }
    let task_rows=snapshot_task_rows(db,tasks,project_for_tasks,deadline,&mut budget)?;
    let result = json!({"projects":project_rows,"tasks":task_rows,"memories":memories,"workflows":workflows});
    if result.to_string().len() > 480 * 1024 {
        return Err(ReadError::Compatibility);
    }
    Ok(result)
}

impl OrdinarySourceRoots {
    pub(crate) fn read_code_snapshot(
        &self,
        scope: &Value,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        self.read_controller_snapshot(deadline, |db| snapshot_sidebar(db, scope, deadline, SidebarMembers::Complete))
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_workflow_text_uses_ecmascript_canonical_whitespace() {
    let mut workflows=super::fresh_controller::default_workflows().unwrap();
    workflows[0]["title"]=json!("\u{85}Review\u{85}");
    workflows[0]["checks"][0]=json!("\u{85}Check\u{85}");
    workflows[0]["phases"][0]["instructions"]=json!("\u{85}Inspect\u{85}");
    assert!(snapshot_workflows(&workflows.to_string()).is_ok());
    workflows[0]["title"]=json!("\u{feff}Review");
    assert!(snapshot_workflows(&workflows.to_string()).is_err());
    workflows[0]["title"]=json!("Review\u{00a0}");
    assert!(snapshot_workflows(&workflows.to_string()).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn legacy_sidebar_missing_preferences_use_original_controller_defaults() {
    let (memories, workflows) = legacy_sidebar_defaults(None, None).unwrap();
    assert!(memories.is_empty());
    assert_eq!(Value::Array(workflows), super::fresh_controller::default_workflows().unwrap());
    assert!(legacy_sidebar_defaults(Some("keep".into()), Some("null".into())).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn legacy_sidebar_null_is_distinct_from_absent_fields() {
    let db = Connection::open_in_memory().unwrap();
    let absent: (bool, bool) = db.query_row(
        "SELECT json_type(?1,'$.memories') IS NULL, json_type(?1,'$.workflows') IS NULL",
        [r#"{}"#], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
    let explicit: (bool, bool) = db.query_row(
        "SELECT json_type(?1,'$.memories') IS NULL, json_type(?1,'$.workflows') IS NULL",
        [r#"{"memories":null,"workflows":null}"#], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
    assert_eq!(absent, (true, true));
    assert_eq!(explicit, (false, false));
}
