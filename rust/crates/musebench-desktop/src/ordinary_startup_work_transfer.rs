use super::*;
use crate::platform_runtime::chosen::{Choice, Chooser, WorkExportFolder, WorkBackupCopy};
use musebench_platform::ordinary_profile::{WorkLibraryPublication, WorkLibraryReview, WorkLibraryTransfer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ExportScope { #[default] Standard, Text, Images, Webp }
impl ExportScope {
    fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard Work export · v1",
            Self::Text => "Owned text inputs · v2",
            Self::Images => "Owned text and PNG/JPEG inputs · v3",
            Self::Webp => "Owned text and PNG/JPEG/static WebP inputs · v4",
        }
    }
    fn includes_inputs(self) -> bool { self != Self::Standard }
    fn includes_images(self) -> bool { matches!(self, Self::Images | Self::Webp) }
}

#[derive(Default)]
pub(super) struct Transfer {
    expanded: bool,
    toggle_focus: Option<FocusHandle>,
    review: Option<Arc<WorkLibraryReview>>,
    profile: Option<Arc<OrdinaryProfile>>,
    fence: Option<Arc<AtomicBool>>,
    publication: Option<Arc<WorkLibraryPublication>>,
    preparing: bool,
    choosing: bool,
    scope: ExportScope,
    backups: Option<Vec<(String,u64,String)>>,
    backup_next: Option<String>,
    backup_cursors: Vec<Option<String>>,
    message: String,
    review_focus: Option<FocusHandle>,
    input_review_focus: Option<FocusHandle>,
    image_review_focus: Option<FocusHandle>,
    webp_review_focus: Option<FocusHandle>,
    confirm_focus: Option<FocusHandle>,
    cancel_focus: Option<FocusHandle>,
}
impl Transfer {
    fn scope_focus(&self, scope: ExportScope) -> &Option<FocusHandle> {
        match scope {
            ExportScope::Standard => &self.review_focus,
            ExportScope::Text => &self.input_review_focus,
            ExportScope::Images => &self.image_review_focus,
            ExportScope::Webp => &self.webp_review_focus,
        }
    }
    pub(super) fn revoke(&mut self) {
        if let Some(gate) = self.publication.take() { gate.cancel(); }
        if let Some(fence) = self.fence.take() { fence.store(false, Ordering::Release); }
        self.review = None; self.profile = None; self.preparing = false; self.choosing = false; self.scope = ExportScope::Standard; self.backups = None; self.backup_next = None; self.backup_cursors.clear();
        self.message.clear();
    }
}
impl Drop for Transfer { fn drop(&mut self) { self.revoke(); } }

fn cancelled_work_transfer(choosing: bool) -> &'static str {
    if choosing { "Work export cancelled before publication. An incomplete folder may remain; check the chosen location before retrying." }
    else { "Work review cancelled. No export was started." }
}

fn valid_backup_cursors(cursors:&[Option<String>]) -> bool {
    !cursors.is_empty() && cursors.len() <= 4096 && cursors[0].is_none()
        && cursors.iter().skip(1).all(Option::is_some)
}

fn reviewed_backup_matches(row: &(String,u64,String), id:&str, bytes:u64, digest:&str) -> bool {
    row.0==id && row.1==bytes && row.2==digest
}

fn work_review_error(error: &ProfileError, include_inputs: bool) -> &'static str {
    match (error, include_inputs) {
        (ProfileError::InvalidRequest, true) => "Review failed: the library or a linked input may be unsupported, inconsistent or over the limits. Every linked input must qualify. Check the saved library and inputs, or use the standard review to leave inputs behind. No export was made.",
        (ProfileError::MissingEntry, true) => "A required library file or linked input is missing. Restore it and retry, or use the standard review to leave inputs behind. No export was made.",
        (ProfileError::IdentityChanged | ProfileError::MappingChanged, _) => "The profile or a reviewed file changed or became unavailable. Reopen Work and review again; no export was made.",
        (ProfileError::InvalidRequest, false) => "The saved Work library may be unsupported, inconsistent or over the export limits. Check it and retry; no export was made.",
        _ => "The saved Work library could not be reviewed. Check access to the profile and retry; no export was made.",
    }
}

