use super::*;
use crate::muse_image_picker::{FilePoll, MuseImagePicker};
use musebench_platform::process::{NativeAccountReceipt, NativeAccountState, ProcessError};
use musebench_platform::windows_services::VerifiedMuseExecutable;
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "ordinary_allowance_reset.rs"]
mod allowance_reset;

fn allowance_reset_summary(receipt: &NativeAccountReceipt, now: i64) -> Option<String> {
    use allowance_reset::Estimate;
    if receipt.usage_unavailable {
        return None;
    }
    let windows = receipt.usage.windows.iter().map(|w| (w.remaining_percent, w.resets_at_ms));
    match allowance_reset::estimate(windows, receipt.usage.observed_at_ms, now) {
        Estimate::NoExhaustion => None,
        Estimate::Unverified => Some("Reset estimate unavailable. A usage observation from the last five minutes is needed.".into()),
        Estimate::Incomplete => Some("Reset estimate unavailable. A reported exhausted window has no future reset time. Refresh usage.".into()),
        Estimate::Latest { count, reset_ms } => {
            let Some(time) = chrono::DateTime::from_timestamp_millis(reset_ms) else {
                return Some("Reset estimate unavailable. The reported time is outside the supported range.".into());
            };
            let noun = if count == 1 { "window" } else { "windows" };
            Some(format!("{count} exhausted {noun} reported · Latest estimated reset {}. Availability may change.",
                time.with_timezone(&chrono::Local).format("%b %d, %Y at %H:%M:%S %:z")))
        }
    }
}

struct SelectedCli {
    _picker: MuseImagePicker,
    image: Arc<VerifiedMuseExecutable>,
    selection: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BillingLookup {
    Installed,
    ChooseForLogin,
    Choose,
    Refresh,
}

impl BillingLookup {
    fn reads_account(self, api_mode: bool) -> bool {
        matches!(self, Self::Choose | Self::Refresh) && !api_mode
    }
}

#[::core::prelude::v1::test]
fn billing_discovery_never_runs_account_or_usage_requests() {
    for api in [true, false] {
        assert!(!BillingLookup::Installed.reads_account(api));
        assert!(!BillingLookup::ChooseForLogin.reads_account(api));
        assert_eq!(BillingLookup::Choose.reads_account(api), !api);
        assert_eq!(BillingLookup::Refresh.reads_account(api), !api);
    }
}

#[derive(Default)]
pub(in super::super) struct AccountPane {
    selected: Option<SelectedCli>,
    receipt: Option<NativeAccountReceipt>,
    current: Option<Arc<AtomicBool>>,
    timer: Option<gpui_kit::Task<()>>,
    activation: Option<gpui_kit::Subscription>,
    picker_focus: std::cell::RefCell<Option<FocusHandle>>,
    picker_focus_activation: Option<gpui_kit::Subscription>,
    checked_at: Option<chrono::DateTime<chrono::Local>>,
    notice: String,
    unknown: bool,
    close_requested: bool,
    attempt: u64,
}
impl AccountPane {
    pub(super) fn sign_in_blocked(&self) -> bool {
        self.unknown
    }

    pub(super) fn selection_notice(&self) -> &str {
        &self.notice
    }

    pub(super) fn payer_cli(&self) -> Option<(Arc<VerifiedMuseExecutable>, String)> {
        self.selected
            .as_ref()
            .filter(|cli| cli.image.is_current_for(&cli.selection))
            .map(|cli| (cli.image.clone(), cli.selection.clone()))
    }
    pub(in super::super) fn running(&self) -> bool {
        self.current.is_some()
    }
    // Only the operation occupying this pane may clear it. A stale completion
    // with uncertain cleanup still fences any replacement until reconciliation.
    fn finish_operation(&mut self, expected: &Arc<AtomicBool>, cleanup_unknown: bool) -> bool {
        let owns = self.current.as_ref().is_some_and(|active| Arc::ptr_eq(active, expected));
        if cleanup_unknown {
            self.unknown = true;
            if !owns {
                if let Some(active) = &self.current { active.store(false, Ordering::Release); }
            }
        }
        if owns { self.current = None; }
        owns
    }

