use super::*;
use crate::platform_runtime::chosen::{Choice, Chooser, SitesExportFolder};
use musebench_platform::ordinary_profile::export_portable_sites;
use std::sync::atomic::{AtomicBool, Ordering};

fn export_success(stage: &str) -> String {
    format!("Export saved — {stage}. To import, reopen the native profile chooser, select this exact stage folder inside the export, and choose Migrate a reviewed snapshot to a separate native profile.")
}

#[::core::prelude::v1::test]
fn export_receipt_identifies_the_stage_for_import() {
    let receipt = export_success("MuseBench-Sites-example\\stages\\stage-example");
    assert!(receipt.contains("MuseBench-Sites-example\\stages\\stage-example"));
    assert!(receipt.contains("exact stage folder"));
    assert!(receipt.contains("separate native profile"));
}

#[derive(Default)]
pub(super) struct ExportUi {
    review: bool,
    fence: Option<Arc<AtomicBool>>,
    message: String,
}
impl ExportUi {
    pub(super) fn reviewing(&self) -> bool { self.review }
    fn cancel_pending(&mut self) {
        if let Some(fence) = &self.fence { fence.store(false, Ordering::Release); }
        self.message = "Cancelling export. If a folder was selected, check it before trying again.".into();
    }
    pub(super) fn revoke(&mut self) {
        if let Some(fence) = self.fence.take() {
            fence.store(false, Ordering::Release);
        }
        self.review = false;
    }
}
impl Drop for ExportUi {
    fn drop(&mut self) { self.revoke(); }
}

