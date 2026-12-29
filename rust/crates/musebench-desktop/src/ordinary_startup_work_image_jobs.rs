use super::*;
use gpui_kit::component::{ActiveTheme, Disableable};
use gpui_kit::component::input::{Textarea, TextareaState};
use musebench_platform::ordinary_profile::{image_prompt_error as prompt_error, WorkImageJobSummary, WorkImageReview, WorkImageResult, WorkImageRecovery, WorkImageOutcome, WorkSaveError};
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "ordinary_startup_work_image_draft.rs"] mod drafts;

const SIZES: [&str; 5] = ["1024x1024", "1536x1024", "1024x1536", "1792x1024", "1024x1792"];

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Reference {
    pub(super) id: String,
    pub(super) hash: String,
    pub(super) name: String,
    pub(super) bytes: u64,
}

struct ReferencePicker {
    rows: Vec<Reference>,
    preview: Option<(usize, Arc<Image>)>,
}

impl ReferencePicker {
    fn selected(&self) -> Option<&Reference> {
        let (index, _) = self.preview.as_ref()?;
        self.rows.get(*index)
    }

    fn confirms(&self, verified: &Reference) -> bool {
        Self::confirms_row(&self.rows, self.preview.as_ref().map(|(index, _)| *index), verified)
    }

    fn confirms_row(rows: &[Reference], index: Option<usize>, verified: &Reference) -> bool {
        index.and_then(|index| rows.get(index)).is_some_and(|selected| selected == verified)
    }
}

type JournalMatcher = Box<dyn Fn(&WorkImageJobSummary) -> bool + Send + Sync>;

pub(super) struct Panel {
    item: String,
    revision: u64,
    prompt: Entity<TextareaState>,
    _change: Subscription,
    size: &'static str,
    reference: Option<Reference>,
    picker: Option<ReferencePicker>,
    token: Arc<()>,
    live: Arc<AtomicBool>,
    review: Option<(WorkImageReview, String)>,
    review_focus: FocusHandle,
    review_scroll: ScrollHandle,
    prompt_focus: FocusHandle,
    cancel_focus: FocusHandle,
    result: Option<(Arc<WorkImageResult>, Arc<Image>)>,
    local_save: Option<Box<WorkImageRecovery>>,
    sent: bool,
    sent_request: Option<JournalMatcher>,
    restored_request: Option<WorkImageJobSummary>,
    prompt_dirty: bool,
    prompt_digest: [u8; 32],
    recovery: drafts::State,
    confirmed_saved: bool,
    discard_review: bool,
    journal: JournalCheck,
    message: Option<String>,
}

impl Drop for Panel {
    fn drop(&mut self) { self.live.store(false, Ordering::Release); }
}

impl Panel {
    fn matches(&self, work: &WorkBrowse) -> bool {
        work.selected.as_ref().is_some_and(|(id, revision, doc)|
            id == &self.item && *revision == self.revision && matches!(doc.kind.as_str(), "image" | "design"))
    }

    fn has_local_draft(&self) -> bool {
        !self.confirmed_saved && (self.prompt_dirty || self.reference.is_some()
            || self.size != SIZES[0] || self.review.is_some())
    }

    pub(super) fn has_unsent_draft(&self) -> bool {
        self.local_save.is_some() || self.has_local_draft() && self.recovery.saved.as_ref() != Some(
            &drafts::Fingerprint::new(self.prompt_digest, self.size, self.reference.as_ref()))
    }

    fn revise(&mut self) {
        self.review = None;
        self.token = Arc::new(());
    }
}

fn allowed(v: &OrdinaryStartupView, w: &Window) -> bool {
    v.section == super::super::Section::Work && !v.opening && !v.closing
        && !v.busy() && !v.work.busy && !v.work.fenced && !v.work.has_unsaved_except_image()
        && Arc::ptr_eq(&v.work.profile, &v.saved.profile)
        && w.is_visible() && w.is_window_active()
        && !crate::ordinary_startup_view::native_composition()
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn studio_image_target(&self)->Option<(String,u64)>{
        let (id,revision,doc)=self.work.selected.as_ref()?;
        if self.work.image_job.is_some()||self.work.has_unsaved()||!matches!(doc.kind.as_str(),"image"|"design"){return None;}
        Some((id.clone(),*revision))
    }
    pub(in crate::ordinary_startup_view) fn studio_review_image(&mut self,expected:&(String,u64),text:String,w:&mut Window,cx:&mut Context<Self>){
        if self.studio_image_target().as_ref()!=Some(expected)||!allowed(self,w)||text.trim().is_empty(){return;}
        self.open_work_image_job(None,w,cx);
        if let Some(panel)=self.work.image_job.as_mut(){
            panel.prompt.update(cx,|f,cx|f.set_value(text,w,cx));
            let actual=panel.prompt.read(cx).value();
            panel.prompt_dirty=!actual.is_empty();
            panel.prompt_digest=drafts::Fingerprint::prompt(actual.as_ref());
            self.studio.open=false;cx.notify();
        }
    }
    pub(super) fn open_work_image_job(
        &mut self, reference: Option<Reference>, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !allowed(self, w) { return; }
        let Some((id, revision, doc)) = &self.work.selected else { return };
        if !matches!(doc.kind.as_str(), "image" | "design") { return; }
        let (item, revision) = (id.clone(), *revision);
        if self.work.image_job.as_ref().is_some_and(|panel| panel.matches(&self.work)) {
            if let Some(panel) = self.work.image_job.as_mut() {
                if reference.is_some() && !panel.discard_review && !panel.recovery.reviewing {
                    if panel.sent {
                        panel.message = Some("Review or recover the current image result before starting another image job.".into());
                    } else {
                        panel.reference = reference;
                        panel.revise();
                    }
                }
            }
            cx.notify();
            return;
        }
        let prompt = cx.new(|cx| TextareaState::new(w, cx)
            .auto_grow(3, 6).placeholder("Describe the image you want to generate or edit"));
        let change = cx.subscribe_in(&prompt, w, |v, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(panel) = &mut v.work.image_job {
                    if panel.prompt == *input && !v.work.busy && !panel.sent {
                        let value = input.read(cx).value();
                        panel.prompt_dirty = !value.is_empty();
                        panel.prompt_digest = drafts::Fingerprint::prompt(value.as_ref());
                        panel.revise();
                    }
                }
                cx.notify();
            }
        });
        self.app_control.suspend_document_frame();
        self.work.image_job = Some(Panel {
            item, revision, prompt, _change: change, size: SIZES[0], reference, picker: None,
            token: Arc::new(()), live: Arc::new(AtomicBool::new(true)),
            review: None, review_focus: cx.focus_handle(), cancel_focus: cx.focus_handle(), review_scroll: ScrollHandle::new(), prompt_focus: cx.focus_handle(),
            result: None, local_save: None, sent: false, sent_request: None, restored_request: None, prompt_dirty: false,
            prompt_digest: drafts::Fingerprint::prompt(""), recovery: Default::default(),
            confirmed_saved: false, discard_review: false, journal: JournalCheck::default(), message: None,
        });
        // Inspect the bounded local journal before allowing a new review. This
        // never contacts the provider or retries an earlier request.
        let token = self.work.image_job.as_ref().unwrap().token.clone();
        perform(self, &token, Step::Inspect, w, cx);
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum Step { RestoreRejected, Browse, Preview(usize), UseReference, CancelBrowse, Review, Send, SaveLocal, Inspect, Retry, Recover, RecoverSelected(usize), Insert }

