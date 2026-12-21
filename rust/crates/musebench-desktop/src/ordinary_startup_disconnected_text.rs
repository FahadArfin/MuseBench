//! Disconnect recovery is a text-only handoff. It retains no peer, file
//! grant, dispatch permission, or reference to the old editor's key handlers.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    Followup,
    Queue { mode: &'static str, editing: bool },
}

impl Origin {
    fn label(self) -> String {
        match self {
            Self::Followup => "follow-up".into(),
            Self::Queue { mode, editing } => {
                let action = if editing {
                    "queue edit"
                } else {
                    "queued draft"
                };
                format!("{mode} {action}")
            }
        }
    }
}

pub(super) struct Draft {
    owner: Selection,
    origin: Origin,
    text: String,
    confirm: bool,
}

impl Draft {
    pub(super) fn new(owner: Selection, origin: Origin, text: String) -> Self {
        Self {
            owner,
            origin,
            text,
            confirm: false,
        }
    }

    pub(super) fn checkpoint_text(&self, owner: &Selection) -> Option<(Origin, String)> {
        (&self.owner == owner).then(|| (self.origin, self.text.clone()))
    }

    fn current(&self, selected: Option<&Selection>, cli: &LocalCli) -> bool {
        selected == Some(&self.owner)
            && cli.owner.as_ref() == selected
            && !cli.live.connected()
            && cli
                .disconnect_draft
                .as_deref()
                .is_some_and(|draft| std::ptr::eq(self, draft))
    }
}

#[derive(Clone, Copy)]
enum Action {
    Copy,
    Insert,
    Ask,
    Cancel,
    Discard,
}

