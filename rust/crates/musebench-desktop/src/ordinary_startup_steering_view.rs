use super::*;
use musebench_core::work::document::js_whitespace;

fn correction_page_for_review<T>(expected_review: &Arc<T>, current_review: &Arc<T>,
    expected_choice: &Arc<()>, current_choice: &Arc<()>, next: usize) -> Option<usize> {
    steering_choice_current(expected_review, current_review, expected_choice, current_choice).then_some(next)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn correction_page_event_cannot_change_a_new_review_or_choice() {
    let review = Arc::new(());
    let choice = Arc::new(());
    assert_eq!(correction_page_for_review(&review, &review, &choice, &choice, 2), Some(2));
    assert_eq!(correction_page_for_review(&review, &Arc::new(()), &choice, &choice, 2), None);
    assert_eq!(correction_page_for_review(&review, &review, &choice, &Arc::new(()), 2), None);
}

impl OrdinaryStartupView {
    fn choose_correction(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.local_cli.running {
            return;
        }
        let Some(form) = self.local_cli.live.steering.form.as_mut() else {
            return;
        };
        if !form.review.can_steer {
            return;
        }
        form.choice = {
            if form
                .input
                .update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
            {
                return;
            }
            let text = form.input.read(cx).value().to_string();
            if text.trim_matches(js_whitespace).is_empty() || text.contains('\0') || text.encode_utf16().count() > 16000
            {
                return;
            }
            Some(SteeringSource::Correction(text))
        };
        form.choice_token = Arc::new(());
        form.page = 0;
        cx.notify();
    }

    pub(in crate::ordinary_startup_view::local_cli::connected) fn steering_controls(
        &self,
        cx: &mut Context<Self>,
    ) -> Div {
        let busy = self.local_cli.running;
        let live = &self.local_cli.live;
        if !live
            .owners
            .as_ref()
            .is_some_and(|o| !o.needs_recovery && o.owned_turn.is_some())
        {
            return div();
        }
        let Some(form) = &live.steering.form else {
            return div().child(
                Button::new("ordinary.saved.muse.correction.open")
                    .label("Correct the active turn…")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, w, cx| this.open_steering(w, cx)),
                    ),
            );
        };
        let mut panel = div().flex().flex_col().gap_2().child(format!(
            "Correction for active turn {}",
            form.review.turn_id
        ));
        if let Some(choice) = &form.choice {
            let text = match choice {
                SteeringSource::Correction(text) => text.as_str(),
                SteeringSource::ReviewedAnnotations => {
                    let Some((_, prepared, count, matches_draft)) = form.review.annotated_correction() else {
                        return panel;
                    };
                    if let Some(request) = form.review.annotation_default_request() {
                        panel = panel.child(format!("With no typed correction, Muse will receive “{request}”"));
                    }
                    panel = panel
                        .child(format!("Saved page annotations · {count}"))
                        .child("Muse will receive the page addresses, selected elements and text, captured styles, and your requested changes. The full request below also includes saved instructions and applicable chat objectives.")
                        .child(if matches_draft {
                            "If Muse accepts, the matching saved draft will be cleared only if it is unchanged."
                        } else {
                            "The saved draft differs from this request and will stay in this chat."
                        });
                    prepared
                }
                SteeringSource::QueueHead => {
                    let Some(q) = &form.review.queue_head else {
                        return panel;
                    };
                    panel = panel
                        .child(format!("Queued prompt {} · revision {}", form.review.queue_position() + 1, q.revision))
                        .child(q.text.clone());
                    for file in &q.files {
                        panel = panel.child(format!("Selected file · {file}"));
                    }
                    for (i, name) in q.image_names.iter().enumerate() {
                        let line = format!("Screenshot {} · {name}", i + 1);
                        panel = panel.child(div().id(("ordinary.saved.muse.correction.image", i))
                            .role(Role::Label).aria_value(line.clone()).child(line));
                    }
                    for (i, page) in q.annotation_pages.iter().enumerate() {
                        let line = format!("Page annotation {} · {page}", i + 1);
                        panel = panel.child(div().id(("ordinary.saved.muse.correction.annotation", i))
                            .role(Role::Label).aria_value(line.clone()).child(line));
                    }
                    if let Some(revision) = &q.source_revision {
                        panel = panel.child(format!("Source revision {revision}"));
                    }
                    q.prepared.as_str()
                }
            };
            let pages = text.chars().count().div_ceil(2000);
            let page = form.page.min(pages.saturating_sub(1));
            panel = panel.child(
                text.chars()
                    .skip(page * 2000)
                    .take(2000)
                    .collect::<String>(),
            );
            if pages > 1 {
                panel = panel.child(format!(
                    "Prepared correction · page {} of {pages}",
                    page + 1
                ));
                for (show, next, id, label) in [
                    (
                        page > 0,
                        page.saturating_sub(1),
                        "ordinary.saved.muse.correction.previous",
                        "Previous page",
                    ),
                    (
                        page + 1 < pages,
                        page + 1,
                        "ordinary.saved.muse.correction.next",
                        "Next page",
                    ),
                ] {
                    if show {
                        let page_review = form.review.clone();
                        let page_choice = form.choice_token.clone();
                        panel = panel.child(Button::new(id).label(label).on_activate(
                            busy,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(form) = this.local_cli.live.steering.form.as_mut() {
                                    if let Some(page) = correction_page_for_review(
                                        &page_review, &form.review, &page_choice, &form.choice_token, next) {
                                        form.page = page;
                                    }
                                }
                                cx.notify();
                            }),
                        ));
                    }
                }
            }
            let reviewed = form.review.clone();
            let choice_token = form.choice_token.clone();
            let back_review = reviewed.clone();
            let back_choice = choice_token.clone();
            panel = panel
                .child(
                    Button::new("ordinary.saved.muse.correction.confirm")
                        .label("Send reviewed correction")
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, w, cx| this.confirm_correction(&reviewed, &choice_token, w, cx)),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.muse.correction.back")
                        .label("Back to correction")
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(form) = this.local_cli.live.steering.form.as_mut().filter(|form|
                                    steering_choice_current(&back_review, &form.review, &back_choice, &form.choice_token)) {
                                    form.choice = None;
                                    form.choice_token = Arc::new(());
                                    form.page = 0;
                                }
                                cx.notify();
                            }),
                        ),
                );
        } else {
            let text = form.input.read(cx).value();
            let too_long = text.encode_utf16().take(16001).count() > 16000;
            let blank = text.trim_matches(js_whitespace).is_empty();
            let invalid = too_long || text.contains('\0');
            panel = panel
                .child(
                    Textarea::new(&form.input)
                        .aria_label("Correction for the active Muse turn")
                        .disabled(busy),
                )
                .child(
                    Button::new("ordinary.saved.muse.correction.review")
                        .label("Review text only")
                        .on_activate(
                            busy || invalid || blank,
                            cx.listener(|this, _, w, cx| this.choose_correction(w, cx)),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.muse.correction.annotations")
                        .label(if blank {
                            "Review saved page annotations only…"
                        } else {
                            "Review with saved page annotations…"
                        })
                        .on_activate(
                            busy || invalid,
                            cx.listener(|this, _, w, cx| this.review_annotated_correction(w, cx)),
                        ),
                )
                .child("For files or screenshots, review a queued prompt that includes them. Staged recent excerpts require a separate turn.");
            if too_long {
                panel = panel.child("Corrections support up to 16,000 UTF-16 units.");
            }
            for (position, row) in form.review.queue_choices() {
                let preview: String = row.text.chars().take(100).map(|ch| if ch.is_control() { ' ' } else { ch }).collect();
                let label = if position == 0 {
                    format!("Review the first queued prompt as a correction · revision {}", row.revision)
                } else {
                    format!("Review queued prompt {} as a correction · revision {}", position + 1, row.revision)
                };
                panel = panel.child(div().id(("ordinary.saved.muse.correction.preview", position))
                    .role(Role::Label).aria_value(preview.clone()).child(preview))
                    .child(Button::new(("ordinary.saved.muse.correction.queue", position))
                        .label(label)
                        .on_activate(
                            busy || !text.is_empty(),
                            cx.listener(move |this, _, w, cx| this.review_queued_correction(position, w, cx)),
                        ),
                );
            }
            if !text.is_empty() && form.review.queue_choices().next().is_some() {
                panel = panel.child("Clear the typed correction to choose a queued prompt.");
            }
        }
        let close_review=form.review.clone();
        let close_choice=form.choice_token.clone();
        let close_input=form.input.clone();
        let close_text=form.input.read(cx).value().to_string();
        panel.child(
            Button::new("ordinary.saved.muse.correction.close")
                .label("Discard correction and close")
                .on_activate(
                    busy,
                    cx.listener(move |this, _, w, cx| {
                        let valid=this.local_cli.live.steering.form.as_ref().is_some_and(|current| {
                            steering_choice_current(&close_review,&current.review,&close_choice,&current.choice_token)
                                && current.input==close_input && current.input.read(cx).value().as_ref()==close_text.as_str()
                                && !current.input.update(cx,|input,cx|input.marked_text_range(w,cx).is_some())
                        });
                        if valid && !this.local_cli.running {this.local_cli.live.steering.form = None;}
                        cx.notify();
                    }),
                ),
        )
    }
}
