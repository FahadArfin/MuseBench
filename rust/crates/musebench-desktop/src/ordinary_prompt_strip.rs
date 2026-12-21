#[derive(Clone)]
struct ConnectedPromptDrag(Arc<SavedQueue>, usize, u64);

impl OrdinaryStartupView {
    fn prompt_strip(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        use gpui_kit::{
            assets::IconName as Mark,
            component::{Icon, button::ButtonVariants as _},
        };
        let cli = &self.local_cli;
        let ui = &cli.live.primary;
        let Some((queue, ready)) = &ui.queue_choices else {
            return div();
        };
        let attempt = cli.attempt;
        let active = ui.queue_root.is_some();
        let snapshot = Arc::new(queue.clone());
        let muted = cx.theme().muted_foreground;
        let hover = cx.theme().foreground.opacity(0.06);
        let mut list = div()
            .id("ordinary.primary.queue.choices")
            .flex()
            .flex_col()
            .min_w_0()
            .max_h(px(210.))
            .overflow_y_scroll();
        if queue.rows.is_empty() {
            list = list.child(
                div()
                    .p_2()
                    .text_sm()
                    .text_color(muted)
                    .child("No prompts queued"),
            );
        }
        for (position, row) in queue.rows.iter().enumerate() {
            let available = ready.get(position).copied().unwrap_or(false);
            let index = position + 1;
            let expanded = ui.queue_menu.as_ref() == Some(&row.id);
            let preview = row.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let status = match row.delivery.as_str() {
                "unknown" => "Delivery unknown · ",
                "sending" => "Sending · ",
                _ if row.mode == "plan" => "Plan · ",
                _ if row.attachments => "Attachments · ",
                _ if row.reviewed_context => "Context · ",
                _ => "",
            };
            let label = format!("{status}{preview}");
            let saved = snapshot.clone();
            let mut card = div()
                .id(format!("ordinary.primary.queue.row.{}", row.id))
                .role(Role::Group)
                .aria_label(format!("Queued prompt {index}"))
                .focusable()
                .tab_stop(true)
                .flex_none()
                .flex()
                .items_center()
                .min_w_0()
                .gap_1()
                .rounded_md()
                .px_1()
                .h(px(35.))
                .hover(move |s| s.bg(hover))
                .focus_visible(|s| s.border_1().border_color(cx.theme().ring))
                .on_key_down(cx.listener(move |v, event: &KeyDownEvent, w, cx| {
                    if disabled || !v.active_message_editor() || v.local_cli.attempt != attempt {
                        return;
                    }
                    if let Some(change) = queue_move(event, w, cx, &saved.rows, position) {
                        v.review_primary_queue(
                            attempt,
                            QueueRequest::Change((*saved).clone(), change),
                            cx,
                        );
                    }
                }));
            let grip = div()
                .id(("ordinary.primary.queue.drag", position))
                .role(Role::Label)
                .aria_label(format!("Drag prompt {index} to reorder"))
                .flex_none()
                .p_1()
                .child(
                    Icon::new(Mark::GripVertical)
                        .size(px(15.))
                        .text_color(muted),
                );
            if !disabled && queue.rows.len() > 1 {
                let drag = ConnectedPromptDrag(snapshot.clone(), position, attempt);
                card = card
                    .child(grip.cursor_pointer().on_drag(drag, |d, _, _, cx| {
                        cx.new(|_| crate::ordinary_startup_view::prompt_queue::PromptDragLabel(d.1))
                    }))
                    .drag_over::<ConnectedPromptDrag>(|s, _, _, cx| {
                        s.bg(cx.theme().primary.opacity(0.17))
                    })
                    .on_drop(cx.listener(move |v, drag: &ConnectedPromptDrag, _, cx| {
                        if drag.2 != attempt {
                            return;
                        }
                        if let Some(change) = drag.0.move_to_position(drag.1, position) {
                            v.review_primary_queue(
                                attempt,
                                QueueRequest::Change((*drag.0).clone(), change),
                                cx,
                            );
                        }
                    }));
            } else {
                card = card.child(grip);
            }
            card = card.child(
                div()
                    .id(("ordinary.primary.queue.item", position))
                    .role(Role::Label)
                    .aria_value(label.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(label),
            );
            let picked = snapshot.clone();
            let id = row.id.clone();
            let revision = row.revision;
            card = card.child(
                Button::new(("ordinary.primary.queue.select", position))
                    .ghost()
                    .compact()
                    .icon(Mark::CornerDownRight)
                    .label(if active { "Steer" } else { "Review" })
                    .tooltip(if !available {
                        "This prompt requires separate review"
                    } else if active {
                        "Use this prompt in the current turn"
                    } else {
                        "Review this queued chat"
                    })
                    .on_activate(
                        disabled || !available,
                        cx.listener(move |v, _, w, cx| {
                            if v.local_cli.attempt != attempt
                                || !v.active_message_editor()
                                || !w.is_window_active()
                                || v.local_cli
                                    .live
                                    .primary
                                    .queue_choices
                                    .as_ref()
                                    .is_none_or(|(q, _)| !picked.same_review(q))
                            {
                                return;
                            }
                            if v.local_cli.live.primary.queue_root.as_ref()
                                != v.local_cli
                                    .live
                                    .owners
                                    .as_ref()
                                    .and_then(|o| o.owned_turn.as_ref())
                            {
                                return;
                            }
                            if active {
                                v.open_prompt_steering(Some(((*picked).clone(), position)), w, cx);
                            } else {
                                v.review_primary_queue(
                                    attempt,
                                    QueueRequest::Select(position, id.clone(), revision),
                                    cx,
                                );
                            }
                        }),
                    ),
            );
            let removal = snapshot.clone();
            let item = row.id.clone();
            let menu = snapshot.clone();
            card = card
                .child(
                    Button::new(("ordinary.primary.queue.remove", position))
                        .ghost()
                        .compact()
                        .icon(Mark::Trash)
                        .tooltip("Delete queued prompt")
                        .accessibility_label(format!("Delete queued prompt {index}"))
                        .on_activate(
                            disabled || !row.removable,
                            cx.listener(move |v, _, _, cx| {
                                v.review_primary_queue(
                                    attempt,
                                    QueueRequest::Change(
                                        (*removal).clone(),
                                        SavedQueueChange::Remove(item.clone()),
                                    ),
                                    cx,
                                );
                            }),
                        ),
                )
                .child(
                    Button::new(("ordinary.primary.queue.more", position))
                        .ghost()
                        .compact()
                        .icon(Mark::Ellipsis)
                        .accessibility_label(format!("More options for prompt {index}"))
                        .tooltip("More options")
                        .on_activate(
                            disabled,
                            cx.listener(move |v, _, _, cx| {
                                if v.local_cli.attempt != attempt || !v.active_message_editor() {
                                    return;
                                }
                                let ui = &mut v.local_cli.live.primary;
                                if ui
                                    .queue_choices
                                    .as_ref()
                                    .is_none_or(|(q, _)| !menu.same_review(q))
                                {
                                    return;
                                }
                                ui.queue_menu = if expanded {
                                    None
                                } else {
                                    Some(menu.rows[position].id.clone())
                                };
                                cx.notify();
                            }),
                        ),
                );
            list = list.child(card);
            if expanded {
                let edit = snapshot.clone();
                let mut options = div().flex().flex_wrap().gap_1().child(
                    Button::new(("ordinary.primary.queue.edit", position))
                        .ghost()
                        .compact()
                        .label("Edit")
                        .on_activate(
                            disabled || !row.editable,
                            cx.listener(move |v, _, w, cx| {
                                if v.local_cli.attempt == attempt
                                    && v.local_cli
                                        .live
                                        .primary
                                        .queue_choices
                                        .as_ref()
                                        .is_some_and(|(q, _)| edit.same_review(q))
                                {
                                    v.edit_connected_prompt((*edit).clone(), position, w, cx);
                                }
                            }),
                        ),
                );
                for (key, label, to) in [
                    (
                        "ordinary.primary.queue.up",
                        "Move up",
                        position.saturating_sub(1),
                    ),
                    ("ordinary.primary.queue.down", "Move down", index),
                ] {
                    let source = snapshot.clone();
                    options = options.child(
                        Button::new((key, position))
                            .ghost()
                            .compact()
                            .label(label)
                            .on_activate(
                                disabled || to == position || to >= queue.rows.len(),
                                cx.listener(move |v, _, _, cx| {
                                    if let Some(change) = source.move_to_position(position, to) {
                                        v.review_primary_queue(
                                            attempt,
                                            QueueRequest::Change((*source).clone(), change),
                                            cx,
                                        );
                                    }
                                }),
                            ),
                    );
                }
                list = list.child(
                    div()
                        .flex_none()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .child(row.text.clone())
                        .child(options),
                );
            }
        }
        let mut panel = div()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded_xl()
            .bg(cx.theme().muted)
            .p_1()
            .child(list);
        if !active {
            let toggle = queue.clone();
            panel = panel.child(
                Button::new("ordinary.primary.queue.enabled")
                    .ghost()
                    .compact()
                    .label(if queue.enabled {
                        "Disable queuing"
                    } else {
                        "Enable queuing"
                    })
                    .on_activate(
                        disabled,
                        cx.listener(move |v, _, _, cx| {
                            v.review_primary_queue(
                                attempt,
                                QueueRequest::Change(
                                    toggle.clone(),
                                    SavedQueueChange::SetEnabled(!toggle.enabled),
                                ),
                                cx,
                            );
                        }),
                    ),
            );
        }
        panel
    }
}
