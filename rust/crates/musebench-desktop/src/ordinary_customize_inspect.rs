//! Each plugin inspection and each single-capability decision uses its own
//! executable selection. Choosing the CLI can never approve a capability.
use super::*;
use crate::muse_image_picker::{FilePoll, MuseImagePicker};
use musebench_platform::ordinary_profile::{CliPluginInspection, PluginCapabilityReview};

#[path = "ordinary_customize_plugin_decide.rs"]
mod decide;
pub(super) use decide::DecisionPane;
const PAGE: usize = 6;

enum Report {
    Package(CliPluginInspection),
    Inventory(PluginCapabilityReview),
}

impl Customize {
    pub(in crate::ordinary_startup_view) fn inspect_private(&self) -> bool {
        self.instructions.active() || self.project_mcp.active() || self.inspection.is_some()
            || self.plugin_decision.active() || self.manage.active() || self.pending && self.kind == "plugins"
    }
}

#[derive(Clone)]
struct Scope {
    target: Option<Selection>,
    root: Option<String>,
    generation: String,
    attempt: u64,
}

impl Scope {
    fn current(&self, view: &OrdinaryStartupView) -> bool {
        !view.closing && !view.opening && view.section == Section::Appearance
            && view.customize.shown_tab() == Some("plugins") && view.customize.attempt == self.attempt
            && view.saved.generation == self.generation && view.saved.sidebar.active_project_root == self.root
            && view.selected == self.target && view.selected == view.saved.sidebar.active
    }

    fn pending(&self, view: &OrdinaryStartupView) -> bool {
        view.customize.pending && self.current(view)
    }
}

impl OrdinaryStartupView {
    pub(super) fn inspect_plugin_with_cli(&mut self, id: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        self.pick_plugin_cli(id, None, w, cx);
    }

