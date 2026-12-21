use crate::muse_image_picker::{FilePoll, GoalNodePicker};
use musebench_platform::ordinary_profile::{
    OrdinaryProfile, SavedProjectChecks, SavedWorktreeSetup,
};
use musebench_platform::windows_services::VerifiedGoalNode;

include!("ordinary_startup_managed_terminal.rs");

#[derive(Default)]
struct SetupView {
    terminal_input: Option<Entity<InputState>>,
    stdin_field: Option<Entity<InputState>>,
    paste_review: Option<TerminalPasteReview>,
    terminal_find: Option<TerminalFind>,
    terminal: Option<Arc<CommandTerminal>>,
    review: Option<SavedWorktreeSetup>,
    review_stamp: Arc<()>,
    outputs: Option<OutputView>,
    last_result: Option<(Selection, String)>,
    catalog: Option<Arc<SavedProjectChecks>>,
    validation: Vec<String>,
    picker: Option<GoalNodePicker>,
    cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
}
// A picker result belongs to the profile, generation and review that opened it.
fn check_picker_current<T>(expected_profile: &Arc<T>, current_profile: &Arc<T>, expected_stamp: &Arc<()>, current_stamp: &Arc<()>, expected_generation: &str, current_generation: &str) -> bool {
    Arc::ptr_eq(expected_profile, current_profile) && Arc::ptr_eq(expected_stamp, current_stamp)
        && expected_generation == current_generation
}

#[::core::prelude::v1::test]
fn project_check_picker_rejects_replaced_owner_or_review() {
    let profile = Arc::new(());
    let stamp = Arc::new(());
    assert!(check_picker_current(&profile, &profile.clone(), &stamp, &stamp.clone(), "one", "one"));
    assert!(!check_picker_current(&profile, &Arc::new(()), &stamp, &stamp, "one", "one"));
    assert!(!check_picker_current(&profile, &profile, &stamp, &Arc::new(()), "one", "one"));
    assert!(!check_picker_current(&profile, &profile, &stamp, &stamp, "one", "two"));
}

fn managed_setup_availability(has_scripts: bool) -> &'static str {
    if has_scripts {
        "Only supported setup scripts are shown. Each script requires a runtime and review before it runs."
    } else {
        "No supported setup scripts are available for this checkout. Unsupported declarations cannot be run here."
    }
}

// A stop request is a request, not a cleanup receipt. Keep the owner until
// the worker settles, but do not offer repeated activation while it stops.
fn stop_button_state(flag: &std::sync::atomic::AtomicBool) -> (&'static str, bool) {
    if flag.load(TerminalOrder::Acquire) { ("Stopping command…", true) }
    else { ("Stop this command", false) }
}

