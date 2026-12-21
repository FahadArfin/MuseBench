//! The picker only stages a decision. Keep its grant and the exact inspected
//! package together until one explicit foreground confirmation consumes both.
use super::*;
use musebench_platform::windows_services::VerifiedMuseExecutable;

#[derive(Default)]
pub(in crate::ordinary_startup_view::customize) struct DecisionPane {
    proposal: Option<Box<Proposal>>,
}

impl DecisionPane {
    pub(in crate::ordinary_startup_view::customize) fn active(&self) -> bool {
        self.proposal.is_some()
    }
}

#[derive(Clone)]
pub(super) struct Intent {
    inspected: Scope,
    offset: usize,
    warnings: bool,
    plugin: String,
    package: String,
    inventory: String,
    stable: String,
    definition: String,
    source: String,
    approve: bool,
}

impl Intent {
    fn matches(&self, snapshot: &CliPluginInspection) -> bool {
        snapshot.id == self.plugin && snapshot.package == self.package
            && snapshot.inventory == self.inventory
            && (!self.approve || snapshot.enabled && snapshot.inventory_reviewed)
            && snapshot.rows.iter().any(|row| {
                row.stable == self.stable && row.definition == self.definition && row.source == self.source
                    && row.command_preview.as_deref().is_some_and(|text| !text.trim().is_empty())
            })
    }

    pub(super) fn admitted(&self, view: &OrdinaryStartupView, id: Option<&str>) -> bool {
        let state = &view.customize;
        self.inspected.current(view) && id == Some(self.plugin.as_str())
            && state.inspection_offset == self.offset && state.inspection_warnings == self.warnings
            && state.inspection.as_ref().is_some_and(|snapshot| self.matches(snapshot))
    }

    fn observed(&self, review: &PluginCapabilityReview) -> bool {
        review.revision == self.inventory && review.rows.iter().any(|row| {
            row.installed && row.stable_id == self.stable && row.plugin_id == self.plugin
                && row.definition_hash.as_deref() == Some(self.definition.as_str())
                && row.enabled == self.approve && if self.approve {
                    row.plugin_enabled && review.inventory_approved() && row.grant_present && row.grant_matches
                } else {
                    !row.grant_present
                }
        })
    }
}

struct Proposal {
    scope: Scope,
    intent: Intent,
    reviewed: CliPluginInspection,
    selection: String,
    image: VerifiedMuseExecutable,
    picker: MuseImagePicker,
}

impl Proposal {
    fn current(&self, view: &OrdinaryStartupView) -> bool {
        cfg!(feature = "standalone") && self.scope.current(view)
            && self.image.is_current_for(&self.selection) && self.intent.matches(&self.reviewed)
            && view.customize.owner.as_ref().is_some_and(|(target, owner)| {
                target == &self.scope.target && owner.plugins.as_ref().is_some_and(|plugins| {
                    plugins.iter().any(|p| p.id == self.intent.plugin && p.enabled == self.reviewed.enabled)
                })
            })
    }
}

impl OrdinaryStartupView {
    pub(super) fn plugin_decision_buttons(
        &self, snapshot: &CliPluginInspection, index: usize, disabled: bool, cx: &mut Context<Self>,
    ) -> Div {
        let row = &snapshot.rows[index];
        let mut buttons = div().flex().flex_wrap().gap_2();
        for approve in [true, false] {
            let intent = Intent {
                inspected: Scope {
                    target: self.selected.clone(),
                    root: self.saved.sidebar.active_project_root.clone(),
                    generation: self.saved.generation.clone(),
                    attempt: self.customize.attempt,
                },
                offset: self.customize.inspection_offset,
                warnings: self.customize.inspection_warnings,
                plugin: snapshot.id.clone(),
                package: snapshot.package.clone(),
                inventory: snapshot.inventory.clone(),
                stable: row.stable.clone(),
                definition: row.definition.clone(),
                source: row.source.clone(),
                approve,
            };
            let (id, label) = if approve {
                ("ordinary.plugin.review.approve", "Review approval")
            } else {
                ("ordinary.plugin.review.reject", "Review rejection")
            };
            buttons = buttons.child(Button::new((id, index)).label(label).on_activate(
                disabled || !intent.matches(snapshot),
                cx.listener(move |view, _, w, cx| {
                    view.pick_plugin_cli(Some(intent.plugin.clone()), Some(intent.clone()), w, cx);
                }),
            ));
        }
        if !snapshot.enabled {
            buttons = buttons.child("Approval requires an enabled plugin.");
        } else if !snapshot.inventory_reviewed {
            buttons = buttons.child("Review the installed inventory before approving this capability.");
        }
        buttons
    }

