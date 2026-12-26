// Recovery is intentionally limited to receipts created by this native owner.
// A process slot fences another native owner, but an intent is not proof that
// the model was never dispatched: the child may start before the receipt patch.
const SLOT:&str="ordinary-exec-turn.lock";
const OWNER:&str="musebench-gpui-restricted-exec";
const RESTART:&str="App restarted before a settled result was recorded.";
const CAPTURE:&str="The app restarted before the after-snapshot was confirmed.";

pub(in super::super) fn process_slot(roots:&OrdinarySourceRoots)->Result<File>{
    named_slot(roots,SLOT)
}
pub(super) fn named_slot(roots:&OrdinarySourceRoots,name:&str)->Result<File>{
    roots.revalidate()?;
    let parent=roots.controller_directory();
    let open=||nt_open_shared(Some(parent),name,false,true,Some(0));
    let file=match open(){
        Ok(f)=>f,
        Err(ProfileError::MissingEntry)=>match nt_open_shared(Some(parent),name,true,true,Some(0)) {
            Ok(f)=>f,Err(ProfileError::Collision)=>open()?,Err(e)=>return Err(e.into()),
        },
        Err(e)=>return Err(e.into()),
    };
    check_regular(&file,file_identity(&file)?)?;
    if file.metadata().map_err(|_|Stale)?.len()!=0{return Err(Unsupported)}
    roots.revalidate()?;Ok(file)
}
fn latest_row(db:&Connection,task:&str)->Result<Option<(String,String)>>{
    Ok(db.query_row("SELECT id,json FROM execution_receipts WHERE task_id=?1 ORDER BY rowid DESC LIMIT 1",[task],|r|Ok((r.get(0)?,r.get(1)?))).optional()?)
}
fn result(id:&str,v:&Value)->Result<SavedExecResult>{
    if v["id"]!=id || !matches!(v["result"].as_str(),Some("unknown"|"rejected"|"completed"|"failed"|"cancelled")) ||
       !matches!(v["acceptance"].as_str(),Some("unknown"|"accepted"|"rejected")){return Err(Unsupported)}
    Ok(SavedExecResult{sequence_source:None,fault:None,prompt_id:id.into(),result:v["result"].as_str().ok_or(Unsupported)?.into(),
        acceptance:v["acceptance"].as_str().ok_or(Unsupported)?.into(),cleanup_confirmed:v["cleanup"]=="confirmed"})
}
fn qualified(db:&Connection,raw:&Rows,project:&str,task:&str,id:&str,r:&Value)->Result<Value>{
    let a=parse(&raw.app)?;let t=parse(&raw.task)?;let p=parse(&raw.project)?;
    let marker=&r["nativeRecovery"];
    let root=p["root"].as_str().filter(|s|Path::new(s).is_absolute()).ok_or(Unsupported)?;
    if marker!=&json!({"version":1,"owner":OWNER,"projectId":project,"taskId":task,"promptId":id,"root":root,"promptHash":r["promptHash"],"revision":r["revision"]})
        || r["id"]!=id || r["taskId"]!=task || !matches!(r["phase"].as_str(),Some("intent"|"dispatched"|"running"))
        || r["result"]!="unknown" || !matches!(r["acceptance"].as_str(),Some("unknown"|"accepted"))
        || !matches!(r["delivery"].as_str(),Some("not-requested"|"submitted"|"unknown"))
        || !r["promptHash"].as_str().is_some_and(|s|s.len()==64&&s.bytes().all(|c|c.is_ascii_hexdigit()))
        || !r["revision"].as_str().is_some_and(|s|!s.is_empty()&&s.len()<=200)
        || a["task"]!=t || a["activeProject"]!=p || p["id"]!=project || t["id"]!=task || t["projectId"]!=project
        || t["mode"]!="muse" || !t["nativeSession"].is_null() || a["busy"]!=false
        || a["runtime"]["permissionVerified"]==true || !a["runtime"]["pending"].is_null() || !a["runtime"]["sessionId"].is_null()
        || matches!(a["runtime"]["cleanup"].as_str(),Some("pending"|"unconfirmed"))
        || a["tasks"].as_array().is_none_or(|rows|rows.iter().any(|row|row["runtimeBusy"]==true))
        || t["contextSummary"]["receipt"]["promptHash"]!=r["promptHash"] || t["contextSummary"]["receipt"]["revision"]!=r["revision"]
        {return Err(Unsupported)}
    let runs=t["runs"].as_array().ok_or(Unsupported)?;
    let selected:Vec<_>=runs.iter().filter(|v|v["id"]==id&&v["promptId"]==id).collect();
    if selected.len()!=1 || !matches!(selected[0]["status"].as_str(),Some("queued"|"working"|"waiting"))
       || runs.iter().any(|v|v["id"]!=id&&matches!(v["status"].as_str(),Some("queued"|"working"|"waiting")))
       || (!r["runId"].is_null()&&selected[0]["runId"]!=r["runId"]) {return Err(Unsupported)}
    let messages=t["messages"].as_array().ok_or(Unsupported)?;
    let users:Vec<_>=messages.iter().filter(|v|v["id"]==id&&v["role"]=="user").collect();
    if users.len()!=1 {return Err(Unsupported)}
    let history:Option<(String,String)>=db.query_row("SELECT role,text FROM chat_history WHERE task_id=?1 AND message_id=?2",params![task,id],|v|Ok((v.get(0)?,v.get(1)?))).optional()?;
    if history.as_ref().is_none_or(|(role,text)|role!="user"||users[0]["text"]!=*text){return Err(Unsupported)}
    let pending:i64=db.query_row("SELECT count(*) FROM execution_receipts WHERE task_id=?1 AND json_extract(json,'$.phase') IS NOT 'settled'",[task],|v|v.get(0))?;
    let captures:i64=db.query_row("SELECT count(*) FROM run_changes WHERE task_id=?1 AND json_extract(json,'$.status')='pending'",[task],|v|v.get(0))?;
    let capture:Option<String>=db.query_row("SELECT json FROM run_changes WHERE task_id=?1 AND run_id=?2",params![task,id],|v|v.get(0)).optional()?;
    let c=parse(capture.as_deref().ok_or(Unsupported)?)?;
    if pending!=1 || captures!=1 || c["status"]!="pending" || c["taskId"]!=task || c["runId"]!=id || c["root"]!=root || c["createdAt"]!=r["createdAt"] {return Err(Unsupported)}
    Ok(t)
}
fn settle_orphan(db:&Connection,raw:&Rows,task:&str,id:&str,encoded:&str,receipt:&Value,mut t:Value)->Result<()>{
    if latest_row(db,task)?.as_ref()!=Some(&(id.to_owned(),encoded.to_owned())){return Err(Stale)}
    let at=records::now(db)?;
    let mut settled=receipt.clone();settled["phase"]=json!("settled");settled["result"]=json!("unknown");
    settled["cleanup"]=json!("unknown");settled["reason"]=json!(RESTART);settled["updatedAt"]=json!(at);
    if settled["delivery"]=="submitted"{settled["delivery"]=json!("unknown")}
    if db.execute("UPDATE execution_receipts SET json=?1 WHERE task_id=?2 AND id=?3 AND json=?4",params![settled.to_string(),task,id,encoded])?!=1{return Err(Stale)}
    let run=t["runs"].as_array_mut().ok_or(Unsupported)?.iter_mut().find(|v|v["id"]==id).ok_or(Stale)?;
    run["status"]=json!("interrupted");
    // Recovery time is the inbox event time. We cannot infer the worker's
    // actual end time, whether it completed or whether cleanup succeeded.
    run["reason"]=json!(match (receipt.get("nativeQueuedPlan").is_some(),receipt["acceptance"].as_str()) {
        (true,Some("accepted")) => "Muse accepted the queued prompt before restart. Its result is unknown. The queue is paused. Check the session before continuing.",
        (true,_) => "The app restarted before Muse confirmed the queued prompt. Delivery is unknown. The queue is paused. Check the session before sending again.",
        (false,Some("accepted")) => "Muse accepted the request before restart. Its result is unknown. Check the session before continuing.",
        (false,_) => "The app restarted before Muse confirmed the request. Delivery is unknown. Check the session before sending again.",
    });
    for item in run["activities"].as_array_mut().ok_or(Unsupported)? {if matches!(item["status"].as_str(),Some("queued"|"working"|"waiting")){item["status"]=json!("interrupted")}}
    let msg=t["messages"].as_array_mut().ok_or(Unsupported)?.iter_mut().find(|v|v["id"]==id).ok_or(Stale)?;msg["outcome"]=json!("interrupted");
    if db.execute("UPDATE chat_history SET metadata=json_set(metadata,'$.outcome','interrupted') WHERE task_id=?1 AND message_id=?2 AND role='user'",params![task,id])?!=1{return Err(Stale)}
    // Check the original hold before normalizing an interrupted run. A
    // selected single request never released the queue, even after acceptance.
    let single_chat = receipt["nativeQueuedPlan"]["singleChat"] == true;
    if (single_chat || receipt["nativeQueuedPlan"]["position"].as_u64().is_some_and(|n| n > 0))
        && (t["queuePaused"] != true || t["queueHold"] != true)
    {
        return Err(Stale);
    }
    t["queuePaused"]=json!(true);t["queueHold"]=json!(single_chat || t["promptQueue"].as_array().is_some_and(|q|!q.is_empty()));t["runtimeComplete"]=json!(false);
    QueuedPlan::apply(&mut t,receipt,receipt["acceptance"].as_str().ok_or(Unsupported)?)?;
    let capture=json!({"taskId":task,"runId":id,"status":"unavailable","createdAt":receipt["createdAt"],"reason":CAPTURE});
    if db.execute("UPDATE run_changes SET json=?1 WHERE task_id=?2 AND run_id=?3 AND json_extract(json,'$.status')='pending'",params![capture.to_string(),task,id])?!=1{return Err(Stale)}
    // Share the normal settlement key and transaction. An already-read
    // notification must stay read when the user checks the receipt again.
    records::activity(db,task,id,"run_attention",&at)?;
    records::save(db,raw,&mut t)
}
include!("closed_exec_scheduled_recovery.rs");
impl SavedExecReview {
    /// Reconcile only durable, native concurrent-draft intents after all real
    /// Windows owners have exited. Never infer model acceptance or replay.
    pub fn recover_background_drafts(profile:Arc<OrdinaryProfile>,deadline:Instant)->Result<usize>{
        let roots=OrdinarySourceRoots::prepare(profile)?;
        let _slot=process_slot(&roots)?;
        super::super::navigation::no_pending_session_open(&roots)?;
        let pending=|db:&Connection|->Result<Vec<(String,String,String,String)>>{
            current_schema(db)?;
            let mut stmt=db.prepare("SELECT json_extract(json,'$.nativeRecovery.projectId'),task_id,id,CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json END FROM execution_receipts WHERE json_extract(json,'$.nativeConcurrentDraft')=1 AND json_extract(json,'$.phase') IS NOT 'settled' ORDER BY rowid LIMIT 5")?;
            let rows=stmt.query_map([],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            if rows.len()>4{return Err(Unsupported);}Ok(rows)
        };
        let (file,stamp,epoch,orphaned)=read_closed_db(&roots,deadline,pending)?;
        if orphaned.is_empty(){return Ok(0);}
        let mut held=Vec::new();
        for (p,t,_,_) in &orphaned{
            let (_,_,_,raw)=read_closed_db(&roots,deadline,|db|parallel::task_rows(db,p,t))?;
            let project=parse(&raw.project)?;held.push(roots.hold_project_workspace(project["root"].as_str().ok_or(Unsupported)?)?);
        }
        let (_,expected)=commit_closed(&roots,file,&stamp,epoch,deadline,|db|{
            if pending(db)?!=orphaned{return Err(Stale);}
            for (p,t,id,encoded) in &orphaned{
                let raw=parallel::task_rows(db,p,t)?;let receipt=parse(encoded)?;
                let task=parse(&raw.task)?;
                if receipt["nativeConcurrentDraft"]!=true || !receipt["nativeQueuedPlan"].is_null() || !receipt["nativeGoalDriverId"].is_null()
                    || !task["scheduleOrigin"].is_null()|| !task["reviewContract"].is_null() {return Err(Unsupported);}
                let mut app=parse(&raw.app)?;
                app["task"]=task;app["activeProject"]=parse(&raw.project)?;
                let checked=Rows{app:app.to_string(),task:raw.task.clone(),project:raw.project.clone(),draft:raw.draft.clone(),background:raw.background};
                let task=qualified(db,&checked,p,t,id,&receipt)?;
                settle_orphan(db,&raw,t,id,encoded,&receipt,task)?;
            }
            Ok(())
        },||{for workspace in &held{roots.check_project_workspace(workspace)?;}Ok(())})?;
        let (after,_,actual,())=read_closed_db(&roots,deadline,|db|{
            if !pending(db)?.is_empty(){return Err(Unknown);}
            for (_,task,id,_) in &orphaned{
                let (found,encoded)=latest_row(db,task)?.ok_or(Unknown)?;
                let value=parse(&encoded)?;
                if found!=*id || value["phase"]!="settled" || value["result"]!="unknown" || value["cleanup"]!="unknown" {return Err(Unknown);}
            }Ok(())
        }).map_err(|_|Unknown)?;
        if file!=after||expected!=actual{return Err(Unknown);}Ok(orphaned.len())
    }
    /// Read the latest saved receipt and, only for this owner's orphaned turn,
    /// atomically record the original restart outcome. This never starts a CLI.
    pub fn latest(profile:Arc<OrdinaryProfile>,project:&str,task:&str,deadline:Instant)->Result<Option<SavedExecResult>>{
        if !valid_id(project)||!valid_id(task){return Err(Unsupported)}
        Self::latest_at(OrdinarySourceRoots::prepare(profile)?,project,task,deadline)
    }
    pub(crate) fn work_latest(roots:OrdinarySourceRoots,project:&str,task:&str,deadline:Instant)->Result<Option<SavedExecResult>>{
        if roots.work_controller.is_none()||!valid_id(project)||!valid_id(task){return Err(Unsupported)}
        Self::latest_at(roots,project,task,deadline)
    }
    fn latest_at(roots:OrdinarySourceRoots,project:&str,task:&str,deadline:Instant)->Result<Option<SavedExecResult>>{
        let _slot=process_slot(&roots)?;
        let (file,stamp,epoch,(raw,record))=read_closed_db(&roots,deadline,|db|Ok((rows(db,project,task)?,latest_row(db,task)?)))?;
        let Some((id,encoded))=record else{return Ok(None)};
        let receipt=parse(&encoded)?;
        if receipt["taskId"]!=task{return Err(Unsupported)}
        if let Some(scope)=&roots.work_controller{
            let marker=&receipt["nativeWorkRequest"];
            if marker.is_object(){
                let display=marker["display"].as_str().filter(|text|!text.is_empty()).ok_or(Unsupported)?;
                if marker["itemId"]!=scope.item || receipt["id"]!=id {return Err(Unsupported)}
                if receipt["result"]!="rejected" {
                    super::super::closed_work_library::run::recover_display(&roots,scope,&id,display)
                        .map_err(|error| match error {
                            crate::ordinary_profile::WorkSaveError::Unknown => Unknown,
                            _ => Stale,
                        })?;
                }
            }else if receipt["phase"]!="settled"{return Err(Unsupported)}
        }
        if receipt["phase"]=="settled" {return result(&id,&receipt).map(Some)}
        let project_value=parse(&raw.project)?;
        let root=project_value["root"].as_str().ok_or(Unsupported)?;
        let workspace=Arc::new(roots.hold_project_workspace(root)?);
        let mut source=Source{roots,workspace,file,stamp,epoch,rows:raw,project:project.into(),task:task.into(),scheduled:None,transaction:None};
        let expected=id.clone();
        source.edit(deadline,|db,raw|{
            if latest_row(db,task)?.as_ref()!=Some(&(id.clone(),encoded.clone())){return Err(Stale)}
            let t=qualified(db,raw,project,task,&id,&receipt)?;
            settle_orphan(db,raw,task,&id,&encoded,&receipt,t)
        })?;
        let saved=SavedExecResult{sequence_source:None,fault:None,prompt_id:expected,result:"unknown".into(),acceptance:receipt["acceptance"].as_str().ok_or(Unsupported)?.into(),cleanup_confirmed:false};
        Ok(Some(saved))
    }
}
