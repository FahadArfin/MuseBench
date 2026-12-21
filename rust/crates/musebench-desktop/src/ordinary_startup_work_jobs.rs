use super::*;
use musebench_core::work::saved_library::jobs::{HistoricalExport, JobCheck, SavedJob};
use musebench_platform::ordinary_profile::WorkSaveError;
use std::sync::atomic::{AtomicBool, Ordering};

const PAGE: usize = 20;

pub(super) struct Panel {
    rows: Vec<SavedJob>,
    review: bool,
    offset: usize,
    observation: Option<Observation>,
    page: Arc<()>,
    historical: Option<HistoricalReview>,
}

struct HistoricalReview {
    source: Arc<HistoricalExport>,
    active: Arc<AtomicBool>,
}

impl Drop for HistoricalReview {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
    }
}

fn export_revision(job: &SavedJob, library: &[WorkLibraryItem]) -> Option<(u64, u64)> {
    let revision = job.revision?;
    let item = library.iter().find(|item| item.id == job.item)?;
    let head = item.document_revision?;
    (job.can_prepare_export() && revision <= head && supported(&item.kind, &job.format))
        .then_some((revision, head))
}

fn matches_review(job: &SavedJob, library: &[WorkLibraryItem], source: &HistoricalExport) -> bool {
    job.id == source.id && job.catalog == source.catalog && job.item == source.item
        && job.title == source.title
        && export_revision(job, library) == Some((source.revision, source.head))
        && library.iter().any(|row| row.id == source.item && source.format.supports(&row.kind))
        && (source.format.extension().eq_ignore_ascii_case(&job.format)
            || source.format.extension() == "jpeg" && job.format == "JPG")
}

use musebench_core::work::document_print::source::Format as OutputFormat;
struct Observation {
    copy: Option<OutputFormat>,
    lifetime: Arc<()>,
    job: String,
    message: String,
    image: Option<Entity<Arc<RenderImage>>>,
}

fn supported(kind:&str,format:&str)->bool{
    matches!((kind,format),
        ("document","DOCX"|"PDF") | ("slides","PPTX"|"PDF")
        | ("image"|"design","PNG"|"JPG"|"JPEG"|"WEBP"|"PDF")
        | ("motion","GIF"|"MP4") | ("video","MP4"))
}

