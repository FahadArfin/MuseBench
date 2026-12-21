//! Local Personal navigation to the official Muse settings dialog only.
//! These actions are separate from the control channel's three dock tools.
use super::collection_document::{Document, Scope, source_url};
use super::*;
use serde_json::json;
use std::cell::Cell;

#[derive(Clone, Copy)]
enum Destination {
    General,
    Connectors,
    Messaging,
}

impl Destination {
    fn tab(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Connectors => "Connectors",
            Self::Messaging => "Messaging channels",
        }
    }
}

impl Pane {
    pub(super) fn cancel_muse_settings(&mut self) {
        if let Some(ticket) = self.settings_request.take() {
            ticket.set(false);
            if let Some(creating) = self.creating.as_mut().filter(|c| c.kind == Kind::MuseSettings) {
                creating.task.cancel();
            }
            if self.message.starts_with("Opening Muse settings") { self.message.clear(); }
        }
    }

    fn can_open_settings(&self) -> bool {
        !self.unknown && !self.closing && !self.preparing && self.creating.is_none()
            && self.settings_request.is_none() && self.tab(Kind::Account).is_none()
            && self.signals.borrow().popup.is_none() && self.signals.borrow().invalidate.is_none()
    }

    pub(super) fn owns_settings(&self, active: &Rc<Cell<bool>>) -> bool {
        active.get() && self.visible && !self.unknown && !self.closing
            && self.settings_request.as_ref().is_some_and(|r| Rc::ptr_eq(r, active))
            && self.selected == Some(Kind::MuseSettings) && self.tab(Kind::Account).is_none()
            && self.signals.borrow().popup.is_none() && self.signals.borrow().invalidate.is_none()
            && self.creating.as_ref().is_none_or(|c| c.kind == Kind::MuseSettings)
    }
}

impl OrdinaryStartupView {
    pub(super) fn personal_settings_shortcuts(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let b = &self.personal_browser;
        let mut buttons = div().flex().flex_wrap().gap_1();
        let locked = busy || !b.can_open_settings();
        for (id, label, destination) in [
            ("ordinary.personal.muse.settings", "Muse settings", Destination::General),
            ("ordinary.personal.muse.connectors", "Muse apps", Destination::Connectors),
            ("ordinary.personal.muse.messaging", "Messaging channels", Destination::Messaging),
        ] {
            buttons = buttons.child(Button::new(id).label(label)
                .on_activate(locked, cx.listener(move |v, _, w, cx| {
                    if v.section == Section::Personal {
                        v.open_muse_settings(destination, w, cx);
                    }
                })));
        }
        if let Some(ticket) = b.settings_request.clone() {
            buttons = buttons.child(Button::new("ordinary.personal.muse.settings.stop").label("Cancel")
                .on_activate(false, cx.listener(move |v, _, _, cx| {
                    if v.personal_browser.owns_settings(&ticket) {
                        v.personal_browser.cancel_muse_settings();
                        v.personal_browser.message = "Settings shortcut stopped. Check the current Muse page.".into();
                        cx.notify();
                    }
                })));
        }
        buttons
    }

    pub(in crate::ordinary_startup_view) fn muse_connector_shortcuts(
        &self, busy: bool, cx: &mut Context<Self>,
    ) -> Div {
        let locked = busy || !self.personal_browser.can_open_settings();
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (id, label, destination) in [
            ("settings.muse.apps", "Muse connected apps", Destination::Connectors),
            ("settings.muse.whatsapp", "WhatsApp messaging channels", Destination::Messaging),
        ] {
            buttons = buttons.child(Button::new(id).label(label)
                .on_activate(locked, cx.listener(move |v, _, w, cx| {
                    if !v.busy() && w.is_visible() && w.is_window_active()
                        && v.personal_browser.can_open_settings()
                        && (matches!(v.selected_settings_category(), Some("connections" | "connectors"))
                            || v.selected_customize_tab() == Some("connectors"))
                        && v.navigate_local_section(Section::Personal, w, cx)
                    {
                        v.personal_browser.show_section(true, cx);
                        v.open_muse_settings(destination, w, cx);
                    }
                })));
        }
        div().flex().flex_col().gap_1().child(buttons)
            .child("Opens Muse settings. You decide which apps to connect and whether to pair a phone.")
    }

