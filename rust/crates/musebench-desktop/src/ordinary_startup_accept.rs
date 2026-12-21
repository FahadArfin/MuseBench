use musebench_platform::ordinary_profile::{ColdComposerError, SavedPreviewSnapshot};

// Complete only the pane that issued this inspection. A replacement pane may
// already own a different operation by the time the worker returns.
fn finish_checkpoint_inspection(
    current: &mut CheckpointPane, pane: &Arc<AtomicBool>, active: &Arc<AtomicBool>, failed: bool,
) -> bool {
    if !Arc::ptr_eq(&current.live, pane) { return false; }
    current.writing = false;
    if failed && active.load(Ordering::Acquire) {
        current.accept_error = Some((Arc::downgrade(active),
            "The preview or revision changed. Refresh the project files and inspect the page again.".into()));
    }
    true
}
impl OrdinaryStartupView {
    pub(super) fn project_review_controls(
        &self,
        snapshot: Arc<SavedPreviewSnapshot>,
        path: String,
        active: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Div {
        let controls = div().flex().items_center().flex_wrap().gap_2().text_sm();
        if !active.load(Ordering::Acquire) {
            return controls;
        }
        if self.checkpoints.writing {
            return controls.child("Checking the displayed revision…");
        }
        if let Some((key, reason)) = &self.checkpoints.accept_error {
            if key.ptr_eq(&Arc::downgrade(&active)) {
                return controls.child(reason.clone());
            }
        }
        if !snapshot.is_inspected(&path, &active) {
            return controls
                .child(
                    Button::new("ordinary.project.preview.mark")
                        .label("Mark preview inspected")
                        .on_activate(
                            false,
                            cx.listener(move |view, _, w, cx| {
                                if !view.project_preview.active()
                                    || view.closing
                                    || view.opening
                                    || view.background_writes_active()
                                    || view.busy_behind_document(view.local_cli.busy())
                                    || !active.load(Ordering::Acquire)
                                    || !view.checkpoint_owner().is_some_and(|s| {
                                        s.task_id.as_deref().is_some_and(|id| {
                                            snapshot.matches_owner(&s.project_id, id)
                                        })
                                    })
                                {
                                    return;
                                }
                                view.record_inspection(
                                    snapshot.clone(),
                                    path.clone(),
                                    active.clone(),
                                    w,
                                    cx,
                                );
                            }),
                        ),
                )
                .child("Inspection applies only to this view and revision.");
        }
        let controls = controls.child(
            div()
                .id("ordinary.project.preview.inspected")
                .role(Role::Status)
                .aria_label("Preview inspected")
                .child("Preview inspected"),
        );
        if path.is_empty() {
            return controls.child("Open a saved HTML entry page to review a checkpoint.");
        }
        if let Some(reason) = &snapshot.acceptance_block {
            return controls.child(reason.clone());
        }
        let confirming =
            self.checkpoints
                .accept_review
                .as_ref()
                .is_some_and(|(key, page, until)| {
                    key.ptr_eq(&Arc::downgrade(&active)) && page == &path && Instant::now() < *until
                });
        let caption = if confirming {
            format!(
                "Save all reviewed project files at {} as a local checkpoint?",
                &snapshot.revision[..12]
            )
        } else {
            format!(
                "Plan approved · Checks passed · {}",
                &snapshot.revision[..12]
            )
        };
        let mut controls = controls.child(caption).child(
            Button::new("ordinary.project.preview.accept")
                .label(if confirming {
                    "Confirm checkpoint"
                } else {
                    "Accept revision"
                })
                .on_activate(
                    false,
                    cx.listener(move |view, _, w, cx| {
                        if !view.project_preview.active()
                            || !snapshot.is_inspected(&path, &active)
                            || view.closing
                            || view.opening
                            || view.checkpoints.writing
                            || view.background_writes_active()
                            || view.busy_behind_document(view.local_cli.busy())
                            || !view.checkpoint_owner().is_some_and(|s| {
                                s.task_id
                                    .as_deref()
                                    .is_some_and(|id| snapshot.matches_owner(&s.project_id, id))
                            })
                        {
                            return;
                        }
                        let allowed = confirming
                            && view.checkpoints.accept_review.take().is_some_and(
                                |(key, page, until)| {
                                    key.ptr_eq(&Arc::downgrade(&active))
                                        && page == path
                                        && Instant::now() < until
                                },
                            );
                        if !allowed {
                            view.checkpoints.accept_review = Some((
                                Arc::downgrade(&active),
                                path.clone(),
                                Instant::now() + Duration::from_secs(45),
                            ));
                            cx.notify();
                            return;
                        }
                        view.save_reviewed_checkpoint(
                            snapshot.clone(),
                            path.clone(),
                            active.clone(),
                            w,
                            cx,
                        );
                    }),
                ),
        );
        if confirming {
            controls = controls.child(
                Button::new("ordinary.project.preview.cancel-accept")
                    .label("Cancel")
                    .on_activate(
                        false,
                        cx.listener(|view, _, _, cx| {
                            view.checkpoints.accept_review = None;
                            cx.notify();
                        }),
                    ),
            );
        }
        controls
    }

    fn record_inspection(
        &mut self,
        snapshot: Arc<SavedPreviewSnapshot>,
        path: String,
        active: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.checkpoints.accept_review = None;
        self.checkpoints.accept_error = None;
        self.checkpoints.writing = true;
        let pane = self.checkpoints.live.clone();
        let witness = active.clone();
        let op = cx.background_executor().spawn(async move {
            snapshot.mark_inspected(&path, &witness, Instant::now() + Duration::from_secs(25))
        });
        cx.spawn_in(window,async move|view,cx|{
            let result=op.await;
            let _=view.update(cx,|v,cx|{
                if finish_checkpoint_inspection(&mut v.checkpoints, &pane, &active, result.is_err()) {
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    fn save_reviewed_checkpoint(
        &mut self,
        snapshot: Arc<SavedPreviewSnapshot>,
        path: String,
        active: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.checkpoints.writing = true;
        self.checkpoints.live = active.clone();
        self.checkpoints.accept_error = None;
        let witness = active.clone();
        let op = cx.background_executor().spawn(async move {
            snapshot.accept(&path, &witness, Instant::now() + Duration::from_secs(45))
        });
        cx.spawn_in(window,async move|view,cx|{
            let result=op.await;
            let _=view.update_in(cx,|view,w,cx|{
                if !Arc::ptr_eq(&view.checkpoints.live, &active) { return; }
                view.checkpoints.writing=false;
                match result {
                    Ok(_)=>{
                        active.store(false,Ordering::Release);
                        view.checkpoints=CheckpointPane::default();
                        view.stop_project_preview(w,cx);
                        view.read_history(false,w,cx);
                        view.status="Local checkpoint saved. Review it under saved checkpoints.".into();
                    }
                    Err(error)=>{
                        let message=match error {
                            ColdComposerError::Unknown=>"The checkpoint write could not be confirmed. Reopen saved checkpoints before trying again.",
                            _=>"The preview, files or check results changed. Close this preview and review the current revision."
                        };
                        view.status=message.into();
                        view.checkpoints.accept_error=Some((Arc::downgrade(&active),message.into()));
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn stale_inspection_completion_keeps_new_pane_untouched() {
    let mut pane = CheckpointPane::default();
    pane.writing = true;
    let issued = pane.live.clone();
    let active = Arc::new(AtomicBool::new(true));
    pane = CheckpointPane::default();
    pane.writing = true;
    assert!(!finish_checkpoint_inspection(&mut pane, &issued, &active, true));
    assert!(pane.writing);
    assert!(pane.accept_error.is_none());
    let current = pane.live.clone();
    assert!(finish_checkpoint_inspection(&mut pane, &current, &active, true));
    assert!(!pane.writing);
    assert!(pane.accept_error.is_some());
}
