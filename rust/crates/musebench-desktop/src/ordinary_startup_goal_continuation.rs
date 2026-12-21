use super::*;
use crate::ordinary_startup_view::settings_routes::mobile::MobileReceipt;
use crate::muse_image_picker::{FilePoll, GoalNodePicker};
use musebench_platform::process::SavedGoalContinuation;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Continuation {
    rounds: u8,
    minutes: u8,
    review: Option<SavedGoalContinuation>,
    picker: Option<GoalNodePicker>,
    cancel: Option<Arc<AtomicBool>>,
    mobile_stop: Option<MobileReceipt>,
    notice: String,
}
impl Default for Continuation {
    fn default() -> Self {
        Self {
            rounds: 3,
            minutes: 10,
            review: None,
            picker: None,
            cancel: None,
            mobile_stop: None,
            notice: String::new(),
        }
    }
}
impl Continuation {
    pub(super) fn invalidate_review(&mut self) {
        if self.review.take().is_some() {
            if let Some(mut picker) = self.picker.take() { picker.revoke(); }
            self.notice = "The objective or its saved state changed. Choose the validation executable and review continuation again.".into();
        }
    }
}
impl Drop for Continuation {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
        }
        if let Some(p) = &mut self.picker {
            p.revoke();
        }
    }
}
impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn mobile_stop_goal(
        &mut self, target: &Selection, receipt: &MobileReceipt,
    ) -> Result<bool, &'static str> {
        let flow = &mut self.goal.flow;
        let Some(cancel) = &flow.cancel else { return Ok(false); };
        if self.goal.bound.as_ref() != Some(target) || flow.mobile_stop.is_some() {
            return Err("Review the active goal on your desktop.");
        }
        flow.mobile_stop = Some(receipt.clone());
        cancel.store(true, Ordering::Release);
        flow.notice = "Stopping goal continuation…".into();
        Ok(true)
    }

    fn choose_goal_validator(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.goal.dirty(w, cx) || self.goal.uncertain || self.closing {
            return;
        }
        let Some(owner) = self
            .cli_target()
            .filter(|s| Some(s) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let Some(connection) = self.local_cli.queue_connection() else {
            return;
        };
        let (rounds, minutes) = (self.goal.flow.rounds, self.goal.flow.minutes);
        let selection = format!("goal:{}:{}:{rounds}:{minutes}", owner.project_id, task);
        let Ok(mut picker) = GoalNodePicker::begin(&selection, w, cx) else {
            self.goal.flow.notice = "The validation executable chooser could not open.".into();
            cx.notify();
            return;
        };
        self.goal.flow.review = None;
        self.goal.flow.picker = None;
        self.goal.flow.notice =
            "Choose the Node executable used by this project's saved validation scripts.".into();
        self.goal.pending = true;
        let profile = self.saved.profile.clone();
        cx.spawn_in(w,async move|this,cx|{
            let node=loop {
                let result=this.update_in(cx,|s,w,cx|picker.poll(!s.closing && s.goal.pending && s.section==Section::Goal && s.saved.sidebar.active.as_ref()==Some(&owner) && s.selected.as_ref()==Some(&owner),w,cx));
                match result {Ok(FilePoll::Ready(image))=>break Ok(image),Ok(FilePoll::Verifying|FilePoll::Waiting)=>cx.background_executor().timer(Duration::from_millis(30)).await,
                    Ok(FilePoll::Cancelled)=>break Err("Validation executable selection cancelled."),_=>break Err("This Node executable could not be verified against the supported version.")}
            };
            let result=match node{
                Ok(node)=>{let p=owner.project_id.clone();cx.background_executor().spawn(async move{
                    SavedGoalContinuation::review(profile,&p,&task,connection,Arc::new(node),&selection,rounds,minutes,Instant::now()+Duration::from_secs(15))
                    .map_err(|_|"The saved objective, validation scripts, restricted connection or selected workspace could not be verified.")
                }).await},Err(reason)=>Err(reason)
            };
            let _=this.update(cx,|s,cx|{
                s.goal.pending=false;
                if s.selected.as_ref()==Some(&owner) && s.section==Section::Goal{
                    match result {Ok(review)=>{s.goal.flow.review=Some(review);s.goal.flow.picker=Some(picker);s.goal.flow.notice.clear();},
                        Err(reason)=>{s.goal.flow.notice=reason.into();}}
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn run_goal_continuation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.closing
            || self.goal.uncertain
            || self.goal.dirty(w, cx)
            || self.selected != self.saved.sidebar.active
        {
            return;
        }
        let Some(selected)=self.selected.clone()else{return;};
        let Some(review) = self.goal.flow.review.take() else {
            return;
        };
        let Some(picker) = self.goal.flow.picker.take() else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.goal.flow.cancel = Some(cancel.clone());
        self.goal.pending = true;
        self.goal.flow.notice = "Starting the reviewed goal…".into();
        let target=selected.clone();let profile=self.saved.profile.clone();
        let connection = self.local_cli.queue_connection();
        let (tx, rx) = std::sync::mpsc::channel();
        let job = cx.background_executor().spawn(async move {
            let result = review.run(&cancel, |p| {
                let _ = tx.send(p);
            });
            drop(tx);
            let latest=target.task_id.as_ref().and_then(|task|OrdinarySavedNavigation::review_goal(profile,&target.project_id,task,Instant::now()+Duration::from_secs(8)).ok());
            (result,latest)
        });
        cx.spawn_in(w,async move|this,cx|{
            loop {
                match rx.try_recv(){
                    Ok(s)=>{let _=this.update(cx,|v,cx|{v.goal.flow.notice=s;cx.notify();});}
                    Err(std::sync::mpsc::TryRecvError::Empty)=>cx.background_executor().timer(Duration::from_millis(60)).await,
                    Err(std::sync::mpsc::TryRecvError::Disconnected)=>break,
                }
            }
            let (result,latest)=job.await;drop(picker);
            let _=this.update_in(cx,|v,w,cx|{
                v.goal.pending=false;v.goal.flow.cancel=None;
                if let Some(receipt) = v.goal.flow.mobile_stop.take() {
                    let confirmed = result.is_ok() && connection.as_ref().is_some_and(|c| c.is_connected());
                    if let Some(connection) = connection { connection.disconnect(); }
                    v.local_cli.retire_disconnected_access();
                    if confirmed { receipt.completed(); } else { receipt.unknown(); }
                }
                v.goal.owner=None;v.goal.bound=None;
                if v.selected.as_ref()==Some(&selected) && v.saved.sidebar.active.as_ref()==Some(&selected) {
                    if let Some(goal)=latest {
                        v.goal.original=goal.objective.clone().unwrap_or_default();
                        v.goal.input.update(cx,|input,cx|input.set_value(v.goal.original.clone(),w,cx));
                        v.goal.owner=Some(goal);v.goal.bound=Some(selected);
                    }
                }
                v.composer.detach();
                v.goal.flow.notice=match result{Ok(done)=>format!("Goal stopped. {}.",done.reason),
                    Err(musebench_platform::process::SavedTurnError::Unconfirmed)=>{v.goal.uncertain=true;"The final state could not be confirmed. Reopen this workspace to inspect the saved goal and run.".into()},
                    Err(_)=>"The goal could not start with the reviewed workspace and permissions.".into()};
                v.read_history(false,w,cx);cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn goal_continuation_controls(&self, dirty: bool, cx: &mut Context<Self>) -> Div {
        let flow = &self.goal.flow;
        let mut row = div().flex().flex_col().gap_2();
        if !flow.notice.is_empty() {
            row = row.child(
                div()
                    .id("ordinary.goal.continuation.status")
                    .role(Role::Status)
                    .aria_label(flow.notice.clone())
                    .child(flow.notice.clone()),
            );
        }
        if flow.cancel.is_some() {
            return row.child(
                Button::new("ordinary.goal.continuation.stop")
                    .label("Stop goal continuation")
                    .on_activate(
                        false,
                        cx.listener(|s, _, _, cx| {
                            if let Some(c) = &s.goal.flow.cancel {
                                c.store(true, Ordering::Release);
                                s.goal.flow.notice =
                                    "Stopping the active goal and its process…".into();
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        if self.cli_target().is_none() {
            return row;
        }
        if self.local_cli.queue_connection().is_none() {
            return row.child("To continue a saved goal, connect with restricted access under Muse connection in Code.");
        }
        let blocked = self.goal.pending || dirty || self.goal.uncertain || self.closing;
        if let Some(review) = &flow.review {
            let decl = review.declaration();
            let rounds = review.budget();
            let mut info = format!(
                "Objective: {}\nWorkspace: {}\nNode executable: {}\nBudget: {} rounds, {} minutes",
                review.objective(),
                decl["root"].as_str().unwrap_or(""),
                decl["node"].as_str().unwrap_or(""),
                rounds.0,
                rounds.1
            );
            if let Some(scripts) = decl["scripts"].as_array() {
                for check in scripts {
                    let args = check["argv"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    info.push_str(&format!(
                        "\n{}: {}. Node arguments: {}",
                        check["name"].as_str().unwrap_or(""),
                        check["command"].as_str().unwrap_or(""),
                        args
                    ));
                }
            }
            return row
                .child(
                    div()
                        .id("ordinary.goal.continuation.review")
                        .role(Role::Group)
                        .aria_label(info.clone())
                        .child(info),
                )
                .child(
                    Button::new("ordinary.goal.continuation.run")
                        .label("Start reviewed goal continuation")
                        .on_activate(
                            blocked,
                            cx.listener(|s, _, w, cx| s.run_goal_continuation(w, cx)),
                        ),
                )
                .child(
                    Button::new("ordinary.goal.continuation.discard")
                        .label("Discard continuation review")
                        .on_activate(
                            self.goal.pending,
                            cx.listener(|s, _, _, cx| {
                                s.goal.flow.review = None;
                                s.goal.flow.picker = None;
                                cx.notify();
                            }),
                        ),
                );
        }
        let budget = format!(
            "Goal budget · {} rounds · {} minutes",
            flow.rounds, flow.minutes
        );
        row = row.child(
            div()
                .id("ordinary.goal.continuation.budget")
                .role(Role::Group)
                .aria_label(budget.clone())
                .child(budget),
        );
        for (id, label, round, delta) in [
            ("ordinary.goal.round.minus", "Fewer rounds", true, -1i16),
            ("ordinary.goal.round.plus", "More rounds", true, 1),
            ("ordinary.goal.minute.minus", "Fewer minutes", false, -1),
            ("ordinary.goal.minute.plus", "More minutes", false, 1),
        ] {
            let value = if round { flow.rounds } else { flow.minutes };
            let changed = i16::from(value) + delta;
            let bound = if round { 8 } else { 60 };
            row = row.child(Button::new(id).label(label).on_activate(
                blocked || !(1..=bound).contains(&changed),
                cx.listener(move |s, _, _, cx| {
                    if round {
                        s.goal.flow.rounds = changed as u8;
                    } else {
                        s.goal.flow.minutes = changed as u8;
                    }
                    cx.notify();
                }),
            ));
        }
        row.child(
            Button::new("ordinary.goal.continuation.choose")
                .label("Choose validation executable and review goal")
                .on_activate(
                    blocked,
                    cx.listener(|s, _, w, cx| s.choose_goal_validator(w, cx)),
                ),
        )
    }
}
