//! Explicit, session-only Netlify hosting for a reviewed saved local source.
use super::*;
use crate::ordinary_code_actor::SitesHostingBundleTicket;
use crate::ordinary_code_view::sites::Version;
use sha2::{Digest,Sha256};
use std::collections::BTreeMap;
use gpui_kit::component::input::{InputEvent, InputState};
use musebench_platform::hosting::{Deploy, PendingStatus, PublicationHistory, Review, Session, Site, Team};
use musebench_platform::process::OrdinarySitesPreviewResources;

mod controls { include!("ordinary_startup_sites_hosting_controls.rs"); }
mod recovery { include!("ordinary_startup_sites_hosting_recovery.rs"); }

type Selection = (String, String, String);

const HOSTING_PAGE_SIZE: usize = 30;

// A new pane or a reopened pane must never reuse a rendered activation id.
fn next_hosting_attempt() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| value.checked_add(1))
        .expect("hosting activation identity exhausted")
}

#[derive(Clone, Copy)]
enum HostingList { Team, Site, Deploy, ReviewFiles }
impl HostingList {
    fn key(self) -> &'static str {
        match self { Self::Team=>"teams", Self::Site=>"sites", Self::Deploy=>"deployments", Self::ReviewFiles=>"review-files" }
    }
}

#[derive(Clone, Copy)]
struct HostingPage {
    page: usize,
    pages: usize,
    start: usize,
    end: usize,
    total: usize,
}
impl HostingPage {
    fn new(total:usize,page:usize)->Self {
        let pages=total.div_ceil(HOSTING_PAGE_SIZE).max(1);
        let page=page.min(pages-1);
        let start=page*HOSTING_PAGE_SIZE;
        let end=(start+HOSTING_PAGE_SIZE).min(total);
        Self{page,pages,start,end,total}
    }
}


#[derive(Clone, Copy, PartialEq, Eq)]
enum HostingAction { Create, Publish, Restore }

