use gpui_kit::component::Icon;

// A completed preparation belongs to the session that started it, even if
// the user switches away and later returns to the same profile object.
fn personal_preparation_current<T>(expected: &Arc<T>, current: &Arc<T>, owner: Option<&Arc<T>>) -> bool {
    Arc::ptr_eq(expected, current) && owner.is_some_and(|owner| Arc::ptr_eq(expected, owner))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn stale_personal_preparation_cannot_commit_after_profile_change_or_retirement() {
    let first = Arc::new(());
    let second = Arc::new(());
    assert!(personal_preparation_current(&first, &first, Some(&first)));
    assert!(!personal_preparation_current(&first, &second, Some(&first)));
    assert!(!personal_preparation_current(&first, &first, None));
    assert!(!personal_preparation_current(&first, &first, Some(&second)));
}

// Captured actions belong to one document and its history epoch.
fn personal_document_current(document: &Rc<RefCell<TabState>>, current: &Rc<RefCell<TabState>>,
    navigation: u64, history: u64) -> bool
{
    if !Rc::ptr_eq(document, current) { return false; }
    let state = current.borrow();
    state.navigation == navigation && state.history_epoch == history && state.visible && !state.closed
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_document_actions_reject_replaced_tabs_and_history() {
    let document = Rc::new(RefCell::new(TabState {
        visible: true, navigation: 4, history_epoch: 9, ..Default::default()
    }));
    let replacement = Rc::new(RefCell::new(TabState {
        visible: true, navigation: 4, history_epoch: 9, ..Default::default()
    }));
    assert!(personal_document_current(&document, &document, 4, 9));
    assert!(!personal_document_current(&document, &replacement, 4, 9));
    document.borrow_mut().history_epoch += 1;
    assert!(!personal_document_current(&document, &document, 4, 9));
    document.borrow_mut().navigation += 1;
    assert!(!personal_document_current(&document, &document, 4, 10));
    document.borrow_mut().closed = true;
    assert!(!personal_document_current(&document, &document, 5, 10));
}

// Resolve external handoff using host-owned identity only.
fn personal_external_destination(kind: Kind, opener: Option<Kind>) -> Option<PersonalDestination> {
    kind.destination().or_else(|| {
        opener.and_then(Kind::destination).map(|destination| match destination {
            PersonalDestination::Chat => PersonalDestination::Chat,
            _ => PersonalDestination::Bot,
        })
    })
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_account_handoff_uses_only_fixed_service_home() {
    assert_eq!(personal_external_destination(Kind::Account, None), None);
    assert_eq!(personal_external_destination(Kind::Account, Some(Kind::Account)), None);
    assert_eq!(personal_external_destination(Kind::Account, Some(Kind::Destination(PersonalDestination::Goals))),
        Some(PersonalDestination::Bot));
    assert_eq!(personal_external_destination(Kind::Account, Some(Kind::MetaHistory)),
        Some(PersonalDestination::Chat));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_delayed_preparation_retires_without_showing_stale_controller() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Controller(Arc<AtomicBool>);
    impl Drop for Controller {
        fn drop(&mut self) { self.0.store(true, Ordering::SeqCst); }
    }
    let expected = Arc::new(());
    let replacement = Arc::new(());
    let closed = Arc::new(AtomicBool::new(false));
    let controller = Controller(closed.clone());
    let mut visible = false;
    if personal_preparation_current(&expected, &replacement, Some(&expected)) {
        visible = true;
    }
    drop(controller);
    assert!(!visible && closed.load(Ordering::SeqCst));
    assert!(!personal_preparation_current(&expected, &expected, None));
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn personal_pins_export_allowed(&self) -> bool {
        let pane = &self.personal_browser;
        !pane.preparing && pane.creating.is_none() && !pane.unknown && !pane.closing
            && !pane.profile_private() && pane.tab(Kind::Account).is_none()
            && pane.signals.borrow().popup.is_none() && pane.signals.borrow().invalidate.is_none()
            && pane.same_personal_profile(&self.saved.profile)
    }

    pub(in crate::ordinary_startup_view) fn select_personal(
        &mut self,
        destination: PersonalDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_personal_kind(Kind::Destination(destination), window, cx);
    }
    pub(in crate::ordinary_startup_view) fn open_personal_tool(
        &mut self,
        id: &str,
        allowed: Rc<std::cell::Cell<bool>>,
        deadline: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tool) = tool_navigation::Tool::from_id(id) else { return false };
        let pane = &self.personal_browser;
        if self.section != Section::Personal || self.busy() || pane.unknown
            || pane.closing || pane.preparing || pane.creating.is_some()
            || pane.tab(Kind::Account).is_some() || pane.signals.borrow().popup.is_some()
            || pane.signals.borrow().invalidate.is_some() || !pane.same_personal_profile(&self.saved.profile)
        {
            return false;
        }
        if let Some(previous) = self.personal_browser.service.take() { previous.cancel(); }
        let Ok(handle) = HasWindowHandle::window_handle(window) else { return false; };
        let RawWindowHandle::Win32(owner) = handle.as_raw() else { return false; };
        let kind = Kind::Tool(tool);
        let weak = cx.weak_entity();
        let app = cx.to_async();
        let selected = Rc::new(move || weak.read_with(&app, |view, _| {
            view.section == Section::Personal && !view.closing && !view.opening
                && view.document_viewer.is_none() && view.personal_browser.selected == Some(kind)
                && view.personal_browser.visible && !view.personal_browser.unknown
                && !view.personal_browser.closing && view.personal_browser.tab(Kind::Account).is_none()
        }).unwrap_or(false));
        self.personal_browser.service = Some(ServiceRequest::new(tool, allowed, deadline, owner.hwnd.get(), selected));
        self.select_personal_kind(kind, window, cx);
        self.watch_personal(window, cx);
        self.personal_browser.selected == Some(kind)
    }
    fn select_personal_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Personal
            || self.busy()
            || self.personal_browser.unknown
            || self.personal_browser.closing
        {
            return;
        }
        let pane = &mut self.personal_browser;
        if pane.drain.waiting() {
            pane.message = "Waiting for Windows to confirm that the previous Personal browser process exited.".into();
            self.watch_personal(window, cx);
            cx.notify();
            return;
        }
        if pane.preparing || pane.creating.is_some() || pane.tab(Kind::Account).is_some()
            || pane.signals.borrow().popup.is_some() || pane.signals.borrow().invalidate.is_some()
        {
            return;
        }
        if !pane.same_personal_profile(&self.saved.profile) || self.saved.profile.revalidate().is_err() {
            pane.retire_personal_session(cx);
            pane.message = "The Personal profile changed. Reopen Personal to continue.".into();
            cx.notify();
            return;
        }
        pane.recovery = None;
        pane.retain_muse_thread(cx);
        if pane.selected != Some(kind) {
            pane.collections.select_destination(kind);
            pane.meta.reset();
            pane.message.clear();
        }
        pane.default_chat_pending = false;
        pane.selected = Some(kind);
        pane.signals.borrow_mut().notice = "";
        pane.place(cx);
        if pane.tab(kind).is_some() {
            pane.restore_destination(kind, cx);
            cx.notify();
            return;
        }
        let profile = self.saved.profile.clone();
        if pane.storage.is_some() {
            if pane.begin(kind, None, profile, window, cx).is_err() {
                pane.message = "The Personal browser could not open its isolated profile.".into();
            }
            self.watch_personal(window, cx);
            cx.notify();
            return;
        }
        // Bind the pending job immediately so profile changes retire it too.
        pane.owner = Some(profile.clone());
        pane.preparing = true;
        pane.message = "Preparing this profile’s Personal browser…".into();
        let expected = profile.clone();
        let job = cx
            .background_executor()
            .spawn(async move { PersonalPartition::prepare(&profile) });
        cx.spawn_in(window, async move |view, cx| {
            let prepared = job.await;
            let _ = view.update_in(cx, |this, window, cx| {
                let pane = &mut this.personal_browser;
                // A retired job must never clear or retire a replacement owner.
                // No new preparation is admitted while preparing is true.
                if !pane.owner.as_ref().is_some_and(|owner| Arc::ptr_eq(owner, &expected)) {
                    if pane.owner.is_none() { pane.preparing = false; cx.notify(); }
                    return;
                }
                pane.preparing = false;
                if !personal_preparation_current(&expected, &this.saved.profile, pane.owner.as_ref())
                    || this.saved.profile.revalidate().is_err() {
                    pane.retire_personal_session(cx);
                    pane.message = "The Personal profile changed. Reopen Personal to continue.".into();
                    cx.notify();
                    return;
                }
                if !pane.closing && pane.visible && pane.selected == Some(kind)
                    && (kind != Kind::MuseSettings || pane.settings_request.as_ref().is_some_and(|t| pane.owns_settings(t)))
                {
                    match prepared {
                        Ok(storage) => {
                            pane.storage = Some(Arc::new(storage));
                            if pane
                                .begin(kind, None, this.saved.profile.clone(), window, cx)
                                .is_err()
                            {
                                pane.message =
                                    "The Personal browser could not open its isolated profile."
                                        .into();
                            }
                        }
                        Err(_) => {
                            pane.message =
                                "The saved Personal browser profile could not be verified.".into()
                        }
                    }
                }
                this.watch_personal(window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn watch_personal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.personal_browser.polling {
            return;
        }
        self.personal_browser.polling = true;
        cx.spawn_in(window, async move |view, cx| {
            let mut delay = 16;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let result = view.update_in(cx, |this, window, cx| {
                    let pane = &mut this.personal_browser;
                    if pane.unknown {
                        // A failed controller close must not suppress process
                        // polling. Exact handles may still settle independently.
                        let _ = pane.drain.waiting();
                        if pane.retry_unknown_cleanup(cx) { cx.notify(); }
                    } else {
                        if pane.tick(this.saved.profile.clone(), window, cx) {
                            cx.notify();
                        }
                        if !pane.unknown {
                            this.sync_browser_handoff(window, cx);
                            this.dispatch_personal_accelerator(window, cx);
                            this.watch_timeline(window, cx);
                            this.watch_meta_rail(cx);
                        }
                    }
                    let pane = &mut this.personal_browser;
                    if pane.closing && (!pane.unknown || pane.cleanup_retry_pending()
                        || pane.tabs.is_empty() && pane.creating.is_none()) && pane.close(cx) {
                        if this.resume_window_close_after_personal(window, cx) {
                            window.remove_window();
                        }
                        cx.notify();
                    }
                    let pane = &mut this.personal_browser;
                    let active = pane.drain.pending() || pane.cleanup_retry_pending()
                        || (!pane.unknown && (!pane.tabs.is_empty() || pane.creating.is_some() || pane.preparing))
                        || (pane.closing && pane.tabs.is_empty() && pane.creating.is_none());
                    if !active {
                        pane.polling = false;
                    }
                    (
                        active,
                        if pane.unknown {
                            350
                        } else if pane.creating.is_some() {
                            16
                        } else if pane.visible {
                            100
                        } else {
                            350
                        },
                    )
                });
                let Ok((true, next)) = result else {
                    break;
                };
                delay = next;
            }
        })
        .detach();
    }
    pub(in crate::ordinary_startup_view) fn render_personal_destinations(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if !self.personal_browser.same_personal_profile(&self.saved.profile) {
            self.personal_browser.retire_personal_session(cx);
            self.personal_browser.message = "The Personal profile changed. Reopen Personal to continue.".into();
        }
        self.sync_browser_handoff(window, cx);
        // Consume the startup route once. Never retry a failed or deliberately closed session on repaint.
        if self.personal_browser.default_chat_pending && !self.personal_switch_blocked() {
            self.personal_browser.default_chat_pending = false;
            if self.personal_browser.selected.is_none() && self.personal_browser.recovery.is_none()
                && self.personal_browser.message.is_empty() {
                self.select_personal(PersonalDestination::Chat, window, cx);
            }
        }
        #[cfg(test)]
        if self.personal_browser.selected.is_none() && self.personal_browser.recovery.is_none()
            && !self.personal_browser.preparing && self.personal_browser.creating.is_none()
            && !self.personal_browser.unknown && !self.personal_browser.closing
        {
            return self.render_personal_home(window, cx);
        }
        let busy = self.busy()
            || self.personal_browser.preparing
            || self.personal_browser.creating.is_some()
            || self.personal_browser.unknown;
        let appearance = self
            .appearance
            .review
            .as_ref()
            .map(|s| (s.value.theme.as_str(), s.value.text_size.as_str()))
            .unwrap_or(("dark", "medium"));
        self.personal_browser.update_appearance(appearance.0, appearance.1, cx);
        let (original_layout, layout) = self.personal_layout_controls(busy, cx);
        // Keep the filter editor visible, including when Ctrl+K opens it.
        let destination = self.personal_destination();
        let collections = ((!original_layout && matches!(destination, Some(PersonalDestination::Bot | PersonalDestination::Ideas | PersonalDestination::Goals)))
            || self.personal_browser.collections.panel_open())
            .then(|| self.collection_panel(busy, cx));
        let editing_profile = self.personal_browser.profile_private();
        let meta = if editing_profile {
            None
        } else if !original_layout && destination == Some(PersonalDestination::Chat) {
            Some(self.meta_panel(busy, cx))
        } else if self.personal_browser.selected == Some(Kind::MetaApps) {
            // A Connections route explicitly asks to review app status. Keep
            // just that contextual panel available beside the original page.
            Some(self.meta_apps_panel(busy, cx))
        } else {
            None
        };
        let settings = (!original_layout && destination == Some(PersonalDestination::Bot))
            .then(|| self.personal_settings_shortcuts(busy, cx));
        let timeline = if original_layout || editing_profile { None } else { self.timeline_controls(busy, cx) };
        let recovery = self.personal_recovery(busy, cx);
        let close_chat = self.personal_close_chat(busy, cx);
        let local_profile = self.local_profile_controls(busy, cx);
        let live_tabs = self.personal_tab_controls(busy, cx);
        self.personal_pins_export.sync_profile(&self.saved.profile);
        let export_allowed = self.personal_pins_export_allowed();
        if !export_allowed { self.personal_pins_export.revoke(); }
        let pins_export = export_allowed.then(|| self.personal_pins_export_controls(busy, cx));
        let recopy = self.recopy_home_button(cx);
        let pane = &mut self.personal_browser;
        let selecting_blocked = busy || pane.tab(Kind::Account).is_some()
            || pane.signals.borrow().popup.is_some() || pane.signals.borrow().invalidate.is_some();
        let bar = div().id("ordinary.personal.native.navigation").role(Role::Group)
            .aria_label("Personal navigation. Ctrl+F6 returns here from the browser.")
            .track_focus(&crate::accessibility::tab_target(&self.keyboard.section_navigation, true))
            .border_b_1().border_color(cx.theme().border).focus_visible(|style| style.border_color(cx.theme().ring))
            .pb_1().flex().flex_col().gap_2();
        let selected_destination = pane.selected.and_then(Kind::destination);
        let mut destinations = div().flex().flex_wrap().items_center().gap_1()
            .child(Button::new("ordinary.personal.home.return").ghost().icon(ShellIcon::House)
                .compact().tooltip("Meta AI Chat").accessibility_label("Meta AI Chat").on_activate(selecting_blocked,
                    cx.listener(|view, _, w, cx| { view.personal_home(w, cx); })));
        for (id, label, destination, icon) in [
            (
                "ordinary.personal.tab.muse",
                "Muse",
                PersonalDestination::Bot,
                ShellIcon::Sparkles,
            ),
            (
                "ordinary.personal.tab.meta",
                "Meta AI",
                PersonalDestination::Chat,
                ShellIcon::Globe,
            ),
            (
                "ordinary.personal.tab.ideas",
                "Ideas",
                PersonalDestination::Ideas,
                ShellIcon::Lightbulb,
            ),
            (
                "ordinary.personal.tab.goals",
                "Goals",
                PersonalDestination::Goals,
                ShellIcon::Target,
            ),
        ] {
            if !self.appearance.collapsed() { continue; }
            destinations = destinations.child(Button::new(id).ghost().h(px(34.)).px_3().rounded(px(7.))
                .accessibility_label(label).selected(selected_destination == Some(destination))
                .child(div().flex().items_center().gap_2().child(Icon::new(icon).size(px(16.))).child(label))
                .on_activate(selecting_blocked,
                    cx.listener(move |this, _, w, cx| this.select_personal(destination, w, cx))));
        }
        if let Some(button) = recopy {
            destinations = destinations.child(button).child(div().id("ordinary.personal.home.paste-hint")
                .role(Role::Status).text_sm().text_color(cx.theme().muted_foreground)
                .child("Use Ctrl+V in the message box. Review before sending."));
        }
        let expanded = pane.collections.panel_open() || editing_profile
            || pane.selected == Some(Kind::MetaApps);
        let mut tools = div().flex().flex_wrap().items_center().gap_1()
            .children(layout).children(live_tabs);
        if !original_layout {
            for (id, label, tool) in [
                ("ordinary.personal.tool.search","Search","search"),
                ("ordinary.personal.tool.feed","Feed","feed"),
                ("ordinary.personal.tool.library","Library","library"),
            ] {
                tools=tools.child(Button::new(id).ghost().label(label).on_activate(selecting_blocked,cx.listener(move |this,_,w,cx|{
                    this.open_personal_tool(tool,Rc::new(std::cell::Cell::new(true)),Instant::now()+Duration::from_secs(8),w,cx);
                })));
            }
        }
        let extras = expanded.then(|| div().id("personal.browser.extras")
            .max_h(px((f32::from(window.viewport_size().height)*0.42).max(100.)))
            .overflow_y_scroll().flex().flex_col().gap_2().py_2()
            .child(tools).children(settings).children(pins_export).children(collections).children(meta)
            .children(local_profile).children(timeline));
        let mut panel = div()
            .id("ordinary.personal.destinations")
            .aria_label("Personal")
            .role(Role::Group)
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let m = &event.keystroke.modifiers;
                if !m.control || m.alt || m.platform
                    || event.is_held || event.prefer_character_input
                    || crate::ordinary_startup_view::shortcuts::native_composition()
                {
                    return;
                }
                let handled = if event.keystroke.key == "tab" {
                    view.cycle_personal_tab(if m.shift { -1 } else { 1 }, window, cx)
                } else {
                    !m.shift && view.personal_chat_shortcut(&event.keystroke.key, window, cx)
                };
                if handled {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_1();
        if let Some(tab) = pane.tab(Kind::Account) {
            let focus_target = tab.state.clone();
            let close_target = tab.state.clone();
            let account = Button::new("ordinary.personal.account.show")
                .label("Account window")
                .on_activate(
                    busy,
                    cx.listener(move |this, _, _, cx| {
                        if this.section != Section::Personal
                            || !this.personal_browser.tab(Kind::Account)
                                .is_some_and(|t| Rc::ptr_eq(&focus_target, &t.state))
                        { return; }
                        this.personal_browser.selected = Some(Kind::Account);
                        this.personal_browser.place(cx);
                        cx.notify();
                    }),
                );
            let close = Button::new("ordinary.personal.account.close")
                .label("Close account window")
                .on_activate(
                    busy,
                    cx.listener(move |this, _, _, cx| {
                        if this.section != Section::Personal
                            || !this.personal_browser.tab(Kind::Account)
                                .is_some_and(|t| Rc::ptr_eq(&close_target, &t.state))
                        { return; }
                        this.personal_browser.close_account(cx);
                        cx.notify();
                    }),
                );
            panel = panel.child(div().flex().gap_2().child(account).child(close));
        }
        let Some(tab) = pane.selected.and_then(|kind| pane.tab(kind)) else {
            if pane.browser_focus {
                destinations = destinations.child(Button::new("personal.browser.restore").ghost()
                    .icon(ShellIcon::PanelLeft).accessibility_label("Return to workspace")
                    .on_activate(false,cx.listener(|v,_,_,cx| {
                        v.personal_browser.browser_focus = false;
                        cx.notify();
                    })));
            }
            if !pane.unknown && pane.creating.is_some()
                && matches!(pane.message.as_str(), "" | "Opening Personal browser…" | "Opening Muse settings…")
            {
                return panel.child(bar.child(destinations)).children(recovery)
                    .child(div().id("ordinary.personal.status").role(Role::Status)
                        .aria_label("Opening page").flex_1());
            }
            let message = if pane.message.is_empty() {
                "Your provider may ask you to sign in the first time you open it in this profile."
            } else {
                &pane.message
            };
            return panel.child(bar.child(destinations)).children(recovery).child(div().flex_1().min_h_0().flex().items_center().justify_center()
                .child(div().w_full().max_w(px(520.)).flex().flex_col().items_center().gap_3().p_4()
                    .child(div().size(px(48.)).rounded_xl().bg(cx.theme().muted).flex().items_center().justify_center()
                        .child(Icon::new(ShellIcon::Globe).size(px(23.)).text_color(cx.theme().muted_foreground)))
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD)
                        .child(if pane.message.is_empty() { "Opening Muse" } else { "Muse AI" }))
                    .child(div().id("ordinary.personal.status").role(Role::Status).text_sm().text_center()
                        .text_color(cx.theme().muted_foreground).child(message.to_owned()))));
        };
        let state = tab.state.borrow();
        let download = state.download_blocked && !pane.unknown && pane.visible && !pane.closing
            && !editing_profile && pane.tab(Kind::Account).is_none()
            && state.download_notice_allowed(tab.kind, &pane.signals.borrow());
        let permission = state.permission_blocked && !pane.unknown && pane.visible && !pane.closing
            && !editing_profile && pane.tab(Kind::Account).is_none()
            && state.download_notice_allowed(tab.kind, &pane.signals.borrow());
        let message = if pane.unknown {
            pane.message.clone()
        } else if state.loading {
            // Never insert a transient status row above the WebView. It resizes
            // the page twice on every navigation, including site redirects.
            String::new()
        } else if tab.kind == Kind::Account && (state.expired || state.failed) {
            "The account page could not load. Close the account window and try again.".into()
        } else if state.expired {
            "Your Personal session expired. Reopen the service and sign in on the provider’s page.".into()
        } else if state.failed && matches!(tab.kind, Kind::Tool(_)) {
            "The shortcut page could not load. Reopen it from Personal to start a fresh page.".into()
        } else if state.failed {
            "The website could not load. Try reloading the tab.".into()
        } else if state.auth {
            "Sign in on the provider’s page.".into()
        } else if !pane.signals.borrow().notice.is_empty() {
            pane.signals.borrow().notice.to_owned()
        } else if !pane.message.is_empty() {
            pane.message.clone()
        } else {
            state.origin.clone()
        };
        let kind = tab.kind;
        let epoch = state.navigation;
        let history = state.history_epoch;
        let mut navigation = destinations;
        for (id, label, action, allowed) in [
            ("ordinary.personal.back", "Back", 0, state.back),
            ("ordinary.personal.forward", "Forward", 1, state.forward),
            ("ordinary.personal.reload", "Reload", 2,
                !(matches!(kind, Kind::Tool(_)) && (state.failed || state.expired))),
        ] {
            let document = tab.state.clone();
            let restart = action == 2 && kind == Kind::Destination(PersonalDestination::Bot)
                && !state.auth && state.origin == "https://muse.ai";
            let hint = if restart { "Reload. Shift-click to reopen Muse sign-in from the home page" } else { label };
            navigation = navigation.child(Button::new(id).ghost().compact().tooltip(hint).accessibility_label(label)
                .icon(match action {0=>ShellIcon::ArrowLeft,1=>ShellIcon::ArrowRight,_=>ShellIcon::RefreshCw}).on_activate(
                busy || !allowed || !state.visible,
                cx.listener(move |this, _, w, cx| {
                    let pane = &mut this.personal_browser;
                    if pane.selected != Some(kind) || !pane.visible || pane.unknown || pane.closing
                        || pane.signals.borrow().invalidate.is_some() || pane.signals.borrow().popup.is_some()
                        || !pane.same_personal_profile(&this.saved.profile)
                    {
                        return;
                    }
                    let Some(tab) = pane.tab(kind) else {
                        return;
                    };
                    {
                        let s = tab.state.borrow();
                        if !personal_document_current(&document, &tab.state, epoch, history)
                            || action == 0 && !s.back || action == 1 && !s.forward
                            || action == 2 && matches!(kind, Kind::Tool(_)) && (s.failed || s.expired)
                        { return; }
                    }
                    let raw = tab.view.read(cx).raw().webview();
                    // An explicit browser action supersedes any pending
                    // shortcut or collection gesture in the previous page.
                    if let Some(service) = pane.service.take() {
                        service.cancel();
                    }
                    pane.cancel_muse_settings();
                    pane.timeline = None;
                    pane.meta.reset();
                    pane.collections.select_destination(kind);
                    let result = unsafe {
                        match action {
                            0 => raw.GoBack(),
                            1 => raw.GoForward(),
                            _ if restart && w.modifiers().shift => raw.Navigate(&HSTRING::from(PersonalDestination::Bot.target())),
                            _ => raw.Reload(),
                        }
                    };
                    if result.is_err() {
                        pane.message = "The browser action could not finish.".into();
                    } else {
                        pane.signals.borrow_mut().notice = "";
                        pane.message.clear();
                    }
                    cx.notify();
                }),
            ));
        }
        navigation = navigation.child(div().id("ordinary.personal.destinations.heading").role(Role::Heading)
            .flex_1().min_w_0().aria_label(if state.loading { "Opening page".to_owned() } else { state.origin.clone() }));
        if kind == MUSE_SPACES {
            let document = tab.state.clone();
            navigation = navigation
                .child(Button::new("spaces.browse").compact().ghost().icon(ShellIcon::Layers)
                    .label("Shared spaces").tooltip("Browse spaces in Muse")
                    .on_activate(selecting_blocked, cx.listener(|v,_,w,cx| v.open_muse_spaces(w,cx))))
                .child(Button::new("spaces.link").compact().label("Paste link")
                    .tooltip("Open a copied Muse space link")
                    .on_activate(selecting_blocked || !space_ready(&state), cx.listener(move |v,_,_,cx|{
                        v.paste_space_link(&document,epoch,history,cx);
                    })))
                .child(Button::new("spaces.local").compact().ghost().icon(ShellIcon::FolderOpen)
                    .tooltip("Local spaces").accessibility_label("Local spaces")
                    .on_activate(selecting_blocked, cx.listener(|v,_,w,cx|{
                        v.navigate_local_section(Section::Spaces,w,cx);
                    })));
        }
        let provider = personal_external_destination(kind, pane.account_opener);
        if let Some(destination) = provider.filter(|_| download || permission) {
            let document = tab.state.clone();
            navigation = navigation.child(
                Button::new("ordinary.personal.external")
                    .ghost().compact().icon(ShellIcon::ExternalLink).tooltip("Open provider in default browser")
                    .accessibility_label("Open provider in default browser")
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            if this.section != Section::Personal
                                || this.personal_browser.selected != Some(kind)
                                || !this.personal_browser.visible || this.personal_browser.unknown
                                || this.personal_browser.closing
                                || !this.personal_browser.same_personal_profile(&this.saved.profile)
                                || !this.personal_browser.tab(kind).is_some_and(|t| {
                                    personal_document_current(&document, &t.state, epoch, history)
                                })
                            {
                                return;
                            }
                            let outcome =
                                musebench_platform::windows_services::open_personal_destination(
                                    &this.saved.profile,
                                    destination,
                                );
                            if matches!(&outcome, musebench_platform::services::PlatformOutcome::Completed(())) {
                                let mut state = document.borrow_mut();
                                state.download_blocked = false;
                                state.permission_blocked = false;
                            }
                            this.personal_browser.message = match outcome {
                                musebench_platform::services::PlatformOutcome::Completed(()) => {
                                    "Windows opened the default browser."
                                }
                                _ => "Windows could not open the browser.",
                            }
                            .into();
                            cx.notify();
                        }),
                    ),
            );
        }
        // A blocked subframe does not imply that the main page failed.
        // Keep the document from moving under the pointer as frames load.
        let frame_notice = message == BLOCKED_FRAME;
        if download || permission || (!pane.unknown && !state.loading && !state.failed && !state.auth && !state.expired
            && (!pane.message.is_empty() || !pane.signals.borrow().notice.is_empty()))
        {
            let document = tab.state.clone();
            navigation = navigation.child(
                Button::new("ordinary.personal.notice.dismiss")
                    .ghost().compact().icon(if frame_notice {ShellIcon::LockKeyhole} else {ShellIcon::X})
                    .tooltip(if frame_notice {"Embedded content blocked · Click to dismiss"} else {"Dismiss notice"})
                    .accessibility_label(if frame_notice {"Embedded content blocked. Dismiss notice"} else {"Dismiss notice"})
                    .on_activate(busy, cx.listener(move |view, _, _, cx| {
                        let pane = &mut view.personal_browser;
                        if view.section == Section::Personal
                            && !pane.unknown && !pane.closing && pane.visible
                            && pane.same_personal_profile(&view.saved.profile)
                            && pane.signals.borrow().invalidate.is_none()
                            && pane.signals.borrow().popup.is_none()
                            && pane.selected == Some(kind)
                            && pane.tab(kind).is_some_and(|tab|
                                personal_document_current(&document, &tab.state, epoch, history))
                        {
                            let mut state = document.borrow_mut();
                            state.download_blocked = false;
                            state.permission_blocked = false;
                            pane.message.clear();
                            pane.signals.borrow_mut().notice = "";
                            cx.notify();
                        }
                    })),
            );
        }
        let focused = pane.browser_focus;
        let label = if focused { "Return to workspace" } else { "Expand in-app browser" };
        navigation = navigation.child(Button::new("personal.browser.focus").ghost().compact()
            .icon(if focused {ShellIcon::PanelLeft} else {ShellIcon::Globe})
            .tooltip(label).accessibility_label(label).selected(focused)
            .on_activate(false, cx.listener(move |v,_,_,cx|{
                if v.section == Section::Personal && v.personal_browser.selected == Some(kind) {
                    v.personal_browser.browser_focus = !focused;
                    cx.notify();
                }
            })));
        panel
            .children((pane.snapshot().is_none() || expanded || download || permission || pane.recovery.is_some() || pane.close_chat.is_some()).then(||bar.child(navigation.children(recovery).children(close_chat)).children(extras)))
            .children(download.then(|| div().id("ordinary.personal.download.blocked")
                .role(Role::Status)
                .child("Downloads are blocked in Personal. Choose “Open provider in default browser”, sign in there if needed, and start the download again. The browser opens a fixed provider page; your current address and download are not passed to it.")))
            .children(permission.then(|| div().id("ordinary.personal.permission.blocked")
                .role(Role::Status)
                .child("Website permission requests are denied in Personal. To use this feature, choose “Open provider in default browser”, sign in there if needed, and review the browser’s permission prompt. The browser opens a fixed provider page without passing your current address.")))
            .children((!message.is_empty() && message != state.origin && !frame_notice).then(||
                div()
                    .id("ordinary.personal.status")
                    .role(Role::Status).text_xs().text_color(cx.theme().muted_foreground)
                    .child(message)))
            .child(div().flex_1().min_h_0().child(personal_geometry::Viewport {
                owner: cx.weak_entity(),
                view: tab.view.clone(),
                state: tab.state.clone(),
                kind,
            }))
    }
}