    fn pick_plugin_cli(
        &mut self, id: Option<String>, decision: Option<decide::Intent>,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !cfg!(feature = "standalone") || self.busy() || self.closing || self.opening
            || self.section != Section::Appearance || self.customize.shown_tab() != Some("plugins")
            || self.customize.plugin_edits(cx) || self.selected != self.saved.sidebar.active
        { return; }
        if let Some(intent) = &decision {
            if !w.is_window_active() || !w.is_visible() || shortcuts::native_composition()
                || !intent.admitted(self, id.as_deref()) { return; }
        }
        let Some((target, owner)) = self.customize.owner.as_ref() else { return };
        if target != &self.selected || !owner.plugins.as_ref().is_some_and(|rows|
            id.as_ref().is_none_or(|id| rows.iter().any(|row| &row.id == id))) {
            return;
        }
        let subject = id.clone().unwrap_or_else(|| "the installed inventory".into());
        let Some(attempt) = self.customize.attempt.checked_add(1) else { return };
        let scope = Scope {
            target: target.clone(),
            generation: self.saved.generation.clone(),
            root: self.saved.sidebar.active_project_root.clone(),
            attempt,
        };
        let selection = format!("{}-plugin-{attempt}", scope.generation);
        let Ok(mut picker) = MuseImagePicker::begin(&selection, w, cx) else {
            self.customize.notice = "Windows could not open the Muse CLI picker.".into();
            cx.notify();
            return;
        };
        self.customize.notice = if decision.is_some() {
            "Choose Muse CLI for this one capability. You will review the command before confirming.".into()
        } else {
            self.customize.inspection = None;
            if id.is_none() { self.customize.plugins.begin_inventory_check(); }
            format!("Choose Muse CLI to inspect {subject}. This reads plugin metadata only.")
        };
        self.customize.pending = true;
        self.customize.attempt = attempt;
        cx.spawn_in(w, async move |this, cx| {
            let image = loop {
                cx.background_executor().timer(Duration::from_millis(40)).await;
                let Ok(poll) = this.update_in(cx, |v, w, cx| {
                    let current = scope.pending(v)
                        && v.customize.owner.as_ref().is_some_and(|(t, _)| t == &scope.target);
                    let result = picker.poll(current, w, cx);
                    if !current || matches!(result, FilePoll::Cancelled | FilePoll::Failed) {
                        if v.customize.attempt == attempt {
                            v.customize.pending = false;
                            if !current { v.customize.inspection = None; }
                            v.customize.notice = if current && matches!(result, FilePoll::Failed) {
                                picker.failure_notice()
                            } else if decision.is_some() {
                                "CLI selection closed. No permission was changed."
                            } else {
                                "Plugin inspection closed."
                            }.into();
                            cx.notify();
                        }
                        return FilePoll::Cancelled;
                    }
                    result
                }) else { return };
                match poll {
                    FilePoll::Verifying | FilePoll::Waiting => continue,
                    FilePoll::Ready(image) => break image,
                    _ => return,
                }
            };
            if let Some(intent) = decision {
                let _ = this.update(cx, |v, cx| {
                    v.stage_plugin_decision(scope, intent, selection, image, picker, cx);
                });
                return;
            }
            let Ok(Some((_, owner))) = this.update(cx, |v, cx| {
                if !scope.pending(v)
                    || v.customize.owner.as_ref().is_none_or(|(t, _)| t != &scope.target)
                {
                    if v.customize.attempt == attempt { v.customize.pending = false; cx.notify(); }
                    return None;
                }
                v.customize.notice = format!("Reading {subject} with the selected CLI…");
                cx.notify();
                v.customize.owner.take()
            }) else { return };
            let job = cx.background_executor().spawn(async move {
                let until = Instant::now() + Duration::from_secs(28);
                let report = match id {
                    Some(id) => owner.inspect_plugin(&image, &selection, &id, until).map(Report::Package),
                    None => owner.inspect_installed_plugins(&image, &selection, until).map(Report::Inventory),
                };
                (owner, report)
            });
            let (owner, report) = job.await;
            let _ = this.update(cx, |v, cx| {
                let _lease = picker;
                if v.customize.attempt != attempt { return; }
                let current = scope.pending(v);
                v.customize.pending = false;
                if current {
                    v.customize.owner = Some((scope.target, owner));
                    v.customize.inspection_offset = 0;
                    v.customize.inspection_warnings = false;
                    v.customize.notice = match report {
                        Ok(Report::Package(snapshot)) => {
                            v.customize.inspection = Some(snapshot);
                            "Compared the CLI response with the installed package and saved settings. Permissions are unchanged."
                        }
                        Ok(Report::Inventory(review)) => {
                            if v.customize.plugins.accept_inventory(review) {
                                "Matched the CLI list to the installed packages. Review the exact inventory below."
                            } else {
                                "The inventory changed. Close this inspection and refresh before continuing."
                            }
                        }
                        Err(_) => "The CLI, packages or settings could not be verified together. Refresh the plugin list before inspecting again.",
                    }.into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn live_plugin_controls(&self, id: &str, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().min_w_0().gap_1();
        if !cfg!(feature = "standalone") { return panel; }
        let package = id.to_owned();
        let disabled = busy || self.customize.plugin_edits(cx);
        panel = panel.child(Button::new(SharedString::from(format!("ordinary.plugin.inspect.{id}")))
            .label("Choose Muse CLI and inspect capabilities")
            .on_activate(disabled, cx.listener(move |v, _, w, cx| v.inspect_plugin_with_cli(Some(package.clone()), w, cx))));
        let Some(snapshot) = self.customize.inspection.as_ref().filter(|r| r.id == id) else { return panel };
        let count = snapshot.rows.len();
        let state = if snapshot.enabled { "enabled" } else { "disabled" };
        let inventory = if snapshot.inventory_reviewed { "Inventory reviewed" } else { "Inventory unreviewed" };
        let warnings = snapshot.rows.iter().filter(|r| r.warning.is_some()).count();
        let warnings_only = self.customize.inspection_warnings && warnings > 0;
        let total = if warnings_only { warnings } else { count };
        let start = self.customize.inspection_offset.min(total.saturating_sub(1) / PAGE * PAGE);
        let end = (start + PAGE).min(total);
        let attempt = self.customize.attempt;
        let current = move |v: &Self, cx: &App| {
            !v.busy() && !v.customize.plugin_edits(cx) && v.customize.attempt == attempt
                && v.customize.inspection.is_some() && v.customize.shown_tab() == Some("plugins")
        };
        if warnings > 0 {
            panel = panel.child(Button::new("ordinary.plugin.inspect.warnings")
                .label(if warnings_only { format!("Show all {count} capabilities") } else { format!("Show warnings only ({warnings})") })
                .on_activate(disabled, cx.listener(move |v, _, _, cx| {
                    if !current(v, cx) { return; }
                    v.customize.inspection_warnings = !warnings_only;
                    v.customize.inspection_offset = 0;
                    cx.notify();
                })));
        }
        if total > PAGE {
            panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
                .child(Button::new("ordinary.plugin.inspect.previous").label("Previous")
                    .on_activate(disabled || start == 0, cx.listener(move |v, _, _, cx| {
                        if !current(v, cx) { return; }
                        v.customize.inspection_offset = start.saturating_sub(PAGE);
                        cx.notify();
                    })))
                .child(format!("{}–{end} of {total}", start + 1))
                .child(Button::new("ordinary.plugin.inspect.next").label("Next")
                    .on_activate(disabled || end == total, cx.listener(move |v, _, _, cx| {
                        if !current(v, cx) { return; }
                        v.customize.inspection_offset = end;
                        cx.notify();
                    }))));
        }
        let mut details = div().id(("ordinary.plugin.inspect.result", start * 2 + usize::from(warnings_only))).max_h(px(360.)).overflow_scroll()
            .flex().flex_col().gap_2()
            .child(div().flex_none().child(format!("Last CLI inspection · {state} · {inventory} · {count} capabilities")))
            .child(div().flex_none().child(format!("Package {}\nInventory {}", snapshot.package, snapshot.inventory)));
        for (index, row) in snapshot.rows.iter().enumerate()
            .filter(|(_, r)| !warnings_only || r.warning.is_some()).skip(start).take(PAGE)
        {
            let mut card = div().flex_none().flex().flex_col().min_w_0().gap_1().p_2()
                .border_1().border_color(cx.theme().border)
                .child(format!("{}\n{} · {}", row.stable, row.status, row.saved));
            if let Some(reason) = row.warning {
                card = card.child(format!("Review needed · {reason}"));
            }
            card = card.child(row.effect.clone()).child(row.details.clone())
                .child(row.arguments.clone()).child(row.origin.clone())
                .child(format!("Definition {}\nSource {}", row.definition, row.source));
            if row.command_preview.as_deref().is_some_and(|text| !text.trim().is_empty()) {
                card = card.child(self.plugin_decision_buttons(snapshot, index, disabled, cx));
            } else {
                card = card.child("The command or its status could not be verified for a decision here.");
            }
            details = details.child(card);
        }
        let help = if snapshot.rows.iter().any(|row| row.command_preview.is_some()) {
            "Choose a single capability to review its exact command. Selecting a CLI does not change access."
        } else {
            "No capability in this inspection has a verified command available for a decision."
        };
        panel.child(details).child(help)
            .child(Button::new("ordinary.plugin.inspect.clear").label("Dismiss CLI results")
                .on_activate(disabled, cx.listener(move |v, _, _, cx| {
                    if !current(v, cx) { return; }
                    v.customize.inspection = None;
                    cx.notify();
                })))
    }
}