// Reading the local journal never dispatches a request. A failed read fences
// every action except another inspection until a successful read completes.
struct JournalCheck {
    failed: bool,
    jobs: Option<Vec<WorkImageJobSummary>>,
}

impl Default for JournalCheck {
    fn default() -> Self { Self { failed: true, jobs: None } }
}

impl JournalCheck {
    fn allows(&self, step: Step) -> bool { !self.failed || matches!(step, Step::Inspect) }

    fn send_ready(&self, sent: bool, exact_review: bool) -> bool {
        self.allows(Step::Send) && !sent && exact_review
    }

    fn record(&mut self, outcome: Result<Vec<WorkImageJobSummary>, ()>) {
        match outcome {
            Ok(jobs) => { self.jobs = Some(jobs); self.failed = false; }
            Err(()) => { self.jobs = None; self.failed = true; }
        }
    }
}

enum Done {
    RejectedDraft(String, String, bool, WorkImageJobSummary),
    References(Vec<Reference>),
    Preview(usize, Vec<u8>),
    ReferenceVerified(Reference),
    Review(WorkImageReview, String),
    Result(Option<WorkImageResult>),
    LocalSave(Box<WorkImageRecovery>),
    Jobs(Vec<WorkImageJobSummary>),
    RetryJobs(Vec<WorkImageJobSummary>),
    Inserted(String, u64, WorkDocumentRead),
}

fn image_outcome(outcome: WorkImageOutcome) -> Done {
    match outcome {
        WorkImageOutcome::Saved(result) => Done::Result(Some(result)),
        WorkImageOutcome::LocalSave(held) => Done::LocalSave(held),
    }
}

enum Failure {
    OwnerUnavailable(Option<Box<WorkImageRecovery>>),
    Message(&'static str),
    Write(WorkSaveError),
}

// Waiting for the workspace must observe panel disposal and a finite deadline.
// This bounds lock acquisition only. Provider and filesystem operations have
// their own cancellation and timeout contracts.
fn image_owner_lock<'a, T>(
    owner: &'a std::sync::Mutex<T>, active: &AtomicBool, until: std::time::Instant,
) -> Option<std::sync::MutexGuard<'a, T>> {
    loop {
        if !active.load(Ordering::Acquire) || std::time::Instant::now() >= until { return None; }
        match owner.try_lock() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return None,
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(
                std::time::Duration::from_millis(10).min(until.saturating_duration_since(std::time::Instant::now()))
            ),
        }
    }
}

