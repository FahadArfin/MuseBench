use super::*;

fn retire_live_editor(cli: &mut LocalCli, cx: &App) {
    if let Some((origin, text)) = cli.live.primary.disconnected_text(cx) {
        if let Some(owner) = cli.owner.clone() {
            cli.disconnect_draft = Some(Arc::new(disconnected_text::Draft::new(owner, origin, text)));
        }
    }
    cli.live = Live::default();
}

// The connection attempt is unique within this window. Timers and completion
// callbacks resolve that same owner even after the selected chat has changed.
fn drain(cli: &mut LocalCli, owners: &Owners) -> bool {
    let mut changed = false;
    if !owners.peer.opened().resume_summary.queued.is_empty() {
        let queue = owners.peer.restored_queue();
        if queue != cli.live.restored_queue {
            cli.live.restored_queue = queue;
            changed = true;
        }
    }
    for _ in 0..16 {
        let Some(event) = owners.peer.try_event() else {
            break;
        };
        changed = true;
        match event {
            InteractiveMspEvent::Children(children) => {
                let live = &mut cli.live;
                live.workflow_pages.retain(|id, anchor| children.iter().any(|c|
                    &c.item_id == id && anchor.current(c)
                ));
                live.observed_history.observe(&children);
                live.children = children;
                live.departments.retain(|(parent,id),_|live.children.iter().any(|child|child.parent_session==*parent && child.item_id==*id));
                let floors = view::child_overview::floors(live);
                let selected=live.office_selection.as_ref().and_then(|(p,id)|live.children.iter().position(|child|child.parent_session==*p && child.item_id==*id));
                live.page=selected.and_then(|i|floors.iter().position(|f|f.indices.contains(&i)))
                    .unwrap_or_else(||live.page.min(floors.len().saturating_sub(1)));
                if live.inspection.as_ref().is_some_and(|(id, rev, details)| {
                    !live.children.iter().any(|row| {
                        &row.item_id == id && row.revision == *rev
                            && row.child_session.as_deref() == Some(details.session_id.as_str())
                    })
                }) {
                    live.inspection = None;
                }
                if live
                    .child_text
                    .as_ref()
                    .is_some_and(|draft| !draft.is_current(&live.children))
                {
                    live.child_text = None;
                    cli.notice =
                        "The child changed. Review its current state before sending a message."
                            .into();
                }
                if live.read_review.as_ref().is_some_and(|(id, rev, action)| {
                    !live.children.iter().any(|row| {
                        &row.item_id == id && row.revision == *rev && row.allows_control(action)
                    })
                }) {
                    live.read_review = None;
                }
            }
            InteractiveMspEvent::Turn(update) => cli.live.primary.observe(update),
            InteractiveMspEvent::ResumedTurn(update)=>cli.live.resumed.receive(update),
            InteractiveMspEvent::ContextUsage(view)=>cli.live.usage.pending=Some(view),
            InteractiveMspEvent::NativeRetry(view) => cli.live.retry=Some(view),
            InteractiveMspEvent::Pending(view) => {
                cli.live.steering.observe_turn(&view);
                cli.live.prompts.update(view);
            }
            InteractiveMspEvent::ForkCreated(reply) => cli.live.fork_events.push_back(reply),
            // A late release cannot publish a child after local confirmation was lost.
            InteractiveMspEvent::ForkReleased(_) => {}
            InteractiveMspEvent::Compaction(v) => cli.live.compaction.observe(v),
            InteractiveMspEvent::Steering(reply) => cli.live.steering.receive(reply),
            InteractiveMspEvent::PendingResponse(reply) => {
                if reply.status() == "settled" && reply.outcome() == Some("answered") {
                    cli.live.history_dirty = true;
                }
                cli.live.prompts.receive(reply)
            }
            InteractiveMspEvent::Closed(result) => cli.live.stopped = Some(result),
            InteractiveMspEvent::ReadResult(reply) => {
                let replies = &mut cli.live.replies;
                if !replies
                    .iter()
                    .any(|r| r.command_id == reply.command_id && r.status == reply.status)
                {
                    replies.push_back(reply);
                }
            }
        }
    }

    changed
}

