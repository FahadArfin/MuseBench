use super::*;
use crate::platform_runtime::{NativeModalUi, PlatformRuntime, RuntimeReply};
use musebench_platform::{
    ordinary_profile::{OrdinaryCheckpointReview as Review, SavedCheckpointList},
    services::{FilePurpose, PlatformOutcome, PlatformRequest},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Default)]
pub(super) struct CheckpointPane {
    owner: Option<Selection>,
    list: Option<SavedCheckpointList>,
    review: Option<Review>,
    comparison: Option<CheckpointTextPage>,
    selected: BTreeSet<String>,
    page: usize,
    restore_operation: Option<RestoreOperationView>,
    confirming: Option<RestoreConfirmation>,
    owner_profile: Option<Arc<OrdinaryProfile>>,
    accept_review: Option<(std::sync::Weak<AtomicBool>, String, Instant)>,
    accept_error: Option<(std::sync::Weak<AtomicBool>, String)>,
    pub(super) writing: bool,
    live: Arc<AtomicBool>,
    notice: String,
    // Only populated from a confirmed apply receipt in this pane.
    backup: Option<(String, String)>,
}
#[derive(Clone, PartialEq, Eq)]
struct RestoreOperationView {
    id: String,
    page: usize,
}
#[derive(Clone, PartialEq, Eq)]
struct RestoreConfirmation {
    owner: Selection,
    project_name: String,
    chat_title: String,
    folder: String,
    visible_root: Option<String>,
    revision: String,
    checkpoint_revision: String,
    paths: BTreeSet<String>,
}
const RESTORE_PATH_PAGE: usize = 10;

fn checkpoint_page_identity(issued: &Arc<AtomicBool>, current: &Arc<AtomicBool>, issued_page: usize, current_page: usize) -> bool {
    Arc::ptr_eq(issued, current) && issued_page == current_page
}

include!("ordinary_startup_accept.rs");
include!("ordinary_startup_checkpoint_text.rs");
impl Drop for CheckpointPane {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}
impl OrdinaryStartupView {
    fn checkpoint_owner(&self) -> Option<Selection> {
        self.selected
            .clone()
            .filter(|s| Some(s) == self.saved.sidebar.active.as_ref() && s.task_id.is_some())
    }
    fn restore_confirmation(&self) -> Option<RestoreConfirmation> {
        let owner = self.checkpoint_owner()?;
        if self.section != Section::Code || self.closing || self.opening
            || self.checkpoints.owner.as_ref() != Some(&owner)
            || self.checkpoints.owner_profile.as_ref().is_none_or(|p| !Arc::ptr_eq(p, &self.saved.profile))
        { return None; }
        let review = self.checkpoints.review.as_ref()?;
        let task = owner.task_id.as_ref()?;
        let sidebar = &self.saved.sidebar;
        let project_name = sidebar.projects.iter().chain(sidebar.project_focus.iter())
            .find(|row| row.id == owner.project_id).map(|row| row.name.clone())
            .unwrap_or_else(|| owner.project_id.clone());
        let chat_title = sidebar.tasks.iter().chain(sidebar.focus.iter())
            .find(|row| &row.id == task && row.project_id == owner.project_id).map(|row| row.title.clone())
            .unwrap_or_else(|| task.clone());
        Some(RestoreConfirmation { owner, project_name, chat_title, folder: review.folder().into(),
            visible_root: sidebar.active_project_root.clone(), revision: review.revision.clone(), checkpoint_revision: review.checkpoint_revision().into(),
            paths: self.checkpoints.selected.clone() })
    }
    #[cfg(feature = "standalone")]
    pub(super) fn palette_checkpoints_available(&self) -> bool {
        self.checkpoint_owner().is_some() && !(self.checkpoints.owner == self.selected
            && (self.checkpoints.review.is_some() || self.checkpoints.confirming.is_some()
                || self.checkpoints.accept_review.is_some() || self.checkpoints.writing))
    }