fn perform(v: &mut OrdinaryStartupView, token: &Arc<()>, step: Step, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
    if !allowed(v, w) { return; }
    if !v.work.image_job.as_ref().is_some_and(|p| p.matches(&v.work) && Arc::ptr_eq(token, &p.token)) {
        return;
    }
    let Some((_, _, doc)) = &v.work.selected else { return };
    let title = doc.title.clone();
    let kind = doc.kind.clone();
    let Some(panel) = v.work.image_job.as_mut() else { return };
    if panel.discard_review || panel.recovery.reviewing
        || !panel.journal.allows(step) { return; }
    if panel.prompt.update(cx, |p, cx| p.marked_text_range(w, cx).is_some()) { return; }
    let text = panel.prompt.read(cx).value().to_string();
    let mut review = None;
    let mut result = None;
    let mut selected_job = None;
    let restored_request = panel.restored_request.clone();
    let mut local_save = None;
    let mut target_png = None;
    if panel.local_save.is_some() && !matches!(step, Step::SaveLocal) { return; }
    if panel.picker.is_some() != matches!(step, Step::Preview(_) | Step::UseReference | Step::CancelBrowse) {
        return;
    }
    match step {
        Step::RestoreRejected => {
            if panel.sent || panel.has_local_draft() || !text.is_empty() { return; }
            let Some(job) = rejected_draft_candidate(panel) else { return };
            selected_job = Some(job.clone());
        }
        Step::Browse => {
            if panel.sent || panel.review.is_some() { return; }
        }
        Step::Preview(index) => {
            let Some(picker) = panel.picker.as_mut() else { return };
            let Some(row) = picker.rows.get(index) else { return };
            target_png = Some(row.clone());
            picker.preview = None;
        }
        Step::UseReference => {
            let Some(row) = panel.picker.as_ref().and_then(ReferencePicker::selected) else { return };
            target_png = Some(row.clone());
        }
        Step::CancelBrowse => {
            panel.picker = None;
            panel.message = None;
            panel.revise();
            cx.notify();
            return;
        }
        Step::Review => {
            if panel.sent || prompt_error(&text).is_some() {
                panel.message = Some(prompt_error(&text).unwrap_or("This request has already been sent.").into());
                cx.notify();
                return;
            }
            panel.review_scroll.set_offset(point(px(0.), px(0.)));
        }
        Step::Send => {
            let exact_review = panel.review.as_ref().is_some_and(|(_, exact)| exact == &text);
            if !panel.journal.send_ready(panel.sent, exact_review) { return; }
            let Some((confirmed, _)) = panel.review.take() else { return };
            panel.sent_request = Some(Box::new(confirmed.journal_matcher()));
            panel.restored_request = None;
            review = Some(confirmed);
            panel.sent = true;
            panel.journal.jobs = None;
        }
        Step::SaveLocal => {
            let Some(held) = panel.local_save.take() else { return };
            local_save = Some(held);
        }
        Step::Inspect => {}
        Step::Retry => { if !panel.sent || panel.result.is_some() { return; } }
        Step::Recover | Step::RecoverSelected(_) => {
            if panel.has_local_draft() && !panel.sent { return; }
            if let Step::RecoverSelected(index) = step {
                let Some(job) = panel.journal.jobs.as_ref().and_then(|jobs| jobs.get(index)) else { return };
                if job.source_revision != panel.revision || job.status != "completed"
                    || job.remote_outcome != "completed" || job.dimensions.len() != 1 { return; }
                selected_job = Some(job.clone());
            }
        }
        Step::Insert => {
            if panel.has_local_draft() { return; }
            let Some((saved, _)) = &panel.result else { return };
            if saved.item != panel.item || saved.revision != panel.revision { return; }
            result = Some(saved.clone());
        }
    }
    panel.token = Arc::new(());
    let identity = panel.token.clone();
    let current = panel.live.clone();
    let item = panel.item.clone();
    let revision = panel.revision;
    let size = panel.size;
    let reference = panel.reference.clone();
    panel.message = Some(match step {
        Step::RestoreRejected => "Verifying the previous request against the saved journal…",
        Step::Browse => "Finding saved PNGs for this project…",
        Step::Preview(_) => "Checking the original PNG and preparing a preview…",
        Step::UseReference => "Rechecking the selected PNG before applying it…",
        Step::CancelBrowse => unreachable!(),
        Step::Review => "Preparing a local request review…",
        Step::Send => "Generating one image with the reviewed provider. Keep this workspace open.",
        Step::SaveLocal => "Saving the retained PNG locally. No provider request will be sent.",
        Step::Inspect => "Reading saved image job status…",
        Step::Retry => "Checking saved image job status before a new review…",
        Step::Recover | Step::RecoverSelected(_) => "Reading the completed image result for this saved revision…",
        Step::Insert => "Adding the reviewed image to project assets…",
    }.into());
    v.work.busy = true;
    let generation = v.work.generation;
    let owner = v.work.owner.clone();
    let worker = cx.background_executor().spawn(async move {
        let live = || current.load(Ordering::Acquire);
        if !live() { return Err(Failure::Message("The reviewed project changed.")); }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let Some(mut guard) = image_owner_lock(&owner, &current, deadline) else {
            return Err(Failure::OwnerUnavailable(local_save));
        };
        let library = guard.as_mut().ok_or(Failure::Message("Reopen the Work library."))?;
        match step {
            Step::RestoreRejected => {
                let job = selected_job.as_ref().ok_or(Failure::Message("Inspect saved image jobs first."))?;
                library.rejected_image_draft(&item, revision, job)
                    .map(|(prompt, size, had_reference)| Done::RejectedDraft(prompt, size, had_reference, job.clone()))
                    .map_err(Failure::Write)
            }
            Step::Browse => {
                let rows = library.list_managed_assets(&item, revision).map_err(Failure::Write)?;
                Ok(Done::References(rows.into_iter()
                    .filter(|row| !row.missing && row.media_type == "image/png"
                        && (1..=20 * 1024 * 1024).contains(&row.bytes))
                    .map(|row| Reference { id: row.id, hash: row.hash, name: row.name, bytes: row.bytes })
                    .collect()))
            }
            Step::Preview(index) => {
                let row = target_png.ok_or(Failure::Message("Select a saved PNG again."))?;
                library.managed_asset_thumbnail(&item, revision, &row.id, &row.hash)
                    .map(|bytes| Done::Preview(index, bytes)).map_err(Failure::Write)
            }
            Step::UseReference => {
                let row = target_png.ok_or(Failure::Message("Select a saved PNG again."))?;
                // The preview may have been open while the asset or revision changed.
                // Reopen the reviewed bytes before accepting this selection.
                library.managed_asset_thumbnail(&item, revision, &row.id, &row.hash)
                    .map(|_| Done::ReferenceVerified(row)).map_err(Failure::Write)
            }
            Step::CancelBrowse => unreachable!(),
            Step::Review => {
                // A restored draft remains associated with the exact rejected
                // journal snapshot until the user explicitly detaches it.
                if let Some(job) = restored_request.as_ref() {
                    library.rejected_image_draft(&item, revision, job)
                        .map_err(Failure::Write)?;
                }
                let target = reference.as_ref().map(|r| (r.id.as_str(), r.hash.as_str()));
                library.review_image_job(&item, revision, &text, size, target)
                    .map(|review| Done::Review(review, text)).map_err(Failure::Message)
            }
            Step::Send => {
                let review = review.ok_or(Failure::Message("Review the exact request first."))?;
                library.send_image_job(review, live).map(image_outcome).map_err(Failure::Message)
            }
            Step::SaveLocal => {
                let held = local_save.ok_or(Failure::Message("The retained PNG is unavailable."))?;
                if !live() { return Err(Failure::Message("The reviewed project changed.")); }
                library.retry_local_image_save(held, &item, revision).map(image_outcome).map_err(Failure::Message)
            }
            Step::Inspect => library.saved_image_jobs(&item, revision).map(Done::Jobs).map_err(Failure::Write),
            Step::Retry => library.saved_image_jobs(&item, revision).map(Done::RetryJobs).map_err(Failure::Write),
            Step::Recover => library.latest_image_result(&item, revision).map(Done::Result).map_err(Failure::Write),
            Step::RecoverSelected(_) => library.selected_image_result(&item, revision,
                selected_job.as_ref().ok_or(Failure::Message("Inspect saved jobs first."))?)
                .map(Done::Result).map_err(Failure::Write),
            Step::Insert => {
                let result = result.ok_or(Failure::Message("Review the generated result first."))?;
                if !live() { return Err(Failure::Message("The reviewed project changed.")); }
                let receipt = library.insert_image_result(&result).map_err(Failure::Write)?;
                if receipt.item_id != item || receipt.revision <= revision {
                    return Err(Failure::Write(WorkSaveError::Unknown));
                }
                let document = library.open_written(&receipt, &title, &kind)
                    .map_err(|_| Failure::Write(WorkSaveError::Unknown))?;
                Ok(Done::Inserted(receipt.item_id, receipt.revision, document))
            }
        }
    });
    cx.spawn_in(w, async move |this, cx| {
        let outcome = worker.await;
        let _ = this.update_in(cx, |v, w, cx| {
            if v.work.generation != generation { return; }
            v.work.busy = false;
            if !v.work.image_job.as_ref().is_some_and(|p| p.matches(&v.work) && Arc::ptr_eq(&identity, &p.token)) {
                cx.notify();
                return;
            }
            match outcome {
                Ok(Done::Inserted(id, revision, document)) => {
                    v.work.image_job = None;
                    v.work.selected = Some((id, revision, document));
                    v.work.media_sources = None;
                    v.work.objects = None;
                    v.work.visual = None;
                    v.work.versions = None;
                    v.work.conversion = None;
                    v.work.artboard_form = None;
                    v.work.export_range = None;
                    v.work.motion_export = None;
                    v.work.notice = Some("Image added to project assets. Open managed media to preview and place it.".into());
                }
                other => {
                    let Some(panel) = v.work.image_job.as_mut() else { return };
                    panel.message = match other {
                        Ok(Done::RejectedDraft(prompt, size, had_reference, job)) => {
                            if panel.sent || panel.has_local_draft() || !panel.prompt.read(cx).value().is_empty()
                                || !w.is_visible() || !w.is_window_active() || crate::ordinary_startup_view::native_composition() {
                                Some("The editor changed. Inspect the saved request again.".into())
                            } else if let Some(size) = SIZES.iter().copied().find(|s| *s == size) {
                                panel.prompt_digest = drafts::Fingerprint::prompt(&prompt);
                                panel.prompt_dirty = true;
                                panel.size = size;
                                panel.reference = None;
                                panel.restored_request = Some(job);
                                panel.revise();
                                panel.prompt.update(cx, |input, cx| input.set_value(prompt, w, cx));
                                Some(if had_reference {
                                    "Restored the prompt and size only. Choose the reference PNG again before reviewing. No request was sent."
                                } else {
                                    "Restored the prompt and size. Review the new request before sending."
                                }.into())
                            } else {
                                Some("The saved output size is unavailable. No request was sent.".into())
                            }
                        }
                        Err(Failure::Write(_)) if matches!(step, Step::Review) && panel.restored_request.is_some() =>
                            Some("The restored request changed or the journal could not be verified. Your draft is retained. Inspect saved jobs, or detach the draft before reviewing it as a new request.".into()),
                        Err(Failure::Write(_)) if matches!(step, Step::RestoreRejected) =>
                            Some("The request changed or a job remains unresolved. Inspect saved jobs again. No request was sent.".into()),
                        Ok(Done::References(rows)) if rows.is_empty() =>
                            Some("No available PNGs up to 20 MiB. Add a PNG to managed media first. Your prompt is unchanged.".into()),
                        Ok(Done::References(rows)) => {
                            panel.picker = Some(ReferencePicker { rows, preview: None });
                            None
                        }
                        Ok(Done::Preview(index, bytes)) => {
                            if let Some(picker) = panel.picker.as_mut() {
                                picker.preview = Some((index, Arc::new(Image::from_bytes(ImageFormat::Png, bytes))));
                            }
                            None
                        }
                        Ok(Done::ReferenceVerified(row)) => {
                            if panel.picker.as_ref().is_some_and(|picker| picker.confirms(&row)) {
                                panel.reference = Some(row);
                                panel.picker = None;
                                panel.revise();
                                None
                            } else {
                                Some("The selection changed. Preview the PNG again. Your existing reference is unchanged.".into())
                            }
                        }
                        Err(Failure::Write(_)) if matches!(step, Step::UseReference) => {
                            if let Some(picker) = panel.picker.as_mut() { picker.preview = None; }
                            Some("The selected PNG or saved revision changed. Preview the PNG again or go back to the prompt. Your existing reference is unchanged.".into())
                        }
                        Err(Failure::Write(_)) if matches!(step, Step::Browse | Step::Preview(_)) =>
                            Some("The saved PNG or project could not be verified. Check managed media or choose another image. Your existing reference is unchanged.".into()),
                        Ok(Done::Review(review, prompt)) => {
                            panel.review = Some((review, prompt));
                            // Move keyboard focus to the safe action only if the
                            // user is still at the control that started review.
                            if review_focus_allowed(w.is_visible(), w.is_window_active(),
                                panel.review_focus.is_focused(w),
                                crate::ordinary_startup_view::native_composition())
                            {
                                panel.cancel_focus.focus(w, cx);
                            }
                            Some("Image request ready for review. Confirming sends one request and may incur charges.".into())
                        }
                        Ok(Done::Jobs(jobs)) => {
                            let unresolved = jobs.iter().any(|job| !job_settled(job));
                            let empty = jobs.is_empty();
                            panel.journal.record(Ok(jobs));
                            if unresolved {
                                // An existing unresolved request for this project must
                                // not become a new send or an older result insertion.
                                panel.sent = true;
                                panel.review = None;
                                panel.result = None;
                                Some("An image request has an unconfirmed outcome. It may have been charged. Check provider billing or support before considering any new request. No retry was sent.".into())
                            } else if empty && panel.sent {
                                Some("No saved image job could be found for the request in this panel. Its outcome remains unconfirmed; check provider billing or support. No new request was sent.".into())
                            } else if empty {
                                Some("No saved image jobs for this project were found. No new request was sent.".into())
                            } else if state_refused(&panel.journal.jobs, panel.revision) {
                                Some(if panel.sent && panel.sent_request.is_none() {
                                    "The latest saved request for this revision was rejected, but this panel cannot verify its original request identity. Inspect the journal and provider billing before considering another request. No retry was sent."
                                } else {
                                    "The provider rejected the most recent request for this revision. Check the prompt, supported PNG reference, API billing and rate limits before considering a new review. No retry was sent."
                                }.into())
                            } else {
                                Some("Saved image job status loaded from the local provider journal. No new request was sent.".into())
                            }
                        }
                        Ok(Done::RetryJobs(jobs)) => {
                            // The journal is newest first. Only the first row for this
                            // revision can authorize a review, and every visible row
                            // must be settled, including rows for other revisions.
                            let retry = retry_reason(jobs.iter().map(|job| RetryObservation {
                                revision: job.source_revision,
                                status: &job.status,
                                outcome: &job.remote_outcome,
                                not_sent: job.not_sent,
                                exact: panel.sent_request.as_ref().is_some_and(|matches| matches(job)),
                            }), panel.revision);
                            panel.journal.jobs = Some(jobs);
                            if let Some(not_sent) = retry {
                                panel.sent = false;
                                panel.sent_request = None;
                                panel.confirmed_saved = false;
                                panel.review = None;
                                Some(if not_sent { "The exact request was not sent. Your prompt is retained; review any new request before sending." } else { "The latest request for this revision was rejected. Your prompt is retained; review any new request before sending." }.into())
                            } else if panel.sent_request.is_none() {
                                Some("The original request identity is unavailable in this panel, so this check cannot enable a new review. Inspect saved job status and check provider billing or support. No retry was sent.".into())
                            } else {
                                Some("The exact latest request was not verified as rejected or unsent, or an item outcome remains unconfirmed. No retry was enabled or sent.".into())
                            }
                        }
                        Ok(Done::LocalSave(held)) => {
                            panel.local_save = Some(held);
                            Some("The provider completed this request and may have charged you. The PNG passed validation, but the local save was rejected. Check free space and folder permissions, then try saving locally.".into())
                        }
                        Ok(Done::Result(Some(result))) => {
                            if result.item != panel.item || result.revision != panel.revision {
                                Some("The result belongs to a different saved revision.".into())
                            } else {
                                let thumbnail = Arc::new(Image::from_bytes(ImageFormat::Png, result.thumbnail.clone()));
                                panel.result = Some((Arc::new(result), thumbnail));
                                panel.sent = true;
                                if matches!(step, Step::Send | Step::SaveLocal) {
                                    panel.confirmed_saved = true;
                                }
                                Some("Generated result saved in the provider journal. Review it before adding it to project assets.".into())
                            }
                        }
                        Ok(Done::Result(None)) => Some("No completed image for this saved revision. No new request was sent.".into()),
                        Err(Failure::OwnerUnavailable(held)) => {
                            if let Some(held) = held { panel.local_save = Some(held); }
                            // The worker never obtained the owner, so no journal
                            // write or provider dispatch could have occurred.
                            if matches!(step, Step::Send) {
                                panel.sent = false;
                                panel.sent_request = None;
                                panel.review = None;
                            }
                            if matches!(step, Step::Send | Step::Inspect | Step::Retry) {
                                panel.journal.record(Err(()));
                            }
                            Some(if panel.local_save.is_some() {
                                "The workspace was busy before local saving started. The PNG is still retained in this panel. Try saving locally again."
                            } else {
                                "The workspace was busy or unavailable before this action started. Inspect saved image job status again. No request was sent by this action."
                            }.into())
                        }
                        Err(Failure::Message(message)) if matches!(step, Step::Inspect | Step::Retry) => {
                            panel.journal.record(Err(()));
                            panel.review = None;
                            Some(format!("{message} Saved image job status could not be verified. Check the local provider journal again before sending or adding an image."))
                        }
                        Err(Failure::Message(message)) if matches!(step, Step::Send) => Some(format!(
                            "{message} Inspect saved image job status before considering any new request. No automatic retry was sent.")),
                        Err(Failure::Message(message)) => Some(message.into()),
                        Err(Failure::Write(WorkSaveError::Unknown)) if matches!(step, Step::Insert) => {
                            v.work.fenced = true;
                            Some("Adding the image could not be confirmed. Reopen Work and inspect project assets before trying again.".into())
                        }
                        Err(Failure::Write(_)) if matches!(step, Step::Inspect | Step::Retry) => {
                            panel.journal.record(Err(()));
                            panel.review = None;
                            Some("Saved image job status could not be verified. Check the local provider journal again before sending or adding an image.".into())
                        }
                        Err(Failure::Write(_)) if matches!(step, Step::Insert) => Some("The generated image is still in the provider journal. Adding it to this saved revision was rejected. Reopen the saved project and verify its assets before another insertion; no generation was sent.".into()),
                        Err(Failure::Write(_)) if matches!(step, Step::Recover | Step::RecoverSelected(_)) => Some("The local image result could not be verified or opened. The saved asset may be unavailable, or an unresolved request may block recovery. Inspect saved job status and check provider billing or support if the outcome is uncertain. No retry was sent.".into()),
                        Err(Failure::Write(_)) => Some("The saved result or project could not be verified. Reopen the same revision.".into()),
                        Ok(Done::Inserted(..)) => unreachable!(),
                    };
                }
            }
            cx.notify();
        });
    }).detach();
    cx.notify();
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn prompt_validation_matches_provider_limits() {
    assert!(prompt_error(" ").is_some());
    assert!(prompt_error("a\0b").is_some());
    assert!(prompt_error(&"😀".repeat(2000)).is_none());
    assert!(prompt_error(&format!("{}a", "😀".repeat(2000))).is_some());
}

fn rejected_draft_candidate(panel: &Panel) -> Option<&WorkImageJobSummary> {
    let jobs = panel.journal.jobs.as_ref()?;
    if !jobs.iter().all(job_settled) { return None; }
    jobs.iter().find(|job| job.source_revision == panel.revision)
        .filter(|job| job.status == "failed" && job.remote_outcome == "rejected")
}

fn state_refused(jobs: &Option<Vec<WorkImageJobSummary>>, revision: u64) -> bool {
    jobs.as_ref().and_then(|jobs| jobs.iter().find(|job| job.source_revision == revision))
        .is_some_and(|job| job.status == "failed" && job.remote_outcome == "rejected" && !job.not_sent)
}

#[derive(Clone, Copy)]
struct RetryObservation<'a> {
    revision: u64,
    status: &'a str,
    outcome: &'a str,
    not_sent: bool,
    exact: bool,
}