impl OrdinaryStartupView {
    fn sites_export_ready(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        cfg!(feature = "standalone") && !self.busy() && self.section == Section::Sites && !self.opening && !self.closing
            && !self.has_full_view() && self.sites.as_ref().is_some_and(|sites| {
                !sites.released && !sites.preview.active() && !sites.generation.active()
                    && sites.launch.current.is_none() && sites.launch.ticket.is_none()
                    && !sites.launch.dirty(w, cx) && !sites.ui.composing(w, cx)
                    && sites.ui.can_export_saved(cx)
            })
    }
    fn review_sites_export(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.site_actions_blocked() || !self.sites_export_ready(w, cx) { return; }
        let sites = self.sites.as_mut().unwrap();
        sites.export.review = true;
        sites.export.fence = Some(Arc::new(AtomicBool::new(true)));
        sites.export.message.clear();
        cx.notify();
    }
    fn choose_sites_export_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sites_export_ready(w, cx) { return; }
        let Some(sites) = &mut self.sites else { return; };
        let Some(fence) = sites.export.fence.clone().filter(|fence|
            sites.export.review && fence.load(Ordering::Acquire)) else { return; };
        // Revoke immediately, then wait off the GPUI thread for the old worker
        // to release its retained storage before opening a destination chooser.
        let Ok((worker,release_token)) = sites.owner.begin_export_release() else {
            sites.export.message="A previous Sites worker is still stopping. Try again after it finishes.".into();
            cx.notify(); return;
        };
        sites.ui.export_pending = true;
        sites.export.message = "Finishing the current Sites worker before export…".into();
        let profile = self.saved.profile.clone();
        let generation = self.saved.generation.clone();
        cx.spawn_in(w, async move |this, cx| {
            let stopped = cx.background_executor().spawn(async move {
                worker.map_or(true, |handle| handle.join().is_ok())
            }).await;
            let opened = this.update_in(cx, |view,w,cx| {
                let same_profile = Arc::ptr_eq(&profile,&view.saved.profile);
                let current = same_profile && view.saved.generation==generation
                    && view.section==Section::Sites && !view.closing && !view.opening
                    && fence.load(Ordering::Acquire);
                let Some(sites)=view.sites.as_mut() else { return None; };
                if !Arc::ptr_eq(&sites.profile,&profile) || !sites.owner.owns_export_release(&release_token) { return None; }
                let same_owner = sites.export.fence.as_ref().is_some_and(|held|Arc::ptr_eq(held,&fence));
                if !same_owner {
                    if stopped { sites.owner.finish_export_release(&release_token); }
                    else { sites.released=true; }
                    cx.notify(); return None;
                }
                if !stopped {
                    sites.export.revoke(); sites.ui.export_pending=false; sites.released=true;
                    sites.export.message="The Sites worker did not stop cleanly. Reopen Sites before exporting.".into();
                    cx.notify(); return None;
                }
                if !current || sites.released || !sites.ui.export_pending || !sites.export.review {
                    if !fence.load(Ordering::Acquire) {
                        sites.export.message = "Export cancelled before selecting a folder.".into();
                    }
                    sites.owner.finish_export_release(&release_token); sites.export.revoke(); sites.ui.export_pending=false;
                    cx.notify(); return None;
                }
                match Chooser::<SitesExportFolder>::open(w,cx) {
                    Ok(chooser)=>{sites.export.message="Choose a folder for the portable Sites export.".into();cx.notify();Some(chooser)},
                    Err(_)=>{sites.owner.finish_export_release(&release_token);sites.export.revoke();sites.ui.export_pending=false;
                        sites.export.message="The Sites export folder dialog could not open.".into();cx.notify();None}
                }
            }).ok().flatten();
            let Some(mut chooser)=opened else { return; };
            let mut message = "Sites export cancelled.".to_owned();
            loop {
                let step = this.update_in(cx, |view, w, cx| {
                    let current = view.section == Section::Sites && !view.closing && !view.opening
                        && Arc::ptr_eq(&profile, &view.saved.profile) && view.saved.generation == generation
                        && fence.load(Ordering::Acquire)
                        && view.sites.as_ref().is_some_and(|sites| !sites.released
                            && sites.ui.export_pending && sites.export.review
                            && sites.export.fence.as_ref().is_some_and(|held| Arc::ptr_eq(held, &fence)));
                    chooser.poll(current, w, cx)
                });
                match step {
                    Ok(Choice::Selected(folder, grant)) => {
                        let source = profile.clone();
                        let current = fence.clone();
                        let result = cx.background_executor().spawn(async move {
                            export_portable_sites(source, &folder,
                                || current.load(Ordering::Acquire) && grant.is_current(),
                                Instant::now() + Duration::from_secs(120))
                        }).await;
                        message = match result {
                            Ok(name) => export_success(&name),
                            Err(_) => "The Sites export could not be confirmed. Check the chosen folder before trying again.".into(),
                        };
                        chooser.finish();
                    }
                    Ok(Choice::Cancelled) if chooser.failed() => {
                        message = "The selected export folder could not be verified.".into();
                    }
                    Ok(Choice::Closed) | Err(_) => break,
                    Ok(Choice::Pending | Choice::Cancelled) => {}
                }
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            fence.store(false, Ordering::Release);
            let _ = this.update(cx, |view, cx| {
                let current = Arc::ptr_eq(&profile,&view.saved.profile) && view.saved.generation==generation
                    && view.section==Section::Sites && !view.closing && !view.opening;
                if let Some(sites) = &mut view.sites {
                    if Arc::ptr_eq(&sites.profile,&profile) && sites.owner.owns_export_release(&release_token) {
                        sites.owner.finish_export_release(&release_token);
                        if sites.export.fence.as_ref().is_some_and(|held| Arc::ptr_eq(held, &fence)) {
                            sites.export.revoke();
                            sites.ui.export_pending = false;
                            if current { sites.export.message = message; }
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn site_export_button(&self, cx: &mut Context<Self>) -> Div {
        if !cfg!(feature = "standalone") { return div(); }
        let Some(sites) = &self.sites else { return div(); };
        let blocked = self.site_actions_blocked() || self.preview_active() || self.busy()
            || sites.launch.ticket.is_some() || !sites.ui.can_export_saved(cx);
        let mut panel = div().flex().flex_col().gap_1()
            .child(Button::new("ordinary.sites.export.review").label("Review portable Sites export")
                .on_activate(blocked, cx.listener(|view, _, w, cx| view.review_sites_export(w,cx))));
        if !sites.export.message.is_empty() {
            panel = panel.child(div().id("ordinary.sites.export.status").role(Role::Status)
                .child(sites.export.message.clone()));
        }
        panel
    }
    pub(super) fn site_export_panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sites = self.sites.as_ref().unwrap();
        let pending = sites.ui.export_pending;
        let mut panel = div().id("ordinary.sites.export").size_full().overflow_y_scroll()
            .flex().flex_col().gap_2()
            .child(div().id("ordinary.sites.export.heading").role(Role::Heading)
                .child("Review portable Sites export"))
            .child("Export all saved local sites to a new folder, including draft and version bundles, captured source assets and site-building conversations.")
            .child("Leave the export in its original location. Import checks the folder path and file identities. A snapshot can contain up to 64 MiB, and the export folder also holds local working copies.")
            .child(div().id("ordinary.sites.export.privacy").role(Role::Heading)
                .child("Private data in this export"))
            .child("The saved generation controller database is copied with its history. It may contain prompts, responses, command and file-change history, source images, local project paths, and historical runtime or session identifiers.")
            .child("Site content and generation history may also contain sensitive information you or Muse entered. Treat the entire export folder, including its working copies, as private. Choose a folder you trust and share it only with people authorized to see this data.")
            .child("Includes saved local launch preferences when available: planned audience, custom domain, discoverability and a valid selected version. These are local planning values.")
            .child("The export includes saved site bundles and generation dependencies, not a complete copy of your original workspace. Unmanaged workspace files and unsaved editor changes stay behind. Compare your original project with the imported site and separately retain any files you still need.")
            .child("Imported working copies are separate from the original project. The export does not read the hosting credential store; import carries no hosting connection or publishing authority. Review the imported launch preferences before publishing.")
            .child("Choose folder and export to confirm that you understand the private data included and want to save this complete local Sites snapshot.");
        if !sites.export.message.is_empty() {
            panel = panel.child(div().id("ordinary.sites.export.status").role(Role::Status)
                .child(sites.export.message.clone()));
        }
        panel.child(Button::new("ordinary.sites.export.choose").label("Choose folder and export")
            .on_activate(pending || self.closing || self.opening || !sites.ui.can_export_saved(cx),
                cx.listener(|view, _, w, cx| view.choose_sites_export_folder(w,cx))))
            .child(Button::new("ordinary.sites.export.cancel").label("Cancel export")
                .on_activate(false, cx.listener(|view, _, _, cx| {
                    if let Some(sites) = &mut view.sites {
                        if sites.ui.export_pending { sites.export.cancel_pending(); }
                        else { sites.export.revoke(); }
                        cx.notify();
                    }
                })))
    }
}

#[::core::prelude::v1::test]
fn cancelling_pending_export_keeps_owner_identity_until_cleanup() {
    let fence = Arc::new(AtomicBool::new(true));
    let mut export = ExportUi { review: true, fence: Some(fence.clone()), message: String::new() };
    export.cancel_pending();
    assert!(!fence.load(Ordering::Acquire));
    assert!(export.review);
    assert!(export.fence.as_ref().is_some_and(|held| Arc::ptr_eq(held, &fence)));
    export.revoke();
    assert!(export.fence.is_none());
    assert!(!export.review);
}
