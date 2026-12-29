use super::*;
use gpui_kit::base::input::InputAccessibility;
use gpui_kit::component::input::{Input, InputState};
use musebench_platform::ordinary_profile::{
    NativeBillingError, NativeBillingMode, NativeBillingOwner, NativeBillingReview,
};
use musebench_platform::process::NativeAccountLoginProgress;
use musebench_platform::protection::SecretBytes;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(in super::super) struct PayerPane {
    ticket: u64,
    pub(in super::super) onboarding: Option<SignIn>,
    pub(super) review: Option<Arc<NativeBillingReview>>,
    input: Option<Entity<InputState>>,
    reading: bool,
    login: Option<NativeAccountLoginProgress>,
    close_after_login: bool,
    pub(in super::super) writing: bool,
    current: Option<Arc<AtomicBool>>,
    notice: String,
}
impl PayerPane {
    pub(super) fn using_api(&self) -> bool {
        self.review
            .as_ref()
            .is_some_and(|r| r.snapshot().mode == NativeBillingMode::Api)
    }
    pub(in super::super) fn private_input_visible(&self) -> bool {
        self.input.is_some() || self.login.is_some()
    }
    #[cfg(feature = "standalone")]
    pub(super) fn may_refresh(&self) -> bool {
        self.input.is_none() && !self.reading && !self.writing
    }
    pub(in super::super) fn cancel_login(&mut self, close: bool) -> bool {
        if self.login.is_none() {
            return false;
        }
        if let Some(current) = &self.current {
            current.store(false, Ordering::Release);
        }
        self.login = Some(NativeAccountLoginProgress::default());
        self.close_after_login |= close;
        self.notice = "Closing Muse sign-in…".into();
        true
    }
    pub(in super::super) fn leave(&mut self) {
        if let Some(current) = &self.current {
            current.store(false, Ordering::Release);
        }
        self.input = None;
        self.onboarding = None;
        self.login = None;
        self.review = None;
        self.reading = false;
        self.ticket = self.ticket.wrapping_add(1);
        self.notice.clear();
    }
}
impl Drop for PayerPane {
    fn drop(&mut self) {
        self.leave();
    }
}
pub(super) enum Action {
    Save,
    Api,
    Account,
    Login,
    #[cfg(feature = "standalone")]
    Link(String, Arc<AtomicBool>),
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn load_payer(&mut self, cx: &mut Context<Self>) {
        if self.selected_settings_category() != Some("billing")
            || self.settings_routes.analytics.tab != BillingTab::Overview
        {
            return;
        }
        let pane = &mut self.settings_routes.payer;
        if pane.writing || pane.reading {
            return;
        }
        pane.ticket = pane.ticket.wrapping_add(1);
        let ticket = pane.ticket;
        pane.review = None;
        pane.reading = true;
        pane.notice = "Reading billing method…".into();
        let profile = self.saved.profile.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { NativeBillingOwner::open(profile)?.review() })
                .await;
            let _ = view.update(cx, |v, cx| {
                let pane = &mut v.settings_routes.payer;
                if pane.ticket != ticket {
                    return;
                }
                pane.reading = false;
                match result {
                    Ok(review) => {
                        pane.review = Some(Arc::new(review));
                        pane.notice.clear();
                    }
                    Err(error) => pane.notice = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn payer_panel(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let pane = &self.settings_routes.payer;
        let mut panel = div().flex().flex_col().gap_2();
        if !pane.notice.is_empty() {
            panel = panel.child(pane.notice.clone());
        }
        if let Some(progress) = &pane.login {
            if let Some(code) = &progress.user_code {
                panel = panel.child(format!("Enter this code on the Muse sign-in page: {code}"));
            }
            if let Some(url) = &progress.login_url {
                let dest = url.clone();
                panel = panel.child(
                    Button::new("ordinary.billing.login.open")
                        .label("Open sign-in")
                        .on_activate(
                            false,
                            cx.listener(move |v, _, _, cx| {
                                if v.settings_routes
                                    .payer
                                    .login
                                    .as_ref()
                                    .and_then(|p| p.login_url.as_ref())
                                    == Some(&dest)
                                {
                                    cx.open_url(&dest);
                                }
                            }),
                        ),
                );
            }
            return panel.child(
                Button::new("ordinary.billing.login.cancel")
                    .label("Cancel sign-in")
                    .on_activate(
                        false,
                        cx.listener(|v, _, _, cx| {
                            v.settings_routes.payer.cancel_login(false);
                            cx.notify();
                        }),
                    ),
            );
        }
        let Some(review) = &pane.review else {
            return panel.child(
                Button::new("ordinary.billing.payer.review")
                    .label("Review billing method")
                    .on_activate(
                        busy || pane.reading || pane.writing,
                        cx.listener(|v, _, _, cx| v.load_payer(cx)),
                    ),
            );
        };
        let disabled = busy || pane.writing || self.settings_routes.account.running();
        let snapshot = review.snapshot();
        panel = panel.child(detail(cx).child(match snapshot.mode {
            NativeBillingMode::Cli => "Billing method · Muse CLI sign-in",
            NativeBillingMode::Account => "Billing method · Muse Code account",
            NativeBillingMode::Api => "Billing method · API credits",
        }));
        let account_blocked = self.settings_routes.account.sign_in_blocked();
        let mut row = actions();
        row = row.child(
            Button::new("ordinary.billing.login.start")
                .primary().rounded_full()
                .label("Sign in to Muse Code")
                .on_activate(
                    disabled || account_blocked,
                    cx.listener(|v, _, w, cx| {
                        if v.settings_routes.account.sign_in_blocked() {
                            return;
                        }
                        v.begin_code_sign_in(false, cx);
                        if v.settings_routes.payer.onboarding.is_some()
                            && v.settings_routes.account.payer_cli().is_none()
                        {
                            v.discover_billing_cli(w, cx);
                        }
                    }),
                ),
        );
        if self.settings_routes.account.payer_cli().is_some() {
            row = row.child(
                Button::new("ordinary.billing.payer.account").rounded_full()
                    .label("Use signed-in account")
                    .on_activate(
                        disabled || account_blocked,
                        cx.listener(|v, _, w, cx| v.change_payer(Action::Account, w, cx)),
                    ),
            );
        } else if !account_blocked {
            row = row.child(
                Button::new("ordinary.billing.find-installed")
                    .ghost()
                    .rounded_full()
                    .label("Find installed Muse Code")
                    .on_activate(
                        disabled,
                        cx.listener(|v, _, w, cx| v.discover_billing_cli(w, cx)),
                    ),
            );
        }
        if snapshot.has_api_key && snapshot.mode != NativeBillingMode::Api {
            row = row.child(
                Button::new("ordinary.billing.payer.api").rounded_full()
                    .label("Use saved API key")
                    .on_activate(
                        disabled,
                        cx.listener(|v, _, w, cx| v.change_payer(Action::Api, w, cx)),
                    ),
            );
        }
        if let Some(input) = &pane.input {
            let panel = panel.child(row);
            #[cfg(feature = "standalone")]
            let panel = panel.child(
                Button::new("ordinary.billing.payer.keys")
                    .label("Get an API key")
                    .on_activate(
                        disabled,
                        cx.listener(|view, _, _, cx| {
                            use crate::webview::billing::{BillingWindows, Destination};
                            let windows = view.billing_windows.get_or_insert_with(|| {
                                BillingWindows::new(view.saved.profile.clone())
                            });
                            if let Err(message) = windows.open(Destination::ApiKeys, cx) {
                                view.settings_routes.payer.notice = message;
                            }
                            cx.notify();
                        }),
                    ),
            );
            panel
                .child(Input::new(input).aria_label("Billing API key"))
                .child(
                    Button::new("ordinary.billing.payer.save")
                        .label("Save and use API key")
                        .on_activate(
                            disabled,
                            cx.listener(|v, _, w, cx| v.change_payer(Action::Save, w, cx)),
                        ),
                )
                .child(
                    Button::new("ordinary.billing.payer.cancel")
                        .label("Cancel")
                        .on_activate(
                            disabled,
                            cx.listener(|v, _, _, cx| {
                                v.settings_routes.payer.input = None;
                                cx.notify();
                            }),
                        ),
                )
        } else {
            panel.child(row.child(
                Button::new("ordinary.billing.payer.add").rounded_full()
                    .label(if snapshot.has_api_key {
                        "Replace API key"
                    } else {
                        "Add API key"
                    })
                    .on_activate(
                        disabled,
                        cx.listener(|v, _, w, cx| {
                            v.settings_routes.payer.input = Some(cx.new(|cx| {
                                let mut input = InputState::new(w, cx).masked(true);
                                input.set_accessibility(
                                    InputAccessibility::new(Some(Role::TextInput))
                                        .with_label(Some("Billing API key".into()))
                                        .with_value_exposed(false),
                                );
                                input
                            }));
                            cx.notify();
                        }),
                    ),
            ))
        }
    }
    pub(super) fn change_payer(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing
            || self.selected_settings_category() != Some("billing")
            || self.settings_routes.analytics.tab != BillingTab::Overview
            || self.settings_routes.payer.writing
            || self.settings_routes.account.running()
        {
            return;
        }
        let Some(review) = self.settings_routes.payer.review.clone() else {
            return;
        };
        let cli = self.settings_routes.account.payer_cli();
        if matches!(action, Action::Account | Action::Login)
            && (cli.is_none() || self.settings_routes.account.sign_in_blocked())
        {
            self.settings_routes.payer.notice = "Verify Muse Code again to continue.".into();
            cx.notify();
            return;
        }
        let key = if matches!(action, Action::Save) {
            let Some(input) = &self.settings_routes.payer.input else {
                return;
            };
            if input.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) {
                return;
            }
            let value = input.read(cx).value();
            if !(10..=8192).contains(&value.encode_utf16().count())
                || value
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_ascii_control() || c == '\u{feff}')
            {
                self.settings_routes.payer.notice = "Enter a valid API key without spaces.".into();
                cx.notify();
                return;
            }
            Some(SecretBytes::new(value.as_bytes().to_vec()))
        } else {
            None
        };
        let current = Arc::new(AtomicBool::new(true));
        let pane = &mut self.settings_routes.payer;
        pane.current = Some(current.clone());
        pane.input = None;
        pane.writing = true;
        let login = matches!(action, Action::Login);
        let (updates, events) = async_channel::bounded(1);
        if login {
            pane.login = Some(NativeAccountLoginProgress::default());
            pane.close_after_login = false;
            let active = current.clone();
            cx.spawn(async move |view, cx| {
                while let Ok(progress) = events.recv().await {
                    if !active.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = view.update(cx, |v, cx| {
                        let pane = &mut v.settings_routes.payer;
                        if pane
                            .current
                            .as_ref()
                            .is_some_and(|owner| Arc::ptr_eq(owner, &active))
                            && pane.login.is_some()
                        {
                            pane.login = Some(progress);
                            pane.notice = "Finish signing in with Muse.".into();
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
        pane.notice = "Checking for active work…".into();
        let profile = self.saved.profile.clone();
        cx.spawn_in(w, async move |view, cx| {
            let end = Instant::now() + Duration::from_secs(20);
            let result = loop {
                if !current.load(Ordering::Acquire) || Instant::now() >= end {
                    break Err(NativeBillingError::Busy);
                }
                match view.update_in(cx, |v, _, cx| {
                    if v.closing
                        || v.busy_behind_document(false)
                        || v.schedule_runtime.present()
                        || v.settings_routes.account.running()
                    {
                        return Err(());
                    }
                    v.drain_idle_billing_connections(cx)
                }) {
                    Ok(Ok(false)) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(80))
                            .await
                    }
                    Ok(Ok(true)) => {
                        let active = current.clone();
                        break cx
                            .background_executor()
                            .spawn(async move {
                                let idle = || active.load(Ordering::Acquire);
                                match action {
                                    Action::Save => NativeBillingOwner::open(profile)?
                                        .save_api_key(
                                            &review,
                                            key.ok_or(NativeBillingError::Invalid)?,
                                            idle,
                                        ),
                                    Action::Api => {
                                        NativeBillingOwner::open(profile)?.select_api(&review, idle)
                                    }
                                    #[cfg(feature = "standalone")]
                                    Action::Link(id, proof) => NativeBillingOwner::open(profile)?
                                        .link_billing(&review, &id, || {
                                            idle() && proof.load(Ordering::Acquire)
                                        }),
                                    Action::Login => {
                                        let (image, selection) =
                                            cli.ok_or(NativeBillingError::Unavailable)?;
                                        OrdinaryWorker::login_saved_account(
                                            profile,
                                            &image,
                                            &selection,
                                            &review,
                                            Instant::now() + Duration::from_secs(180),
                                            idle,
                                            |progress| {
                                                let _ = updates.force_send(progress);
                                            },
                                        )
                                    }
                                    Action::Account => {
                                        let (image, selection) =
                                            cli.ok_or(NativeBillingError::Unavailable)?;
                                        OrdinaryWorker::select_saved_billing_account(
                                            profile, &image, &selection, &review, end, idle,
                                        )
                                    }
                                }
                            })
                            .await;
                    }
                    _ => break Err(NativeBillingError::Busy),
                }
            };
            let _ = view.update_in(cx, |v, w, cx| {
                let pane = &mut v.settings_routes.payer;
                let close = std::mem::take(&mut pane.close_after_login);
                let updated = result.is_ok() && current.load(Ordering::Acquire);
                let uncertain = matches!(&result, Err(NativeBillingError::Unknown));
                pane.login = None;
                pane.writing = false;
                pane.current = None;
                if current.load(Ordering::Acquire) {
                    match result {
                        Ok(review) => {
                            pane.review = Some(Arc::new(review));
                            pane.notice = "Billing method saved.".into();
                        }
                        Err(error) => {
                            pane.review = None;
                            pane.notice = error.to_string();
                        }
                    }
                }
                if login && !current.load(Ordering::Acquire) {
                    pane.review = None;
                    pane.notice = if uncertain {
                        NativeBillingError::Unknown.to_string()
                    } else {
                        "Sign-in closed. Review the current billing method.".into()
                    };
                }
                if updated && !close {
                    if let Some(flow) = pane.onboarding.as_mut().filter(|_| login) {
                        flow.connected = true;
                        pane.notice.clear();
                        v.invalidate_cli_account_snapshots();
                    } else {
                        v.refresh_after_payer(w, cx);
                    }
                }
                if close && !uncertain && v.allow_native_close(w, cx) {
                    w.remove_window();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

include!("ordinary_code_sign_in.rs");
