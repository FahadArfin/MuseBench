use super::*;

impl ResponseForm {
    fn answers(&self, cx: &App) -> Option<Vec<InputAnswer>> {
        let PendingRequestBody::Input(questions) = &self.target.request().body else {
            return None;
        };
        if questions.len() != self.questions.len() {
            return None;
        }
        questions
            .iter()
            .zip(&self.questions)
            .map(|(question, field)| {
                let question_id = field.id.clone();
                if question.id != question_id {
                    return None;
                }
                if field.free_text {
                    let text = field.input.read(cx).value().to_string();
                    if text.trim().is_empty() || text.encode_utf16().count() > 500 {
                        return None;
                    }
                    Some(InputAnswer::Text { question_id, text })
                } else if question.multiple {
                    Some(InputAnswer::Multiple {
                        question_id,
                        labels: field.labels.clone(),
                    })
                } else {
                    field.labels.first().map(|label| InputAnswer::Single {
                        question_id,
                        label: label.clone(),
                    })
                }
            })
            .collect()
    }
}

impl OrdinaryStartupView {
    fn retain_question_answers(
        &mut self,
        target: &ReviewedInteractiveRequest,
        next: Option<&ReviewedInteractiveRequest>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live = &mut self.local_cli.live;
        if self.local_cli.running
            || !live.prompts.available(target)
            || !live.owners.as_ref().is_some_and(|o| o.can_respond(target))
            || !w.is_window_active()
            || self.local_cli.uncertain
            || live.close_requested
            || live.stopped.is_some()
            || crate::ordinary_startup_view::native_composition()
            || live.prompts.composing(w, cx)
        {
            return;
        }
        let Some(form) =
            live.prompts.form.as_ref().filter(|f| {
                f.target.same(target) && f.confirm.is_none() && !f.questions.is_empty()
            })
        else {
            return;
        };
        // Switch only to the exact live request the user saw, even if a
        // background update has since reordered the pending list.
        if let Some(other) = next {
            if target.same(other)
                || !matches!(&other.request().body, PendingRequestBody::Input(_))
                || !live.prompts.available(other)
                || !live.owners.as_ref().is_some_and(|o| o.can_respond(other))
            {
                return;
            }
        }
        let mut rows = Vec::new();
        for q in &form.questions {
            let mut text = String::new();
            if q.free_text {
                let value = q.input.read(cx).value();
                if value.encode_utf16().take(501).count() > 500 {
                    return;
                }
                text = value.to_string();
            }
            rows.push(AnswerDraft {
                text,
                labels: q.labels.clone(),
                free_text: q.free_text,
            });
        }
        let keep = rows.iter().any(|q| !q.text.is_empty() || !q.labels.is_empty());
        if keep && live.prompts.drafts.len() >= MAX_ANSWER_DRAFTS
            && !next.is_some_and(|other| live.prompts.drafts.iter().any(|(r, _)| r.same(other)))
        {
            return;
        }
        live.prompts.form = None;
        if let Some(other) = next {
            // Restore the destination first so swapping two drafts needs no
            // extra slot and never evicts a third request.
            self.open_response_form(other.clone(), w, cx);
        }
        let prompts = &mut self.local_cli.live.prompts;
        if keep {
            prompts.drafts.push((target.clone(), rows));
        }
        let selected = next.unwrap_or(target);
        if let Some(index) = prompts.view.as_ref()
            .and_then(|v| v.requests.iter().position(|r| r.same(selected)))
        {
            prompts.page = index / 6;
        }
        cx.notify();
    }

