use super::*;
use serde_json::json;

#[derive(Default)]
pub(super) struct RecentUi {
    owner: Option<(Target, String, u64)>,
    recent: Option<OrdinaryCodeRecentContext>,
    loaded: bool,
    pending: Option<(bool, OrdinaryTicket)>,
    unknown: bool,
    message: String,
}
impl RecentUi {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
}
impl OrdinaryCodeView {
    fn recent_current(&self) -> bool {
        !self.stale
            && !self.closing
            && !self.actor_stopped
            && self
                .recent_context
                .owner
                .as_ref()
                .is_some_and(|(owner, selection, epoch)| {
                    *epoch == self.event_epoch
                        && self.snapshot.as_ref().is_some_and(|s| {
                            s.selection == *selection
                                && s.active.as_ref().is_some_and(|a| {
                                    a.project_id == owner.project_id && a.task_id == owner.task_id
                                })
                        })
                })
    }
    fn recent_send(&mut self, mutation: bool, op: OrdinaryCodeOperation) {
        if self.pending.is_some()
            || self.recent_context.pending.is_some()
            || self.recent_context.unknown
        {
            return;
        }
        match self.actor.submit(op) {
            Ok(ticket) => self.recent_context.pending = Some((mutation, ticket)),
            Err(_) => self.recent_context.message = "Recent context is unavailable.".into(),
        }
    }
    fn recent_load(&mut self) {
        if self.stale || self.dirty() || self.actor_stopped || self.recent_context.unknown {
            return;
        }
        let Some(owner) = self.active().filter(|o| o.task_id.is_some()) else {
            return;
        };
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        self.recent_context.owner =
            Some((owner.clone(), snapshot.selection.clone(), self.event_epoch));
        self.recent_context.loaded = false;
        self.recent_context.recent = None;
        self.recent_send(
            false,
            OrdinaryCodeOperation::CodeTaskRead(OrdinaryCodeTaskReadParams {
                target: owner,
                section: OrdinaryCodeTaskReadParamsSection::V5,
                cursor: None,
            }),
        );
    }
    fn recent_action(&mut self, action: &str, count: u64) {
        if !self.recent_current() || !self.recent_context.loaded || self.dirty() {
            return;
        }
        let Some((owner, selection, _)) = self.recent_context.owner.clone() else {
            return;
        };
        let Some(task_id) = owner.task_id.clone() else {
            return;
        };
        let mut p = json!({"target":owner,"expected":{"selection":selection},"projectId":owner.project_id,"taskId":task_id});
        let op = match action {
            "prepare" => {
                p["count"] = json!(count);
                serde_json::from_value(p)
                    .ok()
                    .map(OrdinaryCodeOperation::CodeContextRecentPrepare)
            }
            "stage" => {
                let Some(prepared) = self
                    .recent_context
                    .recent
                    .as_ref()
                    .and_then(|r| r.prepared.as_ref())
                else {
                    return;
                };
                if !matches!(&prepared.section, OrdinaryCodeData::Inline(_)) {
                    return;
                }
                p["digest"] = json!(prepared.digest);
                serde_json::from_value(p)
                    .ok()
                    .map(OrdinaryCodeOperation::CodeContextRecentStage)
            }
            "remove" => serde_json::from_value(p)
                .ok()
                .map(OrdinaryCodeOperation::CodeContextRecentRemove),
            "preference" => {
                p["enabled"] = json!(!self
                    .recent_context
                    .recent
                    .as_ref()
                    .is_some_and(|r| r.auto_prepare));
                serde_json::from_value(p)
                    .ok()
                    .map(OrdinaryCodeOperation::CodeContextRecentPreference)
            }
            _ => None,
        };
        if let Some(op) = op {
            self.recent_send(true, op);
        }
    }
    pub(super) fn poll_recent_context(&mut self) -> bool {
        let Some((mutation, ticket)) = self.recent_context.pending.take() else {
            return false;
        };
        let Some(result) = ticket.poll() else {
            self.recent_context.pending = Some((mutation, ticket));
            return false;
        };
        if mutation {
            let outcome = result
                .ok()
                .filter(|r| r.error.is_none())
                .and_then(|r| r.result)
                .and_then(|r| r.mutation_identity().map(|i| i.outcome.clone()));
            self.recent_context.loaded = false;
            self.recent_context.recent = None;
            match outcome {
                Some(OrdinaryCodeOutcome::Applied) => {
                    self.recent_context.message =
                        "Recent context updated. Reload saved session to review the current state."
                            .into();
                    self.refresh();
                }
                Some(OrdinaryCodeOutcome::Rejected) => {
                    self.recent_context.message =
                        "Recent context was not changed. Reload the saved session.".into()
                }
                _ => {
                    self.recent_context.unknown = true;
                    self.recent_context.message =
                        "Recent context outcome is unconfirmed. Reopen before retrying.".into();
                }
            }
            return true;
        }
        if !self.recent_current() {
            self.recent_context.message =
                "The selected chat changed. Reload recent context.".into();
            return true;
        }
        match result
            .ok()
            .filter(|r| r.error.is_none())
            .and_then(|r| r.result)
        {
            Some(OrdinaryCodeResult::CodeTaskRead(OrdinaryCodeData::Inline(page)))
                if page.next_cursor.is_none() && page.items.len() == 1 =>
            {
                if let OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Session(session)) =
                    &page.items[0]
                {
                    self.recent_context.recent = session.recent_context.clone();
                    self.recent_context.loaded = true;
                    self.recent_context.message="Saved recent context loaded. Preparation requires a completed saved compaction.".into();
                    return true;
                }
            }
            _ => {}
        }
        self.recent_context.message = "The saved session is incomplete or unavailable.".into();
        true
    }
    pub(super) fn recent_context_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let disabled = busy
            || self.recent_context.busy()
            || self.recent_context.unknown
            || self.stale
            || self.dirty();
        panel = panel
            .child(
                div()
                    .id("ordinary.recent.heading")
                    .role(Role::Heading)
                    .child("Recent local context"),
            )
            .child(
                Button::new("ordinary.recent.load")
                    .label("Load saved recent context")
                    .disabled(disabled || self.active().and_then(|o| o.task_id).is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.recent_load();
                        cx.notify();
                    })),
            );
        if !self.recent_context.message.is_empty() {
            panel = panel.child(self.recent_context.message.clone());
        }
        if !self.recent_current() || !self.recent_context.loaded {
            return panel;
        }
        let recent = self.recent_context.recent.as_ref();
        let staged = recent.and_then(|r| r.staged_digest.as_ref()).is_some();
        let automatic = recent.is_some_and(|r| r.auto_prepare);
        panel = panel.child(if staged {
            "Recent excerpts are included for the next eligible user action."
        } else {
            "No recent excerpts are included."
        });
        for count in [2u64, 4, 8] {
            panel = panel.child(
                Button::new(SharedString::from(format!(
                    "ordinary.recent.prepare.{count}"
                )))
                .label(format!("Prepare {count} recent excerpts"))
                .disabled(disabled || staged)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.recent_action("prepare", count);
                    cx.notify();
                })),
            );
        }
        if let Some(prepared) = recent.and_then(|r| r.prepared.as_ref()) {
            if let OrdinaryCodeData::Inline(section) = &prepared.section {
                panel = panel.child(format!(
                    "Prepared {} excerpts for this saved session:",
                    prepared.count
                ));
                for (i, part) in accessible_message_chunks(section).into_iter().enumerate() {
                    panel = panel.child(
                        div()
                            .id(SharedString::from(format!("ordinary.recent.text.{i}")))
                            .role(Role::Group)
                            .aria_label(part.clone())
                            .child(part),
                    );
                }
                if !staged {
                    panel = panel.child(
                        Button::new("ordinary.recent.stage")
                            .label("Include these reviewed excerpts")
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.recent_action("stage", 0);
                                cx.notify();
                            })),
                    );
                }
            } else {
                panel = panel.child(
                    "Prepared excerpts exceed the inline review limit; inclusion is unavailable.",
                );
            }
        }
        if staged {
            panel = panel.child(
                Button::new("ordinary.recent.remove")
                    .label("Remove included excerpts")
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.recent_action("remove", 0);
                        cx.notify();
                    })),
            );
        }
        panel.child(
            Button::new("ordinary.recent.preference")
                .label(if automatic {
                    "Disable automatic local preparation"
                } else {
                    "Enable automatic local preparation"
                })
                .disabled(disabled)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.recent_action("preference", 0);
                    cx.notify();
                })),
        )
    }
}
