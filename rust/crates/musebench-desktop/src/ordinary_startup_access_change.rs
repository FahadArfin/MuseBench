impl OrdinaryStartupView {
    fn access_switch_target(&self, cx: &mut Context<Self>) -> Option<(Selection, String)> {
        let selected = self.cli_target()?;
        let live = &self.local_cli.live;
        if self.closing
            || self.opening
            || self.local_cli.running
            || self.local_cli.uncertain
            || !live.initialized()
            || live.billing_change_blocked(cx)
            || live.close_requested
            || live.stopped.is_some()
            || self.navigation.writing
            || self.local_cli.access.is_some()
        {
            return None;
        }
        let owner = live.owners.as_ref()?;
        let opened = owner.peer.opened();
        if opened.project != selected.project_id
            || selected.task_id.as_ref() != Some(&opened.task)
            || owner.owned_turn.is_some()
        {
            return None;
        }
        Some((selected, opened.session_id.clone()))
    }

    fn restricted_switch_controls(&self, cx: &mut Context<Self>) -> Div {
        use gpui_kit::component::{button::ButtonVariants as _, menu::{DropdownMenu, PopupMenuItem}};
        let Some(verified) = self.access_switch_target(cx) else {
            return div().text_sm().text_color(rgb(0xe99544)).child("Full access · Ask first");
        };
        let attempt = self.local_cli.attempt;
        let view = cx.entity().downgrade();
        div().child(Button::new("ordinary.saved.cli.access.switch").ghost().compact().rounded(px(14.))
            .icon(ShellIcon::LockKeyhole).label("Full access · Ask first")
            .text_color(rgb(0xe99544)).tooltip("Command access and approvals")
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                let view = view.clone();
                let verified = verified.clone();
                menu.label("Human approvals remain on")
                    .item(PopupMenuItem::new("Full access").checked(true).disabled(true))
                    .separator()
                    .item(PopupMenuItem::new("Disconnect & review restricted access…").on_click(move |_,w,cx| {
                        let _ = view.update(cx, |s,cx| {
                            if !w.is_window_active() || s.local_cli.attempt != attempt
                                || s.access_switch_target(cx).as_ref() != Some(&verified)
                                || s.local_cli.composing(w,cx) || !s.allow_native_navigation(w,cx) { return; }
                            s.disconnect_to(false, Some(verified.clone()), w, cx);
                        });
                    }))
            }))
    }

    pub(super) fn confirm_access_change(
        &self,
        row: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some((session, until)) = self.local_cli.previous_session.clone() else {
            return row;
        };
        let Some(target) = self.cli_target() else {
            return row;
        };
        let attempt = self.local_cli.attempt;
        let expired = Instant::now() >= until;
        let label = if expired {
            "The review expired. Keep the saved link and review this connection again.".to_string()
        } else {
            format!(
                "Restricted mode starts a fresh session. Remove the saved link to {session}? Messages, drafts and local history stay in this chat. You will choose and verify the CLI separately."
            )
        };
        row.child(label)
            .child(Button::new("ordinary.saved.cli.access.switch-confirm")
                .label("Remove saved link and review restricted access")
                .on_activate(disabled||expired,cx.listener(move|view,_,w,cx|{
                    if view.local_cli.attempt!=attempt || view.local_cli.uncertain || view.local_cli.live.connected()
                        || view.local_cli.access.is_some() || view.selected_chat_busy() || view.closing
                        || view.local_cli.review.as_ref()!=Some(&(target.clone(),Check::SwitchAccess))
                        || view.local_cli.previous_session.as_ref()!=Some(&(session.clone(),until))
                        || view.cli_target().as_ref()!=Some(&target) || !view.allow_native_navigation(w,cx){return;}
                    if Instant::now()>=until{cx.notify();return;}
                    let Some(task)=target.task_id.clone() else{return;};
                    let profile=view.saved.profile.clone();
                    let project=target.project_id.clone();
                    let expected=session.clone();
                    let selected=target.clone();
                    view.local_cli.review=None;
                    view.local_cli.previous_session=None;
                    view.local_cli.running=true;
                    let job=cx.background_executor().spawn(async move{
                        let deadline=until.min(Instant::now()+Duration::from_secs(8));
                        let review=OrdinaryMspReview::load(profile,&project,&task,deadline).ok()?;
                        if review.saved_session_id()!=Some(expected.as_str()){return None;}
                        review.retained_fresh(deadline).ok()?.submit(deadline).ok()?;
                        Some(())
                    });
                    cx.spawn(async move|this,cx|{
                        let result=job.await;
                        let _=this.update(cx,|this,cx|{
                            if this.local_cli.attempt!=attempt {return;}
                            this.local_cli.running=false;
                            if this.cli_target().as_ref()==Some(&selected) && !this.closing {
                                if result.is_some(){
                                    this.local_cli.review=Some((selected,Check::RestrictedAccess));
                                    this.local_cli.notice="Saved link removed. Choose the CLI to verify restricted access.".into();
                                }else{
                                    this.local_cli.notice="Could not confirm removal. Review the saved connection again before reconnecting.".into();
                                }
                            }
                            cx.notify();
                        });
                    }).detach();
                    cx.notify();
                })))
            .child(Button::new("ordinary.saved.cli.access.switch-cancel").label("Keep saved link")
                .on_activate(disabled,cx.listener(move|view,_,_,cx|{
                    if view.local_cli.attempt==attempt && view.local_cli.review.as_ref().is_some_and(|(_,mode)|*mode==Check::SwitchAccess){
                        view.local_cli.review=None;
                        view.local_cli.previous_session=None;
                        view.local_cli.notice="Disconnected. You can resume the saved session later.".into();
                        cx.notify();
                    }
                })))
    }
}
