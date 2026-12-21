use super::*;
use serde_json::{json, Value};
#[derive(Clone)]
struct Review {
    owner: Target,
    selection: String,
    epoch: u64,
    method: &'static str,
    id: Option<String>,
    branch: String,
    label: String,
}
#[derive(Default)]
pub(super) struct ManagedGitUi {
    review: Option<Review>,
    pending: Option<OrdinaryTicket>,
    unknown: bool,
    status: String,
}
impl ManagedGitUi {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
}
impl OrdinaryCodeView {
    fn managed_git_review(&mut self, method: &'static str, id: Option<String>, label: String) {
        if self.stale || self.dirty() || self.managed_git.busy() || self.managed_git.unknown {
            return;
        }
        let Some((owner, selection, _)) = &self.worktrees else {
            return;
        };
        if !self.snapshot.as_ref().is_some_and(|s| {
            s.selection == *selection
                && s.active
                    .as_ref()
                    .is_some_and(|a| a.project_id == owner.project_id && a.task_id == owner.task_id)
        }) {
            return;
        }
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |v| v.as_millis());
        self.managed_git.review = Some(Review {
            owner: owner.clone(),
            selection: selection.clone(),
            epoch: self.event_epoch,
            method,
            id,
            branch: format!("musebench/local-{millis}"),
            label,
        });
    }
    fn managed_git_confirm(&mut self) {
        if self.managed_git.busy()
            || self.managed_git.unknown
            || self.pending.is_some()
            || self.stale
            || self.dirty()
            || self.instructions_dirty()
            || self.instructions_uncertain
            || self.memories.dirty()
            || self.memories.uncertain
            || self.closing
            || self.actor_stopped
        {
            return;
        }
        let Some(r) = self.managed_git.review.clone() else {
            return;
        };
        if r.epoch != self.event_epoch
            || !self.snapshot.as_ref().is_some_and(|s| {
                s.selection == r.selection
                    && s.active.as_ref().is_some_and(|a| {
                        a.project_id == r.owner.project_id && a.task_id == r.owner.task_id
                    })
            })
        {
            self.managed_git.review = None;
            return;
        }
        let mut params = json!({"target":r.owner,"expected":{"selection":r.selection},"projectId":r.owner.project_id});
        if let Some(id) = r.id {
            params["id"] = Value::String(id);
        }
        if r.method != "code.worktree.archive" {
            params["branch"] = Value::String(r.branch);
        }
        if r.method == "code.worktree.create" {
            params["base"] = Value::String("HEAD".into());
        }
        let Ok(operation) = serde_json::from_value::<OrdinaryCodeOperation>(
            json!({"method":r.method,"params":params}),
        ) else {
            return;
        };
        match self.actor.submit(operation) {
            Ok(ticket) => self.managed_git.pending = Some(ticket),
            Err(_) => self.managed_git.status = "Managed Git request was not admitted.".into(),
        }
    }
    pub(super) fn poll_managed_git(&mut self) -> bool {
        let Some(ticket) = self.managed_git.pending.take() else {
            return false;
        };
        let Some(result) = ticket.poll() else {
            self.managed_git.pending = Some(ticket);
            return false;
        };
        let value = result
            .ok()
            .filter(|r| r.error.is_none())
            .and_then(|r| r.result);
        let outcome = value
            .as_ref()
            .and_then(|r| r.mutation_identity())
            .map(|r| r.outcome);
        self.managed_git.review = None;
        self.worktrees = None;
        match outcome {
            Some(OrdinaryCodeOutcome::Applied) => {
                self.managed_git.status="Original managed worktree operation confirmed. Source files and staging were retained.".into();
                self.refresh();
            }
            Some(OrdinaryCodeOutcome::Rejected) => {
                self.managed_git.status =
                    "Managed Git operation rejected. Review the current repository again.".into();
                self.stale = true;
            }
            _ => {
                self.managed_git.unknown = true;
                self.managed_git.status="Managed Git outcome is unconfirmed. Partial worktree, branch or archive may exist. Reopen and inspect; do not retry.".into();
                self.stale = true;
            }
        }
        true
    }
    pub(super) fn managed_git_controls(
        &self,
        mut panel: Stateful<Div>,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let blocked = blocked
            || self.managed_git.busy()
            || self.managed_git.unknown
            || self.closing
            || self.actor_stopped;
        panel = panel.child(
            div()
                .id("ordinary.managed-git.status")
                .role(Role::Status)
                .child(self.managed_git.status.clone()),
        );
        if let Some((owner, selection, items)) = &self.worktrees {
            if self.snapshot.as_ref().is_some_and(|s| {
                s.selection == *selection
                    && s.active.as_ref().is_some_and(|a| {
                        a.project_id == owner.project_id && a.task_id == owner.task_id
                    })
            }) {
                panel=panel.child(div().child("Managed raw Git: a pinned local Git tool runs under the app process owner. At most 256 regular files / 16 MiB, 1 MiB per file; no filters, attributes, line-ending conversions, submodules, linked files or network. The original app remains available for unsupported repositories."));
                panel = panel.child(
                    Button::new("ordinary.managed-git.create.review")
                        .label("Review new worktree from current saved HEAD")
                        .disabled(
                            blocked || !self.available(OrdinaryCodeMethod::CodeWorktreeCreate),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.managed_git_review(
                                "code.worktree.create",
                                None,
                                "Create a separate worktree from reviewed HEAD".into(),
                            );
                            cx.notify();
                        })),
                );
                for row in items {
                    if row.available != Some(true) || row.locked == Some(true) {
                        continue;
                    }
                    let id = row.id.clone();
                    let name = row.branch.clone();
                    if row.status == "ready" {
                        panel=panel.child(Button::new(SharedString::from(format!("ordinary.managed-git.archive.{id}"))).label(format!("Review archive {name} (open this project first)")).disabled(blocked||!self.available(OrdinaryCodeMethod::CodeWorktreeArchive)).on_click(cx.listener(move|this,_,_,cx|{this.managed_git_review("code.worktree.archive",Some(id.clone()),format!("Archive working contents of {name}; preserve its index, folder and ignored files"));cx.notify();})));
                    } else if row.status == "archived" && row.archive_commit.is_some() {
                        panel=panel.child(Button::new(SharedString::from(format!("ordinary.managed-git.recover.{id}"))).label(format!("Review recover {name} into a separate worktree")).disabled(blocked||!self.available(OrdinaryCodeMethod::CodeWorktreeRecover)).on_click(cx.listener(move|this,_,_,cx|{this.managed_git_review("code.worktree.recover",Some(id.clone()),format!("Recover retained snapshot of {name} into a new branch and folder; preserve the archive"));cx.notify();})));
                    }
                }
            }
        }
        if let Some(r) = &self.managed_git.review {
            if r.epoch == self.event_epoch
                && self
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s.selection == r.selection)
            {
                panel = panel.child(div().child(r.label.clone()));
                if r.method != "code.worktree.archive" {
                    panel = panel.child(div().child(format!(
                        "New branch: {}. Opens the new managed project after confirmation.",
                        r.branch
                    )));
                }
                panel = panel.child(
                    Button::new("ordinary.managed-git.confirm")
                        .label("Confirm this managed Git operation")
                        .disabled(blocked)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.managed_git_confirm();
                            cx.notify();
                        })),
                );
            }
        }
        panel
    }
}
