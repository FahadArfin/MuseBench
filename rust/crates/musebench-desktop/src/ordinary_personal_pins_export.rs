use super::*;
use crate::platform_runtime::chosen::{Choice, Chooser, PersonalPinsExportFolder, PersonalPinsImport};
use musebench_platform::ordinary_profile::{PersonalPinsPublication, PortableMetaChatPins, SavedMetaChatPins};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct Transfer {
    review: Option<Arc<PortableMetaChatPins>>,
    profile: Option<Arc<OrdinaryProfile>>,
    fence: Option<Arc<AtomicBool>>,
    publication: Option<Arc<PersonalPinsPublication>>,
    choosing: bool,
    preparing: bool,
    message: String,
    review_focus: Option<FocusHandle>,
    confirm_focus: Option<FocusHandle>,
    cancel_focus: Option<FocusHandle>,
}
impl Transfer {
    pub(super) fn sync_profile(&mut self, profile: &Arc<OrdinaryProfile>) {
        if self.profile.as_ref().is_some_and(|held| !Arc::ptr_eq(held, profile)) {
            self.revoke();
        }
    }
    pub(super) fn revoke(&mut self) {
        if let Some(publication) = self.publication.take() { publication.cancel(); }
        if let Some(fence) = self.fence.take() { fence.store(false, Ordering::Release); }
        self.review = None;
        self.profile = None;
        self.choosing = false;
        self.preparing = false;
        self.message.clear();
    }
}
impl Drop for Transfer { fn drop(&mut self) { self.revoke(); } }

fn preview_error_message(error: &str) -> &'static str {
    match error {
        "cancelled" => "Pins file selection cancelled.",
        "invalid-copy" => "Choose an unchanged, locally stored pins JSON copy up to 2,000,000 bytes. Only account-bound chat titles, labels and paths are accepted.",
        "copy-changed" => "The selected pins copy changed or could not be read. Close the source, check file access, and choose it again. No export was made.",
        "missing" => "No local pinned chat file was found. Pin a chat in Personal, then retry the review.",
        "invalid" => "The local pinned chat file cannot be reviewed because its contents are invalid or too large. No export was made. Check the source data before retrying.",
        _ => "Local pins are unavailable or changed during review. Check access to the profile and retry. No export was made.",
    }
}

fn selected_copy_error(error: musebench_platform::ordinary_profile::ProfileError) -> &'static str {
    match error {
        musebench_platform::ordinary_profile::ProfileError::InvalidRequest => "invalid-copy",
        _ => "copy-changed",
    }
}

fn current_request(active: Option<&Arc<AtomicBool>>, request: &Arc<AtomicBool>) -> bool {
    active.is_some_and(|active| Arc::ptr_eq(active, request)) && request.load(Ordering::Acquire)
}

