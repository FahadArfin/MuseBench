use super::*;
use gpui_kit::component::{
    input::{InputEvent, Textarea, TextareaState},
};
use musebench_platform::ordinary_profile::{ColdComposerError, SavedPlanChange, SavedTaskPlan};

#[derive(Default)]
pub(super) struct PlanEditor {
    bound: Option<Selection>,
    edit: Option<Edit>,
    pub(super) pending: bool,
    confirming: bool,
    stale: bool,
    notice: String,
}

struct Edit {
    saved: Arc<SavedTaskPlan>,
    plan: Field,
    criteria: Vec<Field>,
}

struct Field {
    input: Entity<TextareaState>,
    _change: Subscription,
}

#[derive(PartialEq, Eq)]
struct Values {
    plan: String,
    criteria: Vec<String>,
}

impl Values {
    fn valid(&self) -> bool {
        self.plan.encode_utf16().count() <= 16_000
            && !self.plan.contains('\0')
            && self.criteria.len() <= 20
            && self
                .criteria
                .iter()
                .all(|s| !s.contains('\0') && s.encode_utf16().count() <= 1_000)
    }
    fn matches(&self, saved: &SavedTaskPlan) -> bool {
        self.plan == saved.plan() && self.criteria.as_slice() == saved.criteria()
    }
}

fn plan_owner_current<T: PartialEq>(bound: Option<&T>, selected: Option<&T>) -> bool {
    bound.is_some() && bound == selected
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn completed_plan_rejects_replaced_or_absent_owner() {
    assert!(plan_owner_current(Some(&"first"), Some(&"first")));
    assert!(!plan_owner_current(Some(&"first"), Some(&"second")));
    assert!(!plan_owner_current(Some(&"first"), None));
    assert!(!plan_owner_current::<&str>(None, None));
}

fn field(
    value: &str,
    lines: usize,
    w: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) -> Field {
    let input = cx.new(|cx| {
        let mut input = TextareaState::new(w, cx).auto_grow(lines, 8);
        input.set_value(value.to_owned(), w, cx);
        input
    });
    let change = cx.subscribe(&input, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    });
    Field {
        input,
        _change: change,
    }
}

impl Edit {
    fn values(&self, cx: &App) -> Values {
        let text = |f: &Field| f.input.read(cx).value().to_string();
        Values {
            plan: text(&self.plan),
            criteria: self.criteria.iter().map(text).collect(),
        }
    }
}

impl PlanEditor {
    pub(super) fn open(&self) -> bool {
        self.bound.is_some()
    }
    pub(super) fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.edit.as_ref().is_some_and(|e| {
            std::iter::once(&e.plan).chain(&e.criteria).any(|f| {
                f.input
                    .update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
            })
        })
    }
    fn dirty(&self, cx: &App) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|e| !e.values(cx).matches(&e.saved))
    }
    fn failed(&mut self, error: ColdComposerError) {
        self.stale = true;
        self.confirming = false;
        self.notice=match error {
            ColdComposerError::Unknown => "The last change could not be verified. Check the saved plan before making another change.",
            ColdComposerError::Stale => "The chat or project files changed. Reopen the plan to review the current version.",
            ColdComposerError::Unsupported => "The plan is unavailable. Finish active work, pause queued messages and check the project files.",
        }.into();
        if self.edit.is_some() {
            self.notice
                .push_str(" Your text is still available to copy.");
        }
    }
}

impl OrdinaryStartupView {
    pub(super) fn leave_plan(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.plan.open() {
            return true;
        }
        if self.plan.pending || self.plan.composing(w, cx) || self.plan.dirty(cx) {
            self.section = Section::Code;
            self.status = if self.plan.pending {
                "Wait for the plan operation to finish."
            } else {
                "Save or discard your plan edits before leaving."
            }
            .into();
            cx.notify();
            return false;
        }
        self.plan = Default::default();
        true
    }

    fn plan_target(&self) -> Option<&Selection> {
        self.selected.as_ref().filter(|s| {
            self.saved.sidebar.active.as_ref() == Some(*s)
                && s.task_id.as_ref().is_some_and(|task| {
                    self.saved.sidebar.known_tasks().any(|row| {
                        row.id == *task
                            && row.project_id == s.project_id
                            && matches!(row.mode.as_str(), "manual" | "demo" | "muse")
                    })
                })
        })
    }