    fn choose_response_option(
        &mut self,
        target: &ReviewedInteractiveRequest,
        index: usize,
        label: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = &mut self.local_cli.live.prompts;
        if self.local_cli.running
            || !pane.available(target)
            || crate::ordinary_startup_view::native_composition()
        {
            return;
        }
        let Some(form) = pane
            .form
            .as_mut()
            .filter(|f| f.target.same(target) && !f.collapsed && f.confirm.is_none())
        else {
            return;
        };
        let PendingRequestBody::Input(questions) = &target.request().body else {
            return;
        };
        let (Some(question), Some(field)) = (questions.get(index), form.questions.get_mut(index))
        else {
            return;
        };
        if field.free_text
            && field
                .input
                .update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
        {
            return;
        }
        if let Some(label) = label {
            if !question.options.iter().any(|o| o.label == label) {
                return;
            }
            if question.multiple {
                if let Some(i) = field.labels.iter().position(|v| v == label) {
                    field.labels.remove(i);
                } else if field.labels.len() < question.max_selections {
                    field.labels.push(label.into());
                }
            } else {
                field.labels = vec![label.into()];
            }
            field.free_text = false;
        } else {
            field.labels.clear();
            field.free_text = true;
            field.input.read(cx).focus_handle(cx).focus(w, cx);
        }
        // Direct button activation need not move keyboard focus in GPUI.
        self.engage_question(target, cx);
        cx.notify();
    }

    fn review_answers(
        &mut self,
        target: &ReviewedInteractiveRequest,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.local_cli.live.prompts.form.as_ref() else {
            return;
        };
        if !form.target.same(target)
            || form.collapsed
            || form.confirm.is_some()
            || crate::ordinary_startup_view::native_composition()
        {
            return;
        }
        if form.questions.iter().any(|q| {
            q.free_text
                && q.input
                    .update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
        }) {
            return;
        }
        if let Some(answers) = form.answers(cx) {
            self.review_response(
                target,
                "Send these answers".into(),
                PendingResponseAction::Answer { answers },
                cx,
            );
        }
    }

