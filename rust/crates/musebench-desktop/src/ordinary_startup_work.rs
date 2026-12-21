use super::OrdinaryStartupView;
use crate::accessibility::DirectButtonActivation;
use crate::ordinary_payload::OrdinaryPayload;
use gpui_kit::{component::button::Button, prelude::FluentBuilder, *};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{assets::IconName as WorkIcon, component::{button::ButtonVariants as _, ActiveTheme, Icon}};
use musebench_platform::ordinary_profile::WorkPackage;
use musebench_platform::ordinary_profile::{
    OrdinaryProfile, OrdinaryWorkLibrary, ProfileError, WorkDocumentRead, WorkLibraryItem,
    WorkLibraryPage,
};
use std::sync::{Arc, Mutex};
use std::time::Instant;
impl OrdinaryPayload {
    fn work_package(&self) -> WorkPackage {
        match self {
            #[cfg(not(feature = "standalone"))]
            Self::Full(held) => WorkPackage::Full(held.clone()),
            Self::Native(held) => WorkPackage::Native(held.clone()),
            #[cfg(all(test, feature = "standalone"))]
            Self::WindowFixture => panic!("Work exports require a sealed package"),
        }
    }
}
#[path = "ordinary_startup_work_create.rs"]
mod creating;
#[path = "ordinary_startup_work_jobs.rs"]
mod jobs;
#[path = "ordinary_startup_work_library.rs"]
mod library;
#[path = "ordinary_startup_work_home.rs"]
mod home;
#[path = "ordinary_startup_work_edit.rs"]
mod editing;
#[path = "ordinary_startup_work_objects.rs"]
mod objects;
#[path = "ordinary_startup_work_document_view.rs"]
mod document_view;
#[path = "ordinary_startup_work_paper_images.rs"]
mod paper_images;
#[path = "ordinary_startup_work_report.rs"]
mod report;
#[path="ordinary_startup_work_business.rs"]
mod business;
#[path="ordinary_startup_work_templates.rs"]
mod templates;
#[path = "ordinary_startup_work_legacy.rs"]
mod legacy;
#[path = "ordinary_startup_work_transfer.rs"]
mod transfer;
#[path = "ordinary_startup_work_export.rs"]
mod exporting;

#[path="ordinary_startup_work_media.rs"]
mod media;
pub(crate) use media::{retained_word_layout, retained_word_parts};
#[path="ordinary_startup_work_image_jobs.rs"] mod image_jobs;
#[path="ordinary_startup_work_planned_media.rs"] mod planned_media;
#[path = "ordinary_startup_work_narration.rs"]
mod narration;
#[path="ordinary_startup_work_duplicate.rs"]
mod duplicate;
#[path="ordinary_startup_work_conversion.rs"]
mod conversion;
#[path="ordinary_startup_work_surface_preview.rs"]
mod surface_preview;
#[path="ordinary_startup_work_presenter.rs"]
mod presenter;
#[path="ordinary_startup_work_versions.rs"]
mod versions;

#[path="ordinary_startup_work_sources.rs"]
mod sources;
#[path="ordinary_startup_work_send.rs"] mod send;
enum Request {
    Jobs,
    Sources(String),
    Paper{item:String,revision:u64,index:usize},
    Legacy(String),
    Library(Option<String>),
    Slide { item: String, revision: u64, position: usize },
    Notes {
        item: String,
        revision: u64,
        slide: String,
    },
    Document {
        item: String,
        revision: u64,
        text_page: usize,
        paragraph_page: usize,
    },
}
enum Response {
    Jobs(jobs::Panel),
    Sources(musebench_platform::ordinary_profile::LegacySourceWorkspace),
    PaperUnavailable,
    Paper(String, u64, WorkDocumentRead, std::collections::BTreeMap<String, Vec<u8>>, Option<String>),
    Legacy(legacy::LegacyPreview,Option<String>),
    Pending(business::Pending,Option<String>),
    Library(WorkLibraryPage, bool),
    Document(String, u64, WorkDocumentRead),
}
#[derive(Clone)]
struct LibraryRowFocus {
    id: String,
    revision: Option<u64>,
    focus: FocusHandle,
    anchor: ScrollAnchor,
}

enum LibraryFocusTransition {
    Opening { id: String, revision: u64, from: FocusHandle },
    Returning { from: FocusHandle },
    More { from: FocusHandle, previous_count: usize },
}