impl OrdinaryStartupView {
    fn recover_disconnected_text(
        &mut self,
        draft: &Arc<Draft>,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing
            || self.opening
            || self.navigation.writing
            || self.section != Section::Code
            || self.selected != self.saved.sidebar.active
            || self.has_full_view()
            || self.workspace_tools_open()
            || self.context_review_open()
            || self.project_preview.active()
            || self.document_viewer.is_some()
            || self.gallery.open()
            || self.session_browser_open()
            || self.plan.open()
            || self.feedback.is_some()
            || !window.is_window_active()
            || crate::ordinary_startup_view::native_composition()
            || self
                .local_cli
                .checkpoint
                .as_ref()
                .is_some_and(|c| c.saving())
            || !draft.current(self.selected.as_ref(), &self.local_cli)
        {
            return;
        }
        match action {
            Action::Copy if !draft.text.is_empty() && !draft.text.contains('\0') => {
                cx.write_to_clipboard(ClipboardItem::new_string(draft.text.clone()));
                self.status =
                    "Requested a clipboard copy. Check the pasted text before discarding recovery."
                        .into();
            }
            Action::Insert
                if !draft.confirm
                    && !draft.text.is_empty()
                    && !draft.text.contains('\0')
                    && !self.muse_requires_recovery()
                    && self.cli_target().as_ref() == Some(&draft.owner) =>
            {
                if self.insert_recalled_prompt(draft.text.clone(), window, cx) {
                    self.status = "Inserted text only. Review the mode and saved queue before sending. Recovery is still available.".into();
                }
            }
            Action::Ask | Action::Cancel => {
                // Rotate identity so stale controls cannot discard a later review.
                self.local_cli.disconnect_draft = Some(Arc::new(Draft {
                    owner: draft.owner.clone(),
                    origin: draft.origin,
                    text: draft.text.clone(),
                    confirm: matches!(action, Action::Ask),
                }));
            }
            Action::Discard if draft.confirm => {
                let Some(check) = self.local_cli.checkpoint.as_mut() else {
                    return;
                };
                if check.failed() {
                    // Never clear a record we could not read or verify.
                    self.local_cli.disconnect_draft = None;
                    self.local_cli.checkpoint = None;
                    self.status = "Discarded the in-memory copy only. Rechecking protected text before connecting.".into();
                } else if !check.request_clear() {
                    return;
                }
            }
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn disconnected_text_panel(
        &self,
        draft: &Arc<Draft>,
        cx: &mut Context<Self>,
    ) -> Div {
        if !draft.current(self.selected.as_ref(), &self.local_cli) {
            return div().child("Return to the original chat to review retained Muse text.");
        }
        let saving = self
            .local_cli
            .checkpoint
            .as_ref()
            .is_none_or(|c| c.saving());
        let failed = self
            .local_cli
            .checkpoint
            .as_ref()
            .is_some_and(|c| c.failed());
        let mut row = div().flex().flex_wrap().gap_2();
        let add = |id: &'static str, label: &'static str, action, disabled: bool| {
            let reviewed = draft.clone();
            Button::new(id).label(label).on_activate(
                disabled || saving,
                cx.listener(move |view, _, w, cx| {
                    view.recover_disconnected_text(&reviewed, action, w, cx);
                }),
            )
        };
        let invalid = draft.text.is_empty() || draft.text.contains('\0');
        if draft.confirm {
            row = row
                .child(add(
                    "ordinary.disconnect.keep",
                    "Keep recovery copy",
                    Action::Cancel,
                    false,
                ))
                .child(add(
                    "ordinary.disconnect.confirm",
                    if failed {
                        "Discard in-memory copy only"
                    } else {
                        "Permanently discard recovery copy"
                    },
                    Action::Discard,
                    false,
                ));
        } else {
            row = row
                .child(add(
                    "ordinary.disconnect.copy",
                    "Copy recovered text",
                    Action::Copy,
                    invalid,
                ))
                .child(add(
                    "ordinary.disconnect.discard",
                    "Discard recovery copy…",
                    Action::Ask,
                    false,
                ));
        }
        let mut panel = div().flex().flex_col().gap_1().min_w_0()
            .child(div().id("ordinary.disconnect.heading").role(Role::Status)
                .child(format!("Recovered Muse text. Review your {} before closing.", draft.origin.label())))
            .children(self.connected_checkpoint_controls(cx))
            .child("Check the saved chat and queue for earlier submissions. Only text is restored. Nothing is sent automatically.")
            .child(div().id("ordinary.disconnect.body").max_h(px(144.)).overflow_y_scroll()
                .child(if draft.text.is_empty() { "The editor was empty.".to_owned() } else { draft.text.clone() }));
        if !draft.confirm
            && !saving
            && !invalid
            && !self.muse_requires_recovery()
            && self.cli_target().as_ref() == Some(&draft.owner)
            && self.can_recall_prompt(cx)
        {
            let reviewed = draft.clone();
            row = row.child(
                Button::new("ordinary.disconnect.insert")
                    .label("Insert into empty chat draft")
                    .on_activate(
                        false,
                        cx.listener(move |view, _, w, cx| {
                            view.recover_disconnected_text(&reviewed, Action::Insert, w, cx);
                        }),
                    ),
            );
        }
        if !self.local_cli.notice.is_empty() {
            panel = panel.child(self.local_cli.notice.clone());
        }
        panel.child(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn disconnected_text_is_owner_bound_and_stale_discard_does_not_follow_a_replacement() {
        let owner = Selection {
            project_id: "project".into(),
            task_id: Some("task".into()),
        };
        let other = Selection {
            project_id: "other".into(),
            task_id: owner.task_id.clone(),
        };
        let make = || {
            Arc::new(Draft::new(
                owner.clone(),
                Origin::Queue {
                    mode: "plan",
                    editing: true,
                },
                "unsaved".into(),
            ))
        };
        let first = make();
        let mut cli = LocalCli {
            owner: Some(owner.clone()),
            disconnect_draft: Some(first.clone()),
            ..Default::default()
        };
        assert!(first.current(Some(&owner), &cli));
        assert!(!first.current(Some(&other), &cli));
        assert!(!first.current(None, &cli));
        cli.disconnect_draft = Some(make());
        assert!(!first.current(Some(&owner), &cli));
    }
}