    pub(in crate::ordinary_startup_view::local_cli::connected) fn connected_prompt_controls(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let live = &self.local_cli.live;
        let busy = self.local_cli.running;
        panel = panel.child(
            Button::new("ordinary.saved.muse.pending.refresh")
                .label("Read pending requests")
                .on_activate(busy, cx.listener(|this, _, _, cx| this.refresh_pending(cx))),
        );
        let Some(view) = &live.prompts.view else {
            return panel;
        };
        let Some(form) = &live.prompts.form else {
            if view.awaiting > 0 {
                panel = panel.child(format!(
                    "Waiting for Muse to reissue {} saved requests.",
                    view.awaiting
                ));
            }
            if view.requests.is_empty() && view.awaiting == 0 {
                return panel.child("No pending requests.");
            }
            for (index, target) in view
                .requests
                .iter()
                .enumerate()
                .skip(live.prompts.page * 6)
                .take(6)
            {
                let mut label = match &target.request().body {
                    PendingRequestBody::Approval(p) => format!("Review approval · {}", p.tool),
                    PendingRequestBody::Input(q) => format!(
                        "Review questions · {}",
                        q.first().map_or("Muse", |q| q.header.as_str())
                    ),
                };
                if live.prompts.available(target)
                    && live.prompts.drafts.iter().any(|(r, _)| r.same(target))
                {
                    label.push_str(" · unsent answers");
                }
                if let Some(reason) = live.prompts.barrier(target) {
                    panel = panel.child(
                        div()
                            .id(SharedString::from(format!("pending.receipt.{index}")))
                            .role(Role::Status)
                            .aria_label(reason)
                            .child(reason),
                    );
                }
                let target = target.clone();
                panel = panel.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.saved.muse.pending.open.{index}"
                    )))
                    .label(label)
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, w, cx| {
                            this.open_response_form(target.clone(), w, cx)
                        }),
                    ),
                );
            }
            if live.prompts.page > 0 {
                panel = panel.child(
                    Button::new("ordinary.saved.muse.pending.previous")
                        .label("Previous requests")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                let p = &mut this.local_cli.live.prompts.page;
                                *p = p.saturating_sub(1);
                                cx.notify();
                            }),
                        ),
                );
            }
            if (live.prompts.page + 1) * 6 < view.requests.len() {
                panel = panel.child(
                    Button::new("ordinary.saved.muse.pending.next")
                        .label("More requests")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.local_cli.live.prompts.page += 1;
                                cx.notify();
                            }),
                        ),
                );
            }
            return panel;
        };
        let target = &form.target;
        let barrier = live.prompts.barrier(target);
        let readonly =
            barrier.is_some() || !live.owners.as_ref().is_some_and(|o| o.can_respond(target));
        let disabled = busy || readonly;
        panel = panel.child(format!(
            "Session {} · turn {} · request {}",
            target.session_id(),
            target.turn_id(),
            target.request_id()
        ));
        if let Some(reason) = barrier {
            panel = panel.child(reason);
        } else if readonly {
            panel =
                panel.child("Read only. The saved chat could not confirm ownership of this turn.");
        }
        if let Some(slot) = &form.import {
            return self.answer_import_panel(panel, slot, cx);
        }
        if let Some((label, action)) = &form.confirm {
            panel = panel.child(label.clone());
            // Present the reviewed values again before recording the user's single-use decision.
            if let PendingResponseAction::Answer { answers } = action {
                if let PendingRequestBody::Input(q) = &target.request().body {
                    for (index, (item, answer)) in q.iter().zip(answers).enumerate() {
                        let value = match answer {
                            InputAnswer::Single { label, .. } => {
                                format!("Selected option · {label:?}")
                            }
                            InputAnswer::Multiple { labels, .. } => {
                                format!("Selected options · {labels:#?}")
                            }
                            InputAnswer::Text { text, .. } => format!("Written answer\n{text}"),
                        };
                        let summary = format!("{}\n{value}", item.question);
                        panel = panel.child(div()
                            .id(SharedString::from(format!("pending.answer.review.{index}")))
                            .role(Role::Group)
                            .aria_label(summary.clone())
                            .child(summary));
                    }
                }
            }
            let reviewed = target.clone();
            panel = panel
                .child(
                    Button::new("ordinary.saved.muse.response.confirm")
                        .label("Confirm response")
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, _, cx| {
                                this.send_reviewed_response(&reviewed, cx)
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.muse.response.edit")
                        .label("Back to request")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                if let Some(form) = this.local_cli.live.prompts.form.as_mut() {
                                    form.confirm = None;
                                }
                                cx.notify();
                            }),
                        ),
                );
        } else {
            match &target.request().body {
                PendingRequestBody::Approval(p) => {
                    panel = panel
                        .child(format!("Tool · {}", p.tool))
                        .child(format!("Subject · {}", p.subject))
                        .child(format!("Requested arguments · {}", p.args));
                    if !p.approval_allowed {
                        panel = panel
                            .child("Muse supplied incomplete details. Approval is unavailable. If a deny or abort choice is offered, you can review it. Otherwise inspect the session or reconnect before taking further action.");
                    }
                    for (index, choice) in p.choices.iter().enumerate() {
                        let action = PendingResponseAction::Choice {
                            choice_id: choice.choice_id.clone(),
                        };
                        let label = format!("{} · {} (once)", choice.label, choice.decision);
                        if let Some(preview) = &choice.rule_preview {
                            panel = panel.child(format!("{} · {preview}", choice.label));
                        }
                        let locked = disabled || !target.allows(&action);
                        let reviewed = target.clone();
                        panel = panel.child(
                            Button::new(SharedString::from(format!(
                                "ordinary.saved.muse.approval.{index}"
                            )))
                            .label(label.clone())
                            .on_activate(
                                locked,
                                cx.listener(move |this, _, _, cx| {
                                    this.review_response(
                                        &reviewed,
                                        label.clone(),
                                        action.clone(),
                                        cx,
                                    )
                                }),
                            ),
                        );
                    }
                    let reviewed = target.clone();
                    if view
                        .requests
                        .first()
                        .is_some_and(|r| r.request() == target.request())
                        && target.allows(&PendingResponseAction::DenyAndClose)
                    {
                        panel = panel.child(
                            Button::new("ordinary.saved.muse.approval.deny-close")
                                .label("Deny and close request")
                                .on_activate(
                                    disabled,
                                    cx.listener(move |this, _, _, cx| {
                                        this.review_response(
                                            &reviewed,
                                            "Deny and close this request".into(),
                                            PendingResponseAction::DenyAndClose,
                                            cx,
                                        )
                                    }),
                                ),
                        );
                    }
                }
                PendingRequestBody::Input(questions) => {
                    let Some((focus, _)) = &form.input_focus else {
                        return panel;
                    };
                    let reviewed = target.clone();
                    let collapsed = form.collapsed;
                    panel = panel.child(
                        Button::new("ordinary.saved.muse.input.collapse")
                            .label(if collapsed {
                                "Expand questions"
                            } else {
                                "Collapse questions"
                            })
                            .on_activate(
                                busy,
                                cx.listener(move |this, _, w, cx| {
                                    let prompts = &mut this.local_cli.live.prompts;
                                    if this.local_cli.running
                                        || !prompts.has(&reviewed)
                                        || crate::ordinary_startup_view::native_composition()
                                        || prompts.composing(w, cx)
                                    {
                                        return;
                                    }
                                    if let Some(form) = prompts.form.as_mut().filter(|f| {
                                        f.target.same(&reviewed)
                                            && f.confirm.is_none()
                                            && f.collapsed == collapsed
                                    }) {
                                        form.collapsed = !collapsed;
                                        cx.notify();
                                    }
                                }),
                            ),
                    );
                    if !collapsed {
                        let source_target = target.clone();
                        let raw = form.raw_questions;
                        panel = panel.child(
                            Button::new("ordinary.saved.muse.input.source")
                                .label(if raw {
                                    "Show formatted questions"
                                } else {
                                    "Show question source"
                                })
                                .on_activate(
                                    busy,
                                    cx.listener(move |this, _, _, cx| {
                                        let prompts = &mut this.local_cli.live.prompts;
                                        if this.local_cli.running || !prompts.has(&source_target) {
                                            return;
                                        }
                                        if let Some(form) = prompts.form.as_mut().filter(|f| {
                                            f.target.same(&source_target)
                                                && f.confirm.is_none()
                                                && !f.collapsed
                                                && f.raw_questions == raw
                                        }) {
                                            form.raw_questions = !raw;
                                            cx.notify();
                                        }
                                    }),
                                ),
                        );
                        let shortcut = target.clone();
                        let mut group = div()
                            .id("ordinary.saved.muse.input.form")
                            .capture_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                                let key = &e.keystroke;
                                if key.key != "enter"
                                    || !(key.modifiers.control || key.modifiers.platform)
                                    || key.modifiers.alt
                                    || key.modifiers.shift
                                {
                                    return;
                                }
                                cx.stop_propagation();
                                if crate::ordinary_startup_view::native_composition()
                                    || this.local_cli.live.prompts.composing(w, cx)
                                {
                                    return;
                                }
                                w.prevent_default();
                                if !e.is_held && !disabled && w.is_window_active() {
                                    this.review_answers(&shortcut, w, cx);
                                }
                            }))
                            .role(Role::Group)
                            .aria_label("Muse question")
                            .track_focus(focus)
                            .flex()
                            .flex_col()
                            .gap_2();
                        for (index, (q, field)) in questions.iter().zip(&form.questions).enumerate()
                        {
                            group = group.child(format!(
                                "Question {} of {} · {}",
                                index + 1,
                                questions.len(),
                                q.header
                            ));
                            // Only the body is formatted. Option labels and confirmation
                            // text are literal values from the same request revision.
                            group = if form.raw_questions {
                                group.child(q.question.clone())
                            } else {
                                let id = SharedString::from(format!(
                                    "ordinary.saved.question.body.{}.{}",
                                    field.input.entity_id(),
                                    target.revision()
                                ));
                                group.child(div().w_full().min_w_0().child(
                                    crate::ordinary_safe_markdown::view(
                                        id,
                                        q.question.clone().into(),
                                    ),
                                ))
                            };
                            if q.multiple {
                                group = group.child(format!(
                                    "Select {} to {} options or write an answer. {} selected.",
                                    q.min_selections,
                                    q.max_selections,
                                    field.labels.len()
                                ));
                            }
                            for (i, option) in q.options.iter().enumerate() {
                                let checked =
                                    !field.free_text && field.labels.contains(&option.label);
                                let label = option.label.clone();
                                let mut caption = if checked {
                                    format!("{label} (selected)")
                                } else {
                                    label.clone()
                                };
                                if let Some(description) = &option.description {
                                    caption.push_str(" · ");
                                    caption.push_str(description);
                                }
                                let reviewed = target.clone();
                                let full = q.multiple
                                    && !field.free_text
                                    && !checked
                                    && field.labels.len() >= q.max_selections;
                                group = group.child(
                                    Button::new(SharedString::from(format!(
                                        "ordinary.saved.muse.input.{index}.{i}"
                                    )))
                                    .label(caption)
                                    .on_activate(
                                        disabled || full,
                                        cx.listener(move |this, _, w, cx| {
                                            this.choose_response_option(
                                                &reviewed,
                                                index,
                                                Some(&label),
                                                w,
                                                cx,
                                            )
                                        }),
                                    ),
                                );
                            }
                            let reviewed = target.clone();
                            group = group.child(
                                Button::new(SharedString::from(format!(
                                    "ordinary.saved.muse.input.write.{index}"
                                )))
                                .label("Write an answer")
                                .on_activate(
                                    disabled || field.free_text,
                                    cx.listener(move |this, _, w, cx| {
                                        this.choose_response_option(&reviewed, index, None, w, cx)
                                    }),
                                ),
                            );
                            if field.free_text {
                                group = group.child(
                                    Textarea::new(&field.input)
                                        .aria_label(format!(
                                            "Write an answer · {} · {}",
                                            q.header, q.question
                                        ))
                                        .disabled(disabled),
                                );
                                let units = field.input.read(cx).value().encode_utf16().count();
                                let editor = field.input.entity_id();
                                group = group.child(Button::new(("pending.answer.import", index))
                                    .label("Preview text from a file…")
                                    .on_activate(disabled || units >= 499, cx.listener(move |this, _, w, cx| {
                                        this.choose_answer_text(index, editor, w, cx);
                                    })))
                                    .child("Choose one local UTF-8 .txt or .md file (up to 8,000 bytes). Preview its text before inserting it. The combined answer, including existing text and any added line break, has a limit of 500 UTF-16 units. The selected file, filename and path stay local. Review and confirm separately to send the answer text to Muse.");
                                group = group.child(if units > 500 {
                                format!("Answer too long ({units}/500). Shorten it to review. Some symbols count twice.")
                            } else {
                                format!("{units}/500 · Some symbols count twice")
                            });
                            }
                        }
                        group = group.child("Ctrl+Enter opens review. Confirm separately to send.");
                        let ready = form.answers(cx).is_some_and(|answers| {
                            target.allows(&PendingResponseAction::Answer { answers })
                        });
                        let reviewed = target.clone();
                        group = group.child(
                            Button::new("ordinary.saved.muse.input.review")
                                .label("Review answers")
                                .on_activate(
                                    disabled || !ready,
                                    cx.listener(move |this, _, w, cx| {
                                        this.review_answers(&reviewed, w, cx)
                                    }),
                                ),
                        );
                        let reviewed = target.clone();
                        group = group.child(
                            Button::new("ordinary.saved.muse.input.cancel")
                                .label("Cancel input request")
                                .on_activate(
                                    disabled,
                                    cx.listener(move |this, _, _, cx| {
                                        this.engage_question(&reviewed, cx);
                                        this.review_response(
                                            &reviewed,
                                            "Cancel this input request".into(),
                                            PendingResponseAction::CancelInput,
                                            cx,
                                        )
                                    }),
                                ),
                        );
                        panel = panel.child(group);
                    }
                }
            }
        }
        let input = !form.questions.is_empty();
        if input && !readonly && form.confirm.is_none() {
            let changed = form.questions.iter().any(|q| {
                !q.labels.is_empty() || (q.free_text && !q.input.read(cx).value().is_empty())
            });
            let full = changed && live.prompts.drafts.len() >= MAX_ANSWER_DRAFTS;
            let overlong = form.questions.iter().any(|q| {
                q.free_text && q.input.read(cx).value().encode_utf16().take(501).count() > 500
            });
            let choices: Vec<_> = view.requests.iter().filter(|r| {
                matches!(&r.request().body, PendingRequestBody::Input(_))
                    && live.prompts.available(r)
                    && live.owners.as_ref().is_some_and(|o| o.can_respond(r))
            }).collect();
            if let Some(pos) = choices.iter().position(|r| r.same(target)).filter(|_| choices.len() > 1) {
                let status = format!("Question request {} of {}", pos + 1, choices.len());
                panel = panel.child(div().id("pending.question.position").role(Role::Status)
                    .aria_label(status.clone()).child(status));
                for (id, direction, position) in [
                    ("pending.question.previous", "Previous", pos.checked_sub(1)),
                    ("pending.question.next", "Next", Some(pos + 1)),
                ] {
                    let Some(&other) = position.and_then(|i| choices.get(i)) else { continue; };
                    let PendingRequestBody::Input(list) = &other.request().body else { continue; };
                    let header = list.first().map_or("Muse", |q| q.header.as_str());
                    let saved = live.prompts.drafts.iter().any(|(r, _)| r.same(other));
                    let caption = format!("{direction} questions · {header}{}",
                        if saved { " · unsent answers" } else { "" });
                    let reviewed = target.clone();
                    let destination = other.clone();
                    panel = panel.child(Button::new(id).label(caption)
                        .on_activate(busy || overlong || (full && !saved),
                            cx.listener(move |this, _, w, cx| {
                                this.retain_question_answers(&reviewed, Some(&destination), w, cx);
                            })));
                }
            }
            let reviewed = target.clone();
            panel = panel.child(if full {
                "Six requests already have unsent answers. Finish or discard one to keep another."
            } else if overlong {
                "Shorten the written answers before keeping this draft."
            } else {
                "Switching questions keeps your answers in memory until the request or connection closes."
            }).child(Button::new("ordinary.saved.muse.pending.keep")
                .label("Keep answers and return")
                .on_activate(busy || full || overlong, cx.listener(move |this, _, w, cx| {
                    this.retain_question_answers(&reviewed, None, w, cx);
                })));
        }
        let reviewed = target.clone();
        panel.child(
            Button::new("ordinary.saved.muse.pending.back")
                .label(if input {
                    "Discard answers and return"
                } else {
                    "Return to requests"
                })
                .on_activate(
                    busy,
                    cx.listener(move |this, _, w, cx| {
                        let prompts = &mut this.local_cli.live.prompts;
                        if this.local_cli.running
                            || !prompts
                                .form
                                .as_ref()
                                .is_some_and(|f| f.target.same(&reviewed))
                            || crate::ordinary_startup_view::native_composition()
                            || prompts.composing(w, cx)
                        {
                            return;
                        }
                        prompts.form = None;
                        cx.notify();
                    }),
                ),
        )
    }
}
