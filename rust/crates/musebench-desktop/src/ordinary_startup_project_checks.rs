include!("ordinary_startup_check_outputs.rs");
impl OrdinaryStartupView {
    // Directory navigation must not replace an open review, edited validation
    // profile, or a selected output page with a second inspection.
    pub(super) fn show_workspace_checks(&mut self, outputs: bool, w: &mut Window, cx: &mut Context<Self>) {
        let setup = &self.navigation.setup;
        if self.busy() || self.navigation.unknown || setup.review.is_some() || setup.cancel.is_some() {
            return;
        }
        if outputs {
            if !setup.outputs.as_ref().is_some_and(|v| self.selected.as_ref() == Some(&v.owner)) {
                self.load_check_outputs(w, cx);
            }
        } else if !setup.catalog.as_ref().is_some_and(|p| self.displayed_checks(p)) {
            self.load_project_checks(w, cx);
        }
    }

    pub(super) fn choose_named_check(
        &mut self,
        manifest: Arc<musebench_platform::ordinary_profile::SavedProjectActions>,
        id: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = format!("named:{}:{}", id, manifest.revision());
        self.choose_local_check(
            &key,
            move |profile, p, t, node, selection, d| {
                let catalog = SavedProjectChecks::inspect(profile, p, t, d)?;
                catalog.review_action(manifest, &id, node, selection, d)
            },
            w,
            cx,
        );
    }
    fn load_project_checks(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
        let selected = owner.clone();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let expected_generation = self.saved.generation.clone();
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            SavedProjectChecks::inspect(
                profile,
                &owner.project_id,
                owner.task_id.as_deref(),
                Instant::now() + Duration::from_secs(15),
            )
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                v.loading = false;
                if Arc::ptr_eq(&expected_profile, &v.saved.profile)
                    && v.saved.generation == expected_generation
                    && v.selected.as_ref() == Some(&selected)
                    && v.saved.sidebar.active.as_ref() == Some(&selected)
                    && v.section == Section::Code
                {
                    match result {
                        Ok(plan) => {
                            v.navigation.setup.last_result = None;
                            v.navigation.setup.terminal_input = None;
                            v.navigation.setup.validation = plan.validation().to_vec();
                            v.navigation.setup.catalog = Some(Arc::new(plan));
                            v.status = "Project checks loaded.".into();
                        }
                        Err(ColdComposerError::Stale) => {
                            v.navigation.setup.catalog = None;
                            v.status =
                                "Refresh project files to load the current package scripts.".into();
                        }
                        Err(_) => {
                            v.navigation.setup.catalog = None;
                            v.status =
                                "Project checks are unavailable for this saved selection.".into()
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn save_checked_validation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.allow_native_navigation(w, cx) {
            return;
        }
        let Some(plan) = self.navigation.setup.catalog.clone() else {
            return;
        };
        let names = self.navigation.setup.validation.clone();
        if self.navigation.unknown
            || !self.displayed_checks(&plan)
            || !plan.valid_profile(&names)
            || names.as_slice() == plan.validation()
        {
            return;
        }
        self.loading = true;
        self.navigation.writing = true;
        let requested = plan.clone();
        let job = cx.background_executor().spawn(async move {
            requested.save_validation(&names, Instant::now() + Duration::from_secs(15))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |v, w, cx| {
                v.loading = false;
                v.navigation.writing = false;
                if matches!(&result, Err(ColdComposerError::Unknown)) {
                    v.navigation.unknown = true;
                    v.navigation.setup.catalog = None;
                    v.status = "The profile save could not be confirmed. Reopen the workspace to review it.".into();
                } else if v.displayed_checks(&plan) {
                    match result {
                        Ok(()) => {
                            v.navigation.setup.catalog = None;
                            v.status = "Validation order saved.".into();
                            v.load_project_checks(w, cx);
                        }
                        Err(_) => {
                            v.status = "The project or package changed. Refresh project files and review the profile again.".into();
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn project_check_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        let mut area = div().flex().flex_col().gap_2();
        if self.navigation.setup.review.is_some() || self.navigation.setup.cancel.is_some() {
            return self.managed_setup_controls(area, disabled, cx);
        }
        if self.selected.is_none() || self.selected != self.saved.sidebar.active {
            return area;
        }
        if let Some((_, result)) = self
            .navigation
            .setup
            .last_result
            .as_ref()
            .filter(|(owner, _)| Some(owner) == self.selected.as_ref())
        {
            area = area.child(
                div()
                    .id("ordinary.saved.checks.last-result")
                    .role(Role::Status)
                    .aria_label(result.clone())
                    .child(result.clone()),
            );
        }
        area = self.command_terminal(area, cx);
        area = self.saved_check_output_controls(area, disabled, cx);
        let Some(plan) = self
            .navigation
            .setup
            .catalog
            .as_ref()
            .filter(|p| self.displayed_checks(p))
        else {
            return area.child(
                Button::new("ordinary.saved.checks.open")
                    .label("Project checks…")
                    .on_activate(
                        disabled,
                        cx.listener(|v, _, w, cx| v.load_project_checks(w, cx)),
                    ),
            );
        };
        let chosen = &self.navigation.setup.validation;
        let dirty = chosen.as_slice() != plan.validation();
        let close = plan.clone();
        area = area.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("ordinary.saved.checks.close")
                        .label(if dirty {
                            "Discard changes and close checks"
                        } else {
                            "Close checks"
                        })
                        .on_activate(
                            disabled,
                            cx.listener(move |v, _, _, cx| {
                                if v.displayed_checks(&close) && !v.busy() {
                                    v.navigation.setup.catalog = None;
                                    v.navigation.setup.validation.clear();
                                    v.navigation.setup.terminal_input = None;
                                    cx.notify();
                                }
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.checks.reload")
                        .label("Reload checks")
                        .on_activate(
                            disabled || dirty,
                            cx.listener(|v, _, w, cx| {
                                if v.navigation.setup.catalog.as_ref().is_some_and(|plan| {
                                    v.displayed_checks(plan)
                                        && v.navigation.setup.validation.as_slice()
                                            == plan.validation()
                                }) {
                                    v.load_project_checks(w, cx);
                                }
                            }),
                        ),
                ),
        );
        area = self.terminal_prompt(area, plan, disabled || dirty, cx);
        area = self.validation_summary(area, plan)
            .child("Runs saved steps in order and stops on failure, cancellation or changed files. Saving a profile runs no commands.")
            .child("Review and approve trusted code only. Direct Node checks run with your local user privileges. Shell commands and npm lifecycle scripts are unavailable.");
        area = self.validation_order_controls(area, plan, disabled, cx);
        let diagnostics = plan.diagnostics();
        if diagnostics.len() > 0 {
            area = area.child(project_check_text(
                "ordinary.saved.checks.diagnostics",
                format!("Latest check diagnostics ({})", diagnostics.len()),
            ));
            for (i, text) in diagnostics.enumerate() {
                area = area.child(project_check_text(
                    format!("ordinary.saved.checks.diagnostic.{i}"),
                    text,
                ));
            }
        }
        let mut any = false;
        for (index, (name, command, runnable)) in plan.scripts().enumerate() {
            any = true;
            let allowed = plan.can_select(name);
            let note = if !allowed {
                " · Invalid validation name"
            } else if !runnable {
                " · Configuration only"
            } else {
                ""
            };
            area = area.child(project_check_text(
                format!("ordinary.saved.checks.script.{index}"),
                format!("{name} · {command}{note}"),
            ));
            if runnable && plan.has_task() {
                let pick = plan.clone();
                let one = name.to_owned();
                area = area.child(
                    Button::new(format!("ordinary.saved.checks.run.{name}"))
                        .label(format!("Review check {name}…"))
                        .on_activate(
                            disabled || dirty,
                            cx.listener(move |v, _, w, cx| {
                                if !v.displayed_checks(&pick)
                                    || v.navigation.setup.validation.as_slice() != pick.validation()
                                {
                                    return;
                                }
                                let plan = pick.clone();
                                let name = one.clone();
                                v.choose_local_check(
                                    &format!("script:{name}"),
                                    move |_, _, _, node, s, d| {
                                        plan.review_script(&name, node, s, d)
                                    },
                                    w,
                                    cx,
                                );
                            }),
                        ),
                );
            }
            let at = chosen.iter().position(|s| s == name);
            let mut next = chosen.clone();
            let label = if let Some(i) = at {
                next.remove(i);
                format!("Remove {name} from step {}", i + 1)
            } else {
                next.push(name.to_owned());
                format!("Add {name} to validation")
            };
            // Script names can coincide with the save, reset and step controls.
            let id = if !allowed
                || matches!(name, "save" | "reset" | "order" | "review")
                || name.starts_with("step.")
            {
                format!("ordinary.saved.checks.pick.{index}")
            } else {
                format!("ordinary.saved.checks.profile.{name}")
            };
            area = area.child(self.profile_edit_button(
                plan,
                id,
                label,
                next,
                disabled || at.is_none() && (chosen.len() >= 8 || !allowed),
                cx,
            ));
        }
        if !any {
            area = area.child("This project has no declared package scripts.");
        }
        area
    }
}
include!("ordinary_startup_project_checks_panel.rs");
