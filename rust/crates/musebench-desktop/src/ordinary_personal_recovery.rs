//! Retain live, same-account documents. Recovery always starts at a curated
//! destination, never at a callback URL or by replaying a failed POST.
use super::collection_document::{meta_location, source_path, source_url};
use super::*;

// Keep only the local dock action. A fresh click starts a new bounded
// request, never a continuation of a failed page's navigation or controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Recovery {
    Home(PersonalDestination),
    Dock(tool_navigation::Tool),
}

impl Recovery {
    fn for_failure(kind: Kind, state: &TabState, account_pending: bool) -> Option<Self> {
        if let Kind::Tool(tool) = kind {
            if !account_pending && !state.auth && !state.expired && !state.account_boundary {
                return Some(Self::Dock(tool));
            }
        }
        kind.destination().map(Self::Home)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Home(PersonalDestination::Bot) => "Reopen Muse",
            Self::Home(PersonalDestination::Chat) => "Reopen Meta AI",
            Self::Home(PersonalDestination::Ideas) => "Reopen Ideas",
            Self::Home(PersonalDestination::Goals) => "Reopen Goals",
            Self::Dock(tool_navigation::Tool::Search) => "Reopen Muse Search",
            Self::Dock(tool_navigation::Tool::Feed) => "Reopen Muse Feed",
            Self::Dock(tool_navigation::Tool::Spaces) => "Reopen shared spaces",
            Self::Dock(tool_navigation::Tool::Library) => "Reopen Muse Library",
        }
    }
}

// A close request never identifies a tab by title or by its position. The
// identity is valid only while the same conversation remains in front.
pub(super) struct ChatClose {
    kind: Kind,
    state: Rc<RefCell<TabState>>,
    navigation: u64,
    history: u64,
    expires: Option<Instant>,
}

impl ChatClose {
    fn current(&self, pane: &Pane) -> bool {
        if self.expires.is_some_and(|end| Instant::now() >= end) || pane.selected != Some(self.kind)
            || !pane.visible || pane.closing || pane.unknown || pane.preparing
            || pane.creating.is_some() || pane.tab(Kind::Account).is_some()
            || pane.signals.borrow().popup.is_some() || pane.signals.borrow().invalidate.is_some()
            || !pane.tab(self.kind).is_some_and(|tab| Rc::ptr_eq(&tab.state, &self.state))
        {
            return false;
        }
        let s = self.state.borrow();
        s.visible && !s.closed && !s.loading && !s.auth && !s.failed && !s.expired
            && !s.process_failed && s.committed_site && s.navigation != 0
            && s.navigation == self.navigation && s.history_epoch == self.history
    }
}

impl Pane {
    pub(super) fn discard_stale_chat_close(&mut self) -> bool {
        if self.close_chat.as_ref().is_some_and(|review| !review.current(self)) {
            self.close_chat = None;
            return true;
        }
        false
    }

    fn active_side_chat(&self, cx: &App) -> Option<&Tab> {
        if !self.visible || self.closing || self.unknown || self.tab(Kind::Account).is_some()
            || self.signals.borrow().popup.is_some() || self.signals.borrow().invalidate.is_some()
        { return None; }
        let tab = self.tab(self.selected?)?;
        if !matches!(tab.kind, Kind::Thread(_) | Kind::MetaHistory) { return None; }
        {
            let s = tab.state.borrow();
            if !s.visible || s.closed || s.auth || s.loading || s.expired || s.failed
                || s.process_failed || !s.committed_site
            { return None; }
        }
        let url = source_url(&tab.view.read(cx).raw().webview()).ok()?;
        let routes = self.collection_routes();
        let eligible = match tab.kind {
            Kind::Thread(_) => source_path(&routes, &url).is_some_and(thread_route),
            Kind::MetaHistory => tab.meta_chat.is_some()
                && meta_location(&routes, &url).is_some_and(|(_, p)| meta_document::conversation(p)),
            _ => false,
        };
        eligible.then_some(tab)
    }

    pub(super) fn same_personal_profile(&self, profile: &Arc<OrdinaryProfile>) -> bool {
        self.owner.as_ref().is_none_or(|owner| Arc::ptr_eq(owner, profile))
    }

    pub(super) fn clear_personal_state(&mut self) {
        self.home_draft = None;
        for tab in &mut self.tabs {
            tab.hidden = None;
            let mut state = tab.state.borrow_mut();
            state.shortcut = None;
            state.download_blocked = false;
            state.permission_blocked = false;
        }
        self.close_chat = None;
        self.cancel_muse_settings();
        if let Some(service) = self.service.take() { service.cancel(); }
        self.timeline = None;
        self.collections.reset();
        self.meta.reset();
        self.signals.borrow_mut().notice = "";
        self.message.clear();
    }

