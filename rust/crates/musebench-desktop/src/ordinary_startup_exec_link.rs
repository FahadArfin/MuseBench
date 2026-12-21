use super::*;
use musebench_platform::ordinary_profile::{ColdComposerError, ExecLinkRecovery};

fn saved_link_guidance(can_continue: bool, needs_recovery: bool, tools: bool, workspace: bool, sources: bool) -> &'static str {
    if tools {
        return match (workspace, sources) {
            (true, true) => "Blocked settings: workspace tools and on-demand sources. Keep the connection for a compatible version, or start fresh without those settings.",
            (true, false) => "Blocked settings: workspace tools. Keep the connection for a compatible version, or start fresh without those settings.",
            (false, true) => "Blocked settings: on-demand sources. Keep the connection for a compatible version, or start fresh without those settings.",
            (false, false) => "Saved tool settings cannot be resumed. Keep the connection for a compatible version or start fresh.",
        };
    }
    if can_continue { "Review partial changes first. The previous input may or may not have reached Muse. Continue marks this session ready locally; it does not connect, resend input, or change the last run outcome. Then choose Review Muse connection to select the CLI and review the connection." }
    else if needs_recovery { "The saved session needs recovery. Previous input may or may not have reached Muse. Start fresh to keep the local conversation; no input will be retried." }
    else { "The saved session is ready locally, but Muse is disconnected. Choose Review Muse connection to select the CLI and review the connection; no input is sent by this review." }
}

fn recovery_confirmed(choice: ExecLinkRecovery, fresh: bool, continued: bool) -> bool {
    match choice {
        ExecLinkRecovery::Fresh => fresh && !continued,
        ExecLinkRecovery::Continue => continued && !fresh,
    }
}

fn exec_link_scope_current(token: bool, owner: bool, id: bool, ready: bool) -> bool {
    token && owner && id && ready
}

impl OrdinaryStartupView {
    pub(super) fn exec_link_controls(&self, mut row: Div, disabled: bool, cx: &mut Context<Self>) -> Div {
        let Some(review) = &self.local_cli.live.exec_link else { return row };
        let Some(owner) = self.cli_target() else { return row };
        let id = review.id().to_owned();
        let token = self.local_cli.live.review_token.clone();
        let disabled = disabled || self.busy() || self.local_cli.access.is_some();
        row = row.child(format!("Saved Muse session {id} in {}", review.root()));
        row = row.child(saved_link_guidance(review.can_continue(), review.needs_recovery(), review.tools_require_fresh(), review.blocked_workspace_tools(), review.blocked_sources()));
        if self.local_cli.live.fresh_confirm {
            let confirm_token=token.clone(); let keep_token=token.clone();
            let keep_owner=owner.clone(); let keep_id=id.clone();
            return row.child("Remove only this chat’s saved connection? Your messages, draft, queued prompts, run history and project files stay intact. Nothing is sent or retried.")
                .child(Button::new("ordinary.saved.exec-link.remove").label("Remove saved connection")
                    .on_activate(disabled, cx.listener(move |this, _, _, cx| this.recover_exec_link(&owner, &id, &confirm_token, ExecLinkRecovery::Fresh, cx))))
                .child(Button::new("ordinary.saved.exec-link.keep").label("Keep saved session")
                    .on_activate(disabled, cx.listener(move |this, _, _, cx| { if this.exec_link_review_current(&keep_owner,&keep_id,&keep_token) { this.local_cli.live.fresh_confirm = false; cx.notify(); } })));
        }
        if self.local_cli.live.continue_confirm {
            let confirm_token=token.clone(); let keep_token=token.clone();
            let keep_owner=owner.clone(); let keep_id=id.clone();
            return row.child("Mark this saved session ready locally? Review partial changes first. This does not reconnect, resend input or change the last outcome.")
                .child(Button::new("ordinary.saved.exec-link.continue.confirm").label("Confirm local recovery")
                    .on_activate(disabled, cx.listener(move |this, _, _, cx| this.recover_exec_link(&owner, &id, &confirm_token, ExecLinkRecovery::Continue, cx))))
                .child(Button::new("ordinary.saved.exec-link.continue.cancel").label("Keep session unchanged")
                    .on_activate(disabled, cx.listener(move |this, _, _, cx| { if this.exec_link_review_current(&keep_owner,&keep_id,&keep_token) { this.local_cli.live.continue_confirm = false; cx.notify(); } })));
        }
        if review.can_continue() {
            let reviewed_owner=owner.clone(); let reviewed_id=id.clone(); let reviewed_token=token.clone();
            row = row.child(Button::new("ordinary.saved.exec-link.continue").label("Review local session recovery…")
                    .on_activate(disabled, cx.listener(move |this, _, _, cx| { if this.exec_link_review_current(&reviewed_owner,&reviewed_id,&reviewed_token) { this.local_cli.live.continue_confirm = true; cx.notify(); } })));
        }
        let fresh_owner=owner.clone(); let fresh_id=id.clone(); let fresh_token=token.clone();
        row.child(Button::new("ordinary.saved.exec-link.fresh").label("Start fresh session…")
            .on_activate(disabled, cx.listener(move |this, _, _, cx| { if this.exec_link_review_current(&fresh_owner,&fresh_id,&fresh_token) { this.local_cli.live.fresh_confirm = true; cx.notify(); } })))
            .child(Button::new("ordinary.saved.exec-link.cancel").label("Close")
                .on_activate(disabled, cx.listener(move |this, _, _, cx| {
                    if !this.exec_link_review_current(&owner,&id,&token) { return; }
                    this.local_cli.review = None; this.local_cli.live.clear_review(); cx.notify();
                })))
    }

