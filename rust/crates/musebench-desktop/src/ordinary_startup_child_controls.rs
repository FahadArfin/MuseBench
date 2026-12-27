use super::*;
use gpui_kit::component::{
    input::{InputEvent, Textarea, TextareaState},
    Disableable,
};

const WORKFLOW_PAGE_SIZE: usize = 6;

pub(super) fn action_label(action: InteractiveChildAction) -> &'static str {
    use InteractiveChildAction::*;
    match action {
        SendMessage => "Steer",
        FollowupTask => "Follow up",
        ReadResult => "View result",
        Interrupt => "Interrupt",
        Stop => "Stop",
        Close => "Close agent",
        Reopen => "Reopen",
        Retry => "Retry",
        Skip => "Skip",
    }
}

/// A page follows its first observed attempt across roster reorderings.
#[derive(Clone, Debug)]
pub(super) struct WorkflowPage {
    parent: String,
    child: String,
    attempt: u64,
}

impl WorkflowPage {
    fn at(parent: &str, children: &[musebench_core::msp_handshake::WorkflowChildReview], page: usize) -> Option<Self> {
        let child = children.get(page.checked_mul(WORKFLOW_PAGE_SIZE)?)?;
        Some(Self { parent: parent.into(), child: child.child_id.clone(), attempt: child.attempt })
    }

    fn resolve(&self, parent: &str, children: &[musebench_core::msp_handshake::WorkflowChildReview]) -> Option<usize> {
        if self.parent != parent { return None; }
        children.iter().position(|c| c.child_id == self.child && c.attempt == self.attempt)
            .map(|index| index / WORKFLOW_PAGE_SIZE)
    }

    pub(super) fn current(&self, target: &ChildReadTarget) -> bool {
        self.resolve(&target.parent_session, &target.workflow_children).is_some()
    }
}

fn workflow_page(target: &ChildReadTarget, anchor: Option<&WorkflowPage>) -> usize {
    anchor.and_then(|a| a.resolve(&target.parent_session, &target.workflow_children)).unwrap_or(0)
}

pub(super) struct ChildText {
    target: ChildReadTarget,
    action: InteractiveChildAction,
    input: Entity<TextareaState>,
    _change: Subscription,
}

impl ChildText {
    pub(super) fn composing(&self,w:&mut Window,cx:&mut Context<OrdinaryStartupView>)->bool {
        self.input.update(cx,|i,cx|i.marked_text_range(w,cx).is_some())
    }
    pub(super) fn is_current(&self, children: &[ChildReadTarget]) -> bool {
        children
            .iter()
            .any(|t| t == &self.target && t.allows(self.action))
    }
}

fn child_owner_block_reason(
    owner: Option<(bool, Option<&str>)>,
    turn: Option<&str>,
    action: InteractiveChildAction,
) -> Option<&'static str> {
    let Some((needs_recovery, owned_turn)) = owner else {
        return Some("The local session owner is unavailable.");
    };
    if needs_recovery {
        return Some("Recover the local session before controlling this child.");
    }
    if matches!(
        action,
        InteractiveChildAction::Reopen
            | InteractiveChildAction::Retry
            | InteractiveChildAction::FollowupTask
    ) && (owned_turn.is_none() || owned_turn != turn) {
        return Some("This action requires ownership of the child's current turn.");
    }
    None
}

impl Live {
    fn child_authorization_reason(
        &self,
        target: &ChildReadTarget,
        action: InteractiveChildAction,
    ) -> Option<&'static str> {
        child_owner_block_reason(
            self.owners.as_ref().map(|owner| (owner.needs_recovery, owner.owned_turn.as_deref())),
            target.turn_id.as_deref(),
            action,
        )
    }

    fn authorized_child(&self, target: &ChildReadTarget, action: InteractiveChildAction) -> bool {
        self.child_authorization_reason(target, action).is_none()
    }
}

#[cfg(test)]
mod child_owner_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn workflow_owner_reasons_preserve_independent_skip_gate() {
        use InteractiveChildAction::{Retry, Skip};
        for owner in [None, Some((true, Some("turn"))), Some((false, None)), Some((false, Some("other")))] {
            assert!(child_owner_block_reason(owner, Some("turn"), Retry).is_some());
        }
        assert!(child_owner_block_reason(Some((false, Some("turn"))), Some("turn"), Retry).is_none());
        assert!(child_owner_block_reason(Some((false, None)), Some("turn"), Skip).is_none());
        assert!(child_owner_block_reason(Some((true, None)), Some("turn"), Skip).is_some());
        assert!(child_owner_block_reason(None, Some("turn"), Skip).is_some());
    }
}