impl WorkBrowse {
    fn locate_job_source(&mut self, page:Arc<()>, id:String, catalog:[u8;32], cx:&mut Context<OrdinaryStartupView>){
        if self.busy || self.fenced || self.has_unsaved() || self.selected.is_some(){return}
        let Some(panel)=&self.jobs else{return};
        if panel.historical.is_some() || !Arc::ptr_eq(&page,&panel.page)
            || !panel.visible().any(|r|r.id==id && r.catalog==catalog && r.source_matches){return}
        self.busy=true;
        self.notice=Some("Locating the saved source…".into());
        let generation=self.generation;
        let owner=self.owner.clone();
        let task=cx.background_executor().spawn(async move{
            let mut held = owner.try_lock().map_err(|_| ())?;
            Ok::<_, ()>(held.as_mut().and_then(|library| library.locate_job_source(&id,catalog).ok()))
        });
        cx.spawn(async move|this,cx|{
            let result=task.await;
            let _=this.update(cx,|view,cx|{
                let work=&mut view.work;
                if work.generation!=generation{return}
                work.busy=false;
                cx.notify();
                if view.closing || !matches!(view.section, crate::ordinary_startup_view::Section::Work)
                    || work.fenced || work.has_unsaved() || work.selected.is_some() { return; }
                let Some(panel)=&mut work.jobs else{return};
                if !Arc::ptr_eq(&page,&panel.page){return}
                if result.is_err() {
                    work.notice=Some("Work is busy. Try locating the source again.".into());
                    return;
                }
                if let Some(found)=result.ok().flatten() {
                    work.search_timer=None;
                    work.search=None;
                    work.query.clear();
                    work.query_ready=true;
                    work.rows=found.items;
                    work.next=found.next_cursor;
                    panel.page=Arc::new(());
                    panel.observation=None;
                    work.notice=Some("Source located. Review the revision before continuing.".into());
                }else{
                    work.notice=Some("No verified library item matches this job. Refresh the library and check for a moved or removed source.".into());
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn historical_is_current(&self, source: &Arc<HistoricalExport>) -> bool {
        let Some(panel) = &self.jobs else { return false };
        self.selected.is_none() && !self.has_unsaved() && !self.fenced
            && panel.historical.as_ref().is_some_and(|review|
                Arc::ptr_eq(&review.source, source) && review.active.load(Ordering::Acquire))
            && panel.visible().any(|job| matches_review(job, &self.rows, source))
    }

    pub(super) fn finish_historical_export(&mut self, source: &Arc<HistoricalExport>) {
        if let Some(panel) = &mut self.jobs {
            if panel.historical.as_ref().is_some_and(|r| Arc::ptr_eq(&r.source, source)) {
                panel.historical = None;
                panel.page = Arc::new(());
            }
        }
    }

    fn review_historical_export(
        &mut self, page: Arc<()>, id: String, catalog: [u8; 32], cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() || self.selected.is_some() { return; }
        let Some(panel) = &self.jobs else { return };
        if panel.historical.is_some() || !Arc::ptr_eq(&page, &panel.page)
            || !panel.visible().any(|row| row.id == id && row.catalog == catalog
                && export_revision(row, &self.rows).is_some()) { return; }
        let generation = self.generation;
        let owner = self.owner.clone();
        self.busy = true;
        self.notice = Some("Checking the original job and saved document revision…".into());
        cx.notify();
        let requested = id.clone();
        let task = cx.background_executor().spawn(async move {
            let held = owner.try_lock().map_err(|_| WorkSaveError::Rejected)?;
            let library = held.as_ref().ok_or(WorkSaveError::Rejected)?;
            library.review_historical_job(&requested, catalog)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                let work = &mut view.work;
                if work.generation != generation { return; }
                work.busy = false;
                cx.notify();
                if matches!(result, Err(WorkSaveError::Unknown)) {
                    work.fenced = true;
                    work.notice = Some("A previous library write could not be confirmed. Reopen the workspace to inspect it before continuing.".into());
                    return;
                }
                if view.closing || !matches!(view.section, crate::ordinary_startup_view::Section::Work)
                    || work.selected.is_some() || work.fenced || work.has_unsaved() { return; }
                let Some(panel) = &mut work.jobs else { return };
                if !Arc::ptr_eq(&page, &panel.page) || panel.historical.is_some() { return; }
                let Some(source) = result.ok().filter(|source| {
                    source.id == id && source.catalog == catalog
                        && panel.visible().any(|row| matches_review(row, &work.rows, source))
                }) else {
                    work.notice = Some("Could not verify the saved revision or its export settings. Refresh the library and check the job again.".into());
                    return;
                };
                panel.observation = None;
                panel.page = Arc::new(());
                panel.historical = Some(HistoricalReview {
                    source: Arc::new(source), active: Arc::new(AtomicBool::new(true)),
                });
                work.notice = None;
            });
        }).detach();
    }

    fn prepare_job_export(&mut self, page:Arc<()>, job:String, catalog:[u8;32], window:&mut Window, cx:&mut Context<OrdinaryStartupView>){
        if self.busy || self.fenced || self.has_unsaved() || self.selected.is_some(){return;}
        let Some(panel)=&self.jobs else{return};
        if !panel.can_prepare(&page, &job, catalog, &self.rows) { return; }
        let owner=self.owner.clone();
        let generation=self.generation;
        self.busy=true;
        const CHECKING: &str = "Checking the job and saved revision…";
        self.notice=Some(CHECKING.into());
        cx.notify();
        let requested = job.clone();
        let task=cx.background_executor().spawn(async move{
            let mut held=owner.try_lock().ok()?;
            let library=held.as_mut()?;
            let (record,doc)=library.prepare_saved_job_export(&requested,catalog).ok()?;
            let revision=record.revision?;
            if !supported(&doc.kind,&record.format){return None}
            Some((record,revision,doc))
        });
        cx.spawn_in(window,async move|this,cx|{
            let result=task.await;
            let _=this.update_in(cx,|view,w,cx|{
                let work=&mut view.work;
                if work.generation!=generation{return}
                work.busy=false;
                if work.notice.as_deref() == Some(CHECKING) { work.notice = None; }
                cx.notify();
                if view.closing || !matches!(view.section, crate::ordinary_startup_view::Section::Work)
                    || work.fenced || work.has_unsaved() || work.selected.is_some()
                    || !work.jobs.as_ref().is_some_and(|p| p.can_prepare(&page, &job, catalog, &work.rows))
                { return; }
                let Some((record,revision,doc))=result else{
                    work.notice=Some("The job or saved revision could not be verified. Refresh the library.".into());
                    return
                };
                if record.id != job || record.catalog != catalog { return; }
                work.jobs=None;
                work.objects=None;
                work.canvas_clipboard=None;
                work.artboard_form=matches!(doc.kind.as_str(),"design"|"image"|"slides").then(||
                    exporting::form::ArtboardForm::open(doc.controls.boards.as_ref(),w,cx));
                work.motion_export=if doc.kind=="video"{
                    Some(exporting::motion::MotionForm::timeline(doc.controls.timebase,doc.controls.video_extent_ticks(),w,cx))
                }else if doc.kind=="motion"{Some(Default::default())}else{None};
                work.export_range=Some(cx.new(|cx|InputState::new(w,cx).placeholder("All pages").validate(|s,_|s.len()<=20000)));
                work.notice=Some(format!("Review {} export · revision {revision}. Choose settings and a new destination. The original job and its output are unchanged.",record.format));
                work.selected=Some((record.item,revision,doc));
            });
        }).detach();
    }

    pub(super) fn output_is_current(&self, id:&str, catalog:[u8;32], format:OutputFormat, token:&std::sync::Weak<()>) -> bool {
        self.jobs.as_ref().is_some_and(|panel| panel.historical.is_none()
            && panel.visible().any(|job| job.id == id && job.catalog == catalog)
            && panel.observation.as_ref().is_some_and(|review| review.job == id
                && review.copy == Some(format) && token.ptr_eq(&Arc::downgrade(&review.lifetime))))
    }

    fn check_saved_job(&mut self, page: Arc<()>, job: String, catalog: [u8; 32], check: JobCheck, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.fenced || self.has_unsaved() || self.selected.is_some() { return; }
        let Some(panel) = &mut self.jobs else { return; };
        if panel.current_job(&page, &job, catalog).is_none() { return; }
        let lifetime = Arc::new(());
        panel.observation = Some(Observation {
            copy: None, lifetime: lifetime.clone(), job: job.clone(), message: "Checking saved evidence…".into(), image: None,
        });
        self.busy = true;
        let generation = self.generation;
        let owner = self.owner.clone();
        let renderer = cx.svg_renderer();
        let pending = surface_preview::VisualJob::from_counter(self.visual_jobs.clone());
        let requested = job.clone();
        let task = cx.background_executor().spawn(async move {
            let _pending = pending;
            let result = {
                let slot = owner.try_lock().map_err(|_| ProfileError::IdentityChanged)?;
                slot.as_ref().ok_or(ProfileError::InvalidRequest)?.inspect_saved_job(&requested, catalog, check)?
            };
            let image = result.preview_png.and_then(|png| {
                Image::from_bytes(ImageFormat::Png, png).to_image_data(renderer).ok()
            });
            Ok::<_, ProfileError>((result.message, image, result.copy_format))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                if view.work.generation != generation { return; }
                view.work.busy = false;
                cx.notify();
                let Some(panel) = &mut view.work.jobs else { return };
                if !panel.owns_check(&page, &job, catalog, &lifetime) { return; }
                if view.closing || !matches!(view.section, crate::ordinary_startup_view::Section::Work)
                    || view.work.fenced || view.work.selected.is_some()
                {
                    panel.observation = None;
                    return;
                }
                if let Some(review) = panel.observation.as_mut() {
                    match result {
                        Ok((message, image, copy)) => {
                            review.copy = copy;
                            review.message = message;
                            review.image = image.map(|image| cx.new(|cx: &mut Context<Arc<RenderImage>>| {
                                cx.on_release(|image, cx| cx.drop_image(image.clone(), None)).detach();
                                image
                            }));
                        }
                        Err(_) => review.message = match check {
                            JobCheck::PrivateStage => "The private stage could not be verified. It may have been cleared. Refresh to check the saved record.",
                            JobCheck::ManagedArtifact => "The managed output could not be verified. Refresh to check the saved record.",
                        }.into(),
                    }
                }
            });
        }).detach();
        cx.notify();
    }
}

impl Panel {
    pub(super) fn new(rows: Vec<SavedJob>) -> Self {
        Self { rows, review: false, offset: 0, observation: None, page: Arc::new(()), historical: None }
    }

    fn visible(&self) -> impl Iterator<Item = &SavedJob> {
        self.rows.iter().filter(move |r| !self.review || r.needs_review()).skip(self.offset).take(PAGE)
    }

    // The same record can reappear after refresh, paging or a filter round trip.
    // Neither the job ID nor the catalog hash identifies the initiating panel.
    fn current_job(&self, page: &Arc<()>, id: &str, catalog: [u8; 32]) -> Option<&SavedJob> {
        if self.historical.is_some() || !Arc::ptr_eq(page, &self.page) { return None; }
        self.visible().find(|row| row.id == id && row.catalog == catalog)
    }

    fn can_prepare(&self, page: &Arc<()>, id: &str, catalog: [u8; 32], library: &[WorkLibraryItem]) -> bool {
        self.current_job(page, id, catalog)
            .and_then(|job| export_revision(job, library))
            .is_some_and(|(revision, head)| revision == head)
    }

    fn owns_check(&self, page: &Arc<()>, id: &str, catalog: [u8; 32], lifetime: &Arc<()>) -> bool {
        self.current_job(page, id, catalog).is_some()
            && self.observation.as_ref().is_some_and(|o| o.job == id && Arc::ptr_eq(&o.lifetime, lifetime))
    }

    pub(super) fn render(
        &self,
        library: &[WorkLibraryItem],
        disabled: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        if let Some(review) = &self.historical {
            let source = &review.source;
            let current = self.visible().any(|row| matches_review(row, library, source));
            let save = source.clone();
            let active = review.active.clone();
            let cancel = source.clone();
            let stopping = !review.active.load(Ordering::Acquire);
            return div().flex().flex_col().gap_3()
                .child(div().id("work.jobs.history.heading").role(Role::Heading)
                    .aria_label("Review saved export settings").child("Review saved export settings"))
                .child(source.title.clone())
                .child(format!("Source revision {} · Current revision {}", source.revision, source.head))
                .child(format!("{} · .{} · Job {}", source.format.name(), source.format.extension(), source.id))
                .child(source.summary.clone())
                .child("Choose a new file in Save As. The current document, original job and previous output stay unchanged.")
                .when(!current, |panel| panel.child("The source changed. Cancel this review and refresh the library."))
                .child(div().flex().flex_wrap().gap_2()
                    .child(Button::new("work.jobs.history.cancel")
                        .label(if stopping { "Canceling export…" } else if disabled { "Cancel export" } else { "Cancel" })
                        .on_activate(stopping, cx.listener(move |view, _, _, cx| {
                            let work = &mut view.work;
                            if !work.jobs.as_ref().and_then(|p| p.historical.as_ref())
                                .is_some_and(|r| Arc::ptr_eq(&r.source, &cancel)) { return; }
                            if work.busy {
                                if let Some(review) = work.jobs.as_ref().and_then(|p| p.historical.as_ref()) {
                                    review.active.store(false, Ordering::Release);
                                }
                                work.notice = Some("Canceling the export…".into());
                            } else {
                                work.finish_historical_export(&cancel);
                                work.notice = None;
                            }
                            cx.notify();
                        })))
                    .child(Button::new("work.jobs.history.save").label("Save revision as…")
                        .on_activate(disabled || !current || stopping, cx.listener(move |view, _, window, cx| {
                            view.save_historical_job(save.clone(), active.clone(), window, cx);
                        }))));
        }
        let attention = self.rows.iter().filter(|r| r.needs_review()).count();
        let count = if self.review { attention } else { self.rows.len() };
        let mut controls = div().flex().flex_wrap().gap_2().items_center()
            .child(Button::new("work.jobs.back").label("Back to library")
                .on_activate(disabled, cx.listener(|view, _, _, cx| {
                    view.work.request(Request::Library(None), cx)
                })))
            .child(Button::new("work.jobs.filter")
                .label(if self.review { "Show all jobs" } else { "Needs review" })
                .on_activate(disabled, cx.listener(|view, _, _, cx| {
                    if let Some(panel) = &mut view.work.jobs {
                        if panel.historical.is_some() { return; }
                        panel.page = Arc::new(());
                        panel.review = !panel.review;
                        panel.observation = None;
                        panel.offset = 0;
                        cx.notify();
                    }
                })))
            .child(format!("{} saved · {attention} need review", self.rows.len()));
        if count > PAGE {
            controls = controls.child(format!("{}–{} of {count}", self.offset + 1, count.min(self.offset + PAGE)));
            for (key, label, to) in [
                ("work.jobs.previous", "Previous", self.offset.saturating_sub(PAGE)),
                ("work.jobs.next", "Next", self.offset + PAGE),
            ] {
                controls = controls.child(Button::new(key).label(label)
                    .on_activate(disabled || to == self.offset || to >= count, cx.listener(move |view, _, _, cx| {
                        if let Some(panel) = &mut view.work.jobs {
                            if panel.historical.is_some() { return; }
                            panel.page = Arc::new(());
                            panel.offset = to;
                            panel.observation = None;
                            cx.notify();
                        }
                    })));
            }
        }
        let mut body = div().flex().flex_col().gap_3()
            .child(div().id("work.jobs.title").role(Role::Heading).aria_label("Saved jobs").child("Saved jobs"))
            .child("Studio and render history. Checks read managed files up to 32 MiB and leave job status unchanged.")
            .child(controls);
        if count == 0 {
            return body.child(if self.review { "No jobs need review." } else { "No studio or render jobs were saved." });
        }
        for job in self.visible() {
            let revision = job.revision.map_or_else(|| "Revision unavailable".into(), |n| format!("Revision {n}"));
            let status = match job.state.as_str() {
                "queued" | "running" | "cancelling" => format!("Last saved as {} · Completion unconfirmed", job.state),
                _ => job.state.clone(),
            };
            let mut row = div().flex().flex_col().gap_1()
                .child(format!("{} · {} · {status}", job.title, job.format))
                .child(format!("{revision} · {} · {}", job.when.as_deref().unwrap_or("Date unavailable"),
                    if job.render_session { "Render session" } else if job.remote { "Remote" } else { "Local" }))
                .child(format!("Job {}", job.id));
            if let Some(reason) = job.reason {
                row = row.child(reason);
            }
            if job.persistence_error {
                row = row.child("The last status change could not be confirmed.");
            }
            if job.uncertain {
                row = row.child(if job.render_session || job.has_stage {
                    "Render outcome unknown. Check for existing output before exporting again."
                } else if job.remote {
                    "Outcome unknown. Check the provider before starting another job."
                } else {
                    "Outcome unknown. Check for an existing output before exporting again."
                });
            }
            if let Some(summary)=&job.receipt_summary {
                row=row.child(format!("Saved receipt · {summary}"));
            }
            if let Some(hash) = &job.recorded_hash {
                row = row.child(format!("Recorded SHA-256 · {hash}"));
            }
            let eligible = job.source_matches && matches!(job.format.as_str(),
                "PNG" | "JPG" | "JPEG" | "WEBP" | "PDF" | "PPTX" | "DOCX" | "MP4" | "GIF");
            let completed = !job.uncertain && job.recorded_hash.is_some()
                && job.recorded_bytes.is_some_and(|n| n <= 32 * 1024 * 1024);
            for (key, label, check, show) in [
                ("stage", "Check private output", JobCheck::PrivateStage, job.has_stage),
                ("artifact", "Review managed output", JobCheck::ManagedArtifact, completed),
            ] {
                if eligible && show {
                    let job_id = job.id.clone();
                    let catalog = job.catalog;
                    let page = self.page.clone();
                    row = row.child(Button::new(SharedString::from(format!("work.jobs.{key}.{job_id}")))
                        .label(label)
                        .on_activate(disabled, cx.listener(move |view, _, _, cx| {
                            if !view.closing && matches!(view.section, crate::ordinary_startup_view::Section::Work) {
                                view.work.check_saved_job(page.clone(), job_id.clone(), catalog, check, cx);
                            }
                        })));
                }
            }
            if let Some(review) = self.observation.as_ref().filter(|obs| obs.job == job.id) {
                row = row.child(div().id("work.jobs.observation").role(Role::Status)
                    .aria_label(review.message.clone()).child(review.message.clone()));
                if let Some(format) = review.copy {
                    let token = Arc::downgrade(&review.lifetime);
                    let id = job.id.clone();
                    let catalog = job.catalog;
                    row = row.child(Button::new(SharedString::from(format!("work.jobs.copy.{id}")))
                        .label(format!("Save a copy of the verified {}", format.name()))
                        .on_activate(disabled, cx.listener(move |view, _, window, cx| {
                            view.save_verified_output(id.clone(), catalog, format, token.clone(), window, cx);
                        })));
                }
                if let Some(image) = &review.image {
                    row = row.child(img(image.read(cx).clone()).object_fit(ObjectFit::Contain)
                        .w_full().max_w(px(960.)).h(px(360.)));
                }
            }
            // Review only an already issued, matching library revision. The
            // normal document reader rechecks the manifest, head and bytes.
            let source = job.revision.filter(|_| job.source_matches).and_then(|rev| {
                library.iter().find(|r| r.id == job.item && r.document_revision == Some(rev))
                    .map(|r| (r, rev))
            });
            if let Some((source, revision)) = source {
                if job.can_prepare_export() && supported(&source.kind,&job.format){
                    let job_id=job.id.clone();
                    let catalog=job.catalog;
                    let page=self.page.clone();
                    let retry_page=page.clone();
                    let copy_id=job_id.clone();
                    row=row.child(Button::new(SharedString::from(format!("work.jobs.history.{copy_id}")))
                        .label(format!("Review saved {} settings",job.format))
                        .on_activate(disabled,cx.listener(move|view,_,_,cx|{
                            if !view.closing && matches!(view.section,crate::ordinary_startup_view::Section::Work){
                                view.work.review_historical_export(page.clone(),copy_id.clone(),catalog,cx);
                            }
                        })))
                        .child("Or reopen this revision with fresh export settings. You choose where to save it.")
                        .child(Button::new(SharedString::from(format!("work.jobs.retry.{job_id}")))
                            .label(format!("Prepare {} again · revision {revision}",job.format))
                            .on_activate(disabled,cx.listener(move|view,_,w,cx|{
                                if !view.closing && matches!(view.section, crate::ordinary_startup_view::Section::Work) {
                                    view.work.prepare_job_export(retry_page.clone(),job_id.clone(),catalog,w,cx);
                                }
                            })));
                }
                let item = source.id.clone();
                let title: String = source.title.chars().take(80).collect();
                let page = self.page.clone();
                let job_id = job.id.clone();
                let catalog = job.catalog;
                row = row.child(Button::new(SharedString::from(format!("work.jobs.source.{}", job.id)))
                    .label(format!("Review source revision · {title}"))
                    .on_activate(disabled, cx.listener(move |view, _, _, cx| {
                        if view.closing || !matches!(view.section, crate::ordinary_startup_view::Section::Work)
                            || view.work.selected.is_some()
                            || !view.work.jobs.as_ref().and_then(|panel| panel.current_job(&page, &job_id, catalog))
                                .is_some_and(|row| row.source_matches && row.item == item && row.revision == Some(revision))
                            || !view.work.rows.iter().any(|row| row.id == item && row.document_revision == Some(revision))
                        { return; }
                        view.work.request(Request::Document {
                            item: item.clone(), revision, text_page: 0, paragraph_page: 0,
                        }, cx);
                    })));
            } else if let Some((revision, head)) = export_revision(job, library) {
                let page = self.page.clone();
                let id = job.id.clone();
                let catalog = job.catalog;
                row = row.child(format!("This job used revision {revision}. The library now has revision {head}."))
                    .child(Button::new(SharedString::from(format!("work.jobs.history.{id}")))
                        .label(format!("Review {} export from revision {revision}", job.format))
                        .on_activate(disabled, cx.listener(move |view, _, _, cx| {
                            if !view.closing && matches!(view.section, crate::ordinary_startup_view::Section::Work) {
                                view.work.review_historical_export(page.clone(), id.clone(), catalog, cx);
                            }
                        })));
            } else if job.source_matches && !library.iter().any(|r|r.id==job.item) {
                let page=self.page.clone();
                let id=job.id.clone();
                let catalog=job.catalog;
                row=row.child("Search all saved Work items for this job. Finding it clears the library search and loads its page.")
                    .child(Button::new(SharedString::from(format!("work.jobs.locate.{id}")))
                        .label("Locate source in library")
                        .on_activate(disabled,cx.listener(move |view,_,_,cx|{
                            view.work.locate_job_source(page.clone(),id.clone(),catalog,cx);
                        })));
            } else if job.needs_review() {
                row = row.child("No matching source revision in the current library results.");
            }
            body = body.child(row);
        }
        body
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    const JOB: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    const CATALOG: [u8; 32] = [7; 32];

    fn panel(state: &str) -> Panel {
        let record = serde_json::json!({
            "id": JOB, "itemId": "item", "revision": 4, "state": state,
            "kind": "export", "format": "pdf", "remote": false,
            "document": {"id": "item", "revision": 4, "kind": "document", "title": "Notes"}
        });
        let mut job = SavedJob::project(&format!("{JOB}.json"), &serde_json::to_vec(&record).unwrap()).unwrap();
        job.catalog = CATALOG;
        Panel::new(vec![job])
    }

    #[::core::prelude::v1::test]
    fn interrupted_export_recovery_requires_current_page_catalog_and_head() {
        let mut library = [WorkLibraryItem {
            id: "item".into(), project_id: "project".into(), title: "Notes".into(),
            kind: "document".into(), team: String::new(), demo: false,
            created_at: String::new(), updated_at: String::new(), document_revision: Some(4),
        }];
        let mut jobs = panel("interrupted");
        let page = jobs.page.clone();
        assert!(jobs.can_prepare(&page, JOB, CATALOG, &library));
        assert!(!jobs.can_prepare(&page, JOB, [8; 32], &library));
        for state in ["queued", "running", "cancelling"] {
            let unresolved = panel(state);
            assert!(!unresolved.can_prepare(&unresolved.page, JOB, CATALOG, &library));
        }
        jobs.page = Arc::new(());
        assert!(!jobs.can_prepare(&page, JOB, CATALOG, &library));
        library[0].document_revision = Some(5);
        assert!(!jobs.can_prepare(&jobs.page, JOB, CATALOG, &library));
        assert_eq!(export_revision(&jobs.rows[0], &library), Some((4, 5)));
    }

    #[::core::prelude::v1::test]
    fn saved_job_output_check_cannot_replace_a_newer_check_of_the_same_job() {
        let mut jobs = panel("interrupted");
        let first = Arc::new(());
        let second = Arc::new(());
        jobs.observation = Some(Observation {
            lifetime: second.clone(), job: JOB.into(), copy: None, message: String::new(), image: None,
        });
        let page = jobs.page.clone();
        assert!(!jobs.owns_check(&page, JOB, CATALOG, &first));
        assert!(jobs.owns_check(&page, JOB, CATALOG, &second));
        jobs.page = Arc::new(());
        assert!(!jobs.owns_check(&page, JOB, CATALOG, &second));
    }
}