pub(super) struct WorkBrowse {
    jobs: Option<jobs::Panel>,
    sources:Option<sources::Panel>,
    runtime:send::WorkRun,
    profile: Arc<OrdinaryProfile>,
    transfer: transfer::Transfer,
    owner: Arc<Mutex<Option<OrdinaryWorkLibrary>>>,
    rows: Vec<WorkLibraryItem>,
    library_scroll: ScrollHandle,
    library_rows: Vec<LibraryRowFocus>,
    library_back_focus: Option<FocusHandle>,
    library_more_focus: Option<FocusHandle>,
    library_transition: Option<LibraryFocusTransition>,
    library_return: Option<(String, u64, Point<Pixels>)>,
    search: Option<(Entity<InputState>, Subscription)>,
    query: String,
    library_options: library::Options,
    show_filters: bool,
    show_home_tools: bool,
    library_watch: Option<Task<()>>,
    query_ready: bool,
    search_timer: Option<Task<()>>,
    next: Option<String>,
    selected: Option<(String, u64, WorkDocumentRead)>,
    visual:Option<surface_preview::Preview>,
    presenter:Option<presenter::Presenter>,
    slide_strip: Option<(String, u64, usize)>,
    paper_view: document_view::View,
    paper_images: paper_images::PaperImages,
    slide_previews: Option<presenter::SlidePreviews>,
    visual_jobs:Arc<std::sync::atomic::AtomicUsize>,
    waiting_for_visual_close:bool,
    audio_in_use:Arc<std::sync::atomic::AtomicBool>,
    legacy: Option<legacy::LegacyPreview>,
    templates:Option<templates::Gallery>,
    business:Option<business::Panel>,
    pending_brief:Option<business::Pending>,
    legacy_data:Option<Entity<crate::ordinary_artifact_data::ArtifactData>>,
    started: bool,
    busy: bool,
    error: bool,
    generation: u64,
    conversion:Option<conversion::Panel>,
    artboard_form:Option<exporting::form::ArtboardForm>,
    canvas_clipboard: Option<musebench_core::work::creative_edit::controls::layout::LayerClipboard>,
    motion_export:Option<exporting::motion::MotionForm>,
    active_motion:Option<Arc<std::sync::atomic::AtomicBool>>,
    versions:Option<versions::History>,
    media_sources:Option<media::Sources>,
    image_job: Option<image_jobs::Panel>,
    planned_media: Option<(String, u64)>,
    narration: Option<narration::Draft>,
    narration_opener: Option<FocusHandle>,
    narration_return: Option<FocusHandle>,
    media_active:Option<Arc<std::sync::atomic::AtomicBool>>,
    export_range:Option<Entity<gpui_kit::component::input::InputState>>,
    edit: Option<editing::Edit>,
    objects: Option<objects::Panel>,
    new_document: Option<creating::NewDocument>,
    notice: Option<String>,
    fenced: bool,
    compatibility: bool,
}
impl Drop for WorkBrowse {
    fn drop(&mut self) {
        self.transfer.revoke();
        if let Some(active)=&self.media_active {active.store(false,std::sync::atomic::Ordering::Release);}
        if let Some(active)=&self.active_motion {active.store(false,std::sync::atomic::Ordering::Release);}
    }
}
#[cfg(feature = "standalone")]
impl OrdinaryStartupView {
    pub(super) fn palette_import_work_project(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != super::Section::Work || !self.palette_available(cx)
            || !self.work.palette_import_available() || !w.is_window_active() || !w.is_visible()
        {
            return;
        }
        self.pick_portable_work(w,cx);
    }
}
impl WorkBrowse {
    #[cfg(feature = "standalone")]
    pub(super) fn palette_import_available(&self) -> bool {
        !self.busy && !self.fenced && !self.error && !self.has_unsaved()
            && self.selected.is_none() && self.jobs.is_none() && self.sources.is_none()
            && self.business.is_none() && self.pending_brief.is_none() && self.templates.is_none()
            && self.versions.is_none() && self.legacy.is_none() && self.new_document.is_none()
    }

    pub(super) fn new(profile: Arc<OrdinaryProfile>) -> Self {
        Self {
            profile,
            transfer: Default::default(),
            jobs: None,
            sources:None,
            runtime:Default::default(),
            owner: Default::default(),
            rows: vec![],
            library_scroll: ScrollHandle::new(),
            library_rows: Vec::new(),
            library_back_focus: None,
            library_more_focus: None,
            library_transition: None,
            library_return: None,
            search: None,
            query: String::new(),
            library_options: Default::default(),
            show_filters: false,
            show_home_tools: false,
            library_watch: None,
            query_ready: false,
            search_timer: None,
            next: None,
            selected: None,
            templates:None,
            business:None,
            pending_brief:None,
            legacy:None,
            legacy_data:None,
            started: false,
            busy: false,
            error: false,
            visual:None,
            presenter:None,
            slide_strip: None,
            paper_view: Default::default(),
            paper_images: Default::default(),
            slide_previews: None,
            visual_jobs:Default::default(),
            waiting_for_visual_close:false,
            audio_in_use:Default::default(),
            generation: 0,
            conversion:None,
            artboard_form:None,
            canvas_clipboard: None,
            motion_export:None,
            active_motion:None,
            versions:None,
            media_sources:None,
            image_job:None,
            planned_media:None,
            narration: None,
            narration_opener: None,
            narration_return: None,
            media_active:None,
            export_range:None,
            edit: None,
            objects: None,
            new_document: None,
            notice: None,
            fenced: false,
            compatibility: false,
        }
    }
    pub(super) fn narration_private(&self) -> bool {
        self.narration.is_some()
    }
    #[cfg(all(test, feature = "standalone", debug_assertions))]
    pub(super) fn focus_library_fixture(&mut self) {
        self.show_home_tools = true;
        self.show_filters = true;
    }