impl OrdinaryStartupView {
    fn review_personal_pins_export(&mut self, selected_copy: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Personal || self.busy() || self.closing || self.opening
            || self.personal_pins_export.choosing || self.personal_pins_export.preparing || !self.personal_pins_export_allowed() || native_composition()
            || !self.allow_native_navigation(window, cx) { return; }
        self.personal_pins_export.revoke();
        let picker = if selected_copy {
            match Chooser::<PersonalPinsImport>::open(window, cx) {
                Ok(picker) => Some(picker),
                Err(_) => {
                    self.personal_pins_export.message = "The pins file dialog could not open.".into();
                    cx.notify();
                    return;
                }
            }
        } else { None };
        let profile = self.saved.profile.clone();
        let fence = Arc::new(AtomicBool::new(true));
        self.personal_pins_export.profile = Some(profile.clone());
        self.personal_pins_export.fence = Some(fence.clone());
        self.personal_pins_export.preparing = true;
        self.personal_pins_export.message = if selected_copy {
            "Choose a private copy of meta-chat-pins.json for review."
        } else {
            "Reading local pins for review…"
        }.into();
        if self.personal_pins_export.review_focus.as_ref().is_some_and(|h| h.is_focused(window)) {
            if let Some(h) = &self.personal_pins_export.cancel_focus { h.focus(window, cx); }
        }
        cx.spawn_in(window, async move |view, cx| {
            let result = if let Some(mut picker) = picker {
                let mut result = Err("cancelled");
                loop {
                    let step = view.update_in(cx, |this, window, cx| {
                        let current = current_request(this.personal_pins_export.fence.as_ref(), &fence)
                            && this.section == Section::Personal && !this.closing && !this.opening
                            && this.personal_pins_export_allowed()
                            && Arc::ptr_eq(&profile, &this.saved.profile);
                        picker.poll(current, window, cx)
                    });
                    match step {
                        Ok(Choice::Selected(file, grant)) => {
                            let active = fence.clone();
                            result = cx.background_executor().spawn(async move {
                                let current = || active.load(Ordering::Acquire) && grant.is_current();
                                if !current() { return Err("cancelled"); }
                                let reviewed = PortableMetaChatPins::review_selected_copy(file)
                                    .map_err(selected_copy_error)?;
                                if !current() { return Err("cancelled"); }
                                Ok(reviewed)
                            }).await;
                            picker.finish();
                        }
                        Ok(Choice::Cancelled) if picker.failed() => result = Err("invalid-copy"),
                        Ok(Choice::Pending | Choice::Cancelled) => {}
                        Ok(Choice::Closed) | Err(_) => break,
                    }
                    cx.background_executor().timer(Duration::from_millis(35)).await;
                }
                result
            } else {
                let source = profile.clone();
                cx.background_executor().spawn(async move {
                    SavedMetaChatPins::open(source).map_err(|_| "unavailable").and_then(|pins| pins.preview_portable())
                }).await
            };
            let _ = view.update_in(cx, |this, window, cx| {
                let same_request = this.personal_pins_export.fence.as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &fence));
                if !same_request { return; }
                let current = current_request(this.personal_pins_export.fence.as_ref(), &fence)
                    && this.section == Section::Personal
                    && !this.closing && !this.opening && this.personal_pins_export_allowed()
                    && Arc::ptr_eq(&profile, &this.saved.profile);
                if !current { this.personal_pins_export.revoke(); cx.notify(); return; }
                this.personal_pins_export.preparing = false;
                let cancel_focused = this.personal_pins_export.cancel_focus.as_ref().is_some_and(|h| h.is_focused(window));
                match result {
                    Ok(review) => {
                        this.personal_pins_export.review = Some(Arc::new(review));
                        this.personal_pins_export.message.clear();
                        if cancel_focused && !native_composition() {
                            if let Some(h) = &this.personal_pins_export.confirm_focus { h.focus(window, cx); }
                        }
                    }
                    Err(error) => {
                        this.personal_pins_export.revoke();
                        this.personal_pins_export.profile = Some(profile.clone());
                        this.personal_pins_export.message = preview_error_message(error).into();
                        if cancel_focused && !native_composition() {
                            if let Some(h) = &this.personal_pins_export.review_focus { h.focus(window, cx); }
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn export_personal_pins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Personal || self.busy() || self.closing || self.opening
            || self.personal_pins_export.choosing || self.personal_pins_export.preparing || !self.personal_pins_export_allowed() || native_composition()
            || !self.allow_native_navigation(window, cx) { return; }
        let (Some(review), Some(profile), Some(fence)) = (self.personal_pins_export.review.clone(),
            self.personal_pins_export.profile.clone(), self.personal_pins_export.fence.clone()) else { return; };
        if !Arc::ptr_eq(&profile, &self.saved.profile) || !fence.load(Ordering::Acquire) { self.personal_pins_export.revoke(); return; }
        let Ok(mut picker) = Chooser::<PersonalPinsExportFolder>::open(window, cx) else {
            self.personal_pins_export.message = "The export folder dialog could not open.".into(); cx.notify(); return;
        };
        let publication = Arc::new(PersonalPinsPublication::new());
        self.personal_pins_export.publication = Some(publication.clone());
        self.personal_pins_export.choosing = true;
        self.personal_pins_export.message = "Choose a folder for the reviewed local pins.".into();
        cx.spawn_in(window, async move |view, cx| {
            let mut result = "Personal pins export cancelled.".to_owned();
            loop {
                let step = view.update_in(cx, |this, window, cx| {
                    let current = this.section == Section::Personal && !this.closing && !this.opening
                        && this.personal_pins_export_allowed()
                        && Arc::ptr_eq(&profile, &this.saved.profile)
                        && this.personal_pins_export.review.as_ref().is_some_and(|r| Arc::ptr_eq(r, &review))
                        && fence.load(Ordering::Acquire);
                    picker.poll(current, window, cx)
                });
                match step {
                    Ok(Choice::Selected(folder, grant)) => {
                        let source_profile = profile.clone();
                        let source_review = review.clone();
                        let active = fence.clone();
                        let gate = publication.clone();
                        let exported = cx.background_executor().spawn(async move {
                            SavedMetaChatPins::open(source_profile).and_then(|pins|
                                pins.export_portable(&source_review, &folder, &gate, || active.load(Ordering::Acquire) && grant.is_current()))
                        }).await;
                        result = match exported {
                            Ok(name) => format!("Personal pins exported to {name}."),
                            Err(_) => "Personal pins export could not be confirmed. Review the current pins and try again.".into(),
                        };
                        picker.finish();
                    }
                    Ok(Choice::Closed) | Err(_) => break,
                    Ok(Choice::Pending | Choice::Cancelled) => {}
                }
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            let _ = view.update_in(cx, |this, window, cx| {
                if this.personal_pins_export.review.as_ref().is_some_and(|r| Arc::ptr_eq(r, &review)) {
                    let current = this.section == Section::Personal && !this.closing && !this.opening
                        && this.personal_pins_export_allowed() && Arc::ptr_eq(&profile, &this.saved.profile);
                    let transfer_focused = this.personal_pins_export.cancel_focus.as_ref().is_some_and(|h| h.is_focused(window))
                        || this.personal_pins_export.confirm_focus.as_ref().is_some_and(|h| h.is_focused(window));
                    this.personal_pins_export.revoke();
                    if current {
                        if transfer_focused && !native_composition() {
                            if let Some(h) = &this.personal_pins_export.review_focus { h.focus(window, cx); }
                        }
                        this.personal_pins_export.profile = Some(profile.clone());
                        this.personal_pins_export.message = result;
                    }
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    fn cancel_personal_pins_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.personal_pins_export.publication.as_ref().is_some_and(|gate| !gate.cancel()) {
            self.personal_pins_export.message = "The export has started publishing and can no longer be cancelled. Waiting for its result.".into();
        } else {
            let focused = self.personal_pins_export.cancel_focus.as_ref().is_some_and(|h| h.is_focused(window));
            self.personal_pins_export.revoke();
            if focused && !native_composition() {
                if let Some(h) = &self.personal_pins_export.review_focus { h.focus(window, cx); }
            }
        }
        cx.notify();
    }

    pub(super) fn personal_pins_export_controls(&mut self, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        if self.personal_pins_export.review_focus.is_none() {
            self.personal_pins_export.review_focus = Some(cx.focus_handle());
            self.personal_pins_export.confirm_focus = Some(cx.focus_handle());
            self.personal_pins_export.cancel_focus = Some(cx.focus_handle());
        }
        let state = &self.personal_pins_export;
        let mut panel = div().id("ordinary.personal.pins.export").role(Role::Group)
            .aria_label("Local pinned chats export").flex().flex_col().gap_1()
            .child("Local pinned chats export")
            .child("The export contains locally stored pinned chat titles and paths across all account-bound pin groups, including groups for accounts that are currently signed out. It excludes provider sessions and sign-in data. Store it privately.");
        if let Some(review) = &state.review {
            if review.is_selected_copy() {
                panel = panel.child("The reviewed copy is held in memory. Export creates a new migration folder without changing this profile. Use the profile chooser to review it for a new profile.")
                    .child(format!("Selected file SHA-256 {}", review.basis));
            }
            panel = panel.child(format!("Reviewed {} account-bound groups and {} pinned chats.", review.account_count, review.pin_count))
                .child(Button::new("ordinary.personal.pins.export.confirm").track_focus(state.confirm_focus.as_ref().unwrap()).label("Choose folder and export reviewed pins")
                    .on_activate(busy || state.choosing, cx.listener(|this, _, w, cx| this.export_personal_pins(w, cx))))
                .child(Button::new("ordinary.personal.pins.export.cancel").track_focus(state.cancel_focus.as_ref().unwrap()).label("Cancel pins export")
                    .on_activate(false, cx.listener(|this, _, w, cx| this.cancel_personal_pins_export(w, cx))));
        } else if state.preparing {
            panel = panel.child(Button::new("ordinary.personal.pins.export.cancel").track_focus(state.cancel_focus.as_ref().unwrap()).label("Cancel pins review")
                .on_activate(false, cx.listener(|this, _, w, cx| this.cancel_personal_pins_export(w, cx))));
        } else {
            panel = panel.child(Button::new("ordinary.personal.pins.export.review").track_focus(state.review_focus.as_ref().unwrap()).label("Review local pins export")
                .on_activate(busy, cx.listener(|this, _, w, cx| this.review_personal_pins_export(false, w, cx))))
                .child("Moving from another installation? Select a separate local copy of meta-chat-pins.json. Keep your original profile closed and unchanged.")
                .child(Button::new("ordinary.personal.pins.export.copy").label("Review copied pins file…")
                    .on_activate(busy, cx.listener(|this, _, w, cx| this.review_personal_pins_export(true, w, cx))));
        }
        if state.profile.as_ref().is_some_and(|profile| Arc::ptr_eq(profile, &self.saved.profile))
            && !state.message.is_empty() { panel = panel.child(div().id("ordinary.personal.pins.export.status").role(Role::Status).child(state.message.clone())); }
        panel.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn preview_errors_give_safe_actionable_guidance() {
        use musebench_platform::ordinary_profile::ProfileError;
        assert_eq!(selected_copy_error(ProfileError::InvalidRequest), "invalid-copy");
        assert_eq!(selected_copy_error(ProfileError::IdentityChanged), "copy-changed");
        assert!(preview_error_message("copy-changed").contains("choose it again"));
        assert!(preview_error_message("missing").contains("Pin a chat"));
        assert!(preview_error_message("invalid").contains("invalid or too large"));
        assert!(preview_error_message("unavailable").contains("retry"));
        assert_eq!(preview_error_message("sensitive raw detail"), preview_error_message("unavailable"));
    }
    #[::core::prelude::v1::test]
    fn revoking_review_invalidates_inflight_export() {
        let fence = Arc::new(AtomicBool::new(true));
        let mut transfer = Transfer::default();
        transfer.fence = Some(fence.clone());
        transfer.choosing = true;
        transfer.message = "old profile error".into();
        transfer.revoke();
        assert!(!fence.load(Ordering::Acquire));
        assert!(!transfer.choosing);
        assert!(transfer.message.is_empty());
        assert!(transfer.review.is_none());
    }
    #[::core::prelude::v1::test]
    fn preview_completion_requires_the_live_original_request() {
        let request = Arc::new(AtomicBool::new(true));
        let replacement = Arc::new(AtomicBool::new(true));
        assert!(current_request(Some(&request), &request));
        assert!(!current_request(Some(&replacement), &request));
        assert!(!current_request(None, &request));
        request.store(false, Ordering::Release);
        assert!(!current_request(Some(&request), &request));
    }
    #[::core::prelude::v1::test]
    fn dropping_view_invalidates_inflight_export() {
        let fence = Arc::new(AtomicBool::new(true));
        let mut transfer = Transfer::default();
        transfer.fence = Some(fence.clone());
        drop(transfer);
        assert!(!fence.load(Ordering::Acquire));
    }
}
