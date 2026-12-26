use super::*;
use musebench_platform::ordinary_profile::{
    ColdComposerError, OrdinarySavedNavigation, SavedOptionChange, SavedRunOptions,
};

#[derive(Default)]
pub(super) struct OptionsPane {
    current: Option<SavedRunOptions>,
    target: Option<Selection>,
    pub(super) pending: bool,
    uncertain: bool,
    request: Option<Arc<()>>,
    displayed: Arc<()>,
}

fn options_result_current(
    (same_request, same_profile, same_generation, same_target): (bool, bool, bool, bool),
    (selected, active, in_options, closing): (bool, bool, bool, bool),
) -> bool {
    same_request && same_profile && same_generation && same_target && selected && active && in_options && !closing
}


fn saved_option_selected(saved:Option<&str>, value:&str, restored_defaults:bool)->bool { !restored_defaults && saved==Some(value) }

fn options_readback_guidance(uncertain:bool)->&'static str {
    if uncertain { "The last save may have succeeded. Read the saved values again before making another change; no save will be retried." }
    else { "Saved options are unavailable. Read them again for this chat before making changes." }
}

impl OrdinaryStartupView {
    pub(super) fn apply_catalog_choice(
        &mut self, target: Selection, reviewed: SavedRunOptions, id: String, reasoning: String,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.busy() || self.closing || self.options.pending || self.cli_target().as_ref()!=Some(&target) { return; }
        if self.options.uncertain {
            self.open_run_options(None,window,cx);
            return;
        }
        self.options.target=Some(target);
        self.options.current=Some(reviewed);
        self.open_run_options(Some(SavedOptionChange::Model{id,reasoning}),window,cx);
    }

