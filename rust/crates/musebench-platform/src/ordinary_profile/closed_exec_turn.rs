use super::*;
use super::chat_transactions::ChatTransaction;
#[path="closed_exec_parallel.rs"]
mod parallel;
pub(super) fn check_live_chat_rows(db:&Connection,bindings:&[SavedNavigationBinding])->Result<()>{parallel::check_active(db,bindings)}
use crate::process::{RestrictedTurnFault, RestrictedTurnMode, RestrictedTurnOutcome};
use musebench_core::exec_events::RestrictedTurnFold;
use std::sync::{Mutex, atomic::AtomicBool};

#[path = "closed_exec_context.rs"]
mod context;
#[path = "closed_temporary_chat.rs"]
mod temporary_chat;
pub use temporary_chat::TemporaryChatTarget;
pub use context::{SavedTurnFile,StoredMessageSource};
pub(super) use context::{IndexAction, EditLease, EditStamp, assemble_for as assemble_primary_context, draft_file_snapshot,reviewer_snapshot,PreparedContext,ReviewedCheckout,ReportCheckout};
pub(super) fn primary_changes(roots:&OrdinarySourceRoots, workspace:&OrdinaryModelWorkspace, root:&str, before:&Value, deadline:Instant)->Result<Value>{
    context::run_change_finish(roots,workspace,root,before,deadline).map(|result|result.record)
}
pub(super) fn primary_baseline(files: &Value) -> Result<Value> { context::baseline(files) }
pub(super) fn primary_records_eligible(db: &Connection, task: &str) -> Result<()> { records::eligible(db,task) }
pub(super) fn primary_append_run(db:&Connection,task:&mut Value,run:Value)->Result<Vec<Value>> { records::append_run(db,task,run) }
pub(super) fn primary_prune_runs(db:&Connection,task:&str)->Result<()> { records::prune_runs(db,task) }
pub(super) fn native_instruction_parts(task:&Value,memories:&str,project:&str,request:&str,text:&str)->Result<Vec<String>>{
    context::instruction_parts(task,memories,project,request,text,true)
}
pub(super) fn append_steering_user(db:&Connection,task:&mut Value,message:Value,body:&str)->Result<()>{
    records::message(db,task["id"].as_str().ok_or(Unsupported)?,&message,body)?;
    records::push_message(task,message)
}
pub(super) fn offline_slot(roots:&OrdinarySourceRoots)->Result<File>{recovery::process_slot(roots)}
pub(super) fn append_relation_message(db: &Connection, task: &mut Value, message: Value) -> Result<()> {
    let at = message["at"].as_str().ok_or(Unsupported)?;
    let count_user = task["mode"] == "muse" && message["role"] == "user" &&
        db.query_row("SELECT coalesce(julianday(?1)>=julianday(?2),0)", params![at,task["createdAt"].as_str().ok_or(Unsupported)?], |r| r.get::<_,bool>(0))?;
    records::index_message(db,task["id"].as_str().ok_or(Unsupported)?,&message,message["text"].as_str().ok_or(Unsupported)?,count_user)?;
    records::push_message(task,message)
}
mod context_review { use super::*; include!("closed_draft_context_review.rs"); }
pub(super) mod checkpoints { include!("closed_saved_checkpoints.rs"); }
mod recovery {
    use super::*;
    include!("closed_exec_recovery.rs");
}
pub(super) use recovery::{process_slot as scheduled_recovery_slot, recover_schedule_in_transaction, scheduled_receipt_pending};
mod records {
    use super::*;
    include!("closed_exec_records.rs");
}
pub(super) use records::index_run_activities;
mod scheduled { use super::*; include!("closed_exec_scheduled.rs"); }
#[path="closed_goal_continuation.rs"]
pub(super) mod goal;
pub use goal::SavedGoalReview;
mod queued { include!("closed_exec_queue.rs"); }
use queued::QueuedPlan;
#[path="closed_exec_queue_sequence.rs"]
mod sequence;
pub use sequence::{QueueResumeState,RetainedQueueResume,SavedQueueSequence,ReviewedQueueStep};