    pub(super) fn stage_plugin_decision(
        &mut self, scope: Scope, intent: Intent, selection: String,
        image: VerifiedMuseExecutable, picker: MuseImagePicker, cx: &mut Context<Self>,
    ) {
        if self.customize.attempt != scope.attempt || !self.customize.pending { return; }
        self.customize.pending = false;
        let proposal = self.customize.inspection.take().map(|reviewed| Proposal {
            scope, intent, reviewed, selection, image, picker,
        });
        if let Some(proposal) = proposal.filter(|p| p.current(self)) {
            self.customize.plugin_decision.proposal = Some(Box::new(proposal));
            self.customize.notice = "Muse CLI verified. Review this single capability before confirming.".into();
        } else {
            self.customize.notice = "This review expired or changed. Inspect the plugin again.".into();
        }
        cx.notify();
    }

    pub(in crate::ordinary_startup_view::customize) fn plugin_decision_controls(
        &self, busy: bool, cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap_2().min_w_0();
        let Some(proposal) = &self.customize.plugin_decision.proposal else { return panel };
        let attempt = proposal.scope.attempt;
        // Do not reuse an accessibility action or command scroll position
        // from a previous review, even for the same capability.
        let id = |name: &str| SharedString::from(format!("ordinary.plugin.decision.{attempt}.{name}"));
        let cancel = Button::new(id("cancel")).label("Cancel").on_activate(
            busy,
            cx.listener(move |view, _, _, cx| view.cancel_plugin_decision(attempt, cx)),
        );
        if !proposal.current(self) {
            return panel.child("This review expired or the selection changed. Cancel to choose the CLI again.")
                .child(cancel);
        }
        let snapshot = &proposal.reviewed;
        let intent = &proposal.intent;
        let Some(row) = snapshot.rows.iter().find(|r| r.stable == intent.stable) else {
            return panel.child(cancel);
        };
        let Some(command) = &row.command_preview else { return panel.child(cancel) };
        let (title, action, effect) = if intent.approve {
            ("Approve one plugin capability", "Approve this capability",
                "Enable this definition in Muse CLI and grant it access in MuseBench. Future sessions can run this command under your Windows account.")
        } else {
            ("Reject one plugin capability", "Reject this capability",
                "Save a rejection in Muse CLI and remove any MuseBench grant for this capability.")
        };
        let package = if snapshot.enabled { "Plugin enabled" } else { "Plugin disabled" };
        let inventory = if snapshot.inventory_reviewed { "Inventory reviewed" } else { "Inventory unreviewed" };
        panel = panel
            .child(div().id("ordinary.plugin.decision.heading").role(Role::Heading).child(title))
            .child(format!("{} · {package} · {inventory}", snapshot.id))
            .child(row.stable.clone())
            .child(format!("{} · {}", row.status, row.saved))
            .child(row.origin.clone())
            .child(row.details.clone())
            .child(row.effect.clone());
        if let Some(reason) = row.warning {
            panel = panel.child(format!("Review needed · {reason}"));
        }
        // This is the platform's complete, approved-for-display projection.
        // Never render arbitrary plugin output or copy it into notices.
        let evidence = format!(
            "{command}\nDefinition {}\nSource {}\nPackage {}\nInventory {}",
            row.definition, row.source, snapshot.package, snapshot.inventory,
        );
        panel
            .child(div().id(id("command")).role(Role::Group)
                .aria_label("Exact command, behavior and SHA-256 fingerprints")
                .p_2().border_1().border_color(cx.theme().border).max_h(px(340.)).overflow_scroll()
                .child(div().id("ordinary.plugin.decision.command.text").role(Role::Label)
                    .whitespace_nowrap().aria_value(evidence.clone()).child(evidence)))
            .child(effect)
            .child("This change applies across your profile. It does not stop running programs or change existing sessions.")
            .child(div().flex().flex_wrap().gap_2()
                .child(cancel)
                .child(Button::new(id("confirm")).label(action).on_activate(
                    busy,
                    cx.listener(move |view, _, w, cx| view.confirm_plugin_decision(attempt, w, cx)),
                )))
    }

