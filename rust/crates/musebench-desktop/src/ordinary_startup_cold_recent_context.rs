use super::*;
use musebench_platform::ordinary_profile::{ColdComposerError, OrdinaryProfile, SavedOfflineRecentContext, SavedRecentContextChange};

#[derive(Default)]
pub(super) struct OfflineUi {
    owner: Option<Selection>,
    profile: Option<Arc<OrdinaryProfile>>,
    review: Option<SavedOfflineRecentContext>,
    notice: String,
    unknown: bool,
}
fn same_recent_profile<T>(held: Option<&Arc<T>>, current: &Arc<T>) -> bool {
    held.is_some_and(|profile| Arc::ptr_eq(profile, current))
}
impl OfflineUi {
    pub(super) fn reviewing(&self) -> bool { self.review.is_some() }
}

impl OrdinaryStartupView {
    pub(super) fn cold_recent_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let ui = &self.local_cli.cold_recent;
        let mut panel = div().flex().flex_col().gap_1();
        if !ui.notice.is_empty() { panel = panel.child(ui.notice.clone()); }
        if let Some(review) = ui.review.as_ref().filter(|_| ui.owner.as_ref() == self.cli_target().as_ref()
            && same_recent_profile(ui.profile.as_ref(), &self.saved.profile)) {
            panel = panel.child(format!("Saved excerpts: {}. Automatic preparation: {}.",
                if review.staged() { "included" } else { "not included" },
                if review.auto_prepare() { "on" } else { "off" }));
            let section = review.section();
            if let Some(text) = section.as_ref() { panel = panel.child((*text).to_owned()); }
            if !review.has_saved_session() {
                panel = panel.child("Preparing excerpts requires a saved native session with a completed compaction.");
            }
            for count in [2usize, 4, 8] {
                panel = panel.child(Button::new(SharedString::from(format!("ordinary.recent.cold.prepare.{count}")))
                    .label(format!("Prepare {count} recent messages"))
                    .on_activate(busy || ui.unknown || review.staged() || !review.has_saved_session(),
                        cx.listener(move |this, _, _, cx| this.change_cold_recent(SavedRecentContextChange::Prepare(count), cx))));
            }
            if section.is_some() && !review.staged() {
                panel = panel.child(Button::new("ordinary.recent.cold.stage").label("Include reviewed excerpts")
                    .on_activate(busy || ui.unknown, cx.listener(|this, _, _, cx| this.change_cold_recent(SavedRecentContextChange::Stage, cx))));
            }
            if review.staged() {
                panel = panel.child(Button::new("ordinary.recent.cold.remove")
                    .label("Remove excerpts from next message")
                    .on_activate(busy || ui.unknown, cx.listener(|this, _, _, cx| {
                        this.change_cold_recent(SavedRecentContextChange::Remove, cx)
                    })));
            }
            let automatic = review.auto_prepare();
            panel = panel.child("Automatic preparation applies after eligible completed turns. Preparation requires a completed compaction in the saved session.")
                .child(Button::new("ordinary.recent.cold.preference")
                    .label(if automatic { "Turn automatic preparation off" } else { "Turn automatic preparation on" })
                    .on_activate(busy || ui.unknown, cx.listener(move |this, _, _, cx| this.change_cold_recent(SavedRecentContextChange::AutoPrepare(!automatic), cx))));
            if review.staged() && review.auto_prepare() {
                panel = panel.child("Clear the saved inclusion and turn off automatic preparation? The prepared text and conversation remain saved.")
                    .child(Button::new("ordinary.recent.cold.clear").label("Clear these saved settings")
                        .on_activate(busy || ui.unknown, cx.listener(|this, _, _, cx| this.clear_cold_recent(cx))));
            }
            return panel.child(Button::new("ordinary.recent.cold.cancel").label("Close excerpt review")
                .on_activate(busy, cx.listener(|this, _, _, cx| { this.local_cli.cold_recent = Default::default(); cx.notify(); })));
        }
        panel.child(Button::new("ordinary.recent.cold.review").label("Review saved excerpt settings")
            .on_activate(busy || ui.unknown, cx.listener(|this, _, _, cx| this.open_cold_recent(cx))))
    }

    fn change_cold_recent(&mut self, change: SavedRecentContextChange, cx: &mut Context<Self>) {
        if self.local_cli.running || self.local_cli.cold_recent.unknown { return; }
        let Some(owner) = self.cli_target() else { return; };
        if self.local_cli.cold_recent.owner.as_ref() != Some(&owner)
            || !same_recent_profile(self.local_cli.cold_recent.profile.as_ref(), &self.saved.profile) { return; }
        let Some(mut review) = self.local_cli.cold_recent.review.take() else { return; };
        let expected_profile = self.saved.profile.clone();
        self.local_cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let result = review.change(change, Instant::now() + Duration::from_secs(8));
            (review, result)
        });
        cx.spawn(async move |this, cx| {
            let (review, result) = job.await;
            let _ = this.update(cx, |this, cx| {
                this.local_cli.running = false;
                if this.cli_target().as_ref() != Some(&owner)
                    || !Arc::ptr_eq(&expected_profile, &this.saved.profile) { cx.notify(); return; }
                match result {
                    Ok(()) => { this.local_cli.cold_recent.review = Some(review); this.local_cli.cold_recent.notice = "Saved excerpts updated.".into(); }
                    Err(ColdComposerError::Unknown) => { this.local_cli.cold_recent.unknown = true; this.local_cli.cold_recent.notice = "The change could not be confirmed. Reopen this chat before retrying.".into(); }
                    Err(_) => this.local_cli.cold_recent.notice = "The saved session or excerpts changed. Review again.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn open_cold_recent(&mut self, cx: &mut Context<Self>) {
        if self.local_cli.running || self.local_cli.cold_recent.unknown { return; }
        let Some(owner) = self.cli_target() else { return; };
        let Some(task) = owner.task_id.clone() else { return; };
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let project = owner.project_id.clone();
        self.local_cli.running = true;
        let job = cx.background_executor().spawn(async move {
            SavedOfflineRecentContext::open(profile, &project, &task, Instant::now() + Duration::from_secs(8))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.local_cli.running = false;
                if this.cli_target().as_ref() != Some(&owner)
                    || !Arc::ptr_eq(&expected_profile, &this.saved.profile) { cx.notify(); return; }
                this.local_cli.cold_recent.owner = Some(owner);
                this.local_cli.cold_recent.profile = Some(expected_profile);
                match result {
                    Ok(review) => { this.local_cli.cold_recent.review = Some(review); this.local_cli.cold_recent.notice.clear(); }
                    Err(_) => this.local_cli.cold_recent.notice = "Saved excerpt settings are unavailable for this chat.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn clear_cold_recent(&mut self, cx: &mut Context<Self>) {
        if self.local_cli.running || self.local_cli.cold_recent.unknown { return; }
        let Some(owner) = self.cli_target() else { return; };
        if self.local_cli.cold_recent.owner.as_ref() != Some(&owner)
            || !same_recent_profile(self.local_cli.cold_recent.profile.as_ref(), &self.saved.profile) { return; }
        let Some(mut review) = self.local_cli.cold_recent.review.take() else { return; };
        let expected_profile = self.saved.profile.clone();
        let staged = review.staged();
        let automatic = review.auto_prepare();
        self.local_cli.running = true;
        let job = cx.background_executor().spawn(async move {
            review.clear(staged, automatic, Instant::now() + Duration::from_secs(8))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.local_cli.running = false;
                if this.cli_target().as_ref() != Some(&owner)
                    || !Arc::ptr_eq(&expected_profile, &this.saved.profile) { cx.notify(); return; }
                match result {
                    Ok(()) => this.local_cli.cold_recent.notice = "Saved excerpt settings cleared.".into(),
                    Err(ColdComposerError::Unknown) => { this.local_cli.cold_recent.unknown = true; this.local_cli.cold_recent.notice = "The change could not be confirmed. Reopen this chat before retrying.".into(); }
                    Err(_) => this.local_cli.cold_recent.notice = "The saved chat changed. Review its settings again.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod recent_profile_tests {
    use super::same_recent_profile;
    use std::sync::Arc;
    #[::core::prelude::v1::test]
    fn identical_chat_values_do_not_substitute_profile_identity() {
        let original = Arc::new("same id");
        let reopened = Arc::new("same id");
        assert!(same_recent_profile(Some(&original), &original));
        assert!(!same_recent_profile(Some(&original), &reopened));
        assert!(!same_recent_profile(None, &original));
    }
}
