//! Native folder registration and plain-text context intake use disjoint,
//! single-use grants. The folder path is never supplied by an input field.
use super::*;
use crate::platform_runtime::{NativeModalUi,PlatformRuntime,RuntimeReply};
use musebench_platform::services::{FileFilter,FilePurpose,PlatformOutcome,PlatformRequest};
use raw_window_handle::{HasWindowHandle,RawWindowHandle};
use std::sync::atomic::{AtomicU64,Ordering};

enum Picked { Import(Arc<SavedProjectImport>), Context(String), Project(Sidebar), Cancelled }
enum Failed { Message(String), Unconfirmed }

// Runtime serials must never wrap and reuse an earlier identifier.
fn next_picker_serial(next: &AtomicU64) -> Option<u64> {
    next.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1)).ok()
}

fn directory_read_failure(current: bool, grant_current: bool) -> Failed {
    if !current || !grant_current {
        Failed::Message("The project selection changed. Choose it again.".into())
    } else {
        Failed::Message("The selected project folder could not be verified. Check its availability and choose it again.".into())
    }
}

// Selection IDs alone do not identify a profile or the active checkout root.
fn picker_context_current<T>(expected_profile:&Arc<T>, profile:&Arc<T>, expected_generation:&str,
    generation:&str, expected_root:Option<&str>, root:Option<&str>) -> bool {
    Arc::ptr_eq(expected_profile,profile) && expected_generation==generation && expected_root==root
}

struct PickerState<'a, T, P> {
    selection: &'a Option<T>,
    active: &'a Option<T>,
    profile: &'a Arc<P>,
    generation: &'a str,
    root: Option<&'a str>,
}

