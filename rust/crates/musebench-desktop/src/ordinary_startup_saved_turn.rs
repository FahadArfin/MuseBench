use super::*;
#[path="ordinary_saved_turn_preview.rs"]
mod preview;
#[path="ordinary_startup_reviewer_cancel.rs"]
mod reviewer_cancel;
use musebench_platform::process::SavedRestrictedConnection;

enum RunAuthority { Selected(Arc<VerifiedMuseExecutable>), Connected(Arc<SavedRestrictedConnection>) }

include!("ordinary_chat_delivery.rs");

fn stale_turn_notice(is_reviewer: bool) -> &'static str {
    if is_reviewer {
        "The reviewed project, question, or selected Muse application changed. Review them before trying again."
    } else {
        "The saved draft or its project changed. Review it again before sending."
    }
}

#[cfg(test)]
mod stale_turn_notice_tests {
    use super::stale_turn_notice;
    #[::core::prelude::v1::test]
    fn reviewer_failure_mentions_all_reviewed_inputs() {
        let notice = stale_turn_notice(true);
        assert!(notice.contains("project") && notice.contains("question") && notice.contains("application"));
        assert!(stale_turn_notice(false).contains("saved draft"));
    }
}

use musebench_platform::{
    ordinary_profile::SavedExecReview,
    process::{RestrictedTurnMode, SavedTurnError, SavedTurnProgress},
    windows_services::VerifiedMuseExecutable,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[derive(Default)]
pub(super) struct SavedTurn {
    review: Option<SavedExecReview>,
    delivery: Option<Delivery>,
    review_token: Arc<()>,
    expanded: bool,
    page: usize,
    reviewer_active:bool,
    reviewer_run: Option<Arc<reviewer_cancel::Run>>,
    stop_review: Option<Arc<()>>,
    stop_outcome: Option<Arc<reviewer_cancel::Outcome>>,
    progress:Option<preview::Stage>,
    preview:preview::ResponsePreview,
    cancel: Option<Arc<AtomicBool>>,
    mobile_stop: Option<MobileReceipt>,
}
impl Drop for SavedTurn {
    fn drop(&mut self) {
        if let Some(cancel)=&self.cancel {cancel.store(true,Ordering::Release);}
    }
}
impl SavedTurn {
    pub(super) fn accepted(&self)->bool{self.active() && matches!(self.progress,Some(preview::Stage::Accepted))}
    pub(super) fn matches(&self,run:&Arc<AtomicBool>)->bool {self.cancel.as_ref().is_some_and(|held|Arc::ptr_eq(held,run))}
    pub(super) fn stop_signal(&self)->Option<Arc<AtomicBool>>{self.cancel.clone()}
    pub(super) fn track(&mut self,run:Arc<AtomicBool>){self.cancel=Some(run);}
    pub(super) fn active(&self) -> bool {
        self.cancel.is_some()
    }
    pub(super) fn clear_review(&mut self) {
        self.review_token = Arc::new(());
        self.delivery = None;
        self.review = None;
        self.stop_review = None;
        self.stop_outcome = None;
        self.page = 0;
        self.expanded = false;
    }
}

impl OrdinaryStartupView {
    pub(super) fn read_last_saved_turn(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.closing || !self.allow_native_navigation(w, cx) {
            return;
        }
        let Some(owner) = self.cli_target() else {
            return;
        };
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let profile = self.saved.profile.clone();
        let project = owner.project_id.clone();
        self.local_cli.review = None;
        self.local_cli.owner = Some(owner.clone());
        self.local_cli.running = true;
        self.local_cli.notice = "Reading the last saved Muse run…".into();
        let read = cx.background_executor().spawn(async move {
            SavedExecReview::latest(
                profile,
                &project,
                &task,
                Instant::now() + Duration::from_secs(8),
            )
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.local_cli.running = false;
                if this.cli_target().as_ref() == Some(&owner) {
                    match result {
                        Ok(Some(receipt)) => {
                            let cleanup = if receipt.cleanup_confirmed {
                                "confirmed"
                            } else {
                                "unknown"
                            };
                            this.local_cli.notice = format!(
                                "Muse run {} · acceptance {} · result {} · cleanup {cleanup}",
                                receipt.prompt_id, receipt.acceptance, receipt.result
                            );
                            this.read_history(false, w, cx);
                        }
                        Ok(None) => {
                            this.local_cli.notice = "No saved Muse run for this chat.".into()
                        }
                        Err(_) => {
                            this.local_cli.notice =
                                "The current run or its saved receipt could not be verified.".into()
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn review_saved_turn(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.prepare_turn(None,None,w,cx);
    }
    pub(crate) fn review_turn_source(&mut self,queue:Option<(musebench_platform::ordinary_profile::SavedQueue, usize)>,w:&mut Window,cx:&mut Context<Self>){
        self.prepare_turn(queue, None, w, cx);
    }

    pub(in crate::ordinary_startup_view) fn send_saved_chat(&mut self, text: String, w: &mut Window, cx: &mut Context<Self>) {
        if !self.composer_matches_send(&text, w, cx) { return; }
        self.prepare_turn(None, Some(Delivery::new(text)), w, cx);
    }

    fn prepare_turn(&mut self, queue:Option<(musebench_platform::ordinary_profile::SavedQueue, usize)>,
        submit:Option<Delivery>, w:&mut Window, cx:&mut Context<Self>) {
        self.local_cli.reviewer.request=None;
        if self.selected_chat_busy() || queue.is_some() && self.background_writes_active()
            || self.closing
            || self.local_cli.uncertain
            || !self.allow_native_navigation(w, cx)
        {
            return;
        }
        let Some(owner) = self.cli_target() else {
            return;
        };
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let profile = self.saved.profile.clone();
        let project = owner.project_id.clone();
        self.local_cli.review = None;
        self.local_cli.turn.clear_review();
        let direct = submit.is_some();
        let token = self.local_cli.turn.review_token.clone();
        self.local_cli.turn.delivery = submit;
        self.local_cli.expanded = !direct;
        self.local_cli.owner = Some(owner.clone());
        self.local_cli.running = true;
        self.local_cli.notice = "Preparing the saved prompt and its project context…".into();
        let queued=queue.is_some();
        let queued_chat = queue.as_ref().is_some_and(|(review, index)|
            review.rows.get(*index).is_some_and(|row| row.mode == "chat"));
        let job = cx.background_executor().spawn(async move {
            let deadline=Instant::now()+Duration::from_secs(if direct { 30 } else { 8 });
            match queue {
                Some((row, index)) if queued_chat =>
                    SavedExecReview::load_selected_queue_chat(profile,&project,&task,&row,index,deadline),
                Some((row, index))=>SavedExecReview::load_selected_queue_plan(profile,&project,&task,&row,index,deadline),
                None=>SavedExecReview::load(profile,&project,&task,deadline),
            }
        });
        cx.spawn_in(w, async move |this,cx| {
            let result=job.await;
            let _=this.update_in(cx, |this,w,cx| {
                if !Arc::ptr_eq(&token, &this.local_cli.turn.review_token) { return; }
                this.local_cli.running=false;
                if this.cli_target().as_ref()==Some(&owner)&&this.section==Section::Code{
                    match result{
                        Ok(review)=>{
                            this.local_cli.turn.review=Some(review);
                            this.local_cli.review=Some((owner,Check::Turn));
                            this.local_cli.notice.clear();
                            if direct { this.dispatch_inline_send(w, cx); }
                        }
                        Err(_) if direct => {
                            this.local_cli.turn.fail_delivery("Can’t send this draft. Check the project and Ask first access.", false);
                        }
                        Err(_)=>this.local_cli.notice=if queued_chat {"The saved queue or chat changed, or the selected Chat is ineligible. Refresh the paused queue and review a ready text-only Chat with Ask approval."}
                            else if queued {"The saved queue or chat changed. Refresh the queue and review a ready text-only Plan with Ask approval."}
                            else{"This saved prompt is unavailable for a restricted run. A text-only draft, Ask approval, and an idle Muse chat are required."}.into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn saved_turn_review_current(&self, token: &Arc<()>) -> bool {
        let cli = &self.local_cli;
        self.section == Section::Code && !self.closing && !self.opening
            && !cli.uncertain && cli.expanded && !cli.live.connected()
            && Arc::ptr_eq(token, &cli.turn.review_token) && cli.turn.review.is_some()
            && cli.reviewer.request.is_none()
            && cli.review.as_ref().is_some_and(|(owner, check)| {
                *check == Check::Turn && self.cli_target().as_ref() == Some(owner)
            })
    }

    pub(super) fn saved_turn_confirm(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        if let Some(request)=self.local_cli.reviewer.request.as_ref(){return self.reviewer_confirm(request,busy,cx);}
        let pane = &self.local_cli.turn;
        let Some(review) = &pane.review else {
            return div();
        };
        let input = review.input();
        let queued_chat = review.queued_chat_position();
        let mode = match input.mode {
            RestrictedTurnMode::Plan => "Read-only plan",
            RestrictedTurnMode::ChatNoShell => "Chat with shell disabled",
            _ => return div(),
        };
        let mut panel = div()
            .id("ordinary.saved.turn.review")
            .max_h(px(320.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2().p_3().rounded_xl().border_1().border_color(cx.theme().border)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{mode} · {}", input.approval)))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(input.workspace_root.clone()))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(format!(
                "{} · {} reasoning · Budget {}", input.model.as_deref().unwrap_or("Muse default"),
                input.reasoning, input.budget.as_deref().unwrap_or("Muse default"))));
        if let Some(position) = queued_chat {
            panel = panel.child(format!("Send only Chat {} with its saved settings and Ask approval. Muse can read, search and write within the restricted project scope, and use web search. Shell commands and direct web fetch are disabled. Other queued prompts stay paused in their current order. Your draft stays saved.", position + 1));
        } else if input.mode == RestrictedTurnMode::Plan {
            panel = panel.child("Muse can read files and search. Writes, shell commands and web tools are disabled for this run.");
            if review.is_queued_plan() {
                panel = panel.child("Only this Plan will run with its saved settings. Other prompts stay paused in their current order. Your draft stays saved.");
            } else {
                let token = pane.review_token.clone();
                panel = panel
                    .child(Button::new("ordinary.saved.turn.review-models").ghost().compact()
                        .tooltip("Leave review and keep your draft")
                        .label("Change model")
                        .on_activate(busy || self.background_writes_active(), cx.listener(move |this, _, w, cx| {
                            if this.busy() || !this.saved_turn_review_current(&token)
                                || !this.allow_native_navigation(w, cx) {
                                return;
                            }
                            this.local_cli.turn.clear_review();
                            this.review_local_cli(Check::Models, cx);
                        })));
            }
        }
        let source = if let Some(position) = queued_chat {
            format!("Queued Chat {}", position + 1)
        } else { match review.queued_plan_position() {
            Some(0) => "First queued Plan".to_owned(),
            Some(position) => format!("Queued Plan {}", position + 1),
            None => "Saved draft".to_owned(),
        }};
        panel = panel.child(format!("{source} · {}", input.draft_text));
        for f in &input.files {panel=panel.child(format!("Selected file · {} · SHA-256 {}",f.path,f.hash));}
        panel = panel.child(
            Button::new("ordinary.saved.turn.show-prompt").ghost().compact()
                .label(if pane.expanded {
                    "Hide prepared prompt"
                } else {
                    "View prompt and context"
                })
                .on_activate(
                    busy,
                    cx.listener(|this, _, _, cx| {
                        this.local_cli.turn.expanded = !this.local_cli.turn.expanded;
                        cx.notify();
                    }),
                ),
        );
        if pane.expanded {
            let count = input.prompt.chars().count();
            panel = panel.child(
                input
                    .prompt
                    .chars()
                    .skip(pane.page * 2000)
                    .take(2000)
                    .collect::<String>(),
            );
            if pane.page > 0 {
                panel = panel.child(
                    Button::new("ordinary.saved.turn.previous")
                        .label("Previous prompt page")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.local_cli.turn.page =
                                    this.local_cli.turn.page.saturating_sub(1);
                                cx.notify();
                            }),
                        ),
                );
            }
            if (pane.page + 1) * 2000 < count {
                panel = panel.child(
                    Button::new("ordinary.saved.turn.next")
                        .label("More of this prompt")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.local_cli.turn.page += 1;
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        let send_token = pane.review_token.clone();
        let cancel_token = pane.review_token.clone();
        let actions = div().flex().items_center().flex_wrap().gap_2()
            .child(
                Button::new("ordinary.saved.turn.send").primary()
                    .label(if let Some(position) = queued_chat {
                        format!("Choose Muse CLI and send only Chat {} · shell disabled", position + 1)
                    } else if self.local_cli.access.is_some() { "Send with restricted access".into() }
                    else { "Choose Muse CLI and send".into() })
                    .on_activate(
                        busy || self.background_writes_active() && (queued_chat.is_some() || self.local_cli.access.is_none()),
                        cx.listener(move |this, _, w, cx| {
                            if !this.saved_turn_review_current(&send_token) { return; }
                            if queued_chat.is_some() {
                                this.select_local_cli(Check::Turn,w,cx);
                            } else if let Some(authority)=this.local_cli.access.as_ref().map(|a| a.connection.clone()) {
                                if !this.selected_chat_busy() && !this.local_cli.uncertain && this.allow_native_navigation(w,cx)
                                    && this.local_cli.review.as_ref().is_some_and(|(owner,check)|*check==Check::Turn && this.cli_target().as_ref()==Some(owner)) {
                                    this.local_cli.review=None;
                                    this.run_selected_turn(RunAuthority::Connected(authority),None,None,w,cx);
                                }
                            } else {this.select_local_cli(Check::Turn,w,cx);}
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.saved.turn.cancel-review").ghost()
                    .label("Cancel")
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            if !this.saved_turn_review_current(&cancel_token) { return; }
                            this.local_cli.review = None;
                            this.local_cli.turn.clear_review();
                            cx.notify();
                        }),
                    ),
            );
        div().child(panel.child(actions))
    }

    pub(super) fn execute_saved_turn(
        &mut self,
        image: Arc<VerifiedMuseExecutable>,
        picker: MuseImagePicker,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_selected_turn(RunAuthority::Selected(image), Some(picker), None, w, cx);
    }

    pub(in crate::ordinary_startup_view) fn mobile_send_exec(
        &mut self, target: &Selection, receipt: MobileReceipt, text: String,
        w: &mut Window, cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let cli = &self.local_cli;
        if !cli.owns_mobile_chat(target) || cli.preview_blocked() || cli.turn.review.is_some()
            || cli.reviewer.request.is_some() || cli.live.connected() || !self.new_chat_process_available()
        {
            return Err("Finish the current desktop request before sending.");
        }
        let connection = cli.queue_connection().filter(|connection| connection.is_connected())
            .ok_or("Connect Muse to this chat on your desktop first.")?;
        self.run_selected_turn(RunAuthority::Connected(connection), None, Some((text, receipt)), w, cx);
        Ok(())
    }

    pub(in crate::ordinary_startup_view) fn mobile_stop_exec(
        &mut self, receipt: MobileReceipt, cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let cli = &mut self.local_cli;
        if let Some(cancel) = cli.turn.stop_signal() {
            if cli.turn.reviewer_active || cli.turn.mobile_stop.is_some() {
                return Err("Review the active request on your desktop.");
            }
            cli.turn.mobile_stop = Some(receipt);
            cancel.store(true, Ordering::Release);
            cli.notice = "Stopping Muse at the paired device’s request…".into();
        } else if cli.running || cli.uncertain {
            return Err("Check this connection on your desktop before disconnecting.");
        } else if cli.access.take().is_some() {
            cli.last_completed = None;
            cli.notice = "Restricted Muse connection disconnected.".into();
            receipt.completed();
        } else {
            return Err("There is no active Muse connection for this chat.");
        }
        cx.notify();
        Ok(())
    }

    fn run_selected_turn(
        &mut self, authority: RunAuthority, picker: Option<MuseImagePicker>,
        mobile: Option<(String, MobileReceipt)>, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.new_chat_process_available(){self.local_cli.notice="Four other chats hold a connection or await shutdown confirmation.".into(); cx.notify();return;}
        let queued_chat = self.local_cli.turn.review.as_ref().and_then(SavedExecReview::queued_chat_position).is_some();
        if queued_chat && matches!(&authority, RunAuthority::Connected(_)) {
            self.local_cli.notice = "Choose a verified Muse CLI for this individual queued Chat.".into();
            cx.notify();
            return;
        }
        let mut review=self.local_cli.turn.review.take();
        let requested_model = review.as_ref().and_then(|r| r.input().model.clone());
        let reviewer=self.local_cli.reviewer.request.take();
        if [review.is_some(), reviewer.is_some(), mobile.is_some()].into_iter().filter(|set| *set).count() != 1 {
            return;
        }
        let is_reviewer=reviewer.is_some();
        let Some(owner)=self.local_cli.owner.clone() else{return;};
        let completed_owner=self.cli_target();
        let (send_navigation,received_navigation)=mpsc::sync_channel(1);
        let profile=self.saved.profile.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let reviewer_run = if let Some(request) = &reviewer {
            let Some(run) = reviewer_cancel::Run::bind(self, request, cancel.clone()) else {
                self.local_cli.notice = "The reviewer’s parent chat changed. Review the question again.".into();
                cx.notify();
                return;
            };
            Some(run)
        } else { None };
        self.local_cli.turn.reviewer_active=is_reviewer;
        self.local_cli.turn.reviewer_run = reviewer_run.clone();
        self.local_cli.turn.stop_review = None;
        self.local_cli.turn.stop_outcome = None;
        let actor_cancel = cancel.clone();
        let selection = self.local_cli.selection.clone();
        let updates=Arc::new(std::sync::Mutex::new(preview::Update::default()));
        let pending=updates.clone();
        let final_updates=updates.clone();
        let monitor=cancel.clone();
        let monitored_owner=owner.clone();
        self.local_cli.turn.track(cancel.clone());
        let chat_only = self.local_cli.turn.delivery.as_ref().is_some_and(|d| d.chat_only);
        self.local_cli.turn.begin_delivery();
        self.local_cli.running = true;
        let mobile_target = mobile.as_ref().map(|_| owner.clone());
        let from_mobile = mobile.is_some();
        self.local_cli.notice = if from_mobile { "Checking a message from your paired device…" }
            else { "Checking the selected Muse CLI…" }.into();
        let job = cx.background_executor().spawn(async move {
            if let (Some(target), Some((text, receipt))) = (mobile_target, &mobile) {
                let prepared = SavedExecReview::load_mobile(
                    profile.clone(), &target.project_id, target.task_id.as_deref().unwrap_or(""), text,
                    receipt.clone(), Instant::now() + Duration::from_secs(12),
                );
                match prepared {
                    Ok(saved) => review = Some(saved),
                    Err(error) => {
                        receipt.failed("The selected chat or its permissions changed. Review it on your desktop.");
                        if let Ok(mut batch) = pending.lock() { batch.closed = true; }
                        return (Err(SavedTurnError::from(error)), None, false, false, None);
                    }
                }
            }
            // Retain the explicit failure event independently of the UI
            // progress queue, which the monitor drains on its own cadence.
            let mut readiness_failure = None;
            let progress=|event:SavedTurnProgress<'_>|{
                if let SavedTurnProgress::ReadinessFailed { message, cleanup_unknown } = event {
                    readiness_failure = Some((message, cleanup_unknown));
                }
                if let Some((_, receipt)) = &mobile {
                    if matches!(event, SavedTurnProgress::Accepted) { receipt.completed(); }
                }
                if let Ok(mut batch)=pending.lock(){batch.accept(event);}
            };
            let mut blocked=false;
            let connected = matches!(&authority, RunAuthority::Connected(_));
            if let Some(draft) = review.as_mut().filter(|draft| {
                if connected { draft.is_background_eligible() } else { draft.can_chat_only() }
            }) {
                match draft.enable_background_navigation() {
                    Ok(lease) => blocked = send_navigation.send(lease).is_err(),
                    Err(_) => blocked = true,
                }
            }
            let result=if blocked {Err(SavedTurnError::Stale)}else{match (review,reviewer,authority){
                (Some(review), None, RunAuthority::Selected(image)) if chat_only =>
                    OrdinaryWorker::run_saved_chat_only(review, image, &selection, &actor_cancel, progress),
                _ if chat_only => Err(SavedTurnError::Invalid),
                (Some(review), None, RunAuthority::Connected(ready))=>ready.run(review,&actor_cancel,progress),
                (Some(review), None, RunAuthority::Selected(image))=>OrdinaryWorker::run_saved_turn(review,image,&selection,&actor_cancel,progress),
                (None,Some(request),RunAuthority::Selected(image))=>request.retained_create(image,&selection,Instant::now()+Duration::from_secs(8)).map_err(|_|SavedTurnError::Stale).and_then(|grant|grant.submit(&actor_cancel,progress)),
                _=>Err(SavedTurnError::Invalid)
            }};
            // Retire the live cancellation token before any sidebar I/O.
            let stop_requested = reviewer_run.is_some_and(|run| run.finish());
            if let Some((_, receipt)) = &mobile {
                match &result {
                    Ok(saved) if saved.acceptance == "accepted" => receipt.completed(),
                    Ok(saved) if saved.acceptance == "rejected" => receipt.failed("Muse did not receive the message."),
                    Err(SavedTurnError::Invalid | SavedTurnError::Stale) => receipt.failed("The saved chat or connection changed."),
                    _ => receipt.unknown(),
                }
            }
            if let Ok(mut batch)=pending.lock(){batch.closed=true;}
            let sidebar=if is_reviewer{
                OrdinaryWorker::open_bootstrap_sidebar(profile,Instant::now()+READ_BUDGET).ok()
                    .flatten().and_then(|value|serde_json::from_value::<Sidebar>(value).ok())
            }else{None};
            (result,sidebar,blocked,stop_requested,readiness_failure)
        });
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(45))
                    .await;
                if let Ok(lease)=received_navigation.try_recv(){
                    if this.update(cx,|this,cx|{
                        if let Some(cli)=this.turn_runtime_mut(&monitored_owner,&monitor){cli.navigation=Some(lease);cx.notify();}
                    }).is_err(){break;}
                }
                let Ok(mut state)=updates.lock() else{break;};
                let batch=std::mem::take(&mut *state);
                drop(state);
                if batch.stage.is_some() || batch.prompt_id.is_some() || !batch.text.is_empty() {
                    if this.update(cx,|this,cx|{
                        let selected=this.selected.as_ref()==Some(&monitored_owner);
                        let Some(cli)=this.turn_runtime_mut(&monitored_owner,&monitor) else{return;};
                        if let (Some(id), Some(d)) = (batch.prompt_id, cli.turn.delivery.as_mut()) {
                            d.prompt_id = Some(id);
                        }
                        if let Some(stage)=batch.stage{
                            cli.turn.progress=Some(stage);cli.notice=stage.notice().into();
                        }
                        if !monitor.load(Ordering::Acquire) && !batch.text.is_empty(){
                            cli.turn.preview.append(&batch.text);
                            if cli.notice!="Muse is replying…"{cli.notice="Muse is replying…".into();}
                        }
                        if selected || batch.stage.is_some(){cx.notify();}
                    }).is_err(){break;}
                }
                if batch.closed || Arc::strong_count(&updates)==1 {break;}
            }
        })
        .detach();
        cx.spawn_in(w,async move|this,cx|{
            let (result,sidebar,blocked,stop_requested,readiness_failure)=job.await;
            drop(picker);
            let _=this.update_in(cx,|this,w,cx|{
                if !is_reviewer {
                    if let Ok(receipt)=&result {this.notices.observe_live_receipt(&owner,&receipt.prompt_id);}
                }
                let foreground=this.local_cli.owner.as_ref()==Some(&owner)
                    && (!is_reviewer || this.local_cli.turn.reviewer_run.as_ref().is_some_and(|run| run.bound_to(this)));
                let can_publish = foreground && !this.navigation.writing;
                let Some(cli)=this.turn_runtime_mut(&owner,&cancel) else{return;};
                let stop_notice = stop_requested.then(|| reviewer_cancel::outcome_notice(&result));
                if let Some(receipt) = cli.turn.mobile_stop.take() {
                    cli.access = None;
                    cli.last_completed = None;
                    match &result {
                        Ok(saved) if saved.cleanup_confirmed => receipt.completed(),
                        Err(SavedTurnError::Invalid | SavedTurnError::Stale) => receipt.completed(),
                        _ => receipt.unknown(),
                    }
                }
                let sent = result.as_ref().is_ok_and(|r| r.cleanup_confirmed && r.acceptance == "accepted" && r.result == "completed");
                let offer_chat_only = matches!(result, Err(SavedTurnError::Invalid))
                    && readiness_failure == Some((OrdinaryWorker::CHAT_ONLY_AVAILABLE, false))
                    && !cli.turn.accepted() && cli.access.is_none();
                let mut delivery = cli.turn.delivery.take();
                if let (Some(d), Ok(receipt)) = (delivery.as_mut(), &result) {
                    d.prompt_id = Some(receipt.prompt_id.clone());
                }
                let was_cancelled = cancel.load(Ordering::Acquire);
                let mut tail = std::mem::take(&mut cli.turn.preview);
                cli.turn=SavedTurn::default();
                cli.navigation=None;
                cli.running=false;
                cli.notice=match result{
                    Ok(receipt)=>{
                        cli.uncertain=!receipt.cleanup_confirmed;
                        if !is_reviewer && receipt.cleanup_confirmed && receipt.acceptance=="accepted" && receipt.result=="completed" {
                            cli.last_completed=completed_owner;
                        }
                        if let Some(d) = delivery.as_mut().filter(|_| !sent) {
                            let (message, action) = send_feedback(
                                &receipt.acceptance, &receipt.result, receipt.cleanup_confirmed,
                                receipt.fault, requested_model.as_deref(),
                            );
                            d.action = action;
                            message.into()
                        } else {
                            format!("Muse run · {} · {}",receipt.acceptance,receipt.result)
                        }
                    }
                    Err(SavedTurnError::Unconfirmed)=>{
                        cli.uncertain=true;
                        if let Some((reason, cleanup_unknown)) = readiness_failure {
                            let followup = if cleanup_unknown {
                                "Cleanup could not be confirmed. Review the last Muse attempt before trying again."
                            } else {
                                "The last Muse attempt remains unconfirmed. Review it before trying again."
                            };
                            format!("{reason} {followup}")
                        } else {
                            "The last Muse run needs review. Check its saved receipt before trying again.".into()
                        }
                    }
                    Err(SavedTurnError::Stale) if blocked=>"Another active chat or project operation prevents this run. Review the active chats before trying again.".into(),
                    Err(SavedTurnError::Stale)=>stale_turn_notice(is_reviewer).into(),
                    Err(SavedTurnError::Invalid)=>readiness_failure
                        .map(|(message, _)| message).unwrap_or("The restricted run could not be started for this saved chat and CLI.").into(),
                };
                if let Some(ref mut d) = delivery {
                    if sent && can_publish {
                        d.phase = DeliveryPhase::Committing;
                        // The worker can complete before the next presentation tick.
                        // Drain the last suffix once and keep it until history lands.
                        if let Ok(mut end) = final_updates.lock() {
                            tail.append(&std::mem::take(&mut end.text));
                        }
                        tail.finish();
                        cli.turn.preview = tail;
                        cli.turn.delivery = delivery;
                    } else if offer_chat_only && !was_cancelled && !cli.uncertain && !d.chat_only {
                        d.phase = DeliveryPhase::NeedsSandbox;
                        cli.turn.delivery = delivery;
                    } else if !sent && (!was_cancelled || cli.uncertain) {
                        if let Some((reason, false)) = readiness_failure {
                            if reason == OrdinaryWorker::CHAT_SIGN_IN_REQUIRED {
                                d.action = DeliveryAction::SignIn;
                            } else if reason == OrdinaryWorker::CHAT_ACCOUNT_UNVERIFIED {
                                d.action = DeliveryAction::Account;
                            }
                        }
                        cli.turn.delivery = delivery;
                        cli.turn.fail_delivery(&cli.notice, false);
                    }
                }
                if !can_publish {cx.notify();return;}
                if queued_chat {
                    // The exact held queue review is consumed by this one-shot attempt.
                    // Opening the queue again reads back the saved disposition.
                    this.prompt_queue.dismiss();
                }
                let refreshed = sidebar.is_some();
                if let Some(sidebar)=sidebar{
                    this.saved.sidebar=sidebar;
                    this.selected=this.saved.sidebar.active.clone();
                    this.messages.clear();
                    this.before=None;
                    this.local_cli.reviewer=Default::default();
                }else if is_reviewer{
                    this.local_cli.uncertain=true;
                    this.local_cli.notice="Reopen the workspace to check the reviewer chat and its saved receipt.".into();
                }
                if let Some(notice) = stop_notice {
                    this.record_reviewer_stop(notice, refreshed);
                }
                if !from_mobile || !this.composer.blocks_mobile_send(w, cx) { this.composer.detach(); }
                if sent && this.chat_selection_busy() {
                    this.settle_inline_send(false);
                } else {
                    this.read_history(false,w,cx);
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn active_saved_turn(&self, cx: &mut Context<Self>) -> Div {
        if self.local_cli.turn.reviewer_active {
            return self.active_reviewer_controls(cx);
        }
        let owner=self.local_cli.owner.clone();
        let active=self.local_cli.turn.stop_signal();
        div()
            .flex()
            .gap_2()
            .child(
                div()
                    .id("ordinary.saved.turn.status")
                    .role(Role::Status)
                    .aria_label(self.local_cli.notice.clone())
                    .child(self.local_cli.notice.clone()),
            )
            .child(
                Button::new("ordinary.saved.turn.stop")
                    .label("Stop this Muse run")
                    .on_activate(
                        self.local_cli
                            .turn
                            .cancel
                            .as_ref()
                            .is_none_or(|c| c.load(Ordering::Acquire)),
                        cx.listener(move|this, _, _, cx| {
                            let (Some(owner),Some(c))=(&owner,&active) else{return;};
                            let Some(cli)=this.turn_runtime_mut(owner,c) else{return;};
                            c.store(true, Ordering::Release);
                            cli.notice = "Stopping the Muse run…".into();
                            cx.notify();
                        }),
                    ),
            )
    }
}

#[cfg(test)]
mod plan_review_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn leaving_review_invalidates_old_actions_and_resets_context() {
        let mut turn = SavedTurn::default();
        let token = turn.review_token.clone();
        turn.expanded = true;
        turn.page = 2;
        turn.clear_review();
        assert!(!Arc::ptr_eq(&turn.review_token, &token));
        assert!(!turn.expanded);
        assert_eq!(turn.page, 0);
    }
}