    pub(super) fn open_run_options(
        &mut self,
        change: Option<SavedOptionChange>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.closing || self.selected != self.saved.sidebar.active {
            return;
        }
        let Some(target) = self.selected.clone() else {
            return;
        };
        let Some(task) = target.task_id.clone() else {
            return;
        };
        if change.is_some()
            && (self.options.uncertain || self.options.target.as_ref() != Some(&target))
        {
            return;
        }
        if !self.allow_native_navigation(w, cx) {
            return;
        }
        self.section = Section::RunOptions;
        self.options.target = Some(target.clone());
        let current = self.options.current.take();
        let writing = change.is_some();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let expected_generation = self.saved.generation.clone();
        let expected_target = target.clone();
        let request = Arc::new(());
        self.options.displayed = request.clone();
        self.options.request = Some(request.clone());
        self.options.pending = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            if let Some(change) = change {
                let current = current.ok_or(ColdComposerError::Stale)?;
                OrdinarySavedNavigation::change_run_option(
                    profile.clone(),
                    current,
                    change,
                    deadline,
                )?;
            }
            OrdinarySavedNavigation::review_run_options(
                profile,
                &target.project_id,
                &task,
                deadline,
            )
            .map_err(|err| {
                if writing {
                    ColdComposerError::Unknown
                } else {
                    err
                }
            })
        });
        cx.spawn_in(w,async move|this,cx|{
            let result=job.await;
            let _=this.update(cx,|this,cx|{
                let same_request = this.options.request.as_ref().is_some_and(|current| Arc::ptr_eq(current, &request));
                if !same_request { return; }
                let current = options_result_current((same_request,
                    Arc::ptr_eq(&expected_profile, &this.saved.profile), expected_generation == this.saved.generation,
                    this.options.target.as_ref() == Some(&expected_target)), (this.selected.as_ref() == Some(&expected_target),
                    this.saved.sidebar.active.as_ref() == Some(&expected_target), this.section == Section::RunOptions, this.closing));
                this.options.pending=false;
                this.options.request=None;
                if !current {
                    this.options.current=None;
                    this.options.target=None;
                    this.options.uncertain=false;
                    cx.notify();
                    return;
                }
                match result{
                    Ok(review)=>{
                        this.options.current=Some(review);this.options.uncertain=false;
                        if writing {
                            this.composer.detach();
                            this.status = if this.options.current.as_ref().is_some_and(|r| r.restored_defaults) {
                                "The write completed, but the saved options could not be displayed. Review the defaults before making another change."
                            } else { "Run options saved for this chat." }.into();
                        }
                        else{this.status="Chat run options".into();}
                    }
                    Err(error)=>{
                        this.options.uncertain=error==ColdComposerError::Unknown;
                        this.status=match error{
                            ColdComposerError::Stale=>"This chat changed. Reopen its run options to see the current values.",
                            ColdComposerError::Unknown=>"Reopen this chat’s run options to verify the last change.",
                            ColdComposerError::Unsupported=>"Run options are unavailable for this saved chat.",
                        }.into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn run_options_button(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let panel = div();
        if self.selected != self.saved.sidebar.active
            || self
                .selected
                .as_ref()
                .and_then(|s| s.task_id.as_ref())
                .is_none()
        {
            return panel;
        }
        panel.child(
            Button::new("ordinary.saved.run-options")
                .label("Chat run options")
                .on_activate(
                    busy,
                    cx.listener(|this, _, w, cx| this.open_run_options(None, w, cx)),
                ),
        )
    }
    pub(super) fn render_run_options(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut pane = div().flex().flex_col().gap_2().child(
            Button::new("ordinary.saved.options.back")
                .label("Back to chat")
                .on_activate(
                    busy,
                    cx.listener(|this, _, _, cx| {
                        this.options.current = None;
                        this.section = Section::Code;
                        cx.notify();
                    }),
                ),
        );
        let Some(current) = &self.options.current else {
            if self.options.pending { return pane.child("Reading saved options…"); }
            let Some(target)=self.options.target.clone() else { return pane; };
            let profile=self.saved.profile.clone(); let generation=self.saved.generation.clone();
            return pane.child(div().id("ordinary.saved.options.readback.status").role(Role::Status)
                .child(options_readback_guidance(self.options.uncertain)))
                .child(Button::new("ordinary.saved.options.readback").label("Read saved options again")
                    .on_activate(busy, cx.listener(move |v,_,w,cx| {
                        if v.section!=Section::RunOptions || v.closing || v.opening || v.options.pending
                            || v.options.target.as_ref()!=Some(&target) || v.selected.as_ref()!=Some(&target)
                            || v.saved.sidebar.active.as_ref()!=Some(&target) || !Arc::ptr_eq(&profile,&v.saved.profile)
                            || v.saved.generation!=generation || !w.is_visible() || !w.is_window_active()
                            || super::shortcuts::native_composition() {return;}
                        v.open_run_options(None,w,cx);
                    })));
        };
        if let Some(model) = &current.model {
            let expected = model.clone();
            let displayed = self.options.displayed.clone();
            let profile = self.saved.profile.clone();
            let generation = self.saved.generation.clone();
            pane = pane.child(div().flex().items_center().gap_2()
                .child(format!("Requested model · {model}"))
                .child(Button::new("ordinary.saved.options.default-model")
                    .label("Use Muse default").compact().rounded_full()
                    .on_activate(busy || self.options.uncertain, cx.listener(move |this, _, w, cx| {
                        if this.section != Section::RunOptions || this.opening || this.options.pending
                            || this.options.uncertain || !Arc::ptr_eq(&this.options.displayed, &displayed)
                            || !Arc::ptr_eq(&this.saved.profile, &profile)
                            || generation != this.saved.generation || this.options.current.is_none()
                            || !w.is_visible() || !w.is_window_active() { return; }
                        this.open_run_options(Some(SavedOptionChange::ProviderDefault {
                            expected: expected.clone(),
                        }), w, cx);
                    }))));
        }
        pane = pane.child("Choosing a value saves it for this chat. The connected CLI and model determine which settings you can use. Read model choices from an active connection to check its reported model and effort options.");
        if current.restored_defaults {
            pane = pane.child(div().id("ordinary.saved.options.restored-defaults").role(Role::Status)
                .child("The saved options are missing or unsupported. Values shown are compatibility defaults, not confirmed saved values. Choosing one value also saves the other displayed defaults. Unrecognized fields are retained, so the next read may still show defaults."));
        }
        if current.budget.is_none() {
            pane = pane.child(div().id("ordinary.saved.options.budget.unspecified").role(Role::Status)
                .child("Budget is not specified in this saved chat. The runtime default has not been verified."));
        }
        for (field, options, selected) in [
            (
                "Reasoning",
                &[
                    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
                ][..],
                Some(current.reasoning.as_str()),
            ),
            (
                "Approval",
                &["ask", "auto", "never"][..],
                Some(current.approval.as_str()),
            ),
            (
                "Budget",
                &["standard", "extended", "deep"][..],
                current.budget.as_deref(),
            ),
        ] {
            let mut row = div().flex().flex_wrap().gap_2().items_center().child(field);
            for &value in options {
                let option = match field {
                    "Approval" => SavedOptionChange::Approval(value.into()),
                    "Budget" => SavedOptionChange::Budget(value.into()),
                    _ => SavedOptionChange::Reasoning(value.into()),
                };
                let label = if saved_option_selected(selected,value,current.restored_defaults) {
                    format!("{value} (selected)")
                } else if current.restored_defaults && selected == Some(value) {
                    format!("{value} (restore default; not saved)")
                } else {
                    value.into()
                };
                let displayed = self.options.displayed.clone();
                let profile = self.saved.profile.clone();
                let generation = self.saved.generation.clone();
                row = row.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.saved.options.{field}.{value}"
                    )))
                    .label(label)
                    .on_activate(
                        busy || saved_option_selected(selected,value,current.restored_defaults) || self.options.uncertain,
                        cx.listener(move |this, _, w, cx| {
                            if this.section != Section::RunOptions || this.opening || this.options.pending
                                || !Arc::ptr_eq(&this.options.displayed, &displayed)
                                || !Arc::ptr_eq(&this.saved.profile, &profile)
                                || generation != this.saved.generation || this.options.current.is_none()
                                || !w.is_visible() || !w.is_window_active() { return; }
                            this.open_run_options(Some(option.clone()), w, cx)
                        }),
                    ),
                );
            }
            pane = pane.child(row);
        }
        pane
    }
}

#[cfg(test)]
mod options_result_tests {
    use super::{options_result_current, saved_option_selected};
    #[::core::prelude::v1::test]
    fn unspecified_budget_does_not_select_an_explicit_value() {
        assert!(!saved_option_selected(None,"extended",false));
        assert!(saved_option_selected(Some("extended"),"extended",false));
        assert!(!saved_option_selected(Some("standard"),"extended",false));
        assert!(!saved_option_selected(Some("extended"),"extended",true));
    }
    #[::core::prelude::v1::test]
    fn late_options_result_requires_same_request_profile_and_selection() {
        assert!(options_result_current((true,true,true,true),(true,true,true,false)));
        assert!(!options_result_current((false,true,true,true),(true,true,true,false)));
        assert!(!options_result_current((true,false,true,true),(true,true,true,false)));
        assert!(!options_result_current((true,true,false,true),(true,true,true,false)));
        assert!(!options_result_current((true,true,true,false),(true,true,true,false)));
        assert!(!options_result_current((true,true,true,true),(false,true,true,false)));
        assert!(!options_result_current((true,true,true,true),(true,false,true,false)));
        assert!(!options_result_current((true,true,true,true),(true,true,false,false)));
        assert!(!options_result_current((true,true,true,true),(true,true,true,true)));
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn option_readback_guidance_never_claims_an_uncertain_save_failed() {
    let unknown=options_readback_guidance(true);
    assert!(unknown.contains("may have succeeded"));
    assert!(unknown.contains("no save will be retried"));
    assert!(options_readback_guidance(false).contains("Read them again"));
}
