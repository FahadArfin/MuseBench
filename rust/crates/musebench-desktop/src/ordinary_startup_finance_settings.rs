use super::{finance_text, FinanceBrowse, OrdinaryStartupView};
use super::super::Section;
use crate::accessibility::DirectButtonActivation;
use gpui_kit::{
    base::input::InputAccessibility,
    component::{
        button::Button,
        input::{Input, InputState},
    },
    *,
};
use musebench_platform::ordinary_profile::FinancePublicationError;
use zeroize::Zeroizing;
use std::sync::Arc;

// This is the fixed destination of the original Finance setup link.
const PLAID_DASHBOARD: &str = "https://dashboard.plaid.com/";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Environment {
    Sandbox,
    Production,
    ConfirmedProduction,
}

impl Environment {
    fn for_save(self) -> Option<&'static str> {
        match self {
            Self::Sandbox => Some("sandbox"),
            Self::Production => None,
            Self::ConfirmedProduction => Some("production"),
        }
    }
}

// Local CSV-only dashboards have no provider marker. A configured source
// requires both an affirmative edit grant and a recognized environment.
fn editable_settings(state: &serde_json::Value) -> Option<(i64, Environment)> {
    if state["readOnly"] == true || state["settingsEditable"] == false
        || state["linkPending"] == true || state["linkUncertain"] == true
        || state["banks"].as_array().is_some_and(|banks| !banks.is_empty())
    {
        return None;
    }
    let revision = state["revision"].as_i64()?;
    let environment = if state["savedProvider"] == true {
        if state["settingsEditable"] != true { return None; }
        match state["environment"].as_str()? {
            "sandbox" => Environment::Sandbox,
            "production" => Environment::Production,
            _ => return None,
        }
    } else if state["environment"].is_null() && state["configured"] != true {
        Environment::Sandbox
    } else {
        return None;
    };
    Some((revision, environment))
}

struct Form {
    client_id: Entity<InputState>,
    secret: Entity<InputState>,
    basis: (i64, Environment),
    environment: Environment,
}
#[derive(Default)]
pub(super) struct Settings {
    form: Option<Form>,
    message: String,
    dashboard_review: Option<Arc<(u64, i64)>>,
}
impl Settings {
    pub(super) fn active(&self) -> bool { self.form.is_some() }
}
impl FinanceBrowse {
    fn settings_basis(&self) -> Option<(i64, Environment)> {
        if self.busy || self.writing || self.requires_reopen || self.owner.is_none() {
            return None;
        }
        editable_settings(self.state.as_ref()?)
    }