    fn cancel_plugin_decision(&mut self, attempt: u64, cx: &mut Context<Self>) {
        if self.busy() || !self.customize.plugin_decision.proposal.as_ref()
            .is_some_and(|p| p.scope.attempt == attempt) { return; }
        let Some(proposal) = self.customize.plugin_decision.proposal.take() else { return };
        if proposal.scope.current(self) {
            self.customize.inspection = Some(proposal.reviewed);
        }
        self.customize.notice = "Review cancelled. No permission was changed.".into();
        cx.notify();
    }

    fn confirm_plugin_decision(&mut self, attempt: u64, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !w.is_window_active() || !w.is_visible() || shortcuts::native_composition() {
            return;
        }
        let Some(proposal) = &self.customize.plugin_decision.proposal else { return };
        if proposal.scope.attempt != attempt { return; }
        if !proposal.current(self) {
            self.customize.notice = "The review or CLI selection expired. Cancel and choose the CLI again.".into();
            cx.notify();
            return;
        }
        let state = &mut self.customize;
        let Some(proposal) = state.plugin_decision.proposal.take() else { return };
        let Proposal { scope, intent, reviewed, selection, image, picker } = *proposal;
        let Some((_, mut owner)) = state.owner.take() else { return };
        state.plugins.refresh_after_decision(None);
        state.pending = true;
        state.notice = "Checking the exact definition and saving the reviewed decision…".into();
        let until = Instant::now() + Duration::from_secs(75);
        let job = cx.background_executor().spawn(async move {
            let result = owner.decide_plugin(
                &image, &selection, reviewed, &intent.stable, intent.approve, until,
            );
            let review = if result.is_ok() {
                owner.review_plugin_directory(until.min(Instant::now() + READ_BUDGET)).ok()
            } else { None };
            (owner, intent, result, review)
        });
        cx.spawn(async move |view, cx| {
            let _lease = picker;
            let (owner, intent, result, review) = job.await;
            let _ = view.update(cx, |view, cx| {
                if view.customize.attempt != attempt { return; }
                let current = scope.pending(view);
                let state = &mut view.customize;
                state.pending = false;
                cx.notify();
                if !current {
                    state.notice.clear();
                    return;
                }
                state.notice = match result {
                    Ok(snapshot) if intent.matches(&snapshot)
                        && review.as_ref().is_some_and(|r| intent.observed(r)) =>
                    {
                        state.owner = Some((scope.target, owner));
                        state.plugins.refresh_after_decision(review);
                        let index = snapshot.rows.iter().position(|r| r.stable == intent.stable).unwrap_or(0);
                        state.inspection_offset = index / PAGE * PAGE;
                        state.inspection_warnings = false;
                        state.inspection = Some(snapshot);
                        if intent.approve {
                            "Confirmed this capability’s CLI approval and matching MuseBench grant."
                        } else {
                            "Confirmed this capability’s CLI rejection and the absence of a MuseBench grant."
                        }
                    }
                    Ok(_) | Err(ColdComposerError::Unknown) =>
                        "The change may already be saved. Refresh the plugin list and check the recorded decision before retrying.",
                    Err(_) =>
                        "Could not verify the CLI, package and settings together. Refresh the plugin list before another decision.",
                }.into();
            });
        }).detach();
        cx.notify();
    }
}