    #[cfg(feature = "standalone")]
    pub(super) fn palette_review_checkpoints(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Code || !self.palette_available(cx)
            || !w.is_visible() || !w.is_window_active() || !self.palette_checkpoints_available()
        { return; }
        self.read_checkpoint(None, w, cx);
    }
    pub(super) fn read_checkpoint(&mut self, id: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        self.read_checkpoint_expected(id, None, w, cx);
    }
    fn read_checkpoint_expected(&mut self, id: Option<String>, expected: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.checkpoint_owner() else {
            return;
        };
        if self.busy() || !self.allow_native_navigation(w, cx) {
            return;
        }
        self.checkpoints = CheckpointPane::default();
        self.checkpoints.owner = Some(owner.clone());
        self.checkpoints.owner_profile = Some(self.saved.profile.clone());
        let pane = self.checkpoints.live.clone();
        self.checkpoints.notice = "Reading saved checkpoints…".into();
        self.loading = true;
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let project = owner.project_id.clone();
        let task = owner.task_id.clone().unwrap();
        let op = cx.background_executor().spawn(async move {
            let until = Instant::now() + Duration::from_secs(12);
            match id {
                None => {
                    Review::list(profile, &project, &task, until).map(|list| (Some(list), None))
                }
                Some(checkpoint) => Review::load(profile, &project, &task, &checkpoint, until)
                    .map(|review| (None, Some(review))),
            }
        });
        cx.spawn_in(w,async move|this,cx|{
            let result=op.await;let _=this.update(cx,|this,cx|{
                // A late request may not clear a newer pane's loading state.
                if !Arc::ptr_eq(&pane, &this.checkpoints.live) { return; }
                this.loading=false;
                if this.section == Section::Code && !this.closing && !this.opening
                    && Arc::ptr_eq(&expected_profile, &this.saved.profile)
                    && this.checkpoint_owner().as_ref()==Some(&owner)
                    && this.checkpoints.owner.as_ref()==Some(&owner) {
                    match result{
                        Ok((_,Some(review))) if expected.as_deref().is_some_and(|digest| digest != review.checkpoint_revision()) => {
                            this.checkpoints.notice="The backup no longer matches the restore receipt. Reopen the checkpoint list.".into();
                        }
                        Ok((list,review))=>{this.checkpoints.list=list;this.checkpoints.review=review;this.checkpoints.notice.clear();}
                        Err(_)=>this.checkpoints.notice="The checkpoint or current project could not be verified. Check pending operations, then reopen the checkpoint.".into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn choose_checkpoint_root(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.checkpoint_owner() else {
            return;
        };
        let Some(confirmed) = self.checkpoints.confirming.clone() else { return; };
        if self.busy() || self.restore_confirmation().as_ref() != Some(&confirmed)
            || !self.allow_native_navigation(w, cx)
            || self.restore_confirmation().as_ref() != Some(&confirmed)
        {
            self.checkpoints.confirming = None;
            self.checkpoints.notice = "The conversation, workspace or selection changed. Review the restore again after saving or discarding edits.".into();
            cx.notify();
            return;
        }
        let paths = self
            .checkpoints
            .selected
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        if paths.is_empty() || paths.len() > 100 {
            return;
        }
        let hwnd = match w.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
            _ => return,
        };
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        let Ok(mut runtime) =
            PlatformRuntime::new(hwnd, generation, format!("saved-checkpoint-{generation}"))
        else {
            self.checkpoints.notice = "The Windows folder chooser could not open.".into();
            cx.notify();
            return;
        };
        let request = PlatformRequest::PickOpen {
            purpose: FilePurpose::ProjectOpen,
            filters: vec![],
        };
        let Ok(modal) = NativeModalUi::begin(&mut runtime, request, 1, w, cx, None) else {
            runtime.revoke();
            self.checkpoints.notice = "The Windows folder chooser could not open.".into();
            cx.notify();
            return;
        };
        let Some(review) = self.checkpoints.review.take() else {
            runtime.revoke();
            return;
        };
        let live = self.checkpoints.live.clone();
        let pane = live.clone();
        let before_revision = review.revision.clone();
        live.store(true, Ordering::Release);
        self.checkpoints.writing = true;
        self.checkpoints.confirming = None;
        self.checkpoints.notice =
            "Choose the original project folder to authorize the reviewed files.".into();
        cx.notify();
        cx.spawn_in(w,async move|this,cx|{
            let current=|this:&WeakEntity<Self>,cx:&mut AsyncWindowContext|this.update(cx,|v,_|v.checkpoints.writing && !v.closing && !v.opening && v.section==Section::Code
                && v.checkpoint_owner().as_ref()==Some(&owner) && v.checkpoints.owner.as_ref()==Some(&owner)
                && Arc::ptr_eq(&pane,&v.checkpoints.live)
                && v.checkpoints.owner_profile.as_ref().is_some_and(|p| Arc::ptr_eq(p,&v.saved.profile))).unwrap_or(false);
            let (valid,reply)=loop{
                let valid=current(&this,cx);if !valid{let _=runtime.set_document_epoch(2);}
                match modal.request.reply.poll(){Ok(None)=>cx.background_executor().timer(Duration::from_millis(40)).await,r=>break(valid,r)}
            };
            let restored=this.update_in(cx,|_,w,cx|modal.finish(&mut runtime,if valid{1}else{2},w,cx)).is_ok_and(|m|m.is_ok_and(|v|v.current));
            let result=async {
                if !valid||!restored||!current(&this,cx){return Err("Restore cancelled.");}
                let Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant))))=reply else{return Err("Restore cancelled.");};
                let pending=runtime.consume_code_project_directory(grant.clone()).map_err(|_|"The selected project folder could not be verified.")?;
                let directory=loop{match pending.poll(){Ok(None)=>cx.background_executor().timer(Duration::from_millis(30)).await,Ok(Some(Ok(directory)))=>break directory,_=>return Err("The selected project folder could not be verified.")}};
                if !current(&this,cx)||!grant.is_current(){return Err("Restore cancelled.");}
                cx.background_executor().spawn(async move{
                    review.apply(&paths,directory,||live.load(Ordering::Acquire)&&grant.is_current(),Instant::now()+Duration::from_secs(45))
                }).await.map_err(|e|match e{musebench_platform::ordinary_profile::ColdComposerError::Unknown=>"The restore outcome is unconfirmed. Review the latest operation and Before restore checkpoint before taking another action.",_=>"The reviewed checkpoint, folder or files changed. Reopen the comparison."})
            }.await;
            runtime.revoke();
            let _=this.update_in(cx,|this,w,cx|{
                if !Arc::ptr_eq(&pane,&this.checkpoints.live) {return;}
                this.checkpoints.live.store(false,Ordering::Release);
                this.checkpoints.writing=false;
                this.checkpoints.selected.clear();
                if this.section != Section::Code || this.checkpoint_owner().as_ref()!=Some(&owner)
                    || this.checkpoints.owner.as_ref()!=Some(&owner)
                    || this.checkpoints.owner_profile.as_ref().is_none_or(|p| !Arc::ptr_eq(p,&this.saved.profile)) {
                    this.checkpoints=CheckpointPane::default();
                    cx.notify();
                    return;
                }
                this.checkpoints.notice=match result{
                    Ok(applied)=>{
                        this.checkpoints.backup=Some((applied.backup_id.clone(),before_revision));
                        this.read_history(false,w,cx);
                        format!("Restored {} files. Before restore checkpoint {}.",applied.files,applied.backup_id)
                    }
                    Err(message)=>message.into(),
                };cx.notify();
            });
        }).detach();
    }
    fn checkpoint_page_current(&self, owner: &Selection, pane: &Arc<AtomicBool>, page: usize) -> bool {
        !self.busy() && !self.closing && !self.opening && self.section == Section::Code
            && self.checkpoint_owner().as_ref() == Some(owner)
            && self.checkpoints.owner.as_ref() == Some(owner)
            && self.checkpoints.owner_profile.as_ref().is_some_and(|p| Arc::ptr_eq(p, &self.saved.profile))
            && checkpoint_page_identity(pane, &self.checkpoints.live, page, self.checkpoints.page)
            && !self.checkpoints.writing && self.checkpoints.confirming.is_none()
            && self.checkpoints.comparison.is_none() && self.checkpoints.restore_operation.is_none()
    }

    fn checkpoint_operation_current(&self, owner: &Selection, pane: &Arc<AtomicBool>) -> bool {
        !self.busy() && !self.closing && self.section == Section::Code
            && self.checkpoint_owner().as_ref() == Some(owner)
            && self.checkpoints.owner.as_ref() == Some(owner)
            && Arc::ptr_eq(pane, &self.checkpoints.live)
            && self.checkpoints.list.is_some() && !self.checkpoints.writing
    }

    fn restore_operation_panel(&self, list: &SavedCheckpointList, opened: &RestoreOperationView,
        busy: bool, cx: &mut Context<Self>) -> Div {
        let Some(owner) = self.checkpoint_owner() else { return div(); };
        let pane = self.checkpoints.live.clone();
        let back_pane = pane.clone();
        let back_owner = owner.clone();
        let back_view = opened.clone();
        let mut panel = div().flex().flex_col().gap_2()
            .child(Button::new("ordinary.saved.checkpoints.operation.back").label("Back to checkpoint list")
                .on_activate(busy, cx.listener(move |this, _, _, cx| {
                    if this.checkpoint_operation_current(&back_owner, &back_pane)
                        && this.checkpoints.restore_operation.as_ref() == Some(&back_view)
                    {
                        this.checkpoints.restore_operation = None;
                        cx.notify();
                    }
                })));
        let Some(operation) = list.operation_details.iter().find(|op| op.id == opened.id) else {
            return panel.child("This recorded restore operation is no longer available.");
        };
        panel = panel.child(div().id("ordinary.saved.checkpoints.operation.heading").role(Role::Heading).child("Recorded restore paths"))
            .child(format!("Restore operation {} · {}", checkpoint_literal(&operation.id), checkpoint_literal(&operation.status)))
            .child("These are saved restore journal states. Recorded completed means the write was recorded as completed; later edits may exist. A pending path has an unknown outcome. Unattempted means no write was recorded as started.")
            .child("Inspect the current project files and the Before restore checkpoint before deciding how to proceed. This view does not check current file contents or repeat a restore.");
        let pages = operation.paths.len().div_ceil(RESTORE_PATH_PAGE).max(1);
        let page = opened.page.min(pages - 1);
        for (index, row) in operation.paths.iter().enumerate()
            .skip(page * RESTORE_PATH_PAGE).take(RESTORE_PATH_PAGE)
        {
            let path = checkpoint_literal(&row.path);
            let state = row.state;
            panel = panel.child(div().id(("ordinary.saved.checkpoints.operation.path", index))
                .role(Role::Group).aria_label(format!("{path} · {state}"))
                .flex().flex_col().gap_1().child(path).child(state));
        }
        panel = panel.child(format!("{} paths · Page {} of {pages}", operation.paths.len(), page + 1));
        if pages > 1 {
            let mut controls = div().flex().gap_2();
            for (label, id, next) in [
                ("Previous path page", "ordinary.saved.checkpoints.operation.prev", page.checked_sub(1)),
                ("Next path page", "ordinary.saved.checkpoints.operation.next", (page + 1 < pages).then_some(page + 1)),
            ] {
                let owner = owner.clone();
                let pane = pane.clone();
                let expected = opened.clone();
                controls = controls.child(Button::new(id).label(label).on_activate(busy || next.is_none(),
                    cx.listener(move |this, _, _, cx| {
                        let Some(next) = next else { return; };
                        if !this.checkpoint_operation_current(&owner, &pane)
                            || this.checkpoints.restore_operation.as_ref() != Some(&expected)
                        { return; }
                        if this.checkpoints.list.as_ref().is_none_or(|list| !list.operation_details.iter()
                            .any(|op| op.id == expected.id && next < op.paths.len().div_ceil(RESTORE_PATH_PAGE)))
                        { return; }
                        this.checkpoints.restore_operation = Some(RestoreOperationView { id: expected.id.clone(), page: next });
                        cx.notify();
                    })));
            }
            panel = panel.child(controls);
        }
        panel
    }

    pub(super) fn checkpoint_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_2();
        let Some(owner) = self.checkpoint_owner() else {
            return panel;
        };
        let open = self.checkpoints.owner.as_ref() == Some(&owner);
        panel = panel.child(
            Button::new("ordinary.saved.checkpoints.open")
                .label(if open {
                    "Hide checkpoints"
                } else {
                    "Review saved checkpoints"
                })
                .on_activate(
                    busy,
                    cx.listener(move |this, _, w, cx| {
                        if open {
                            this.checkpoints = CheckpointPane::default();
                            cx.notify();
                        } else {
                            this.read_checkpoint(None, w, cx);
                        }
                    }),
                ),
        );
        if !open {
            return panel;
        }
        if !self.checkpoints.notice.is_empty() {
            let s = self.checkpoints.notice.clone();
            panel = panel.child(
                div()
                    .id("ordinary.saved.checkpoints.status")
                    .role(Role::Status)
                    .aria_label(s.clone())
                    .child(s),
            );
        }
        if self.checkpoints.writing {
            return panel;
        }
        if let Some((id, revision)) = self.checkpoints.backup.clone() {
            let owner = owner.clone();
            let pane = self.checkpoints.live.clone();
            panel = panel
                .child("Compare the whole folder with its state before this restore. Later edits may also appear. No files are selected automatically.")
                .child(Button::new("ordinary.saved.checkpoints.backup")
                    .label("Compare with Before restore")
                    .on_activate(busy,cx.listener(move |this,_,w,cx| {
                        if Arc::ptr_eq(&pane, &this.checkpoints.live)
                            && this.checkpoint_owner().as_ref()==Some(&owner)
                            && this.checkpoints.backup.as_ref().is_some_and(|(key,hash)|key==&id && hash==&revision) {
                            this.read_checkpoint_expected(Some(id.clone()),Some(revision.clone()),w,cx);
                        }
                    })));
        }
        if self.checkpoints.list.is_some() {
            let index=div().id("ordinary.session.evidence.index").role(Role::Group).aria_label("Saved session evidence")
                .child("Saved session evidence")
                .child("Checkpoint entries and command output are saved records for this chat. They do not prove who made every workspace change or that current files still match.");
            panel=panel.child(self.session_evidence_index(index,busy,cx));
        }
        let page = self.checkpoints.page;
        let size = 10;
        let count;
        if let Some(list) = &self.checkpoints.list {
            if let Some(opened) = &self.checkpoints.restore_operation {
                return panel.child(self.restore_operation_panel(list, opened, busy, cx));
            }
            count = list.checkpoints.len();
            if count == 0 {
                panel = panel.child("This chat has no saved checkpoints.");
            }
            for (i, e) in list
                .checkpoints
                .iter()
                .enumerate()
                .skip(page * size)
                .take(size)
            {
                let id = e.id.clone();
                let expected_owner = owner.clone();
                let pane = self.checkpoints.live.clone();
                panel = panel.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.saved.checkpoints.item.{i}"
                    )))
                    .label(format!("Saved checkpoint · {} · {}", e.title, e.created))
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, w, cx| {
                            if this.checkpoint_owner().as_ref()==Some(&expected_owner)
                                && this.checkpoints.owner.as_ref()==Some(&expected_owner)
                                && Arc::ptr_eq(&pane,&this.checkpoints.live)
                                && this.checkpoints.list.as_ref().is_some_and(|list| list.checkpoints.iter().any(|entry|entry.id==id)) {
                                this.read_checkpoint(Some(id.clone()), w, cx);
                            }
                        }),
                    ),
                );
            }
            for op in &list.operations {
                panel = panel.child(format!("Restore operation · {}", checkpoint_literal(op)));
            }
            if list.operations.iter().any(|op| !op.starts_with("completed · ")) {
                panel = panel.child("An earlier restore is incomplete. Inspect the project files and the Before restore checkpoint before retrying.");
            }
            if let Some(owner) = self.checkpoint_owner() {
                for (index, operation) in list.operation_details.iter().take(5).enumerate() {
                    let id = operation.id.clone();
                    let status = operation.status.clone();
                    let owner = owner.clone();
                    let pane = self.checkpoints.live.clone();
                    panel = panel.child(Button::new(("ordinary.saved.checkpoints.operation.review", index))
                        .label(format!("Review restore {} · {} recorded paths · {}",
                            checkpoint_literal(&id), operation.paths.len(), checkpoint_literal(&status)))
                        .on_activate(busy, cx.listener(move |this, _, _, cx| {
                            if !this.checkpoint_operation_current(&owner, &pane)
                                || this.checkpoints.restore_operation.is_some()
                                || this.checkpoints.list.as_ref().is_none_or(|list| !list.operation_details.iter()
                                    .any(|op| op.id == id && op.status == status))
                            { return; }
                            this.checkpoints.restore_operation = Some(RestoreOperationView { id: id.clone(), page: 0 });
                            cx.notify();
                        })));
                }
            }
            if list.operation_details.len() < list.operations.len() {
                panel = panel.child("Some saved restore operations do not have a verified per-path journal.");
            }
        } else {
            panel = panel.child(
                Button::new("ordinary.saved.checkpoints.reload")
                    .label("Show checkpoint list")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, w, cx| this.read_checkpoint(None, w, cx)),
                    ),
            );
            let Some(review) = &self.checkpoints.review else {
                return panel;
            };
            count = review.paths.len();
            if let Some(confirmation) = &self.checkpoints.confirming {
                let selected = self.checkpoints.selected.clone();
                let pane = self.checkpoints.live.clone();
                let mut impact = RestoreImpact::default();
                for path in &review.paths {
                    if selected.contains(&path.path) && path.restorable {
                        impact.add(&path.change, &path.path);
                    }
                }
                let valid = self.restore_confirmation().as_ref() == Some(confirmation)
                    && !selected.is_empty() && selected.len() <= 100 && impact.paths.len() == selected.len();
                let confirmed = confirmation.clone();
                let summary = impact.summary(count);
                if !valid {
                    panel = panel.child("The reviewed conversation, workspace or file selection changed. Return to the selection and review again.");
                }
                if impact.delete > 0 {
                    let generation = pane.clone();
                    let reviewed = selected.clone();
                    panel = panel
                        .child(format!("This restore would delete {} selected files from disk.", impact.delete))
                        .child(Button::new("ordinary.saved.checkpoints.keep")
                            .label("Exclude all deletions")
                            .on_activate(busy, cx.listener(move |this,_,_,cx| {
                                let state = &mut this.checkpoints;
                                if state.confirming.is_none() || !Arc::ptr_eq(&state.live,&generation) || state.selected!=reviewed {
                                    return;
                                }
                                let Some(review) = state.review.as_ref() else {return};
                                state.selected = without_deletions(&review.paths,&reviewed);
                                state.confirming=None;
                                state.page=0;
                                cx.notify();
                            })));
                }
                panel = panel
                    .child(div().id("ordinary.saved.checkpoints.impact")
                        .role(Role::Group).aria_label("Restore impact")
                        .flex().flex_col().gap_1()
                        .child(format!("Conversation: {}", checkpoint_literal(&confirmation.chat_title)))
                        .child(format!("Project: {}", checkpoint_literal(&confirmation.project_name)))
                        .child(format!("Restore in {}", checkpoint_literal(&confirmation.folder)))
                        .child(summary)
                        .child("Only selected project files change. This cannot undo external actions or switch Git branches.")
                        .child(impact.paths.join("\n"))
                        .child("The Before restore checkpoint records the current files before writing. An interruption can leave a partial restore.")
                        .child("Current selected on-disk edits can be overwritten or deleted. Unsaved composer and queue edits must be saved or discarded first.")
                        .child("Git staging and saved drafts stay in place. The chat keeps its history and gets a restore notice.")
                        .child("Restoring clears this chat’s check results, preview revision and acceptance. Run checks and review the preview again.")
                        .child("Choosing the original project folder starts the restore. Cancel the folder chooser to stop."))
                    .child(Button::new("ordinary.saved.checkpoints.confirm")
                        .label("Confirm restore and choose project folder")
                        .on_activate(busy || !valid, cx.listener(move |this, _, w, cx| {
                            if valid && Arc::ptr_eq(&this.checkpoints.live, &pane)
                                && this.checkpoints.confirming.as_ref() == Some(&confirmed)
                                && this.restore_confirmation().as_ref() == Some(&confirmed) {
                                this.choose_checkpoint_root(w, cx);
                            }
                        })))
                    .child(Button::new("ordinary.saved.checkpoints.cancel")
                        .label("Back to file selection")
                        .on_activate(busy,cx.listener(|this,_,_,cx| {
                            this.checkpoints.confirming=None;
                            cx.notify();
                        })));
                return panel;
            }
            if let Some(text) = &self.checkpoints.comparison {
                return self.checkpoint_text_panel(panel, review, text, busy, cx);
            }
            if count == 0 {
                panel = panel.child("The project already matches this checkpoint.");
            }
            for (i, e) in review.paths.iter().enumerate().skip(page * size).take(size) {
                let path = e.path.clone();
                let displayed = checkpoint_literal(&path);
                let chosen = self.checkpoints.selected.contains(&path);
                let label = if !e.restorable {
                    format!("{displayed} · binary data")
                } else {
                    format!(
                        "{} {}{}",
                        e.change,
                        displayed,
                        if chosen { " · selected" } else { "" }
                    )
                };
                let mut row = div().flex().flex_wrap().items_center().gap_2()
                    .id(SharedString::from(format!("ordinary.saved.checkpoints.row.{i}")))
                    .role(Role::Group)
                    .aria_label(label.clone());
                if e.restorable {
                    row = row.child(self.checkpoint_text_button(
                        format!("compare.{i}"), "Compare", CheckpointTextRequest::new(i), busy, cx,
                    ));
                }
                let pane = self.checkpoints.live.clone();
                panel = panel.child(row.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.saved.checkpoints.path.{i}"
                    )))
                    .label(label)
                    .on_activate(
                        busy || !e.restorable
                            || (!chosen && self.checkpoints.selected.len() >= 100),
                        cx.listener(move |this, _, _, cx| {
                            if !Arc::ptr_eq(&this.checkpoints.live, &pane)
                                || this.checkpoints.confirming.is_some()
                                || this.checkpoints.comparison.is_some()
                                || this.checkpoints.review.is_none()
                            {
                                return;
                            }
                            if !this.checkpoints.selected.remove(&path) {
                                this.checkpoints.selected.insert(path.clone());
                            }
                            cx.notify();
                        }),
                    ),
                ));
            }
            let binary = review.paths.iter().filter(|p| !p.restorable).count();
            let candidate = self.restore_confirmation();
            let pane = self.checkpoints.live.clone();
            panel = panel.child(format!("{} of {count} differences selected across all pages · {binary} binary files unavailable",
                self.checkpoints.selected.len())).child(
                Button::new("ordinary.saved.checkpoints.review")
                    .label("Review selected restore")
                    .on_activate(
                        busy || self.checkpoints.selected.is_empty() || candidate.is_none(),
                        cx.listener(move |this, _, w, cx| {
                            if this.busy() || !Arc::ptr_eq(&pane,&this.checkpoints.live)
                                || candidate.is_none() || this.restore_confirmation() != candidate
                                || !this.allow_native_navigation(w,cx) || this.restore_confirmation() != candidate
                            { return; }
                            this.checkpoints.confirming = candidate.clone();
                            cx.notify();
                        }),
                    ),
            );
        }
        let pages = count.div_ceil(size);
        if pages > 1 {
            let previous_pane = self.checkpoints.live.clone();
            let next_pane = previous_pane.clone();
            let previous_owner = owner.clone();
            let next_owner = owner.clone();
            panel = panel.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("ordinary.saved.checkpoints.prev")
                            .label("Previous page")
                            .on_activate(
                                busy || page == 0,
                                cx.listener(move |this, _, _, cx| {
                                    if !this.checkpoint_page_current(&previous_owner, &previous_pane, page) || page == 0 { return; }
                                    this.checkpoints.page = page - 1;
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(format!("Page {} of {pages}", page + 1))
                    .child(
                        Button::new("ordinary.saved.checkpoints.next")
                            .label("Next page")
                            .on_activate(
                                busy || page + 1 >= pages,
                                cx.listener(move |this, _, _, cx| {
                                    if !this.checkpoint_page_current(&next_owner, &next_pane, page) || page + 1 >= pages { return; }
                                    this.checkpoints.page = page + 1;
                                    cx.notify();
                                }),
                            ),
                    ),
            );
        }
        panel
    }
}


