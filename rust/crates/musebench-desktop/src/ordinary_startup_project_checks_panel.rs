fn project_check_text(id: impl Into<SharedString>, text: String) -> impl IntoElement {
    let id: SharedString = id.into();
    div()
        .id(id)
        .role(Role::Label)
        .aria_value(text.clone())
        .child(text)
}

impl OrdinaryStartupView {
    fn displayed_checks(&self, plan: &Arc<SavedProjectChecks>) -> bool {
        self.selected == self.saved.sidebar.active
            && self.selected.as_ref().is_some_and(|s| {
                s.project_id == plan.project() && s.task_id.as_deref() == plan.task()
            })
            && self
                .navigation
                .setup
                .catalog
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(plan, current))
    }

    fn profile_edit_button(
        &self,
        plan: &Arc<SavedProjectChecks>,
        id: String,
        label: String,
        next: Vec<String>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let plan = plan.clone();
        let before = self.navigation.setup.validation.clone();
        Button::new(id).label(label).on_activate(
            disabled,
            cx.listener(move |v, _, _, cx| {
                if !v.busy()
                    && !v.navigation.unknown
                    && v.displayed_checks(&plan)
                    && v.navigation.setup.validation == before
                {
                    v.navigation.setup.validation.clone_from(&next);
                    cx.notify();
                }
            }),
        )
    }

    fn validation_summary(&self, mut area: Div, plan: &SavedProjectChecks) -> Div {
        area = area.child(project_check_text(
            "ordinary.saved.checks.revision.current",
            format!("Validation profile · Source revision {}", plan.revision()),
        ));
        if plan.source_changed() {
            area = area.child("The files differ from the saved chat revision. Results below refer to the files inspected now.");
        }
        if !plan.has_task() {
            area = area.child("Open a chat in this project to review and run checks.");
        }
        if let Some(run) = plan.last_validation() {
            area = area.child(project_check_text(
                "ordinary.saved.checks.validation.status",
                run,
            ));
        }
        if let Some(last) = plan.latest_check() {
            area = area.child(project_check_text("ordinary.saved.checks.latest", last));
        }
        if plan.validation().is_empty() {
            area = area.child("No validation profile saved for this project.");
        }
        for (index, name) in plan.validation().iter().enumerate() {
            let status = if !plan.has_task() {
                "Saved step".to_owned()
            } else {
                match plan.profile_result(index) {
                    Some(("passed", true)) => "Passed for this revision".to_owned(),
                    Some((status, true)) => {
                        format!("{status} · Needs a passing check for this revision")
                    }
                    Some((status, false)) => format!(
                        "{status} on another revision · Needs a passing check for this revision"
                    ),
                    None => "Needs a passing check for this revision".to_owned(),
                }
            };
            area = area.child(project_check_text(
                format!("ordinary.saved.checks.receipt.{index}"),
                format!("{}. {name} · {status}", index + 1),
            ));
        }
        area
    }

    fn validation_order_controls(
        &self,
        mut area: Div,
        plan: &Arc<SavedProjectChecks>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let chosen = &self.navigation.setup.validation;
        area = area.child(project_check_text(
            "ordinary.saved.checks.profile.order",
            format!("Validation order · {} of 8 steps", chosen.len()),
        ));
        for (index, name) in chosen.iter().enumerate() {
            let note = match plan.scripts().find(|(key, _, _)| *key == name.as_str()) {
                None => " · Missing from package.json",
                Some(_) if !plan.can_select(name) => " · Invalid script name",
                Some((_, _, false)) => " · Cannot run in direct Node mode",
                _ => "",
            };
            let mut row =
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .child(project_check_text(
                        format!("ordinary.saved.checks.profile.step.{index}"),
                        format!("{}. {name}{note}", index + 1),
                    ));
            for (id, label, to) in [
                ("earlier", "earlier", index.checked_sub(1)),
                (
                    "later",
                    "later",
                    (index + 1 < chosen.len()).then_some(index + 1),
                ),
            ] {
                let Some(to) = to else { continue };
                let mut next = chosen.clone();
                next.swap(index, to);
                row = row.child(self.profile_edit_button(
                    plan,
                    format!("ordinary.saved.checks.profile.step.{index}.{id}"),
                    format!("Move {name} {label}"),
                    next,
                    disabled,
                    cx,
                ));
            }
            let mut next = chosen.clone();
            next.remove(index);
            area = area.child(row.child(self.profile_edit_button(
                plan,
                format!("ordinary.saved.checks.profile.step.{index}.remove"),
                format!("Remove step {}", index + 1),
                next,
                disabled,
                cx,
            )));
        }
        let dirty = chosen.as_slice() != plan.validation();
        let valid = plan.valid_profile(chosen);
        if dirty {
            area = area.child("Save or discard the new order before reviewing a command.");
            area = area.child(self.profile_edit_button(
                plan,
                "ordinary.saved.checks.profile.reset".into(),
                "Discard order changes".into(),
                plan.validation().to_vec(),
                disabled,
                cx,
            ));
        }
        if !valid {
            area = area
                .child("Choose one to eight distinct scripts from package.json to save a profile.");
        }
        let save_plan = plan.clone();
        let save_names = chosen.clone();
        area = area.child(
            Button::new("ordinary.saved.checks.profile.save")
                .label("Save validation order")
                .on_activate(
                    disabled || !dirty || !valid,
                    cx.listener(move |v, _, w, cx| {
                        if v.displayed_checks(&save_plan)
                            && v.navigation.setup.validation == save_names
                        {
                            v.save_checked_validation(w, cx);
                        }
                    }),
                ),
        );
        if plan.has_task() && !plan.validation().is_empty() {
            let ready = plan.valid_profile(plan.validation())
                && plan.validation().iter().all(|n| {
                    plan.scripts()
                        .any(|(name, _, allowed)| name == n && allowed)
                });
            let review = plan.clone();
            area = area.child(
                Button::new("ordinary.saved.checks.profile.review")
                    .label("Review saved validation…")
                    .on_activate(
                        disabled || dirty || !ready,
                        cx.listener(move |v, _, w, cx| {
                            if !v.displayed_checks(&review)
                                || v.navigation.setup.validation.as_slice() != review.validation()
                            {
                                return;
                            }
                            let plan = review.clone();
                            v.choose_local_check(
                                "saved-validation",
                                move |_, _, _, node, s, d| plan.review_validation(node, s, d),
                                w,
                                cx,
                            );
                        }),
                    ),
            );
        }
        area
    }
}
