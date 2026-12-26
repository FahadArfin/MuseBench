use super::*;
mod source {
    include!("closed_code_source.rs");
    include!("closed_msp_steering_files.rs");
    pub(super) fn held_checkout_root(r:&OrdinarySourceRoots,w:&OrdinaryModelWorkspace)->Result<File>{held_root(r,w)}
    pub(super) fn copy_entries(parent:&File, deadline:Instant)->Result<BTreeMap<String,bool>>{names(parent,false,deadline)}
    pub(super) fn excluded_from_lookup(name: &str) -> bool { excluded(name) }
}
pub(super) fn source_excluded(name: &str) -> bool { source::excluded_from_lookup(name) }

pub(super) fn steering_sources(roots:&OrdinarySourceRoots,root:&str,refs:&[Value],deadline:Instant)->Result<(Value,String,super::SourceFence)> {
    source::hold_selected(roots,root,refs,deadline)
}
pub struct OrdinarySavedNavigation;
pub(super) fn project_document_root(roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace) -> Result<File> {
    source::held_checkout_root(roots, workspace)
}
#[derive(Copy, Clone)]
enum ChatMode {
    Manual,
    DisconnectedMuse,
}
impl ChatMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::DisconnectedMuse => "muse",
        }
    }
}
enum Operation<'a> {
    Select(Option<&'a str>, Option<&'a str>),
    Create(&'a str, ChatMode, Option<&'a Value>),
}
#[derive(PartialEq, Eq)]
struct Target {
    app: String,
    project: Value,
    task: Option<Value>,
    baseline: Option<Value>,
    baseline_revision: Option<String>,
}
fn json_value(raw: &str) -> Result<Value> {
    // All navigation rows, including the assembled drafts object, are bounded
    // by MEMBERS_LIMIT before retrieval. Check again at the parse boundary.
    if raw.len() > MEMBERS_LIMIT as usize { return Err(Unsupported); }
    serde_json::from_str(raw).map_err(|_| Unsupported)
}