fn without_deletions(
    paths: &[musebench_platform::ordinary_profile::SavedCheckpointPath],
    selected: &BTreeSet<String>,
) -> BTreeSet<String> {
    paths.iter().filter(|e| e.restorable && matches!(e.change.as_str(), "Create" | "Replace")
        && selected.contains(&e.path)).map(|e| e.path.clone()).collect()
}

#[derive(Default)]
struct RestoreImpact {
    create: usize,
    replace: usize,
    delete: usize,
    paths: Vec<String>,
}

impl RestoreImpact {
    fn add(&mut self, change: &str, path: &str) {
        match change {
            "Create" => self.create += 1,
            "Replace" => self.replace += 1,
            "Delete" => self.delete += 1,
            _ => return,
        }
        self.paths.push(format!("{change}  {}", checkpoint_literal(path)));
    }

    fn summary(&self, differences: usize) -> String {
        format!("Create {} · Replace {} · Delete {} · Leave {} differences untouched",
            self.create, self.replace, self.delete, differences.saturating_sub(self.paths.len()))
    }
}

#[cfg(test)]
mod restore_impact_tests {
    use super::{RestoreImpact, without_deletions, BTreeSet};
    #[::core::prelude::v1::test]
    fn stale_checkpoint_page_action_rejects_reopened_pane_or_changed_page() {
        use std::sync::{Arc, atomic::AtomicBool};
        let issued=Arc::new(AtomicBool::new(false));
        let reopened=Arc::new(AtomicBool::new(false));
        assert!(super::checkpoint_page_identity(&issued,&issued.clone(),1,1));
        assert!(!super::checkpoint_page_identity(&issued,&reopened,1,1));
        assert!(!super::checkpoint_page_identity(&issued,&issued,1,2));
    }

