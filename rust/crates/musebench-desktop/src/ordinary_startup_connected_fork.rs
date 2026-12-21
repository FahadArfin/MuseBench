use super::*;
use musebench_platform::ordinary_profile::{NativeForkReview, SavedNativeForkReceipt};

#[derive(Default)]
pub(super) struct Fork {
    open: bool,
    source: Option<Selection>,
    profile: Option<Arc<OrdinaryProfile>>,
    attempt: u64,
    peer: std::sync::Weak<InteractiveMspSession>,
    review: Option<Arc<NativeForkReview>>,
    receipts: Vec<SavedNativeForkReceipt>,
    cut: Option<usize>,
    page: usize,
    receipt_page: usize,
    detail_page: usize,
}

impl Owners {
    fn fork_saved_chat(
        &self,
        review: &NativeForkReview,
        selected: Option<&str>,
    ) -> Result<String, &'static str> {
        let deadline = || Instant::now() + Duration::from_secs(15);
        let mut saved = self
            .saved
            .try_lock()
            .map_err(|_| "The saved chat is busy or unavailable. Review its session and retry.")?;
        saved.retained_chat_fork(&self.peer, review, selected, deadline())
            .and_then(|grant|grant.submit(deadline()))
            .map_err(|error| if error==ProcessError::Rejected {"The source or reviewed fork changed. Review it again."}
                else {"The native fork or release was not confirmed. Review the saved source receipt."})

    }
}
impl OrdinaryStartupView {
    pub(super) fn reconcile_native_fork(&mut self, attempt:u64, cx: &mut Context<Self>) -> bool {
        let Some(cli)=self.connection_runtime_mut(attempt) else {return false;};
        let Some(reply) = cli.live.fork_events.pop_front() else {
            return false;
        };
        let Some(owner) = cli.live.owners.clone() else {
            return false;
        };
        cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut saved = owner.saved_until(deadline).map_err(|_| ())?;
            if saved.record_fork_observation(&reply, deadline).map_err(|_| ())? {
                saved.saved_fork_receipts(deadline).map(Some).map_err(|_| ())
            } else {
                Ok(None)
            }
        });
        cx.spawn(async move |this,cx| {
            let receipts=job.await;
            let _=this.update(cx,|this,cx|{
                let Some(cli)=this.connection_runtime_mut(attempt) else{return;};
                cli.running=false;
                match receipts {
                    Ok(Some(receipts)) => {
                        cli.live.fork.receipts=receipts;
                        cli.notice="The native child identity arrived after the fork timed out. Review the updated source receipt.".into();
                    }
                    Ok(None) => {},
                    Err(()) => cli.notice="The late native fork identity could not be recorded or confirmed. Review the saved source receipt before retrying.".into(),
                }
                cx.notify();
            });
        }).detach();
        true
    }
    fn native_fork_current(&self) -> bool {
        let form = &self.local_cli.live.fork;
        self.section == Section::Code && !self.closing && !self.opening && form.open
            && form.source.is_some() && form.source == self.cli_target()
            && form.profile.as_ref().is_some_and(|p| Arc::ptr_eq(p, &self.saved.profile))
            && form.attempt == self.local_cli.attempt
            && self.local_cli.live.owners.as_ref().is_some_and(|owner|
                form.peer.upgrade().is_some_and(|peer| Arc::ptr_eq(&peer, &owner.peer)))
    }
    fn open_native_fork(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_native_fork_target(None,w,cx);
    }
    pub(in crate::ordinary_startup_view) fn open_native_fork_from_reply(&mut self,target:reply_actions::ReplyTarget,w:&mut Window,cx:&mut Context<Self>){
        self.open_native_fork_target(Some(target),w,cx);
    }
    fn open_native_fork_target(&mut self,target:Option<reply_actions::ReplyTarget>,w:&mut Window,cx:&mut Context<Self>){
        if self.section != Section::Code || self.closing || self.opening
            || self.background_writes_active() || self.local_cli.running || !self.allow_native_navigation(w, cx) {
            return;
        }
        let Some(owner) = self.local_cli.live.owners.clone() else {
            return;
        };
        let selected=self.cli_target();
        if selected.is_none() { return; }
        let binding=selected.clone();let profile=self.saved.profile.clone();let request=target.clone();
        let expected_profile = profile.clone();
        let attempt = self.local_cli.attempt;
        let peer = Arc::downgrade(&owner.peer);
        self.local_cli.running = true;
        let task = cx.background_executor().spawn(async move {
            let guard = owner.saved.try_lock().map_err(|error| match error {
                std::sync::TryLockError::WouldBlock => "The saved session is busy. Try opening the fork review again.",
                std::sync::TryLockError::Poisoned(_) => "The selected saved session is unavailable.",
            })?;
            let receipts = guard
                .saved_fork_receipts(Instant::now() + Duration::from_secs(8))
                .map_err(|_| "The selected saved session could not be read.")?;
            let review = guard
                .review_native_fork(&owner.peer, Instant::now() + Duration::from_secs(15))
                .ok()
                .map(Arc::new);
            drop(guard);
            if request.as_ref().is_some_and(|r| !binding.as_ref().and_then(|s|s.task_id.as_deref()).is_some_and(|task|r.matches(profile,task,Instant::now()+READ_BUDGET))) {return Err("The selected saved session could not be read.");}
            Ok((receipts, review))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.local_cli.attempt != attempt || !Arc::ptr_eq(&expected_profile,&this.saved.profile)
                    || !this.local_cli.live.owners.as_ref().is_some_and(|o| peer.upgrade().is_some_and(|p| Arc::ptr_eq(&p,&o.peer)))
                { return; }
                this.local_cli.running = false;
                if this.cli_target()!=selected || this.section != Section::Code || this.closing || this.opening {cx.notify();return;}
                if let Ok((receipts, review)) = result {
                    let cut=target.as_ref().and_then(|r|review.as_ref()?.cuts.iter().position(|c|c.role=="assistant"&&c.message_id==r.message));
                    if target.is_some() && cut.is_none(){
                        this.local_cli.notice="Muse could not match this response to a retained fork point.".into();cx.notify();return;
                    }
                    this.local_cli.live.fork = Fork {
                        open: true,
                        source: selected,
                        profile: Some(expected_profile.clone()),
                        attempt,
                        peer: peer.clone(),
                        page: cut.unwrap_or(0) / 5,
                        cut,
                        review,
                        receipts,
                        ..Default::default()
                    };
                    this.local_cli.notice.clear();
                } else if let Err(message) = result {
                    this.local_cli.notice = message.into();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn submit_native_fork(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.native_fork_current() || self.background_writes_active() || self.local_cli.running
            || !self.allow_native_navigation(w, cx) || !self.native_fork_current() {
            return;
        }
        let Some(owner) = self.local_cli.live.owners.clone() else {
            return;
        };
        let Some(source) = self.cli_target() else { return };
        let form = &mut self.local_cli.live.fork;
        if !form.open || form.source.as_ref() != Some(&source) { return; }
        let Some(review) = form.review.as_ref() else { return };
        // An obsolete selection must never expand into an entire-history fork.
        let selected = match form.cut {
            None => None,
            Some(i) => {
                let Some(cut) = review.cuts.get(i) else { return };
                if !matches!(cut.role.as_str(), "assistant" | "user") { return; }
                Some(cut.message_id.clone())
            }
        };
        let Some(review) = form.review.take() else { return };
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let attempt=self.local_cli.attempt;
        self.local_cli.running = true;
        self.local_cli.notice =
            "Creating the reviewed native fork and confirming its independent release…".into();
        let task = cx.background_executor().spawn(async move {
            let child = owner.fork_saved_chat(&review, selected.as_deref())?;
            let closed = owner
                .peer
                .close(Instant::now() + Duration::from_secs(8))
                .ok();
            let rows = OrdinaryWorker::read_bootstrap_sidebar(
                profile,
                Instant::now() + Duration::from_secs(8),
            )
            .ok()
            .flatten();
            let sidebar = rows
                .and_then(|v| serde_json::from_value::<Sidebar>(v).ok())
                .filter(|s| s.active.as_ref().and_then(|a| a.task_id.as_ref()) == Some(&child));
            Ok::<_, &'static str>((child, closed, sidebar))
        });
        cx.spawn_in(w,async move|this,cx|{let result=task.await;let _=this.update_in(cx,|this,w,cx|{
            if this.local_cli.attempt != attempt || !Arc::ptr_eq(&expected_profile,&this.saved.profile) { return; }
            this.local_cli.running=false;
            if this.cli_target().as_ref()!=Some(&source) || this.section!=Section::Code || this.closing || this.opening {
                match result {
                    Ok((child,closed,_)) => {
                        this.settle_connection(attempt,closed,true,w,cx);
                        this.local_cli.notice=format!("Fork {child} was saved. Reopen its workspace to load the selected chat.");
                    }
                    Err(reason) => this.local_cli.notice=reason.into(),
                }
                this.local_cli.live.fork=Fork::default();
                cx.notify();return;
            }
            match result{
                Ok((child,closed,Some(sidebar)))=>{
                    this.saved.sidebar=sidebar;this.selected=this.saved.sidebar.active.clone();this.messages.clear();this.before=None;
                    this.composer.detach();this.prompt_queue.dismiss();this.chat_library.dismiss();
                    this.settle_connection(attempt,closed,true,w,cx);this.section=Section::Code;
                    this.status=format!("Opened the independently released fork {child}.");
                }
                Ok((child,closed,None))=>{
                    this.settle_connection(attempt,closed,true,w,cx);this.local_cli.notice=format!("Fork {child} was saved. Reopen the workspace to load its selected chat.");
                }
                Err(reason)=>{this.local_cli.live.fork=Fork::default();this.local_cli.notice=reason.into();}
            }
            cx.notify();
        });}).detach();
        cx.notify();
    }
    pub(super) fn connected_fork_controls(&self, cx: &mut Context<Self>) -> Div {
        let f = &self.local_cli.live.fork;
        let busy = self.local_cli.running || self.background_writes_active();
        let mut panel = div().flex().flex_col().gap_2();
        if !f.open {
            return panel.child(
                Button::new("ordinary.saved.cli.fork.open")
                    .label("Review native fork")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, w, cx| this.open_native_fork(w, cx)),
                    ),
            );
        }
        panel = panel.child(
            Button::new("ordinary.saved.cli.fork.close")
                .label("Close fork review")
                .on_activate(
                    busy,
                    cx.listener(|this, _, _, cx| {
                        this.local_cli.live.fork = Fork::default();
                        cx.notify();
                    }),
                ),
        );
        if !f.receipts.is_empty() {
            let i = f.receipt_page.min(f.receipts.len() - 1);
            let r = &f.receipts[f.receipts.len() - 1 - i];
            panel = panel.child(format!("Previous fork · {} · {}", r.status, r.command_id));
            if let Some(child) = &r.child_session_id {
                panel = panel.child(format!("Child session {child}"));
            }
            if let Some(reason) = &r.reason {
                panel = panel.child(reason.clone());
            }
            if f.receipts.len() > 1 {
                panel = panel.child(
                    Button::new("ordinary.saved.cli.fork.receipt-next")
                        .label("Next saved fork receipt")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                let f = &mut this.local_cli.live.fork;
                                f.receipt_page = (f.receipt_page + 1) % f.receipts.len().max(1);
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        let Some(review) = &f.review else {
            return panel.child("Forking requires a verified idle native session, an empty queue and a resolved source history.");
        };
        if !self.native_fork_current() {
            return panel.child("The selected chat changed. Close this review and reopen it from the source chat.");
        }
        let project_name = f.source.as_ref().and_then(|s| self.saved.sidebar.known_projects()
            .find(|p| p.id == s.project_id).map(|p| p.name.clone()))
            .or_else(|| f.source.as_ref().map(|s| s.project_id.clone())).unwrap_or_default();
        let full_review = Arc::clone(review);
        panel = panel.child(format!("Fork {}", review.title)).child(
            Button::new("ordinary.saved.cli.fork.full")
                .label("Use entire native history")
                .on_activate(
                    busy,
                    cx.listener(move |this, _, _, cx| {
                        if !this.native_fork_current() || !this.local_cli.live.fork.review.as_ref().is_some_and(|r| Arc::ptr_eq(r,&full_review)) { return; }
                        this.local_cli.live.fork.cut = None;
                        this.local_cli.live.fork.detail_page = 0;
                        cx.notify();
                    }),
                ),
        );
        let page_size = 5;
        for (i, c) in review
            .cuts
            .iter()
            .enumerate()
            .skip(f.page * page_size)
            .take(page_size)
        {
            let cut_review = Arc::clone(review);
            let label = format!(
                "{}{} · {}",
                if f.cut == Some(i) { "Selected · " } else { "" },
                c.role,
                c.text.chars().take(80).collect::<String>()
            );
            panel = panel.child(
                Button::new(("ordinary.saved.cli.fork.cut", i))
                    .label(label)
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            if !this.native_fork_current() || !this.local_cli.live.fork.review.as_ref().is_some_and(|r| Arc::ptr_eq(r,&cut_review)) { return; }
                            this.local_cli.live.fork.cut = Some(i);
                            this.local_cli.live.fork.detail_page = 0;
                            cx.notify();
                        }),
                    ),
            );
        }
        if review.cuts.len() > page_size {
            panel = panel.child(
                Button::new("ordinary.saved.cli.fork.next")
                    .label("Next message cuts")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, _, cx| {
                            let f = &mut this.local_cli.live.fork;
                            let n = f
                                .review
                                .as_ref()
                                .map_or(1, |r| r.cuts.len().div_ceil(5).max(1));
                            f.page = (f.page + 1) % n;
                            cx.notify();
                        }),
                    ),
            );
        }
        if let Some(c) = f.cut.and_then(|i| review.cuts.get(i)) {
            let chunks = c.text.chars().count().div_ceil(900).max(1);
            panel=panel.child(format!("Selected {} message {} · Native turn {} · Part {} of {chunks}",
                    c.role, c.message_id, c.turn_id, f.detail_page + 1))
                .child(c.text.chars().skip(f.detail_page*900).take(900).collect::<String>());
            if chunks > 1 {
                panel = panel.child(
                    Button::new("ordinary.saved.cli.fork.content-next")
                        .label("More of this message")
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, _, cx| {
                                let f = &mut this.local_cli.live.fork;
                                f.detail_page = (f.detail_page + 1) % chunks;
                                cx.notify();
                            }),
                        ),
                );
            }
        } else {
            panel = panel.child("Selected · Entire native conversation");
        }
        let cut = f.cut;
        let role = match cut {
            None => None,
            Some(i) => {
                let Some(c) = review.cuts.get(i) else {
                    return panel.child("Choose a current message before creating the fork.");
                };
                Some(c.role.as_str())
            }
        };
        let Some((history, draft)) = fork_impact(role) else {
            return panel.child("This message cannot be used as a fork point.");
        };
        let reviewed = Arc::clone(review);
        panel.child(div().id("ordinary.saved.cli.fork.impact")
            .role(Role::Group).aria_label("Fork impact")
            .flex().flex_col().gap_1()
            .child(format!("Conversation: {}", review.title))
            .child(format!("Project: {project_name}"))
            .child(format!("Working tree: {}", review.workspace_root))
            .child(history)
            .child("Unsaved composer and queue edits must be saved or discarded before switching.")
            .child("The new chat shows up to 149 recent non-system messages from that history. The source chat keeps its history and saved draft.")
            .child(draft)
            .child("Both chats use the same current project files. Forking creates no separate working copy and restores no earlier file versions.")
            .child("MuseBench will switch to the new chat. Review its connection and tools before resuming."))
            .child(
            Button::new("ordinary.saved.cli.fork.create")
                .label("Create and open independent fork")
                .on_activate(
                    busy,
                    cx.listener(move |this, _, w, cx| {
                        let current = &this.local_cli.live.fork;
                        if this.native_fork_current() && current.cut == cut && current.review.as_ref().is_some_and(|r| Arc::ptr_eq(r, &reviewed)) {
                            this.submit_native_fork(w, cx);
                        }
                    }),
                ),
        )
    }
}

fn fork_impact(role: Option<&str>) -> Option<(&'static str, &'static str)> {
    let empty = "The new chat starts with an empty draft.";
    match role {
        None => Some(("The new session inherits the entire native conversation.", empty)),
        Some("assistant") => Some((
            "The new session includes this completed response. Later messages stay in the source chat.",
            empty,
        )),
        Some("user") => Some((
            "The new session ends at the preceding completed response. Later turns stay in the source chat.",
            "This prompt opens as an unsent draft with its saved files, images and annotations.",
        )),
        _ => None,
    }
}

#[cfg(test)]
mod fork_impact_tests {
    use super::fork_impact;

    #[test]
    fn only_a_user_cut_seeds_the_draft() {
        let (full, empty) = fork_impact(None).unwrap();
        let (through_reply, draft) = fork_impact(Some("assistant")).unwrap();
        assert_ne!(full, through_reply);
        assert_eq!(draft, empty);
        let (before_prompt, prompt) = fork_impact(Some("user")).unwrap();
        assert!(before_prompt.contains("preceding"));
        assert!(prompt.contains("unsent"));
        assert!(fork_impact(Some("system")).is_none());
    }
}