#[cfg(test)]
mod stop_button_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn setup_availability_distinguishes_empty_and_reviewable_lists() {
        let empty = managed_setup_availability(false);
        let available = managed_setup_availability(true);
        assert!(empty.contains("No supported setup scripts"));
        assert!(available.contains("review"));
        assert_ne!(empty, available);
    }
    #[::core::prelude::v1::test]
    fn stop_stays_pending_until_owner_is_retired() {
        let flag = std::sync::atomic::AtomicBool::new(false);
        assert_eq!(stop_button_state(&flag), ("Stop this command", false));
        flag.store(true, TerminalOrder::Release);
        assert_eq!(stop_button_state(&flag), ("Stopping command…", true));
        assert_eq!(stop_button_state(&flag), ("Stopping command…", true));
    }
}
impl Navigation {
    pub(super) fn private_terminal(&self) -> bool {
        self.setup.stdin_field.is_some() || self.setup.terminal_find.is_some() || self.setup.terminal.as_ref().is_some_and(|t| t.input.is_some())
    }
    pub(super) fn activity_project_stop(&self) -> Option<Arc<std::sync::atomic::AtomicBool>> {
        self.setup.cancel.clone()
    }
    pub(super) fn stop_project_command(&self, expected: &Arc<TerminalFlag>) {
        if self.setup.cancel.as_ref().is_some_and(|flag| Arc::ptr_eq(flag, expected)) {
            self.setup.stop_command();
        }
    }
    pub(super) fn reviewing_setup(&self) -> bool {
        self.setup.review.is_some() || self.setup.picker.is_some() || self.setup.cancel.is_some()
    }
}
impl SetupView {
    fn stop_command(&self) {
        if let Some(flag) = &self.cancel {
            flag.store(true, TerminalOrder::Release);
            if let Some(input) = self.terminal.as_ref().and_then(|run| run.input.as_ref()) {
                input.discard_pending();
            }
        }
    }
}
impl Drop for SetupView {
    fn drop(&mut self) {
        self.stop_command();
        if let Some(p) = self.picker.as_mut() {
            p.revoke();
        }
    }
}
impl OrdinaryStartupView {
    fn review_managed_setup(
        &mut self,
        choice: Arc<SavedWorktreeChoice>,
        script: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = format!("setup:{}:{script}", choice.id());
        self.choose_local_check(
            &label,
            move |profile, p, t, node, s, d| {
                SavedWorktreeSetup::inspect(profile, p, t, &choice, &script, node, s, d)
            },
            w,
            cx,
        );
    }
    fn choose_local_check(
        &mut self,
        label: &str,
        review: impl FnOnce(
                Arc<OrdinaryProfile>,
                &str,
                Option<&str>,
                Arc<VerifiedGoalNode>,
                &str,
                Instant,
            ) -> Result<SavedWorktreeSetup, ColdComposerError>
            + Send
            + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || !self.allow_native_navigation(w, cx) {
            return;
        }
        let Some(owner) = self
            .selected
            .clone()
            .filter(|v| Some(v) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        let selection = format!(
            "project-check:{}:{}:{label}",
            owner.project_id,
            owner.task_id.as_deref().unwrap_or("new")
        );
        let Ok(mut picker) = GoalNodePicker::begin(&selection, w, cx) else {
            self.status = "The Node executable chooser could not open.".into();
            cx.notify();
            return;
        };
        let generation = self.saved.generation.clone();
        self.navigation.setup.review = None;
        self.navigation.setup.picker = None;
        self.navigation.setup.review_stamp = Arc::new(());
        let picker_stamp = self.navigation.setup.review_stamp.clone();
        let expected_profile = self.saved.profile.clone();
        self.loading = true;
        self.status = "Choose the Node executable for this project command.".into();
        let profile = self.saved.profile.clone();
        cx.spawn_in(w, async move |this, cx| {
            let node = loop {
                let result = this.update_in(cx, |v, w, cx| {
                    picker.poll(
                        !v.closing
                            && v.loading
                            && v.section == Section::Code
                            && check_picker_current(&expected_profile, &v.saved.profile, &picker_stamp,
                                &v.navigation.setup.review_stamp, &generation, &v.saved.generation)
                            && v.saved.sidebar.active.as_ref() == Some(&owner)
                            && v.selected.as_ref() == Some(&owner),
                        w,
                        cx,
                    )
                });
                match result {
                    Ok(FilePoll::Ready(image)) => break Ok(image),
                    Ok(FilePoll::Verifying | FilePoll::Waiting) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(35))
                            .await
                    }
                    Ok(FilePoll::Cancelled) => break Err("Executable selection cancelled."),
                    _ => break Err("The selected Node executable could not be verified."),
                }
            };
            let result = match node {
                Ok(node) => {
                    let target = owner.clone();
                    cx.background_executor()
                        .spawn(async move {
                            review(
                                profile,
                                &target.project_id,
                                target.task_id.as_deref(),
                                Arc::new(node),
                                &selection,
                                Instant::now() + Duration::from_secs(20),
                            )
                            .map_err(|_| "The selected checkout, scripts, or source files changed.")
                        })
                        .await
                }
                Err(reason) => Err(reason),
            };
            let _ = this.update(cx, |v, cx| {
                if !v.loading || !Arc::ptr_eq(&picker_stamp, &v.navigation.setup.review_stamp) {
                    return;
                }
                v.loading = false;
                if check_picker_current(&expected_profile, &v.saved.profile, &picker_stamp,
                    &v.navigation.setup.review_stamp, &generation, &v.saved.generation)
                    && v.selected.as_ref() == Some(&owner) && v.section == Section::Code
                    && v.saved.sidebar.active.as_ref() == Some(&owner)
                    && !v.closing && !v.opening {
                    match result {
                        Ok(review) => {
                            v.navigation.setup.review_stamp = Arc::new(());
                            v.navigation.setup.review = Some(review);
                            v.navigation.setup.picker = Some(picker);
                            v.status = "Review the project command before running it.".into();
                        }
                        Err(reason) => v.status = reason.into(),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn run_managed_setup(&mut self, interactive: bool, console: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.allow_native_navigation(w, cx) {
            return;
        }
        let Some(owner) = self.selected.clone().filter(|s| Some(s) == self.saved.sidebar.active.as_ref()) else { return; };
        if console && !interactive { return; }
        if interactive && !self.navigation.setup.review.as_ref().is_some_and(|r| r.supports_terminal_input()) {
            return;
        }
        let Some(review) = self.navigation.setup.review.take() else {
            return;
        };
        let Some(picker) = self.navigation.setup.picker.take() else {
            return;
        };
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let run = Arc::new(CommandTerminal::new(owner, self.saved.generation.clone(), &review, interactive, console));
        self.navigation.setup.stdin_field = interactive.then(|| Self::terminal_line_editor(w, cx));
        self.navigation.setup.terminal_input = None;
        self.navigation.setup.paste_review = None;
        self.navigation.setup.terminal_find = None;
        self.navigation.setup.terminal = Some(run.clone());
        self.navigation.setup.cancel = Some(stop.clone());
        let current = stop.clone();
        let pending = stop.clone();
        let refresh = run.clone();
        cx.spawn(async move |view, cx| {
            let mut prior = None;
            loop {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                if !view.update(cx, |v, cx| {
                    let setup = &v.navigation.setup;
                    if !setup.cancel.as_ref().is_some_and(|s| Arc::ptr_eq(s, &pending))
                        || !setup.terminal.as_ref().is_some_and(|t| Arc::ptr_eq(t, &refresh)) { return false; }
                    if v.selected.as_ref() != Some(&refresh.owner) || v.selected != v.saved.sidebar.active
                        || v.saved.generation != refresh.generation {
                        v.navigation.setup.paste_review=None;
                        if refresh.input.is_some() { v.navigation.setup.terminal_find=None; }
                        v.navigation.setup.stop_command();
                        return false;
                    }
                    if refresh.input.is_some() && (v.section != Section::Code || v.closing || v.opening) {
                        v.navigation.setup.terminal_find=None;
                    }
                    let current = refresh.input.as_ref().and_then(|input| input.progress());
                    if refresh.changed.swap(false, TerminalOrder::AcqRel) || current != prior { cx.notify(); }
                    prior = current;
                    true
                }).unwrap_or(false) { break; }
            }
        }).detach();
        self.navigation.writing = true;
        self.loading = true;
        self.status = "Running the reviewed project command…".into();
        let profile = self.saved.profile.clone();
        let job = cx.background_executor().spawn(async move {
            let limit = Duration::from_secs(review.timeout_seconds());
            let publish = |index, text: &str, finished| run.publish(index, text, finished);
            let result = if let Some(input) = &run.input {
                review.run_interactive(&stop, limit, input, publish)
            } else {
                review.run_observed(&stop, limit, publish)
            };
            if run.owner.task_id.is_none() {
                if let Ok(done) = &result { let _ = run.created_task.set(done.task_id.clone()); }
            }
            let sidebar =
                OrdinaryWorker::read_bootstrap_sidebar(profile, Instant::now() + READ_BUDGET)
                    .ok()
                    .flatten()
                    .and_then(|r| serde_json::from_value::<Sidebar>(r).ok());
            (result, sidebar)
        });
        cx.spawn_in(w,async move|this,cx|{let (result,sidebar)=job.await;drop(picker);let _=this.update_in(cx,|v,w,cx|{
            if !v.navigation.setup.cancel.as_ref().is_some_and(|flag| Arc::ptr_eq(flag, &current)) { return; }
            if v.navigation.setup.stdin_field.as_ref().is_some_and(|field| field.read(cx).value().is_empty()) {
                v.navigation.setup.stdin_field = None;
            }
            v.navigation.setup.paste_review=None;
            if interactive { v.navigation.setup.terminal_find=None; }
            v.navigation.setup.cancel=None;v.navigation.writing=false;v.loading=false;
            v.notices.refresh_activity();
            if let Some(sidebar)=sidebar{v.saved.sidebar=sidebar;v.selected=v.saved.sidebar.active.clone();}
            v.navigation.git_open=false;v.navigation.worktrees.clear();v.navigation.setup.catalog=None;
            let message:String=match result{
                Ok(done)=>{if done.status=="unknown"{v.navigation.unknown=true;}format!("Project check {}.",done.status)},
                Err(ColdComposerError::Unknown)=>{v.navigation.unknown=true;"The project command has an unconfirmed result. Reopen the saved workspace to inspect its check.".into()},
                Err(_)=>"The reviewed command could not run with this selection.".into(),
            };
            v.navigation.setup.last_result=v.selected.clone().map(|owner|(owner,message.clone()));
            v.status=message;v.composer.detach();v.read_history(false,w,cx);cx.notify();
        });}).detach();
        cx.notify();
    }
    fn managed_setup_controls(
        &self,
        mut panel: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if let Some(stop) = &self.navigation.setup.cancel {
            let (label, stopping) = stop_button_state(stop);
            let stop = stop.clone();
            panel = self.command_terminal(panel, cx);
            return panel.child(
                Button::new("ordinary.saved.worktrees.setup.stop")
                    .label(label)
                    .on_activate(
                        stopping,
                        cx.listener(move |v, _, _, cx| {
                            v.navigation.stop_project_command(&stop);
                            v.status = "Stopping the project command…".into();
                            cx.notify();
                        }),
                    ),
            );
        }
        if let Some(review) = &self.navigation.setup.review {
            let stamp = self.navigation.setup.review_stamp.clone();
            let back = stamp.clone();
            let owner = self.selected.clone();
            let generation = self.saved.generation.clone();
            let d = review.declaration();
            let detail = |id: &'static str, text: String| {
                div().id(id).role(Role::Label).aria_value(text.clone()).child(text)
            };
            panel = panel
                .child("Managed terminal · This runs local code with your user privileges. Only approve trusted scripts. Standard runs save the original output.")
                .child(detail("ordinary.saved.checks.operation", format!("Review {}", review.operation())))
                .child(detail("ordinary.saved.checks.root", d["root"].as_str().unwrap_or("").to_owned()));
            for script in d["scripts"].as_array().into_iter().flatten() {
                let line = format!(
                    "{} · {}",
                    script["name"].as_str().unwrap_or(""),
                    script["command"].as_str().unwrap_or("")
                );
                panel = panel.child(div().id(format!("ordinary.saved.checks.review.{}",script["name"].as_str().unwrap_or(""))).role(Role::Label).aria_value(line.clone()).child(line));
            }
            panel = panel
                .child(detail("ordinary.saved.checks.node", format!("Node {}", d["node"].as_str().unwrap_or(""))))
                .child(detail("ordinary.saved.checks.revision", format!("Source revision {}", review.revision())));
            let cwd = review.action_details().and_then(|a| a["cwd"].as_str()).unwrap_or(".");
            panel = panel.child(detail("ordinary.saved.checks.limit", format!(
                "Working folder {cwd} · {} seconds", review.timeout_seconds()
            )))
                .child(detail("ordinary.saved.checks.output-limit", format!(
                    "Each command can produce up to {} KiB of combined standard output and errors. If it exceeds this limit, the runner stops the command and its incomplete result cannot pass validation. Only the captured output is available.",
                    musebench_platform::process::MANAGED_COMMAND_OUTPUT_BYTES / 1024
                )));
            if review.creates_chat() {
                panel = panel.child(detail("ordinary.saved.checks.new-chat", "A new manual chat will hold this setup result.".into()));
            }
            if review.supports_terminal_input() {
                let approval = stamp.clone();
                let target = owner.clone();
                let expected = generation.clone();
                panel = panel.child("Optional line input · The script can read, echo or store your replies. Never enter secrets. MuseBench omits interactive input and output from saved logs. This run cannot pass validation.")
                    .child(Button::new("ordinary.terminal.interactive").label("Run reviewed command with line input")
                        .on_activate(disabled, cx.listener(move |v, _, w, cx| {
                            if v.closing || v.opening || v.navigation.unknown || v.section != Section::Code
                                || v.saved.generation != expected || v.selected != target
                                || !Arc::ptr_eq(&approval, &v.navigation.setup.review_stamp)
                                || !w.is_visible() || !w.is_window_active() { return; }
                            v.run_managed_setup(true, false, w, cx);
                        })));
                let approval = stamp.clone();
                let target = owner.clone();
                let expected = generation.clone();
                panel = panel.child("Optional Windows console mode · 80 × 24, filtered output and line input only. Input may be echoed. Never enter secrets. End input is unavailable because EOF is not reliable; use Stop this command. Console output and input are omitted from saved logs, and this run cannot pass validation.")
                    .child(Button::new("ordinary.terminal.console").label("Run reviewed command in Windows console mode")
                        .on_activate(disabled, cx.listener(move |v, _, w, cx| {
                            if v.closing || v.opening || v.navigation.unknown || v.section != Section::Code
                                || v.saved.generation != expected || v.selected != target
                                || !Arc::ptr_eq(&approval, &v.navigation.setup.review_stamp)
                                || !w.is_visible() || !w.is_window_active() { return; }
                            v.run_managed_setup(true, true, w, cx);
                        })));
            }
            panel = panel
                .child(
                    Button::new("ordinary.saved.worktrees.setup.confirm")
                        .label("Run reviewed command")
                        .on_activate(
                            disabled,
                            cx.listener(move |v, _, w, cx| {
                                if v.closing || v.opening || v.navigation.unknown || v.section != Section::Code
                                    || v.saved.generation != generation || v.selected != owner
                                    || !Arc::ptr_eq(&stamp, &v.navigation.setup.review_stamp)
                                    || !w.is_visible() || !w.is_window_active() { return; }
                                v.run_managed_setup(false, false, w, cx);
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.worktrees.setup.back")
                        .label("Back")
                        .on_activate(
                            disabled,
                            cx.listener(move |v, _, _, cx| {
                                if v.busy() || v.navigation.setup.review.is_none()
                                    || !Arc::ptr_eq(&back, &v.navigation.setup.review_stamp) { return; }
                                v.navigation.setup = Default::default();
                                cx.notify();
                            }),
                        ),
                );
        }
        panel
    }
    fn managed_setup_scripts(
        &self,
        mut panel: Div,
        choice: &Arc<SavedWorktreeChoice>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        panel = panel.child(managed_setup_availability(!choice.setup_scripts().is_empty()));
        for script in choice.setup_scripts() {
            let choice = choice.clone();
            let name = script.clone();
            panel = panel.child(
                Button::new(format!("ordinary.saved.worktrees.setup.{}", name))
                    .label(format!("Review setup script {name}…"))
                    .on_activate(
                        disabled,
                        cx.listener(move |v, _, w, cx| {
                            v.review_managed_setup(choice.clone(), name.clone(), w, cx)
                        }),
                    ),
            );
        }
        panel
    }
}
