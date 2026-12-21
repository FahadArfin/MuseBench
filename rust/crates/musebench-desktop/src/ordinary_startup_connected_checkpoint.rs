//! A protected, text-only checkpoint for the active Muse editor.
//! The database draft and the send queue remain authoritative for delivery.
use super::disconnected_text::{Draft, Origin};
use super::*;
use musebench_platform::ordinary_profile::ConnectedTextRecovery as Ticket;

impl Origin {
    fn key(self) -> &'static str {
        match self {
            Self::Followup => "followup",
            Self::Queue {
                mode: "plan",
                editing: true,
            } => "plan-edit",
            Self::Queue {
                mode: "plan",
                editing: false,
            } => "plan-new",
            Self::Queue { editing: true, .. } => "chat-edit",
            Self::Queue { editing: false, .. } => "chat-new",
        }
    }
    fn parse(key: &str) -> Option<Self> {
        Some(match key {
            "followup" => Self::Followup,
            "plan-edit" => Self::Queue {
                mode: "plan",
                editing: true,
            },
            "plan-new" => Self::Queue {
                mode: "plan",
                editing: false,
            },
            "chat-edit" => Self::Queue {
                mode: "chat",
                editing: true,
            },
            "chat-new" => Self::Queue {
                mode: "chat",
                editing: false,
            },
            _ => return None,
        })
    }
}

enum Phase {
    Opening,
    Ready(Ticket),
    Writing,
    Failed,
    Conflict(Ticket),
}

pub(super) struct Checkpoint {
    owner: Selection,
    generation: String,
    profile: std::sync::Weak<OrdinaryProfile>,
    token: Arc<()>,
    phase: Phase,
    wake: Option<Instant>,
    discard: bool,
}

impl Checkpoint {
    fn bound(&self, view: &OrdinaryStartupView, owner: &Selection) -> bool {
        &self.owner == owner
            && self.generation == view.saved.generation
            && self
                .profile
                .upgrade()
                .is_some_and(|p| Arc::ptr_eq(&p, &view.saved.profile))
    }
    pub(super) fn request_clear(&mut self) -> bool {
        if !matches!(self.phase, Phase::Ready(_)) || self.discard {
            return false;
        }
        self.discard = true;
        true
    }
    pub(super) fn saving(&self) -> bool {
        self.discard || matches!(self.phase, Phase::Writing)
    }
    pub(super) fn failed(&self) -> bool {
        matches!(self.phase, Phase::Failed | Phase::Conflict(_))
    }
    pub(super) fn status(&self) -> &'static str {
        match &self.phase {
            Phase::Opening => "Checking for protected Muse text…",
            Phase::Writing if self.discard => "Removing the reviewed protected copy…",
            Phase::Writing => "Updating protected text…",
            Phase::Conflict(_) => {
                "The protected copy differs. Both copies are retained. Copy the in-memory text before discarding it to recover the protected version."
            }
            Phase::Failed => {
                "Recovery unavailable. Keep a separate copy. An earlier checkpoint may remain."
            }
            Phase::Ready(_) if self.wake.is_some() => "Text changes pending protection…",
            Phase::Ready(ticket) if ticket.value().is_some() => {
                "A protected text checkpoint is available on this PC."
            }
            Phase::Ready(_) => "",
        }
    }
}

impl OrdinaryStartupView {
    pub(super) fn checkpoint_ready(&self) -> bool {
        self.local_cli.disconnect_draft.is_none()
            && self.cli_target().is_some_and(|target| {
                self.local_cli.checkpoint.as_ref().is_some_and(|c| {
                    c.bound(self, &target)
                        && matches!(&c.phase, Phase::Ready(t) if t.value().is_none())
                })
            })
    }

    fn checkpoint_current(&self, token: &Arc<()>) -> bool {
        !self.closing
            && self.cli_target().is_some_and(|target| {
                self.local_cli
                    .checkpoint
                    .as_ref()
                    .is_some_and(|c| c.bound(self, &target) && Arc::ptr_eq(token, &c.token))
            })
    }

