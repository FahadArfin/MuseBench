use super::*;
use gpui_kit::component::button::Button;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct SavedPlan {
    text: String,
    criteria: Vec<String>,
}

impl SavedPlan {
    pub(super) fn from_summary(page: &OrdinaryCodeSectionPage) -> Option<Self> {
        let [OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Summary(summary))] =
            page.items.as_slice()
        else {
            return None;
        };
        if incomplete_projection(&serde_json::to_value(summary).ok()?) {
            return None;
        }
        let Some(OrdinaryCodeData::Inline(text)) = &summary.plan else {
            return None;
        };
        let Some(OrdinaryCodeData::Inline(items)) = &summary.criteria else {
            return None;
        };
        let criteria = items
            .iter()
            .map(|item| match item {
                OrdinaryCodeData::Inline(s) => Some(s.clone()),
                OrdinaryCodeData::Reference(_) => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let plan = Self {
            text: text.clone(),
            criteria,
        };
        (page.next_cursor.is_none() && plan.valid()).then_some(plan)
    }

    pub(super) fn approval_revision(&self, page: &OrdinaryCodeSectionPage) -> Option<String> {
        let [OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Summary(summary))] =
            page.items.as_slice()
        else {
            return None;
        };
        if summary.mode.as_deref() == Some("manual")
            && summary.archived != Some(true)
            && summary.runtime_busy != Some(true)
            && summary.plan_approved == Some(false)
            && !self.text.trim().is_empty()
            && !self.criteria.is_empty()
        {
            summary.revision.clone()
        } else {
            None
        }
    }

    fn valid(&self) -> bool {
        self.text.encode_utf16().count() <= 16000
            && self.criteria.len() <= 20
            && self
                .criteria
                .iter()
                .all(|c| !c.is_empty() && c.encode_utf16().count() <= 1000)
    }
}

struct PlanField {
    input: Entity<TextareaState>,
    _changes: Subscription,
}

pub(super) struct PlanEditor {
    owner: Target,
    selection: String,
    epoch: u64,
    original: SavedPlan,
    text: PlanField,
    criteria: Vec<PlanField>,
    review_required: bool,
}

fn field(
    text: String,
    lines: usize,
    window: &mut Window,
    cx: &mut Context<OrdinaryCodeView>,
) -> PlanField {
    let input = cx.new(|cx| {
        let mut input = TextareaState::new(window, cx).auto_grow(lines, lines.max(8));
        input.set_value(text, window, cx);
        input
    });
    let changes = cx.subscribe(&input, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    });
    PlanField {
        input,
        _changes: changes,
    }
}

impl PlanEditor {
    fn values(&self, cx: &App) -> SavedPlan {
        SavedPlan {
            text: self.text.input.read(cx).value().to_string(),
            criteria: self
                .criteria
                .iter()
                .map(|field| field.input.read(cx).value().to_string())
                .collect(),
        }
    }

    fn composing(&self, window: &mut Window, cx: &mut Context<OrdinaryCodeView>) -> bool {
        std::iter::once(&self.text).chain(&self.criteria).any(|f| {
            f.input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
        })
    }
}

impl OrdinaryCodeView {
    pub(super) fn edit_saved_plan(
        &mut self,
        owner: Target,
        selection: String,
        original: SavedPlan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending.is_some()
            || self.closing
            || self.actor_stopped
            || self.stale
            || !self.available(OrdinaryCodeMethod::CodePlanUpdate)
            || !self.snapshot.as_ref().is_some_and(|s| {
                s.selection == selection
                    && s.active.as_ref().is_some_and(|a| {
                        a.task_id == owner.task_id && a.project_id == owner.project_id
                    })
            })
        {
            return;
        }
        let text = field(original.text.clone(), 4, window, cx);
        let criteria = original
            .criteria
            .iter()
            .map(|s| field(s.clone(), 1, window, cx))
            .collect();
        let editor = PlanEditor {
            owner,
            selection,
            original,
            epoch: self.event_epoch,
            text,
            criteria,
            review_required: false,
        };
        if editor.values(cx) != editor.original {
            self.status = "The editor could not preserve the saved plan.".into();
        } else {
            editor
                .text
                .input
                .update(cx, |input, cx| input.focus(window, cx));
            self.plan_editor = Some(editor);
            self.status.clear();
        }
        cx.notify();
    }