#[derive(Clone, Debug)]
pub struct SavedExecInput {
    // Issued only after an explicit Chat only action and local readiness checks.
    chat_only: bool,
    pub files:Vec<SavedTurnFile>,
    queued: Option<QueuedPlan>,
    goal: Option<goal::GoalTurn>,
    pub project_id: String,
    pub task_id: String,
    pub workspace_root: String,
    pub draft_text: String,
    pub prompt: String,
    pub mode: RestrictedTurnMode,
    pub reasoning: String,
    pub approval: String,
    pub budget: Option<String>,
    pub model: Option<String>,
}
#[derive(Clone, Debug)]
pub struct SavedExecResult {
    sequence_source:Option<(String,sequence::SequenceBasis,sequence::SequenceBasis)>,
    pub prompt_id: String,
    pub result: String,
    pub acceptance: String,
    pub cleanup_confirmed: bool,
    /// Live classification only. Never persist CLI diagnostics or infer them on recovery.
    pub fault: Option<RestrictedTurnFault>,
}
#[derive(PartialEq, Eq)]
struct Rows {
    app: String,
    task: String,
    project: String,
    draft: Option<String>,
    background: bool,
}
fn rows(db: &Connection, project: &str, task: &str) -> Result<Rows> {
    current_schema(db)?;
    let (app,t,p):(String,String,String)=db.query_row("SELECT a.json,t.json,p.json FROM app a JOIN tasks t ON t.id=?1 JOIN projects p ON p.id=?2
        WHERE a.id=1 AND json_extract(a.json,'$.task.id')=t.id AND json_extract(a.json,'$.activeProject.id')=p.id
        AND json_extract(t.json,'$.projectId')=p.id AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(t.json AS BLOB))<=?3
        AND length(CAST(p.json AS BLOB))<=?3",params![task,project,MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(Stale)?;
    let d:Option<Option<String>>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=?2 THEN json END FROM code_drafts WHERE draft_key=?1",params![format!("{project}:{task}"),DRAFT_LIMIT],|r|r.get(0)).optional()?;
    let draft = match d {
        Some(None) => return Err(Unsupported),
        Some(d) => d,
        None => None,
    };
    Ok(Rows {
        app,
        task: t,
        project: p,
        draft,
        background: false,
    })
}
// A settled selected model chat can edit its original goal after a run. Retain the
// running/uncertain receipt and full-source consistency checks used for native turns.
pub(super) fn editable_settled_goal(db:&Connection,app:&Value,task:&Value)->Result<bool>{
    if &app["task"]!=task || !task["runs"].as_array().is_some_and(|r|!r.is_empty()) {return Ok(false);}
    let Some(id)=task["id"].as_str()else{return Ok(false);};
    let Some(project)=task["projectId"].as_str()else{return Ok(false);};
    let p=rows(db,project,id)?;
    Ok(state_for(app,task,&parse(&p.project)?,None,None).is_ok() && records::eligible(db,id).is_ok())
}
fn parse(raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|_| Unsupported)
}
pub(super) fn validate_options(opts:&Value,require_ask:bool)->Result<()> {
        if (require_ask && opts["approval"] != "ask")
            || !matches!(opts["approval"].as_str(),Some("ask"|"auto"|"never"))
            || !opts.as_object().is_some_and(|o| {
                o.keys()
                    .all(|k| matches!(k.as_str(), "model" | "approval" | "reasoning" | "budget"))
            })
            || !matches!(
                opts["reasoning"].as_str(),
                Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra")
            )
            || opts
                .get("budget")
                .is_some_and(|v| !matches!(v.as_str(), Some("standard" | "extended" | "deep")))
            || opts.get("model").is_some_and(|v| {
                v.as_str().is_none_or(|s| {
                    s.is_empty()
                        || s.len() > 200
                        || !s.as_bytes()[0].is_ascii_alphanumeric()
                        || !s
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
                })
            })
        {
            return Err(Unsupported);
        }
    Ok(())
}
fn state(app: &Value, t: &Value, p: &Value, reviewer:Option<&Value>) -> Result<()> {
    state_for(app,t,p,reviewer,None)
}
fn state_for(app:&Value,t:&Value,p:&Value,reviewer:Option<&Value>,driver:Option<&Value>)->Result<()> {
    if app["task"] != *t
        || !OrdinarySourceRoots::selected_project_matches(&app["activeProject"],p)
        || !app["projects"]
            .as_array()
            .is_some_and(|v| v.iter().filter(|row| row["id"] == p["id"]).eq([p]))
    {
        return Err(Stale);
    }
    let mut summaries = app["tasks"]
        .as_array()
        .ok_or(Unsupported)?
        .iter()
        .filter(|v| v["id"] == t["id"]);
    let summary = summaries.next().ok_or(Stale)?;
    if summaries.next().is_some()
        || summary["projectId"] != p["id"]
        || summary["updatedAt"] != t["updatedAt"]
    {
        return Err(Stale);
    }
    let optional_array = |v: &Value| v.is_null() || v.is_array();
    if app["busy"] != false
        || app["preview"]["status"] != "stopped"
        || app["runtime"]["permissionVerified"] == true
        || !app["runtime"]["pending"].is_null()
        || !app["runtime"]["sessionId"].is_null()
        || matches!(
            app["runtime"]["cleanup"].as_str(),
            Some("pending" | "unconfirmed")
        )
        || t["mode"] != "muse"
        || t["archived"] == true
        || !t["nativeSession"].is_null()
        || driver.map_or(t["goal"]["driver"]["armed"]==true,|expected|expected!=&t["goal"]["driver"] || t["goal"]["driver"]["armed"]!=true || t["promptQueue"].as_array().is_some_and(|q|!q.is_empty()))
        || t["check"]["status"] == "running"
        || t["validationRun"]["status"] == "running"
        || !t["recentContext"]["stagedDigest"].is_null()
        || reviewer.map_or(!t["reviewContract"].is_null(),|expected|&t["reviewContract"]!=expected)
        || !t["messages"].as_array().is_some_and(|v| v.len() <= 150)
        || !optional_array(&t["runs"])
        || t["runs"].as_array().is_some_and(|v| {
            v.iter().any(|run| {
                    matches!(
                        run["status"].as_str(),
                        Some("queued" | "working" | "waiting")
                    )
                })
        })
        || !optional_array(&t["promptQueue"])
        || t["promptQueue"].as_array().is_some_and(|q| {
            !q.is_empty()
                && (t["queuePaused"] != true
                    || t["queueHold"] != true
                    || q.iter().any(|i| i["delivery"] == "sending"))
        })
        || app["tasks"]
            .as_array()
            .is_none_or(|list| list.iter().any(|i| i["runtimeBusy"] == true))
    {
        return Err(Unsupported);
    }
    Ok(())
}
struct Fence {
    transaction:Option<ChatTransaction>,
    roots: OrdinarySourceRoots,
    workspace: Arc<OrdinaryModelWorkspace>,
    file: Identity,
    sample: Mutex<(DatabaseStamp, u64, Option<Instant>)>,
    valid: AtomicBool,
}
impl Fence {
    fn current(&self) -> bool {
        if !self.valid.load(Ordering::Acquire) {
            return false;
        }
        let Ok(mut sample) = self.sample.lock() else {
            return false;
        };
        if let Some(tx)=&self.transaction {
            if sample.2.is_some_and(|last|last.elapsed()<Duration::from_millis(100)){return true;}
            let checked=tx.with_read(&self.roots,Instant::now()+Duration::from_secs(5),|_|Ok(()));
            if let Err(_error)=checked {
                #[cfg(feature = "private-window-tests")]
                eprintln!("private saved turn lifetime: {_error:?}");
                self.valid.store(false,Ordering::Release);
                return false;
            }
            sample.2=Some(Instant::now());return true;
        }
        if self.roots.controller_epoch().load(Ordering::Acquire) != sample.1 {
            return false;
        }
        if sample
            .2
            .is_some_and(|last| last.elapsed() < Duration::from_millis(100))
        {
            return true;
        }
        let checked = (|| -> Result<()> {
            self.roots.check_project_workspace(&self.workspace)?;
            clean(&self.roots)?;
            let db = database_file(&self.roots, 1)?;
            check_regular(&db, self.file)?;
            if database_stamp(&db)? != sample.0 {
                return Err(Stale);
            }
            Ok(())
        })();
        if checked.is_err() {
            self.valid.store(false, Ordering::Release);
            return false;
        }
        sample.2 = Some(Instant::now());
        true
    }
}
struct Source {
    transaction:Option<ChatTransaction>,
    roots: OrdinarySourceRoots,
    workspace: Arc<OrdinaryModelWorkspace>,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    rows: Rows,
    project: String,
    task: String,
    scheduled: Option<super::schedules::SavedScheduleOccurrence>,
}
impl Source {
    fn scoped_rows(&self, db: &Connection) -> Result<Rows> {
        if let Some(occurrence) = &self.scheduled {
            occurrence.verify_owner(db, Some(&self.task))?;
            scheduled::scheduled_rows(db, &self.project, &self.task)
        } else { rows(db, &self.project, &self.task) }
    }
    fn current(&self, deadline: Instant) -> Result<()> {
        if let Some(tx)=&self.transaction{return self.parallel_current(tx,deadline);}
        self.roots.check_project_workspace(&self.workspace)?;
        let (file, stamp, epoch, now) = read_closed_db(&self.roots, deadline, |db| {
            self.scoped_rows(db)
        })?;
        if file != self.file || stamp != self.stamp || epoch != self.epoch || now != self.rows {
            return Err(Stale);
        }
        Ok(())
    }
    fn edit(
        &mut self,
        deadline: Instant,
        edit: impl FnOnce(&Connection, &Rows) -> Result<()>,
    ) -> Result<()> {
        if let Some(tx)=self.transaction.clone(){return self.parallel_edit(&tx,deadline,edit);}
        let (post, expected_epoch) = commit_closed(
            &self.roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                if self.scoped_rows(db)? != self.rows {
                    return Err(Stale);
                }
                edit(db, &self.rows)?;
                self.scoped_rows(db)
            },
            || Ok(self.roots.check_project_workspace(&self.workspace)?),
        )?;
        let (id, stamp, epoch, actual) = read_closed_db(&self.roots, deadline, |db| {
            self.scoped_rows(db)
        })
        .map_err(|_| Unknown)?;
        if id != self.file || epoch != expected_epoch || post != actual {
            return Err(Unknown);
        }
        self.rows = actual;
        self.stamp = stamp;
        self.epoch = epoch;
        Ok(())
    }
    fn stamp(&self) -> DatabaseStamp {
        DatabaseStamp {
            counter: self.stamp.counter,
            modified: self.stamp.modified,
            bytes: self.stamp.bytes,
        }
    }
}
// The companion supplies text only. It cannot select a binary, configuration,
// approval policy, files or an alternate connection. Hold revocation through
// the last readiness check, then let the accepted run's normal owner finish.
struct MobileTurnGrant {
    receipt: crate::ordinary_profile::MobileCommandReceipt,
    dispatched: AtomicBool,
}