    fn exec_link_review_current(&self, owner: &Selection, id: &str, token: &Arc<()>) -> bool {
        exec_link_scope_current(Arc::ptr_eq(token,&self.local_cli.live.review_token),
            self.cli_target().as_ref()==Some(owner) && self.local_cli.owner.as_ref()==Some(owner)
                && self.local_cli.review.as_ref()==Some(&(owner.clone(),Check::Connect)),
            self.local_cli.live.exec_link.as_ref().is_some_and(|link|link.id()==id),
            !self.busy() && !self.closing && !self.opening && self.section==Section::Code
                && self.local_cli.expanded && self.local_cli.access.is_none())
    }

    fn recover_exec_link(&mut self, owner: &Selection, id: &str, token: &Arc<()>, choice: ExecLinkRecovery, cx: &mut Context<Self>) {
        if !self.exec_link_review_current(owner,id,token) || self.local_cli.uncertain
            || self.section != Section::Code || self.local_cli.turn.active()
            || !self.local_cli.expanded || self.local_cli.live.needs_attention()
            || !recovery_confirmed(choice, self.local_cli.live.fresh_confirm, self.local_cli.live.continue_confirm)
            || self.cli_target().as_ref() != Some(owner) || self.local_cli.owner.as_ref() != Some(owner)
            || self.local_cli.live.exec_link.as_ref().is_none_or(|link| link.id() != id
                || (choice == ExecLinkRecovery::Continue && !link.can_continue())) { return; }
        let owner = owner.clone();
        if self.local_cli.review.as_ref() != Some(&(owner.clone(), Check::Connect)) { return; }
        let Some(review) = self.local_cli.live.exec_link.take() else { return };
        self.local_cli.review = None;
        self.local_cli.reviewed_session = None;
        self.local_cli.last_completed = None;
        self.local_cli.turn.clear_review();
        self.local_cli.live.clear_review();
        let operation=Arc::new(());
        self.local_cli.live.review_read=Some(operation.clone());
        let review_token=self.local_cli.live.review_token.clone();
        let profile=self.saved.profile.clone();
        let attempt=self.local_cli.attempt;
        self.local_cli.running = true;
        let job = cx.background_executor().spawn(async move { review.recover(choice, Instant::now() + Duration::from_secs(8)) });
        cx.spawn(async move |this,cx| {
            let result = job.await;
            let _ = this.update(cx, |this,cx| {
                if !connection_read_current(this.local_cli.live.review_read.as_ref(),&operation,this.local_cli.attempt==attempt) { return; }
                this.local_cli.live.review_read=None;
                this.local_cli.running = false;
                if Arc::ptr_eq(&profile,&this.saved.profile) && Arc::ptr_eq(&review_token,&this.local_cli.live.review_token)
                    && this.cli_target().as_ref() == Some(&owner) {
                    this.local_cli.notice = match (choice, result) {
                        (ExecLinkRecovery::Fresh, Ok(())) => "Saved connection removed. Your chat history and draft are available.",
                        (ExecLinkRecovery::Continue, Ok(())) => "Saved session marked ready locally. Muse is disconnected. Choose Review Muse connection to select the CLI and review the connection.",
                        (_, Err(ColdComposerError::Unknown)) => "Couldn’t confirm the saved connection change. Review it again before continuing. Nothing was sent.",
                        (_, Err(_)) => "The session or its activity changed. Review the saved connection again.",
                    }.into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod guidance_tests {
    use super::{saved_link_guidance, recovery_confirmed, exec_link_scope_current, ExecLinkRecovery};
    #[::core::prelude::v1::test]
    fn stale_exec_link_controls_require_exact_current_scope() {
        assert!(exec_link_scope_current(true,true,true,true));
        assert!(!exec_link_scope_current(false,true,true,true));
        assert!(!exec_link_scope_current(true,false,true,true));
        assert!(!exec_link_scope_current(true,true,false,true));
        assert!(!exec_link_scope_current(true,true,true,false));
    }
    #[::core::prelude::v1::test]
    fn recovery_requires_exact_review_choice() {
        assert!(recovery_confirmed(ExecLinkRecovery::Fresh,true,false));
        assert!(recovery_confirmed(ExecLinkRecovery::Continue,false,true));
        for (fresh, continued) in [(false,false),(true,true)] {
            assert!(!recovery_confirmed(ExecLinkRecovery::Fresh,fresh,continued));
            assert!(!recovery_confirmed(ExecLinkRecovery::Continue,fresh,continued));
        }
    }
    #[::core::prelude::v1::test]
    fn blocked_categories_are_specific() {
        assert!(saved_link_guidance(false, true, true, true, true).contains("workspace tools and on-demand sources"));
        assert!(!saved_link_guidance(false, true, true, true, false).contains("on-demand sources"));
        assert!(!saved_link_guidance(false, true, true, false, true).contains("workspace tools"));
    }
    #[::core::prelude::v1::test]
    fn readiness_distinguishes_local_state_from_connection() {
        let continued = saved_link_guidance(true, true, false, false, false);
        assert!(continued.contains("may or may not have reached Muse"));
        assert!(continued.contains("does not connect, resend input"));
        assert!(continued.contains("Review Muse connection"));
        assert!(saved_link_guidance(false, false, false, false, false).contains("disconnected"));
        let fresh = saved_link_guidance(false, true, false, false, false);
        assert!(fresh.contains("may or may not have reached Muse"));
        assert!(fresh.contains("no input will be retried"));
        assert!(!fresh.contains("did not confirm receiving"));
    }
}
