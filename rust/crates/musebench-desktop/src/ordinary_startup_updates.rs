use super::*;
use crate::ordinary_payload::OrdinaryPayload;
use musebench_public_web::releases::{native_channel, CheckError};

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
    result: Option<Result<[u16;4], CheckError>>,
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
                .child("Windows x64 Â· Muse CLI")
                .child("MuseBench is independent. Meta provides sign-in and model access.")
                .child(Button::new("ordinary.settings.about.docs").label("Muse documentation â†—")
                    .on_activate(self.busy(), cx.listener(|view, _, w, cx| {
                        if !view.busy() && !view.closing && w.is_visible() && w.is_window_active() {
                            cx.open_url("https://dev.meta.ai/docs/muse-code");
                        }
                    })))
                .child(Button::new("ordinary.settings.about.issue").label("Prepare issue draftâ€¦")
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
        #[cfg(windows)]
        let installed = windows::ApplicationModel::Package::Current()
            .and_then(|package| package.Id())
            .and_then(|id| id.Version())
            .ok().map(|v| [v.Major, v.Minor, v.Build, v.Revision]);
        #[cfg(not(windows))]
        let installed: Option<[u16;4]> = None;
        let status = match installed {
            Some([a,b,c,_]) => format!("MuseBench {a}.{b}.{c} · Windows App Installer"),
            None => "Portable preview · Native Windows updates".to_owned(),
        };
        panel = panel.child(div().id("ordinary.settings.updates.native-status").role(Role::Status).child(status))
            .child(Button::new("ordinary.settings.updates.check").rounded_full()
                .label(if self.updates.checking { "Checking…" } else { "Check for updates" })
                .on_activate(self.updates.checking || self.closing, cx.listener(|this, _, _, cx| this.check_releases(cx))));
        if let Some(result) = &self.updates.result {
            let status = match result {
                Ok(version) if installed.is_some_and(|v| v >= *version) => "You're up to date.".to_owned(),
                Ok([a,b,c,_]) => format!("MuseBench {a}.{b}.{c} available"),
                Err(CheckError::RateLimited) => "GitHub is busy. Try again later.".into(),
                Err(CheckError::Unavailable) => "Native update channel unavailable.".into(),
                Err(CheckError::Invalid) => "Could not verify the native listing.".into(),
            };
            panel = panel.child(div().id("ordinary.settings.updates.result").role(Role::Status).child(status));
            if result.as_ref().is_ok_and(|next| installed.is_none_or(|v| v < *next)) {
                panel = panel.child(Button::new("ordinary.settings.updates.download").rounded_full()
                    .label(if installed.is_some() { "Download update" } else { "Get Windows installer" })
                    .on_activate(native_view.work_active || self.closing, cx.listener(|view, _, w, cx| {
                        if !view.busy() && !view.temporary_chat.busy() && !view.closing && w.is_window_active() {
                            cx.open_url(native_channel::INSTALLER);
                        }
                    })))
                    .child(if native_view.work_active { "Finish active work before updating." }
                        else { "Open MuseBench.appinstaller to continue in Windows." });
            }
        }
        if let Some(at) = &self.updates.checked { panel = panel.child(format!("Last checked {at}")); }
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
            native_channel::check()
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