    // Navigation may temporarily hide a chat or move it into a background slot.
    // Resolve jobs by checkpoint identity so no replacement ever inherits a result.
    fn checkpoint_client(&mut self, token: &Arc<()>) -> Option<&mut LocalCli> {
        std::iter::once(&mut self.local_cli)
            .chain(self.background_chats.parked_clients())
            .find(|cli| {
                cli.checkpoint
                    .as_ref()
                    .is_some_and(|c| Arc::ptr_eq(token, &c.token))
            })
    }

    fn discover_connected_text(&mut self, owner: Selection, cx: &mut Context<Self>) {
        let retained = self.local_cli.disconnect_draft.clone();
        let token = Arc::new(());
        let profile = self.saved.profile.clone();
        self.local_cli.checkpoint = Some(Checkpoint {
            owner: owner.clone(),
            generation: self.saved.generation.clone(),
            profile: Arc::downgrade(&profile),
            token: token.clone(),
            phase: Phase::Opening,
            wake: None,
            discard: false,
        });
        let job = cx.background_executor().spawn(async move {
            Ticket::open(
                profile,
                &owner.project_id,
                owner.task_id.as_deref().ok_or("Missing chat")?,
            )
        });
        cx.spawn(async move |this, cx| {
            let outcome = job.await;
            let _ = this.update(cx, |view, cx| {
                if !view.checkpoint_current(&token) {
                    if let Some(cli) = view.checkpoint_client(&token) {
                        // Probe again when the owner returns to the foreground.
                        cli.checkpoint = None;
                        cx.notify();
                    }
                    return;
                }
                let cli = &mut view.local_cli;
                let Some(check) = cli.checkpoint.as_mut() else {
                    return;
                };
                check.phase = Phase::Failed;
                cx.notify();
                let Ok(ticket) = outcome else { return };
                if let Some(retained) = retained {
                    if cli.live.connected()
                        || cli.running
                        || cli.turn.active()
                        || cli.owner.as_ref() != Some(&check.owner)
                        || !cli
                            .disconnect_draft
                            .as_ref()
                            .is_some_and(|draft| Arc::ptr_eq(draft, &retained))
                    {
                        return;
                    }
                    let Some((origin, text)) = retained.checkpoint_text(&check.owner) else {
                        return;
                    };
                    check.phase = if ticket
                        .value()
                        .is_some_and(|saved| saved != (origin.key(), text.as_str()))
                    {
                        Phase::Conflict(ticket)
                    } else {
                        Phase::Ready(ticket)
                    };
                    return;
                }
                if let Some((kind, text)) = ticket.value() {
                    let Some(origin) = Origin::parse(kind) else {
                        return;
                    };
                    if cli.live.connected()
                        || cli.running
                        || cli.turn.active()
                        || cli.disconnect_draft.is_some()
                        || cli
                            .owner
                            .as_ref()
                            .is_some_and(|owner| owner != &check.owner)
                    {
                        return;
                    }
                    cli.owner = Some(check.owner.clone());
                    cli.disconnect_draft = Some(Arc::new(Draft::new(
                        check.owner.clone(),
                        origin,
                        text.to_owned(),
                    )));
                }
                check.phase = Phase::Ready(ticket);
            });
        })
        .detach();
    }