    pub(super) fn retire_personal_session(&mut self, cx: &App) {
        self.clear_personal_state();
        if let Some(c) = &mut self.creating {
            c.popup.take();
            c.task.cancel();
        }
        self.signals.borrow_mut().popup.take();
        self.signals.borrow_mut().invalidate = None;
        self.recovery = None;
        self.selected = None;
        self.account_opener = None;
        for kind in self.tabs.iter().rev().map(|t| t.kind).collect::<Vec<_>>() {
            self.close_kind(kind, cx);
        }
        if self.tabs.is_empty() && self.creating.is_none() && !self.drain.waiting() {
            self.drain.reset_settled();
            self.storage = None;
            self.owner = None;
        }
        self.place(cx);
    }

    pub(super) fn close_account(&mut self, cx: &App) {
        let Some(account) = self.tab(Kind::Account) else { return };
        let failed = account.state.borrow().process_failed;
        let boundary = account.state.borrow().account_boundary || self.signals.borrow().invalidate.is_some();
        let opener = self.account_opener;
        if !self.close_kind(Kind::Account, cx) { return; }
        self.account_opener = None;
        if boundary {
            // The opener was kept alive for WebView2's window.open relationship.
            // It can still render the previous account when the popup closes.
            // Discard it before showing any site or repopulating local lists.
            self.clear_personal_state();
            self.signals.borrow_mut().invalidate = None;
            self.selected = None;
            for kind in self.tabs.iter().map(|t| t.kind).collect::<Vec<_>>() {
                self.close_kind(kind, cx);
            }
            if !self.unknown {
                self.recovery = opener.and_then(Kind::destination).map(Recovery::Home).map(Rc::new);
                self.message = "The sign-in window closed. Reopen the service to check the current account.".into();
            }
        } else {
            self.selected = opener.filter(|kind| self.tab(*kind).is_some());
            if failed {
                self.message = "The account window stopped responding. Retry from the official page.".into();
            }
        }
        self.place(cx);
    }

    pub(super) fn retire_failed_personal_tabs(&mut self, cx: &App) -> bool {
        let failed: Vec<_> = self.tabs.iter().filter(|t| t.state.borrow().process_failed)
            .map(|t| t.kind).collect();
        if failed.is_empty() { return false; }
        let account_pending = self.account_opener.is_some() || self.tab(Kind::Account).is_some()
            || self.signals.borrow().popup.is_some() || self.signals.borrow().invalidate.is_some();
        if self.account_opener.is_some_and(|opener| failed.contains(&opener)) {
            if let Some(tab) = self.tab(Kind::Account) {
                tab.state.borrow_mut().account_boundary = true;
            }
            self.close_account(cx);
        } else if failed.contains(&Kind::Account) {
            self.close_account(cx);
        }
        let mut retry = None;
        for kind in failed {
            if kind == Kind::Account { continue; }
            let Some(tab) = self.tab(kind) else { continue };
            let selected = self.selected == Some(kind);
            let target = Recovery::for_failure(kind, &tab.state.borrow(), account_pending);
            if !self.close_kind(kind, cx) { continue; }
            self.clear_personal_state();
            if selected {
                self.selected = None;
                retry = target;
            }
        }
        // A shared renderer can take out multiple tabs in one event batch.
        // Clearing a later background tab must not erase the foreground notice.
        if let Some(target) = retry.filter(|_| !self.unknown) {
            self.recovery = Some(Rc::new(target));
            self.message = "The Personal page stopped responding. Reopen it to start a fresh page.".into();
        }
        self.place(cx);
        true
    }

    pub(super) fn restore_destination(&mut self, kind: Kind, cx: &App) {
        let Kind::Destination(destination) = kind else { return };
        let Some(tab) = self.tab(kind) else { return };
        let state = tab.state.borrow();
        if state.closed || state.loading || state.failed || state.auth || state.expired
            || !state.committed_site || self.tab(Kind::Account).is_some()
        {
            return;
        }
        drop(state);
        let web = tab.view.read(cx).raw().webview();
        let Ok(url) = source_url(&web) else { return };
        let Some(current) = curated_route(&url) else { return };
        if destination == current { return; }
        self.timeline = None;
        self.collections.select_destination(kind);
        self.meta.reset();
        if unsafe { web.Navigate(&HSTRING::from(destination.target())) }.is_err() {
            self.message = "Couldn’t reopen this section. Retry from the provider’s page.".into();
        }
    }
}

