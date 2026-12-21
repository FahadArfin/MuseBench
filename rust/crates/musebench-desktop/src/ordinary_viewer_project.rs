use super::*;
use musebench_platform::ordinary_profile::{
    ColdComposerError, OrdinaryProjectDocuments, ProjectDocumentPage, ProjectTextRecovery, ProjectTextLegacyLink,
};
use std::sync::{Mutex, MutexGuard, TryLockError};

mod linked {use super::*; include!("ordinary_viewer_message_link.rs");}
include!("ordinary_viewer_source_search.rs");

type Owner = Arc<Mutex<OrdinaryProjectDocuments>>;
fn same_project_open_owner<P>(expected: &Arc<P>, actual: &Arc<P>, expected_generation: &str, actual_generation: &str) -> bool {
    expected_generation == actual_generation && Arc::ptr_eq(expected, actual)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn project_open_rejects_replaced_profile_or_generation() {
    let profile = Arc::new(());
    let replacement = Arc::new(());
    assert!(same_project_open_owner(&profile, &profile.clone(), "4", "4"));
    assert!(!same_project_open_owner(&profile, &replacement, "4", "4"));
    assert!(!same_project_open_owner(&profile, &profile, "4", "5"));
}
const SESSION_PAGE: usize = 10;
pub(super) const STALE: &str = "The project, chat or reviewed file changed. Close the viewer and reopen the project documents.";
#[derive(Default)]
pub(super) struct Browser {
    pub(super) owner: Option<Owner>,
    suspended: Option<Owner>,
    output_page: usize,
    page: Option<ProjectDocumentPage>,
    search: Option<SourceSearch>,
    pub(super) from_message:bool,
    protected: Option<ProtectedReview>,
    legacy_link: Option<Arc<ProjectTextLegacyLink>>,
    legacy_guard: Option<LegacyGuard>,
}
impl Browser {
    fn linking_backup(&self) -> bool {
        self.legacy_guard.is_some() || self.legacy_link.is_some()
    }
    pub(super) fn may_edit_text(&self,generation:u64,index:usize)->bool {
        !self.linking_backup() && !self.from_message && self.owner.is_some() &&
            self.page.as_ref().is_some_and(|page| page.generation==generation && page.may_edit_text(index))
    }
    pub(super) fn set_edit_page(&mut self, page: ProjectDocumentPage) { self.page = Some(page); }
    pub(super) fn invalidate(&mut self) {
        self.owner = None;
        self.suspended = None;
        self.output_page = 0;
        self.page = None;
        self.search = None;
        self.protected = None;
        self.legacy_link = None;
        self.legacy_guard = None;
    }
}
struct LegacyGuard {
    live: Arc<AtomicBool>,
    profile: Arc<OrdinaryProfile>,
    generation: String,
    selected: Selection,
    owner: std::sync::Weak<Mutex<OrdinaryProjectDocuments>>,
    page_generation: u64,
}
impl Drop for LegacyGuard {
    fn drop(&mut self) { self.live.store(false, Ordering::Release); }
}
struct ProtectedReview {
    selected: Selection,
    input: Entity<InputState>,
    _watch: Subscription,
    ticket: Option<Arc<ProjectTextRecovery>>,
}
impl ProtectedReview {
    fn new(selected: Selection, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let input=cx.new(|cx|InputState::new(w,cx).placeholder("Exact file name, including extension")
            .validate(|s,_|s.encode_utf16().count()<=255 && !s.chars().any(char::is_control)));
        let watch=cx.subscribe_in(&input,w,|this,field,event,_,cx| {
            if !matches!(event,InputEvent::Change){return;}
            if let Some(p)=this.document_viewer.as_mut().and_then(|v|v.project.as_mut()).and_then(|b|b.protected.as_mut())
                .filter(|p|p.input.entity_id()==field.entity_id()) {p.ticket=None;}
            cx.notify();
        });
        Self{selected,input,_watch:watch,ticket:None}
    }
}
// Viewer jobs run on the background executor. Waiting for another viewer job
// must observe the same cancellation and deadline as the filesystem work.
fn lock_before_deadline<'a, T>(owner: &'a Mutex<T>, budget: &Deadline) -> Result<MutexGuard<'a, T>, &'static str> {
    loop {
        budget.check()?;
        match owner.try_lock() {
            Ok(guard) => {
                budget.check()?;
                return Ok(guard);
            }
            Err(TryLockError::Poisoned(_)) => return Err(STALE),
            Err(TryLockError::WouldBlock) => {
                let remaining = budget.until.saturating_duration_since(Instant::now());
                std::thread::sleep(remaining.min(Duration::from_millis(5)));
            }
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn viewer_lock_respects_cancelled_and_expired_budgets() {
    let owner = Mutex::new(7);
    let live = Arc::new(AtomicBool::new(true));
    let mut budget = Deadline::new(live.clone());
    assert_eq!(*lock_before_deadline(&owner, &budget).unwrap(), 7);
    let held = owner.lock().unwrap();
    budget.until = Instant::now();
    assert!(lock_before_deadline(&owner, &budget).is_err());
    drop(held);
    budget.until = Instant::now() + Duration::from_secs(1);
    live.store(false, Ordering::Release);
    assert!(lock_before_deadline(&owner, &budget).is_err());
}

pub(super) fn verify(owner: &Owner, budget: &Deadline) -> Result<(), &'static str> {
    budget.check()?;
    lock_before_deadline(owner, budget)?
        .verify(budget.until)
        .map_err(|_| STALE)
}
#[derive(Clone, Copy)]
enum Action {
    Refresh(i8),
    Folder(usize),
    Parent,
    Ancestor(usize),
    Read(usize),
    Output(usize),
}

impl OrdinaryStartupView {
    pub(in super::super) fn project_document_button(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.selected.as_ref().is_some_and(|s| s.task_id.is_some())
            && self.selected == self.saved.sidebar.active;
        Button::new("ordinary.document.project")
            .track_focus(&self.project_documents_opener)
            .label("Browse project documents")
            .on_activate(
                busy || !selected,
                cx.listener(|this, _, w, cx| this.open_project_documents(w, cx)),
            )
    }
    fn begin_project_document_viewer(&mut self, from_message:bool,w:&mut Window,cx:&mut Context<Self>)->(u64,Arc<AtomicBool>){
        let live = Arc::new(AtomicBool::new(true));
        let serial = NEXT_DOCUMENT_VIEW.fetch_add(1, Ordering::Relaxed);
        let focus = cx.focus_handle();
        let protected = if from_message { None } else { self.selected.clone().map(|owner| ProtectedReview::new(owner,w,cx)) };
        let search = if from_message { None } else {
            self.selected.clone().map(|owner| SourceSearch::new(owner, w, cx))
        };
        self.app_control.suspend_document_frame();
        self.document_viewer = Some(Viewer {
            selection: Default::default(),
            reading: Default::default(),
            comments:comments::Comments::new(w,cx),
            pdf_text: pdf_tools::Tools::new(w,cx),
            html:None,
            html_cleanup:false,
            project: Some(Browser {from_message,search,protected,..Browser::default()}),
            text_target: None,
            text_edit: None,
            slide_text: false,
            show_source: false,
            picture: None,
            serial,
            live: live.clone(),
            focus: focus.clone(),
            snapshot: None,
            page: 0,
            zoom: 2,
            raster: None,
            pending: true,
            refreshing:false,
            saving:false,
            notice: if from_message {"Opening linked document…"} else {"Reading project documents…"}.into(),
        });
        focus.focus(w, cx);
        (serial,live)
    }
    pub(in super::super) fn open_source_search(&mut self, w:&mut Window,cx:&mut Context<Self>){
        if self.document_viewer.is_some() || self.busy() || self.section!=Section::Code {return;}
        self.open_project_documents(w,cx);
        if let Some(search)=self.document_viewer.as_mut().and_then(|v|v.project.as_mut())
            .filter(|b|!b.from_message).and_then(|b|b.search.as_mut()){
            search.expanded=true;
            search.query.read(cx).focus_handle(cx).focus(w,cx);
            cx.notify();
        }
    }
    pub(in crate::ordinary_startup_view) fn open_project_documents(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(selected) = self
            .selected
            .clone()
            .filter(|s| Some(s) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        let Some(task) = selected.task_id else {
            return;
        };
        if self.busy() || self.section != Section::Code {
            return;
        }
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let saved_generation = self.saved.generation.clone();
        let (serial,live)=self.begin_project_document_viewer(false,w,cx);
        let job=cx.background_executor().spawn(async move{
            let budget=Deadline::new(live);
            budget.check()?;
            let owner=OrdinaryProjectDocuments::open(profile,&selected.project_id,&task,budget.until)
                .map_err(|_|"The selected project folder could not be verified. Close this panel to use the Windows document chooser.")?;
            let page=owner.page();
            Ok::<_,&'static str>((Arc::new(Mutex::new(owner)),page))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(v) = this.document_viewer.as_mut().filter(|v| v.serial == serial) else {
                    return;
                };
                v.pending = false;
                match result {
                    Ok((owner, page)) if !this.closing && this.section == Section::Code
                        && same_project_open_owner(&expected_profile, &this.saved.profile, &saved_generation, &this.saved.generation) => {
                        if let Some(b) = v.project.as_mut().filter(|b| !b.from_message
                            && b.search.as_ref().is_some_and(|s| Some(&s.owner) == this.selected.as_ref()
                                && this.selected == this.saved.sidebar.active))
                        {
                            b.owner = Some(owner);
                            b.page = Some(page);
                            v.notice.clear();
                        } else {
                            v.notice = STALE.into();
                        }
                    }
                    Ok(_) => v.notice = STALE.into(),
                    Err(message) => v.notice = message.into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn project_document_action(&mut self, generation: u64, action: Action, cx: &mut Context<Self>) {
        let Some(v) = self.document_viewer.as_mut() else {
            return;
        };
        let Some(browser) = v.project.as_ref() else {
            return;
        };
        if v.saving || v.pending || v.text_edit.is_some() || v.snapshot.is_some()
            || browser.protected.as_ref().is_some_and(|p|p.ticket.is_some())
            || browser.legacy_link.is_some()
            || browser.search.as_ref().is_some_and(|s| s.expanded && !matches!(action, Action::Refresh(0)))
            || browser
                .page
                .as_ref()
                .is_none_or(|p| p.generation != generation)
        {
            return;
        }
        let Some(owner) = browser.owner.clone() else {
            return;
        };
        let held_owner = owner.clone();
        let selected = self.selected.clone();
        let profile = self.saved.profile.clone();
        let saved_generation = self.saved.generation.clone();
        let serial = v.serial;
        let budget = Deadline::new(v.live.clone()).with_profile(profile.clone());
        v.pending = true;
        v.notice = "Reading project documents…".into();
        let job = cx.background_executor().spawn(async move {
            let mut guard = lock_before_deadline(&owner, &budget).map_err(|_| STALE)?;
            budget.check()?;
            let until = budget.until;
            let msg = |err| match err {
                ColdComposerError::Stale => STALE,
                _ => "This project directory cannot be read within the viewer limits.",
            };
            let mut doc = None;
            let mut opened = None;
            match action {
                Action::Refresh(delta) => guard.refresh(generation, delta, until).map_err(msg)?,
                Action::Folder(index) => guard.enter(generation, index, until).map_err(msg)?,
                Action::Parent => guard.parent(generation, until).map_err(msg)?,
                Action::Ancestor(depth) => guard.ancestor(generation, depth, until).map_err(msg)?,
                Action::Output(index) => {
                    let (folder, file) = guard.open_session_file(generation, index, until)
                        .map_err(|_| "The chat file changed or is unavailable. Refresh the folder and choose it again.")?;
                    doc = Some(Arc::new(Snapshot::from_held(file, &budget)?));
                    folder.verify(until).map_err(|_| STALE)?;
                    opened = Some(Arc::new(Mutex::new(folder)));
                }
                Action::Read(index) => {
                    let file = guard.open_document(generation, index, until).map_err(msg)?;
                    doc = Some(Arc::new(Snapshot::from_held(file, &budget)?));
                    guard.verify(until).map_err(|_| STALE)?;
                }
            }
            Ok::<_, &'static str>((doc, guard.page(), opened))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let current = this.section == Section::Code && !this.closing && !this.opening
                    && this.selected == selected && this.saved.sidebar.active == selected
                    && this.saved.generation == saved_generation && Arc::ptr_eq(&this.saved.profile, &profile);
                let Some(v) = this.document_viewer.as_mut().filter(|v| v.serial == serial) else {
                    return;
                };
                v.pending = false;
                let Some(browser) = v.project.as_mut() else {
                    return;
                };
                if !current || !browser.owner.as_ref().is_some_and(|o| Arc::ptr_eq(o, &held_owner))
                    || !browser.page.as_ref().is_some_and(|p| p.generation == generation)
                {
                    browser.invalidate();
                    v.notice = STALE.into();
                    cx.notify();
                    return;
                }
                match result {
                    Ok((snapshot, page, opened)) => {
                        if let Some(folder) = opened {
                            browser.suspended = browser.owner.replace(folder);
                        }
                        browser.output_page = browser.output_page.min(page.outputs.len().saturating_sub(1) / SESSION_PAGE);
                        browser.page = Some(page);
                        v.notice.clear();
                        if let Some(doc) = snapshot {
                            v.comments.reset();
                            v.text_target = match action { Action::Read(index) => Some((generation,index)), _ => None };
                            v.snapshot = Some(doc);
                            v.show_source = false;
                            v.slide_text = false;
                            this.show_document_page(0, 2, cx);
                        }
                    }
                    Err(reason) => {
                        if reason == STALE {
                            browser.invalidate();
                            v.snapshot = None;
                            v.raster = None;
                        }
                        v.notice = reason.into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn return_to_project_documents(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.document_viewer.as_mut().filter(|v| !v.pending && !v.saving) else {
            return;
        };
        if v.text_edit.is_some() || v.comments.writing || v.comments.capturing || v.comments.stop_speech() { return; }
        let Some(browser) = &mut v.project else { return };
        if browser.returning_to_results() && (v.comments.active || !v.comments.rows.is_empty()) {
            v.notice = "Finish or remove file comments before returning to search results.".into();
            cx.notify();
            return;
        }
        if browser.from_message || browser.page.is_none() {
            // A link grants only one reviewed file. Reopen the selected project's
            // browser under its own authorization instead of widening that grant.
            self.close_document(w, cx);
            if self.document_viewer.is_none() { self.open_project_documents(w, cx); }
            return;
        }
        let Some(generation) = browser.page.as_ref().map(|p| p.generation) else { return };
        if !Self::leave_project_preview(v, w, cx) { cx.notify(); return; }
        self.project_document_action(generation, Action::Refresh(0), cx);
    }

    fn leave_project_preview(v: &mut Viewer, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if v.project.is_none() || !html_view::retire(v,cx) { return false; }
        let Some(browser) = &mut v.project else { return false };
        if let Some(folder) = browser.suspended.take() {
            browser.owner = Some(folder);
        }
        if let Some(search) = browser.search.as_mut() {
            search.preview = None;
            search.generation = search.generation.wrapping_add(1);
        }
        v.comments.reset();
        v.pdf_text = pdf_tools::Tools::new(w, cx);
        v.selection = Default::default();
        v.focus.focus(w, cx);
        v.snapshot = None;
        v.text_target = None;
        v.reading = Default::default();
        v.picture = None;
        v.raster = None;
        v.page = 0;
        v.show_source = false;
        v.slide_text = false;
        true
    }

    fn protected_text_action(&mut self, generation:u64, confirm:bool, w:&mut Window, cx:&mut Context<Self>) {
        if !w.is_visible() || !w.is_window_active() || self.section!=Section::Code || self.closing || self.selected!=self.saved.sidebar.active {return;}
        let selected=self.selected.clone();
        let profile=self.saved.profile.clone();
        let Some(v)=self.document_viewer.as_mut().filter(|v|!v.pending&&!v.saving&&v.snapshot.is_none()&&v.text_edit.is_none()) else{return;};
        let Some(b)=v.project.as_mut().filter(|b|!b.from_message&&b.page.as_ref().is_some_and(|p|p.generation==generation)) else{return;};
        if b.linking_backup() || !b.page.as_ref().is_some_and(|p|p.editable_text_scope()){return;}
        let Some(p)=b.protected.as_ref().filter(|p|Some(&p.selected)==selected.as_ref()) else{return;};
        let name=p.input.read(cx).value().to_string();
        if name.is_empty() || name=="." || name==".." || name.contains('/') || name.contains('\\') {return;}
        let ticket=p.ticket.clone();
        if confirm != ticket.is_some() || ticket.as_ref().is_some_and(|t|t.path().rsplit('/').next()!=Some(name.as_str())) {return;}
        let Some(owner)=b.owner.clone() else{return;};
        let held_owner=owner.clone();
        let serial=v.serial;
        let input_id=p.input.entity_id();
        let budget=Deadline::new(v.live.clone()).with_profile(profile.clone());
        v.pending=true;
        v.notice=if confirm {"Forgetting the reviewed protected record…"} else {"Reviewing protected text…"}.into();
        let requested_name=name.clone();
        let job=cx.background_executor().spawn(async move {
            budget.check().map_err(|_|ColdComposerError::Stale)?;
            let guard=lock_before_deadline(&owner, &budget).map_err(|_|ColdComposerError::Stale)?;
            budget.check().map_err(|_|ColdComposerError::Stale)?;
            if let Some(ticket)=ticket {guard.discard_protected_text(&ticket,budget.until)?; Ok(None)}
            else {guard.review_protected_text(&requested_name,budget.until).map(|r|Some(Arc::new(r)))}
        });
        cx.spawn(async move|this,cx|{
            let result=job.await;
            let _=this.update(cx,|this,cx|{
                let current=this.section==Section::Code&&!this.closing&&this.selected==selected&&this.saved.sidebar.active==selected&&Arc::ptr_eq(&profile,&this.saved.profile);
                let Some(v)=this.document_viewer.as_mut().filter(|v|v.serial==serial) else{return;};
                v.pending=false;
                let Some(b)=v.project.as_mut().filter(|b|b.owner.as_ref().is_some_and(|o|Arc::ptr_eq(o,&held_owner))&&b.page.as_ref().is_some_and(|p|p.generation==generation)) else{return;};
                let Some(p)=b.protected.as_mut().filter(|p|p.input.entity_id()==input_id) else{return;};
                if !current {p.ticket=None;v.notice=STALE.into();}
                else {match result {
                    Ok(Some(ticket)) if p.input.read(cx).value().as_ref()==name.as_str()=>{p.ticket=Some(ticket);v.notice="Review the protected record before deciding whether to forget it.".into();},
                    Ok(None)=>{p.ticket=None;v.notice="The reviewed protected record was forgotten.".into();},
                    _=>{p.ticket=None;v.notice="Protected record could not be reviewed or removal confirmed. Reopen the browser before trying again.".into();}
                }}
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(crate) fn retire_stale_legacy_link(&mut self) {
        let stale = self
            .document_viewer
            .as_ref()
            .and_then(|v| v.project.as_ref())
            .is_some_and(|b| {
                b.legacy_guard.as_ref().is_some_and(|g| {
                    self.section != Section::Code
                        || self.closing
                        || self.opening
                        || self.selected.as_ref() != Some(&g.selected)
                        || self.saved.sidebar.active.as_ref() != Some(&g.selected)
                        || self.saved.generation != g.generation
                        || !Arc::ptr_eq(&self.saved.profile, &g.profile)
                        || b.page
                            .as_ref()
                            .is_none_or(|p| p.generation != g.page_generation)
                        || g.owner.upgrade().is_none_or(|o| {
                            b.owner
                                .as_ref()
                                .is_none_or(|current| !Arc::ptr_eq(current, &o))
                        })
                })
            });
        if stale {
            if let Some(b) = self
                .document_viewer
                .as_mut()
                .and_then(|v| v.project.as_mut())
            {
                b.legacy_link = None;
                b.legacy_guard = None;
            }
        }
    }

    fn legacy_link_action(
        &mut self,
        generation: u64,
        index: usize,
        expected: Option<Arc<ProjectTextLegacyLink>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !w.is_visible()
            || !w.is_window_active()
            || super::super::shortcuts::native_composition()
            || self.section != Section::Code
            || self.closing
            || self.opening
            || self.selected != self.saved.sidebar.active
        {
            return;
        }
        self.retire_stale_legacy_link();
        let selected = self.selected.clone();
        let profile = self.saved.profile.clone();
        let saved_generation = self.saved.generation.clone();
        let Some(v) = self
            .document_viewer
            .as_mut()
            .filter(|v| !v.pending && !v.saving && v.snapshot.is_none() && v.text_edit.is_none())
        else {
            return;
        };
        let Some(b) = v.project.as_mut().filter(|b| {
            !b.from_message
                && b.page
                    .as_ref()
                    .is_some_and(|p| p.generation == generation && p.may_edit_text(index))
                && b.protected
                    .as_ref()
                    .is_some_and(|p| Some(&p.selected) == selected.as_ref() && p.ticket.is_none())
                && !b.search.as_ref().is_some_and(|s| s.expanded)
        }) else {
            return;
        };
        if match (&b.legacy_link, &expected) {
            (None, None) => false,
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            _ => true,
        } {
            return;
        }
        let Some(owner) = b.owner.clone() else {
            return;
        };
        let held_owner = owner.clone();
        let serial = v.serial;
        let budget = Deadline::new(v.live.clone()).with_profile(profile.clone());
        if expected.is_none() {
            let Some(selection) = selected.clone() else {
                return;
            };
            b.legacy_guard = Some(LegacyGuard {
                live: Arc::new(AtomicBool::new(true)),
                profile: profile.clone(),
                generation: saved_generation.clone(),
                selected: selection,
                owner: Arc::downgrade(&held_owner),
                page_generation: generation,
            });
        }
        let Some(alive) = b.legacy_guard.as_ref().map(|g| g.live.clone()) else {
            return;
        };
        let request = Arc::downgrade(&alive);
        let confirm = expected.is_some();
        v.pending = true;
        v.notice = if confirm {
            "Linking the reviewed legacy backup…"
        } else {
            "Reviewing a legacy backup for this file…"
        }
        .into();
        let job = cx.background_executor().spawn(async move {
            budget.check().map_err(|_| ColdComposerError::Stale)?;
            let guard = lock_before_deadline(&owner, &budget).map_err(|_| ColdComposerError::Stale)?;
            budget.check().map_err(|_| ColdComposerError::Stale)?;
            if let Some(ticket) = expected {
                guard.link_legacy_text(&ticket, budget.until, || alive.load(Ordering::Acquire))?;
                Ok(None)
            } else {
                guard
                    .review_legacy_text_link(generation, index, budget.until)
                    .map(|r| Some(Arc::new(r)))
            }
        });
        cx.spawn(async move|this,cx|{
            let result=job.await;
            let _=this.update(cx,|this,cx|{
                let current=this.section==Section::Code && !this.closing && !this.opening && this.selected==selected && this.saved.sidebar.active==selected && this.saved.generation==saved_generation && Arc::ptr_eq(&profile,&this.saved.profile);
                let Some(v)=this.document_viewer.as_mut().filter(|v|v.serial==serial) else{return;};
                v.pending=false;
                let Some(b)=v.project.as_mut().filter(|b|b.owner.as_ref().is_some_and(|o|Arc::ptr_eq(o,&held_owner)) && b.page.as_ref().is_some_and(|p|p.generation==generation)) else{return;};
                let same_request = b.legacy_guard.as_ref().is_some_and(|guard| {
                    request.ptr_eq(&Arc::downgrade(&guard.live)) && guard.live.load(Ordering::Acquire)
                });
                if !current || !same_request {b.legacy_link=None;b.legacy_guard=None;v.notice=STALE.into();}
                else {match result {
                    Ok(Some(ticket))=>{b.legacy_link=Some(ticket);v.notice="Review the legacy backup association before confirming.".into();},
                    Ok(None)=>{b.legacy_link=None;b.legacy_guard=None;v.notice="The reviewed backup is now linked to the selected project. The source file was not changed.".into();},
                    Err(_)=>{b.legacy_link=None;b.legacy_guard=None;v.notice="The review or link could not be confirmed. Refresh and check the protected backup before retrying.".into();}
                }}
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn change_session_page(&mut self, generation: u64, next: usize, cx: &mut Context<Self>) {
        let Some(v) = self.document_viewer.as_mut().filter(|v| !v.pending && v.snapshot.is_none()) else { return };
        let Some(browser) = v.project.as_mut() else { return };
        let Some(page) = browser.page.as_ref().filter(|p| p.generation == generation) else { return };
        if next < page.outputs.len().div_ceil(SESSION_PAGE) {
            browser.output_page = next;
            cx.notify();
        }
    }
    pub(super) fn render_project_document_list(
        &self,
        mut panel: Stateful<Div>,
        b: &Browser,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let v = self
            .document_viewer
            .as_ref()
            .expect("active project viewer");
        if !v.notice.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.project-docs.status")
                    .role(Role::Status)
                    .child(v.notice.clone()),
            );
        }
        let Some(page) = b.page.as_ref() else {
            return panel.child(Button::new("ordinary.project-docs.reopen")
                .label("Reload project files")
                .on_activate(v.pending, cx.listener(|this, _, w, cx| this.return_to_project_documents(w, cx))))
                .into_any_element();
        };
        let generation = page.generation;
        if !page.editable_text_scope() && !b.from_message && !b.search.as_ref().is_some_and(|s|s.expanded) {
            let reason="Read-only here. Editing and recovery require an eligible private project copy or tracked checkout.";
            panel=panel.child(div().id("ordinary.project-docs.read-only").role(Role::Status).aria_label(reason).child(reason));
        } else if page.checkout_text_scope && !b.from_message && !b.search.as_ref().is_some_and(|s|s.expanded) {
            panel=panel.child("You can review and save eligible tracked UTF-8 files in this checkout. Untracked files are read-only.");
        }
        if let Some(protected)=b.protected.as_ref().filter(|p|!b.linking_backup() && page.editable_text_scope() && !b.search.as_ref().is_some_and(|s|s.expanded) && Some(&p.selected)==self.selected.as_ref() && self.selected==self.saved.sidebar.active && b.owner.is_some()) {
            let locked=v.pending||v.saving;
            panel=panel.child("Review protected text for a missing or unreadable project file")
                .child(Input::new(&protected.input).disabled(locked || protected.ticket.is_some()))
                .child(Button::new("ordinary.project-docs.protected.review").label("Review protected text")
                    .on_activate(locked||protected.ticket.is_some(),cx.listener(move|this,_,w,cx|this.protected_text_action(generation,false,w,cx))));
            if let Some(ticket)=&protected.ticket {
                panel=panel.overflow_y_scroll().child(format!("{} · SHA-256 {}",ticket.path(),ticket.digest()))
                    .child(div().id("ordinary.project-docs.protected.report").max_h(px(200.)).overflow_y_scroll().child(ticket.report()))
                    .child("Copying places plain text on the system clipboard, where other apps and clipboard history may retain it.");
                let mut copy_row=div().flex().flex_wrap().gap_2();
                for (id,label,part) in [
                    ("ordinary.project-docs.protected.original","Copy original text",Some(false)),
                    ("ordinary.project-docs.protected.replacement","Copy reviewed replacement",Some(true)),
                    ("ordinary.project-docs.protected.copy","Copy full report",None),
                ] {
                    let reviewed=Arc::downgrade(ticket);
                    copy_row=copy_row.child(Button::new(id).label(label)
                        .on_activate(locked,cx.listener(move|this,_,w,cx|{
                            if !w.is_visible() || !w.is_window_active() || this.closing || this.section!=Section::Code || this.selected!=this.saved.sidebar.active {return;}
                            let Some(record)=reviewed.upgrade() else{return;};
                            let current=this.document_viewer.as_ref().filter(|v|!v.pending&&!v.saving)
                                .and_then(|v|v.project.as_ref()).filter(|b|b.page.as_ref().is_some_and(|p|p.generation==generation))
                                .and_then(|b|b.protected.as_ref()).filter(|p|Some(&p.selected)==this.selected.as_ref())
                                .and_then(|p|p.ticket.as_ref());
                            if current.is_some_and(|t|Arc::ptr_eq(t,&record)) {
                                let text=match part {
                                    Some(false)=>record.original().to_owned(),
                                    Some(true)=>record.replacement().to_owned(),
                                    None=>record.report(),
                                };
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            }
                        })));
                }
                let mut save_row=div().flex().flex_wrap().gap_2();
                panel=panel.child(copy_row).child("Save a separate, unencrypted UTF-8 text copy with LF line endings. The protected record stays in place.");
                for (id,label,original) in [
                    ("ordinary.project-docs.protected.save-original","Save original as new .txt file",true),
                    ("ordinary.project-docs.protected.save-replacement","Save replacement as new .txt file",false),
                ] {
                    let reviewed=Arc::downgrade(ticket);
                    save_row=save_row.child(Button::new(id).label(label).on_activate(locked,cx.listener(move|this,_,w,cx|{
                        let Some(record)=reviewed.upgrade() else{return;};
                        let text=if original {record.original()} else {record.replacement()}.to_owned();
                        this.save_project_text_copy(text,move|v,cx|{
                            v.document_viewer.as_ref().and_then(|doc|doc.project.as_ref())
                                .filter(|b|b.page.as_ref().is_some_and(|p|p.generation==generation))
                                .and_then(|b|b.protected.as_ref()).is_some_and(|p|
                                    Some(&p.selected)==v.selected.as_ref() && p.ticket.as_ref().is_some_and(|t|Arc::ptr_eq(t,&record))
                                    && record.path().rsplit('/').next()==Some(p.input.read(cx).value().as_ref()))
                        },w,cx);
                    })));
                }
                panel=panel.child(save_row).child("Forgetting permanently removes the protected record. The project file is not changed.")
                    .child(Button::new("ordinary.project-docs.protected.confirm").label("Confirm forget protected text")
                        .on_activate(locked,cx.listener(move|this,_,w,cx|this.protected_text_action(generation,true,w,cx))))
                    .child(Button::new("ordinary.project-docs.protected.keep").label("Keep protected text")
                        .on_activate(locked,cx.listener(|this,_,_,cx|{if let Some(p)=this.document_viewer.as_mut().and_then(|v|v.project.as_mut()).and_then(|b|b.protected.as_mut()){p.ticket=None;cx.notify();}})));
                return panel.into_any_element();
            }
        }
        if let Some(ticket)=&b.legacy_link {
            let Some(index)=page.rows.iter().enumerate().find_map(|(i,row)| (!row.directory && ticket.path().rsplit('/').next()==Some(row.name.as_str())).then_some(i)) else {
                return panel.child("The reviewed file is no longer in this folder. Close and reopen the viewer.").into_any_element();
            };
            let confirmed=Arc::downgrade(ticket);
            let cancelled=Arc::downgrade(ticket);
            use crate::ordinary_startup_view::settings_routes::{backup_label, backup_preview};
            return panel.overflow_y_scroll().child("Review legacy backup association")
                .child("This links the backup to the selected project. The original project ID cannot be verified. Your source file will stay unchanged.")
                .child(format!("Selected path · {} · Branch · {}", backup_label(ticket.path()), backup_label(ticket.branch().unwrap_or("not recorded"))))
                .child(format!("Original · {} bytes",ticket.original().len()))
                .child(div().id("ordinary.project-docs.legacy.original").max_h(px(140.)).overflow_y_scroll().child(backup_preview(ticket.original())))
                .child(format!("Replacement · {} bytes",ticket.replacement().len()))
                .child(div().id("ordinary.project-docs.legacy.replacement").max_h(px(140.)).overflow_y_scroll().child(backup_preview(ticket.replacement())))
                .child(Button::new("ordinary.project-docs.legacy.confirm").label("Confirm link to selected project")
                    .on_activate(v.pending||v.saving,cx.listener(move|this,_,w,cx|{if let Some(ticket)=confirmed.upgrade(){this.legacy_link_action(generation,index,Some(ticket),w,cx)}})))
                .child(Button::new("ordinary.project-docs.legacy.cancel").label("Cancel linking")
                    .on_activate(v.pending||v.saving,cx.listener(move|this,_,w,cx|{
                        if !w.is_visible() || !w.is_window_active() || super::super::shortcuts::native_composition(){return;}
                        let Some(expected)=cancelled.upgrade() else{return;};
                        if let Some(browser)=this.document_viewer.as_mut().filter(|v|!v.pending&&!v.saving).and_then(|v|v.project.as_mut()) {
                            if browser.legacy_link.as_ref().is_some_and(|t|Arc::ptr_eq(t,&expected)){browser.legacy_link=None;browser.legacy_guard=None;cx.notify();}
                        }
                    }))).into_any_element();
        }
        if let Some(search) = b.search.as_ref().filter(|s| !b.from_message && b.owner.is_some()
            && self.selected.as_ref() == Some(&s.owner) && self.saved.sidebar.active == self.selected)
        {
            if search.expanded {
                return self.render_source_results(panel, v, search, cx);
            }
            panel = panel.child(source_button(v, search, "open", "Search project source…  Ctrl+Shift+F", SourceAction::Toggle, v.pending, cx));
        }
        let title = if page.at_root {
            "Project documents".to_owned()
        } else {
            format!("Project documents / {}", page.breadcrumb)
        };
        panel = panel.child(
            div()
                .id("ordinary.project-docs.folder")
                .role(Role::Heading)
                .aria_label(title.clone())
                .child(title),
        );
        let mut controls = div().flex().gap_2().flex_wrap();
        if !page.at_root {
            let chain = page.breadcrumb.split('/').collect::<Vec<_>>();
            for depth in 0..chain.len() {
                if depth != 0 && depth + 3 < chain.len() { continue; }
                let label = if depth == 0 { "Project root".into() } else { format!("Go to {}", chain[depth - 1]) };
                controls = controls.child(Button::new(("ordinary.project-docs.ancestor", depth))
                    .label(label)
                    .on_activate(v.pending, cx.listener(move |this, _, _, cx| {
                        this.project_document_action(generation, Action::Ancestor(depth), cx)
                    })));
            }
        }
        for (id, label, disabled, action) in [
            (
                "ordinary.project-docs.up",
                "Parent folder",
                page.at_root,
                Action::Parent,
            ),
            (
                "ordinary.project-docs.refresh",
                "Refresh folder",
                false,
                Action::Refresh(0),
            ),
            (
                "ordinary.project-docs.previous",
                "Previous files",
                page.offset == 0,
                Action::Refresh(-1),
            ),
            (
                "ordinary.project-docs.next",
                "More files",
                !page.more,
                Action::Refresh(1),
            ),
        ] {
            controls = controls.child(Button::new(id).label(label).on_activate(
                v.pending || disabled,
                cx.listener(move |this, _, _, cx| {
                    this.project_document_action(generation, action, cx)
                }),
            ));
        }
        let mut rows = div()
            .id("ordinary.project-docs.entries")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_start()
            .gap_1();
        if page.output_list_unavailable {
            rows = rows.child("Chat file references could not be read. The project folders are still available.");
        } else if !page.outputs.is_empty() {
            let first = b.output_page * SESSION_PAGE;
            let last = (first + SESSION_PAGE).min(page.outputs.len());
            let title = format!("In this chat · {}–{} of {}", first + 1, last, page.outputs.len());
            let mut heading = div().flex().flex_wrap().items_center().gap_2().child(
                div().id("ordinary.project-docs.outputs").role(Role::Heading).aria_label(title.clone()).child(title)
            );
            for (id, label, destination, disabled) in [
                ("ordinary.project-docs.previous-chat", "Previous chat files", b.output_page.saturating_sub(1), first == 0),
                ("ordinary.project-docs.next-chat", "More chat files", b.output_page + 1, last == page.outputs.len()),
            ] {
                if page.outputs.len() > SESSION_PAGE {
                    heading = heading.child(Button::new(id).label(label)
                        .on_activate(disabled || v.pending, cx.listener(move |this, _, _, cx| {
                            this.change_session_page(generation, destination, cx)
                        })));
                }
            }
            rows = rows.child(heading);
            for index in first..last {
                rows = rows.child(Button::new(("ordinary.project-docs.output", index))
                    .label(format!("Open chat file {}", page.outputs[index]))
                    .on_activate(v.pending, cx.listener(move |this, _, _, cx| {
                        this.project_document_action(generation, Action::Output(index), cx)
                    })));
            }
        }
        let title = if page.rows.is_empty() {
            "Browse project files".to_owned()
        } else {
            format!("Browse project files · {}–{} of {}", page.offset + 1, page.offset + page.rows.len(), page.total)
        };
        rows = rows.child(div().id("ordinary.project-docs.contents").role(Role::Heading)
            .aria_label(title.clone()).child(title));
        if page.rows.is_empty() {
            rows = rows.child("No folders or supported documents here.");
        }
        for (index, row) in page.rows.iter().enumerate() {
            let (label, action) = if row.directory {
                (format!("Open folder {}", row.name), Action::Folder(index))
            } else {
                (format!("Preview {}", row.name), Action::Read(index))
            };
            if !b.from_message && page.may_edit_text(index) && b.protected.as_ref().is_some_and(|p|p.ticket.is_none() && Some(&p.selected)==self.selected.as_ref()) && self.selected==self.saved.sidebar.active {
                rows=rows.child(Button::new(("ordinary.project-docs.legacy.review",index))
                    .label(format!("Review legacy backup for {}",row.name))
                    .on_activate(v.pending||v.saving,cx.listener(move|this,_,w,cx|this.legacy_link_action(generation,index,None,w,cx))));
            }
            rows = rows.child(
                Button::new(("ordinary.project-docs.entry", index))
                    .label(label)
                    .on_activate(
                        v.pending,
                        cx.listener(move |this, _, _, cx| {
                            this.project_document_action(generation, action, cx)
                        }),
                    ),
            );
        }
        panel.child(controls).child(rows).into_any_element()
    }
}