fn settled_outcome(status: &str, outcome: &str) -> bool {
    matches!((status, outcome),
        ("completed", "completed") | ("failed", "rejected") | ("cancelled", "cancelled"))
}

// The summary is newest first. A newer row must never be skipped merely
// because an older rejection matches the request retained by this panel.
fn retry_reason<'a>(jobs: impl IntoIterator<Item = RetryObservation<'a>>, revision: u64) -> Option<bool> {
    let mut latest = None;
    for job in jobs {
        if !settled_outcome(job.status, job.outcome) { return None; }
        if latest.is_none() && job.revision == revision { latest = Some(job); }
    }
    let job = latest?;
    (job.exact && job.status == "failed" && job.outcome == "rejected").then_some(job.not_sent)
}

fn job_settled(job: &WorkImageJobSummary) -> bool {
    settled_outcome(&job.status, &job.remote_outcome)
}

fn review_focus_allowed(visible: bool, active: bool, review_focused: bool, composing: bool) -> bool {
    visible && active && review_focused && !composing
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn image_review_focus_only_moves_from_active_review_control() {
    assert!(review_focus_allowed(true, true, true, false));
    assert!(!review_focus_allowed(false, true, true, false));
    assert!(!review_focus_allowed(true, false, true, false));
    assert!(!review_focus_allowed(true, true, false, false));
    assert!(!review_focus_allowed(true, true, true, true));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn retry_requires_exact_settled_journal_outcome() {
    let rejected = RetryObservation { revision: 7, status: "failed", outcome: "rejected", not_sent: false, exact: true };
    assert_eq!(retry_reason([rejected], 7), Some(false));
    assert_eq!(retry_reason([RetryObservation { not_sent: true, ..rejected }], 7), Some(true));
    assert_eq!(retry_reason([RetryObservation { exact: false, ..rejected }], 7), None);
    assert_eq!(retry_reason([rejected], 8), None);
    let newer = RetryObservation { exact: false, ..rejected };
    assert_eq!(retry_reason([newer, rejected], 7), None);
    let completed = RetryObservation { status: "completed", outcome: "completed", exact: false, ..rejected };
    assert_eq!(retry_reason([completed, rejected], 7), None);
    let interrupted = RetryObservation { revision: 6, status: "interrupted", outcome: "unknown", ..rejected };
    assert_eq!(retry_reason([rejected, interrupted], 7), None);
    assert_eq!(retry_reason([interrupted, rejected], 7), None);
    let other = RetryObservation { revision: 8, exact: false, ..rejected };
    assert_eq!(retry_reason([other, rejected], 7), Some(false));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn retry_newer_same_revision_blocks_older_matching_request() {
    let older = RetryObservation { revision: 12, status: "failed", outcome: "rejected", not_sent: true, exact: true };
    let newer = RetryObservation { exact: false, not_sent: false, ..older };
    assert_eq!(retry_reason([newer, older], 12), None);
    assert_eq!(retry_reason([older, newer], 12), Some(true));
    let uncertain = RetryObservation { status: "interrupted", outcome: "completed", ..newer };
    assert_eq!(retry_reason([uncertain, older], 12), None);
    assert_eq!(retry_reason([older, uncertain], 12), None);
}

fn job_label(job: &WorkImageJobSummary) -> &'static str {
    if job.not_sent { return "Local failure · provider request not sent"; }
    match (job.status.as_str(), job.remote_outcome.as_str()) {
        ("completed", "completed") => "Completed",
        ("failed", "rejected") => "Provider rejected request",
        ("cancelled", "cancelled") => "Cancelled",
        (_, "completed") => "Provider completed · local result unconfirmed",
        _ => "Interrupted · outcome unconfirmed",
    }
}

// Scroll offsets are negative below the top. Clamp every keyboard movement
// to the current laid-out extent, including after a resize.
fn review_scroll_offset(key: &str, offset: f32, height: f32, maximum: f32) -> Option<f32> {
    if !offset.is_finite() || !height.is_finite() || !maximum.is_finite() || height <= 0. || maximum < 0. {
        return None;
    }
    let page = (height - 24.).max(1.);
    let next = match key {
        "up" => offset + 24.,
        "down" => offset - 24.,
        "pageup" => offset + page,
        "pagedown" => offset - page,
        "home" => 0.,
        "end" => -maximum,
        _ => return None,
    };
    Some(next.clamp(-maximum, 0.))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn reviewed_image_prompt_keyboard_scroll_reaches_both_ends() {
    let mut offset = 0.;
    let mut pages = 0;
    while offset > -1937. {
        offset = review_scroll_offset("pagedown", offset, 220., 1937.).unwrap();
        pages += 1;
        assert!(pages < 20);
    }
    assert_eq!(offset, -1937.);
    assert_eq!(review_scroll_offset("up", offset, 220., 1937.), Some(-1913.));
    assert_eq!(review_scroll_offset("home", offset, 220., 1937.), Some(0.));
    assert_eq!(review_scroll_offset("end", 0., 220., 1937.), Some(-1937.));
    assert_eq!(review_scroll_offset("pageup", -10., 220., 1937.), Some(0.));
    assert_eq!(review_scroll_offset("tab", 0., 220., 1937.), None);
    assert_eq!(review_scroll_offset("end", 0., 0., 1937.), None);
    assert_eq!(review_scroll_offset("down", -100., 220., 30.), Some(-30.));
}

fn saved_jobs_view(jobs: &[WorkImageJobSummary], revision: u64, token: &Arc<()>, disabled: bool,
    cx: &mut Context<OrdinaryStartupView>) -> Stateful<Div> {
    let mut list = div().id("work.image.provider.saved-jobs").role(Role::Group)
        .aria_label("Saved image jobs").flex().flex_col().gap_1()
        .max_h(px(220.)).overflow_y_scroll()
        .child("Saved image jobs · newest first");
    if jobs.is_empty() {
        return list.child("No saved image jobs.");
    }
    for (index, job) in jobs.iter().take(20).enumerate() {
        let source = if job.source_revision == revision { "current revision" } else { "earlier revision" };
        let mut row = div().id(("work.image.provider.saved-job", index)).role(Role::Group)
            .flex().flex_col()
            .child(job_label(job))
            .child(format!("Revision {} ({source}) · {} · {} reference image{}",
                job.source_revision, job.aspect, job.reference_count,
                if job.reference_count == 1 { "" } else { "s" }))
            .child(format!("Updated {}", job.updated_at))
            .children((!job.dimensions.is_empty()).then(|| format!("Recorded output: {}",
                job.dimensions.iter().map(|(w, h)| format!("{w} × {h} px")).collect::<Vec<_>>().join(", "))))
            .children((!job.dimensions.is_empty()).then_some(
                "Dimensions are from the local journal; image availability has not been checked."));
        if job.source_revision == revision && job.status == "completed" && job.remote_outcome == "completed" && job.dimensions.len() == 1 {
            let token = token.clone();
            row = row.child(Button::new(("work.image.provider.saved-job.open", index))
                .label("Check this saved image")
                .on_activate(disabled, cx.listener(move |v, _, w, cx| perform(v, &token, Step::RecoverSelected(index), w, cx))));
        }
        list = list.child(row);
    }
    list
}

impl WorkBrowse {
    pub(in crate::ordinary_startup_view) fn image_job_private(&self) -> bool {
        self.image_job.as_ref().is_some_and(|panel| panel.matches(self))
    }

    pub(super) fn image_job_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Option<Stateful<Div>> {
        let (_, _, doc) = self.selected.as_ref()?;
        if !matches!(doc.kind.as_str(), "image" | "design") { return None; }
        let busy = self.busy || self.fenced || self.has_unsaved_except_image();
        let mut panel = div().id("work.image.provider").role(Role::Group)
            .aria_label("Generate or edit image").flex().flex_col().gap_2();
        let Some(state) = self.image_job.as_ref().filter(|p| p.matches(self)) else {
            return Some(panel.child(Button::new("work.image.provider.open").label("Generate image")
                .on_activate(busy, cx.listener(|v, _, w, cx| v.open_work_image_job(None, w, cx)))));
        };
        let close_token = state.token.clone();
        panel = panel.child("Generate or edit one image")
            .child("A reference edit sends the whole PNG. Brush selections are not sent.")
            .child(Button::new("work.image.provider.masked-edit.unavailable")
                .label("Masked edit · Coming soon").disabled(true))
            .child("Dedicated masked edits, background removal and outpainting are unavailable.");
        if !state.discard_review {
            panel = panel.child(Button::new("work.image.provider.close").label("Close image tools")
                .on_activate(busy, cx.listener(move |v, _, w, cx| {
                    if allowed(v, w) && v.work.image_job.as_ref().is_some_and(|p|
                        p.matches(&v.work) && Arc::ptr_eq(&p.token, &close_token))
                    {
                        if v.work.image_job.as_ref().is_some_and(Panel::has_unsent_draft) {
                            if let Some(p) = &mut v.work.image_job {
                                p.discard_review = true;
                                p.token = Arc::new(());
                            }
                        } else {
                            v.work.image_job = None;
                        }
                        cx.notify();
                    }
                })));
        }
        if state.discard_review {
            let keep = state.token.clone();
            let discard = state.token.clone();
            return Some(panel
                .child(if state.local_save.is_some() {
                    "Discard the unsaved PNG and local draft? Closing this panel permanently drops the in-memory image. The provider journal will still show an unconfirmed local result."
                } else {
                    "Discard this local image draft? Your unsent or unconfirmed prompt and selected options will be cleared from this window. Any previously protected copy and the provider journal remain unaffected."
                })
                .child(Button::new("work.image.provider.keep-draft").label("Keep draft")
                    .on_activate(busy, cx.listener(move |v, _, w, cx| {
                        if !allowed(v, w) { return; }
                        if let Some(p) = v.work.image_job.as_mut().filter(|p| p.discard_review && Arc::ptr_eq(&p.token, &keep)) {
                            p.discard_review = false;
                            p.token = Arc::new(());
                            cx.notify();
                        }
                    })))
                .child(Button::new("work.image.provider.discard-draft").label("Discard local image draft")
                    .on_activate(busy, cx.listener(move |v, _, w, cx| {
                        if allowed(v, w) && v.work.image_job.as_ref().is_some_and(|p|
                            p.matches(&v.work) && p.discard_review && Arc::ptr_eq(&p.token, &discard)) {
                            v.work.image_job = None;
                            cx.notify();
                        }
                    }))));
        }
        if let Some(message) = &state.message {
            panel = panel.child(div().id("work.image.provider.status").role(Role::Status).child(message.clone()));
        }
        if state.local_save.is_some() {
            let token = state.token.clone();
            return Some(panel.child("The PNG is only in memory while this panel stays open. Saving locally does not send a new generation request.")
                .child(Button::new("work.image.provider.save-local").label("Try saving PNG locally")
                    .on_activate(busy, cx.listener(move |v, _, w, cx| perform(v, &token, Step::SaveLocal, w, cx)))));
        }
        if let Some(picker) = &state.picker {
            let button = |id: &'static str, label: &'static str, step: Step, cx: &mut Context<OrdinaryStartupView>| {
                let token = state.token.clone();
                Button::new(id).label(label).on_activate(busy, cx.listener(move |v, _, w, cx|
                    perform(v, &token, step, w, cx)))
            };
            panel = panel.child("Choose a saved PNG up to 20 MiB. Your prompt and current reference are kept until you confirm.")
                .child(button("work.image.reference.cancel", "Back to prompt", Step::CancelBrowse, cx));
            let mut list = div().id("work.image.reference.list").role(Role::Group)
                .aria_label("Saved PNGs").flex().flex_col().gap_1().max_h(px(210.)).overflow_y_scroll();
            for (index, row) in picker.rows.iter().enumerate() {
                let token = state.token.clone();
                list = list.child(Button::new(("work.image.reference.preview", index))
                    .label(format!("Preview {} · {} bytes", row.name, row.bytes))
                    .on_activate(busy, cx.listener(move |v, _, w, cx| perform(v, &token, Step::Preview(index), w, cx))));
            }
            panel = panel.child(list);
            if let Some((index, image)) = &picker.preview {
                if let Some(row) = picker.rows.get(*index) {
                    panel = panel.child(format!("{} · {} bytes", row.name, row.bytes))
                        .child(img(image.clone()).w(px(256.)).h(px(160.)).object_fit(ObjectFit::Contain))
                        .child(button("work.image.reference.use", "Use this PNG", Step::UseReference, cx));
                }
            }
            return Some(panel);
        }
        panel = panel.child(drafts::controls(state, busy, cx));
        if state.recovery.reviewing {
            return Some(panel);
        }
        let prompt_value = state.prompt.read(cx).value().to_string();
        let prompt_invalid = prompt_error(&prompt_value).is_some();
        let action = |id: &'static str, label: &'static str, step: Step, cx: &mut Context<OrdinaryStartupView>| {
            let token = state.token.clone();
            let draft_blocks = match step {
                Step::Recover | Step::RecoverSelected(_) => state.has_local_draft() && !state.sent,
                Step::Insert => state.has_local_draft(),
                _ => false,
            };
            let status_blocks = !state.journal.allows(step);
            Button::new(id).label(label).on_activate(busy || draft_blocks || status_blocks || matches!(step, Step::Review) && prompt_invalid, cx.listener(move |v, _, w, cx| perform(v, &token, step, w, cx)))
        };
        if state.journal.failed {
            panel = panel.child(div().id("work.image.provider.journal-blocked").role(Role::Status)
                .child("Image actions are paused until the local journal can be read. Inspect saved image job status to try again. This sends no request."));
        }
        panel = panel.child("Saved job status and result checks use local records only. Choose a completed single-image job for the current saved revision, or check the latest result. Earlier revisions and multi-image jobs cannot be selected here. No request is sent.")
            .child(action("work.image.provider.inspect", "Inspect saved image job status", Step::Inspect, cx));
        if let Some(jobs) = &state.journal.jobs {
            panel = panel.child(saved_jobs_view(jobs, state.revision, &state.token,
                busy || state.journal.failed || state.has_local_draft() && !state.sent, cx));
        }
        if !state.sent && !state.has_local_draft() && prompt_value.is_empty() {
            if let Some(job) = rejected_draft_candidate(state) {
                panel = panel.child(format!("Last failed request for this revision · {}", job.updated_at))
                    .child(action("work.image.provider.restore-rejected",
                        if job.reference_count > 0 { "Restore prompt and size without reference" }
                        else { "Restore failed prompt and size" }, Step::RestoreRejected, cx));
            }
        }
        if state.sent && state.has_local_draft() {
            let token = state.token.clone();
            panel = panel.child("Your local prompt is retained until you explicitly discard it.")
                .child(Button::new("work.image.provider.copy-draft").label("Copy retained prompt")
                    .on_activate(busy || !state.prompt_dirty, cx.listener(move |v, _, w, cx| {
                        if !allowed(v, w) { return; }
                        if let Some(p) = v.work.image_job.as_ref().filter(|p| p.matches(&v.work)
                            && p.sent && p.has_local_draft() && Arc::ptr_eq(&p.token, &token)) {
                            cx.write_to_clipboard(ClipboardItem::new_string(p.prompt.read(cx).value().to_string()));
                        }
                    })));
        }
        if let Some((result, thumbnail)) = &state.result {
            let token = state.token.clone();
            return Some(panel.child(format!("{} × {} PNG · Saved revision {} · local preview verified", result.width, result.height, result.revision))
                .child(img(thumbnail.clone()).w(px(280.)).h(px(220.)).object_fit(ObjectFit::Contain))
                .child(action("work.image.provider.insert", "Add image to project assets", Step::Insert, cx))
                .child(Button::new("work.image.provider.close-preview").label("Close preview")
                    .on_activate(busy, cx.listener(move |v, _, w, cx| {
                        if !allowed(v, w) || !v.work.image_job.as_ref().is_some_and(|p|
                            p.matches(&v.work) && Arc::ptr_eq(&p.token, &token)) { return; }
                        if let Some(p) = v.work.image_job.as_mut().filter(|p| Arc::ptr_eq(&p.token, &token)) {
                            p.result = None;
                            p.token = Arc::new(());
                            cx.notify();
                        }
                    }))));
        }
        if let Some((_, prompt)) = &state.review {
            let token = state.token.clone();
            let scroll_token = token.clone();
            let reviewed_prompt = div().id("work.image.review.prompt").role(Role::Document)
                .aria_label("Reviewed prompt. Use arrow keys, Page Up, Page Down, Home or End to scroll.")
                .track_focus(&crate::accessibility::tab_target(&state.prompt_focus, true))
                .focus_visible(|style| style.border_1().border_color(cx.theme().ring))
                .track_scroll(&state.review_scroll).max_h(px(220.)).overflow_y_scroll()
                .on_key_down(cx.listener(move |v, event: &KeyDownEvent, w, cx| {
                    let mods = &event.keystroke.modifiers;
                    if mods.alt || mods.platform || mods.control || mods.shift || event.prefer_character_input {
                        return;
                    }
                    let Some(p) = v.work.image_job.as_ref().filter(|p|
                        p.matches(&v.work) && p.review.is_some() && Arc::ptr_eq(&p.token, &scroll_token)
                            && p.prompt_focus.is_focused(w)) else { return; };
                    let offset = p.review_scroll.offset();
                    let next = review_scroll_offset(event.keystroke.key.as_str(), f32::from(offset.y),
                        f32::from(p.review_scroll.bounds().size.height), f32::from(p.review_scroll.max_offset().y));
                    if let Some(y) = next {
                        p.review_scroll.set_offset(point(offset.x, px(y)));
                        w.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(prompt.clone());
            panel = panel.min_w_0().w_full().child(format!("Image request review · Source revision {} · requested size {} · 1 PNG", state.revision, state.size))
                .children(state.reference.as_ref().map(|_| "The complete reference PNG is sent, including any embedded metadata."))
                .child(reviewed_prompt)
                .children(state.reference.as_ref().map(|r| format!("Send reference PNG: {} · {} bytes", r.name, r.bytes)))
                .child("This sends the reviewed prompt and the selected reference PNG, if any, to Meta using the selected Muse API billing connection. The request asks Meta to disable built-in web search, image search and shell tools. Charges may apply; this review does not calculate a price. Check the provider's current pricing before confirming. Actual output dimensions may differ from the requested size. The prompt and result are retained in the local provider journal. Once sent, the request cannot be cancelled.")
                .child(div().flex().flex_wrap().gap_2()
                .child(Button::new("work.image.provider.cancel").track_focus(&state.cancel_focus)
                    .label("Cancel review").on_activate(busy, cx.listener(move |v, _, w, cx| {
                        if !allowed(v, w) { return; }
                        if let Some(p) = v.work.image_job.as_mut().filter(|p| Arc::ptr_eq(&token, &p.token)) {
                            let return_focus = p.cancel_focus.is_focused(w);
                            p.revise();
                            p.message = Some("Review cancelled. No request was sent.".into());
                            if return_focus { p.review_focus.focus(w, cx); }
                            cx.notify();
                        }
                    })))
                .child(Button::new("work.image.provider.confirm").label("Confirm and generate once")
                    .on_activate(busy || state.journal.failed, cx.listener({
                        let token = state.token.clone();
                        move |v, _, w, cx| perform(v, &token, Step::Send, w, cx)
                    }))));
            return Some(panel);
        }
        if state.sent {
            return Some(panel.child("Inspect saved job status before checking for a completed result. A request with an unconfirmed outcome may have been charged.")
                .children(state.sent_request.is_none().then_some("This panel cannot verify the original request identity. Inspect saved job status and check billing or support before considering another request."))
                .child(action("work.image.provider.retry-review", "Check whether a new review is available", Step::Retry, cx))
                .child(action("work.image.provider.recover", "Check saved image result", Step::Recover, cx)));
        }
        panel = panel.child(Textarea::new(&state.prompt).aria_label("Image prompt").disabled(busy))
            .child(format!("Prompt: {} / 4,000 UTF-16 units", prompt_value.encode_utf16().count()))
            .children(prompt_error(&prompt_value).map(|error| div().id("work.image.prompt.validation").role(Role::Status).child(error)));
        let mut sizes = div().flex().flex_wrap().gap_1();
        for (i, size) in SIZES.into_iter().enumerate() {
            let token = state.token.clone();
            sizes = sizes.child(Button::new(("work.image.provider.size", i)).label(size)
                .on_activate(busy || size == state.size, cx.listener(move |v, _, _, cx| {
                    if let Some(p) = v.work.image_job.as_mut().filter(|p| Arc::ptr_eq(&token, &p.token) && !p.sent) {
                        p.size = size; p.revise(); cx.notify();
                    }
                })));
        }
        panel = panel.child(format!("Requested output: {} · 1 PNG", state.size)).child(sizes);
        if let Some(reference) = &state.reference {
            let token = state.token.clone();
            panel = panel.child(format!("Reference: {} · {} bytes", reference.name, reference.bytes))
                .child(Button::new("work.image.provider.reference.clear").label("Remove reference").on_activate(busy, cx.listener(move |v, _, _, cx| {
                    if let Some(p) = v.work.image_job.as_mut().filter(|p| Arc::ptr_eq(&token, &p.token) && !p.sent) {
                        p.reference = None; p.revise(); cx.notify();
                    }
                })));
        }
        if state.restored_request.is_some() {
            let token = state.token.clone();
            panel = panel.child("This draft is linked to the verified rejected journal entry. Reviewing checks that entry again.")
                .child(Button::new("work.image.provider.detach-restored").label("Detach draft from journal")
                    .on_activate(busy, cx.listener(move |v, _, w, cx| {
                        if !allowed(v, w) { return; }
                        if !v.work.image_job.as_ref().is_some_and(|p| p.matches(&v.work)) { return; }
                        if let Some(p) = v.work.image_job.as_mut().filter(|p|
                            !p.sent && Arc::ptr_eq(&p.token, &token)) {
                            p.restored_request = None;
                            p.revise();
                            p.message = Some("Draft detached. Review it as a new request before sending.".into());
                            cx.notify();
                        }
                    })));
        }
        panel = panel.child(action("work.image.provider.reference.choose",
            if state.reference.is_some() { "Change reference PNG" } else { "Choose reference PNG" },
            Step::Browse, cx));
        let token = state.token.clone();
        Some(panel.child(Button::new("work.image.provider.review").track_focus(&state.review_focus)
            .label("Review image request").on_activate(busy || state.journal.failed || prompt_invalid,
                cx.listener(move |v, _, w, cx| perform(v, &token, Step::Review, w, cx))))
            .child(action("work.image.provider.latest", "Check saved image result", Step::Recover, cx)))
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn reference_picker_rejects_unpreviewed_or_changed_selection() {
    let row = Reference {
        id: "asset".into(), hash: "original".into(), name: "image.png".into(), bytes: 42,
    };
    let mut picker = ReferencePicker { rows: vec![row.clone()], preview: None };
    assert!(!picker.confirms(&row));
    assert!(picker.selected().is_none());
    assert!(ReferencePicker::confirms_row(&picker.rows, Some(0), &row));
    assert!(!ReferencePicker::confirms_row(&picker.rows, Some(1), &row));
    picker.rows[0].hash = "changed".into();
    assert!(!ReferencePicker::confirms_row(&picker.rows, Some(0), &row));
}


#[cfg(test)]
#[::core::prelude::v1::test]
fn journal_read_failure_requires_successful_inspection_without_dispatch() {
    let mut journal = JournalCheck::default();
    let mut dispatches = 0;
    assert!(journal.allows(Step::Inspect));
    assert!(!journal.allows(Step::Review));
    journal.record(Err(()));
    assert!(journal.jobs.is_none());
    for step in [Step::Review, Step::Send, Step::Retry, Step::Recover, Step::Insert] {
        assert!(!journal.allows(step));
    }
    assert!(journal.allows(Step::Inspect));
    // Exercise the same result handler used by the asynchronous inspection.
    journal.record(Ok(Vec::new()));
    assert!(journal.jobs.as_ref().is_some_and(Vec::is_empty));
    assert!(journal.allows(Step::Review));
    // Inspection only changes the journal fence. Dispatch still requires an
    // explicit Send and a separately prepared, exact review.
    if journal.send_ready(false, false) { dispatches += 1; }
    assert_eq!(dispatches, 0);
    assert!(journal.send_ready(false, true));
    assert!(!journal.send_ready(true, true));
    journal.record(Err(()));
    assert!(!journal.send_ready(false, true));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn image_owner_wait_respects_cancellation_and_deadline() {
    let owner = std::sync::Mutex::new(());
    let held = owner.lock().unwrap();
    let active = AtomicBool::new(true);
    assert!(image_owner_lock(&owner, &active, std::time::Instant::now()).is_none());
    active.store(false, Ordering::Release);
    assert!(image_owner_lock(&owner, &active, std::time::Instant::now() + std::time::Duration::from_secs(1)).is_none());
    drop(held);
    assert!(image_owner_lock(&owner, &active, std::time::Instant::now() + std::time::Duration::from_secs(1)).is_none());
    active.store(true, Ordering::Release);
    assert!(image_owner_lock(&owner, &active, std::time::Instant::now() + std::time::Duration::from_secs(1)).is_some());
}