fn picker_final_current<T: PartialEq, P>(
    expected: PickerState<'_, T, P>,
    current: PickerState<'_, T, P>,
    surface_current: bool,
) -> bool {
    surface_current && expected.selection == current.selection && expected.active == current.active
        && picker_context_current(expected.profile, current.profile, expected.generation,
            current.generation, expected.root, current.root)
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn pick_project_input(&mut self,context:bool,w:&mut Window,cx:&mut Context<Self>) {
        self.pick_project_source(context,false,w,cx)
    }
    pub(super) fn begin_rebind_project(&mut self,open:bool,w:&mut Window,cx:&mut Context<Self>) {
        if !cfg!(feature="standalone") || self.section!=Section::Code
            || self.navigation.form!=Form::Closed || self.navigation.folder_review.is_some()
            || self.navigation.copy_review.is_some() || self.busy() || self.closing
            || self.navigation.unknown || self.navigation.writing || !self.navigation_owners().is_empty()
            || self.temporary_chat.busy() {return;}
        let Some(owner)=self.selected.clone().filter(|s|Some(s)==self.saved.sidebar.active.as_ref()) else{return;};
        if !self.allow_native_navigation(w,cx){return;}
        let profile=self.saved.profile.clone();
        let generation=self.saved.generation.clone();
        let root=self.saved.sidebar.active_project_root.clone();
        let expected_profile=profile.clone();
        self.navigation.rebind_ready=None;
        let checking=owner.clone();
        let read=cx.background_executor().spawn(async move{
            SavedProjectImport::rebind_eligible(profile,&checking.project_id,checking.task_id.as_deref(),
                Instant::now()+READ_BUDGET)
        });
        self.loading=true;
        self.navigation.writing=true;
        self.status="Checking whether this detached project can be rebound…".into();
        cx.spawn_in(w,async move|this,cx|{
            let eligible=read.await;
            let _=this.update_in(cx,|v,w,cx|{
                v.loading=false;
                v.navigation.writing=false;
                if v.closing || v.section!=Section::Code || v.navigation.form!=Form::Closed
                    || v.selected.as_ref()!=Some(&owner) || v.saved.sidebar.active.as_ref()!=Some(&owner)
                    || !picker_context_current(&expected_profile,&v.saved.profile,&generation,&v.saved.generation,
                        root.as_deref(),v.saved.sidebar.active_project_root.as_deref()) {
                    v.status="The project selection changed. Choose it again.".into();
                } else { match eligible {
                    Ok(true) if open => v.pick_project_source_inner(false,false,true,w,cx),
                    Ok(true) => { v.navigation.rebind_ready=Some((owner.clone(),generation.clone(),expected_profile.clone()));
                        v.status="This detached project can be reviewed for source reauthorization.".into(); },
                    Ok(false) => v.status="Reauthorization is unavailable for this project. Select an imported detached Code project that has not already been rebound; finish active sessions and pending work first. Saved checks, queues, schedules or recovery state can also prevent reauthorization.".into(),
                    Err(_) => v.status="Could not verify this project's reauthorization eligibility. Refresh the saved project and try again.".into(),
                }}
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn pick_project_source(&mut self,context:bool,import:bool,w:&mut Window,cx:&mut Context<Self>) {
        self.pick_project_source_inner(context,import,false,w,cx);
    }

    fn pick_project_source_inner(&mut self,context:bool,import:bool,rebind:bool,w:&mut Window,cx:&mut Context<Self>) {
        if self.navigation.folder_review.is_some() || import && (!cfg!(feature="standalone") || context || self.section!=Section::Code || self.navigation.form!=Form::Project) {return;}
        if rebind && (!cfg!(feature="standalone") || self.section!=Section::Code || self.navigation.form!=Form::Closed
            || self.selected.is_none() || self.selected!=self.saved.sidebar.active || self.navigation.copy_review.is_some()){return;}
        let section=self.section;
        if self.busy() || self.closing || self.navigation.unknown || self.navigation.writing
            || !matches!(section,Section::Code|Section::Home|Section::Projects)
            || context && (section!=Section::Code || self.navigation.form!=Form::Project)
            || shortcuts::native_composition() {return;}
        if !context && (!self.navigation_owners().is_empty() || self.temporary_chat.busy()
            || !self.allow_native_navigation(w,cx)) {
            if !self.navigation_owners().is_empty() || self.temporary_chat.busy(){
                self.status="Finish the active Muse chats before opening a project folder.".into();
                cx.notify();
            }
            return;
        }
        let hwnd=match HasWindowHandle::window_handle(w).map(|h|h.as_raw()) {
            Ok(RawWindowHandle::Win32(h))=>h.hwnd.get() as usize,
            _=>{self.status="The Windows chooser is unavailable.".into();cx.notify();return;}
        };
        static NEXT:AtomicU64=AtomicU64::new(1);
        let Some(serial)=next_picker_serial(&NEXT) else {
            self.status="The Windows chooser could not start. Restart the workspace before trying again.".into();
            cx.notify();return;
        };
        let Ok(mut runtime)=PlatformRuntime::new(hwnd,serial,format!("project-chooser-{serial}")) else{
            self.status="The Windows chooser could not start.".into();cx.notify();return;
        };
        let purpose=if context {FilePurpose::ProjectContext}else{FilePurpose::ProjectOpen};
        let filters=if context {vec![FileFilter{name:"Plain text or Markdown".into(),extensions:vec!["txt".into(),"md".into()]}]}else{vec![]};
        let request=PlatformRequest::PickOpen{purpose,filters};
        let Ok(modal)=NativeModalUi::begin(&mut runtime,request,1,w,cx,None) else {
            runtime.revoke();
            self.status="The Windows chooser could not open.".into();cx.notify();return;
        };
        let previous=self.saved.sidebar.active.clone();
        let browsing=self.selected.clone();
        let profile=self.saved.profile.clone();
        let expected_profile=profile.clone();
        let generation=self.saved.generation.clone();
        let root=self.saved.sidebar.active_project_root.clone();
        let original=self.navigation.context.read(cx).value().to_string();
        self.loading=true;
        self.navigation.writing=true;
        self.status=if context {"Choose a small .txt or .md file."}else if rebind {"Choose the original source folder to review for a detached project private copy."}else if import {"Choose a project folder to review for a private copy."}else{"Choose a folder under this profile’s project directories."}.into();
        cx.spawn_in(w,async move|this,cx|{
            let current=|this:&WeakEntity<Self>,cx:&mut AsyncWindowContext|this.update(cx,|v,cx|{
                !v.closing && v.navigation.writing && v.section==section && v.selected==browsing
                    && v.saved.sidebar.active==previous
                    && picker_context_current(&expected_profile,&v.saved.profile,&generation,&v.saved.generation,
                        root.as_deref(),v.saved.sidebar.active_project_root.as_deref())
                    && (!rebind || v.navigation.form==Form::Closed) && (!import || v.navigation.form==Form::Project) && (!context || v.navigation.form==Form::Project
                        && v.navigation.context.read(cx).value().as_ref()==original.as_str())
            }).unwrap_or(false);
            let (valid,reply)=loop {
                let valid=current(&this,cx);
                if !valid {let _=runtime.set_document_epoch(2);}
                match modal.request.reply.poll(){
                    Ok(None)=>cx.background_executor().timer(Duration::from_millis(35)).await,
                    result=>break (valid,result),
                }
            };
            let restored=this.update_in(cx,|_,w,cx|modal.finish(&mut runtime,if valid{1}else{2},w,cx))
                .is_ok_and(|r|r.is_ok_and(|v|v.current));
            let changed=||Failed::Message("The project selection changed. Choose it again.".into());
            let outcome:Result<Picked,Failed>=async {
                if !valid || !restored || !current(&this,cx){return Err(changed());}
                let grant=match reply {
                    Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(g)))) if g.purpose()==purpose && g.is_current()=>g,
                    Ok(Some(PlatformOutcome::Cancelled))=>return Ok(Picked::Cancelled),
                    _=>return Err(Failed::Message("The selected item cannot be opened.".into())),
                };
                if context {
                    let inaccessible=||Failed::Message("The selected context file could not be read. Choose it again and check its availability.".into());
                    let read=runtime.consume_project_context(grant.clone()).map_err(|_| {
                        if !current(&this,cx) || !grant.is_current() { changed() } else { inaccessible() }
                    })?;
                    let file=loop{match read.poll(){
                        Ok(None)=>cx.background_executor().timer(Duration::from_millis(25)).await,
                        Ok(Some(Ok(file)))=>break file,
                        _=>return Err(if !current(&this,cx) || !grant.is_current() { changed() } else { inaccessible() }),
                    }};
                    let value=cx.background_executor().spawn(async move{OrdinaryProfile::read_project_context(file)})
                        .await.map_err(Failed::Message)?;
                    if !current(&this,cx) || !grant.is_current(){return Err(changed());}
                    let merged=match (original.is_empty(),value.is_empty()) {
                        (true,_)=>value,
                        (_,true)=>original.clone(),
                        _=>format!("{original}\n\n{value}"),
                    };
                    if merged.encode_utf16().count()>2000{
                        return Err(Failed::Message("The combined project context exceeds 2,000 characters. Shorten it before attaching this file.".into()));
                    }
                    return Ok(Picked::Context(merged));
                }
                let directory_failure=||directory_read_failure(current(&this,cx),grant.is_current());
                let picked=runtime.consume_code_project_directory(grant.clone()).map_err(|_|directory_read_failure(current(&this,cx),grant.is_current()))?;
                let directory=loop{match picked.poll(){
                    Ok(None)=>cx.background_executor().timer(Duration::from_millis(25)).await,
                    Ok(Some(Ok(folder)))=>break folder,
                    _=>return Err(directory_read_failure(current(&this,cx),grant.is_current())),
                }};
                if !current(&this,cx) || !grant.is_current(){return Err(changed());}
                if import || rebind {
                    let _=this.update(cx,|v,cx|{v.status="Checking source files for a private copy…".into();cx.notify();});
                    let prior=previous.clone();
                    let review=cx.background_executor().spawn(async move{
                        if rebind {
                            let owner=prior.as_ref().ok_or(ColdComposerError::Stale)?;
                            SavedProjectImport::review_rebind(profile,&owner.project_id,owner.task_id.as_deref(),
                                directory,||grant.is_current(),Instant::now()+Duration::from_secs(45))
                        } else {
                            SavedProjectImport::review(profile,prior.as_ref().map(|s|s.project_id.as_str()),
                                prior.as_ref().and_then(|s|s.task_id.as_deref()),directory,||grant.is_current(),
                                Instant::now()+Duration::from_secs(45))
                        }
                    }).await.map_err(|_|Failed::Message(if rebind {
                        "The detached project or source could not be verified. Check for conflicting recovered files, links, unavailable or oversized files, and active sessions."
                    } else {
                        "Choose a small local source folder outside the profile. Check for links, unavailable files, large files or an invalid package manifest."
                    }.into()))?;
                    if !current(&this,cx){return Err(changed());}
                    return Ok(Picked::Import(Arc::new(review)));
                }
                let _=this.update(cx,|v,cx|{v.status="Opening the selected project folder…".into();cx.notify();});
                let prior=previous.clone();
                cx.background_executor().spawn(async move {
                    OrdinarySavedNavigation::open_folder(profile.clone(),prior.as_ref().map(|s|s.project_id.as_str()),
                        prior.as_ref().and_then(|s|s.task_id.as_deref()),directory,||grant.is_current(),
                        Instant::now()+Duration::from_secs(25)).map_err(|e|match e {
                            ColdComposerError::Unknown=>Failed::Unconfirmed,
                            ColdComposerError::Stale=>Failed::Message("The project or folder changed. Choose the folder again.".into()),
                            ColdComposerError::Unsupported=>Failed::Message("Choose an ordinary project folder within this profile’s project directories. External folders and links are unsupported.".into()),
                        })?;
                    OrdinaryWorker::read_bootstrap_sidebar(profile,Instant::now()+READ_BUDGET)
                        .ok().flatten().and_then(|v|serde_json::from_value(v).ok())
                        .map(Picked::Project).ok_or(Failed::Unconfirmed)
                }).await
            }.await;
            let _=this.update_in(cx,|v,w,cx|{
                v.navigation.writing=false;
                v.loading=false;
                // The final UI adoption is a separate boundary from the last
                // asynchronous grant check. Never install data into a new owner.
                let surface_current = !v.closing && !v.opening && v.section==section
                    && (!rebind || v.navigation.form==Form::Closed)
                    && (!import || v.navigation.form==Form::Project)
                    && (!context || v.navigation.form==Form::Project
                        && v.navigation.context.read(cx).value().as_ref()==original.as_str());
                if !picker_final_current(
                    PickerState { selection: &browsing, active: &previous, profile: &expected_profile,
                        generation: &generation, root: root.as_deref() },
                    PickerState { selection: &v.selected, active: &v.saved.sidebar.active, profile: &v.saved.profile,
                        generation: &v.saved.generation, root: v.saved.sidebar.active_project_root.as_deref() },
                    surface_current) {
                    if matches!(&outcome, Ok(Picked::Project(_)) | Err(Failed::Unconfirmed)) {
                        v.navigation.unknown=true;
                        v.status="The project selection may have changed. Reopen the workspace to confirm before another action.".into();
                    } else {
                        v.status="The project or form changed. Choose the source again.".into();
                    }
                    cx.notify(); return;
                }
                match outcome {
                    Ok(Picked::Import(review))=>{
                        v.navigation.folder_review=Some(review);
                        v.status=if rebind {"Review the complete proposed private copy before rebinding this project. Cancel to keep the current folder."}else{"Check the full file list before importing. Cancel if it contains private information."}.into();
                    }
                    Ok(Picked::Cancelled)=>v.status="Selection cancelled.".into(),
                    Ok(Picked::Context(value))=>{
                        if v.navigation.form==Form::Project && v.navigation.context.read(cx).value().as_ref()==original.as_str(){
                            v.navigation.context.update(cx,|i,cx|i.set_value(value,w,cx));
                            v.status="Context loaded. Review the text before creating the project.".into();
                        } else {v.status="The form changed. No text was replaced.".into();}
                    }
                    Ok(Picked::Project(sidebar))=>{
                        v.install_project_selection(sidebar,w,cx);
                        v.welcome_open=true;
                        v.navigation.form=Form::Closed;
                        v.messages.clear();v.before=None;v.after=None;v.at_search_hit=false;
                        v.prompt_queue.dismiss();
                        v.chat_library.dismiss();
                        v.status="Project opened.".into();
                        v.read_history_at(false,None,w,cx);
                    }
                    Err(Failed::Message(m))=>v.status=m,
                    Err(Failed::Unconfirmed)=>{
                        v.navigation.unknown=true;
                        v.status="Reopen the workspace to confirm the project selection before trying again.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod project_picker_binding_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn picker_serial_never_wraps_or_reuses_an_id() {
        let serial = AtomicU64::new(u64::MAX - 1);
        assert_eq!(next_picker_serial(&serial), Some(u64::MAX - 1));
        assert_eq!(next_picker_serial(&serial), None);
        assert_eq!(next_picker_serial(&serial), None);
        assert_eq!(serial.load(Ordering::Relaxed), u64::MAX);
    }

    #[::core::prelude::v1::test]
    fn directory_failure_distinguishes_unavailable_from_stale_grant() {
        fn message(failure: Failed) -> String {
            match failure { Failed::Message(m) => m, Failed::Unconfirmed => panic!("unexpected publication") }
        }
        assert!(message(directory_read_failure(true, true)).contains("availability"));
        assert!(message(directory_read_failure(false, true)).contains("selection changed"));
        assert!(message(directory_read_failure(true, false)).contains("selection changed"));
    }

    #[::core::prelude::v1::test]
    fn selection_cannot_cross_profile_generation_or_worktree_root() {
        let profile=Arc::new(()); let other=Arc::new(());
        assert!(picker_context_current(&profile,&profile,"g1","g1",Some("one"),Some("one")));
        assert!(!picker_context_current(&profile,&other,"g1","g1",Some("one"),Some("one")));
        assert!(!picker_context_current(&profile,&profile,"g1","g2",Some("one"),Some("one")));
        assert!(!picker_context_current(&profile,&profile,"g1","g1",Some("one"),Some("two")));
    }
    #[::core::prelude::v1::test]
    fn final_adoption_rejects_changed_owner_profile_root_or_surface() {
        let profile=Arc::new(()); let other=Arc::new(());
        let one=Some("one"); let two=Some("two");
        let check=|selection:&Option<&str>,active:&Option<&str>,current:&Arc<()>,root:Option<&str>,surface|
            picker_final_current(
                PickerState { selection:&one, active:&one, profile:&profile, generation:"g", root:Some("root") },
                PickerState { selection, active, profile:current, generation:"g", root }, surface);
        assert!(check(&one,&one,&profile,Some("root"),true));
        assert!(!check(&two,&one,&profile,Some("root"),true));
        assert!(!check(&one,&two,&profile,Some("root"),true));
        assert!(!check(&one,&one,&other,Some("root"),true));
        assert!(!check(&one,&one,&profile,Some("other"),true));
        assert!(!check(&one,&one,&profile,Some("root"),false));
    }
}