pub struct SavedExecReview {
    mobile: Option<Arc<MobileTurnGrant>>,
    navigation:Option<SavedChatNavigation>,
    navigation_admitted:bool,
    source: Source,
    input: SavedExecInput,
    prepared: context::PreparedContext,
    slot: Option<File>,
}
impl SavedExecReview {
    pub fn can_chat_only(&self) -> bool {
        self.is_background_eligible()
            && self.mobile.is_none()
            && self.source.roots.work_controller.is_none()
            && self.source.rows.draft.is_some()
            && self.input.mode == RestrictedTurnMode::ChatNoShell
            && self.input.files.is_empty()
            && self.prepared.attachments.is_empty()
            && self.prepared.summary["replayedFiles"] == 0
            && self.prepared.summary.get("recentContext").is_none()
            && parse(&self.source.rows.task).is_ok_and(|task| {
                (task["promptQueue"].is_null() || task["promptQueue"].as_array().is_some_and(Vec::is_empty))
                    && task["goal"]["status"] != "active"
                    && task["goal"]["driver"]["armed"] != true
                    && task["reviewContract"].is_null()
            })
    }

    pub(crate) fn choose_chat_only(&mut self) -> Result<()> {
        if self.input.chat_only || !self.can_chat_only() {
            return Err(Unsupported);
        }
        self.input.chat_only = true;
        self.prepared.summary["receipt"]["nativeChatOnly"] = json!(true);
        Ok(())
    }