    pub(in super::super) fn stop_for_close(&mut self) -> bool {
        self.leave();
        self.close_requested = self.running();
        self.close_requested
    }
    pub(in super::super) fn leave(&mut self) {
        if let Some(current) = &self.current {
            current.store(false, Ordering::Release);
        }
        self.timer = None;
        self.activation = None;
        self.picker_focus_activation = None;
        *self.picker_focus.borrow_mut() = None;
        self.checked_at = None;
        self.selected = None;
        self.receipt = None;
        self.notice.clear();
    }
}
impl Drop for AccountPane {
    fn drop(&mut self) {
        self.leave();
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn billing_completion_keeps_replacement_and_fences_uncertain_cleanup() {
    let mut pane = AccountPane::default();
    let old = Arc::new(AtomicBool::new(true));
    let replacement = Arc::new(AtomicBool::new(true));
    pane.current = Some(replacement.clone());
    assert!(!pane.finish_operation(&old, false));
    assert!(pane.running());
    assert!(replacement.load(Ordering::Acquire));
    assert!(!pane.finish_operation(&old, true));
    assert!(pane.unknown);
    assert!(pane.running());
    assert!(!replacement.load(Ordering::Acquire));
    assert!(pane.finish_operation(&replacement, false));
    assert!(!pane.running());
    assert!(pane.unknown);
}

fn billing_picker_focus_safe(owner: bool, route: bool, control: bool, active: bool, unclaimed: bool, composing: bool) -> bool {
    owner && route && control && active && unclaimed && !composing
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn cancelled_billing_picker_focus_requires_current_owner_and_unclaimed_focus() {
    assert!(billing_picker_focus_safe(true,true,true,true,true,false));
    assert!(!billing_picker_focus_safe(false,true,true,true,true,false));
    assert!(!billing_picker_focus_safe(true,false,true,true,true,false));
    assert!(!billing_picker_focus_safe(true,true,false,true,true,false));
    assert!(!billing_picker_focus_safe(true,true,true,false,true,false));
    assert!(!billing_picker_focus_safe(true,true,true,true,false,false));
    assert!(!billing_picker_focus_safe(true,true,true,true,true,true));
}

fn reset_text(remaining: i64) -> String {
    if remaining <= 0 {
        return "Awaiting Meta update".into();
    }
    if remaining < 60_000 {
        return "Resets in under 1m".into();
    }
    let minutes = (remaining + 59_999) / 60_000;
    let hours = minutes / 60;
    if hours >= 24 {
        let remainder = hours % 24;
        let days = hours / 24;
        if remainder == 0 {
            return format!("Resets in {days}d");
        }
        return format!("Resets in {days}d {remainder}h");
    }
    if hours > 0 {
        let remainder = minutes % 60;
        if remainder == 0 {
            return format!("Resets in {hours}h");
        }
        return format!("Resets in {hours}h {remainder}m");
    }
    format!("Resets in {minutes}m")
}

impl OrdinaryStartupView {
    fn account_visible(&self) -> bool {
        self.selected_settings_category() == Some("billing")
            && self.settings_routes.analytics.tab == BillingTab::Overview
    }

    pub(super) fn billing_account_panel(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let account = &self.settings_routes.account;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .pt_3().border_t_1().border_color(cx.theme().border)
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Subscription usage"));
        let api_mode = self.settings_routes.payer.using_api();
        if api_mode {
            panel = panel
                .child("API billing uses pay-as-you-go credits. Subscription resets do not apply.");
        } else if let Some(receipt) = &account.receipt {
            let now = chrono::Utc::now().timestamp_millis();
            match receipt.state {
                NativeAccountState::AccountLogin => {
                    if let Some(tier) = &receipt.usage.tier {
                        panel = panel.child(tier.clone());
                    }
                    if receipt.usage.windows.is_empty() {
                        panel = panel.child("Subscription allowance unavailable");
                    }
                    if !account.running() && !account.unknown {
                        if let Some(summary) = allowance_reset_summary(receipt, now) {
                            panel = panel.child(div().id("ordinary.billing.allowance.reset")
                                .role(Role::Status).child(summary));
                        }
                    }
                    for (index, window) in receipt.usage.windows.iter().enumerate() {
                        let remaining = if window.remaining_percent > 0. && window.remaining_percent < 1. {
                            "<1%".to_owned()
                        } else {
                            format!("{:.0}%", window.remaining_percent.floor())
                        };
                        panel = panel.child(format!(
                            "{}: {remaining} left", window.label
                        ));
                        panel = panel.child(
                            div()
                                .id(("ordinary.billing.allowance", index))
                                .role(Role::Image)
                                .aria_label(format!(
                                    "{} remaining: {remaining}", window.label
                                ))
                                .w_full()
                                .h(px(6.))
                                .bg(cx.theme().border)
                                .child(
                                    div()
                                        .w(relative((window.remaining_percent / 100.) as f32))
                                        .h_full()
                                        .bg(cx.theme().primary),
                                ),
                        );
                        if let Some(ms) = window.resets_at_ms {
                            if let Some(time) = chrono::DateTime::from_timestamp_millis(ms) {
                                panel = panel.child(
                                    time.with_timezone(&chrono::Local)
                                        .format("%b %d, %H:%M")
                                        .to_string(),
                                );
                            }
                            panel = panel.child(reset_text(ms - now));
                        } else {
                            panel = panel.child("No reset time reported");
                        }
                    }
                }
                NativeAccountState::ApiKey
                | NativeAccountState::EnvironmentApiKey
                | NativeAccountState::EnvApiKey => {
                    panel = panel.child(
                        "API billing uses pay-as-you-go credits. Subscription resets do not apply.",
                    );
                }
                NativeAccountState::Unauthenticated | NativeAccountState::NotLoggedIn => {
                    panel = panel.child("Sign in to Muse Code to see your allowance.")
                }
                _ => {
                    panel =
                        panel.child("Muse account details are unavailable. Check your CLI sign-in.")
                }
            }
        }
        if let Some(observed) = account
            .receipt
            .as_ref()
            .and_then(|r| r.usage.observed_at_ms)
            .and_then(chrono::DateTime::from_timestamp_millis)
        {
            panel = panel.child(format!(
                "Allowance observed {}",
                observed
                    .with_timezone(&chrono::Local)
                    .format("%b %d, %H:%M")
            ));
        }
        if let Some(checked) = &account.checked_at {
            panel = panel.child(format!(
                "Checked {}. Updates every five minutes while open.",
                checked.format("%H:%M:%S")
            ));
        }
        if !account.notice.is_empty() {
            panel = panel.child(account.notice.clone());
        }
        let mut row = actions();
        if account.unknown {
            return panel.child("The previous account check could not confirm shutdown. Reopen the workspace to check again.");
        }
        let blocked = busy || account.running();
        if account.selected.is_some() && !api_mode {
            row = row.child(
                Button::new("ordinary.billing.refresh").rounded_full()
                    .label("Refresh usage")
                    .on_activate(
                        blocked,
                        cx.listener(|v, _, w, cx| v.read_billing_account(BillingLookup::Refresh, w, cx)),
                    ),
            );
        }
        let focus = {
            let mut slot = account.picker_focus.borrow_mut();
            slot.get_or_insert_with(|| cx.focus_handle()).clone()
        };
        row = row.child(
            Button::new("ordinary.billing.choose").rounded_full().track_focus(&focus)
                .label(if api_mode {
                    "Verify sign-in…"
                } else {
                    "Check usage…"
                })
                .on_activate(
                    blocked,
                    cx.listener(|v, _, w, cx| v.read_billing_account(BillingLookup::Choose, w, cx)),
                ),
        );
        #[cfg(feature = "standalone")]
        let row = row.child(Button::new("ordinary.billing.overview.manage")
            .rounded_full().label("Manage plan").on_activate(busy,cx.listener(|v,_,_,cx|
                v.open_billing_checkout(crate::webview::billing::Destination::Subscriptions,cx))));
        panel.child(row.child(Button::new("ordinary.billing.view_plans").ghost().rounded_full()
            .label("Compare plans").on_activate(busy, cx.listener(|v, _, w, cx| {
                v.select_billing_tab(BillingTab::Plans, w, cx);
            }))))
    }

    pub(super) fn refresh_after_payer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let account = &mut self.settings_routes.account;
        account.receipt = None;
        account.checked_at = None;
        account.activation = None;
        account.timer = None;
        account.notice.clear();
        if account.selected.is_some() && !self.settings_routes.payer.using_api() {
            self.read_billing_account(BillingLookup::Refresh, w, cx);
        }
    }

    pub(super) fn pick_login_cli(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.read_billing_account(BillingLookup::ChooseForLogin, w, cx);
    }
    pub(super) fn discover_billing_cli(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.read_billing_account(BillingLookup::Installed, w, cx);
    }

    fn read_billing_account(&mut self, lookup: BillingLookup, w: &mut Window, cx: &mut Context<Self>) {
        let choose = lookup != BillingLookup::Refresh;
        if !self.account_visible() || self.closing || self.settings_routes.payer.writing {
            return;
        }
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let expected_generation = self.saved.generation.clone();
        let expected_api_mode = self.settings_routes.payer.using_api();
        let account = &mut self.settings_routes.account;
        if account.running() || account.unknown {
            return;
        }
        account.close_requested = false;
        account.picker_focus_activation = None;
        let return_focus = if lookup == BillingLookup::Choose { account.picker_focus.borrow().as_ref()
            .filter(|focus| focus.is_focused(w)).cloned() } else { None };
        let id = format!("{}-billing-{}", self.saved.generation, account.attempt);
        account.attempt = account.attempt.wrapping_add(1);
        let expected_attempt = account.attempt;
        let chooser = if choose {
            let picker = if lookup == BillingLookup::Installed {
                if cfg!(test) && std::env::var("MB_TEST_FEATURES").as_deref() != Ok("enter-signed-out") {
                    // Only the opt-in, signed-out test may verify an installation.
                    return;
                }
                MuseImagePicker::begin_installed(&id, w)
            } else {
                MuseImagePicker::begin(&id, w, cx)
            };
            match picker {
                Ok(picker) => Some(picker),
                Err(_) => {
                    account.notice = if lookup == BillingLookup::Installed {
                        "Couldn’t verify Muse Code. Choose the CLI manually."
                    } else {
                        "The Muse CLI chooser could not open."
                    }.into();
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let previous = if choose {
            None
        } else {
            account.selected.take()
        };
        if chooser.is_none() && previous.is_none() {
            return;
        }
        account.timer = None;
        account.selected = None;
        if choose {
            account.receipt = None;
            account.checked_at = None;
            account.activation = None;
        }
        account.notice = match lookup {
            BillingLookup::Installed => "Checking Muse Code…",
            BillingLookup::Choose | BillingLookup::ChooseForLogin => "Select the Muse CLI executable.",
            BillingLookup::Refresh => "Checking account usage…",
        }
        .into();
        let current = Arc::new(AtomicBool::new(true));
        account.current = Some(current.clone());
        cx.spawn_in(w, async move |view, cx| {
            let mut rejection = None;
            let mut cancelled = false;
            let selected = if let Some(mut picker) = chooser {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(40))
                        .await;
                    let Ok(poll) = view.update_in(cx, |view, w, cx| {
                        picker.poll(
                            current.load(Ordering::Acquire) && view.account_visible(),
                            w,
                            cx,
                        )
                    }) else {
                        return;
                    };
                    match poll {
                        FilePoll::Waiting | FilePoll::Verifying => continue,
                        FilePoll::Ready(image) => {
                            break Some(SelectedCli {
                                _picker: picker,
                                image: Arc::new(image),
                                selection: id,
                            });
                        }
                        FilePoll::Failed => { rejection = Some(picker.failure_notice()); break None; }
                        FilePoll::Cancelled => { cancelled = true; break None; }
                    }
                }
            } else {
                previous
            };
            let Some(selected) = selected else {
                let _ = view.update_in(cx, |view, w, cx| {
                    let still_current = current.load(Ordering::Acquire) && view.account_visible()
                        && Arc::ptr_eq(&expected_profile, &view.saved.profile)
                        && expected_generation == view.saved.generation;
                    let account = &mut view.settings_routes.account;
                    if !account.finish_operation(&current, false) { return; }
                    if still_current { account.notice = rejection.unwrap_or_default().into(); }
                    if cancelled && still_current && !w.is_window_active() {
                        if let Some(focus) = return_focus {
                            account.picker_focus_activation = Some(cx.observe_window_activation(w, move |view, w, cx| {
                                if !w.is_window_active() { return; }
                                // One activation only; navigation and new operations also drop this subscription.
                                view.settings_routes.account.picker_focus_activation = None;
                                let account = &view.settings_routes.account;
                                let same_control = account.picker_focus.borrow().as_ref().is_some_and(|current| *current == focus);
                                if billing_picker_focus_safe(
                                    Arc::ptr_eq(&expected_profile, &view.saved.profile) && expected_generation == view.saved.generation,
                                    view.account_visible() && !view.closing && !view.opening && !view.settings_routes.payer.writing
                                        && view.settings_routes.payer.using_api() == expected_api_mode,
                                    account.attempt == expected_attempt && !account.running() && !account.unknown && same_control,
                                    w.is_visible() && w.is_window_active(), w.focused(cx).is_none(),
                                    crate::ordinary_startup_view::native_composition()) {
                                    focus.focus(w, cx);
                                }
                            }));
                        }
                    }
                    if account.close_requested && view.allow_native_close(w, cx) {
                        w.remove_window();
                    }
                    cx.notify();
                });
                return;
            };
            let api_mode = view
                .update_in(cx, |view, _, _| view.settings_routes.payer.using_api())
                .unwrap_or(false);
            // Login discovery and manual login selection only retain the verified image.
            // It never signs in, reads an account, refreshes usage or changes billing.
            if !lookup.reads_account(api_mode) {
                let _ = view.update_in(cx, |view, w, cx| {
                    let visible = view.account_visible() && current.load(Ordering::Acquire)
                        && Arc::ptr_eq(&expected_profile, &view.saved.profile)
                        && expected_generation == view.saved.generation;
                    let account = &mut view.settings_routes.account;
                    if !account.finish_operation(&current, false) { return; }
                    account.notice.clear();
                    if visible {
                        account.selected = Some(selected);
                    }
                    if account.close_requested && view.allow_native_close(w, cx) {
                        w.remove_window();
                    }
                    cx.notify();
                });
                return;
            }
            let image = selected.image.clone();
            let selection = selected.selection.clone();
            let active = current.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    OrdinaryWorker::read_saved_account(
                        profile,
                        &image,
                        &selection,
                        true,
                        Instant::now() + Duration::from_secs(18),
                        || active.load(Ordering::Acquire),
                    )
                })
                .await;
            let _ = view.update_in(cx, |view, w, cx| {
                let visible = view.account_visible() && current.load(Ordering::Acquire)
                    && Arc::ptr_eq(&expected_profile, &view.saved.profile)
                    && expected_generation == view.saved.generation;
                let account = &mut view.settings_routes.account;
                let cleanup_unknown = matches!(&result, Err(ProcessError::CleanupUnknown));
                if !account.finish_operation(&current, cleanup_unknown) {
                    if cleanup_unknown { cx.notify(); }
                    return;
                }
                account.notice.clear();
                if visible && !account.unknown {
                    account.selected = Some(selected);
                    account.checked_at = Some(chrono::Local::now());
                    match result {
                        Ok(receipt) => account.receipt = Some(receipt),
                        Err(_) => {
                            account.receipt = None;
                            account.notice =
                                "Account usage could not be read from the selected CLI.".into()
                        }
                    }
                    if account.activation.is_none() {
                        account.activation =
                            Some(cx.observe_window_activation(w, |view, w, cx| {
                                if w.is_window_active() && view.account_visible() {
                                    view.read_billing_account(BillingLookup::Refresh, w, cx);
                                }
                            }));
                    }
                    view.schedule_usage_refresh(w, cx);
                } else if account.close_requested && view.allow_native_close(w, cx) {
                    w.remove_window();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn schedule_usage_refresh(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let account = &mut self.settings_routes.account;
        let now = chrono::Utc::now().timestamp_millis();
        let wait_ms = account
            .receipt
            .iter()
            .flat_map(|r| &r.usage.windows)
            .filter_map(|window| window.resets_at_ms)
            .filter(|&reset| reset > now)
            .map(|reset| (reset - now) as u64 + 1000)
            .fold(allowance_reset::REFRESH_MS, u64::min);
        let end = Instant::now() + Duration::from_millis(wait_ms);
        let attempt = account.attempt;
        let profile = self.saved.profile.clone();
        let generation = self.saved.generation.clone();
        account.timer = Some(cx.spawn_in(w, async move |view, cx| {
            loop {
                let remaining = end.saturating_duration_since(Instant::now());
                cx.background_executor()
                    .timer(remaining.min(Duration::from_secs(30)))
                    .await;
                let Ok(keep) = view.update_in(cx, |view, w, cx| {
                    if !view.account_visible() || view.closing || view.saved.generation != generation
                        || !Arc::ptr_eq(&view.saved.profile, &profile)
                        || view.settings_routes.account.attempt != attempt {
                        return false;
                    }
                    if Instant::now() >= end {
                        view.read_billing_account(BillingLookup::Refresh, w, cx);
                        return false;
                    }
                    cx.notify();
                    true
                }) else {
                    break;
                };
                if !keep {
                    break;
                }
            }
        }));
    }
}
