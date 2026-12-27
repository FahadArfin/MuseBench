use super::*;
use crate::webview::billing::BillingObservation;

#[derive(Default)]
pub(in super::super) struct StatementPane {
    ticket: u64,
    busy: bool,
    observation: Option<BillingObservation>,
    observer: Option<gpui_kit::Subscription>,
    activation: Option<gpui_kit::Subscription>,
    refresh_timer: Option<gpui_kit::Task<()>>,
    notice: String,
}
impl StatementPane {
    pub(in super::super) fn leave(&mut self) {
        let ticket = self.ticket.wrapping_add(1);
        *self = Self {
            ticket,
            ..Self::default()
        };
    }
}
impl OrdinaryStartupView {
    pub(super) fn billing_statement_panel(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.settings_routes.statement;
        let mut panel = billing_group(ShellIcon::CreditCard, "Meta API billing", cx);
        let current = state.observation.as_ref().filter(|receipt| {
            self.billing_windows
                .as_ref()
                .is_some_and(|owner| owner.billing_observation_current(receipt, cx))
        });
        if let Some(receipt) = current {
            let b = &receipt.amounts;
            for (label, value) in [
                ("Free credits in use", b.free_credits),
                ("Current balance", b.current_balance),
                ("Spent this month", b.spent),
                ("Monthly spend alert", b.alert_limit),
                ("Payment threshold", b.payment_threshold),
            ] {
                if let Some(cents) = value {
                    panel = panel.child(actions().justify_between().child(detail(cx).child(label))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(b.currency.money(cents))));
                }
            }
            if let (Some(spent), Some(limit)) = (b.spent, b.alert_limit) {
                let remaining = if spent > limit {
                    format!("{} over the monthly alert", b.currency.money(spent - limit))
                } else {
                    format!(
                        "{} before the monthly alert",
                        b.currency.money(limit - spent)
                    )
                };
                let fraction = spent.min(limit) as f64 / limit.max(1) as f64;
                panel = panel
                    .child(
                        div()
                            .id("ordinary.billing.alert.progress")
                            .role(Role::Image)
                            .aria_label(format!(
                                "Spending toward alert: {} of {}",
                                b.currency.money(spent),
                                b.currency.money(limit)
                            ))
                            .w_full()
                            .h(px(6.))
                            .bg(cx.theme().border)
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(fraction as f32))
                                    .bg(cx.theme().primary),
                            ),
                    )
                    .child(remaining)
                    .child("This alert does not limit spending.");
            }
            if let (Some(id), Some(review)) =
                (&receipt.account_id, &self.settings_routes.payer.review)
            {
                let payer = review.snapshot();
                if payer.mode == musebench_platform::ordinary_profile::NativeBillingMode::Api {
                    if payer.billing_account_id.as_ref() == Some(id) {
                        panel = panel.child("Linked to your selected API key.");
                    } else {
                        let id = id.clone();
                        panel = panel.child("Confirm this Meta billing account belongs to the API key you selected.")
                            .child(Button::new("ordinary.billing.reader.link")
                                .label("This is my API billing account")
                                .on_activate(busy || state.busy || self.settings_routes.payer.writing, cx.listener(move |view,_,w,cx| view.verify_billing_link(&id,w,cx))));
                    }
                }
            }
            if b.payment_threshold.is_some() {
                panel = panel.child(
                    "Meta charges when your balance reaches the threshold or on your billing date.",
                );
            }
            if b.alert_not_set {
                panel = panel.child("No monthly spend alert configured.");
            }
            panel = panel.child(
                "Reported by Meta billing. Recent activity can take up to an hour to appear.",
            );
        } else if state.notice.is_empty() {
            panel = panel.child(detail(cx).child("Connect to see your balance and monthly spending."));
        }
        if !state.notice.is_empty() {
            panel = panel.child(state.notice.clone());
        }
        let mut row = actions()
            .child(
                Button::new("ordinary.billing.reader.connect").rounded_full()
                    .label("Connect Meta billing")
                    .on_activate(
                        busy,
                        cx.listener(|v, _, window, cx| {
                            let profile = v.saved.profile.clone();
                            let windows = v.billing_windows.get_or_insert_with(|| {
                                crate::webview::billing::BillingWindows::new(profile)
                            });
                            let result = windows.open_reader(cx);
                            let observer = windows.observe_reader(cx);
                            let state = &mut v.settings_routes.statement;
                            state.leave();
                            state.observer = observer;
                            state.notice = match result {
                                Ok(()) => {
                                    "Refresh billing after the Meta billing page has loaded.".into()
                                }
                                Err(message) => message,
                            };
                            v.watch_billing_statement(window, cx);
                            cx.notify();
                        }),
                    ),
            );
        if current.is_some() || state.observer.is_some() || !state.notice.is_empty() {
            row = row.child(
                Button::new("ordinary.billing.reader.refresh").ghost().rounded_full()
                    .label("Refresh billing")
                    .on_activate(
                        busy || state.busy,
                        cx.listener(|v, _, _, cx| v.refresh_billing_statement(cx)),
                    ),
            );
        }
        panel.child(row.child(Button::new("ordinary.billing.overview.payments").ghost().rounded_full()
            .label("Payments").on_activate(busy, cx.listener(|v, _, _, cx| {
                v.open_billing_checkout(crate::webview::billing::Destination::ApiBilling, cx);
            }))))
    }

    pub(in crate::ordinary_startup_view) fn watch_billing_statement(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.settings_routes.statement;
        if state.activation.is_none() {
            state.activation = Some(cx.observe_window_activation(w, |v, w, cx| {
                if w.is_window_active()
                    && v.selected_settings_category() == Some("billing")
                    && v.settings_routes.analytics.tab == BillingTab::Overview
                {
                    if v.billing_windows.is_some() {
                        v.refresh_billing_statement(cx);
                    }
                    if v.settings_routes.payer.may_refresh() {
                        v.load_payer(cx);
                    }
                }
            }));
        }
        if state.refresh_timer.is_none() {
            state.refresh_timer = Some(cx.spawn(async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(300))
                        .await;
                    if !view
                        .update(cx, |v, cx| {
                            if v.closing
                                || v.selected_settings_category() != Some("billing")
                                || v.settings_routes.analytics.tab != BillingTab::Overview
                            {
                                return false;
                            }
                            if v.billing_windows.is_some() {
                                v.refresh_billing_statement(cx);
                            }
                            true
                        })
                        .unwrap_or(false)
                    {
                        break;
                    }
                }
            }));
        }
    }

    fn verify_billing_link(&mut self, expected: &str, w: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.settings_routes.statement;
        let Some(review) = self.settings_routes.payer.review.clone() else {
            return;
        };
        if state.busy || self.settings_routes.payer.writing {
            return;
        }
        let Some(windows) = &self.billing_windows else {
            return;
        };
        if !state.observation.as_ref().is_some_and(|r| {
            r.account_id.as_deref() == Some(expected) && windows.billing_observation_current(r, cx)
        }) {
            return;
        }
        let Some(receiver) = windows.read_billing(cx) else {
            state.notice = "Refresh billing before linking this account.".into();
            cx.notify();
            return;
        };
        let expected = expected.to_owned();
        let ticket = state.ticket;
        state.busy = true;
        state.notice = "Verifying the billing account…".into();
        cx.spawn_in(w, async move |view, cx| {
            let fresh = receiver.recv().await.ok().flatten();
            let _ = view.update_in(cx, |v, w, cx| {
                let state = &mut v.settings_routes.statement;
                if state.ticket != ticket {
                    return;
                }
                state.busy = false;
                let proof = fresh
                    .as_ref()
                    .and_then(|r| v.billing_windows.as_ref()?.billing_link_proof(r, cx));
                if let Some((id, token)) = proof.filter(|(id, _)| {
                    id == &expected
                        && v.settings_routes
                            .payer
                            .review
                            .as_ref()
                            .is_some_and(|now| Arc::ptr_eq(now, &review))
                }) {
                    state.notice.clear();
                    state.observation = fresh;
                    v.change_payer(super::payer::Action::Link(id, token), w, cx);
                } else {
                    state.notice =
                        "The billing account or selected key changed. Review it again.".into();
                    state.observation = None;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::ordinary_startup_view) fn refresh_billing_statement(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.selected_settings_category() != Some("billing")
            || self.settings_routes.analytics.tab != BillingTab::Overview
            || self.closing
        {
            return;
        }
        let state = &mut self.settings_routes.statement;
        if state.busy {
            return;
        }
        if state.observer.is_none() {
            state.observer = self
                .billing_windows
                .as_ref()
                .and_then(|owner| owner.observe_reader(cx));
        }
        let Some(receiver) = self
            .billing_windows
            .as_ref()
            .and_then(|w| w.read_billing(cx))
        else {
            state.observation = None;
            state.notice = "Connect Meta billing and refresh after the page loads.".into();
            cx.notify();
            return;
        };
        state.ticket = state.ticket.wrapping_add(1);
        let ticket = state.ticket;
        state.busy = true;
        state.observation = None;
        state.notice = "Reading billing amounts…".into();
        cx.spawn(async move |view, cx| {
            let result = receiver.recv().await.ok().flatten();
            let _ = view.update(cx, |view, cx| {
                let state = &mut view.settings_routes.statement;
                if state.ticket != ticket {
                    return;
                }
                state.busy = false;
                state.observation = result.filter(|receipt| {
                    view.billing_windows
                        .as_ref()
                        .is_some_and(|owner| owner.billing_observation_current(receipt, cx))
                });
                state.notice = if state.observation.is_none() {
                    "Billing amounts are unavailable. Refresh after the billing page loads.".into()
                } else {
                    String::new()
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