impl OrdinaryStartupView {
    pub(super) fn receive_session_events(
        &mut self,
        attempt: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let navigating = self.navigation.writing;
        let allow_review = self.tool_review_available(attempt) && w.is_visible();
        let Some(cli) = self.connection_runtime_mut(attempt) else {
            return false;
        };
        let Some(owner) = cli.live.owners.clone() else {
            return false;
        };
        let changed = drain(cli, &owner);
        let available = allow_review && !cli.live.close_requested && !cli.live.prompts.has_pending()
            && cli.live.stopped.is_none() && !cli.uncertain;
        let (image_changed, browser_request) = cli.live.images.poll(&owner, available);
        let changed = image_changed || changed;
        let changed = cli.live.desktop.poll(&owner, available) || changed;
        let running = cli.running;
        #[cfg(feature = "standalone")]
        if let Some(request) = browser_request {
            self.offer_browser_request(request, w, cx);
        }
        #[cfg(not(feature = "standalone"))]
        drop(browser_request);
        if running || navigating {
            if changed {
                cx.notify();
            }
            return true;
        }
        if self.local_cli.attempt == attempt && !self.local_cli.live.close_requested
            && self.local_cli.live.stopped.is_none()
        {
            if let Some(receipt) = self.local_cli.live.mobile_stop.take() {
                if let Err(reason) = self.mobile_stop(receipt.clone(), w, cx) {
                    receipt.failed(reason);
                } else {
                    return true;
                }
            }
        }
        if self.reconcile_primary(attempt,cx) || self.reconcile_resumed(attempt,cx) || self.reconcile_usage(attempt,cx) || self.reconcile_native_fork(attempt, cx)
            || self.reconcile_compaction(attempt, cx)
            || self.reconcile_corrections(attempt, cx)
            || self.reconcile_prompt_replies(attempt, cx)
            || self.check_prompt_receipts(attempt, cx)
        {
            return true;
        }
        let Some(cli) = self.connection_runtime_mut(attempt) else {
            return false;
        };
        if !cli.live.replies.is_empty() {
            self.reconcile_child_replies(attempt, cx);
            return true;
        }
        if let Some(stopped) = cli.live.stopped.take() {
            let latest=cli.live.usage.pending.take();
            cli.running = true;
            let job = cx
                .background_executor()
                .spawn(async move { owner.finalize_context(latest) });
            cx.spawn_in(w, async move |this, cx| {
                let saved = job.await;
                let _ = this.update_in(cx, |this, w, cx| {
                    this.settle_connection(attempt, Some(stopped), saved, w, cx)
                });
            })
            .detach();
            return false;
        }
        if self.local_cli.attempt == attempt
            && self.local_cli.live.history_dirty
            && !self.workspace_read_pending()
            && !self.closing
        {
            self.local_cli.live.history_dirty = false;
            self.fetch_history_page(false, None, w, cx);
        }
        if changed {
            cx.notify();
        }
        true
    }
    pub(super) fn settle_connection(
        &mut self,
        attempt: u64,
        result: Option<InteractiveClose>,
        saved: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = self.local_cli.attempt == attempt;
        let Some(cli) = self.connection_runtime_mut(attempt) else {
            return;
        };
        let mobile_stop = cli.live.mobile_stop.take();
        let after_disconnect = cli.live.after_disconnect.take();
        let clean = saved && result.as_ref().is_some_and(|r| r.clean_exit && r.cleanup_confirmed);
        retire_live_editor(cli, cx);
        cli.last_completed = None;
        cli.running = false;
        cli.uncertain = !saved || !result.as_ref().is_some_and(|r| r.cleanup_confirmed);
        if let Some(receipt) = mobile_stop {
            if cli.uncertain { receipt.unknown(); } else { receipt.completed(); }
        }
        cli.navigation = None;
        cli.notice=match result{
            Some(r) if r.clean_exit && r.cleanup_confirmed=>"Muse disconnected. The saved session can be resumed.",
            Some(r) if r.cleanup_confirmed=>"The Muse connection ended unexpectedly. Its processes have exited.",
            _=>"Windows could not confirm Muse shutdown. Reopen the workspace to check its saved connection.",
        }.into();
        if !saved {
            cli.notice.push_str(" Saved context recovery needs review.");
        }
        let recovered = cli.disconnect_draft.is_some();
        if selected && !self.navigation.writing {
            self.read_history(false, w, cx);
            self.discard_and_reload_composer(w, cx);
        }
        if let Some((close_window, restrict)) = after_disconnect.filter(|_| selected && !recovered) {
            if let Some((target, id)) = restrict {
                if clean && !self.closing && self.cli_target().as_ref() == Some(&target) {
                    self.local_cli.previous_session = Some((id, Instant::now() + Duration::from_secs(120)));
                    self.local_cli.expanded = true;
                    self.local_cli.review = Some((target, Check::SwitchAccess));
                    self.local_cli.notice = "Muse disconnected. Review the saved link before starting restricted access.".into();
                }
            }
            if close_window && self.allow_native_close(w, cx) {
                w.remove_window();
                return;
            }
        }
        cx.notify();
    }
    pub(in crate::ordinary_startup_view::local_cli) fn close_parked_sessions(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        for attempt in self.parked_connections() {
            self.close_background_connection(attempt, cx);
        }
    }
    pub(in crate::ordinary_startup_view::local_cli) fn close_background_connection(
        &mut self,
        attempt: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(cli) = self.connection_runtime_mut(attempt) else {
            return;
        };
        if cli.running || cli.live.close_requested {
            return;
        }
        let Some(owner) = cli.live.owners.clone() else {
            return;
        };
        cli.running = true;
        cli.live.close_requested = true;
        cli.notice = "Disconnecting Muse…".into();
        let job = cx.background_executor().spawn(async move {
            owner
                .peer
                .close(Instant::now() + Duration::from_secs(8))
                .ok()
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(cli) = this.connection_runtime_mut(attempt) {
                    cli.running = false;
                    // close() signals process exit before the producer queues Closed.
                    // Only the watcher's FIFO drain may publish a terminal receipt.
                    if result.is_none() {
                        if let Some(receipt) = cli.live.mobile_stop.take() { receipt.unknown(); }
                        retire_live_editor(cli, cx);
                        cli.navigation = None;
                        cli.last_completed = None;
                        cli.uncertain = true;
                        cli.notice = "Windows could not confirm the saved session shutdown.".into();
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}