    fn open_muse_settings(&mut self, destination: Destination, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Personal || self.busy() || !w.is_visible() || !w.is_window_active()
            || !self.personal_browser.visible || !self.personal_browser.can_open_settings()
        {
            return;
        }
        if self.saved.profile.revalidate().is_err() {
            self.personal_browser.message = "The Personal profile could not be verified. Reopen Personal before trying again.".into();
            cx.notify();
            return;
        }
        let ticket = Rc::new(Cell::new(true));
        self.personal_browser.settings_request = Some(ticket.clone());
        self.select_personal_kind(Kind::MuseSettings, w, cx);
        if !self.personal_browser.owns_settings(&ticket) {
            self.personal_browser.cancel_muse_settings();
            return;
        }
        let profile = self.saved.profile.clone();
        self.personal_browser.message = "Opening Muse settings…".into();
        self.watch_personal(w, cx);
        cx.notify();
        let until = Instant::now() + Duration::from_secs(15);
        cx.spawn_in(w, async move |this, cx| {
            let executor = cx.background_executor().clone();
            let confirmed = loop {
                if !ticket.get() || Instant::now() >= until { break false; }
                let ready = this.update_in(cx, |v, w, cx| {
                    let b = &v.personal_browser;
                    if !w.is_visible() || !w.is_window_active() || v.section != Section::Personal
                        || !Arc::ptr_eq(&profile, &v.saved.profile) || !b.owns_settings(&ticket)
                    {
                        return Err(());
                    }
                    if b.preparing || b.creating.is_some() { return Ok(None); }
                    let tab = b.tab(Kind::MuseSettings).ok_or(())?;
                    let state = tab.state.borrow();
                    if !state.visible || state.closed || state.auth || state.expired || state.failed { return Err(()); }
                    if state.loading || !state.committed_site || state.navigation == 0 { return Ok(None); }
                    let web = tab.view.read(cx).raw().webview();
                    if source_url(&web)? != PersonalDestination::Bot.target() { return Err(()); }
                    Ok(Some((web, tab.state.clone(), b.signals.clone(), state.navigation)))
                });
                let (web, state, signals, navigation) = match ready {
                    Ok(Ok(Some(info))) => info,
                    Ok(Ok(None)) => {
                        executor.timer(Duration::from_millis(75)).await;
                        continue;
                    }
                    _ => break false,
                };
                let context = RefCell::new(cx.clone());
                let owner = this.clone();
                let active = ticket.clone();
                let tab = state.clone();
                let original = profile.clone();
                let guard = Rc::new(move || {
                    let Ok(mut context) = context.try_borrow_mut() else { return false };
                    context.update(|w, cx| {
                        let Some(entity) = owner.upgrade() else { return false };
                        let v = entity.read(cx);
                        let b = &v.personal_browser;
                        w.is_visible() && w.is_window_active() && !v.closing && !v.opening
                            && v.section == Section::Personal && v.document_viewer.is_none()
                            && Arc::ptr_eq(&original, &v.saved.profile) && b.owns_settings(&active)
                            && b.tab(Kind::MuseSettings).is_some_and(|t| {
                                let mut visible = windows::core::BOOL::default();
                                Rc::ptr_eq(&tab, &t.state)
                                    && unsafe { t.view.read(cx).raw().controller().IsVisible(&mut visible) }.is_ok()
                                    && visible.as_bool()
                            })
                    }).unwrap_or(false)
                });
                let page = Document {
                    web, state, signals, navigation, routes: Routes::Official, executor: executor.clone(),
                    active: ticket.clone(), root_node: Cell::new(None), scope: Scope::MuseSettings(guard),
                    deadline: until.min(Instant::now() + Duration::from_secs(8)),
                    url: PersonalDestination::Bot.target().to_owned(),
                };
                break page.muse_settings(destination).await.is_ok() && page.current().is_ok();
            };
            let _ = this.update_in(cx, |v, w, cx| {
                let b = &mut v.personal_browser;
                if !b.settings_request.as_ref().is_some_and(|live| Rc::ptr_eq(live, &ticket)) { return; }
                let current = b.owns_settings(&ticket) && w.is_visible() && w.is_window_active();
                b.cancel_muse_settings();
                if current {
                    b.message = if confirmed {
                        format!("Muse settings · {}. Manage your choices on the official page.", destination.tab())
                    } else {
                        "Couldn’t verify that settings page. Use the menu on the Muse page to open Settings.".into()
                    };
                }
                cx.notify();
            });
        }).detach();
    }
}

include!("ordinary_personal_muse_settings_document.rs");