// A visit to an unknown path or a login page is not permission to discard it.
// This mirrors personalRoute in electron/personal-policy.mjs.
pub(super) fn thread_route(path: &str) -> bool {
    path.strip_prefix("/thread/").is_some_and(|id| {
        !id.is_empty() && id.len() <= 200 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    })
}

fn curated_route(url: &str) -> Option<PersonalDestination> {
    if meta_location(&Routes::Official, url).is_some() { return Some(PersonalDestination::Chat); }
    let path = source_path(&Routes::Official, url)?.split(['?', '#']).next()?;
    if path == "/" || thread_route(path) {
        return Some(PersonalDestination::Bot);
    }
    if path == "/ideas" || path.starts_with("/ideas/") { return Some(PersonalDestination::Ideas); }
    if path == "/goals" || path.starts_with("/goals/") { return Some(PersonalDestination::Goals); }
    None
}

impl OrdinaryStartupView {
    pub(super) fn personal_close_chat(&self, busy: bool, cx: &mut Context<Self>) -> Option<Div> {
        let pane = &self.personal_browser;
        let tab = pane.active_side_chat(cx)?;
        let pending = pane.close_chat.as_ref().filter(|review| review.current(pane));
        let review = pending.cloned().unwrap_or_else(|| {
            let s = tab.state.borrow();
            Rc::new(ChatClose {
                kind: tab.kind, state: tab.state.clone(), navigation: s.navigation,
                history: s.history_epoch, expires: None,
            })
        });
        if !review.current(pane) { return None; }
        let mut bar = div().flex().flex_wrap().gap_2();
        let confirming = pending.is_some();
        if confirming {
            let cancel = review.clone();
            bar = bar
                .child("Closing this tab can discard an unsent draft. Saved chats and pins will stay in place.")
                .child(Button::new("ordinary.personal.chat.keep").label("Keep tab")
                    .on_activate(false, cx.listener(move |v, _, _, cx| {
                        let pane = &mut v.personal_browser;
                        if pane.close_chat.as_ref().is_some_and(|r| Rc::ptr_eq(r, &cancel)) {
                            pane.close_chat = None;
                            cx.notify();
                        }
                    })));
        }
        let key = if confirming { "ordinary.personal.chat.confirm-close" } else { "ordinary.personal.chat.close" };
        let label = if confirming { "Confirm close tab" } else { "Close chat tab" };
        Some(bar.child(Button::new(key).label(label).on_activate(
            busy || !pane.meta.timeline_ready() || pane.timeline_working(),
            cx.listener(move |v, _, window, cx| {
                if v.section != Section::Personal || v.busy() || !window.is_visible() || !window.is_window_active()
                    || crate::ordinary_startup_view::shortcuts::native_composition()
                    || !v.personal_browser.same_personal_profile(&v.saved.profile)
                    || v.saved.profile.revalidate().is_err()
                { return; }
                let pane = &mut v.personal_browser;
                if !review.current(pane) || pane.active_side_chat(cx).is_none()
                    || !pane.meta.timeline_ready() || pane.timeline_working()
                { return; }
                if !confirming {
                    // Start the confirmation timeout on activation, even if
                    // the tab has been idle since it was last rendered.
                    pane.close_chat = Some(Rc::new(ChatClose {
                        kind: review.kind, state: review.state.clone(), navigation: review.navigation,
                        history: review.history, expires: Some(Instant::now() + Duration::from_secs(30)),
                    }));
                } else if pane.close_chat.as_ref().is_some_and(|r| Rc::ptr_eq(r, &review)) {
                    pane.close_chat = None;
                    pane.timeline = None;
                    pane.collections.hide();
                    pane.meta.reset();
                    if pane.close_kind(review.kind, cx) {
                        pane.selected = None;
                        pane.recovery = review.kind.destination().map(Recovery::Home).map(Rc::new);
                        pane.message = "Chat tab closed. Choose a saved chat or reopen the service.".into();
                        pane.place(cx);
                    }
                }
                cx.notify();
            }),
        )))
    }