    #[::core::prelude::v1::test]
    fn checkpoint_exclude_deletions_never_adds_a_selection() {
        use musebench_platform::ordinary_profile::SavedCheckpointPath;
        let paths = [("a","Create",true),("b","Delete",true),("c","Replace",true),
            ("d","Replace",false),("e","Other",true),("f","Create",true)]
            .map(|(path,change,restorable)|SavedCheckpointPath {
                path:path.into(), change:change.into(), restorable
            });
        let selected = ["a","b","c","d","e","missing"].map(String::from).into_iter().collect();
        assert_eq!(without_deletions(&paths,&selected), BTreeSet::from(["a".into(),"c".into()]));
        assert!(without_deletions(&paths,&BTreeSet::from(["b".into()])).is_empty());
    }

    #[test]
    fn counts_only_known_operations_and_escapes_reordered_paths() {
        let mut impact = RestoreImpact::default();
        impact.add("Create", "new");
        impact.add("Delete", "old\u{202e}txt");
        impact.add("Replace", "changed");
        impact.add("Other", "unknown");
        assert_eq!(impact.paths.len(), 3);
        assert_eq!(impact.paths[1], r"Delete  old\u{202e}txt");
        assert_eq!(impact.summary(5), "Create 1 · Replace 1 · Delete 1 · Leave 2 differences untouched");
    }
}