#[cfg(test)]
#[test]
fn navigation_json_rejects_oversize_before_parsing() {
    let limit = MEMBERS_LIMIT as usize;
    let mut raw = String::with_capacity(limit + 1);
    raw.push_str("{}");
    raw.extend(std::iter::repeat(' ').take(limit - 2));
    assert!(json_value(&raw).is_ok());
    raw.push(' ');
    assert!(matches!(json_value(&raw), Err(Unsupported)));
    assert!(matches!(json_value("{"), Err(Unsupported)));
}
fn simple_saved_task(t: &Value) -> bool {
    simple_saved_task_with_goal(t,false)
}
fn simple_saved_task_with_goal(t: &Value,permit_armed:bool) -> bool {
    matches!(t["mode"].as_str(), Some("manual" | "demo" | "muse"))
        && t["requestOrigin"].as_str() == Some("initial")
        && task_edit::supported_goal(&t["goal"],permit_armed)
        && [
            "reviewContract",
            "chatRelation",
            "check",
            "validationRun",
            "nativeSession",
            "nativeUsage",
            "nativeContextUsage",
            "forkedFrom",
        ]
        .iter()
        .all(|k| t[*k].is_null())
        && [
            "runs",
            "shellResults",
            "skillReceipts",
            "checkReceipts",
            "contextCompactions",
            "forkReceipts",
            "steeringReceipts",
            "inputReceipts",
            "childControlReceipts",
            "compactionReceipts",
            "reviewChildren",
        ]
        .iter()
        .all(|k| t[*k].is_null() || t[*k].as_array().is_some_and(Vec::is_empty))
        && (t["promptQueue"].is_null() || t["promptQueue"].as_array().is_some_and(|rows|{
            rows.len()<=5 && rows.iter().all(|r|r["id"].as_str().is_some_and(valid_id)
                &&r["text"].as_str().is_some_and(|s|s.encode_utf16().count()<=16000)
                &&r["delivery"]!="sending"&&r["recentContext"].is_null())
        }))
        && t["messages"].as_array().is_some_and(|rows| {
            rows.len() <= 150
                && rows.iter().all(|row| {
                    row["text"]
                        .as_str()
                        .is_some_and(|s| s.encode_utf16().count() <= 16000)
                        && matches!(row["role"].as_str(), Some("user" | "system" | "assistant"))
                        && row["id"].as_str().is_some_and(valid_id)
                        && ["images", "annotations", "sources", "files"]
                            .iter()
                            .all(|k| {
                                row[*k].is_null() || row[*k].as_array().is_some_and(Vec::is_empty)
                            })
                        && row["outcome"].is_null()
                })
        })
}
include!("closed_navigation_settled.rs");
include!("closed_retained_navigation.rs");
fn target(
    db: &Connection,
    previous_project: Option<&str>,
    previous_task: Option<&str>,
    project: &str,
    op: &Operation,
) -> Result<Target> {
    target_for_checkout(db, previous_project, previous_task, project, op, false)
}
fn target_for_checkout(db:&Connection, previous_project:Option<&str>,previous_task:Option<&str>,project:&str,op:&Operation,permit_managed:bool)->Result<Target>{
    target_for_navigation(db,previous_project,previous_task,project,op,permit_managed,&[])
}
fn refresh_target(db:&Connection,project:&str,task:Option<&str>)->Result<Target>{
    target_for_checkout(db,Some(project),task,project,&Operation::Create("",ChatMode::Manual,None),true)
}
fn runtime_in_transition(state: &Value) -> bool {
    !state["runtime"]["pending"].is_null()
        || matches!(state["runtime"]["status"].as_str(),Some("connecting"|"checking-permissions"|"submitting"|"starting"|"running"|"stopping"|"waiting-for-approval"|"waiting-for-input"))
}
pub(super) fn navigation_owner(
    db: &Connection, previous_project: Option<&str>, previous_task: Option<&str>,
    permit_managed: bool, held: &[SavedNavigationBinding],
) -> Result<(String, Value)> {
    navigation_owner_scoped(db, previous_project, previous_task, permit_managed, held, false)
}
fn navigation_owner_scoped(
    db: &Connection, previous_project: Option<&str>, previous_task: Option<&str>,
    permit_managed: bool, held: &[SavedNavigationBinding], allow_attached: bool,
) -> Result<(String, Value)> {
    current_schema(db)?;
    let app: String = db
        .query_row(
            "SELECT json FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=?1",
            [MEMBERS_LIMIT],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Unsupported)?;
    let state = json_value(&app)?;
    if state["activeProject"]["id"].as_str() != previous_project
        || state["task"]["id"].as_str() != previous_task
    {
        return Err(Stale);
    }
    if permit_managed {
        if let Some(prior)=previous_project {
            let current:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1 AND json(json)=json_extract(?2,'$.activeProject'))",params![prior,app],|row|row.get(0))?;
            if !current {
                let raw:String=db.query_row("SELECT json FROM projects WHERE id=?1 AND length(CAST(json AS BLOB))<=524288",[prior],|r|r.get(0))?;
                let stored=json_value(&raw)?;
                if !OrdinarySourceRoots::selected_project_matches(&state["activeProject"],&stored)
                    || !state["projects"].as_array().is_some_and(|ps|ps.iter().filter(|p|p["id"]==prior).eq([&stored])) {return Err(Stale);}
            } else if state["projects"].as_array().is_none_or(|ps|!ps.iter().filter(|p|p["id"]==prior).eq([&state["activeProject"]])) {return Err(Stale);}
        }
    }
    check_navigation_bindings(db, &state, held)?;
    if state["busy"] == true
        || runtime_in_transition(&state)
        || state["runtime"]["permissionVerified"] == true
        || !state["runtime"]["sessionId"].is_null()
        || matches!(
            state["runtime"]["cleanup"].as_str(),
            Some("pending" | "unconfirmed")
        )
        || state["preview"]["status"] != "stopped"
        || !state["task"].is_null() && live_task(held,previous_project,previous_task).is_none()
            && !passive_navigation_task(db,&state["task"],state["activeProject"]["root"].as_str())
            && !(allow_attached && task_edit::can_select_attached_manual(db, &state["task"], &state))
        || state["tasks"]
            .as_array()
            .is_none_or(|ts| ts.iter().any(|t| t["runtimeBusy"] == true && live_task(held,t["projectId"].as_str(),t["id"].as_str()).is_none_or(|b|b.prompt.is_none())))
    {
        return Err(Unsupported);
    }
    if let Some(id) = previous_task {
        let same:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?1 AND json(json)=json_extract(?2,'$.task'))",params![id,app],|r|r.get(0))?;
        if !same {
            return Err(Stale);
        }
    }
    Ok((app, state))
}
fn target_for_navigation(db:&Connection,previous_project:Option<&str>,previous_task:Option<&str>,project:&str,op:&Operation,permit_managed:bool,held:&[SavedNavigationBinding])->Result<Target>{
    navigation_target(db, previous_project, previous_task, project, op, permit_managed, held, false)
}
fn navigation_target(
    db: &Connection, previous_project: Option<&str>, previous_task: Option<&str>,
    project: &str, op: &Operation, permit_managed: bool, held: &[SavedNavigationBinding],
    allow_attached: bool,
) -> Result<Target> {
    let (app, state) = navigation_owner_scoped(
        db, previous_project, previous_task, permit_managed, held, allow_attached,
    )?;
    let raw: String = db
        .query_row(
            "SELECT json FROM projects WHERE id=? AND length(CAST(json AS BLOB))<=524288",
            [project],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Stale)?;
    let p = json_value(&raw)?;
    if p["id"] != project
        || !state["projects"]
            .as_array()
            .is_some_and(|ps| ps.iter().filter(|r| r["id"] == project).eq([&p]))
    {
        return Err(Stale);
    }
    if !p["worktree"].is_null() && !permit_managed {
        return Err(Unsupported);
    }
    let newest = state["tasks"]
        .as_array()
        .and_then(|ts| {
            ts.iter()
                .find(|t| t["projectId"] == project && t["archived"] != true)
        })
        .and_then(|t| t["id"].as_str());
    let id = match op {
        Operation::Select(id, _) => id.or(newest),
        Operation::Create(..) => None,
    };
    if let Some(id) = id {
        let present = state["tasks"].as_array().is_some_and(|ts| {
            ts.iter()
                .any(|t| t["projectId"] == project && t["id"] == id && t["archived"] != true)
        });
        if !present {
            return Err(Stale);
        }
        let rows:Option<(String,String,String)>=db.query_row(
            "SELECT t.json,b.revision,b.json FROM tasks t JOIN baselines b ON t.id=b.task_id WHERE t.id=? AND length(CAST(t.json AS BLOB))<=? AND length(CAST(b.json AS BLOB))<=2097152",
            params![id,MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        let (task, revision, baseline) = rows.ok_or(Unsupported)?;
        let t = json_value(&task)?;
        if let Operation::Select(_, Some(stamp)) = op {
            if t["updatedAt"].as_str() != Some(*stamp) {
                return Err(Stale);
            }
        }
        if t["archived"]==true || live_task(held,Some(project),Some(id)).is_none()
            && !passive_navigation_task(db,&t,p["root"].as_str())
            && !(allow_attached && task_edit::can_select_attached_manual(db, &t, &state))
            || t["projectId"] != project
            || t["id"] != id
            || t["baselineRevision"] != revision
            || simple_saved_task(&t) && (t["changes"].as_array().is_none() || t["revision"].as_str().is_none_or(|s|s.len()!=64 || !s.bytes().all(|b|b.is_ascii_hexdigit())))
        {
            return Err(Unsupported);
        }
        Ok(Target {
            app,
            project: p,
            task: Some(t),
            baseline: Some(json_value(&baseline)?),
            baseline_revision: Some(revision),
        })
    } else {
        Ok(Target {
            app,
            project: p,
            task: None,
            baseline: None,
            baseline_revision: None,
        })
    }
}
fn original_drafts(db:&Connection)->Result<Value> {
    let raw_size:i64=db.query_row("SELECT coalesce(sum(length(CAST(json AS BLOB))+length(CAST(draft_key AS BLOB))+8),0) FROM code_drafts",[],|r|r.get(0))?;
    if raw_size>MEMBERS_LIMIT {return Err(Unsupported);}
    // JSON object keys can expand to six bytes per control character. Bound
    // their escaped size before SQLite constructs the aggregate string.
    let size:i64=db.query_row("SELECT coalesce(sum(length(CAST(json AS BLOB))+length(CAST(json_quote(draft_key) AS BLOB))+2),0)+2 FROM code_drafts",[],|r|r.get(0))?;
    if size>MEMBERS_LIMIT {return Err(Unsupported);}
    let drafts:String=db.query_row("SELECT json_group_object(draft_key,json(json)) FROM code_drafts",[],|r|r.get(0))?;
    json_value(&drafts)
}
#[cfg(test)]
#[test]
fn navigation_draft_aggregate_bounds_escaped_keys() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE code_drafts(draft_key TEXT,json TEXT)").unwrap();
    db.execute("INSERT INTO code_drafts VALUES(?1,?2)", params!["normal", "{\"text\":\"saved\"}"]).unwrap();
    assert_eq!(original_drafts(&db).unwrap()["normal"]["text"], "saved");
    db.execute("INSERT INTO code_drafts VALUES(?1,?2)", params!["\u{1}".repeat(3_000_000), "{}"])
        .unwrap();
    assert!(matches!(original_drafts(&db), Err(Unsupported)));
    db.execute("DELETE FROM code_drafts", []).unwrap();
    db.execute("INSERT INTO code_drafts VALUES(?1,?2)", params!["broken", "{"]).unwrap();
    assert!(original_drafts(&db).is_err());
}
fn normalize_local(t: &mut Value) -> Result<()> {
    if !task_edit::supported_goal(&t["goal"],false){return Err(Unsupported);}
    if t["goal"].is_null(){t["goal"]=Value::Null;}
    else if t["goal"]["driver"].is_object(){
        t["goal"]["driver"]["armed"]=json!(false);
        t["goal"]["driver"]["reason"]=json!("Restarted; explicitly start a new bounded continuation");
    }
    for key in [
        "chatRelation",
        "nativeSession",
        "nativeUsage",
        "nativeContextUsage",
        "archivedAt",
    ] {
        t[key] = Value::Null;
    }
    for key in [
        "forkReceipts",
        "contextCompactions",
        "steeringReceipts",
        "inputReceipts",
        "childControlReceipts",
        "compactionReceipts",
        "skillReceipts",
        "checkReceipts",
    ] {
        t[key] = json!([]);
    }
    t["archived"] = json!(false);
    t["pinned"] = json!(t["pinned"] == true);
    t["queuePaused"] = json!(true);
    t["queueHold"] = json!(true);
    t["previewRevision"] = Value::Null;
    let default_recent = json!({"count":4,"autoPrepare":false,"prepared":null,"stagedDigest":null});
    if !t["recentContext"].is_null() && t["recentContext"] != default_recent {
        return Err(Unsupported);
    }
    t["recentContext"] = default_recent;
    for message in t["messages"].as_array_mut().ok_or(Unsupported)? {
        message["contextTruncated"] = json!(message["contextTruncated"] == true);
        message["sources"] = json!([]);
    }
    Ok(())
}
fn chat_title(request: &str) -> String {
    let mut units = 0;
    request.chars().take_while(|c| {
        let next = units + c.len_utf16();
        if next > 100 { return false; }
        units = next;
        true
    }).collect()
}

#[cfg(test)]
#[test]
fn chat_title_preserves_unicode_at_utf16_limit() {
    assert_eq!(chat_title(&format!("{}😀tail", "a".repeat(99))), "a".repeat(99));
    assert_eq!(chat_title(&format!("{}😀tail", "a".repeat(98))), format!("{}😀", "a".repeat(98)));
    assert_eq!(chat_title("short 😀"), "short 😀");
}

fn create_task(
    db: &Connection,
    project: &str,
    request: &str,
    mode: ChatMode,
    options: Option<&Value>,
    baseline_files: &Value,
    revision: &str,
    now: &str,
) -> Result<Value> {
    create_task_shell(db,project,request,mode,options,baseline_files,revision,now,true)
}
pub(super) fn fork_shell(db:&Connection,project:&str,parent:&Value,files:&Value,revision:&str,now:&str)->Result<Value>{
    create_task_shell(db,project,parent["request"].as_str().ok_or(Unsupported)?,ChatMode::DisconnectedMuse,parent.get("runOptions"),files,revision,now,false)
}
pub(super) use shelf::{prompt_images,PromptImages,SelectedImageBlob,release_removed_images};
pub(super) fn hold_media_for_chat(roots:&OrdinarySourceRoots,project:&str,row:&Value)->Result<impl Send+Sync+use<>> {shelf::hold_relation_images(roots,project,row)}
pub(super) fn check_fork_media(message:&Value)->Result<()> {shelf::check_fork_media(message)}
fn create_task_shell(
    db: &Connection,
    project: &str,
    request: &str,
    mode: ChatMode,
    options: Option<&Value>,
    baseline_files: &Value,
    revision: &str,
    now: &str,
    opening_history: bool,
) -> Result<Value> {
    const PLAN: &str = "Review the request and local project. Describe the intended change, then approve this plan before accepting work.";
    let title = chat_title(request);
    let id = journal::uuid(db)?;
    let mut messages = Vec::new();
    db.execute(
        "INSERT INTO history_coverage(task_id,coverage) VALUES(?,'app-received')",
        [&id],
    )?;
    let opening = match mode {
        ChatMode::Manual => {
            "Local task started. Approving a manual plan explicitly confirms user-directed manual work."
        }
        ChatMode::DisconnectedMuse => {
            db.execute(
                "INSERT INTO analytics_chats(task_id,title) VALUES(?,?)",
                params![id, title],
            )?;
            "Muse chat started. Send a request to connect with your selected approval access. Planning is optional; execution access is set in your connection settings."
        }
    };
    for text in [opening, PLAN].into_iter().filter(|_|opening_history) {
        let mid = journal::uuid(db)?;
        let metadata = json!({"id":mid,"role":"system","at":now,"captureTruncated":false});
        db.execute("INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?,?,'system',?,?)",params![id,mid,text,metadata.to_string()])?;
        let mut stmt =
            db.prepare("INSERT INTO history_terms(task_id,term,message_id) VALUES(?,?,?)")?;
        for term in musebench_core::history_find::history_terms(text) {
            stmt.execute(params![id, term, mid])?;
        }
        messages.push(json!({"id":mid,"role":"system","text":text,"at":now}));
    }
    db.execute(
        "INSERT INTO baselines(task_id,revision,json) VALUES(?,?,?)",
        params![id, revision, baseline_files.to_string()],
    )?;
    Ok(
        json!({"id":id,"projectId":project,"runOptions":options.cloned().unwrap_or_else(||json!({"reasoning":"high","approval":"ask","budget":"extended"})),
        "createdAt":now,"updatedAt":now,"title":title,"request":request,"requestOrigin":"initial","mode":mode.as_str(),"plan":PLAN,
        "criteria":["The requested change works in the preview.","The selected project check passes."],"planApproved":false,
        "baselineRevision":revision,"revision":revision,"changes":[],"messages":messages,"shellResults":[],"runs":[],
        "promptQueue":[],"queuePaused":true,"queueHold":true,"check":null,"previewRevision":null,"acceptedRevision":null,"runtimeComplete":false}),
    )
}
impl OrdinarySavedNavigation {
    pub fn select(
        profile: Arc<OrdinaryProfile>,
        prior_project: Option<&str>,
        prior_task: Option<&str>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<Option<String>> {
        Self::apply(
            profile,
            prior_project,
            prior_task,
            project,
            Operation::Select(task, None),
            deadline,
        )
    }
    #[cfg(test)]
    pub(crate) fn fixture_task_stamp(roots:&OrdinarySourceRoots,task:&str,deadline:Instant)->Result<String>{
        read_closed_db(roots,deadline,|db| {
            Ok(db.query_row("SELECT json_extract(json,'$.updatedAt') FROM tasks WHERE id=?",
                [task],|row|row.get::<_,String>(0))?)
        }).map(|(_,_,_,stamp)|stamp)
    }
    pub fn select_reviewed_chat(
        profile: Arc<OrdinaryProfile>,
        prior_project: Option<&str>,
        prior_task: Option<&str>,
        project: &str,
        task: &str,
        updated: &str,
        deadline: Instant,
    ) -> Result<Option<String>> {
        Self::apply(
            profile,
            prior_project,
            prior_task,
            project,
            Operation::Select(Some(task), Some(updated)),
            deadline,
        )
    }
    pub fn create_manual(
        profile: Arc<OrdinaryProfile>,
        prior_project: &str,
        prior_task: Option<&str>,
        request: &str,
        deadline: Instant,
    ) -> Result<String> {
        Self::create_chat(
            profile,
            prior_project,
            prior_task,
            request,
            ChatMode::Manual,
            None,
            deadline,
        )
    }
    pub fn create_disconnected_muse(
        profile: Arc<OrdinaryProfile>,
        prior_project: &str,
        prior_task: Option<&str>,
        request: &str,
        deadline: Instant,
    ) -> Result<String> {
        Self::create_chat(
            profile,
            prior_project,
            prior_task,
            request,
            ChatMode::DisconnectedMuse,
            None,
            deadline,
        )
    }
    /// The plus action opens an empty composer. The placeholder is a task title,
    /// never a user prompt. Only a supplied request becomes a persisted draft.
    pub fn create_workspace_chat(
        profile: Arc<OrdinaryProfile>, prior_project: Option<&str>, prior_task: Option<&str>, project: &str,
        request: &str, muse: bool, defaults: &crate::ordinary_profile::NewChatDefaults,
        owners: &[SavedChatNavigation], deadline: Instant,
    ) -> Result<String> {
        if request.trim()!=request || request.contains('\0') || request.encode_utf16().count()>12_000 {
            return Err(Unsupported);
        }
        let options=defaults.options().ok_or(Unsupported)?;
        let mode=if muse {ChatMode::DisconnectedMuse} else {ChatMode::Manual};
        let roots=OrdinarySourceRoots::prepare(profile)?;
        let create=|held:&[SavedNavigationBinding]|{
            Self::apply_scoped(&roots,prior_project,prior_task,project,
                Operation::Create(request,mode,Some(&options)),None,held,deadline)?.ok_or(Unknown)
        };
        if owners.is_empty() {create(&[])}
        else {SavedChatNavigation::with_owners_write(owners,&roots,deadline,create)}
    }

    pub fn create_with_defaults(
        profile: Arc<OrdinaryProfile>, project: &str, prior_task: Option<&str>,
        request: &str, muse: bool, defaults: &crate::ordinary_profile::NewChatDefaults, deadline: Instant,
    ) -> Result<String> {
        let options = defaults.options().ok_or(Unsupported)?;
        let mode = if muse { ChatMode::DisconnectedMuse } else { ChatMode::Manual };
        Self::create_chat(profile, project, prior_task, request, mode, Some(&options), deadline)
    }
    fn create_chat(
        profile: Arc<OrdinaryProfile>,
        prior_project: &str,
        prior_task: Option<&str>,
        request: &str,
        mode: ChatMode,
        options: Option<&Value>,
        deadline: Instant,
    ) -> Result<String> {
        if request.trim().is_empty()
            || request.trim() != request
            || request.contains('\0')
            || request.encode_utf16().count() > 12000
        {
            return Err(Unsupported);
        }
        Self::apply(
            profile,
            Some(prior_project),
            prior_task,
            prior_project,
            Operation::Create(request, mode, options),
            deadline,
        )?
        .ok_or(Unknown)
    }
    fn apply(
        profile: Arc<OrdinaryProfile>,
        prior_project: Option<&str>,
        prior_task: Option<&str>,
        project: &str,
        op: Operation,
        deadline: Instant,
    ) -> Result<Option<String>> {
        Self::apply_checked(profile,prior_project,prior_task,project,op,None,deadline)
    }
    fn apply_checked(profile:Arc<OrdinaryProfile>,prior_project:Option<&str>,prior_task:Option<&str>,project:&str,op:Operation,expected:Option<(Identity,&DatabaseStamp,u64)>,deadline:Instant)->Result<Option<String>>{
        let roots=OrdinarySourceRoots::prepare(profile)?;
        Self::apply_scoped(&roots,prior_project,prior_task,project,op,expected,&[],deadline)
    }
    pub(crate) fn select_work_task(roots:&OrdinarySourceRoots,previous:Option<(&str,&str)>,project:&str,task:&str,deadline:Instant)->Result<()> {
        if roots.work_controller.is_none(){return Err(Unsupported)}
        let _slot=super::exec_turn::offline_slot(roots)?;
        let (_,_,_,(p,t))=read_closed_db(roots,deadline,|db| {
            current_schema(db)?;
            Ok(db.query_row("SELECT json_extract(json,'$.activeProject.id'),json_extract(json,'$.task.id') FROM app WHERE id=1",[],|r|Ok((r.get::<_,Option<String>>(0)?,r.get::<_,Option<String>>(1)?)))?)
        })?;
        if p.as_deref()==Some(project)&&t.as_deref()==Some(task) {return Ok(())}
        if (p.as_deref(),t.as_deref())!=(previous.map(|v|v.0),previous.map(|v|v.1)){return Err(Stale)}
        let selected=Self::apply_scoped(roots,p.as_deref(),t.as_deref(),project,Operation::Select(Some(task),None),None,&[],deadline)?;
        if selected.as_deref()!=Some(task){return Err(Unknown)}Ok(())
    }
    fn apply_scoped(roots:&OrdinarySourceRoots,prior_project:Option<&str>,prior_task:Option<&str>,project:&str,op:Operation,expected:Option<(Identity,&DatabaseStamp,u64)>,held:&[SavedNavigationBinding],deadline:Instant)->Result<Option<String>>{
        Self::apply_authorized(roots, prior_project, prior_task, project, op, expected, held, None, None, deadline)
    }
    pub fn select_from_companion(
        profile:Arc<OrdinaryProfile>, prior_project:Option<&str>, prior_task:Option<&str>,
        project:&str, task:&str, updated:&str, owners:&[SavedChatNavigation],
        receipt:&crate::ordinary_profile::MobileCommandReceipt, deadline:Instant,
    )->Result<()> {
        if !receipt.owns_profile(&profile) || !receipt.permits("select",project,task,None){return Err(Stale);}
        let roots=OrdinarySourceRoots::prepare(profile)?;
        let apply=|held:&[SavedNavigationBinding]|{
            let selected=Self::apply_authorized(&roots,prior_project,prior_task,project,
                Operation::Select(Some(task),Some(updated)), None,held,None,Some(receipt),deadline)?;
            if selected.as_deref()!=Some(task){return Err(Unknown);}
            Ok(())
        };
        if owners.is_empty(){apply(&[])}
        else{SavedChatNavigation::with_owners_write(owners,&roots,deadline,apply)}
    }
    fn apply_authorized(
        roots: &OrdinarySourceRoots, prior_project: Option<&str>, prior_task: Option<&str>,
        project: &str, op: Operation, expected: Option<(Identity, &DatabaseStamp, u64)>,
        held: &[SavedNavigationBinding],
        folder: Option<(&source::SourceCapture, &dyn Fn() -> Result<()>)>,
        companion: Option<&crate::ordinary_profile::MobileCommandReceipt>,deadline: Instant,
    ) -> Result<Option<String>> {
        if !valid_id(project)
            || prior_project.is_some_and(|s| !valid_id(s))
            || prior_task.is_some_and(|s| !valid_id(s))
            || folder.is_some() && (!held.is_empty() || !matches!(op, Operation::Select(None, None)))
        {
            return Err(Unsupported);
        }
        let verify_folder = || -> Result<()> {
            if let Some((_, verify)) = folder { verify()?; }
            Ok(())
        };
        let authorize = || -> Result<()> {
            verify_folder()?;
            if companion.is_some_and(|receipt|!receipt.authorized()){return Err(Stale);}
            Ok(())
        };
        let read = |db: &Connection| {
            authorize()?;
            no_pending_session_open(roots)?;
            // This exception only lets an offline desktop selection enter
            // or leave a local chat. It cannot authorize a transfer, tool,
            // remote session, project reopen or held execution.
            let allow_attached = held.is_empty() && companion.is_none()
                && folder.is_none() && roots.work_controller.is_none();
            let target = navigation_target(
                db, prior_project, prior_task, project, &op, true, held, allow_attached,
            )?;
            if companion.is_some() && target.task.as_ref().is_none_or(|t|t["mode"]!="muse" || t["archived"]==true){
                return Err(Unsupported);
            }
            Ok(target)
        };
        let (file, stamp, epoch, before) = read_closed_db(roots, deadline, read)?;
        if expected.is_some_and(|v|v!=(file,&stamp,epoch)){return Err(Stale);}
        let prior_state=json_value(&before.app)?;
        let checked_link=|p:&Value|->Result<Option<managed_checkout::ManagedCheckout>>{
            if p["worktree"].is_null(){return Ok(None);}
            let v=managed_checkout::ManagedCheckout::open(roots,p["root"].as_str().ok_or(Unsupported)?)?;
            if !managed_checkout::registered_project(p,v.record()){return Err(Stale);}
            Ok(Some(v))
        };
        let prior_link=checked_link(&prior_state["activeProject"])?;
        let target_link=checked_link(&before.project)?;
        let selected_task = before.task.as_ref().and_then(|t| t["id"].as_str());
        if matches!(op, Operation::Select(..))
            && prior_project == Some(project)
            && selected_task == prior_task
        {
            let workspace = roots
                .hold_project_workspace(before.project["root"].as_str().ok_or(Unsupported)?)?;
            roots.check_project_workspace(&workspace)?;
            let (latest_file, latest_stamp, latest_epoch, reviewed) =
                read_closed_db(roots, deadline, read)?;
            if (latest_file, latest_stamp, latest_epoch, reviewed) != (file, stamp, epoch, before) {
                return Err(Stale);
            }
            if let Some((source, _)) = folder { source.verify(roots, deadline)?; }
            authorize()?;
            return Ok(prior_task.map(str::to_owned));
        }
        if live_task(held,Some(project),selected_task).is_some() {
            let target=roots.hold_project_workspace(before.project["root"].as_str().ok_or(Stale)?)?;
            let previous=prior_state["activeProject"]["root"].as_str().map(|r|roots.hold_project_workspace(r)).transpose()?;
            let verify=|| -> Result<()> {
                no_pending_session_open(roots)?;
                roots.check_project_workspace(&target)?;
                if let Some(w)=&previous {roots.check_project_workspace(w)?;}
                if let Some(link)=&prior_link {link.verify(roots)?;}
                if let Some(link)=&target_link {link.verify(roots)?;}
                Ok(())
            };
            verify()?;
            authorize()?;
            let (saved,next)=commit_closed(roots,file,&stamp,epoch,deadline,|db|{
                if read(db)?!=before {return Err(Stale);}
                let mut app=json_value(&before.app)?;
                app["activeProject"]=before.project.clone();
                app["task"]=before.task.clone().ok_or(Stale)?;
                app["error"]=Value::Null;
                app["drafts"]=original_drafts(db)?;
                let raw=app.to_string();
                if raw.len()>MEMBERS_LIMIT as usize || db.execute("UPDATE app SET json=?1 WHERE id=1 AND json=?2",params![raw,before.app])?!=1 {return Err(Stale);}
                Ok(raw)
            },|| { verify()?; authorize() })?;
            // The selection is committed. Verify its durable result without
            // requiring a still-fresh phone snapshot or a still-paired device.
            let (stored,_,actual,raw)=read_closed_db(roots,deadline,|db|Ok(db.query_row::<String,_,_>("SELECT json FROM app WHERE id=1",[],|r|r.get(0))?)).map_err(|_|Unknown)?;
            if stored!=file || next!=actual || raw!=saved || verify().is_err() || verify_folder().is_err() {return Err(Unknown);}
            return Ok(selected_task.map(str::to_owned));
        }
        let from=json_value(&before.app)?;
        let related=matches!(&op,Operation::Select(..))
            && before.task.as_ref().is_some_and(|to|
                from["task"]["reviewContract"]["parentTaskId"]==to["id"] ||
                to["reviewContract"]["parentTaskId"]==from["task"]["id"] && !from["task"]["id"].is_null());
        // Work sources may have been attached since the task's original snapshot.
        // Its selection owns the private writer that publishes their content hashes.
        // Creating a local chat records a baseline for the selected project.
        // New files in an existing Git checkout may not have objects yet.
        // Selecting a chat and previewing a turn stay read-only.
        let new_baseline = matches!(op,Operation::Create(..)) && companion.is_none()
            && held.is_empty() && folder.is_none();
        let capture_source_objects = new_baseline || related || target_link.is_some()
            || prior_link.is_some() || roots.work_controller.is_some();
        let saved_source;
        let src = if let Some((source, _)) = folder {
            source
        } else {
            saved_source = source::SourceCapture::open_for_navigation(
                roots, before.project["root"].as_str().ok_or(Unsupported)?, deadline, capture_source_objects,
            )?;
            &saved_source
        };
        let settled_changes = match (&before.task,&before.baseline,&before.baseline_revision) {
            (Some(task),Some(baseline),Some(revision)) if !simple_saved_task(task) || baseline!=&src.files_json || revision!=&src.revision || task["revision"]!=src.revision =>
                Some(settled_workspace_changes(baseline,revision,src,deadline)?),
            _ => None,
        };
        let old_root = json_value(&before.app)?["activeProject"]["root"]
            .as_str()
            .map(str::to_owned);
        let old_workspace = old_root
            .filter(|old| Some(old.as_str()) != before.project["root"].as_str())
            .map(|old| roots.hold_project_workspace(&old))
            .transpose()?;
        let (actual, next_epoch) = commit_closed(
            roots,
            file,
            &stamp,
            epoch,
            deadline,
            |db| {
                if read(db)? != before {
                    return Err(Stale);
                }
                let mut p = before.project.clone();
                // Cross-project creation must switch the project and task together.
                // Never rewrite the project metadata under a live session.
                let switch_project = matches!(op, Operation::Select(..)) || prior_project != Some(project);
                if switch_project && !held.iter().any(|b| b.project == project) {
                    p["scripts"] = src.scripts.clone();
                    p["branch"] = Value::Null;
                    p["repositoryUrl"] = Value::Null;
                    let record = p.to_string();
                    if folder.is_some() && record.len() > 524288 { return Err(Unsupported); }
                    if db.execute("UPDATE projects SET json=? WHERE id=?",
                        params![record, project])? != 1 {
                        return Err(Stale);
                    }
                }
                let mut task = match op {
                    Operation::Select(..) => {
                        let mut t = before.task.clone();
                        if let Some(record) = t.as_mut() {
                            if simple_saved_task(record) {
                                normalize_local(record)?;
                            }
                            if let Some(changes)=settled_changes.as_ref(){
                                // A terminal chat has durable activity and accounting.
                                // Selection does not restore an owner or rewrite its history.
                                record["queuePaused"]=json!(true);
                                record["queueHold"]=json!(record["promptQueue"].as_array().is_some_and(|q|!q.is_empty()));
                                record["previewRevision"]=Value::Null;
                                if record["revision"] != src.revision {
                                    record["revision"]=json!(src.revision);
                                    record["acceptedRevision"]=Value::Null;
                                    if let Some(check)=record["check"].as_object_mut(){
                                        check.insert("status".into(),json!("stale"));
                                    }
                                }
                                record["changes"]=changes.clone();
                            }
                        }
                        t
                    }
                    Operation::Create(request, mode, options) => {
                        let now: String =
                            db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
                                r.get(0)
                            })?;
                        if request.is_empty() {
                            Some(create_task_shell(db,project,"New chat",mode,options,&src.files_json,&src.revision,&now,false)?)
                        } else {
                            Some(create_task(db, project, request, mode, options, &src.files_json, &src.revision, &now)?)
                        }
                    }
                };
                if let Some(t) = task.as_mut() {
                    let id = t["id"].as_str().ok_or(Unsupported)?.to_owned();
                    let at:String=db.query_row("SELECT max(strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ',?,'+0.001 seconds'))",[t["updatedAt"].as_str().ok_or(Unsupported)?],|r|r.get(0))?;
                    t["updatedAt"] = json!(at);
                    match op {
                        Operation::Create(request, _, options) => {
                            db.execute(
                                "INSERT INTO tasks(id,json) VALUES(?,?)",
                                params![id, t.to_string()],
                            )?;
                            // The desktop's create_with_defaults path starts from a composed
                            // request. Keep it editable and unsent in the same transaction.
                            // Title-only callers and forks keep their existing empty draft.
                            if options.is_some() && !request.is_empty() {
                                let draft = json!({"text":request, "mode":"chat", "files":[],
                                    "images":[], "annotations":[], "updatedAt":at});
                                db.execute("INSERT INTO code_drafts(draft_key,json) VALUES(?,?)",
                                    params![format!("{project}:{id}"),draft.to_string()])?;
                            }
                        }
                        Operation::Select(..) => {
                            if db.execute(
                                "UPDATE tasks SET json=? WHERE id=?",
                                params![t.to_string(), id],
                            )? != 1
                            {
                                return Err(Stale);
                            }
                        }
                    }
                }
                let mut app = json_value(&before.app)?;
                if switch_project {
                    let prior = app["projects"]
                        .as_array_mut()
                        .and_then(|rows| rows.iter_mut().find(|row| row["id"] == project))
                        .ok_or(Stale)?;
                    *prior = p.clone();
                    app["activeProject"] = p;
                }
                app["drafts"]=original_drafts(db)?;
                app["error"] = Value::Null;
                if let Some(t) = &task {
                    let rows = app["tasks"].as_array_mut().ok_or(Unsupported)?;
                    if let Some(s) = rows.iter_mut().find(|r| r["id"] == t["id"]) {
                        s["updatedAt"] = t["updatedAt"].clone();
                        s["acceptedRevision"] = t["acceptedRevision"].clone();
                    } else {
                        rows.insert(0,json!({"id":t["id"],"projectId":project,"title":t["title"],"chatRelation":null,"mode":t["mode"],
                        "createdAt":t["createdAt"],"updatedAt":t["updatedAt"],"acceptedRevision":null,"runtimeBusy":false,"runtimeStatus":null,
                        "runtimeComplete":false,"pinned":false,"archived":false,"archivedAt":null}));
                    }
                    rows.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
                }
                app["task"] = json!(task);
                let raw = app.to_string();
                if raw.len() > MEMBERS_LIMIT as usize {
                    return Err(Unsupported);
                }
                if db.execute(
                    "UPDATE app SET json=? WHERE id=1 AND json=?",
                    params![raw, before.app],
                )? != 1
                {
                    return Err(Stale);
                }
                Ok((raw, task.and_then(|t| t["id"].as_str().map(str::to_owned))))
            },
            || {
                no_pending_session_open(roots)?;
                if let Some(w) = &old_workspace {
                    roots.check_project_workspace(w)?;
                }
                if let Some(link)=&prior_link {link.verify(roots)?;}
                if let Some(link)=&target_link {link.verify(roots)?;}
                src.verify(roots, deadline)?;
                authorize()
            },
        )?;
        let (id, _, review, stored) = read_closed_db(roots, deadline, |db| {
            Ok(db.query_row("SELECT json FROM app WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })?)
        })
        .map_err(|_| Unknown)?;
        if id != file
            || review != next_epoch
            || stored != actual.0
            || src.verify(roots, deadline).is_err()
            || verify_folder().is_err()
        {
            return Err(Unknown);
        }
        Ok(actual.1)
    }
}

mod project {
    include!("closed_code_create_project.rs");
}
mod open_folder { include!("closed_code_open_folder.rs"); }

mod task_edit {
    include!("closed_code_task_edit.rs");
}
pub use task_edit::ArchivedChatRemovalReview;
#[cfg(feature = "standalone-image")]
pub use task_edit::UnarchivedChatRemovalReview;
mod sidebar_edit { include!("closed_sidebar_edit.rs"); }
pub use sidebar_edit::{SavedSidebar, SavedSidebarMove, SidebarSection};
pub use task_edit::{SavedChatChange, SavedRunOptions, SavedOptionChange, SavedGoalChange, SavedTaskGoal, SavedWorkflowChange, SavedWorkflows, SavedQueue, SavedQueueChange, SavedQueueRow};

mod shelf {include!("closed_code_prompt_shelf.rs");}
pub use shelf::{OrdinarySavedShelf, ParkedDraft, ParkedPrompt, ShelfChange};

mod plan {use super::*; include!("closed_code_plan.rs");}
pub use plan::{SavedTaskPlan, SavedPlanChange};
mod working_copy {use super::*; include!("closed_code_working_copy.rs");}
pub use working_copy::{SavedWorkingCopy, SavedProjectImport};
mod demo {use super::*; include!("closed_code_demo.rs");}
mod tutorial_check { use super::*; include!("closed_code_tutorial_check.rs"); }
mod reviewer { use super::*; include!("closed_code_reviewer.rs"); }
pub use reviewer::{SavedReviewerIntegration,SavedReviewerRequest,RetainedReviewerCreation,ReviewedReviewerStop};

mod relations {include!("closed_code_relations.rs");}
pub use relations::{OrdinarySavedRelations,SavedRelationAction,SavedRelationMessage,SavedRelationQueueItem};

mod managed_open {include!("closed_worktree_open.rs");}
pub use managed_open::{SavedWorktreeChoice,GitConflictPage,GitFileComparison};
mod task_roots {include!("closed_task_roots.rs");}
pub use task_roots::TaskRootChanges;

mod git_create {include!("closed_git_create.rs");}
pub use git_create::{SavedGitArchive,SavedGitRestore,SavedGitCreation};

mod refresh {include!("closed_code_refresh.rs");}
pub use refresh::{SavedCodeRefresh,SavedControllerError,SavedErrorDismissal,SavedSourceChange,SavedRefreshResult};
mod lessons {include!("closed_project_lessons.rs");}
pub use lessons::{SavedProjectLessons,SavedLessonMessage,SavedLessonDecision};
mod managed_setup {include!("closed_managed_setup.rs");}
pub use managed_setup::{SavedWorktreeSetup,SavedProjectChecks,SavedWorktreeSetupResult};
