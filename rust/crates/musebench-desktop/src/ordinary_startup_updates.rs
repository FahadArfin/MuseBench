use super::*;
use crate::ordinary_payload::OrdinaryPayload;
use musebench_public_web::releases::{check_published_release, CheckError};

#[path = "ordinary_release_evidence.rs"]
mod evidence;
#[cfg(windows)]
#[path = "ordinary_local_update_feed.rs"]
mod local_feed;

#[derive(Default)]
pub(super) struct Updates {
    show_about: bool,
    show_updates: bool,
    checking: bool,
    result: Option<Result<evidence::Published, CheckError>>,
    checked: Option<String>,
    native: musebench_platform::native_updates::NativeUpdateOwner,
    #[cfg(windows)]
    local_feed: Option<local_feed::FeedPane>,
}
impl OrdinaryStartupView {
    pub(super) fn native_update_settings(&self, category:Option<&str>, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().items_start().gap_3();
        if category.is_none() { panel=panel.child(Button::new("ordinary.settings.about").label(if self.updates.show_about { "Hide About MuseBench" } else { "About MuseBench" })
                .on_activate(false, cx.listener(|this, _, _, cx| { this.updates.show_about = !this.updates.show_about; cx.notify(); })));
        }
        if category==Some("about") || category.is_none() && self.updates.show_about {
            panel = panel.child(format!("Native version {}", env!("CARGO_PKG_VERSION")))
                .child("Windows x64 · Muse CLI")
                .child("MuseBench is independent. Meta provides sign-in and model access.")
                .child(Button::new("ordinary.settings.about.docs").label("Muse documentation ↗")
                    .on_activate(self.busy(), cx.listener(|view, _, w, cx| {
                        if !view.busy() && !view.closing && w.is_visible() && w.is_window_active() {
                            cx.open_url("https://dev.meta.ai/docs/muse-code");
                        }
                    })))
                .child(Button::new("ordinary.settings.about.issue").label("Prepare issue draft…")
                    .on_activate(self.busy(), cx.listener(|view, _, w, cx| {
                        match view.prepare_local_feedback("", w, cx) {
                            Ok(()) => view.focus_local_feedback(w, cx),
                            Err(message) => { view.status = message.into(); cx.notify(); }
                        }
                    })));
            if let OrdinaryPayload::Native(package) = &self.saved.inputs {
                if category.is_some() {
                    panel = panel.child(Button::new("ordinary.settings.build").ghost()
                        .label(if self.updates.show_about { "Hide build details" } else { "Build details" })
                        .on_activate(false, cx.listener(|this, _, _, cx| {
                            this.updates.show_about = !this.updates.show_about;
                            cx.notify();
                        })));
                    if !self.updates.show_about { return panel; }
                }
                panel = panel.child("Local portable distribution")
                    .child(format!("Source commit {}", package.source_commit()))
                    .child(format!("Package manifest SHA-256 {}", package.manifest_sha256()))
                    .child(format!("Executable SHA-256 {}", package.executable_sha256()));
            }
        }
        if category==Some("about"){ return panel; }
        if category.is_none() { panel = panel.child(Button::new("ordinary.settings.updates").label(if self.updates.show_updates { "Hide updates" } else { "Updates" })
            .on_activate(false, cx.listener(|this, _, _, cx| { this.updates.show_updates = !this.updates.show_updates; cx.notify(); })));
        }
        if category.is_none() && !self.updates.show_updates { return panel; }
        let native_view = self.updates.native.view(self.busy() || self.temporary_chat.busy());
        let native_status = match native_view.status {
            musebench_platform::native_updates::NativeUpdateStatus::NoConfiguredChannel => "Portable build · No signed update channel configured.",
        };
        panel = panel.child(div().id("ordinary.settings.updates.native-status").role(Role::Status).child(native_status))
            .child("GitHub · FahadArfin/MuseBench")
            .child(Button::new("ordinary.settings.updates.check").rounded_full().label(if self.updates.checking { "Checking published releases…" } else { "Check published releases" })
                .on_activate(self.updates.checking || self.closing, cx.listener(|this, _, _, cx| this.check_releases(cx))));
        if native_view.work_active {
            panel = panel.child("Active work would need to finish before an update could be prepared.");
        }
        if let Some(at) = &self.updates.checked { panel = panel.child(format!("Last checked {at}")); }
        if let Some(result) = &self.updates.result {
            let status = match result {
                Ok(v) => format!("Latest public release v{}",v.version),
                Err(CheckError::RateLimited) => "GitHub declined the anonymous check. Try again later.".into(),
                Err(CheckError::Unavailable) => "The official release listing could not be reached or is unavailable.".into(),
                Err(CheckError::Invalid) => "The published release metadata could not be verified.".into(),
            };
            panel = panel.child(div().id("ordinary.settings.updates.result").role(Role::Status).child(status));
            if let Ok(version) = result {
                if let Some(date)=&version.published_at { panel=panel.child(format!("Published {date}")); }
                if !version.notes.is_empty() { panel=panel.child(div().id("ordinary.settings.updates.notes").child(version.notes.clone())); }
                if let Some(commit) = &version.source_commit {
                    panel = panel.child(format!("Release manifest source commit {commit}"));
                    if !version.windows.is_empty() { panel = panel.child("Windows x64 installers listed in the release manifest"); }
                    for file in &version.windows { panel = panel.child(file.clone()); }
                } else {
                    panel = panel.child("The listing has no hash-bound release manifest.");
                }
            }
        }
        #[cfg(windows)]
        if matches!(&self.saved.inputs, OrdinaryPayload::Native(_)) { panel = panel.child(self.local_update_controls(cx)); }
        panel
    }
    fn check_releases(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.updates.checking || self.section != Section::Appearance || (!self.updates.show_updates && self.selected_settings_category()!=Some("updates")) ||
            !matches!(&self.saved.inputs, OrdinaryPayload::Native(_)) { return; }
        self.updates.checking = true;
        self.updates.result = None;
        self.updates.checked = None;
        let job = cx.background_executor().spawn(async {
            check_published_release().and_then(|r| evidence::verify(r).map_err(|_| CheckError::Invalid))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this,cx| {
                this.updates.checking = false;
                this.updates.result = Some(result);
                this.updates.checked = Some(chrono::Local::now().format("%Y-%m-%d %H:%M:%S %:z").to_string());
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