impl OrdinaryStartupView {
    fn open_child_message(
        &mut self,
        target: &ChildReadTarget,
        action: InteractiveChildAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live = &mut self.local_cli.live;
        if self.local_cli.running
            || !live.authorized_child(target, action)
            || !target.allows(action)
            || !live.children.contains(target)
        {
            return;
        }
        let input = cx.new(|cx| TextareaState::new(w, cx).auto_grow(2, 5));
        let change = cx.subscribe_in(&input, w, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        live.read_review = None;
        live.child_text = Some(ChildText {
            target: target.clone(),
            action,
            input,
            _change: change,
        });
        cx.notify();
    }

    fn review_child(
        &mut self,
        target: &ChildReadTarget,
        control: ChildControlInput,
        cx: &mut Context<Self>,
    ) {
        let live = &mut self.local_cli.live;
        if self.local_cli.running
            || !live.authorized_child(target, control.action())
            || !live.children.contains(target)
            || !target.allows_control(&control)
        {
            return;
        }
        live.child_text = None;
        live.read_review = Some((target.item_id.clone(), target.revision, control));
        cx.notify();
    }

    pub(super) fn child_control_buttons(
        &self,
        mut row: Div,
        target: &ChildReadTarget,
        index: usize,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let live = &self.local_cli.live;
        let editing = live.child_text.is_some() || live.read_review.is_some();
        for action in [
            InteractiveChildAction::SendMessage,
            InteractiveChildAction::ReadResult,
            InteractiveChildAction::FollowupTask,
            InteractiveChildAction::Reopen,
            InteractiveChildAction::Interrupt,
            InteractiveChildAction::Stop,
            InteractiveChildAction::Close,
        ] {
            let label = action_label(action);
            if !target.allows(action) {
                continue;
            }
            let reviewed = target.clone();
            let button = Button::new(SharedString::from(format!(
                "ordinary.saved.cli.{}-{index}", action.as_str()
            ))).compact().rounded_full();
            let button = if matches!(action, InteractiveChildAction::SendMessage | InteractiveChildAction::FollowupTask) {
                button.primary().tooltip(if action == InteractiveChildAction::SendMessage {
                    "Send guidance to this running agent"
                } else { "Give this agent a follow-up task" })
            } else {
                button.ghost()
            };
            row = row.child(
                button.accessibility_label(format!("{label} · {}", target.item_id)).label(label)
                .on_activate(
                    busy || editing || !live.authorized_child(target, action),
                    cx.listener(move |this, _, w, cx| {
                        if matches!(
                            action,
                            InteractiveChildAction::SendMessage
                                | InteractiveChildAction::FollowupTask
                        ) {
                            this.open_child_message(&reviewed, action, w, cx);
                        } else {
                            this.review_child(&reviewed, ChildControlInput::Action(action), cx);
                        }
                    }),
                ),
            );
        }
        let pages = target.workflow_children.len().div_ceil(WORKFLOW_PAGE_SIZE);
        let page = workflow_page(target, live.workflow_pages.get(&target.item_id));
        for (i, child) in target
            .workflow_children
            .iter()
            .enumerate()
            .skip(page * WORKFLOW_PAGE_SIZE)
            .take(WORKFLOW_PAGE_SIZE)
        {
            let name = child.label.as_deref().unwrap_or(&child.child_id);
            let mut attempt = div().flex().flex_wrap().gap_2().child(format!(
                "{name} · attempt {} · {}",
                child.attempt,
                child.terminal.as_deref().unwrap_or(&child.status)
            ));
            for (action, label, name) in [
                (InteractiveChildAction::Retry, "Restart attempt…", "Restart"),
                (InteractiveChildAction::Skip, "Skip attempt…", "Skip"),
            ] {
                let control = ChildControlInput::WorkflowAttempt {
                    action,
                    child_id: child.child_id.clone(),
                    attempt: child.attempt,
                };
                let reason = target.workflow_control_block_reason(&control)
                    .or_else(|| live.child_authorization_reason(target, action))
                    .or_else(|| if busy {
                        Some("Another operation is in progress.")
                    } else if editing {
                        Some("Finish or cancel the current review first.")
                    } else {
                        None
                    });
                if let Some(reason) = reason {
                    attempt = attempt.child(format!("{name} unavailable: {reason}"));
                    continue;
                }
                let reviewed = target.clone();
                attempt = attempt.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.saved.cli.workflow.{index}.{i}.{}",
                        action.as_str()
                    )))
                    .label(label)
                    .on_activate(
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.review_child(&reviewed, control.clone(), cx);
                        }),
                    ),
                );
            }
            row = row.child(attempt);
        }
        for (enabled, destination, suffix, label) in [
            (
                page > 0,
                page.saturating_sub(1),
                "previous",
                "Previous workflow attempts",
            ),
            (page + 1 < pages, page + 1, "next", "More workflow attempts"),
        ] {
            if enabled {
                let reviewed = target.clone();
                row = row.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.saved.cli.workflow.{index}.{suffix}"
                    )))
                    .label(label)
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            let live = &mut this.local_cli.live;
                            // A rendered callback may outlive the roster or its page.
                            if live.children.contains(&reviewed)
                                && workflow_page(&reviewed, live.workflow_pages.get(&reviewed.item_id)) == page
                            {
                                if let Some(anchor) = WorkflowPage::at(
                                    &reviewed.parent_session, &reviewed.workflow_children, destination
                                ) {
                                    live.workflow_pages.insert(reviewed.item_id.clone(), anchor);
                                    cx.notify();
                                }
                            }
                        }),
                    ),
                );
            }
        }
        row
    }

    pub(super) fn child_message_editor(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let Some(draft) = &self.local_cli.live.child_text else {
            return div();
        };
        let make_control = |body| ChildControlInput::Message {
            action: draft.action,
            body,
        };
        let ready = draft
            .target
            .allows_control(&make_control(draft.input.read(cx).value().to_string()));
        let label = if draft.action == InteractiveChildAction::FollowupTask {
            "Follow-up task"
        } else {
            "Message"
        };
        div()
            .flex()
            .flex_col()
            .flex_shrink_0().gap_2().rounded_xl().border_1().border_color(cx.theme().border).p_3()
            .child(format!(
                "{label} for {} · revision {}",
                draft.target.item_id, draft.target.revision
            ))
            .child(Textarea::new(&draft.input).aria_label(label).disabled(busy))
            .child(div().flex().items_center().gap_2().child(
                Button::new("ordinary.saved.cli.child.message.review")
                    .primary().rounded_full().label("Review message")
                    .on_activate(
                        busy || !ready,
                        cx.listener(|this, _, w, cx| {
                            let Some(form) = &this.local_cli.live.child_text else {
                                return;
                            };
                            if form
                                .input
                                .update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
                            {
                                return;
                            }
                            let target = form.target.clone();
                            let control = ChildControlInput::Message {
                                action: form.action,
                                body: form.input.read(cx).value().to_string(),
                            };
                            this.review_child(&target, control, cx);
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.saved.cli.child.message.cancel")
                    .ghost().rounded_full().label("Discard")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, _, cx| {
                            this.local_cli.live.child_text = None;
                            cx.notify();
                        }),
                    ),
            ))
    }
}