#[derive(Clone, PartialEq)]
enum PublishSource {
    Draft,
    Version(Version),
}
impl PublishSource {
    fn label(&self) -> String {
        match self {
            Self::Draft => "Current saved draft".into(),
            Self::Version(version) => format!("Retained saved version {} · ID {} · SHA-256 {}",
                version.number, version.id, version.hash),
        }
    }
    fn current(&self, hosting: &HostingUi) -> bool {
        match self {
            Self::Draft => true,
            Self::Version(version) => hosting.planned_version.as_ref() == Some(version),
        }
    }
    fn ticket(&self, actor:&LocalSitesActor, target:&Selection, inputs:&crate::ordinary_payload::OrdinaryPayload)
        -> Result<SitesHostingBundleTicket,musebench_bridge::HostError>
    {
        match self {
            Self::Draft => actor.hosting_bundle(target.0.clone(),target.1.clone(),target.2.clone(),inputs),
            Self::Version(version) => actor.hosting_version_bundle(target.0.clone(),target.1.clone(),target.2.clone(),
                version.id.clone(),version.hash.clone(),inputs),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HostingCopyKind { Review, Pending, Last }

#[derive(Clone, PartialEq, Eq)]
struct HostingCopySummary {
    target: Selection,
    account: String,
    team: Option<String>,
    site: Option<String>,
    attempt: u64,
    kind: HostingCopyKind,
    text: String,
}

struct PendingReview {
    review: Review,
    action: HostingAction,
    target: Selection,
    team: Option<String>,
    site: Option<String>,
    bundle_digest: Option<[u8;32]>,
    publish_source: Option<PublishSource>,
    file_page: usize,
}

struct PublicationHistoryView {
    history: PublicationHistory,
    page: usize,
    head: Option<u16>,
}

pub(super) struct HostingUi {
    target: Option<Selection>,
    planned_version: Option<Version>,
    session: Option<Session>,
    name: Entity<InputState>,
    team_filter: Entity<InputState>,
    site_filter: Entity<InputState>,
    deploy_filter: Entity<InputState>,
    _watch: Vec<Subscription>,
    team: Option<String>,
    site: Option<String>,
    deploys: Vec<Deploy>,
    deploy_site: Option<String>,
    team_page: usize,
    site_page: usize,
    deploy_page: usize,
    review: Option<PendingReview>,
    failed_review: Option<recovery::PendingFailure>,
    notice: String,
    pending_status: Option<PendingStatus>,
    pending_checked: bool,
    publication_history: Option<PublicationHistoryView>,
    last_receipt: Option<String>,
    running: bool,
    attempt: u64,
}
impl HostingUi {
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let name = cx.new(|cx| InputState::new(window,cx)
            .placeholder("New site name")
            .validate(|s,_| s.len()<=63 && s.bytes().all(|b|b.is_ascii_lowercase() || b.is_ascii_digit() || b==b'-')));
        let filter = |placeholder:&'static str,window:&mut Window,cx:&mut Context<OrdinaryStartupView>| {
            cx.new(|cx| InputState::new(window,cx).placeholder(placeholder)
                .validate(|s,_|s.encode_utf16().count()<=160 && !s.chars().any(char::is_control)))
        };
        let team_filter=filter("Filter teams by name or ID",window,cx);
        let site_filter=filter("Search sites by name, domain or ID",window,cx);
        let deploy_filter=filter("Filter deployments by ID, state or URL",window,cx);
        let mut watch=vec![cx.subscribe_in(&name,window,|_,_,event,_,cx| {
            if matches!(event,InputEvent::Change) { cx.notify(); }
        })];
        for (list,input) in [(HostingList::Team,&team_filter),(HostingList::Site,&site_filter),(HostingList::Deploy,&deploy_filter)] {
            watch.push(cx.subscribe_in(input,window,move |view,_,event,_,cx|{
                if matches!(event,InputEvent::Change) {
                    if let Some(sites)=view.sites.as_mut(){sites.hosting.set_page(list,0);}
                    cx.notify();
                }
            }));
        }
        Self { target:None,planned_version:None,session:None,name,team_filter,site_filter,deploy_filter,_watch:watch,team:None,site:None,
            deploys:Vec::new(),deploy_site:None,team_page:0,site_page:0,deploy_page:0,review:None,failed_review:None,notice:String::new(),
            pending_status:None,pending_checked:false,publication_history:None,last_receipt:None,running:false,attempt:next_hosting_attempt() }
    }
    pub(super) fn active(&self) -> bool { self.target.is_some() }
    pub(super) fn busy(&self) -> bool { self.running }
    fn reset_pages(&mut self) {
        self.team_page=0;
        self.site_page=0;
        self.deploy_page=0;
    }
    fn filtered_teams(&self,cx:&App)->Vec<&Team> {
        let query=self.team_filter.read(cx).value().trim().to_lowercase();
        self.session.as_ref().map_or_else(Vec::new,|session|session.teams().iter()
            .filter(|team|filter_matches(&query,[team.label.as_str(),team.slug.as_str(),team.id.as_str()]))
            .collect())
    }
    fn filtered_sites(&self,cx:&App)->Vec<&Site> {
        let query=self.site_filter.read(cx).value().trim().to_lowercase();
        self.session.as_ref().map_or_else(Vec::new,|session|session.sites().iter()
            .filter(|site|filter_matches(&query,[site.name.as_str(),site.id.as_str(),site.url.as_deref().unwrap_or("")]))
            .collect())
    }
    fn filtered_deploys(&self,cx:&App)->Vec<&Deploy> {
        let query=self.deploy_filter.read(cx).value().trim().to_lowercase();
        self.site.as_ref().filter(|id|self.deploy_site.as_ref()==Some(*id))
            .map_or_else(Vec::new,|id|self.deploys.iter().filter(|d|&d.site_id==id
                && filter_matches(&query,[d.id.as_str(),d.state.as_str(),d.url.as_deref().unwrap_or("")]))
                .collect())
    }
    fn deployment_total(&self)->usize {
        self.site.as_ref().filter(|id|self.deploy_site.as_ref()==Some(*id))
            .map_or(0,|id|self.deploys.iter().filter(|d|&d.site_id==id).count())
    }
    fn page(&self,list:HostingList,cx:&App)->HostingPage {
        let (total,index)=match list {
            HostingList::Team=>(self.filtered_teams(cx).len(),self.team_page),
            HostingList::Site=>(self.filtered_sites(cx).len(),self.site_page),
            HostingList::Deploy=>(self.filtered_deploys(cx).len(),self.deploy_page),
            HostingList::ReviewFiles=>self.review.as_ref().map_or((0,0),|review|(review.review.public_files().len(),review.file_page)),
        };
        HostingPage::new(total,index)
    }
    fn set_page(&mut self,list:HostingList,page:usize) {
        match list {
            HostingList::Team=>self.team_page=page,
            HostingList::Site=>self.site_page=page,
            HostingList::Deploy=>self.deploy_page=page,
            HostingList::ReviewFiles=>{if let Some(review)=self.review.as_mut(){review.file_page=page;}}
        }
    }
    pub(super) fn revoke(&mut self) {
        self.attempt=next_hosting_attempt();
        self.running=false;
        self.review=None;
        self.failed_review=None;
        self.session=None;
        self.target=None;
        self.planned_version=None;
        self.team=None;
        self.site=None;
        self.deploys.clear();
        self.deploy_site=None;
        self.reset_pages();
        self.pending_status=None;
        self.pending_checked=false;
        self.publication_history=None;
        self.last_receipt=None;
        self.notice.clear();
    }
    fn session_changed(&mut self, session: Session) {
        if self.team.as_ref().is_some_and(|id| !session.teams().iter().any(|team| &team.id==id)) {
            self.team=None;
        }
        if self.site.as_ref().is_some_and(|id| !session.sites().iter().any(|site| &site.id==id)) {
            self.site=None;
        }
        self.deploys.clear();
        self.deploy_site=None;
        self.reset_pages();
        self.review=None;
        self.failed_review=None;
        self.publication_history=None;
        self.session=Some(session);
    }
    fn set_publication_history(&mut self, history:Option<PublicationHistory>) {
        self.publication_history=history.map(|history| PublicationHistoryView {
            head:history.entries.first().map(|entry|entry.sequence),
            history,page:0,
        });
    }
    fn can_review_remote(&self)->bool {
        self.pending_checked && self.pending_status.is_none() && self.failed_review.is_none()
    }
    fn update_pending(&mut self,result:Result<Option<PendingStatus>,&'static str>)->Option<&'static str> {
        match result {
            Ok(status)=>{self.pending_status=status;self.pending_checked=true;None}
            Err(error)=>{self.pending_checked=false;Some(error)}
        }
    }
    fn copy_summary(&self,kind:HostingCopyKind)->Option<HostingCopySummary> {
        let session=self.session.as_ref()?;
        let target=self.target.as_ref()?.clone();
        let text=match kind {
            HostingCopyKind::Review=>{
                let pending=self.review.as_ref()?;
                if pending.target!=target || pending.team!=self.team || pending.site!=self.site
                    || pending.publish_source.as_ref().is_some_and(|source| !source.current(self)) {return None;}
                let mut text=format!("MuseBench Netlify hosting review\nStatus: Review prepared; confirmation required.\n{}",pending.review.summary());
                if let Some(source)=&pending.publish_source {
                    text.push_str(&format!("\nLocal source: {}",source.label()));
                }
                if pending.action!=HostingAction::Create {
                    if let Some(site)=self.site.as_ref().and_then(|id|session.sites().iter().find(|site| &site.id==id)){
                        if let Some(id)=&site.published_id {
                            text.push_str(&format!("\nPublished deployment observed in account list: {id}"));
                        }
                    }
                }
                text
            }
            HostingCopyKind::Pending=>{
                let pending=self.pending_status.as_ref()?;
                let mut text=format!("MuseBench Netlify hosting receipt\nAccount ID: {}\nAction: {}\nStatus: {}",
                    session.account().id,pending.action,if self.pending_checked{"Unresolved at last receipt check."}else{"Last observed unresolved receipt; current status unavailable."});
                let creating=pending.action.eq_ignore_ascii_case("Create");
                if creating {
                    if let Some(team)=&pending.create_team_id{text.push_str(&format!("\nRequested team ID: {team}"));}
                    if let Some(name)=&pending.create_name{text.push_str(&format!("\nRequested site name: {name}"));}
                }else{text.push_str(&format!("\nSite ID: {}",pending.site_id));}
                if let Some(source)=pending_source_label(pending) {text.push_str(&format!("\n{source}"));}
                if let Some(remote)=&pending.remote_id {
                    text.push_str(&format!("\n{}: {remote}",if creating{"Netlify site ID"}else{"Deployment ID"}));
                }else{text.push_str("\nNo verified remote ID recorded locally.");}
                text
            }
            HostingCopyKind::Last=>self.last_receipt.as_ref()?.clone(),
        };
        if text.is_empty() || text.len()>8192 || text.chars().any(|c|c.is_control() && c!='\n') {return None;}
        Some(HostingCopySummary{target,account:session.account().id.clone(),team:self.team.clone(),site:self.site.clone(),
            attempt:self.attempt,kind,text})
    }
    fn set_review(&mut self, action:HostingAction, target: Selection, publish_source: Option<PublishSource>,
        result: Result<(Review,Option<[u8;32]>),&'static str>) {
        match result {
            Ok((review,bundle_digest)) => {
                self.last_receipt=None;
                self.review=Some(PendingReview{review,action,target,team:self.team.clone(),site:self.site.clone(),bundle_digest,publish_source,file_page:0});
                self.notice="Review the exact hosting request before confirming.".into();
            }
            Err(error)=>{self.review=None;self.notice=error.into();}
        }
    }
}

fn pending_source_label(pending:&PendingStatus)->Option<String> {
    if pending.action!="Publish" { return None; }
    match (&pending.local_site_id,&pending.local_version_id,&pending.local_version_hash,&pending.local_revision) {
        (Some(site),Some(version),Some(hash),_) =>
            Some(format!("Original local source: retained saved version {version} · Site {site} · SHA-256 {hash}")),
        (Some(site),None,None,Some(revision)) =>
            Some(format!("Original local source: saved draft · Site {site} · Reviewed revision {revision}")),
        (None,None,None,Some(revision)) =>
            Some(format!("Original local source: saved draft at reviewed revision {revision}")),
        _=>Some("Original local source identity unavailable in this receipt.".into()),
    }
}

fn filter_matches<const N:usize>(query:&str,fields:[&str;N])->bool {
    query.is_empty() || fields.into_iter().any(|field|field.to_lowercase().contains(query))
}

fn bundle_digest(files:&BTreeMap<String,Vec<u8>>)->[u8;32] {
    let mut hash=Sha256::new();
    for (name,data) in files {
        for bytes in [name.as_bytes(),data.as_slice()] {
            hash.update((bytes.len() as u64).to_be_bytes());
            hash.update(bytes);
        }
    }
    hash.finalize().into()
}
async fn await_bundle(ticket:SitesHostingBundleTicket,executor:BackgroundExecutor)
    ->Result<(BTreeMap<String,Vec<u8>>,OrdinarySitesPreviewResources),&'static str>
{
    let until=Instant::now()+Duration::from_secs(45);
    loop {
        if let Some(result)=ticket.poll(){
            return result.map_err(|_|"The selected saved source changed or could not be verified.");
        }
        if Instant::now()>=until{return Err("Saved source review timed out.");}
        executor.timer(Duration::from_millis(25)).await;
    }
}

impl OrdinaryStartupView {
    // Background completion checks selection and edits independently of focus.
    fn hosting_binding(&self,cx:&App)->Option<Selection> {
        if self.section!=Section::Sites || self.closing || self.opening || self.has_full_view() || self.preview_active() {
            return None;
        }
        let sites=self.sites.as_ref()?;
        if sites.released || sites.ui.busy() || sites.ui.dirty(cx)
            || sites.generation.active() || sites.export.reviewing() || !sites.launch.hosting_ready(cx) {
            return None;
        }
        let target=sites.ui.launch_selection()?;
        if sites.launch.current.as_ref()!=Some(&target)
            || sites.hosting.active() && sites.hosting.planned_version != sites.launch.hosting_planned_version(cx)
        { return None; }
        Some(target)
    }
    fn hosting_action_target(&mut self,window:&mut Window,cx:&mut Context<Self>)->Option<Selection> {
        if self.sites.as_ref()?.hosting.failed_review.is_some() { return None; }
        self.hosting_recovery_target(window,cx)
    }

    fn hosting_recovery_target(&mut self,window:&mut Window,cx:&mut Context<Self>)->Option<Selection> {
        if !window.is_visible() || !window.is_window_active() { return None; }
        let target=self.hosting_binding(cx)?;
        let sites=self.sites.as_mut()?;
        if sites.hosting.target.as_ref()!=Some(&target) || sites.hosting.busy()
            || sites.ui.composing(window,cx) || sites.launch.dirty(window,cx)
            || [&sites.hosting.name,&sites.hosting.team_filter,&sites.hosting.site_filter,&sites.hosting.deploy_filter]
                .into_iter().any(|input|input.update(cx,|s,cx|s.marked_text_range(window,cx).is_some()))
        {return None;}
        Some(target)
    }

    pub(super) fn hosting_open(&mut self,window:&mut Window,cx:&mut Context<Self>) {
        if self.site_actions_blocked() || !window.is_visible() || !window.is_window_active() {return;}
        let Some(target)=self.hosting_binding(cx) else{return;};
        let Some(sites)=self.sites.as_mut() else{return;};
        if sites.ui.composing(window,cx) || sites.launch.dirty(window,cx) {return;}
        sites.hosting.revoke();
        sites.hosting.target=Some(target);
        sites.hosting.planned_version=sites.launch.hosting_planned_version(cx);
        for input in [&sites.hosting.name,&sites.hosting.team_filter,&sites.hosting.site_filter,&sites.hosting.deploy_filter] {
            input.update(cx,|s,cx|s.set_value("",window,cx));
        }
        cx.notify();
    }

    fn hosting_close(&mut self,attempt:u64,window:&mut Window,cx:&mut Context<Self>) {
        if let Some(sites)=self.sites.as_mut() {
            if sites.hosting.attempt!=attempt || !sites.hosting.active() || sites.hosting.busy() || !window.is_window_active() {return;}
            sites.hosting.revoke();
            sites.hosting.name.update(cx,|s,cx|s.set_value("",window,cx));
            cx.notify();
        }
    }

    fn hosting_complete<T: Send + 'static>(
        &mut self, target: Selection, work: Task<Result<T,&'static str>>,
        window:&mut Window,cx:&mut Context<Self>,
        apply: impl FnOnce(&mut HostingUi,Result<T,&'static str>)+'static,
    ) {
        let Some(sites)=self.sites.as_mut() else{return;};
        sites.hosting.running=true;
        sites.hosting.attempt=next_hosting_attempt();
        let attempt=sites.hosting.attempt;
        cx.spawn_in(window,async move |view,cx| {
            let result=work.await;
            let _=view.update_in(cx,|this,_,cx|{
                let current=this.hosting_binding(cx).as_ref()==Some(&target);
                let Some(sites)=this.sites.as_mut() else{return;};
                let hosting=&mut sites.hosting;
                if hosting.attempt!=attempt {return;}
                hosting.running=false;
                if !current || hosting.target.as_ref()!=Some(&target) {
                    hosting.revoke();
                    this.status="Hosting selection changed. Reopen hosting and refresh to inspect the result.".into();
                } else {
                    apply(hosting,result);
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn hosting_connect(&mut self,attempt:u64,window:&mut Window,cx:&mut Context<Self>) {
        if self.sites.as_ref().is_none_or(|sites|sites.hosting.attempt!=attempt){return;}
        let Some(target)=self.hosting_action_target(window,cx) else{return;};
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.session.is_some() || hosting.review.is_some() {return;}
        // This button is the only credential read. The platform reads and
        // clears the matching clipboard atomically; no editable secret field.
        let token=match musebench_platform::hosting::take_token() {
            Ok(token)=>token,
            Err(error)=>{hosting.notice=error.into();cx.notify();return;}
        };
        hosting.notice="Reading your Netlify account…".into();
        let profile=self.saved.profile.clone();
        let local_site=target.0.clone();
        let work=cx.background_executor().spawn(async move {
            let session=Session::connect(token)?;
            let pending=session.pending_status(&profile);
            let history=session.publication_history(&profile,&local_site).ok();
            Ok((session,pending,history))
        });
        self.hosting_complete(target,work,window,cx,|hosting,result|match result{
            Ok((session,pending,history))=>{
                hosting.session_changed(session);
                hosting.set_publication_history(history);
                hosting.notice=hosting.update_pending(pending).unwrap_or("Netlify account connected for this session.").into();
            }
            Err(error)=>hosting.notice=error.into(),
        });
    }

    fn hosting_refresh(&mut self,attempt:u64,window:&mut Window,cx:&mut Context<Self>) {
        if self.sites.as_ref().is_none_or(|sites|sites.hosting.attempt!=attempt){return;}
        let Some(target)=self.hosting_action_target(window,cx) else{return;};
        let Some(session)=self.sites.as_ref().unwrap().hosting.session.clone() else{return;};
        let profile=self.saved.profile.clone();
        let local_site=target.0.clone();
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        hosting.review=None;
        hosting.reset_pages();
        hosting.notice="Checking account and outstanding hosting requests…".into();
        let work=cx.background_executor().spawn(async move{
            let reconciliation=session.reconcile(&profile);
            let updated=session.refresh();
            let current=updated.as_ref().unwrap_or(&session);
            let pending=current.pending_status(&profile);
            let history=current.publication_history(&profile,&local_site).ok();
            Ok((updated,reconciliation,pending,history))
        });
        self.hosting_complete(target,work,window,cx,|hosting,result|match result{
            Ok((updated,reconciliation,pending,history))=>{
                let refresh_error=match updated {
                    Ok(session)=>{hosting.session_changed(session);None}
                    Err(error)=>Some(error),
                };
                hosting.set_publication_history(history);
                let pending_error=hosting.update_pending(pending);
                if refresh_error.is_some(){hosting.pending_checked=false;}
                let mut notices=Vec::new();
                match reconciliation {
                    Ok(Some(message))=>{
                        if let Some(session)=&hosting.session{
                            hosting.last_receipt=Some(format!("MuseBench Netlify hosting reconciliation\nAccount ID: {}\nStatus: Verified live deployment.\n{message}",session.account().id));
                        }
                        notices.push(message);
                    }
                    Ok(None)=>{},
                    Err(error)=>notices.push(error.into()),
                }
                for error in [refresh_error,pending_error].into_iter().flatten() {
                    if !notices.iter().any(|notice|notice.as_str()==error){notices.push(error.into());}
                }
                hosting.notice=if notices.is_empty(){"Netlify account refreshed.".into()}else{notices.join(" ")};
            }
            Err(error)=>{hosting.pending_checked=false;hosting.publication_history=None;hosting.notice=error.into();}
        });
    }

    fn hosting_verify_pending_create(
        &mut self,expected_site:String,expected_team:String,expected_name:String,expected_remote:Option<String>,
        attempt:u64,window:&mut Window,cx:&mut Context<Self>,
    ) {
        let Some(target)=self.hosting_action_target(window,cx) else{return;};
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if !hosting.pending_checked || hosting.attempt!=attempt || hosting.review.is_some(){return;}
        let Some(pending)=hosting.pending_status.as_ref() else{return;};
        if pending.action!="Create" || pending.create_team_id.as_ref()!=Some(&expected_team)
            || pending.create_name.as_ref()!=Some(&expected_name) || pending.remote_id!=expected_remote{return;}
        let candidate=pending.remote_id.as_ref().or(hosting.site.as_ref());
        if candidate!=Some(&expected_site){return;}
        let Some(session)=hosting.session.clone() else{return;};
        let profile=self.saved.profile.clone();
        hosting.notice="Checking the exact Netlify site ID without changing the pending receipt…".into();
        let work=cx.background_executor().spawn(async move{
            let exact=|pending:&PendingStatus|pending.action=="Create"
                && pending.create_team_id.as_ref()==Some(&expected_team)
                && pending.create_name.as_ref()==Some(&expected_name) && pending.remote_id==expected_remote;
            if !session.pending_status(&profile)?.as_ref().is_some_and(|pending|exact(pending)){
                return Err("The pending creation receipt changed. Refresh hosting.");
            }
            let result=session.verify_pending_create(&profile,&expected_site);
            if !session.pending_status(&profile)?.as_ref().is_some_and(|pending|exact(pending)){
                return Err("The pending creation receipt changed. Refresh hosting.");
            }
            Ok(result)
        });
        self.hosting_complete(target,work,window,cx,|hosting,result|match result{
            Ok(Ok(message))=>hosting.notice=format!("{message} The original creation receipt remains unresolved."),
            Ok(Err(error))=>hosting.notice=error.into(),
            Err(error)=>{hosting.pending_checked=false;hosting.notice=error.into();}
        });
    }

    fn hosting_history_page(&mut self,attempt:u64,expected_page:usize,expected_head:u16,
        expected_total:usize,next:usize,window:&mut Window,cx:&mut Context<Self>)
    {
        let Some(target)=self.hosting_action_target(window,cx) else{return;};
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.attempt!=attempt || hosting.review.is_some() {return;}
        let Some(current)=hosting.publication_history.as_ref() else{return;};
        let pages=expected_total.div_ceil(HOSTING_PAGE_SIZE);
        if current.page!=expected_page || current.head!=Some(expected_head)
            || current.history.total!=expected_total || next>=pages
            || next.abs_diff(expected_page)!=1 {return;}
        let Some(session)=hosting.session.clone() else{return;};
        let profile=self.saved.profile.clone();
        let local_site=target.0.clone();
        hosting.notice="Reading another page of local publication history…".into();
        let work=cx.background_executor().spawn(async move{
            let history=session.publication_history_page(&profile,&local_site,expected_total,expected_head,next)?;
            let pending=session.pending_status(&profile);
            Ok((history,pending))
        });
        self.hosting_complete(target,work,window,cx,move |hosting,result|match result{
            Ok((history,pending)) if history.total==expected_total
                && history.entries.len()==expected_total.saturating_sub(next*HOSTING_PAGE_SIZE).min(HOSTING_PAGE_SIZE) => {
                hosting.publication_history=Some(PublicationHistoryView{history,page:next,head:Some(expected_head)});
                hosting.notice=hosting.update_pending(pending).unwrap_or("Local publication history page loaded.").into();
            }
            _=>{
                hosting.publication_history=None;
                hosting.pending_checked=false;
                hosting.notice="The local receipt history changed or could not be verified. Refresh hosting before reviewing another request.".into();
            }
        });
    }

    fn hosting_change_page(&mut self,list:HostingList,attempt:u64,expected:usize,forward:bool,window:&mut Window,cx:&mut Context<Self>) {
        let Some(target)=self.hosting_action_target(window,cx) else{return;};
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.session.is_none() || hosting.attempt!=attempt{return;}
        match list {
            HostingList::ReviewFiles=>{
                let Some(review)=hosting.review.as_ref() else{return;};
                if review.action!=HostingAction::Publish || review.target!=target
                    || review.team!=hosting.team || review.site!=hosting.site {return;}
            }
            _ if hosting.review.is_some()=>return,
            _=>{},
        }
        let page=hosting.page(list,cx);
        if page.page!=expected{return;}
        let next=if forward {
            if page.page+1>=page.pages{return;}
            page.page+1
        }else{
            let Some(previous)=page.page.checked_sub(1) else{return;};
            previous
        };
        hosting.set_page(list,next);
        cx.notify();
    }

    fn hosting_select_team(&mut self,id:String,attempt:u64,window:&mut Window,cx:&mut Context<Self>) {
        if self.hosting_action_target(window,cx).is_none(){return;}
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.attempt==attempt && hosting.review.is_none()
            && hosting.team.as_ref()!=Some(&id)
            && hosting.session.as_ref().is_some_and(|s|s.teams().iter().any(|t|t.id==id)) {
            hosting.attempt=next_hosting_attempt();
            hosting.team=Some(id);
            hosting.last_receipt=None;
            hosting.notice.clear();
            cx.notify();
        }
    }

    fn hosting_select_site(&mut self,id:String,attempt:u64,window:&mut Window,cx:&mut Context<Self>) {
        if self.hosting_action_target(window,cx).is_none(){return;}
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.attempt==attempt && hosting.review.is_none()
            && hosting.site.as_ref()!=Some(&id)
            && hosting.session.as_ref().is_some_and(|s|s.sites().iter().any(|t|t.id==id)) {
            hosting.attempt=next_hosting_attempt();
            hosting.site=Some(id);
            hosting.last_receipt=None;
            hosting.deploys.clear();
            hosting.deploy_site=None;
            hosting.deploy_page=0;
            hosting.deploy_filter.update(cx,|s,cx|s.set_value("",window,cx));
            hosting.notice.clear();
            cx.notify();
        }
    }

    fn hosting_load_deployments(&mut self,attempt:u64,window:&mut Window,cx:&mut Context<Self>) {
        if self.sites.as_ref().is_none_or(|sites|sites.hosting.attempt!=attempt){return;}
        let Some(target)=self.hosting_action_target(window,cx) else{return;};
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.review.is_some(){return;}
        let (Some(session),Some(site))=(hosting.session.clone(),hosting.site.clone()) else{return;};
        hosting.notice="Reading saved deployments…".into();
        let selected=site.clone();
        let work=cx.background_executor().spawn(async move{session.deployments(&site)});
        self.hosting_complete(target,work,window,cx,move |hosting,result|match result{
            Ok(deploys) if hosting.site.as_ref()==Some(&selected)=>{
                hosting.deploy_site=Some(selected);
                hosting.deploys=deploys;
                hosting.deploy_page=0;
                hosting.notice="Deployment list refreshed.".into();
            }
            Ok(_)=>hosting.notice="The selected hosting site changed. Reload its deployments.".into(),
            Err(error)=>hosting.notice=error.into(),
        });
    }

    fn hosting_review_create(&mut self,attempt:u64,window:&mut Window,cx:&mut Context<Self>) {
        if self.sites.as_ref().is_none_or(|sites|sites.hosting.attempt!=attempt){return;}
        let Some(target)=self.hosting_action_target(window,cx) else{return;};
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.review.is_some() || !hosting.can_review_remote(){return;}
        let (Some(session),Some(team))=(hosting.session.clone(),hosting.team.clone()) else{return;};
        let name=hosting.name.read(cx).value().to_string();
        if name.is_empty(){hosting.notice="Enter a site name.".into();cx.notify();return;}
        hosting.notice="Preparing site creation review…".into();
        let binding=target.clone();
        let work=cx.background_executor().spawn(async move{session.review_create(&team,&name).map(|review|(review,None))});
        self.hosting_complete(target,work,window,cx,move |hosting,result|hosting.set_review(HostingAction::Create,binding,None,result));
    }

    fn hosting_review_publish(&mut self,source:PublishSource,attempt:u64,window:&mut Window,cx:&mut Context<Self>) {
        if self.sites.as_ref().is_none_or(|sites|sites.hosting.attempt!=attempt){return;}
        let Some(target)=self.hosting_action_target(window,cx) else{return;};
        let sites=self.sites.as_mut().unwrap();
        let hosting=&mut sites.hosting;
        if hosting.review.is_some() || !hosting.can_review_remote() || !source.current(hosting){return;}
        let (Some(session),Some(site))=(hosting.session.clone(),hosting.site.clone()) else{return;};
        let ticket=match source.ticket(&sites.owner,&target,&self.saved.inputs){
            Ok(ticket)=>ticket,
            Err(_)=>{hosting.notice="The selected saved source could not be verified for publication.".into();cx.notify();return;}
        };
        hosting.notice=format!("Verifying {} for publication…",source.label());
        let binding=target.clone();
        let project=target.0.clone();
        let revision=target.1.clone();
        let executor=cx.background_executor().clone();
        let review_source=source.clone();
        let work=cx.background_executor().spawn(async move{
            let (files,lease)=await_bundle(ticket,executor).await?;
            if !lease.is_live() || lease.revalidate().is_err(){
                return Err("The selected saved source changed or could not be verified.");
            }
            let digest=bundle_digest(&files);
            drop(lease);
            match review_source {
                PublishSource::Draft => session.review_publish(&site,&project,&revision,files),
                PublishSource::Version(version) => session.review_publish_version(&site,&project,&revision,
                    &version.id,&version.hash,files),
            }.map(|review|(review,Some(digest)))
        });
        self.hosting_complete(target,work,window,cx,move |hosting,result|hosting.set_review(HostingAction::Publish,binding,Some(source),result));
    }

    fn hosting_review_restore(&mut self,id:String,attempt:u64,window:&mut Window,cx:&mut Context<Self>) {
        if self.sites.as_ref().is_none_or(|sites|sites.hosting.attempt!=attempt){return;}
        let Some(target)=self.hosting_action_target(window,cx) else{return;};
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.review.is_some() || !hosting.can_review_remote(){return;}
        let (Some(session),Some(site))=(hosting.session.clone(),hosting.site.clone()) else{return;};
        if hosting.deploy_site.as_ref()!=Some(&site) || !hosting.deploys.iter().any(|d|d.id==id && d.site_id==site){return;}
        hosting.notice="Preparing deployment restoration review…".into();
        let binding=target.clone();
        let work=cx.background_executor().spawn(async move{session.review_restore(&site,&id).map(|review|(review,None))});
        self.hosting_complete(target,work,window,cx,move |hosting,result|hosting.set_review(HostingAction::Restore,binding,None,result));
    }

    fn hosting_cancel_review(&mut self,attempt:u64,window:&mut Window,cx:&mut Context<Self>) {
        if self.hosting_action_target(window,cx).is_none(){return;}
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.attempt!=attempt || hosting.review.take().is_none(){return;}
        hosting.attempt=next_hosting_attempt();
        hosting.notice="Hosting review cancelled.".into();
        cx.notify();
    }

    fn hosting_copy_summary(&mut self,expected:&HostingCopySummary,window:&mut Window,cx:&mut Context<Self>) {
        if self.hosting_action_target(window,cx).as_ref()!=Some(&expected.target){return;}
        if self.sites.as_ref().and_then(|sites|sites.hosting.copy_summary(expected.kind)).as_ref()!=Some(expected){return;}
        let copied=super::super::feedback::copy_report(expected.text.clone(),cx);
        if let Some(sites)=self.sites.as_mut() {
            sites.hosting.notice=if copied{"Hosting summary copied to clipboard."}else{"Clipboard unavailable. Try copying again."}.into();
        }
        cx.notify();
    }

    fn hosting_confirm(&mut self,attempt:u64,window:&mut Window,cx:&mut Context<Self>) {
        let Some(target)=self.hosting_action_target(window,cx) else{return;};
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.attempt!=attempt || !hosting.can_review_remote(){return;}
        let Some(session)=hosting.session.clone() else{return;};
        let Some(pending)=hosting.review.take() else{return;};
        if pending.target!=target || pending.team!=hosting.team || pending.site!=hosting.site || hosting.session.is_none()
            || pending.publish_source.as_ref().is_some_and(|source| !source.current(hosting))
            || (pending.action==HostingAction::Publish)!=(pending.publish_source.is_some() && pending.bundle_digest.is_some())
        {
            hosting.notice="Hosting selection changed. Review the request again.".into();
            cx.notify();
            return;
        }
        let mut reviewed_summary=pending.review.summary();
        if let Some(source)=&pending.publish_source {reviewed_summary.push_str(&format!("\nLocal source: {}",source.label()));}
        self.sites.as_mut().unwrap().hosting.last_receipt=None;
        // A publish review owns a frozen file set. Independently reread the
        // same actor-bound saved bundle immediately before remote confirmation.
        let ticket=if let Some(source)=&pending.publish_source{
            match source.ticket(&self.sites.as_ref().unwrap().owner,&target,&self.saved.inputs){
                Ok(ticket)=>Some(ticket),
                Err(_)=>{self.sites.as_mut().unwrap().hosting.notice="The selected saved source changed. Review publication again.".into();cx.notify();return;}
            }
        }else{None};
        self.sites.as_mut().unwrap().hosting.notice="Sending the reviewed hosting request…".into();
        let profile=self.saved.profile.clone();
        let local_site=target.0.clone();
        let executor=cx.background_executor().clone();
        let work=cx.background_executor().spawn(async move{
            let source_lease=if let Some(expected)=pending.bundle_digest{
                let ticket=ticket.ok_or("The selected saved source could not be verified. Review publication again.")?;
                let (files,lease)=await_bundle(ticket,executor).await?;
                if bundle_digest(&files)!=expected || !lease.is_live() || lease.revalidate().is_err(){
                    return Err("The selected saved source changed. Review publication again.");
                }
                Some(lease)
            }else{None};
            // Keep the exact selected library and bundle lease through the
            // remote confirmation, including admission, upload and outcome.
            let result=match &source_lease {
                Some(lease)=>pending.review.confirm_with_source(&profile,lease),
                None=>pending.review.confirm(&profile),
            };
            drop(source_lease);
            let status=session.pending_status(&profile);
            let history=session.publication_history(&profile,&local_site).ok();
            Ok((result,status,history))
        });
        self.hosting_complete(target,work,window,cx,move |hosting,result|{
            hosting.deploys.clear();
            hosting.deploy_site=None;
            hosting.deploy_page=0;
            hosting.notice=match result{
                Ok((outcome,status,history))=>{
                    hosting.set_publication_history(history);
                    let (state,result)=match &outcome{
                        Ok(message)=>("Provider result confirmed.",message.as_str()),
                        Err(error)=>("Request result requires review.",*error),
                    };
                    hosting.last_receipt=Some(format!("MuseBench Netlify hosting action receipt\n{reviewed_summary}\nStatus: {state}\nResult: {result}"));
                    let message=match outcome{
                        Ok(message)=>format!("{message} Refresh hosting to review its current state."),
                        Err(error)=>error.into(),
                    };
                    if let Some(error)=hosting.update_pending(status){format!("{message} {error}")}else{message}
                }
                Err(error)=>error.into(),
            };
        });
    }
}
