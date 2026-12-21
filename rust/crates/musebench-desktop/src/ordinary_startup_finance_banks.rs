use super::{finance_text, FinanceBrowse, OrdinaryStartupView};
use crate::accessibility::DirectButtonActivation;
use chrono::{SecondsFormat, Utc};
use gpui_kit::{component::button::Button, *};
use musebench_platform::ordinary_profile::{FinanceBankAction, FinanceBankReview};

fn bank_sync_warning(bank: &serde_json::Value) -> Option<String> {
    let reason = match bank["status"].as_str()? {
        "reconnect" => "Reconnect this bank to sign in again.",
        "error" => match bank["failureReason"].as_str() {
            Some("login") => "Reconnect this bank to sign in again.",
            Some("missing") => "This bank connection is no longer available. Reconnect it.",
            Some("credentials") => "Plaid rejected the connection settings. Check your setup.",
            Some("expiredLink") => "The link session expired. Reconnect this bank.",
            Some("preparing") => "The bank is still preparing transactions. Try syncing shortly.",
            Some("rateLimit") => "Plaid requested a pause. Try syncing later.",
            Some("unavailable") => "The bank is temporarily unavailable. Try syncing later.",
            Some("connection") => "Could not reach Plaid. Check your connection and try again.",
            Some("changed") => "Transactions changed during sync. Try syncing again.",
            Some("responseLimit") => "Plaid returned more data than this app can process. This update was not applied.",
            Some("limit") => "This update exceeded the supported sync size.",
            Some("currency") => "The bank returned an unsupported or missing currency.",
            Some("amount") => "A balance or transaction amount could not be processed.",
            Some("incomplete") => "The bank returned incomplete data. Try syncing again.",
            _ => "The bank update could not be completed. Try syncing again.",
        },
        _ => return None,
    };
    Some(format!("{reason} Balances and transactions for this bank may be out of date."))
}

#[derive(Default)]
pub(super) struct BankPane {
    review: Option<FinanceBankReview>,
    message: String,
    transient: Option<std::sync::Arc<()>>,
}
impl BankPane {
    pub(super) fn active(&self) -> bool { self.review.is_some() }

    fn notice(&mut self, text: &str, transient: bool) {
        self.message = text.to_owned();
        self.transient = transient.then(|| std::sync::Arc::new(()));
    }