    pub(super) fn personal_recovery(
        &self, busy: bool, cx: &mut Context<Self>,
    ) -> Option<Button> {
        let pane = &self.personal_browser;
        if pane.closing || pane.unknown || !pane.visible || pane.tab(Kind::Account).is_some() {
            return None;
        }
        let retry = pane.recovery.clone();
        let failed = pane.selected.and_then(|kind| pane.tab(kind)).and_then(|tab| {
            let s = tab.state.borrow();
            if s.closed || s.loading || !(s.failed || s.expired) { return None; }
            let target = Recovery::for_failure(tab.kind, &s, pane.account_opener.is_some())?;
            Some((tab.kind, tab.state.clone(), s.navigation, s.history_epoch, target))
        });
        let target = if let Some((_, _, _, _, target)) = &failed {
            *target
        } else {
            **retry.as_ref()?
        };
        let label = target.label();
        Some(Button::new("ordinary.personal.reopen").label(label)
            .on_activate(busy, cx.listener(move |v, _, w, cx| {
                if v.section != Section::Personal || v.busy() || !w.is_visible() || !w.is_window_active()
                    || v.closing || v.opening || v.document_viewer.is_some()
                    || crate::ordinary_startup_view::shortcuts::native_composition()
                    || !v.personal_browser.same_personal_profile(&v.saved.profile)
                    || v.saved.profile.revalidate().is_err()
                {
                    return;
                }
                let b = &mut v.personal_browser;
                if !b.visible || b.unknown || b.closing || b.preparing || b.creating.is_some()
                    || b.tab(Kind::Account).is_some() || b.signals.borrow().popup.is_some()
                    || b.signals.borrow().invalidate.is_some()
                {
                    return;
                }
                if b.account_opener.is_some() || b.profile_private() { return; }
                if let Some((kind, state, nav, history, _)) = &failed {
                    if b.selected != Some(*kind) || !b.tab(*kind).is_some_and(|t| {
                        let s = t.state.borrow();
                        Rc::ptr_eq(&t.state, state) && *nav == s.navigation && *history == s.history_epoch
                            && s.visible && !s.closed && !s.loading && (s.failed || s.expired)
                            && Recovery::for_failure(*kind, &s, false) == Some(target)
                    }) {
                        return;
                    }
                    if !b.close_kind(*kind, cx) { cx.notify(); return; }
                    b.clear_personal_state();
                    b.selected = None;
                } else if !retry.as_ref().is_some_and(|stamp| {
                    b.selected.is_none() && b.recovery.as_ref().is_some_and(|r| Rc::ptr_eq(stamp, r))
                }) {
                    return;
                }
                match target {
                    Recovery::Home(destination) => v.select_personal(destination, w, cx),
                    Recovery::Dock(tool) => {
                        // The driver rechecks the foreground window and official
                        // dock before a single activation. No automatic retry.
                        if !v.open_personal_tool(tool.id(), Rc::new(std::cell::Cell::new(true)),
                            Instant::now() + Duration::from_secs(8), w, cx)
                            && !v.personal_browser.unknown && v.personal_browser.selected.is_none()
                            && v.personal_browser.same_personal_profile(&v.saved.profile)
                        {
                            v.personal_browser.recovery = Some(Rc::new(target));
                            v.personal_browser.message = "The Muse shortcut could not open. Try again from Personal.".into();
                            cx.notify();
                        }
                    }
                }
            })))
    }
}

#[cfg(test)]
mod personal_retry_tests {
    use super::*;

    #[core::prelude::v1::test]
    fn personal_retry_remembers_only_curated_tools_outside_sign_in() {
        use tool_navigation::Tool;
        let mut state = TabState::default();
        state.failed = true;
        for tool in [Tool::Search, Tool::Feed, Tool::Library] {
            let kind = Kind::Tool(tool);
            assert_eq!(Recovery::for_failure(kind, &state, false), Some(Recovery::Dock(tool)));
            let home = Some(Recovery::Home(PersonalDestination::Bot));
            assert_eq!(Recovery::for_failure(kind, &state, true), home);
            state.auth = true;
            assert_eq!(Recovery::for_failure(kind, &state, false), home);
            state.auth = false;
            state.expired = true;
            assert_eq!(Recovery::for_failure(kind, &state, false), home);
            state.expired = false;
            state.account_boundary = true;
            assert_eq!(Recovery::for_failure(kind, &state, false), home);
            state.account_boundary = false;
        }
        assert_eq!(Recovery::for_failure(Kind::Account, &state, false), None);
        assert_eq!(Recovery::for_failure(Kind::Thread(3), &state, false),
            Some(Recovery::Home(PersonalDestination::Bot)));
        assert_eq!(Recovery::for_failure(Kind::MetaHistory, &state, false),
            Some(Recovery::Home(PersonalDestination::Chat)));
    }
}
