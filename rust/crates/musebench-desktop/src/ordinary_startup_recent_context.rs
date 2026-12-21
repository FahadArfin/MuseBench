use super::*;
use musebench_platform::ordinary_profile::{ColdComposerError, SavedRecentContextChange, SavedRecentContextReview};

#[derive(Default)]
pub(super) struct RecentUi {
    review: Option<SavedRecentContextReview>,
    notice: String,
    unknown: bool,
}

impl OrdinaryStartupView {
    pub(super) fn recent_context_controls(&self, cx: &mut Context<Self>) -> Div {
        let live = &self.local_cli.live;
        let Some(owner) = &live.owners else { return div(); };
        let selected = self.cli_target();
        if !selected.as_ref().is_some_and(|s| s.project_id == owner.peer.opened().project
            && s.task_id.as_deref() == Some(owner.peer.opened().task.as_str())) { return div(); }
        let ui = &live.recent;
        let busy = self.local_cli.running || ui.unknown;
        let mut panel = div().flex().flex_col().gap_1()
            .child("Recent local excerpts")
            .child(Button::new("ordinary.recent.load").label("Review saved excerpts")
                .on_activate(busy, cx.listener(|this, _, _, cx| this.load_recent_context(cx))));
        if !ui.notice.is_empty() { panel = panel.child(ui.notice.clone()); }
        let Some(review) = &ui.review else { return panel; };
        panel = panel.child(if review.staged() { "Included with the next eligible request." } else { "No excerpts included." });
        if review.expired() { panel = panel.child("The saved selection changed. Prepare and review it again."); }
        if let Some(section) = review.section() { panel = panel.child(section.to_owned()); }
        for count in [2usize, 4, 8] {
            panel = panel.child(Button::new(SharedString::from(format!("ordinary.recent.prepare.{count}")))
                .label(format!("Prepare {count} recent messages"))
                .on_activate(busy || review.staged(), cx.listener(move |this, _, _, cx| {
                    this.change_recent_context(SavedRecentContextChange::Prepare(count), cx);
                })));
        }
        if review.section().is_some() && !review.staged() {
            panel = panel.child(Button::new("ordinary.recent.stage").label("Include reviewed excerpts")
                .on_activate(busy, cx.listener(|this, _, _, cx| this.change_recent_context(SavedRecentContextChange::Stage, cx))));
        }
        if review.staged() {
            panel = panel.child(Button::new("ordinary.recent.remove").label("Remove included excerpts")
                .on_activate(busy, cx.listener(|this, _, _, cx| this.change_recent_context(SavedRecentContextChange::Remove, cx))));
        }
        let enabled = review.auto_prepare();
        panel.child(format!("Automatic preparation preference: {}. Eligible completed turns prepare excerpts for review. Preparation requires a completed compaction in the saved session.", if enabled { "on" } else { "off" }))
            .child(Button::new("ordinary.recent.preference")
                .label(if enabled { "Turn automatic preparation off" } else { "Turn automatic preparation on" })
                .on_activate(busy, cx.listener(move |this, _, _, cx| this.change_recent_context(SavedRecentContextChange::AutoPrepare(!enabled), cx))))
    }

    fn load_recent_context(&mut self, cx: &mut Context<Self>) {
        if self.local_cli.running || self.local_cli.live.recent.unknown { return; }
        let Some(owner) = self.local_cli.live.owners.clone() else { return; };
        let attempt = self.local_cli.attempt;
        self.local_cli.running = true;
        self.local_cli.live.recent.review = None;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            let saved = owner.saved_until(deadline).map_err(|_| ())?;
            saved.review_recent_context(&owner.peer, deadline).map_err(|_| ())
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return; };
                cli.running = false;
                match result {
                    Ok(review) => { cli.live.recent.review = Some(review); cli.live.recent.notice = "Saved excerpts loaded for this session.".into(); }
                    Err(()) => cli.live.recent.notice = "The selected session or its saved excerpts could not be reviewed.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn change_recent_context(&mut self, change: SavedRecentContextChange, cx: &mut Context<Self>) {
        if self.local_cli.running || self.local_cli.live.recent.unknown { return; }
        let Some(owner) = self.local_cli.live.owners.clone() else { return; };
        let Some(review) = self.local_cli.live.recent.review.take() else { return; };
        let attempt = self.local_cli.attempt;
        self.local_cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut saved = owner.saved_until(deadline).map_err(|_| ColdComposerError::Unknown)?;
            saved.change_recent_context(&owner.peer, &review, change, deadline)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return; };
                cli.running = false;
                match result {
                    Ok(()) => cli.live.recent.notice = "Saved excerpts updated. Review them again to continue.".into(),
                    Err(ColdComposerError::Unknown) => { cli.live.recent.unknown = true; cli.live.recent.notice = "The save could not be confirmed. Reopen this session before retrying.".into(); }
                    Err(_) => cli.live.recent.notice = "The session or excerpts changed; review them again.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