    fn dismissible(&self, state: &serde_json::Value) -> bool {
        self.transient.is_some() && !self.active()
            && state["linkPending"] == false && state["linkUncertain"] == false
    }
}
impl FinanceBrowse {
    pub(super) fn cancel_bank_review(&mut self) {
        self.banks.review = None;
        if let Some(owner) = self.owner.as_mut() {
            owner.cancel_bank_review();
        }
    }
    pub(super) fn review_bank(&mut self, action: FinanceBankAction, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.banks.active() || !self.saved_provider()
            || self.read_only() || self.example.is_some() || self.modal_active()
        {
            return;
        }
        let Some(revision) = self.state.as_ref().and_then(|v| v["revision"].as_i64()) else {
            return;
        };
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.busy = true;
        self.banks = BankPane::default();
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            let result = owner.bank_review(revision, action);
            (owner, result)
        });
        cx.spawn(async move |this, cx| {
            let (owner, result) = task.await;
            let _ = this.update(cx, |this, cx| {
                let f = &mut this.finance;
                if f.generation != generation {
                    return;
                }
                f.owner = Some(owner);
                f.busy = false;
                match result {
                    Ok(review) => f.banks.review = Some(review),
                    Err(error) => f.banks.notice(error.message(), !error.unknown()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn run_bank(&mut self, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen {
            return;
        }
        let Some(review) = self.banks.review.take() else {
            return;
        };
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.busy = true;
        self.writing = true;
        self.sources.reset_reviews();
        self.discard_import_review();
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            let result = owner.bank_run(&review, || {
                Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
            });
            (owner, result)
        });
        cx.spawn(async move |this, cx| {
            let (owner, result) = task.await;
            let _ = this.update(cx, |this, cx| {
                let f = &mut this.finance;
                if f.generation != generation {
                    return;
                }
                f.owner = Some(owner);
                f.busy = false;
                f.writing = false;
                match result {
                    Ok(receipt) => {
                        if let Some(url) = receipt.hosted_url() {
                            cx.open_url(url);
                            f.banks.notice("Finish connecting in your browser, then choose Check connection.", false);
                        } else {
                            f.banks.notice("Saved bank data updated.", true);
                        }
                        f.request(cx);
                    }
                    Err(error) => {
                        f.banks.notice(error.message(), !error.unknown());
                        if error.needs_reopen() {
                            f.requires_reopen = true;
                            f.state = None;
                            f.overview = None;
                        } else {
                            // A lost token exchange keeps its persisted marker.
                            f.request(cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn bank_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let Some(state) = self.state.as_ref() else {
            return div();
        };
        let mut panel = div().flex().flex_col().gap_2();
        if !self.banks.message.is_empty() {
            panel = panel.child(finance_text(
                "startup.finance.banks.message",
                Role::Status,
                self.banks.message.clone(),
            ));
            if let Some(token) = self.banks.transient.clone().filter(|_| self.banks.dismissible(state)) {
                panel = panel.child(Button::new("startup.finance.banks.notice.dismiss")
                    .label("Dismiss bank notice")
                    .on_activate(self.busy, cx.listener(move |this, _, _, cx| {
                        let f = &mut this.finance;
                        if f.busy || f.requires_reopen || f.example.is_some()
                            || !f.banks.transient.as_ref().is_some_and(|t| std::sync::Arc::ptr_eq(t, &token))
                            || !f.state.as_ref().is_some_and(|s| f.banks.dismissible(s))
                        {
                            return;
                        }
                        f.banks.notice("", false);
                        cx.notify();
                    })));
            }
        }
        if let Some(review) = &self.banks.review {
            let mut text = review.description().to_owned();
            if review.environment() == "production" {
                text.push_str(" This uses your production Plaid application. Bank connections may incur fees under your agreement.");
            } else {
                text.push_str(" This connection is configured for Plaid Sandbox.");
            }
            return panel
                .child(finance_text(
                    "startup.finance.banks.review",
                    Role::Group,
                    text,
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("startup.finance.banks.cancel")
                                .label("Cancel")
                                .on_activate(
                                    self.busy,
                                    cx.listener(|this, _, _, cx| {
                                        this.finance.cancel_bank_review();
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            Button::new("startup.finance.banks.continue")
                                .label("Confirm reviewed bank action")
                                .on_activate(
                                    self.busy,
                                    cx.listener(|this, _, _, cx| this.finance.run_bank(cx)),
                                ),
                        ),
                );
        }
        let link = state["linkPending"] == true;
        let mut options = Vec::new();
        if link {
            if state["linkUncertain"] != true {
                options.push(("Check connection".into(), FinanceBankAction::Finish));
            }
            options.push(("Dismiss linking".into(), FinanceBankAction::Dismiss));
        } else {
            options.push(("Connect accounts".into(), FinanceBankAction::Connect));
        }
        if let Some(banks) = state["banks"].as_array().filter(|r| !r.is_empty()) {
            options.push(("Sync linked banks".into(), FinanceBankAction::SyncAll));
            for (index,bank) in banks.iter().enumerate() {
                let (Some(id), Some(name)) = (bank["id"].as_str(), bank["institution"].as_str())
                else {
                    continue;
                };
                let status=match bank["status"].as_str(){
                    Some("connected")=>"Connected",Some("preparing")=>"Preparing transactions",Some("reconnect")=>"Sign-in required",
                    Some("error")=>"Sync failed",Some("syncing")=>"Sync pending",_=>"Status unavailable",
                };
                let mut detail=format!("{name} · {status}");
                if let Some(at)=bank["lastSync"].as_str(){detail.push_str(&format!(" · Last synced {at}"));}
                if let Some(warning) = bank_sync_warning(bank) {
                    detail.push_str(" · ");
                    detail.push_str(&warning);
                }
                panel=panel.child(finance_text(format!("startup.finance.banks.status.{index}"),Role::Group,detail));
                options.push((
                    format!("Sync {name}"),
                    FinanceBankAction::SyncItem(id.into()),
                ));
                if !link {
                    options.push((
                        format!("Reconnect {name}"),
                        FinanceBankAction::Reconnect(id.into()),
                    ));
                    options.push((
                        format!("Disconnect {name}"),
                        FinanceBankAction::Disconnect(id.into()),
                    ));
                }
            }
        }
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (i, (label, action)) in options.into_iter().enumerate() {
            buttons = buttons.child(
                Button::new(SharedString::from(format!("startup.finance.bank.{i}")))
                    .label(label)
                    .on_activate(
                        self.busy,
                        cx.listener(move |this, _, _, cx| {
                            this.finance.review_bank(action.clone(), cx)
                        }),
                    ),
            );
        }
        panel.child(buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::{bank_sync_warning, BankPane};
    use serde_json::json;

    #[::core::prelude::v1::test]
    fn finance_bank_shortcuts_only_dismiss_transient_messages_without_link_warnings() {
        let mut pane = BankPane::default();
        let state = json!({"linkPending":false,"linkUncertain":false});
        pane.notice("Outcome unknown", false);
        assert!(!pane.dismissible(&state));
        pane.notice("Saved", true);
        assert!(pane.dismissible(&state));
        assert!(!pane.dismissible(&json!({})));
        for flag in ["linkPending", "linkUncertain"] {
            let mut blocked = state.clone();
            blocked[flag] = json!(true);
            assert!(!pane.dismissible(&blocked));
        }
    }

    #[::core::prelude::v1::test]
    fn bank_sync_warning_only_uses_fixed_copy_for_failed_banks() {
        let mut bank = json!({"status":"error","failureReason":"rateLimit","error":"private-marker"});
        let warning = bank_sync_warning(&bank).unwrap();
        assert!(warning.contains("pause") && warning.contains("out of date"));
        assert!(!warning.contains("private-marker"));
        bank["failureReason"] = json!("private-marker");
        let fallback = bank_sync_warning(&bank).unwrap();
        assert!(fallback.contains("out of date") && !fallback.contains("private-marker"));
        bank["status"] = json!("reconnect");
        assert!(bank_sync_warning(&bank).unwrap().contains("Reconnect"));
        for status in ["connected", "preparing", "syncing"] {
            bank["status"] = json!(status);
            assert!(bank_sync_warning(&bank).is_none());
        }
    }
}
