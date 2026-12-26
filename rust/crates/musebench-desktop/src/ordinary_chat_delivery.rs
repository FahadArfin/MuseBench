#[derive(PartialEq, Eq)]
enum DeliveryPhase {
    Preparing,
    Running,
    Committing,
    HistoryUnavailable,
    NeedsSandbox,
    Failed { message: String, choose_cli: bool },
}

#[derive(Debug, PartialEq, Eq)]
enum DeliveryAction {
    None,
    Account,
    SignIn,
    DefaultModel(String),
}

// Only a verified pre-dispatch failure can offer changing the saved model.
// A cleanup receipt alone says nothing about whether the prompt was received.
fn send_feedback(
    acceptance: &str,
    result: &str,
    cleanup: bool,
    fault: Option<musebench_platform::process::RestrictedTurnFault>,
    model: Option<&str>,
) -> (&'static str, DeliveryAction) {
    use musebench_platform::process::RestrictedTurnFault as Fault;
    use DeliveryAction::{Account, DefaultModel, None as NoAction};

    if !cleanup || fault == Some(Fault::CleanupUnknown) {
        return (
            "Muse may still be running. Check activity before sending again.",
            NoAction,
        );
    }
    let unsent = acceptance == "rejected" && result == "rejected";
    let uncertain = acceptance == "unknown" || result == "unknown";
    match fault {
        Some(Fault::Authentication) if uncertain => {
            ("Sign in to Muse. Check activity before resending.", Account)
        }
        Some(Fault::Authentication) => ("Sign in to Muse to continue.", Account),
        Some(Fault::Billing) if uncertain => {
            ("Check Muse billing and activity before resending.", Account)
        }
        Some(Fault::Billing) => ("Check your Muse plan or usage limit.", Account),
        _ if uncertain => (
            "Delivery is unconfirmed. Check activity before resending.",
            NoAction,
        ),
        Some(Fault::ModelUnavailable) if unsent => (
            "This model or reasoning level is unavailable.",
            model.map_or(NoAction, |m| DefaultModel(m.to_owned())),
        ),
        Some(Fault::Deadline) if unsent => {
            ("Muse took too long to connect. Nothing was sent.", NoAction)
        }
        _ if unsent => ("Muse couldn’t start this chat. Nothing was sent.", NoAction),
        Some(Fault::Deadline) => ("Muse timed out. Check the last response.", NoAction),
        Some(Fault::Cancelled) => ("Response stopped.", NoAction),
        Some(Fault::InvalidOutput) => (
            "Muse returned an unreadable response. Check activity.",
            NoAction,
        ),
        _ => (
            "Muse couldn’t finish the response. Check activity.",
            NoAction,
        ),
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn inline_delivery_offers_only_relevant_actions_and_never_retries_ambiguous_turns() {
    use musebench_platform::process::RestrictedTurnFault as Fault;
    let feedback = |a, r, c, f| send_feedback(a, r, c, Some(f), Some("older-model"));
    let (notice, action) = feedback("rejected", "rejected", true, Fault::ModelUnavailable);
    assert!(notice.contains("unavailable"));
    assert_eq!(action, DeliveryAction::DefaultModel("older-model".into()));
    assert_eq!(
        feedback("rejected", "rejected", true, Fault::Rejected).1,
        DeliveryAction::None
    );
    for (a, r, c) in [
        ("accepted", "failed", true),
        ("unknown", "unknown", true),
        ("rejected", "rejected", false),
    ] {
        assert_eq!(
            feedback(a, r, c, Fault::ModelUnavailable).1,
            DeliveryAction::None
        );
    }
    for fault in [Fault::Authentication, Fault::Billing] {
        assert_eq!(
            feedback("accepted", "failed", true, fault).1,
            DeliveryAction::Account
        );
        assert_eq!(
            feedback("unknown", "unknown", false, fault).1,
            DeliveryAction::None
        );
        assert!(feedback("unknown", "unknown", true, fault)
            .0
            .contains("before resending"));
    }
}

// Transient, per-chat display state. The reviewed input and the retained
// executable are still the only authorities for actually starting a turn.
struct Delivery {
    text: String,
    prompt_id: Option<String>,
    phase: DeliveryPhase,
    chat_only: bool,
    action: DeliveryAction,
}

impl Delivery {
    fn new(text: String) -> Self {
        Self {
            text,
            prompt_id: None,
            phase: DeliveryPhase::Preparing,
            chat_only: false,
            action: DeliveryAction::None,
        }
    }
}

impl SavedTurn {
    pub(super) fn inline(&self) -> bool {
        self.delivery.is_some()
    }

    fn begin_delivery(&mut self) {
        if let Some(d) = &mut self.delivery {
            d.phase = DeliveryPhase::Running;
        }
    }

    fn fail_delivery(&mut self, reason: &str, choose_cli: bool) {
        if let Some(d) = &mut self.delivery {
            d.phase = DeliveryPhase::Failed {
                message: reason.to_owned(),
                choose_cli,
            };
        }
    }
}

impl OrdinaryStartupView {
    #[cfg(all(test, feature = "standalone", debug_assertions))]
    pub(in crate::ordinary_startup_view) fn arm_fixture_chat_discovery(
        &mut self,
        image: Arc<VerifiedMuseExecutable>,
        selection: String,
    ) {
        self.fixture_chat_discovery = Some((image, selection));
    }

    pub(super) fn inline_review_current(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let cli = &self.local_cli;
        let (Some(delivery), Some(review), Some(owner)) =
            (&cli.turn.delivery, &cli.turn.review, &cli.owner)
        else {
            return false;
        };
        let input = review.input();
        delivery.phase == DeliveryPhase::Preparing
            && !self.opening
            && !self.closing
            && self.section == Section::Code
            && !self.muse_requires_recovery()
            && !cli.live.connected()
            && cli.reviewer.request.is_none()
            && !cli.turn.active()
            && self.cli_target().as_ref() == Some(owner)
            && owner.project_id == input.project_id
            && owner.task_id.as_ref() == Some(&input.task_id)
            && input.mode == RestrictedTurnMode::ChatNoShell
            && input.approval == "ask"
            && input.files.is_empty()
            && review.queued_chat_position().is_none()
            && (!delivery.chat_only || (cli.access.is_none() && review.can_chat_only()))
            && input.draft_text == delivery.text
            && self.composer_matches_send(&delivery.text, w, cx)
    }

    pub(super) fn interrupt_inline_send(&mut self, cx: &mut Context<Self>) {
        self.local_cli.review = None;
        self.local_cli.turn.clear_review();
        self.status = "Draft changed. Review it before sending.".into();
        cx.notify();
    }

    fn dispatch_inline_send(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.inline_review_current(w, cx) {
            self.interrupt_inline_send(cx);
            return;
        }
        if !self.new_chat_process_available() || self.selected_chat_busy() {
            self.local_cli
                .turn
                .fail_delivery("Finish the active chat operation, then send again.", false);
        } else if let Some(access) = &self.local_cli.access {
            let connection = access.connection.clone();
            self.local_cli.review = None;
            self.run_selected_turn(RunAuthority::Connected(connection), None, None, w, cx);
        } else if self.background_writes_active() {
            self.local_cli.turn.fail_delivery(
                "Finish the background run or connect this chat first.",
                false,
            );
        } else {
            self.choose_cli(Check::Turn, true, w, cx);
        }
        if !self.local_cli.turn.active()
            && self.local_cli.picker.is_none()
            && self
                .local_cli
                .turn
                .delivery
                .as_ref()
                .is_some_and(|d| d.phase == DeliveryPhase::Preparing)
        {
            self.local_cli
                .turn
                .fail_delivery("Couldn’t start Muse Code. Your draft is saved.", true);
        }
        cx.notify();
    }

    pub(super) fn inline_picker_failure(&mut self, check: Check, cancelled: bool) {
        if check != Check::Turn || !self.local_cli.turn.inline() {
            return;
        }
        if cancelled {
            self.local_cli.turn.clear_review();
        } else {
            self.local_cli
                .turn
                .fail_delivery("Couldn’t verify the installed Muse CLI.", true);
        }
    }

    pub(in crate::ordinary_startup_view) fn settle_inline_send(&mut self, loaded: bool) {
        if self.local_cli.owner != self.selected {
            return;
        }
        let Some(d) = &mut self.local_cli.turn.delivery else {
            return;
        };
        if !matches!(
            d.phase,
            DeliveryPhase::Committing | DeliveryPhase::HistoryUnavailable
        ) {
            return;
        }
        if loaded {
            self.local_cli.turn = SavedTurn::default();
        } else {
            // The worker has already confirmed delivery. A failed history read
            // must neither hold the composer indefinitely nor invite resending.
            d.phase = DeliveryPhase::HistoryUnavailable;
        }
    }

    pub(in crate::ordinary_startup_view) fn stop_inline_send(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.local_cli.owner.is_none()
            || self.local_cli.owner != self.selected
            || self.section != Section::Code
        {
            return false;
        }
        let cli = &mut self.local_cli;
        let Some(delivery) = &cli.turn.delivery else {
            return false;
        };
        match delivery.phase {
            DeliveryPhase::Running => {
                let Some(cancel) = &cli.turn.cancel else {
                    return false;
                };
                cancel.store(true, Ordering::Release);
                cli.notice = "Stopping Muse…".into();
            }
            DeliveryPhase::Preparing => {
                // Invalidate the pending draft review as well as any image
                // verification still working off the UI thread.
                cli.picker = None;
                cli.running = false;
                cli.turn.clear_review();
                cli.review = None;
                cli.notice.clear();
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(in crate::ordinary_startup_view) fn inline_progress_composer(
        &self,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let cli = &self.local_cli;
        let delivery = cli.turn.delivery.as_ref()?;
        if cli.owner != self.selected || self.section != Section::Code {
            return None;
        }
        let stopping = cli
            .turn
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Acquire));
        let status = match delivery.phase {
            DeliveryPhase::Failed { .. }
            | DeliveryPhase::NeedsSandbox
            | DeliveryPhase::HistoryUnavailable => return None,
            DeliveryPhase::Preparing if cli.picker.is_some() => "Verifying Muse Code",
            DeliveryPhase::Preparing => "Preparing message",
            DeliveryPhase::Running if stopping => "Stopping",
            DeliveryPhase::Running if !cli.turn.preview.visible().is_empty() => "Replying",
            DeliveryPhase::Running if cli.turn.accepted() => "Working",
            DeliveryPhase::Running
                if matches!(cli.turn.progress, Some(preview::Stage::Started)) =>
            {
                "Sending"
            }
            DeliveryPhase::Running => "Connecting to Muse",
            DeliveryPhase::Committing => "Finishing",
        };
        let token = cli.turn.review_token.clone();
        let owner = cli.owner.clone();
        let mut bar = div()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(px(22.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .child(
                div()
                    .id("chat.delivery.status")
                    .role(Role::Status)
                    .aria_label(status)
                    .flex_1()
                    .min_w_0()
                    .pl_2()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(status),
            );
        if delivery.phase == DeliveryPhase::Committing || stopping {
            bar = bar.child(
                div()
                    .size(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(interaction_motion::working(w.is_window_active(), cx)),
            );
        } else {
            let label = if cli.turn.active() {
                "Stop response"
            } else {
                "Cancel send"
            };
            bar = bar.child(
                Button::new("chat.delivery.stop")
                    .primary()
                    .size(px(34.))
                    .rounded_full()
                    .tooltip(format!("{label} · Esc"))
                    .accessibility_label(label)
                    .child(
                        div()
                            .size(px(12.))
                            .rounded(px(2.5))
                            .bg(cx.theme().primary_foreground),
                    )
                    .on_activate(
                        false,
                        cx.listener(move |v, _, _, cx| {
                            if v.selected != owner
                                || !Arc::ptr_eq(&token, &v.local_cli.turn.review_token)
                            {
                                return;
                            }
                            v.stop_inline_send(cx);
                        }),
                    ),
            );
        }
        #[cfg(all(test, feature = "standalone", debug_assertions))]
        let bar = bar.on_children_prepainted(super::private_window::chat_enter::remember_stop);
        Some(bar)
    }

    pub(in crate::ordinary_startup_view) fn inline_send_feedback(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let cli = &self.local_cli;
        let delivery = cli.turn.delivery.as_ref()?;
        if cli.owner != self.selected || self.section != Section::Code {
            return None;
        }
        let token = cli.turn.review_token.clone();
        let mut row = div()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .text_sm()
            .text_color(cx.theme().muted_foreground);
        let (message, choose_cli) = match &delivery.phase {
            DeliveryPhase::HistoryUnavailable => {
                ("Reply saved. Couldn’t refresh this chat.", false)
            }
            DeliveryPhase::NeedsSandbox => ("Windows sandbox setup needed for tools.", false),
            DeliveryPhase::Failed {
                message,
                choose_cli,
            } => (message.as_str(), *choose_cli),
            _ => return None,
        };
        row = row.child(
            div()
                .id("chat.delivery.error")
                .role(Role::Status)
                .min_w_0()
                .flex_1()
                .child(message.to_owned()),
        );
        if delivery.phase == DeliveryPhase::HistoryUnavailable {
            let ticket = token.clone();
            let owner = self.selected.clone();
            #[cfg(all(test, feature = "standalone", debug_assertions))]
            {
                row = row.on_children_prepainted(super::private_window::chat_enter::remember_reset);
            }
            row = row.child(
                Button::new("chat.delivery.reload")
                    .compact()
                    .rounded_full()
                    .label("Reload")
                    .accessibility_label("Reload saved messages")
                    .on_activate(
                        self.chat_selection_busy(),
                        cx.listener(move |v, _, w, cx| {
                            if v.selected == owner
                                && v.local_cli.owner == owner
                                && Arc::ptr_eq(&ticket, &v.local_cli.turn.review_token)
                            {
                                v.show_latest_saved_history(w, cx);
                            }
                        }),
                    ),
            );
        } else if delivery.phase == DeliveryPhase::NeedsSandbox {
            let ticket = token.clone();
            let owner = self.selected.clone();
            row = row
                .child(
                    Button::new("chat.delivery.chat-only")
                        .compact()
                        .primary()
                        .rounded_full()
                        .label("Send without tools")
                        .tooltip("Send this draft to Muse with all tools off")
                        .on_activate(
                            self.busy(),
                            cx.listener(move |v, _, w, cx| {
                                if v.busy()
                                    || v.selected != owner
                                    || v.local_cli.owner != owner
                                    || !Arc::ptr_eq(&ticket, &v.local_cli.turn.review_token)
                                    || v.local_cli.access.is_some()
                                    || v.local_cli.live.connected()
                                {
                                    return;
                                }
                                let Some(d) = &v.local_cli.turn.delivery else {
                                    return;
                                };
                                if d.phase != DeliveryPhase::NeedsSandbox {
                                    return;
                                }
                                let text = d.text.clone();
                                if !v.composer_matches_send(&text, w, cx) {
                                    v.interrupt_inline_send(cx);
                                    return;
                                }
                                // Explicitly scoped to a fresh review of this one saved draft.
                                let mut delivery = Delivery::new(text);
                                delivery.chat_only = true;
                                v.prepare_turn(None, Some(delivery), w, cx);
                            }),
                        ),
                )
                .child(
                    Button::new("chat.delivery.sandbox-help")
                        .ghost()
                        .compact()
                        .rounded_full()
                        .icon(ShellIcon::Copy)
                        .tooltip("Copy setup command · muse sandbox windows setup")
                        .accessibility_label("Copy Windows sandbox setup command")
                        .on_activate(
                            false,
                            cx.listener(|v, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    "muse sandbox windows setup".to_owned(),
                                ));
                                v.status = "Setup command copied. Run it in PowerShell.".into();
                                cx.notify();
                            }),
                        ),
                );
        } else if let DeliveryAction::DefaultModel(model) = &delivery.action {
            let expected = model.clone();
            let ticket = token.clone();
            let owner = self.selected.clone();
            #[cfg(all(test, feature = "standalone", debug_assertions))]
            {
                row = row.on_children_prepainted(super::private_window::chat_enter::remember_reset);
            }
            row = row.child(Button::new("chat.delivery.default-model").compact().rounded_full()
                .label("Use Muse default").tooltip("Clear the model choice for this chat. Your draft stays here.")
                .on_activate(self.busy(), cx.listener(move |v, _, w, cx| {
                    if v.busy() || v.selected != owner || v.local_cli.owner != owner
                        || !Arc::ptr_eq(&ticket, &v.local_cli.turn.review_token)
                        || v.local_cli.live.connected() || v.local_cli.uncertain { return; }
                    let Some(d) = &v.local_cli.turn.delivery else { return };
                    if !matches!(&d.action, DeliveryAction::DefaultModel(model) if model == &expected)
                        || !v.composer_matches_send(&d.text, w, cx) { return; }
                    v.local_cli.turn.clear_review();
                    v.local_cli.notice.clear();
                    v.save_chat_control(musebench_platform::ordinary_profile::SavedOptionChange::ProviderDefault {
                        expected: expected.clone(),
                    }, cx);
                })));
        } else if matches!(
            delivery.action,
            DeliveryAction::Account | DeliveryAction::SignIn
        ) {
            let sign_in = delivery.action == DeliveryAction::SignIn;
            #[cfg(all(test, feature = "standalone", debug_assertions))]
            {
                row = row.on_children_prepainted(super::private_window::chat_enter::remember_reset);
            }
            let ticket = token.clone();
            let owner = self.selected.clone();
            row = row.child(
                Button::new("chat.delivery.account")
                    .compact()
                    .rounded_full()
                    .label(if sign_in { "Sign in" } else { "Account" })
                    .tooltip("Muse Code sign-in and billing")
                    .on_activate(
                        self.busy(),
                        cx.listener(move |v, _, w, cx| {
                            if !v.busy()
                                && v.selected == owner
                                && v.local_cli.owner == owner
                                && Arc::ptr_eq(&ticket, &v.local_cli.turn.review_token)
                            {
                                v.open_chat_account(sign_in, w, cx);
                            }
                        }),
                    ),
            );
        } else if choose_cli {
            let ticket = token.clone();
            row = row.child(
                Button::new("chat.delivery.choose")
                    .compact()
                    .rounded_full()
                    .label("Choose Muse CLI")
                    .tooltip("Verify an installed Muse executable and send this draft")
                    .on_activate(
                        self.busy(),
                        cx.listener(move |v, _, w, cx| {
                            if !Arc::ptr_eq(&ticket, &v.local_cli.turn.review_token) || v.busy() {
                                return;
                            }
                            let Some(owner) = v.cli_target() else { return };
                            let Some(d) = &mut v.local_cli.turn.delivery else {
                                return;
                            };
                            d.phase = DeliveryPhase::Preparing;
                            if !v.inline_review_current(w, cx) {
                                v.interrupt_inline_send(cx);
                                return;
                            }
                            v.local_cli.review = Some((owner, Check::Turn));
                            v.select_local_cli(Check::Turn, w, cx);
                            if v.local_cli.picker.is_none() {
                                v.inline_picker_failure(Check::Turn, false);
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
        Some(
            row.child(
                Button::new("chat.delivery.dismiss")
                    .ghost()
                    .compact()
                    .rounded_full()
                    .icon(ShellIcon::X)
                    .accessibility_label("Dismiss send error")
                    .tooltip("Dismiss")
                    .on_activate(
                        self.selected_chat_busy(),
                        cx.listener(move |v, _, _, cx| {
                            if Arc::ptr_eq(&token, &v.local_cli.turn.review_token)
                                && !v.selected_chat_busy()
                            {
                                v.local_cli.review = None;
                                v.local_cli.turn.clear_review();
                                v.local_cli.notice.clear();
                                cx.notify();
                            }
                        }),
                    ),
            ),
        )
    }
}