    pub(super) fn can_open_settings(&self) -> bool {
        !self.settings.active() && self.settings_basis().is_some()
    }
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let Some(basis) = self.settings_basis() else { return };
        if self.settings.active() { return; }
        let client_id = cx.new(|cx| {
            let mut input = InputState::new(window, cx).masked(true).placeholder("Plaid client ID");
            input.set_accessibility(
                InputAccessibility::new(Some(Role::TextInput))
                    .with_label(Some("Plaid client ID".into()))
                    .with_value_exposed(false),
            );
            input
        });
        let secret = cx.new(|cx| {
            let mut input = InputState::new(window, cx)
                .masked(true)
                .placeholder("Plaid secret");
            input.set_accessibility(
                InputAccessibility::new(Some(Role::TextInput))
                    .with_label(Some("Plaid secret".into()))
                    .with_value_exposed(false),
            );
            input
        });
        self.settings = Settings {
            form: Some(Form { client_id, secret, basis, environment: basis.1 }),
            message: String::new(),
            dashboard_review: None,
        };
        cx.notify();
    }
    fn save_settings(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let Some(form) = self.settings.form.as_ref() else {
            return;
        };
        if self.settings_basis() != Some(form.basis) { return; }
        let Some(environment) = form.environment.for_save() else { return };
        let revision = form.basis.0;
        if form
            .client_id
            .update(cx, |i, cx| i.marked_text_range(window, cx).is_some())
            || form
                .secret
                .update(cx, |i, cx| i.marked_text_range(window, cx).is_some())
        {
            return;
        }
        let client_id = Zeroizing::new(form.client_id.read(cx).value().to_string());
        let secret = Zeroizing::new(form.secret.read(cx).value().to_string());
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.settings.form = None;
        self.settings.dashboard_review = None;
        self.busy = true;
        self.writing = true;
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            let result = owner.configure_local(revision, &client_id, &secret, environment);
            (owner, result)
        });
        cx.spawn(async move |this,cx| {
            let (owner,result) = task.await;
            let _ = this.update(cx, |this,cx| {
                let finance = &mut this.finance;
                if finance.generation != generation { return; }
                finance.owner = Some(owner); finance.busy = false; finance.writing = false;
                match result {
                    Ok(_) => { finance.settings.message = "Connection settings saved locally.".into(); finance.request(cx); }
                    Err(FinancePublicationError::Unknown) => { finance.requires_reopen = true; finance.state = None; finance.overview = None; }
                    Err(_) => { finance.settings.message = "Settings were not saved. Check the details and finish or disconnect any linked banks first.".into(); }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    // The dashboard can be needed to revoke an uncertain bank connection, so
    // it has its own read-only review independent of the credential edit grant.
    fn dashboard_basis(&self) -> Option<(u64, i64)> {
        if self.busy || self.writing || self.requires_reopen || self.owner.is_none()
            || self.read_only() || self.example.is_some() || self.modal_active()
        {
            return None;
        }
        Some((self.generation, self.state.as_ref()?["revision"].as_i64()?))
    }

    fn dashboard_controls(&self, mut panel: Div, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let basis = self.dashboard_basis();
        let review = self.settings.dashboard_review.as_ref()
            .filter(|r| Some(*r.as_ref()) == basis).cloned();
        if let Some(review) = review {
            let cancel = review.clone();
            panel = panel.child("Review the Plaid dashboard address. The default browser may use a different account.")
                .child(finance_text("startup.finance.settings.dashboard.address", Role::Label, PLAID_DASHBOARD))
                .child(Button::new("startup.finance.settings.dashboard.confirm")
                    .label("Open Plaid dashboard in default browser")
                    .on_activate(false, cx.listener(move |view, _, w, cx| {
                        if view.section != Section::Finance || view.closing || view.busy()
                            || !w.is_visible() || !w.is_window_active()
                            || view.finance.dashboard_basis() != Some(*review)
                            || !Arc::ptr_eq(&view.finance.profile, &view.saved.profile)
                            || !view.finance.settings.dashboard_review.as_ref()
                                .is_some_and(|current| Arc::ptr_eq(current, &review))
                        {
                            return;
                        }
                        if view.finance.settings.form.as_ref().is_some_and(|form|
                            form.client_id.update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
                                || form.secret.update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
                        ) {
                            return;
                        }
                        view.finance.settings.dashboard_review = None;
                        if view.saved.profile.revalidate().is_err() {
                            view.finance.settings.message = "The current profile changed. Reopen Finance to review the browser link.".into();
                        } else {
                            cx.open_url(PLAID_DASHBOARD);
                            view.finance.settings.message = "Requested opening the Plaid dashboard in your default browser.".into();
                        }
                        cx.notify();
                    })))
                .child(Button::new("startup.finance.settings.dashboard.cancel")
                    .label("Cancel browser link")
                    .on_activate(false, cx.listener(move |view, _, _, cx| {
                        if view.finance.settings.dashboard_review.as_ref()
                            .is_some_and(|current| Arc::ptr_eq(current, &cancel))
                        {
                            view.finance.settings.dashboard_review = None;
                            cx.notify();
                        }
                    })));
        } else {
            panel = panel.child(Button::new("startup.finance.settings.dashboard")
                .label("Review Plaid dashboard link")
                .on_activate(basis.is_none(), cx.listener(move |view, _, w, cx| {
                    let Some(basis) = basis else { return };
                    if view.section != Section::Finance || view.closing || view.busy()
                        || !w.is_visible() || !w.is_window_active()
                        || view.finance.dashboard_basis() != Some(basis)
                        || !Arc::ptr_eq(&view.finance.profile, &view.saved.profile)
                    {
                        return;
                    }
                    view.finance.settings.dashboard_review = Some(Arc::new(basis));
                    cx.notify();
                })));
        }
        panel
    }

    pub(super) fn settings_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().gap_2().child(
            Button::new("startup.finance.settings.open")
                .label("Connection settings")
                .on_activate(
                    !self.can_open_settings(),
                    cx.listener(|this, _, window, cx| this.finance.open_settings(window, cx)),
                ),
        );
        if let Some(form) = &self.settings.form {
            let editor = form.client_id.entity_id();
            let environment = form.environment;
            let blocked = self.settings_basis() != Some(form.basis);
            panel = panel.child(finance_text("startup.finance.settings.heading",Role::Heading,"Plaid connection settings"))
                .child("Enter both credentials to save them locally. Saved values stay hidden. Choose Connect accounts separately to start a bank link.")
                .child(Input::new(&form.client_id).aria_label("Plaid client ID"))
                .child(Input::new(&form.secret).aria_label("Plaid secret"));
            panel = panel
                .child(
                    Button::new("startup.finance.settings.environment")
                        .label(if environment != Environment::Sandbox {
                            "Environment: Production"
                        } else {
                            "Environment: Sandbox"
                        })
                        .on_activate(
                            blocked,
                            cx.listener(move |this, _, _, cx| {
                                let Some(form) = this.finance.settings.form.as_mut() else { return };
                                if form.client_id.entity_id() != editor || form.environment != environment { return; }
                                form.environment = match environment {
                                    Environment::Sandbox => Environment::Production,
                                    _ => Environment::Sandbox,
                                };
                                cx.notify();
                            }),
                        ),
                );
            if blocked && !self.busy {
                panel = panel.child("The Finance settings changed or are locked. Cancel this draft and reopen settings before saving.");
            }
            if environment != Environment::Sandbox {
                panel = panel.child(finance_text("startup.finance.settings.warning", Role::Status,
                    "Your Plaid application must have Production access for Transactions and the required institution approvals. Connecting may incur Plaid fees under your agreement."));
                if environment == Environment::Production {
                    panel = panel.child(Button::new("startup.finance.settings.acknowledge")
                        .label("I understand the Production requirements and possible fees")
                        .on_activate(blocked, cx.listener(move |this, _, _, cx| {
                            let Some(form) = this.finance.settings.form.as_mut() else { return };
                            if form.client_id.entity_id() != editor || form.environment != Environment::Production { return; }
                            form.environment = Environment::ConfirmedProduction;
                            cx.notify();
                        })));
                }
            }
            panel = panel.child(
                    Button::new("startup.finance.settings.save")
                        .label("Save connection settings")
                        .on_activate(
                            blocked || environment.for_save().is_none(),
                            cx.listener(move |this, _, window, cx| {
                                if !this.finance.settings.form.as_ref().is_some_and(|f|
                                    f.client_id.entity_id() == editor && f.environment == environment) { return; }
                                this.finance.save_settings(window, cx)
                            }),
                        ),
                )
                .child(
                    Button::new("startup.finance.settings.cancel")
                        .label("Cancel")
                        .on_activate(
                            self.busy,
                            cx.listener(move |this, _, _, cx| {
                                if !this.finance.settings.form.as_ref().is_some_and(|f| f.client_id.entity_id() == editor) { return; }
                                this.finance.settings.form = None;
                                this.finance.settings.dashboard_review = None;
                                cx.notify();
                            }),
                        ),
                );
        }
        panel = self.dashboard_controls(panel, cx);
        if !self.settings.message.is_empty() {
            panel = panel.child(self.finance_notice(
                "startup.finance.settings.message",
                &self.settings.message, true, |f| &mut f.settings.message, cx,
            ));
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::{editable_settings, Environment};
    use serde_json::json;

    #[::core::prelude::v1::test]
    fn finance_settings_reopen_saved_environment_without_reusing_consent() {
        let local = json!({"revision":0});
        assert!(matches!(editable_settings(&local), Some((0, Environment::Sandbox))));
        let mut state = json!({
            "revision":3, "savedProvider":true, "settingsEditable":true,
            "environment":"production", "banks":[]
        });
        assert!(matches!(editable_settings(&state), Some((3, Environment::Production))));
        assert_eq!(Environment::Production.for_save(), None);
        assert_eq!(Environment::ConfirmedProduction.for_save(), Some("production"));
        state["environment"] = json!("sandbox");
        assert!(matches!(editable_settings(&state), Some((3, Environment::Sandbox))));
        assert_eq!(Environment::Sandbox.for_save(), Some("sandbox"));
    }

    #[::core::prelude::v1::test]
    fn finance_settings_reject_locked_and_unrecognized_saved_sources() {
        let state = json!({
            "revision":3, "savedProvider":true, "settingsEditable":true,
            "environment":"production"
        });
        for (key, value) in [
            ("environment", json!(null)),
            ("environment", json!("unknown")),
            ("settingsEditable", json!(null)),
            ("settingsEditable", json!(false)),
            ("readOnly", json!(true)),
            ("linkPending", json!(true)),
            ("linkUncertain", json!(true)),
            ("banks", json!([{"id":"bank"}])),
        ] {
            let mut locked = state.clone();
            locked[key] = value;
            assert!(editable_settings(&locked).is_none(), "{key}");
        }
    }
}