    pub(super) fn is_busy(&self) -> bool {
        self.busy
    }
    pub(super) fn visit_id(&self) -> Option<String> {
        self.selected.as_ref().map(|(id, _, _)| id.clone())
    }
    pub(super) fn can_revisit(&self, id: &str) -> bool {
        self.selected.as_ref().is_some_and(|(current, _, _)| current == id)
            || self.rows.iter().any(|row| row.id == id && row.document_revision.is_some())
    }
    pub(super) fn revisit(&mut self, id: Option<&str>, cx: &mut Context<OrdinaryStartupView>) -> bool {
        if self.busy || self.fenced || self.has_unsaved() { return false; }
        if let Some(id) = id {
            if self.selected.as_ref().is_some_and(|(current, _, _)| current == id) { return true; }
            // Resolve the currently issued row. Never restore a historical revision by visiting it.
            let Some(revision) = self.rows.iter().find(|r| r.id == id).and_then(|r| r.document_revision)
                else { return false; };
            self.request(Request::Document { item: id.into(), revision, text_page: 0, paragraph_page: 0 }, cx);
        } else if self.selected.is_some() || self.legacy.is_some() || self.sources.is_some() || self.jobs.is_some() {
            self.selected = None;
            self.request(Request::Library(None), cx);
        }
        true
    }
    pub(super) fn has_unsaved(&self) -> bool {
        self.edit.is_some() || self.has_other_draft()
    }
    fn has_other_draft(&self) -> bool {
        self.has_non_image_draft() || self.image_job.as_ref().is_some_and(image_jobs::Panel::has_unsent_draft)
    }
    fn has_unsaved_except_image(&self) -> bool {
        self.edit.is_some() || self.has_non_image_draft()
    }
    fn has_non_image_draft(&self) -> bool {
        self.narration.is_some() || self.sources.as_ref().is_some_and(|p| p.dirty)
            || self.business.as_ref().is_some_and(|p| p.dirty)
            || self.new_document.is_some()
            || self.objects.as_ref().is_some_and(objects::Panel::has_draft)
            || self.media_sources.as_ref().is_some_and(media::Sources::editing)
            || self.versions.as_ref().is_some_and(versions::History::editing)
    }
    pub(super) fn clear(&mut self) -> bool {
        if self.has_unsaved() { return false; }
        self.jobs = None;
        self.runtime=Default::default();
        self.sources=None;
        if let Some(a)=self.media_active.take(){a.store(false,std::sync::atomic::Ordering::Release);}
        self.media_sources=None;
        self.image_job=None;
        self.planned_media=None;
        self.versions=None;
        self.visual=None;
        self.slide_previews = None;
        self.paper_images = Default::default();
        self.generation = self.generation.wrapping_add(1);
        self.owner = Default::default();
        self.rows.clear();
        self.library_rows.clear();
        self.library_transition = None;
        self.library_return = None;
        self.search = None;
        self.query.clear();
        self.library_options = Default::default();
        self.show_filters = false;
        self.show_home_tools = false;
        self.library_watch = None;
        self.query_ready = false;
        self.search_timer = None;
        self.selected = None;
        self.templates=None;
        self.business=None;
        self.pending_brief=None;
        self.legacy=None;
        self.legacy_data=None;
        self.conversion=None;
        self.export_range=None;
        self.artboard_form=None;
        self.canvas_clipboard=None;
        self.motion_export=None;
        if let Some(active)=self.active_motion.take(){active.store(false,std::sync::atomic::Ordering::Release);}
        self.next = None;
        self.started = false;
        self.busy = false;
        self.error = false;
        self.edit = None;
        self.objects = None;
        self.new_document = None;
        self.notice = None;
        true
    }
    fn request(&mut self, request: Request, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.has_unsaved() {
            return;
        }
        self.slide_strip = None;
        self.slide_previews = None;
        self.paper_images = Default::default();
        let reading_jobs = matches!(&request, Request::Jobs);
        self.jobs = None;
        self.templates=None;
        self.sources=None;
        self.business=None;
        self.pending_brief=None;
        self.conversion=None;
        self.export_range=None;
        self.artboard_form=None;
        self.motion_export=None;
        self.media_sources=None;
        self.image_job=None;
        self.planned_media=None;
        self.versions=None;
        self.visual=None;
        if let Some(active)=self.active_motion.take(){active.store(false,std::sync::atomic::Ordering::Release);}
        self.started = true;
        // The paper preview uses the same verified editor pages. Retain
        // the block inspector only on a round trip to that exact revision.
        let paper_transition = match (&request, &self.selected) {
            (Request::Paper { item, revision, .. }, Some((id, rev, doc))) =>
                id == item && rev == revision && doc.kind == "document",
            (Request::Document { item, revision, paragraph_page, text_page }, Some((id, rev, doc))) =>
                id == item && rev == revision && doc.paper.is_some()
                    && *paragraph_page == doc.paragraph_page && *text_page == doc.text_page,
            _ => false,
        };
        if !paper_transition || !matches!(&request, Request::Paper { .. })
            || !self.selected.as_ref().is_some_and(|(_, _, doc)| doc.paper.is_some())
        {
            self.paper_view = Default::default();
        }
        let same_video=matches!((&request,&self.selected),
            (Request::Document{item,revision,..},Some((id,rev,doc))) if id==item && rev==revision && doc.kind=="video");
        let same_artboard_document=matches!((&request,&self.selected),
            (Request::Document{item,revision,..},Some((id,rev,doc))) if id==item && rev==revision && matches!(doc.kind.as_str(),"design"|"image"));
        if !same_artboard_document { self.canvas_clipboard=None; }
        if same_artboard_document {
            if let Some(panel)=&mut self.objects{panel.align_page_changed();}
        } else if !same_video && !paper_transition { self.objects = None; }
        self.busy = true;
        self.error = false;
        let generation = self.generation;
        let owner = self.owner.clone();
        let profile = self.profile.clone();
        let options = self.library_options;
        // Typing and then reverting a search can recreate the same query
        // after its visible rows and continuation have already been cleared.
        let continuation = match &request {
            Request::Library(cursor) => cursor.clone(),
            _ => None,
        };
        let requested_query = matches!(&request, Request::Library(_)).then(|| self.query.clone());
        let query = self.query.clone();
        let visible = if matches!(&request, Request::Library(Some(_))) {
            self.rows.iter().rev().take(450).map(|row| row.id.clone()).collect()
        } else {
            Default::default()
        };
        let task = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + std::time::Duration::from_secs(30);
            let mut slot = work_lock_before(&owner, deadline).ok_or(ProfileError::IdentityChanged)?;
            if slot.is_none() {
                *slot = Some(OrdinaryWorkLibrary::open(profile)?);
            }
            let library = slot.as_mut().ok_or(ProfileError::InvalidRequest)?;
            match request {
                Request::Jobs => Ok(Response::Jobs(jobs::Panel::new(library.saved_jobs()?))),
                Request::Sources(id)=>Ok(Response::Sources(library.legacy_sources(&id).map_err(|_|ProfileError::InvalidRequest)?)),
                Request::Paper{item,revision,index}=>match library.print_document_page(&item,revision,index){
                    Ok(mut doc)=>{
                        if let Some(page) = &mut doc.paper {
                            if let Ok(Some((hash, bytes))) = library.paper_word_original(&item, revision) {
                                if let Ok(layouts) = retained_word_layout(&bytes, &|| true, None) {
                                    document_view::apply_word_alignment(page, &item, &hash, &layouts);
                                }
                            }
                        }
                        let (images, warning) = if doc.paper.as_ref().is_some_and(|page| page.blocks.iter().any(|block| block.image.is_some())) {
                            match library.paper_image_thumbnails(&item, revision, index) {
                                Ok((images, 0)) => (images, None),
                                Ok((images, count)) => (images, Some(format!("{count} paper image preview(s) could not be loaded or exceeded the preview limit."))),
                                Err(_) => (Default::default(), Some("Paper image previews could not be verified. Refresh the page to try again.".into())),
                            }
                        } else { (Default::default(), None) };
                        Ok(Response::Paper(item, revision, doc, images, warning))
                    },
                    Err(ProfileError::InvalidRequest)=>Ok(Response::PaperUnavailable),
                    Err(e)=>Err(e),
                },
                Request::Legacy(id)=>{
                    let refreshed=library.refresh_legacy_item(&id,false).map_err(|_|ProfileError::InvalidRequest)?;
                    if let Some(artifact)=refreshed.artifact{
                        let mut preview=legacy::LegacyPreview::new(id,artifact);
                        preview.stale=refreshed.warning.is_some();
                        Ok(Response::Legacy(preview,refreshed.warning))
                    }else{
                        let brief=if refreshed.warning.is_some(){library.legacy_request(&id)?}else{library.pending_work_request(&id)?};
                        let title=library.legacy_item_title(&id)?.to_owned();
                        Ok(Response::Pending(business::Pending{id,title,brief},refreshed.warning))
                    }
                },
                Request::Slide { item, revision, position } => {
                    let data = library.select_slide(&item, revision, position)?;
                    Ok(Response::Document(item, revision, data))
                }
                Request::Notes {
                    item,
                    revision,
                    slide,
                } => {
                    let document = library.speaker_notes(&item, revision, &slide)?;
                    Ok(Response::Document(item, revision, document))
                }
                Request::Library(cursor) => {
                    let page = library.browse_work_page(
                        &query, options.kind, options.by_title, cursor.as_deref(), &visible,
                    )?;
                    Ok::<_, ProfileError>(Response::Library(page, cursor.is_some()))
                }
                Request::Document {
                    item,
                    revision,
                    text_page,
                    paragraph_page,
                } => {
                    let data = library.document(&item, revision, text_page, paragraph_page)?;
                    Ok(Response::Document(item, revision, data))
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let section_current = this.section == super::Section::Work && !this.closing && !this.opening
                    && Arc::ptr_eq(&this.saved.profile, &this.work.profile);
                let work = &mut this.work;
                if !section_current { work.library_transition = None; }
                if work.generation != generation {
                    return;
                }
                work.busy = false;
                work.legacy=None;
                work.legacy_data=None;
                if requested_query.as_ref().is_some_and(|query| query != &work.query
                    || options != work.library_options
                    || continuation.is_some() && continuation != work.next)
                {
                    work.search_timer = None;
                    work.request(Request::Library(None), cx);
                    return;
                }
                match result {
                    Ok(Response::Jobs(panel)) => {
                        work.selected = None;
                        work.jobs = Some(panel);
                        work.notice = None;
                    }
                    Err(_) if reading_jobs => {
                        work.notice = Some("Saved export jobs could not be verified. Refresh the library and try again.".into());
                    }
                    Ok(Response::Sources(workspace))=>{work.selected=None;work.sources=Some(sources::Panel::new(workspace));}
                    Ok(Response::PaperUnavailable)=>{work.notice=Some("The saved document could not be paginated. Its complete text remains available.".into());}
                    Ok(Response::Pending(p,warning))=>{work.selected=None;work.pending_brief=Some(p);work.notice=warning;}
                    Ok(Response::Legacy(view,warning))=>{work.selected=None;work.legacy=Some(view);work.notice=warning.map(|w|format!("{w} Showing the last saved preview."));}
                    Ok(Response::Library(page, append)) => {
                        work.query_ready = true;
                        if !append {
                            work.rows.clear();
                        } else {
                            let discarded = work.rows.len().saturating_sub(450);
                            work.rows.drain(..discarded);
                        }
                        work.rows.extend(page.items);
                        work.next = page.next_cursor;
                        work.selected = None;
                    }
                    Ok(Response::Paper(id, rev, doc, images, warning)) => {
                        work.notice = warning;
                        if let Some(panel)=&mut work.objects{panel.sync_alignment(&id,rev,&doc);}
                        if let Some(page) = &doc.paper {
                            work.paper_images = paper_images::PaperImages::new(id.clone(), rev, page.number, images);
                        }
                        work.selected = Some((id, rev, doc));
                    },
                    Ok(Response::Document(id, rev, doc)) => {
                        if let Some(panel)=&mut work.objects{panel.sync_alignment(&id,rev,&doc);}
                        work.selected = Some((id, rev, doc));
                    },
                    Err(_) => {
                        work.selected = None;
                        work.rows.clear();
                        work.next = None;
                        work.error = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn update_query(&mut self, query:String,cx:&mut Context<OrdinaryStartupView>){
        if self.query==query{return;}
        self.library_transition = None;
        self.library_return = None;
        self.query=query;
        self.query_ready=false;
        self.rows.clear();
        self.next=None;
        self.error=false;
        self.search_timer=Some(cx.spawn(async move|this,cx|{
            cx.background_executor().timer(std::time::Duration::from_millis(175)).await;
            let _=this.update(cx,|this,cx|this.work.request(Request::Library(None),cx));
        }));
        cx.notify();
    }
    pub(super) fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
        compatibility: bool,
    ) -> Div {
        self.compatibility = compatibility;
        if self.library_back_focus.is_none() { self.library_back_focus = Some(cx.focus_handle()); }
        if self.library_more_focus.is_none() { self.library_more_focus = Some(cx.focus_handle()); }
        let old_rows = std::mem::take(&mut self.library_rows);
        self.library_rows = self.rows.iter().map(|row| old_rows.iter()
            .find(|old| old.id == row.id && old.revision == row.document_revision).cloned()
            .unwrap_or_else(|| LibraryRowFocus { id: row.id.clone(), revision: row.document_revision,
                focus: cx.focus_handle(), anchor: ScrollAnchor::for_handle(self.library_scroll.clone()) })).collect();
        self.sync_library_focus(window, cx);
        if !self.transfer_allowed() { self.transfer.revoke(); }
        if let Some(p)=self.presenter_panel(window, cx){return p;}
        if self.search.is_none() {
            let input=cx.new(|cx|InputState::new(window,cx).placeholder("Search saved Work").validate(|s,_|!s.contains('\0')&&s.encode_utf16().count()<=500));
            let changed=cx.subscribe_in(&input,window,|this,input,event,_,cx|{
                if !matches!(event,InputEvent::Change)
                    || !this.work.search.as_ref().is_some_and(|(active, _)| active == input)
                {return;}
                let query=input.read(cx).value().to_string();
                this.work.update_query(query,cx);
            });
            self.search=Some((input,changed));
        }
        let home = self.selected.is_none() && self.jobs.is_none() && self.sources.is_none()
            && self.business.is_none() && self.pending_brief.is_none() && self.templates.is_none()
            && self.versions.is_none() && self.legacy.is_none() && self.new_document.is_none();
        if home {
            self.watch_library(window, cx);
        } else {
            self.library_watch = None;
        }
        let panel = self.panel(window, cx);
        let panel = if home {
            div().w_full().flex().justify_center()
                .child(div().w_full().max_w(px(960.)).child(panel))
        } else { panel };
        div().flex().flex_col().flex_1().min_h_0().child(
            div()
                .id("ordinary.saved.work.scroll")
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
                    let key = &event.keystroke;
                    if !key.modifiers.control || key.modifiers.alt || !key.key.eq_ignore_ascii_case("z")
                        || w.context_stack().iter().any(|context| context.contains("Input"))
                        || this.work.has_unsaved() || this.work.busy || this.work.fenced
                        || this.work.versions.is_some() { return; }
                    let redo = key.modifiers.shift;
                    if this.work.selected.as_ref().is_some_and(|(_,_,doc)| if redo { doc.can_redo } else { doc.can_undo }) {
                        this.work.studio_history_step(this.saved.inputs.work_package(),redo,cx);
                        cx.stop_propagation();
                    }
                }))
                .overflow_y_scroll()
                .track_scroll(&self.library_scroll)
                .flex_1()
                .min_h_0()
                .child(panel),
        )
    }
    fn sync_library_focus(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || !window.is_visible() || !window.is_window_active() || super::native_composition() { return; }
        let Some(transition) = self.library_transition.take() else { return; };
        match transition {
            LibraryFocusTransition::Opening { id, revision, from } => {
                if from.is_focused(window) && self.selected.as_ref().is_some_and(|(current, rev, _)| current == &id && *rev == revision) {
                    if let Some(target) = &self.library_back_focus { target.focus(window, cx); }
                }
            }
            LibraryFocusTransition::Returning { from } => {
                if !from.is_focused(window) || self.selected.is_some() { return; }
                if let Some((id, revision, offset)) = self.library_return.take() {
                    self.library_scroll.set_offset(offset);
                    if let Some(row) = self.library_rows.iter().find(|row| row.id == id && row.revision == Some(revision)) {
                        row.focus.focus(window, cx);
                        row.anchor.scroll_to(window, cx);
                        return;
                    }
                }
                if let Some((input, _)) = &self.search { input.read(cx).focus_handle(cx).focus(window, cx); }
            }
            LibraryFocusTransition::More { from, previous_count } => {
                if !from.is_focused(window) || self.selected.is_some() { return; }
                if let Some(row) = self.library_rows.get(previous_count) {
                    row.focus.focus(window, cx); row.anchor.scroll_to(window, cx);
                } else if self.next.is_none() {
                    if let Some((input, _)) = &self.search { input.read(cx).focus_handle(cx).focus(window, cx); }
                }
            }
        }
    }
    fn panel(&mut self, window:&mut Window, cx: &mut Context<OrdinaryStartupView>) -> Div {
        if !self.transfer_allowed() { self.transfer.revoke(); }
        let opener = self.narration_opener.get_or_insert_with(|| cx.focus_handle());
        if let Some(scope) = self.narration_return.take() {
            if window.is_window_active() && scope.contains_focused(window, cx)
                && self.selected.as_ref().is_some_and(|(_, _, doc)| doc.kind == "video")
            {
                opener.focus(window, cx);
            }
        }
        if let Some(draft) = &self.narration {
            return draft.panel(self, cx);
        }
        self.sync_video_preview_time(window, cx);
        let preview_tick = self.preview_tick();
        if let (Some(panel),Some((_,_,doc)))=(&mut self.objects,&self.selected){
            panel.sync_timeline(doc,preview_tick,window,cx);
        }
        if !self.started {
            self.request(Request::Library(None), cx);
        }
        let browse = self.selected.is_none() && self.jobs.is_none() && self.sources.is_none()
            && self.business.is_none() && self.pending_brief.is_none() && self.templates.is_none()
            && self.versions.is_none() && self.legacy.is_none();
        let heading = div().id("ordinary.saved.work.heading").role(Role::Heading)
            .aria_label("Work library").text_size(if browse { px(32.) } else { px(24.) }).font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.theme().foreground).child("Work library");
        let home = browse && self.new_document.is_none() && !self.error && !self.fenced;
        let mut body = div().w_full().min_w_0().flex().flex_col().gap_4()
            .when(home, |body| body.px_3().pt_2())
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().flex_1().flex_basis(px(180.)).child(heading))
                .when(home, |row| row.child(self.home_actions(cx)))
                .when(!home, |row| row.child(Button::new("startup.work.reload").ghost().icon(WorkIcon::RefreshCw)
                    .label("Refresh")
                    .on_activate(self.busy || self.has_unsaved(), cx.listener(|this, _, _, cx| {
                        let request = if this.work.jobs.is_some() { Request::Jobs } else { Request::Library(None) };
                        this.work.request(request, cx)
                    })))),
        );
        if let Some(message) = &self.notice {
            body = body.child(
                div()
                    .id("ordinary.saved.work.status")
                    .role(Role::Status)
                    .aria_label(message.clone())
                    .child(message.clone()),
            );
        }
        if let Some(panel) = &self.jobs {
            return body.child(panel.render(&self.rows, self.busy || self.fenced, cx));
        }
        if let Some(p)=&mut self.sources{
            let sources=p.render(self.busy||self.fenced,window,cx);
            return body.child(sources).child(self.legacy_send_controls(cx));
        }
        if let Some(g)=&self.business{return body.child(g.render(self.busy||self.fenced,cx));}
        if let Some(p)=&self.pending_brief{return body.child(p.render(self.busy||self.fenced,cx));}
        if let Some(g)=&self.templates{return body.child(g.render(self.busy||self.fenced,cx));}
        if let Some(h)=&self.versions{return body.child(h.render(self.busy||self.fenced,cx));}
        if self.legacy.is_some(){if let Some(active)=&self.active_motion{body=body.child(Button::new("work.legacy.cancel-movie").label("Cancel media export").on_activate(!active.load(std::sync::atomic::Ordering::Acquire),cx.listener(|v,_,_,cx|{v.work.cancel_motion();cx.notify();})));}}
        if let Some(view)=&mut self.legacy {
            if let Some(artifact)=view.artifact.take(){
                self.legacy_data=crate::ordinary_artifact_data::ArtifactData::open(&artifact,window,cx);
            }
            return body.child(view.render(self.busy||self.fenced,cx)).children(self.legacy_data.clone());
        }
        if self.selected.is_none() && (self.new_document.is_some() || !self.error && !self.fenced) {
            if home && self.show_home_tools {
                body = body.child(self.home_tools(cx)).child(self.transfer_controls(cx));
            }
            body = body.child(self.creation_panel(cx));
        }
        if self.busy && self.edit.is_none() {
            body = body.child(div().child("Reading saved Work…"));
        }
        if self.error {
            let message = if self.compatibility {
                "This saved library or document needs the full workspace. Refresh to read the current library again."
            } else {
                "The native reader could not open this saved library or document. Refresh to check its current revision."
            };
            body=body.child(
                div()
                    .id("ordinary.saved.work.unavailable")
                    .role(Role::Status)
                    .aria_label(message)
                    .child(message),
            );
            if self.compatibility {
                body=body.child(Button::new("startup.work.full").label("Open full workspace")
                    .on_activate(self.busy,cx.listener(|this,_,window,cx|this.begin_compatibility(window,cx))));
            }
            return body;
        }
        if let Some((id, revision, doc)) = &self.selected {
            if let Some(page)=&doc.paper{return body.child(self.document_paper_controls(id,*revision,page,cx));}
            let mut controls = div().flex().flex_wrap().items_center().gap_2().child(
                Button::new("startup.work.back")
                    .track_focus(self.library_back_focus.as_ref().unwrap())
                    .label("Back to library")
                    .on_activate(
                        self.busy || self.has_unsaved(),
                        cx.listener(|this, _, w, cx| {
                            if this.work.busy || this.work.has_unsaved() { return; }
                            let focused = this.work.library_back_focus.as_ref().is_some_and(|h| h.is_focused(w));
                            this.work.selected = None;
                            this.work.slide_strip = None;
                            this.work.slide_previews = None;
                            this.work.paper_images = Default::default();
                            this.work.paper_view = Default::default();
                            this.work.objects = None;
                            this.work.canvas_clipboard = None;
                            this.work.visual = None;
                            this.work.conversion = None;
                            this.work.export_range = None;
                            this.work.artboard_form = None;
                            this.work.motion_export = None;
                            this.work.media_sources = None;
                            this.work.image_job = None;
                            this.work.planned_media = None;
                            this.work.versions = None;
                            if let Some(active) = this.work.active_motion.take() {
                                active.store(false, std::sync::atomic::Ordering::Release);
                            }
                            if focused {
                                if let Some(from) = this.work.library_back_focus.clone() {
                                    this.work.library_transition = Some(LibraryFocusTransition::Returning { from });
                                }
                            } else if let Some((_, _, offset)) = this.work.library_return.take() {
                                this.work.library_scroll.set_offset(offset);
                            }
                            cx.notify();
                        }),
                    ),
            );
            for (key, label, target, available) in [
                (
                    "previous",
                    "Previous page",
                    doc.text_page.saturating_sub(1),
                    doc.text_page > 0,
                ),
                ("next", "Next page", doc.text_page + 1, doc.more_text),
            ] {
                if !available {
                    continue;
                }
                let item = id.clone();
                let revision = *revision;
                controls = controls.child(
                    Button::new(SharedString::from(format!("startup.work.{key}")))
                        .label(label)
                        .on_activate(
                            self.busy || self.has_unsaved(),
                            cx.listener(move |this, _, _, cx| {
                                this.work.request(
                                    Request::Document {
                                        item: item.clone(),
                                        revision,
                                        text_page: target,
                                        paragraph_page: 0,
                                    },
                                    cx,
                                )
                            }),
                        ),
                );
            }
            if doc.text_page > 0 || doc.more_text {
                let page = format!("Page {}", doc.text_page + 1);
                controls = controls.child(
                    div()
                        .id("ordinary.saved.work.page")
                        .role(Role::Group)
                        .aria_label(page.clone())
                        .child(page),
                );
            }
            for (redo, key, label, available) in [(false,"work.studio.undo","Undo",doc.can_undo),(true,"work.studio.redo","Redo",doc.can_redo)] {
                controls=controls.child(Button::new(key).label(label).on_activate(self.busy || self.fenced || self.has_unsaved() || !available,
                    cx.listener(move |v,_,_,cx| v.work.studio_history_step(v.saved.inputs.work_package(),redo,cx))));
            }
            controls=controls.child(Button::new("work.versions.open").label("Project versions").on_activate(self.busy||self.fenced||self.has_unsaved(),cx.listener(|v,_,_,cx|v.work.begin_versions(v.saved.inputs.work_package(),cx))));
            controls=controls.child(Button::new("startup.work.duplicate").label("Duplicate project").on_activate(self.busy||self.fenced||self.has_unsaved(),cx.listener(|v,_,_,cx|v.work.duplicate(v.saved.inputs.work_package(),cx))));
            controls=controls.child(Button::new("work.templates.save").label("Save as template").on_activate(self.busy||self.fenced||self.has_unsaved(),cx.listener(|v,_,_,cx|v.work.save_as_template(v.saved.inputs.work_package(),cx))));
            controls=self.conversion_controls(controls,id,*revision,cx);
            controls=self.media_controls(controls,cx);
            controls=self.visual_controls(controls,doc,cx);
            controls=self.presenter_controls(controls,doc,cx);
            let revision_label = format!("Saved revision {revision} · Text preview");
            if doc.kind == "video" {
                controls = self.subtitle_controls(controls, doc.has_captions, cx);
            }
            if matches!(doc.kind.as_str(),"document"|"slides"|"design"|"image"|"motion"|"video"){controls=self.document_export_controls(controls,cx);}
            if doc.kind=="document"{
                let id=id.clone();let revision=*revision;
                controls=controls.child(Button::new("startup.work.document.paper").label("View page text").on_activate(
                    self.busy||self.has_unsaved(),cx.listener(move|this,_,_,cx|this.work.request(Request::Paper{item:id.clone(),revision,index:0},cx))));}
            let body = self.slide_order(body.child(controls).children(self.image_job_controls(cx)).children(self.planned_media_controls(cx)), id, *revision, doc, cx);
            return body
                .child(
                    div()
                        .id("ordinary.saved.work.document")
                        .role(Role::Heading)
                        .aria_label(doc.title.clone())
                        .text_lg()
                        .child(doc.title.clone()),
                )
                .child(
                    div()
                        .id("ordinary.saved.work.revision")
                        .role(Role::Group)
                        .aria_label(revision_label.clone())
                        .text_sm()
                        .child(revision_label),
                )
                .when(!self.canvas_text_open(),|row|row.child(self.edit_panel(cx)))
                .child(
                    div()
                        .id("ordinary.saved.work.body")
                        .role(Role::Group)
                        .aria_label(doc.text.clone())
                        .child(doc.text.clone()),
                );
        }
        if self.new_document.is_none() {
            body = body.child(div().pt_3()
                .id("work.library.recent.heading").role(Role::Heading)
                .text_size(px(19.)).font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().foreground)
                .child(if self.library_options.by_title { "Saved work" } else { "Recent work" }));
        }
        if let Some((input,_))=&self.search {
            let input=input.clone();
            body=body.child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().flex_1().flex_basis(px(240.)).min_w_0()
                    .child(Input::new(&input).aria_label("Search saved Work")))
                .when(!self.query.is_empty(), |row| row.child(Button::new("startup.work.search.clear").ghost()
                    .accessibility_label("Clear Work search").label("Clear")
                    .on_activate(self.query.is_empty(),cx.listener(move|this,_,window,cx|{
                        input.update(cx,|input,cx|input.set_value("",window,cx));
                        this.work.update_query(String::new(),cx);
                    }))))
                .child(self.library_filter_button(cx)));
            if self.show_filters { body = body.child(self.library_controls(cx)); }
        }
        if !self.query_ready && !self.busy {
            body = body.child(div().text_sm().text_color(cx.theme().muted_foreground).child("Searching saved Work..."));
            return body;
        }
        if self.rows.is_empty() && !self.busy {
            let searching = !self.query.is_empty() || self.library_options.kind.is_some();
            let empty = div().id(if searching { "ordinary.saved.work.no-results" } else { "ordinary.saved.work.empty" })
                .role(Role::Status).aria_label(if searching { "No matching Work items." } else { "No saved Work items." })
                .w_full().flex().flex_col().items_center().gap_2().py_8().px_4()
                .child(div().size(px(44.)).rounded_lg().bg(cx.theme().muted)
                    .flex().items_center().justify_center()
                    .child(Icon::new(WorkIcon::FolderOpen).size(px(22.)).text_color(cx.theme().muted_foreground)))
                .child(div().text_base().text_color(cx.theme().foreground)
                    .child(if searching { "No matches" } else { "Your work will appear here" }))
                .when(searching, |row| row.child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child("Try a different name or filter.")));
            body = body.child(empty);
        }
        let mut results = div().flex().flex_col().gap_2();
        for (row, binding) in self.rows.iter().zip(&self.library_rows) {
            let row_focus = binding.focus.clone();
            let anchor = binding.anchor.clone();
            let id = row.id.clone();
            let revision = row.document_revision;
            let source_id=id.clone();
            let source_button=revision.is_none().then(||Button::new(SharedString::from(format!("work.sources.{source_id}"))).label(format!("Sources and request · {}",row.title)).on_activate(self.busy||self.has_unsaved(),cx.listener(move|v,_,_,cx|v.work.request(Request::Sources(source_id.clone()),cx))));
            let title = row.title.clone();
            let kind = row.kind.clone();
            let team = row.team.clone();
            let icon = work_library_icon(&kind);
            let caption = if team.is_empty() { kind.clone() } else { format!("{kind} · {team}") };
            let content = div().w_full().min_w_0().flex().items_center().gap_3()
                .child(div().size(px(36.)).flex_none().rounded_lg().bg(cx.theme().muted)
                    .flex().items_center().justify_center()
                    .child(Icon::new(icon).size(px(20.)).text_color(cx.theme().primary)))
                .child(div().min_w_0().flex_1().flex().flex_col().gap_1()
                    .child(div().text_sm().text_color(cx.theme().foreground).overflow_hidden()
                        .whitespace_nowrap().text_ellipsis().child(title.clone()))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground)
                        .overflow_hidden().whitespace_nowrap().text_ellipsis().child(caption)))
                .child(Icon::new(WorkIcon::ChevronRight).size(px(16.)).flex_none()
                    .text_color(cx.theme().muted_foreground));
            results = results.child(
                div().id(SharedString::from(format!("work.library.anchor.{id}")))
                    .anchor_scroll(Some(anchor))
                    .w_full().rounded(px(14.)).border_1().border_color(cx.theme().border)
                    .flex().items_center().gap_2().pr_2()
                    .child(Button::new(SharedString::from(format!("startup.work.item.{id}")))
                        .track_focus(&row_focus).ghost().flex_1().min_w_0().h(px(60.)).px_3().justify_start()
                        .accessibility_label(title).child(content)
                        .on_activate(self.busy || self.has_unsaved(), cx.listener(move |this, _, w, cx| {
                            if let Some(revision) = revision {
                                if this.work.busy || this.work.has_unsaved() { return; }
                                this.work.library_return = Some((id.clone(), revision, this.work.library_scroll.offset()));
                                this.work.library_transition = row_focus.is_focused(w).then(||
                                    LibraryFocusTransition::Opening { id: id.clone(), revision, from: row_focus.clone() });
                                this.work.request(Request::Document {
                                    item: id.clone(), revision, text_page: 0, paragraph_page: 0,
                                }, cx);
                            } else {
                                this.work.request(Request::Legacy(id.clone()), cx);
                            }
                        })))
                    .children(source_button),
            );
        }
        if !self.rows.is_empty() { body = body.child(results); }
        if let Some(cursor) = self.next.clone() {
            body = body.child(
                Button::new("startup.work.more")
                    .track_focus(self.library_more_focus.as_ref().unwrap())
                    .label("More Work items")
                    .on_activate(
                        self.busy || self.has_unsaved(),
                        cx.listener(move |this, _, w, cx| {
                            if this.work.query_ready && this.work.next.as_ref() == Some(&cursor) {
                                if let Some(from) = this.work.library_more_focus.clone().filter(|h| h.is_focused(w)) {
                                    this.work.library_transition = Some(LibraryFocusTransition::More { from, previous_count: this.work.rows.len().min(450) });
                                }
                                this.work.request(Request::Library(Some(cursor.clone())), cx)
                            }
                        }),
                    ),
            );
        }
        body
    }
}
fn work_library_icon(kind: &str) -> WorkIcon {
    match kind {
        "document" => WorkIcon::FileText,
        "slides" => WorkIcon::Presentation,
        "design" => WorkIcon::Palette,
        "image" => WorkIcon::Image,
        "video" => WorkIcon::Video,
        "motion" => WorkIcon::Film,
        "dashboard" => WorkIcon::LayoutDashboard,
        _ => WorkIcon::File,
    }
}
// Wait only on the background executor. A deadline bounds mutex contention;
// it cannot interrupt an OS operation already holding the mutex.
fn work_lock_before<T>(lock: &std::sync::Mutex<T>, deadline: Instant) -> Option<std::sync::MutexGuard<'_, T>> {
    loop {
        let now = Instant::now();
        if now >= deadline { return None; }
        match lock.try_lock() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return None,
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep((deadline - now).min(std::time::Duration::from_millis(10)));
            }
        }
    }
}

#[cfg(test)]
mod work_lock_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn work_lock_refuses_expired_or_contended_deadline() {
        let lock = std::sync::Mutex::new(7);
        assert!(work_lock_before(&lock, Instant::now()).is_none());
        let held = lock.lock().unwrap();
        assert!(work_lock_before(&lock, Instant::now() + std::time::Duration::from_millis(1)).is_none());
        drop(held);
        assert_eq!(*work_lock_before(&lock, Instant::now() + std::time::Duration::from_secs(1)).unwrap(), 7);
    }
}