    pub(crate) fn chat_only(&self) -> bool {
        self.input.chat_only
    }

    pub(crate) fn schedule_deadline(&self) -> Option<Instant> {
        self.input.goal.as_ref().map(|g|g.deadline).or_else(|| self.source.scheduled.as_ref().map(|occurrence| occurrence.deadline()))
    }
    pub fn load(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Self> {
        Self::load_source(profile,project,task,None,None,None,None,deadline)
    }
    pub fn load_queue_head(profile:Arc<OrdinaryProfile>,project:&str,task:&str,review:&SavedQueue,deadline:Instant)->Result<Self>{
        Self::load_source(profile,project,task,Some((review,RestrictedTurnMode::Plan)),None,None,None,deadline)
    }
    pub fn load_selected_queue_plan(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str,
        review: &SavedQueue, position: usize, deadline: Instant,
    ) -> Result<Self> {
        Self::load_original(profile, project, task, Some((review, RestrictedTurnMode::Plan, position, false)),
            None, None, None, None, None, deadline)
    }
    pub fn load_selected_queue_chat(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str,
        review: &SavedQueue, position: usize, deadline: Instant,
    ) -> Result<Self> {
        Self::load_original(profile, project, task, Some((review, RestrictedTurnMode::ChatNoShell, position, true)),
            None, None, None, None, None, deadline)
    }
    fn load_source(profile:Arc<OrdinaryProfile>,project:&str,task:&str,queue:Option<(&SavedQueue,RestrictedTurnMode)>,reviewer:Option<(&Value,&str)>,scheduled:Option<(super::schedules::SavedScheduleOccurrence,File)>,goal:Option<&goal::GoalTurn>,deadline:Instant)->Result<Self>{
        Self::load_original(profile,project,task,queue.map(|(q, mode)| (q, mode, 0, false)),reviewer,scheduled,goal,None,None,deadline)
    }
    pub fn load_mobile(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str, text: &str,
        receipt: crate::ordinary_profile::MobileCommandReceipt,
        deadline: Instant,
    ) -> Result<Self> {
        if !receipt.owns_profile(&profile) || !receipt.permits("send", project, task, Some(text)) || !receipt.authorized() {
            return Err(Stale);
        }
        let grant = Arc::new(MobileTurnGrant {
            receipt,
            dispatched: AtomicBool::new(false),
        });
        Self::load_original(profile, project, task, None, None, None, None, None, Some((text, grant)), deadline)
    }
    pub(crate) fn load_work(roots:OrdinarySourceRoots,project:&str,task:&str,prompt:&str,deadline:Instant)->Result<Self>{
        if roots.work_controller.is_none(){return Err(Unsupported)}
        Self::load_original(roots.profile.clone(),project,task,None,None,None,None,Some((roots,prompt)),None,deadline)
    }
    pub(crate) fn work_roots(&self,deadline:Instant)->Result<OrdinarySourceRoots>{
        if self.source.roots.work_controller.is_none(){return Err(Unsupported)}
        self.source.current(deadline)?;
        Ok(self.source.roots.clone())
    }
    fn load_original(profile:Arc<OrdinaryProfile>,project:&str,task:&str,queue:Option<(&SavedQueue,RestrictedTurnMode,usize,bool)>,reviewer:Option<(&Value,&str)>,scheduled:Option<(super::schedules::SavedScheduleOccurrence,File)>,goal:Option<&goal::GoalTurn>,work:Option<(OrdinarySourceRoots,&str)>,mobile:Option<(&str,Arc<MobileTurnGrant>)>,deadline:Instant)->Result<Self>{
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots=match &work {Some((roots,_))=>roots.clone(),None=>OrdinarySourceRoots::prepare(profile)?};
        let (file, stamp, epoch, raw) = read_closed_db(&roots, deadline, |db| {
            let raw = if let Some((occurrence,_))=&scheduled { occurrence.verify(db,Some(task))?; scheduled::scheduled_rows(db,project,task)? } else { rows(db, project, task)? };
            records::eligible(db, task)?;
            Ok(raw)
        })?;
        let a = parse(&raw.app)?;
        let t = parse(&raw.task)?;
        let p = parse(&raw.project)?;
        let mut checked_app=a.clone();
        if scheduled.is_some() { checked_app["task"]=t.clone(); checked_app["activeProject"]=p.clone(); }
        state_for(&checked_app, &t, &p,reviewer.map(|r|r.0),goal.map(|g|&g.driver))?;
        let (queued,draft,opts)=if let Some(prompt)=work.as_ref().map(|(_,text)|text).or_else(||mobile.as_ref().map(|(text,_)|text)) {
            if work.is_some() && raw.draft.is_some(){return Err(Unsupported)}
            (None,json!({"text":prompt,"mode":"chat","files":[],"images":[],"annotations":[]}),t.get("runOptions").cloned().unwrap_or_else(||json!({"reasoning":"high","approval":"ask","budget":"extended"})))
        } else if let Some((occurrence,_))=&scheduled {
            (None,json!({"text":occurrence.spec().prompt,"mode":"chat","files":[],"images":[],"annotations":[]}),serde_json::to_value(&occurrence.spec().run_options).map_err(|_|Unsupported)?)
        } else if let Some(g)=goal {
            (None,json!({"text":g.prompt,"mode":"chat","files":[],"images":[],"annotations":[]}),t.get("runOptions").cloned().unwrap_or_else(|| json!({"reasoning":"high","approval":"ask","budget":"extended"})))
        } else if let Some((review,mode,position,single_chat))=queue {
            review.check_turn_review(project,task,file,&stamp,epoch,&raw.task,raw.draft.as_deref())?;
            let (marker,payload,options)=QueuedPlan::review_at(&t,review,mode,position,single_chat)?;
            (Some(marker),payload,options)
        }else{
            (None,parse(raw.draft.as_deref().ok_or(Unsupported)?)?,
             t.get("runOptions").cloned().unwrap_or_else(||json!({"reasoning":"high","approval":"ask","budget":"extended"})))
        };
        if !draft.as_object().is_some_and(|o| {
            o.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "text" | "mode" | "files" | "images" | "annotations" | "updatedAt"
                )
            })
        }) || ["images", "annotations"].iter().any(|k| {
            draft
                .get(k)
                .is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty()))
        }) {
            return Err(Unsupported);
        }
        let text = draft["text"]
            .as_str()
            .filter(|s| {
                !s.trim().is_empty() && !s.contains('\0') && s.encode_utf16().count() <= 16000
            })
            .ok_or(Unsupported)?;
        let mode = match draft["mode"].as_str() {
            Some("chat") => RestrictedTurnMode::ChatNoShell,
            Some("plan") => RestrictedTurnMode::Plan,
            _ => return Err(Unsupported),
        };
        validate_options(&opts,queued.is_none())?;
        let root = p["root"].as_str().ok_or(Unsupported)?;
        let workspace = Arc::new(roots.hold_project_workspace(root)?);
        let refs=context::references(&draft)?;
        let prepared = context::assemble(
            &t,
            &p,
            a["memories"].as_str().ok_or(Unsupported)?,
            text,
            &refs,
            &roots,
            &workspace,
            deadline,
        )?;
        if let Some((contract,prompt))=reviewer {
            if text!=prompt || mode!=RestrictedTurnMode::Plan || opts["approval"]!="ask" || opts["budget"]!="standard" ||
                prepared.revision!=contract["inputRevision"] || &t["baselineRevision"]!=&contract["sourceRevision"] ||
                !t["runs"].as_array().is_some_and(Vec::is_empty){return Err(Stale);}
        }
        let input = SavedExecInput {
            chat_only: false,
            files:refs,
            queued,
            goal:goal.cloned(),
            project_id: project.into(),
            task_id: task.into(),
            workspace_root: root.into(),
            draft_text: text.into(),
            prompt: prepared.prompt.clone(),
            mode:if reviewer.is_some(){RestrictedTurnMode::IndependentReview}else{mode},
            reasoning: opts["reasoning"].as_str().ok_or(Unsupported)?.into(),
            approval: opts["approval"].as_str().ok_or(Unsupported)?.into(),
            budget: opts["budget"].as_str().map(str::to_owned),
            model: opts["model"].as_str().map(str::to_owned),
        };
        let source = Source {
            transaction:None,
            roots,
            workspace,
            file,
            stamp,
            epoch,
            rows: raw,
            project: project.into(),
            task: task.into(),
            scheduled: scheduled.as_ref().map(|(occurrence,_)| occurrence.clone()),
        };
        if goal.is_some_and(|g|g.before!=sequence::SequenceBasis::read(&source) || g.deadline<=Instant::now()){return Err(Stale);}
        source.current(deadline)?;
        Ok(Self {
            source,
            input,
            prepared,
            mobile: mobile.map(|(_, grant)| grant),
            slot: scheduled.map(|(_,slot)|slot),
            navigation:None,navigation_admitted:false,
        })
    }
    pub fn input(&self) -> &SavedExecInput {
        &self.input
    }
    pub(super) fn issued_reviewer(profile:Arc<OrdinaryProfile>,project:&str,task:&str,contract:&Value,prompt:&str,deadline:Instant)->Result<Self>{
        Self::load_source(profile,project,task,None,Some((contract,prompt)),None,None,deadline)
    }
    pub fn queued_plan_position(&self) -> Option<usize> {
        self.input.queued.as_ref().filter(|_| self.input.mode == RestrictedTurnMode::Plan).map(|q| q.position)
    }
    pub fn is_queued_plan(&self)->bool{self.input.queued.is_some() && self.input.mode==RestrictedTurnMode::Plan}
    pub fn queued_chat_position(&self) -> Option<usize> {
        self.input.queued.as_ref().filter(|q| q.single_chat && self.input.mode == RestrictedTurnMode::ChatNoShell).map(|q| q.position)
    }
    pub(crate) fn profile(&self) -> Arc<OrdinaryProfile> {
        self.source.roots.profile.clone()
    }
    pub fn prepare(
        mut self,
        binary: &str,
        host_version: Option<&str>,
        deadline: Instant,
    ) -> Result<SavedExecAdmission> {
        if !Path::new(binary).is_absolute()
            || binary.chars().any(char::is_control)
            || binary.len() > 32767
            || host_version
                .is_some_and(|s| s.is_empty() || s.len() > 128 || s.chars().any(char::is_control))
        {
            return Err(Unsupported);
        }
        let queue_source=self.input.queued.as_ref().filter(|q|q.resumed).map(|q|(q.id.clone(),sequence::SequenceBasis::read(&self.source)));
        if self.mobile.is_some() && (!self.navigation_admitted || self.navigation.is_none()) {
            return Err(Stale);
        }
        let transaction=if self.navigation.is_some(){Some(self.claim_draft(deadline)?)}else{None};
        let slot = if transaction.is_some(){None}else{Some(match self.slot.take() { Some(slot)=>slot, None=>recovery::process_slot(&self.source.roots)? })};
        self.source.current(deadline)?;
        // Keep the freshly checked content and namespace pinned through the
        // intent transaction. The review itself leaves project files editable.
        let source_at_commit = context::verify_revision(
            &self.source.roots,
            &self.source.workspace,
            &self.input.workspace_root,
            &self.prepared.revision,
            deadline,
        )?;
        let mut ids = None;
        let work_request=self.source.roots.work_controller.as_ref().map(|w|(w.item.clone(),w.display.clone()));
        self.source.edit(deadline, |db, raw| {
            if self.mobile.as_ref().is_some_and(|grant| !grant.receipt.authorized()) { return Err(Stale); }
            ids = Some(records::begin(
                db,
                raw,
                &self.input,
                &self.prepared,
                binary,
                host_version,
            )?);
            if self.mobile.is_some() {
                let prompt = &ids.as_ref().ok_or(Unknown)?.0;
                if db.execute("UPDATE execution_receipts SET json=json_set(json,'$.nativeMobileText',json('true')) WHERE id=?1 AND task_id=?2",params![prompt,self.input.task_id])? != 1 {
                    return Err(Stale);
                }
            }
            if let Some((item,display))=&work_request {
                let prompt=&ids.as_ref().ok_or(Unknown)?.0;
                if db.execute("UPDATE execution_receipts SET json=json_set(json,'$.nativeWorkRequest',json_object('itemId',?1,'display',?2)) WHERE id=?3 AND task_id=?4",params![item,display,prompt,self.input.task_id])?!=1{return Err(Stale);}
            }
            if let Some(tx)=&transaction {
                let prompt=&ids.as_ref().ok_or(Unknown)?.0;
                if db.execute("UPDATE execution_receipts SET json=json_set(json,'$.nativeConcurrentDraft',json('true')) WHERE id=?1 AND task_id=?2",params![prompt,self.input.task_id])?!=1{return Err(Stale);}
                tx.bind(None,Some(prompt))?;
            }
            Ok(())
        })?;
        let (prompt_id, assistant_id, evicted) = ids.ok_or(Unknown)?;
        if !evicted.is_empty() {
            let (file, _, _, ()) = read_closed_db(&self.source.roots, deadline, |db| {
                if self.source.scoped_rows(db)? != self.source.rows { return Err(Stale); }
                for image in &evicted {
                    super::navigation::release_removed_images(db, &self.source.roots, &self.input.project_id, &json!({"images":[image]}), &json!({"images":[]}))?;
                }
                Ok(())
            }).map_err(|_| Unknown)?;
            if file != self.source.file { return Err(Unknown); }
        }
        if let Some(scope)=&self.source.roots.work_controller {
            super::super::closed_work_library::run::publish_display(&self.source.roots,scope,&prompt_id).map_err(|_|Unknown)?;
        }
        if let (Some(tx),Some(grant))=(&transaction,&self.navigation){
            // The execution intent is already durable. Failure to publish
            // navigation ownership cannot be reported as a fresh rejection.
            tx.publish_to(grant).map_err(|_|Unknown)?;
        }
        let fence = Arc::new(Fence {
            transaction,
            roots: self.source.roots.clone(),
            workspace: self.source.workspace.clone(),
            file: self.source.file,
            sample: Mutex::new((self.source.stamp(), self.source.epoch, None)),
            valid: AtomicBool::new(true),
        });
        let revision = self.prepared.revision.clone();
        let files = self.prepared.files.clone();
        Ok(SavedExecAdmission {
            mobile: self.mobile,
            queue_source,
            attachment_inputs:(self.source.roots.work_controller.is_some() || !self.input.files.is_empty()).then_some(source_at_commit),
            _slot: slot,
            source: self.source,
            input: self.input,
            revision,
            files,
            prompt_id,
            assistant_id,
            fence,
            submitted: false,
            observed: None,
        })
    }
}
pub struct SavedExecAdmission {
    mobile: Option<Arc<MobileTurnGrant>>,
    attachment_inputs:Option<context::VerifiedSources>,
    queue_source:Option<(String,sequence::SequenceBasis)>,
    _slot: Option<File>,
    source: Source,
    input: SavedExecInput,
    revision: String,
    files: Value,
    prompt_id: String,
    assistant_id: String,
    fence: Arc<Fence>,
    submitted: bool,
    observed: Option<Value>,
}
impl SavedExecAdmission {
    pub fn input(&self) -> &SavedExecInput {
        &self.input
    }
    pub fn prompt_id(&self) -> &str {
        &self.prompt_id
    }
    pub fn runtime_fence(&self) -> impl Fn() -> bool + Send + Sync + 'static {
        let weak = Arc::downgrade(&self.fence);
        let mobile = self.mobile.clone();
        move || {
            weak.upgrade().is_some_and(|f| f.current()) && mobile.as_ref().is_none_or(|grant| {
                grant.dispatched.load(Ordering::Acquire)
                    // Readiness probes can run before the actual process is
                    // resumed. Revalidate the device at every pre-dispatch
                    // fence, including the final suspended launch check.
                    || grant.receipt.authorized()
            })
        }
    }
    pub fn assert_current(&self, deadline: Instant) -> Result<()> {
        self.source.current(deadline)?;
        if !self.submitted {
            context::verify_revision(
                &self.source.roots,
                &self.source.workspace,
                &self.input.workspace_root,
                &self.revision,
                deadline,
            )?;
        }
        Ok(())
    }
    fn edit(
        &mut self,
        deadline: Instant,
        op: impl FnOnce(&Connection, &Rows) -> Result<()>,
    ) -> Result<()> {
        let mut sample = self.fence.sample.lock().map_err(|_| Unknown)?;
        if !self.fence.valid.load(Ordering::Acquire) {
            return Err(Stale);
        }
        let changed = self.source.edit(deadline, op);
        if changed.is_err() {
            #[cfg(feature = "private-window-tests")]
            eprintln!("private saved turn journal: {:?}, dispatched={}, observed={}", changed.as_ref().err(), self.submitted, self.observed.is_some());
            self.fence.valid.store(false, Ordering::Release);
            return changed;
        }
        *sample = (self.source.stamp(), self.source.epoch, None);
        Ok(())
    }
    pub fn mark_dispatched(&mut self, deadline: Instant) -> Result<()> {
        if self.submitted {
            return Err(Stale);
        }
        let id = self.prompt_id.clone();
        let task = self.input.task_id.clone();
        let occurrence=self.source.scheduled.clone();
        self.edit(deadline, |db, _| { if let Some(occurrence)=occurrence { occurrence.running(db,&task)?; } records::dispatch(db, &task, &id) })?;
        self.submitted = true;
        if let Some(grant) = &self.mobile { grant.dispatched.store(true, Ordering::Release); }
        self.attachment_inputs.take();
        Ok(())
    }
    pub fn observe(&mut self, fold: &RestrictedTurnFold, deadline: Instant) -> Result<()> {
        if !self.submitted {
            return Err(Stale);
        }
        let Some(next) = fold.observed() else {
            return Ok(());
        };
        if self.observed.as_ref() == Some(&next) {
            return Ok(());
        }
        if self
            .observed
            .as_ref()
            .is_some_and(|old| !records::correlated(old, &next))
        {
            return Err(Stale);
        }
        let id = self.prompt_id.clone();
        self.edit(deadline, |db, raw| records::observe(db, raw, &id, &next))?;
        self.observed = Some(next);
        Ok(())
    }
    pub fn finish(
        mut self,
        fold: RestrictedTurnFold,
        outcome: &RestrictedTurnOutcome,
        deadline: Instant,
    ) -> Result<SavedExecResult> {
        let seen = fold.observed();
        if self.observed.as_ref().is_some_and(|old| {
            seen.as_ref()
                .is_none_or(|next| !records::correlated(old, next))
        }) {
            return Err(Unknown);
        }
        let received = fold.received_text().to_owned();
        let completed = if self.submitted
            && outcome.dispatched
            && outcome.cleanup_confirmed
            && matches!(
                outcome.fault,
                None | Some(
                    RestrictedTurnFault::ProcessFailed
                        | RestrictedTurnFault::Authentication
                        | RestrictedTurnFault::Billing
                )
            ) {
            outcome.exit_code.and_then(|exit| fold.finish(exit).ok())
        } else {
            None
        };
        let accepted = seen.as_ref().is_some_and(|v| v["inputAccepted"] == true);
        let no_send = !self.submitted && !outcome.dispatched && outcome.cleanup_confirmed;
        let result = if no_send {
            "rejected"
        } else if !outcome.cleanup_confirmed {
            "unknown"
        } else if let Some(value) = &completed {
            match value["terminal"].as_str() {
                Some("completed") if accepted => "completed",
                Some("failed") if accepted => "failed",
                Some("cancelled") if accepted => "cancelled",
                _ => "unknown",
            }
        } else if accepted && (outcome.fault == Some(RestrictedTurnFault::Cancelled)
            || (self.source.scheduled.is_some() || self.input.goal.is_some()) && outcome.fault == Some(RestrictedTurnFault::Deadline)) {
            "cancelled"
        } else {
            "unknown"
        };
        let acceptance = if no_send {
            "rejected"
        } else if accepted {
            "accepted"
        } else {
            "unknown"
        };
        let mut status = SavedExecResult {
            sequence_source:None,
            prompt_id: self.prompt_id.clone(),
            result: result.into(),
            acceptance: acceptance.into(),
            cleanup_confirmed: outcome.cleanup_confirmed,
            fault: outcome.fault,
        };
        let capture = if matches!(result, "completed" | "failed" | "cancelled") {
            // A slow workspace may lose its change report. Leave time to
            // persist the already observed model result and cleanup evidence.
            let remaining = deadline.saturating_duration_since(Instant::now());
            let capture_deadline = deadline - (remaining / 4).min(Duration::from_secs(1));
            context::run_change_finish(
                &self.source.roots,
                &self.source.workspace,
                &self.input.workspace_root,
                &self.files,
                capture_deadline,
            )
            .ok()
        } else {
            None
        };
        let id = self.prompt_id.clone();
        let assistant = self.assistant_id.clone();
        self.edit(deadline, |db, raw| {
            records::finish(
                db,
                raw,
                &id,
                &assistant,
                &status,
                seen.as_ref(),
                completed.as_ref(),
                &received,
                capture.as_ref().map(|finished| &finished.record),
            )
        })?;
        self.fence.valid.store(false, Ordering::Release);
        if status.result=="rejected" && self.source.roots.work_controller.is_some() {
            super::super::closed_work_library::run::undo_unsubmitted(&self.source.roots).map_err(|_|Unknown)?;
        }
        if status.result=="completed" && status.acceptance=="accepted" && status.cleanup_confirmed {if let Some((head,before))=self.queue_source.take(){status.sequence_source=Some((head,before,sequence::SequenceBasis::read(&self.source)));}}
        if let Some(g)=&self.input.goal { *g.after.lock().map_err(|_|Unknown)?=Some(sequence::SequenceBasis::read(&self.source)); }
        Ok(status)
    }
}

pub(super) fn save_selected_check(db:&Connection,project:&str,task:&str,edit:impl FnOnce(&mut Value)->Result<()>)->Result<()>{
    let raw=rows(db,project,task)?;let mut t=parse(&raw.task)?;let a=parse(&raw.app)?;let p=parse(&raw.project)?;
    if a["task"]!=t||!OrdinarySourceRoots::selected_project_matches(&a["activeProject"],&p){return Err(Stale);}
    edit(&mut t)?;records::save(db,&raw,&mut t)
}
