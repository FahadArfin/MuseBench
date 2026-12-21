// Keep commit selection separate from diff execution. Only a fresh request
// for the displayed path may open content, even after choosing a revision.
#[derive(Clone, Copy)]
enum RevisionTarget {
    Base,
    Tip,
    ParentPair,
}

fn history_ids(
    row: &musebench_platform::ordinary_profile::GitHistoryRow,
    target: RevisionTarget,
) -> Option<(Option<String>, Option<String>)> {
    match target {
        RevisionTarget::Base => Some((Some(row.commit.clone()), None)),
        RevisionTarget::Tip => Some((None, Some(row.commit.clone()))),
        RevisionTarget::ParentPair => Some((Some(row.parent.clone()?), Some(row.commit.clone()))),
    }
}

impl OrdinaryStartupView {
    fn git_history_controls(
        &self,
        compare: &GitCompare,
        fields: &CommitFields,
        picker: &WorktreePicker,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap_1();
        let start = fields.history.as_ref().map_or(0, |p| p.start);
        let mut actions = vec![("open", "Browse recent commits", Some(0))];
        if let Some(page) = &fields.history {
            panel = panel.child(format!(
                "First-parent history · commits {}–{} from the inspected HEAD",
                start + 1,
                start + page.rows.len()
            ));
            if page.truncated {
                panel =
                    panel.child("Showing the first 64 commits. Enter older IDs directly above.");
            }
            actions = vec![("close", "Hide history", None)];
            if start > 0 {
                actions.push(("newer", "Newer commits", Some(start.saturating_sub(8))));
            }
            if page.more {
                actions.push(("older", "Older commits", Some(start + 8)));
            }
        }
        let mut buttons = div().flex().flex_wrap().gap_1();
        for (id, label, offset) in actions {
            let generation = picker.generation.clone();
            let choice = compare.choice.clone();
            let token = compare.request.clone();
            buttons=buttons.child(Button::new(format!("ordinary.git.history.{id}")).label(label)
                .on_activate(disabled,cx.listener(move |view,_,window,cx|{
                    if view.busy() || !view.current_checkout_page(&generation)
                        || !window.is_window_active() || !window.is_visible()
                        || !view.navigation.worktrees.iter().any(|row| Arc::ptr_eq(row,&choice)) {return;}
                    let Some(c)=view.navigation.worktree_picker.as_mut().and_then(|p|p.comparison.as_mut()) else {return};
                    if !Arc::ptr_eq(&c.request,&token) || !Arc::ptr_eq(&c.choice,&choice) {return;}
                    let Some(fields)=c.revisions.as_mut() else {return};
                    c.request=Arc::new(());
                    let Some(offset)=offset else {fields.history=None;cx.notify();return};
                    let request=c.request.clone();
                    let selected=choice.clone();
                    let generation=generation.clone();
                    let source=choice.clone();
                    let git_load = view.git_load.begin();
                    let task=cx.background_executor().spawn(async move {
                        source.git_commit_history(offset,Instant::now()+Duration::from_secs(15))
                    });
                    cx.spawn_in(window, async move |view,cx| {
                        let result=task.await;
                        let _=view.update(cx,|view,cx| {
                            if !view.git_load.finish(&git_load) { return; }
                            cx.notify();
                            if !view.current_checkout_page(&generation)
                                || !view.navigation.worktrees.iter().any(|row|Arc::ptr_eq(row,&selected)) {return;}
                            let Some(c)=view.navigation.worktree_picker.as_mut().and_then(|p|p.comparison.as_mut()) else {return};
                            if !Arc::ptr_eq(&c.choice,&selected) || !Arc::ptr_eq(&request,&c.request) {return;}
                            let Some(fields)=c.revisions.as_mut() else {return};
                            match result {
                                Ok(page) if page.start==offset => fields.history=Some(Arc::new(page)),
                                _ => {
                                    fields.history=None;
                                    c.result=None;
                                    view.status="Could not verify this local history page. Refresh the checkout or enter full IDs.".into();
                                }
                            }
                        });
                    }).detach();
                    cx.notify();
                })));
        }
        panel = panel.child(buttons);
        let Some(page) = &fields.history else {
            return panel;
        };
        for (index, row) in page.rows.iter().enumerate() {
            let suffix = if row.merge {
                " · merge"
            } else if row.parent.is_none() {
                " · root"
            } else {
                ""
            };
            let mut line = div()
                .flex()
                .flex_wrap()
                .gap_1()
                .child(format!("{}{}", row.commit, suffix));
            for (id, label, target) in [
                ("from", "Set from", RevisionTarget::Base),
                ("to", "Set to", RevisionTarget::Tip),
                (
                    "pair",
                    "Use first parent and commit",
                    RevisionTarget::ParentPair,
                ),
            ] {
                let Some((base, tip)) = history_ids(row, target) else {
                    continue;
                };
                let generation = picker.generation.clone();
                let current = page.clone();
                let token = compare.request.clone();
                line = line.child(
                    Button::new(format!("ordinary.git.history.{index}.{id}"))
                        .label(label)
                        .on_activate(
                            disabled,
                            cx.listener(move |view, _, window, cx| {
                                if view.busy()
                                    || !view.current_checkout_page(&generation)
                                    || !window.is_window_active()
                                    || !window.is_visible()
                                {
                                    return;
                                }
                                let Some(c) = view
                                    .navigation
                                    .worktree_picker
                                    .as_mut()
                                    .and_then(|p| p.comparison.as_mut())
                                else {
                                    return;
                                };
                                let Some(fields) = &c.revisions else { return };
                                if !Arc::ptr_eq(&token, &c.request)
                                    || !fields
                                        .history
                                        .as_ref()
                                        .is_some_and(|p| Arc::ptr_eq(p, &current))
                                    || [&fields.base, &fields.tip].into_iter().any(|field| {
                                        field.update(cx, |i, cx| {
                                            i.marked_text_range(window, cx).is_some()
                                        })
                                    })
                                {
                                    return;
                                }
                                c.request = Arc::new(());
                                c.result = None;
                                for (input, id) in [(&fields.base, &base), (&fields.tip, &tip)] {
                                    if let Some(value) = id {
                                        input.update(cx, |i, cx| {
                                            i.set_value(value.clone(), window, cx)
                                        });
                                    }
                                }
                                cx.notify();
                            }),
                        ),
                );
            }
            panel = panel.child(line);
        }
        panel
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_history_selection_preserves_direction_and_root() {
    let mut row = musebench_platform::ordinary_profile::GitHistoryRow {
        commit: "b".repeat(40),
        parent: Some("a".repeat(40)),
        merge: true,
    };
    assert_eq!(
        history_ids(&row, RevisionTarget::ParentPair),
        Some((row.parent.clone(), Some(row.commit.clone())))
    );
    row.parent = None;
    row.merge = false;
    assert!(history_ids(&row, RevisionTarget::ParentPair).is_none());
    assert_eq!(
        history_ids(&row, RevisionTarget::Base),
        Some((Some(row.commit.clone()), None))
    );
}
