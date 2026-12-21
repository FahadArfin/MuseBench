use super::*;
use musebench_platform::process::InteractiveCompaction;
#[derive(Default)]
pub(super) struct Compaction {
    latest: Option<InteractiveCompaction>,
    update: Option<InteractiveCompaction>,
    confirm: Option<InteractiveCompaction>,
}
impl Compaction {
    pub(super) fn observe(&mut self, v: InteractiveCompaction) {
        if self.confirm.as_ref().is_some_and(|c| c.view() != v.view()) {
            self.confirm = None;
        }
        self.update = Some(v.clone());
        self.latest = Some(v);
    }
}
impl Owners {
    pub(super) fn finalize_context(&self, latest: Option<musebench_platform::process::InteractiveContextUsage>) -> bool {
        let until = Instant::now() + Duration::from_secs(8);
        let Ok(mut saved) = self.saved_until(until) else {
            return false;
        };
        let mut observed = latest.is_none_or(|v|saved.observe_context_usage(&self.peer,&v,until).is_ok());
        let mut drained = false;
        for _ in 0..256 {
            if Instant::now() >= until { break; }
            let Some(event) = self.peer.try_event() else { drained = true; break; };
            match event {
                InteractiveMspEvent::ContextUsage(v)=>observed &= saved.observe_context_usage(&self.peer,&v,until).is_ok(),
                InteractiveMspEvent::Compaction(v)=>observed &= saved.observe_compaction(&self.peer,&v,until).is_ok(),
                InteractiveMspEvent::ResumedTurn(v)=>observed &= saved.observe_resumed_turn(&self.peer,&v,until).is_ok(),
                _=>{}
            }
        }
        let disconnected=saved.disconnect_context_usage(until).is_ok();
        saved.stop_compaction(until).is_ok() && disconnected && observed && drained
    }
}
impl OrdinaryStartupView {
    pub(super) fn compaction_controls(&self, cx: &mut Context<Self>) -> Div {
        let live = &self.local_cli.live;
        let Some(owner) = &live.owners else {
            return div();
        };
        let Some(target) = &live.compaction.latest else {
            return div();
        };
        let mut panel = div().flex().flex_col().gap_1();
        if let Some(row) = &target.view().receipt {
            panel = panel.child(format!(
                "Compaction · {}",
                row["status"].as_str().unwrap_or("unknown")
            ));
        }
        for item in target.view().history.iter().rev().take(3) {
            let mut v = format!(
                "{} compaction · {}",
                item["trigger"].as_str().unwrap_or("unknown"),
                item["status"].as_str().unwrap_or("unknown")
            );
            if let (Some(a), Some(b)) =
                (item["tokensBefore"].as_u64(), item["tokensAfter"].as_u64())
            {
                v.push_str(&format!(" · {a} → {b} tokens"));
            }
            panel = panel.child(v);
        }
        if owner.needs_recovery
            || owner.owned_turn.as_deref() != target.view().terminal_turn.as_deref()
            || !target.view().eligible
        {
            return panel;
        }
        let busy = self.local_cli.running || live.compaction.update.is_some();
        if live.compaction.confirm.is_some() {
            panel
                .child(format!(
                    "Compact context for session {} and turn {}? This pauses goal continuation.",
                    target.session(),
                    target.view().terminal_turn.as_deref().unwrap_or("")
                ))
                .child(
                    Button::new("ordinary.saved.muse.compact.confirm")
                        .label("Compact context")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| this.submit_compaction(cx)),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.muse.compact.cancel")
                        .label("Cancel")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.local_cli.live.compaction.confirm = None;
                                cx.notify();
                            }),
                        ),
                )
        } else {
            panel.child(
                Button::new("ordinary.saved.muse.compact.review")
                    .label("Review manual compaction…")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, _, cx| {
                            this.local_cli.live.compaction.confirm =
                                this.local_cli.live.compaction.latest.clone();
                            cx.notify();
                        }),
                    ),
            )
        }
    }
    fn submit_compaction(&mut self, cx: &mut Context<Self>) {
        if self.local_cli.running {
            return;
        }
        let Some(owner) = self.local_cli.live.owners.clone() else {
            return;
        };
        let Some(target) = self.local_cli.live.compaction.confirm.take() else {
            return;
        };
        let attempt = self.local_cli.attempt;
        self.local_cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let until = Instant::now() + Duration::from_secs(8);
            let mut source = owner
                .saved_until(until)
                .map_err(|_| "The saved session needs review.")?;
            source.retained_compaction(&owner.peer,&target,until)
                .and_then(|grant|grant.submit(until))
                .map_err(|e| if e==ProcessError::Rejected {"The reviewed turn is no longer ready for compaction."}else{"Compaction delivery is unknown. Review the saved command."})
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return; };
                cli.running = false;
                match result {
                    Ok(v) => {
                        cli.notice = format!(
                            "Compaction · {}",
                            v.view()
                                .receipt
                                .as_ref()
                                .and_then(|r| r["status"].as_str())
                                .unwrap_or("unknown")
                        );
                        cli.live.compaction.latest = Some(v);
                    }
                    Err(e) => cli.notice = e.into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn reconcile_compaction(&mut self, attempt:u64, cx: &mut Context<Self>) -> bool {
        let Some(cli)=self.connection_runtime_mut(attempt) else {return false;};
        let Some(v) = cli.live.compaction.update.take() else {
            return false;
        };
        if v.view().receipt.is_none() && v.view().history.is_empty() {
            return false;
        }
        let Some(owner) = cli.live.owners.clone() else {
            return false;
        };
        cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            owner.saved_until(deadline).ok().is_some_and(|mut s| {
                s.observe_compaction(&owner.peer, &v, deadline)
                    .is_ok()
            })
        });
        cx.spawn(async move |this, cx| {
            let ok = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli)=this.connection_runtime_mut(attempt) else{return;};
                cli.running = false;
                if !ok {
                    cli.live.compaction.confirm = None;
                    cli.live.compaction.latest = None;
                    cli.notice = "The saved compaction needs review.".into();
                }
                cx.notify();
            });
        })
        .detach();
        true
    }
}