impl WorkBrowse {
    pub(super) fn library_transfer_open(&self) -> bool {
        let t = &self.transfer;
        t.expanded || t.review.is_some() || t.preparing || t.choosing || t.backups.is_some()
    }
    pub(crate) fn revoke_transfer(&mut self) {
        self.library_watch = None;
        self.transfer.revoke();
        self.transfer.expanded = false;
    }
    pub(super) fn transfer_allowed(&self) -> bool {
        !self.busy && !self.fenced && !self.error && !self.has_unsaved()
            && self.selected.is_none() && self.jobs.is_none() && self.sources.is_none()
            && self.business.is_none() && self.pending_brief.is_none() && self.templates.is_none()
            && self.versions.is_none() && self.legacy.is_none() && self.new_document.is_none()
            && self.presenter.is_none()
    }
    pub(super) fn transfer_controls(&mut self, cx: &mut Context<OrdinaryStartupView>) -> impl IntoElement + use<> {
        if self.transfer.toggle_focus.is_none() {
            self.transfer.toggle_focus = Some(cx.focus_handle());
        }
        if self.transfer.review_focus.is_none() {
            self.transfer.review_focus = Some(cx.focus_handle());
            self.transfer.input_review_focus = Some(cx.focus_handle());
            self.transfer.image_review_focus = Some(cx.focus_handle());
            self.transfer.webp_review_focus = Some(cx.focus_handle());
            self.transfer.confirm_focus = Some(cx.focus_handle());
            self.transfer.cancel_focus = Some(cx.focus_handle());
        }
        let t = &self.transfer;
        let active = t.review.is_some() || t.preparing || t.choosing || t.backups.is_some();
        let expanded = t.expanded || active;
        let mut panel = div().id("work.library.transfer").role(Role::Group)
            .aria_label("Work library export").flex().flex_col().gap_2();
        if active {
            panel = panel.child(div().id("work.library.transfer.heading").role(Role::Heading)
                .font_weight(FontWeight::SEMIBOLD).child("Export library"));
        } else {
            panel = panel.child(Button::new("work.library.transfer.toggle").ghost().w_full()
                .track_focus(t.toggle_focus.as_ref().unwrap())
                .accessibility_label("Export library").toggled(expanded)
                .child(div().w_full().flex().items_center().gap_2()
                    .child(Icon::new(if expanded { WorkIcon::ChevronDown } else { WorkIcon::ChevronRight }).size(px(16.)))
                    .child("Export library"))
                .on_activate(false, cx.listener(move |view, _, _, cx| {
                    let transfer = &mut view.work.transfer;
                    if transfer.review.is_some() || transfer.preparing || transfer.choosing || transfer.backups.is_some() { return; }
                    transfer.expanded = !expanded;
                    cx.notify();
                })));
        }
        if expanded {
        panel = panel.child("Export all saved Work")
            .child("Includes saved items outside the filter, earlier revisions and managed media, even unused files in each catalog. Unsaved edits, external workspaces and provider sessions stay behind. Generated media can retain prompts, settings, provider identifiers and catalog metadata. Store the folder privately.");
        if let Some(review) = &t.review {
            panel = panel.child(t.scope.label())
                .child(format!("Reviewed {} items, {} revisions, {} files and {} bytes.", review.items, review.revisions, review.files, review.bytes))
                .child(if t.scope.includes_images() {
                    format!("Opted in: {} owned text and image inputs included ({} bytes); {} linked source records omitted. Full image and text contents may contain sensitive information.", review.included_inputs, review.input_bytes, review.omitted_inputs)
                } else if t.scope.includes_inputs() {
                    format!("Opted in: {} owned text inputs included ({} bytes); {} linked source records omitted. Included text may contain sensitive information.", review.included_inputs, review.input_bytes, review.omitted_inputs)
                } else {
                    format!("Standard export: {} owned text inputs included ({} bytes); {} linked source records omitted. Keep the original input files and reconnect them separately.", review.included_inputs, review.input_bytes, review.omitted_inputs)
                })
                .child(Button::new("work.library.transfer.confirm").track_focus(t.confirm_focus.as_ref().unwrap())
                    .label("Choose folder and export reviewed library")
                    .on_activate(!self.transfer_allowed() || t.choosing, cx.listener(|v, _, w, cx| v.export_work_library(w, cx))))
                .child(Button::new("work.library.transfer.cancel").track_focus(t.cancel_focus.as_ref().unwrap())
                    .label("Cancel Work export").on_activate(false, cx.listener(|v, _, w, cx| v.cancel_work_transfer(w, cx))));
        } else if t.preparing || t.choosing {
            panel = panel.child(Button::new("work.library.transfer.cancel").track_focus(t.cancel_focus.as_ref().unwrap())
                .label(if t.choosing {"Cancel backup copy"} else {"Cancel Work review"})
                .on_activate(false, cx.listener(|v, _, w, cx| v.cancel_work_transfer(w, cx))));
        } else {
            panel = panel.child(Button::new("work.library.transfer.review").track_focus(t.review_focus.as_ref().unwrap())
                .label("Review Work library export").on_activate(!self.transfer_allowed(), cx.listener(|v, _, w, cx| v.review_work_library(ExportScope::Standard, w, cx))))
                .child("Optional: include owned Work text inputs (UTF-8 .csv, .json, .md or .txt). Their contents may be sensitive. Each must be at most 2 MiB, with at most 8 per item and 16 MiB total. Every linked source must belong to a verified Work task and remain accessible and unchanged; other input types are unsupported. The review fails rather than silently omitting unsupported inputs. Use standard review to leave all inputs behind; keep the originals and reconnect them separately.")
                .child(Button::new("work.library.transfer.review.inputs").track_focus(t.input_review_focus.as_ref().unwrap())
                    .label("Review export including owned text inputs")
                    .on_activate(!self.transfer_allowed(), cx.listener(|v, _, w, cx| v.review_work_library(ExportScope::Text, w, cx))))
                .child("Optional v3 review: include eligible owned PNG/JPEG images with text inputs. Original image bytes, including embedded metadata, are copied and may be sensitive. Each input is at most 2 MiB, with at most 8 per item and 16 MiB total. Unsupported or changed inputs make this review unavailable. Older readers may not accept v3; standard v1 and text-only v2 remain available.")
                .child(Button::new("work.library.transfer.review.images").track_focus(t.image_review_focus.as_ref().unwrap())
                    .label("Review export including owned text and image inputs")
                    .on_activate(!self.transfer_allowed(), cx.listener(|v, _, w, cx| v.review_work_library(ExportScope::Images, w, cx))))
                .child("Optional v4 review: include eligible static WebP as well as PNG/JPEG images and owned text. Original image bytes and embedded metadata may be sensitive. Each input is at most 2 MiB, with at most 8 per item and 16 MiB total. Animated WebP and unsupported or changed inputs are not included; the review fails if any linked input is unsupported. Older readers may not accept v4; v1–v3 remain available.")
                .child(Button::new("work.library.transfer.review.webp").track_focus(t.webp_review_focus.as_ref().unwrap())
                    .label("Review export including text, PNG/JPEG and static WebP")
                    .on_activate(!self.transfer_allowed(), cx.listener(|v, _, w, cx| v.review_work_library(ExportScope::Webp, w, cx))));
        }
        if t.review.is_none() && !t.preparing && !t.choosing {
            panel = panel.child("Recover a retained export backup as a new file. The original name and format are not known; the retained backup stays available. Each page verifies up to 16 backups and 512 MiB.")
                .child(Button::new("work.library.transfer.backups").label("Review retained export backups")
                    .on_activate(!self.transfer_allowed(), cx.listener(|v,_,w,cx|v.review_work_backups(vec![None],w,cx))));
            if let Some(backups) = &t.backups {
                if backups.is_empty() { panel = panel.child("No retained export backups were found."); }
                panel=panel.child(format!("Backup page {}",t.backup_cursors.len()));
                let previous = if t.backup_cursors.len()>1 {
                    let mut cursors=t.backup_cursors.clone(); cursors.pop(); Some(cursors)
                } else { None };
                let next = t.backup_next.as_ref().map(|cursor| {
                    let mut cursors=t.backup_cursors.clone(); cursors.push(Some(cursor.clone())); cursors
                });
                for (id,label,target) in [("previous","Previous backup page",previous),("next","Next backup page",next)] {
                    let fence=t.fence.clone(); let expected=t.backup_cursors.clone();
                    panel=panel.child(Button::new(SharedString::from(format!("work.library.transfer.backups.{id}")))
                        .label(label).on_activate(!self.transfer_allowed() || target.is_none(),cx.listener(move |v,_,w,cx| {
                            if !v.work.transfer.fence.as_ref().zip(fence.as_ref()).is_some_and(|(a,b)|Arc::ptr_eq(a,b))
                                || v.work.transfer.backup_cursors!=expected {return;}
                            if let Some(cursors)=&target { v.review_work_backups(cursors.clone(),w,cx); }
                        })));
                }
                for (index,(_,bytes,sha256)) in backups.iter().enumerate() {
                    let digest=sha256.clone(); let size=*bytes;
                    panel=panel.child(format!("Backup {} · {} bytes · SHA-256 {}",index+1,bytes,sha256))
                        .child(Button::new(SharedString::from(format!("work.library.transfer.backup.{index}")))
                            .label("Choose new file for this backup")
                            .on_activate(!self.transfer_allowed(),cx.listener(move |v,_,w,cx|
                                v.copy_work_backup(index,size,digest.clone(),w,cx))));
                }
                panel = panel.child(Button::new("work.library.transfer.backups.close").ghost()
                    .label("Close backup review").on_activate(false, cx.listener(|view, _, w, cx| {
                        let transfer = &mut view.work.transfer;
                        if transfer.preparing || transfer.choosing || transfer.review.is_some() { return; }
                        let profile = transfer.profile.clone();
                        let message = std::mem::take(&mut transfer.message);
                        transfer.revoke();
                        transfer.profile = profile;
                        transfer.message = message;
                        transfer.expanded = false;
                        if !super::super::native_composition() {
                            if let Some(focus) = &transfer.toggle_focus { focus.focus(w, cx); }
                        }
                        cx.notify();
                    })));
            }
        }
        }
        if !t.message.is_empty() && t.profile.as_ref().is_some_and(|p| Arc::ptr_eq(p, &self.profile)) {
            panel = panel.child(div().id("work.library.transfer.status").role(Role::Status).child(t.message.clone()));
        }
        panel
    }
}
impl OrdinaryStartupView {
    fn work_transfer_current(&self, profile: &Arc<OrdinaryProfile>) -> bool {
        self.section == super::super::Section::Work && !self.closing && !self.opening
            && Arc::ptr_eq(profile, &self.saved.profile) && Arc::ptr_eq(profile, &self.work.profile)
            && self.work.transfer_allowed()
    }
    fn review_work_library(&mut self, scope: ExportScope, w: &mut Window, cx: &mut Context<Self>) {
        let profile = self.saved.profile.clone();
        if !self.work_transfer_current(&profile) || self.work.transfer.preparing || self.work.transfer.choosing
            || super::super::native_composition() || !self.allow_native_navigation(w, cx) { return; }
        self.work.transfer.revoke();
        let fence = Arc::new(AtomicBool::new(true));
        self.work.transfer.profile = Some(profile.clone()); self.work.transfer.fence = Some(fence.clone());
        self.work.transfer.preparing = true; self.work.transfer.scope = scope;
        self.work.transfer.message = "Reviewing saved Work...".into();
        let origin = self.work.transfer.scope_focus(scope);
        if origin.as_ref().is_some_and(|h| h.is_focused(w)) {
            if let Some(h) = &self.work.transfer.cancel_focus { h.focus(w, cx); }
        }
        cx.spawn_in(w, async move |view, cx| {
            let source = profile.clone();
            let result = cx.background_executor().spawn(async move {
                match scope {
                    ExportScope::Standard => WorkLibraryTransfer::prepare(source),
                    ExportScope::Text => WorkLibraryTransfer::prepare_with_inputs(source),
                    ExportScope::Images => WorkLibraryTransfer::prepare_with_image_inputs(source),
                    ExportScope::Webp => WorkLibraryTransfer::prepare_with_webp_inputs(source),
                }
            }).await;
            let _ = view.update_in(cx, |v, w, cx| {
                if !v.work.transfer.fence.as_ref().is_some_and(|f| Arc::ptr_eq(f, &fence)) { return; }
                if !fence.load(Ordering::Acquire) || !v.work_transfer_current(&profile) {
                    v.work.transfer.revoke(); cx.notify(); return;
                }
                let focused = v.work.transfer.cancel_focus.as_ref().is_some_and(|h| h.is_focused(w));
                v.work.transfer.preparing = false;
                match result {
                    Ok(review) => { v.work.transfer.review = Some(Arc::new(review)); v.work.transfer.message.clear();
                        if focused && !super::super::native_composition() { if let Some(h)=&v.work.transfer.confirm_focus { h.focus(w,cx); } } }
                    Err(error) => { v.work.transfer.revoke(); v.work.transfer.profile = Some(profile.clone());
                        v.work.transfer.message = work_review_error(&error, scope.includes_inputs()).into();
                        if focused && !super::super::native_composition() {
                            let target = v.work.transfer.scope_focus(scope);
                            if let Some(h)=target { h.focus(w,cx); }
                        } }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn review_work_backups(&mut self, cursors:Vec<Option<String>>, w:&mut Window, cx:&mut Context<Self>) {
        let profile=self.saved.profile.clone();
        if !valid_backup_cursors(&cursors) || !self.work_transfer_current(&profile) || self.work.transfer.preparing || self.work.transfer.choosing
            || super::super::native_composition() || !self.allow_native_navigation(w,cx) { return; }
        let after=cursors.last().cloned().flatten();
        self.work.transfer.revoke();
        let fence=Arc::new(AtomicBool::new(true)); let owner=self.work.owner.clone();
        let generation=self.work.generation;
        self.work.transfer.profile=Some(profile.clone()); self.work.transfer.fence=Some(fence.clone());
        self.work.transfer.preparing=true; self.work.transfer.message="Checking retained export backups…".into();
        cx.spawn_in(w,async move |view,cx| {
            let worker_fence=fence.clone();
            let result=cx.background_executor().spawn(async move {
                if !worker_fence.load(Ordering::Acquire) { return Err(()); }
                let owner=owner.lock().map_err(|_| ())?;
                if !worker_fence.load(Ordering::Acquire) { return Err(()); }
                owner.as_ref().ok_or(())?.work_export_backups_page(after.as_deref()).map_err(|_| ())
            }).await;
            let _=view.update(cx,|v,cx| {
                if !v.work.transfer.fence.as_ref().is_some_and(|f|Arc::ptr_eq(f,&fence)) {return;}
                if !fence.load(Ordering::Acquire) || !v.work_transfer_current(&profile) || v.work.generation!=generation {
                    v.work.transfer.revoke(); cx.notify(); return;
                }
                v.work.transfer.preparing=false;
                match result {
                    Ok((backups,next))=>{v.work.transfer.backups=Some(backups);v.work.transfer.backup_next=next;
                        v.work.transfer.backup_cursors=cursors;v.work.transfer.message.clear();}
                    Err(_)=>{v.work.transfer.message="The backup page could not be verified or the inventory changed. Review retained export backups again from the first page. No copy was made.".into();}
                }
                cx.notify();
            });
        }).detach(); cx.notify();
    }

    fn copy_work_backup(&mut self,index:usize,bytes:u64,digest:String,w:&mut Window,cx:&mut Context<Self>) {
        let (Some(profile),Some(fence))=(self.work.transfer.profile.clone(),self.work.transfer.fence.clone()) else{return;};
        let Some((id,_,_))=self.work.transfer.backups.as_ref().and_then(|b|b.get(index))
            .filter(|(_,n,h)|*n==bytes && h==&digest).cloned() else{return;};
        if !self.work_transfer_current(&profile) || self.work.transfer.preparing || self.work.transfer.choosing
            || !fence.load(Ordering::Acquire) || super::super::native_composition() || !self.allow_native_navigation(w,cx) {return;}
        let Ok(mut picker)=Chooser::<WorkBackupCopy>::save_backup(w,cx) else {
            self.work.transfer.message="The Save dialog could not open.".into();cx.notify();return;
        };
        let generation=self.work.generation; let owner=self.work.owner.clone();
        self.work.transfer.choosing=true;
        self.work.transfer.message="Choose a new file for the verified backup bytes.".into();
        cx.spawn_in(w,async move |view,cx| {
            let mut message="Backup copy cancelled.".to_owned();
            loop {
                let step=view.update_in(cx,|v,w,cx| {
                    let current=v.work_transfer_current(&profile) && v.work.generation==generation
                        && fence.load(Ordering::Acquire)
                        && v.work.transfer.fence.as_ref().is_some_and(|f|Arc::ptr_eq(f,&fence))
                        && v.work.transfer.backups.as_ref().and_then(|b|b.get(index))
                            .is_some_and(|row|reviewed_backup_matches(row,&id,bytes,&digest));
                    picker.poll(current,w,cx)
                });
                match step {
                    Ok(Choice::Selected(file,grant))=>{
                        let source=owner.clone(); let live=fence.clone(); let key=id.clone(); let hash=digest.clone();
                        let copied=cx.background_executor().spawn(async move {
                            let current = || live.load(Ordering::Acquire) && grant.is_current();
                            if !current() { return Err(()); }
                            let library=source.lock().map_err(|_| ())?;
                            if !current() { return Err(()); }
                            library.as_ref().ok_or(())?.copy_work_export_backup(&key,bytes,&hash,file,
                                current).map_err(|_| ())
                        }).await;
                        message=match copied {Ok(n)=>format!("Copied {n} verified backup bytes to the new file. The retained backup remains."),
                            Err(_)=>"Backup copy could not be confirmed. The retained backup remains available. A new incomplete file may remain; inspect the destination before retrying.".into()};
                        picker.finish();
                    }
                    Ok(Choice::Closed)|Err(_)=>break,
                    Ok(Choice::Pending|Choice::Cancelled)=>{},
                }
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            let _=view.update(cx,|v,cx| {
                if !v.work.transfer.fence.as_ref().is_some_and(|f|Arc::ptr_eq(f,&fence)) {return;}
                if !v.work_transfer_current(&profile) || v.work.generation!=generation || !fence.load(Ordering::Acquire) {
                    v.work.transfer.revoke();cx.notify();return;
                }
                v.work.transfer.choosing=false;v.work.transfer.message=message;cx.notify();
            });
        }).detach();cx.notify();
    }

    fn cancel_work_transfer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.work.transfer.publication.as_ref().is_some_and(|gate| !gate.cancel()) {
            self.work.transfer.message = "Publication has started and can no longer be cancelled. Waiting for the result.".into();
        } else {
            let focused = self.work.transfer.cancel_focus.as_ref().is_some_and(|h| h.is_focused(w));
            let scope = self.work.transfer.scope;
            let choosing = self.work.transfer.choosing;
            let backup = self.work.transfer.backups.is_some() && self.work.transfer.review.is_none();
            let profile = self.work.transfer.profile.clone();
            self.work.transfer.revoke();
            self.work.transfer.profile = profile;
            self.work.transfer.message = if backup && choosing {
                "Backup copy cancelled. A new incomplete file may remain; inspect the destination before retrying."
            } else { cancelled_work_transfer(choosing) }.into();
            if focused && !super::super::native_composition() {
                let target = self.work.transfer.scope_focus(scope);
                if let Some(h)=target { h.focus(w,cx); }
            }
        }
        cx.notify();
    }
    fn export_work_library(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(profile), Some(review), Some(fence)) = (self.work.transfer.profile.clone(), self.work.transfer.review.clone(), self.work.transfer.fence.clone()) else { return; };
        if !self.work_transfer_current(&profile) || self.work.transfer.choosing || !fence.load(Ordering::Acquire)
            || super::super::native_composition() || !self.allow_native_navigation(w, cx) { return; }
        let Ok(mut picker) = Chooser::<WorkExportFolder>::open(w, cx) else {
            self.work.transfer.message = "The export folder dialog could not open. Try again.".into(); cx.notify(); return;
        };
        let gate = Arc::new(WorkLibraryPublication::new());
        self.work.transfer.publication = Some(gate.clone()); self.work.transfer.choosing = true;
        self.work.transfer.message = "Choose a folder for the reviewed Work library.".into();
        cx.spawn_in(w, async move |view, cx| {
            let mut result = "Work export cancelled.".to_owned();
            loop {
                let step = view.update_in(cx, |v, w, cx| {
                    let current = v.work_transfer_current(&profile) && fence.load(Ordering::Acquire)
                        && v.work.transfer.review.as_ref().is_some_and(|r| Arc::ptr_eq(r, &review));
                    picker.poll(current, w, cx)
                });
                match step {
                    Ok(Choice::Selected(folder, grant)) => {
                        let source = profile.clone(); let reviewed = review.clone(); let live = fence.clone(); let publication = gate.clone();
                        let exported = cx.background_executor().spawn(async move {
                            WorkLibraryTransfer::export(source, &reviewed, &folder, &publication,
                                || live.load(Ordering::Acquire) && grant.is_current())
                        }).await;
                        result = match exported { Ok(name) => format!("Work library exported to {name}."),
                            Err(_) => "Work export could not be confirmed. A storage failure may leave an incomplete output; review the library and retry.".into() };
                        picker.finish();
                    }
                    Ok(Choice::Closed) | Err(_) => break,
                    Ok(Choice::Pending | Choice::Cancelled) => {}
                }
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            let _ = view.update_in(cx, |v, w, cx| {
                if !v.work.transfer.review.as_ref().is_some_and(|r| Arc::ptr_eq(r, &review)) { return; }
                let current = v.work_transfer_current(&profile);
                let focused = v.work.transfer.cancel_focus.as_ref().is_some_and(|h| h.is_focused(w))
                    || v.work.transfer.confirm_focus.as_ref().is_some_and(|h| h.is_focused(w));
                let scope = v.work.transfer.scope;
                v.work.transfer.revoke();
                if current { v.work.transfer.profile = Some(profile.clone()); v.work.transfer.message = result;
                    if focused && !super::super::native_composition() {
                        let target = v.work.transfer.scope_focus(scope);
                        if let Some(h)=target { h.focus(w,cx); }
                    } }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn work_transfer_modes_keep_existing_formats_and_separate_image_opt_in() {
        for (scope, version) in [(ExportScope::Standard,"v1"), (ExportScope::Text,"v2"),
            (ExportScope::Images,"v3"), (ExportScope::Webp,"v4")] {
            assert!(scope.label().contains(version));
        }
        assert!(!ExportScope::Standard.includes_inputs());
        assert!(ExportScope::Text.includes_inputs());
        assert!(!ExportScope::Text.includes_images());
        assert!(ExportScope::Images.includes_images());
        assert!(ExportScope::Webp.includes_images());
    }
    #[::core::prelude::v1::test]
    fn backup_pages_keep_an_ordered_opaque_cursor_chain() {
        assert!(valid_backup_cursors(&[None]));
        assert!(valid_backup_cursors(&[None,Some("opaque".into())]));
        assert!(!valid_backup_cursors(&[]));
        assert!(!valid_backup_cursors(&[Some("opaque".into())]));
        assert!(!valid_backup_cursors(&[None,None]));
    }
    #[::core::prelude::v1::test]
    fn backup_review_requires_exact_id_size_and_digest() {
        let row=("id".to_owned(),4,"digest".to_owned());
        assert!(reviewed_backup_matches(&row,"id",4,"digest"));
        assert!(!reviewed_backup_matches(&row,"other",4,"digest"));
        assert!(!reviewed_backup_matches(&row,"id",5,"digest"));
        assert!(!reviewed_backup_matches(&row,"id",4,"other"));
    }
    #[::core::prelude::v1::test]
    fn cancellation_reports_possible_incomplete_output() {
        assert!(cancelled_work_transfer(false).contains("No export was started"));
        assert!(cancelled_work_transfer(true).contains("incomplete folder may remain"));
    }
    #[::core::prelude::v1::test]
    fn review_errors_do_not_claim_a_specific_unverified_cause() {
        assert!(work_review_error(&ProfileError::InvalidRequest, true).contains("may be"));
        assert!(work_review_error(&ProfileError::MissingEntry, true).contains("standard review"));
        assert!(work_review_error(&ProfileError::IdentityChanged, true).contains("changed"));
    }
    #[::core::prelude::v1::test]
    fn revoking_transfer_cancels_pending_publication_and_clears_status() {
        let fence = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(WorkLibraryPublication::new());
        let mut transfer = Transfer::default();
        transfer.fence = Some(fence.clone());
        transfer.publication = Some(gate.clone());
        transfer.preparing = true;
        transfer.scope = ExportScope::Webp;
        transfer.backups = Some(vec![("id".into(),1,"digest".into())]);
        transfer.backup_next = Some("cursor".into());
        transfer.backup_cursors = vec![None];
        transfer.message = "old review".into();
        transfer.revoke();
        assert!(!fence.load(Ordering::Acquire));
        assert!(!gate.is_active());
        assert!(!transfer.preparing);
        assert_eq!(transfer.scope, ExportScope::Standard);
        assert!(transfer.backups.is_none());
        assert!(transfer.backup_next.is_none());
        assert!(transfer.backup_cursors.is_empty());
        assert!(transfer.message.is_empty());
    }
}