#[cfg(test)]
mod workflow_page_tests {
    use super::{WorkflowPage, WORKFLOW_PAGE_SIZE};
    use musebench_core::msp_handshake::WorkflowChildReview;

    fn roster(count: usize) -> Vec<WorkflowChildReview> {
        (0..count).map(|i| WorkflowChildReview {
            child_id: format!("child-{i}"),
            attempt: 1,
            status: "running".into(),
            terminal: None,
            label: None,
        }).collect()
    }

    #[::core::prelude::v1::test]
    fn workflow_page_follows_attempt_when_roster_moves() {
        let mut children = roster(14);
        let anchor = WorkflowPage::at("parent", &children, 1).unwrap();
        assert_eq!(anchor.resolve("parent", &children), Some(1));
        children.drain(0..WORKFLOW_PAGE_SIZE);
        assert_eq!(anchor.resolve("parent", &children), Some(0));
        children.rotate_right(3);
        assert_eq!(anchor.resolve("parent", &children), Some(0));
        children.rotate_right(3);
        assert_eq!(anchor.resolve("parent", &children), Some(1));
    }

    #[::core::prelude::v1::test]
    fn workflow_page_rejects_replaced_attempt_or_parent() {
        let mut children = roster(8);
        let anchor = WorkflowPage::at("parent", &children, 1).unwrap();
        assert_eq!(anchor.resolve("other-parent", &children), None);
        children[WORKFLOW_PAGE_SIZE].attempt = 2;
        assert_eq!(anchor.resolve("parent", &children), None);
        assert!(WorkflowPage::at("parent", &children, 2).is_none());
        assert!(WorkflowPage::at("parent", &children, usize::MAX).is_none());
    }
}