    pub(in crate::ordinary_startup_view) fn sync_connected_text(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.opening || self.navigation.writing {
            return;
        }
        let Some(owner) = self.cli_target() else {
            return;
        };
        if self
            .local_cli
            .checkpoint
            .as_ref()
            .is_none_or(|c| !c.bound(self, &owner))
        {
            self.discover_connected_text(owner, cx);
            return;
        }
        let cli = &mut self.local_cli;
        let Some(check) = cli.checkpoint.as_mut() else {
            return;
        };
        let Phase::Ready(ticket) = &check.phase else {
            return;
        };
        let desired = if check.discard {
            if cli.owner.as_ref() != Some(&owner) || cli.disconnect_draft.is_none() {
                check.discard = false;
                return;
            }
            None
        } else if let Some(draft) = &cli.disconnect_draft {
            let Some(value) = draft.checkpoint_text(&owner) else {
                return;
            };
            Some(value)
        } else if cli.live.connected() && cli.owner.as_ref() == Some(&owner) {
            if cli.live.checkpoint_composing() {
                return;
            }
            cli.live.checkpoint_text(cx)
        } else {
            None
        };
        if desired
            .as_ref()
            .map(|(origin, text)| (origin.key(), text.as_str()))
            == ticket.value()
            && !check.discard
        {
            check.wake = None;
            return;
        }
        if desired.is_some() && cli.live.connected() {
            // Throttle instead of postponing indefinitely during long edits.
            if let Some(wake) = check.wake {
                if Instant::now() < wake {
                    return;
                }
            } else {
                let delay = Duration::from_millis(450);
                check.wake = Some(Instant::now() + delay);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = this.update(cx, |view, cx| {
                        view.sync_connected_text(cx);
                        cx.notify();
                    });
                })
                .detach();
                return;
            }
        }
        check.wake = None;
        let token = check.token.clone();
        let Phase::Ready(mut ticket) = std::mem::replace(&mut check.phase, Phase::Writing) else {
            return;
        };
        let job = cx.background_executor().spawn(async move {
            match desired {
                Some((origin, text)) => ticket.save(origin.key(), &text)?,
                None if ticket.value().is_some() => ticket.clear()?,
                None => {}
            }
            Ok::<_, &'static str>(ticket)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                let current = view.checkpoint_current(&token);
                let Some(cli) = view.checkpoint_client(&token) else {
                    return;
                };
                let Some(check) = cli.checkpoint.as_mut() else {
                    return;
                };
                let discard = std::mem::take(&mut check.discard);
                check.phase = match result {
                    Ok(ticket) => {
                        if discard {
                            cli.disconnect_draft = None;
                        }
                        Phase::Ready(ticket)
                    }
                    Err(_) => Phase::Failed,
                };
                if current && discard && matches!(check.phase, Phase::Ready(_)) {
                    view.status =
                        "Recovery copy discarded. Saved messages and queue entries are unchanged."
                            .into();
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn connected_checkpoint_controls(&self, cx: &mut Context<Self>) -> Option<Div> {
        let state = self.local_cli.checkpoint.as_ref()?;
        let status = state.status();
        if status.is_empty() {
            return None;
        }
        let mut panel = div().flex().flex_col().gap_1().child(
            div()
                .id("ordinary.checkpoint.status")
                .role(Role::Status)
                .child(status),
        );
        if let Phase::Conflict(ticket) = &state.phase {
            if let Some((_, text)) = ticket.value() {
                panel = panel.child("Protected copy on this PC").child(
                    div()
                        .id("ordinary.checkpoint.conflict")
                        .max_h(px(144.))
                        .overflow_y_scroll()
                        .child(text.to_owned()),
                );
            }
        }
        if state.failed() && !self.local_cli.live.connected() {
            let reviewed = self.local_cli.disconnect_draft.clone();
            let token = state.token.clone();
            panel = panel.child(
                Button::new("ordinary.checkpoint.retry")
                    .label("Recheck protected text")
                    .on_activate(
                        self.local_cli.running,
                        cx.listener(move |v, _, _, cx| {
                            if v.checkpoint_current(&token)
                                && !v.local_cli.live.connected()
                                && match (&reviewed, &v.local_cli.disconnect_draft) {
                                    (None, None) => true,
                                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                                    _ => false,
                                }
                                && !v.local_cli.running
                            {
                                v.local_cli.checkpoint = None;
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        Some(panel)
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn connected_text_checkpoint_kinds_are_exact() {
    for key in ["followup", "plan-edit", "plan-new", "chat-edit", "chat-new"] {
        assert_eq!(Origin::parse(key).unwrap().key(), key);
    }
    assert!(Origin::parse("send").is_none());
}