    pub(super) fn plan_button(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let Some(target) = self.plan_target().cloned() else {
            return div();
        };
        div().child(
            Button::new("ordinary.saved.plan")
                .label("Chat plan")
                .on_activate(
                    busy || self.navigation.reviewing_navigation() || self.temporary_chat.open(),
                    cx.listener(move |this, _, w, cx| this.open_plan(&target, w, cx)),
                ),
        )
    }

    fn open_plan(&mut self, target: &Selection, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Code
            || self.closing
            || self.busy()
            || self.plan.open()
            || self.navigation.reviewing_navigation()
            || self.temporary_chat.open()
            || self.plan_target() != Some(target)
            || !self.allow_native_navigation(w, cx)
        {
            return;
        }
        let Some(task) = target.task_id.clone() else {
            return;
        };
        let project = target.project_id.clone();
        let owner = target.clone();
        let profile = self.saved.profile.clone();
        self.plan = PlanEditor {
            bound: Some(owner.clone()),
            pending: true,
            ..Default::default()
        };
        self.status = "Reading the saved plan and checking project files…".into();
        let job = cx.background_executor().spawn(async move {
            SavedTaskPlan::read(
                profile,
                &project,
                &task,
                Instant::now() + Duration::from_secs(35),
            )
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                if view.plan.bound.as_ref() != Some(&owner) {
                    return;
                }
                view.plan.pending = false;
                view.status = "Chat plan".into();
                match result {
                    Ok(saved) if view.plan_target() == Some(&owner) => {
                        let edit = Edit {
                            plan: field(saved.plan(), 4, w, cx),
                            criteria: saved
                                .criteria()
                                .iter()
                                .map(|s| field(s, 1, w, cx))
                                .collect(),
                            saved: Arc::new(saved),
                        };
                        if edit.values(cx).matches(&edit.saved) {
                            edit.plan.input.update(cx, |input, cx| input.focus(w, cx));
                            view.plan.edit = Some(edit);
                        } else {
                            view.plan.notice =
                                "The editor could not preserve the complete saved text.".into();
                        }
                    }
                    Ok(_) => view.plan.failed(ColdComposerError::Stale),
                    Err(error) => view.plan.failed(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn can_change_plan(&self, saved: &Arc<SavedTaskPlan>) -> bool {
        self.section == Section::Code
            && !self.closing
            && !self.busy()
            && !self.plan.stale
            && !self.temporary_chat.open()
            && self.plan.bound.is_some()
            && self.plan_target() == self.plan.bound.as_ref()
            && self
                .plan
                .edit
                .as_ref()
                .is_some_and(|e| Arc::ptr_eq(&e.saved, saved))
    }

    fn change_plan(
        &mut self,
        saved: &Arc<SavedTaskPlan>,
        displayed: Option<&Values>,
        confirm: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_change_plan(saved) || self.plan.composing(w, cx) {
            return;
        }
        let Some(edit) = self.plan.edit.as_ref() else {
            return;
        };
        let values = edit.values(cx);
        let change = if let Some(sent) = displayed {
            if self.plan.confirming || *sent != values || values.matches(saved) || !values.valid() {
                return;
            }
            SavedPlanChange::Update {
                plan: values.plan.clone(),
                criteria: values.criteria.clone(),
            }
        } else {
            if !values.matches(saved) || !saved.can_approve() || self.plan.confirming != confirm {
                return;
            }
            if !confirm {
                self.plan.confirming = true;
                cx.notify();
                return;
            }
            SavedPlanChange::Approve
        };
        let original = saved.clone();
        let profile = self.saved.profile.clone();
        self.plan.pending = true;
        self.plan.notice.clear();
        self.status = if confirm {
            "Recording plan approval…"
        } else {
            "Saving plan and criteria…"
        }
        .into();
        let job = cx.background_executor().spawn(async move {
            let saved = original.apply(change, Instant::now() + Duration::from_secs(35))?;
            let sidebar =
                OrdinaryWorker::read_bootstrap_sidebar(profile, Instant::now() + READ_BUDGET)
                    .ok()
                    .flatten()
                    .and_then(|row| serde_json::from_value::<Sidebar>(row).ok());
            Ok::<_, ColdComposerError>((saved, sidebar))
        });
        let requested = saved.clone();
        let requested_owner = self.plan.bound.clone();
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                // The original operation may finish after another plan was opened.
                if view.plan.bound != requested_owner || view.plan.edit.as_ref()
                    .is_none_or(|edit| !Arc::ptr_eq(&edit.saved, &requested)) {
                    return;
                }
                view.plan.pending = false;
                view.plan.confirming = false;
                view.status = "Chat plan".into();
                match result {
                    Err(error) => view.plan.failed(error),
                    Ok((saved, sidebar)) => {
                        if !plan_owner_current(view.plan.bound.as_ref(), view.plan_target())
                            || view
                                .plan
                                .edit
                                .as_ref()
                                .is_none_or(|edit| !Arc::ptr_eq(&edit.saved, &requested))
                        {
                            view.plan.failed(ColdComposerError::Stale);
                            cx.notify();
                            return;
                        }
                        let complete = sidebar.is_some();
                        if let Some(sidebar) = sidebar {
                            if sidebar.active != view.plan.bound {
                                view.plan.failed(ColdComposerError::Stale);
                                cx.notify();
                                return;
                            }
                            view.saved.sidebar = sidebar;
                        }
                        // Only detach the current chat after proving it is the
                        // same owner as the completed plan operation.
                        view.composer.detach();
                        view.navigation.park_file_review(cx);
                        if let Some(edit) = &mut view.plan.edit {
                            edit.saved = Arc::new(saved);
                            view.plan.notice = if edit.values(cx) != values {
                                "The reviewed text was saved. Later edits remain unsaved."
                            } else if confirm {
                                "Plan approved. The confirmation was added to this chat."
                            } else {
                                "Plan and criteria saved. Review them before approving."
                            }
                            .into();
                        }
                        if !complete {
                            view.plan
                                .notice
                                .push_str(" The chat list could not be refreshed.");
                        }
                        if confirm {
                            view.show_latest_saved_history(w, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_plan(&self, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex_1().min_h_0().flex().flex_col().gap_2();
        let dirty = self.plan.dirty(cx);
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .id("ordinary.saved.plan.heading")
                        .role(Role::Heading)
                        .aria_label("Chat plan")
                        .child("Chat plan")
                        .font_weight(FontWeight::BOLD),
                )
                .child(
                    Button::new("ordinary.saved.plan.close")
                        .label(if dirty {
                            "Discard plan edits"
                        } else {
                            "Back to chat"
                        })
                        .on_activate(
                            self.plan.pending,
                            cx.listener(move |view, _, w, cx| {
                                if !view.plan.pending
                                    && !view.plan.composing(w, cx)
                                    && dirty == view.plan.dirty(cx)
                                {
                                    view.plan = Default::default();
                                    view.status = "Saved workspace".into();
                                    view.ensure_composer(w, cx);
                                    cx.notify();
                                }
                            }),
                        ),
                ),
        );
        if !self.plan.notice.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.saved.plan.notice")
                    .role(Role::Status)
                    .aria_label(self.plan.notice.clone())
                    .child(self.plan.notice.clone()),
            );
        }
        let Some(edit) = self.plan.edit.as_ref() else {
            return panel;
        };
        let saved = &edit.saved;
        let ready = self.can_change_plan(saved);
        let locked = !ready || self.plan.confirming;
        let values = edit.values(cx);
        let mode = match saved.mode() {
            "manual" => "Manual",
            "demo" => "Demo",
            _ => "Muse",
        };
        let approval = if saved.approved() {
            "Approved"
        } else {
            "Not approved"
        };
        let detail = format!("{mode} · {approval} · {}", saved.title());
        panel = panel
            .child(
                div()
                    .id("ordinary.saved.plan.state")
                    .role(Role::Group)
                    .aria_label(detail.clone())
                    .child(detail),
            )
            .child(format!("Saved source revision {}", saved.revision()));
        if !saved.source_current() {
            panel=panel.child("Project files have changed. Save your edits, return to chat and refresh project files before approval.");
        }
        let mut body = div()
            .id("ordinary.saved.plan.editor")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(div().child("Plan").font_weight(FontWeight::BOLD))
            .child(
                Textarea::new(&edit.plan.input)
                    .aria_label("Plan text")
                    .readonly(locked)
                    .disabled(self.plan.pending),
            )
            .child(
                div()
                    .mt_2()
                    .child("Acceptance criteria")
                    .font_weight(FontWeight::BOLD),
            );
        for (index, item) in edit.criteria.iter().enumerate() {
            let reviewed = saved.clone();
            let original = item.input.entity_id();
            body = body.child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .mt_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            Textarea::new(&item.input)
                                .aria_label(format!("Criterion {}", index + 1))
                                .readonly(locked)
                                .disabled(self.plan.pending),
                        ),
                    )
                    .child(
                        Button::new(("ordinary.saved.plan.remove", index))
                            .label(format!("Remove criterion {}", index + 1))
                            .on_activate(
                                locked,
                                cx.listener(move |view, _, w, cx| {
                                    if !view.can_change_plan(&reviewed)
                                        || view.plan.confirming
                                        || view.plan.composing(w, cx)
                                    {
                                        return;
                                    }
                                    if let Some(edit) = &mut view.plan.edit {
                                        if edit
                                            .criteria
                                            .get(index)
                                            .is_some_and(|f| f.input.entity_id() == original)
                                        {
                                            edit.criteria.remove(index);
                                            cx.notify();
                                        }
                                    }
                                }),
                            ),
                    ),
            );
        }
        let reviewed = saved.clone();
        body = body.child(
            Button::new("ordinary.saved.plan.add")
                .label("Add criterion")
                .on_activate(
                    locked || edit.criteria.len() >= 20,
                    cx.listener(move |view, _, w, cx| {
                        if !view.can_change_plan(&reviewed)
                            || view.plan.confirming
                            || view.plan.composing(w, cx)
                        {
                            return;
                        }
                        if let Some(edit) = &mut view.plan.edit {
                            if edit.criteria.len() < 20 {
                                let next = field("", 1, w, cx);
                                next.input.update(cx, |input, cx| input.focus(w, cx));
                                edit.criteria.push(next);
                                cx.notify();
                            }
                        }
                    }),
                ),
        );
        panel = panel.child(body);
        if self.plan.confirming {
            let checked = saved.clone();
            let consequence=match saved.mode(){
                "manual"=>"Approving confirms the manual work context and marks manual work complete.",
                "demo"=>"Approving lets you apply the demo separately. No files will change now.",
                _=>"Approving records this plan in the chat. A Muse turn must still complete separately.",
            };
            return panel.child(consequence).child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("ordinary.saved.plan.confirm")
                            .label("Confirm plan approval")
                            .on_activate(
                                !ready || dirty,
                                cx.listener(move |view, _, w, cx| {
                                    view.change_plan(&checked, None, true, w, cx)
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.saved.plan.cancel")
                            .label("Cancel")
                            .on_activate(
                                self.plan.pending,
                                cx.listener(|view, _, _, cx| {
                                    if !view.plan.pending {
                                        view.plan.confirming = false;
                                        cx.notify();
                                    }
                                }),
                            ),
                    ),
            );
        }
        if !values.valid() {
            panel =
                panel.child("Use up to 16,000 characters for the plan and 1,000 per criterion.");
        } else if dirty {
            panel = panel
                .child("Saving clears approval, work completion and acceptance for this chat.");
        } else if !saved.approved() && saved.source_current() && !saved.can_approve() {
            panel = panel.child("Write a plan and at least one criterion. Remove unused criteria.");
        }
        let save = saved.clone();
        let approve = saved.clone();
        panel.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("ordinary.saved.plan.save")
                        .label("Save plan and criteria")
                        .on_activate(
                            locked || !dirty || !values.valid(),
                            cx.listener(move |view, _, w, cx| {
                                view.change_plan(&save, Some(&values), false, w, cx)
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.plan.approve")
                        .label("Approve saved plan")
                        .on_activate(
                            locked || dirty || !saved.can_approve(),
                            cx.listener(move |view, _, w, cx| {
                                view.change_plan(&approve, None, false, w, cx)
                            }),
                        ),
                ),
        )
    }
}
