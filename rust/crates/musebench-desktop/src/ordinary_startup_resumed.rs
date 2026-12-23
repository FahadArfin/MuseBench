use super::*;
use musebench_platform::ordinary_profile::ColdComposerError;
use musebench_platform::process::InteractiveResumedUpdate;

fn resumed_owner_current<T>(current: &Arc<T>, requested: &Arc<T>) -> bool {
    Arc::ptr_eq(current, requested)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn resumed_completion_rejects_replaced_owner() {
    let original = std::sync::Arc::new(std::sync::Mutex::new(7));
    let replacement = std::sync::Arc::new(std::sync::Mutex::new(7));
    assert!(resumed_owner_current(&original.clone(), &original));
    assert!(!resumed_owner_current(&replacement, &original));
}

#[derive(Default)]
pub(super) struct ResumedUi {
    pending: Option<InteractiveResumedUpdate>,
}
impl ResumedUi {
    pub(super) fn receive(&mut self, update: InteractiveResumedUpdate) {
        if self
            .pending
            .as_ref()
            .is_none_or(|current| current.sequence() < update.sequence())
        {
            self.pending = Some(update);
        }
    }
}
impl OrdinaryStartupView {
    pub(super) fn reconcile_resumed(&mut self, attempt: u64, cx: &mut Context<Self>) -> bool {
        let Some(cli) = self.connection_runtime_mut(attempt) else {
            return false;
        };
        let Some(owner) = cli.live.owners.clone() else {
            return false;
        };
        let Some(update) = cli.live.resumed.pending.take() else {
            return false;
        };
        if owner.needs_recovery
            || owner.owned_turn.as_deref() != Some(update.root_turn_id())
                && !(owner.owned_turn.is_none() && update.follows_completed_turn())
        {
            return false;
        }
        cli.running = true;
        let note = update.finish_notice;
        let terminal = !matches!(update.status(), "running");
        let target=Selection{project_id:owner.peer.opened().project.clone(),task_id:Some(owner.peer.opened().task.clone())};
        let root=update.root_turn_id().to_owned();let version=update.tool_activity_version();
        let requested_owner = owner.saved.clone();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut source = owner.saved_until(deadline)?;
            let written = source.observe_resumed_turn(
                &owner.peer,
                &update,
                deadline,
            )?;
            Ok::<_, ColdComposerError>((
                written,
                source.owned_active_turn_id().map(str::to_owned),
                source.needs_recovery(),
                update.status(), update,
            ))
        });
        cx.spawn(async move|this,cx|{
            let result=job.await;
            let _=this.update(cx,|v,cx|{
                let Some(cli)=v.connection_runtime_mut(attempt)else{return;};
                if !cli.live.owners.as_ref().is_some_and(|o| resumed_owner_current(&o.saved, &requested_owner)) {
                    return;
                }
                cli.running=false;
                match result {
                    Ok((written,active,recovery,status,update))=>{
                        if let Some(o)=&mut cli.live.owners{o.owned_turn=active;o.needs_recovery=recovery;}
                        if written {
                            cli.live.history_dirty=true;if terminal{cli.notice=format!("Saved restored turn outcome: {status}."); if let Some(text)=note {cli.notice.push(' ');cli.notice.push_str(text);}}
                            cli.live.dispatch.update(&root, version, update.activity_clipped(), update.visible_commands());
                            v.saved_tools_changed(&target,&root,version,cx);
                        }
                    }
                    Err(_)=>{
                        cli.notice="The restored turn outcome could not be confirmed. Sending is paused. Reopen the selected chat and review the saved result before continuing.".into();
                        if let Some(o)=&mut cli.live.owners{o.needs_recovery=true;}
                    }
                }
                cx.notify();
            });
        }).detach();
        true
    }
}