    fn save_plan_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.plan_editor else {
            return;
        };
        if edit.review_required
            || self.pending.is_some()
            || self.stale
            || self.closing
            || self.actor_stopped
            || self.event_epoch != edit.epoch
            || edit.composing(window, cx)
            || !self.snapshot.as_ref().is_some_and(|s| {
                s.selection == edit.selection
                    && s.active.as_ref().is_some_and(|a| {
                        a.task_id == edit.owner.task_id && a.project_id == edit.owner.project_id
                    })
            })
        {
            return;
        }
        let next = edit.values(cx);
        if next == edit.original || !next.valid() {
            return;
        }
        let op = OrdinaryCodePlanUpdateParams {
            target: OrdinaryCodePlanUpdateParamsTarget {
                project_id: edit.owner.project_id.clone(),
                task_id: edit.owner.task_id.clone(),
            },
            expected: OrdinaryCodePlanUpdateParamsExpected {
                selection: edit.selection.clone(),
            },
            plan: next.text.clone(),
            criteria: next.criteria.clone(),
        };
        self.send(
            Pending::PlanUpdate(next),
            OrdinaryCodeOperation::CodePlanUpdate(op),
        );
        cx.notify();
    }

    pub(super) fn plan_save_unconfirmed(&mut self) {
        if let Some(edit) = &mut self.plan_editor {
            edit.review_required = true;
        }
        self.stale = true;
        self.status = "Save could not be confirmed. Your text is retained. Reopen the saved plan before making another change.".into();
    }

    pub(super) fn finish_plan_save(
        &mut self,
        sent: SavedPlan,
        receipt: MutationReceipt<OrdinaryCodePlanUpdateEvidence>,
        cx: &mut Context<Self>,
    ) {
        if !matches!(receipt.outcome, OrdinaryCodeOutcome::Applied) {
            let rejected = matches!(receipt.outcome, OrdinaryCodeOutcome::Rejected);
            self.plan_save_unconfirmed();
            if rejected {
                self.status =
                    "The change was rejected. Reopen the saved plan before trying again.".into();
            }
            return;
        }
        if self
            .plan_editor
            .as_ref()
            .is_some_and(|edit| edit.values(cx) == sent)
        {
            self.plan_editor = None;
            self.status =
                "Plan and criteria saved. Approval is required for the updated plan.".into();
        } else {
            if let Some(edit) = &mut self.plan_editor {
                edit.review_required = true;
            }
            self.status = "Plan saved. Later edits are still open for copying.".into();
        }
        self.details = None;
        self.stale = true;
    }

    pub(super) fn plan_blocks_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = &self.plan_editor else {
            return false;
        };
        if matches!(
            self.pending.as_ref().map(|p| &p.0),
            Some(Pending::PlanUpdate(_))
        ) || edit.composing(window, cx)
            || edit.values(cx) != edit.original
        {
            self.status = "Finish or discard your plan edits before closing.".into();
            return true;
        }
        self.plan_editor = None;
        false
    }

    pub(super) fn plan_workspace(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edit = self.plan_editor.as_ref()?;
        let saving = matches!(
            self.pending.as_ref().map(|p| &p.0),
            Some(Pending::PlanUpdate(_))
        );
        let values = edit.values(cx);
        let changed = values != edit.original;
        let valid = values.valid();
        let stale = edit.epoch != self.event_epoch
            || self.stale
            || self.actor_stopped
            || edit.review_required;
        let mut panel = div()
            .id("ordinary.plan.workspace")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .overflow_y_scroll()
            .child(
                div()
                    .id("ordinary.plan.heading")
                    .role(Role::Heading)
                    .aria_label("Edit saved plan")
                    .child("Edit saved plan"),
            )
            .child("Saving changes clears the previous plan approval.")
            .child(
                Textarea::new(&edit.text.input)
                    .aria_label("Plan text")
                    .disabled(saving),
            );
        for (index, input) in edit.criteria.iter().enumerate() {
            let label = format!("Criterion {}", index + 1);
            panel = panel
                .child(
                    Textarea::new(&input.input)
                        .aria_label(label.clone())
                        .disabled(saving),
                )
                .child(
                    Button::new(SharedString::from(format!("ordinary.plan.remove.{index}")))
                        .label(format!("Remove criterion {}", index + 1))
                        .disabled(saving)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(edit) = &mut this.plan_editor {
                                if index < edit.criteria.len() && !edit.composing(window, cx) {
                                    edit.criteria.remove(index);
                                }
                            }
                            cx.notify();
                        })),
                );
        }
        panel = panel
            .child(
                Button::new("ordinary.plan.add")
                    .label("Add criterion")
                    .disabled(saving || edit.criteria.len() >= 20)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(edit) = &mut this.plan_editor {
                            if edit.criteria.len() < 20 && !edit.composing(window, cx) {
                                let input = field(String::new(), 1, window, cx);
                                input.input.update(cx, |f, cx| f.focus(window, cx));
                                edit.criteria.push(input);
                            }
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("ordinary.plan.save")
                    .label("Save plan and criteria")
                    .disabled(saving || stale || !valid || !changed || self.pending.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.save_plan_editor(window, cx))),
            )
            .child(
                Button::new("ordinary.plan.close")
                    .label(if changed {
                        "Discard plan edits"
                    } else {
                        "Back to saved plan"
                    })
                    .disabled(saving)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this
                            .plan_editor
                            .as_ref()
                            .is_some_and(|edit| !edit.composing(window, cx))
                        {
                            this.plan_editor = None;
                            this.load_details(task_details::Section::Plan);
                            cx.notify();
                        }
                    })),
            );
        if !valid {
            panel=panel.child("Use up to 16,000 characters for the plan and 1–1,000 for each criterion. Remove unused criteria.");
        }
        if stale {
            panel = panel.child("The saved chat changed. Your edits are retained for copying.");
        }
        if !self.status.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.plan.status")
                    .role(Role::Status)
                    .aria_label(self.status.clone())
                    .child(self.status.clone()),
            );
        }
        Some(panel.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{incomplete_projection, SavedPlan};
    use serde_json::json;

    #[test]
    fn local_plan_preserves_multiline_criteria_and_uses_original_utf16_limits() {
        let mut data = SavedPlan {
            text: "🧭".repeat(8000),
            criteria: vec!["First line\nSecond line".into(), "a".repeat(1000)],
        };
        assert!(data.valid());
        data.criteria.push(String::new());
        assert!(!data.valid());
        data.criteria.pop();
        data.text.push('!');
        assert!(!data.valid());
        assert!(incomplete_projection(&json!({"criteria":[{"kind":"contentRef"}]})));
        assert!(incomplete_projection(&json!({"draft":{"truncated":true}})));
        assert!(!incomplete_projection(
            &json!({"plan":"contentRef","criteria":["two\nlines"]})
        ));
    }
}
