//! Live browser surfaces only. Never replay navigation, save a URL, or copy a
//! draft out of a provider document. Meta history has its own owner check.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Clone, PartialEq, Eq)]
struct Page {
    kind: Kind,
    navigation: u64,
    history: u64,
    route: [u8; 32],
}

#[derive(Clone)]
pub(super) struct Hidden {
    page: Page,
    at: Instant,
}

impl Hidden {
    pub(super) fn matches_hidden(&self, tab: &Tab, cx: &App) -> bool {
        self.page.current(tab) && Page::capture(tab, false, cx).as_ref() == Some(&self.page)
    }
}

impl Page {
    fn capture(tab: &Tab, visible: bool, cx: &App) -> Option<Self> {
        if !matches!(tab.kind, Kind::Destination(_) | Kind::Thread(_)) {
            return None;
        }
        let raw = tab.view.read(cx).raw();
        let mut shown = windows::core::BOOL::default();
        unsafe { raw.controller().IsVisible(&mut shown) }.ok()?;
        if shown.as_bool() != visible {
            return None;
        }
        let url = collection_document::source_url(&raw.webview()).ok()?;
        let state = tab.state.try_borrow().ok()?;
        if state.visible != visible
            || state.closed
            || state.loading
            || state.auth
            || state.failed
            || state.expired
            || state.account_boundary
            || state.process_failed
            || !state.committed_site
            || state.navigation == 0
            || !presentation::supported(tab.kind, &url)
            || musebench_core::personal_browser::display_origin(&url).as_ref()
                != Some(&state.origin)
            || matches!(tab.kind, Kind::Thread(_))
                && !collection_document::source_path(&Routes::Official, &url)
                    .is_some_and(recovery::thread_route)
        {
            return None;
        }
        Some(Self {
            kind: tab.kind,
            navigation: state.navigation,
            history: state.history_epoch,
            route: Sha256::digest(url.as_bytes()).into(),
        })
    }

    fn current(&self, tab: &Tab) -> bool {
        let s = tab.state.borrow();
        self.kind == tab.kind
            && self.navigation == s.navigation
            && self.history == s.history_epoch
            && !s.visible
            && !s.loading
            && !s.closed
            && !s.failed
            && !s.auth
            && !s.expired
            && !s.account_boundary
            && !s.process_failed
            && s.committed_site
    }
}

impl Pane {
    pub(super) fn place_live_tabs(&mut self, cx: &App) {
        // As in Electron, hide ALL outgoing children before showing an older
        // retained controller. A failed hide must never expose a second page.
        let selected = self
            .selected
            .filter(|_| self.visible && !self.closing && !self.unknown);
        let remember = self.tab(Kind::Account).is_none()
            && self.account_opener.is_none()
            && self.signals.borrow().invalidate.is_none()
            && self.signals.borrow().popup.is_none()
            && !self.closing
            && !self.unknown;
        let mut failed = false;
        for tab in &mut self.tabs {
            if selected == Some(tab.kind) && !tab.state.borrow().closed {
                continue;
            }
            if tab.state.borrow().visible {
                tab.hidden = if remember {
                    Page::capture(tab, true, cx).map(|page| Hidden {
                        page,
                        at: Instant::now(),
                    })
                } else {
                    None
                };
            }
            tab.resume = None;
            tab.focus_on_reveal = None;
            tab.placement = None;
            if !tab.state.borrow().closed && !tab.hide_verified(cx) {
                failed = true;
            }
        }
        if failed {
            self.fail_visibility(cx);
        }
        // The selected tab remains hidden until its actual, clipped viewport
        // has been measured and its native child placement verified.

    }
}

// Cycle in creation order. The resume buttons are sorted by recency, which
// would otherwise bounce the keyboard between the same two tabs forever.
fn cycle_order(count: usize, current: usize, reverse: bool) -> impl Iterator<Item = usize> {
    (1..count).map(move |offset| {
        let step = if reverse { count - offset } else { offset };
        (current + step) % count
    })
}

impl OrdinaryStartupView {
    fn tab_switch_available(&self) -> bool {
        let pane = &self.personal_browser;
        self.section == Section::Personal
            && !self.closing
            && !self.opening
            && self.document_viewer.is_none()
            && pane.visible
            && !pane.unknown
            && !pane.closing
            && !pane.preparing
            && pane.creating.is_none()
            && pane.settings_request.is_none()
            && pane.service.is_none()
            && pane.close_chat.is_none()
            && !pane.profile_private()
            && pane.account_opener.is_none()
            && pane.tab(Kind::Account).is_none()
            && pane.signals.borrow().popup.is_none()
            && pane.signals.borrow().invalidate.is_none()
            && pane
                .owner
                .as_ref()
                .is_some_and(|owner| Arc::ptr_eq(owner, &self.saved.profile))
    }

    pub(super) fn cycle_personal_tab(
        &mut self,
        steps: i8,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pane = &self.personal_browser;
        if steps == 0 || !self.personal_shortcut_ready(w)
            || !self.tab_switch_available()
            || pane.history_search_open()
            || pane.collections.panel_open()
            || pane.timeline.is_some()
        {
            return false;
        }
        let Some(index) = pane.tabs.iter().position(|tab| Some(tab.kind) == pane.selected) else {
            return false;
        };
        let active = &pane.tabs[index];
        let Some(page) = Page::capture(active, true, cx) else { return false };
        let current = (active.state.clone(), page);
        let distance = usize::from(steps.unsigned_abs());
        let available: Vec<_> = cycle_order(pane.tabs.len(), index, steps < 0).filter_map(|i| {
            let tab = &pane.tabs[i];
            let stamp = tab.hidden.as_ref()?;
            if !stamp.page.current(tab)
                || Page::capture(tab, false, cx).as_ref() != Some(&stamp.page)
            {
                return None;
            }
            Some((tab.state.clone(), stamp.clone()))
        }).take(distance).collect();
        // Include the active tab when wrapping. A full circuit is a no-op.
        let offset = distance % (available.len() + 1);
        if offset == 0 { return false; }
        let target = &available[offset - 1];
        self.switch_live_tab(Some(&current), Some(target), w, cx);
        let pane = &self.personal_browser;
        if pane.unknown || pane.selected != Some(target.1.page.kind) {
            return false;
        }
        // Restore keyboard focus only after the exact resumed page has been
        // verified in its new viewport. Ordinary mouse selection never does this.
        if let Some(tab) = self.personal_browser.tabs.iter_mut()
            .find(|tab| tab.kind == target.1.page.kind && Rc::ptr_eq(&tab.state, &target.0))
        {
            tab.focus_on_reveal = Some(w.focused(cx));
        }
        true
    }

    pub(super) fn personal_tab_controls(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.tab_switch_available() {
            return None;
        }
        let pane = &self.personal_browser;
        let active = match pane.selected {
            Some(kind) => {
                let tab = pane.tab(kind)?;
                Some((tab.state.clone(), Page::capture(tab, true, cx)?))
            }
            None => None,
        };
        let mut hidden = pane
            .tabs
            .iter()
            .filter_map(|tab| {
                let stamp = tab.hidden.as_ref()?;
                stamp.page.current(tab).then_some((tab, stamp))
            })
            .collect::<Vec<_>>();
        if active.is_none() && hidden.is_empty() {
            return None;
        }
        hidden.sort_by_key(|(_, stamp)| std::cmp::Reverse(stamp.at));
        let locked = busy
            || pane.timeline_working()
            || !pane.meta.timeline_ready()
            || !pane.collections.timeline_ready();
        let mut group = div()
            .id("ordinary.personal.live-tabs")
            .role(Role::Group)
            .aria_label("Open Personal tabs")
            .flex()
            .flex_wrap()
            .gap_1()
            .max_h(px(90.))
            .overflow_y_scroll();
        if active.is_some() && !hidden.is_empty() && !locked
            && !pane.history_search_open() && !pane.collections.panel_open() && pane.timeline.is_none()
        {
            group = group.child(div().id("ordinary.personal.tab.keys")
                .role(Role::Group)
                .aria_label("Next tab Ctrl+Tab. Previous tab Ctrl+Shift+Tab.")
                .child("Next tab Ctrl+Tab · Previous Ctrl+Shift+Tab"));
        }
        if active.is_some() {
            let current = active.clone();
            group = group.child(
                Button::new("ordinary.personal.tab.hide")
                    .label("Hide tab")
                    .on_activate(
                        locked,
                        cx.listener(move |view, _, w, cx| {
                            view.switch_live_tab(current.as_ref(), None, w, cx);
                        }),
                    ),
            );
        }
        for (i, (tab, stamp)) in hidden.into_iter().enumerate() {
            let label = match tab.kind {
                Kind::Destination(PersonalDestination::Chat) => "Resume Meta AI".into(),
                Kind::Destination(PersonalDestination::Bot) => "Resume Muse".into(),
                Kind::Destination(PersonalDestination::Ideas) => "Resume Ideas".into(),
                Kind::Destination(PersonalDestination::Goals) => "Resume Goals".into(),
                Kind::Thread(id) => format!("Resume side chat {id}"),
                _ => continue,
            };
            let target = (tab.state.clone(), stamp.clone());
            let current = active.clone();
            group = group.child(
                Button::new(("ordinary.personal.tab.resume", i))
                    .label(label)
                    .on_activate(
                        locked,
                        cx.listener(move |view, _, w, cx| {
                            view.switch_live_tab(current.as_ref(), Some(&target), w, cx);
                        }),
                    ),
            );
        }
        Some(group)
    }

    fn switch_live_tab(
        &mut self,
        from: Option<&(Rc<RefCell<TabState>>, Page)>,
        to: Option<&(Rc<RefCell<TabState>>, Hidden)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tab_switch_available()
            || self.busy()
            || !w.is_visible()
            || !w.is_window_active()
            || native_composition()
            || self.saved.profile.revalidate().is_err()
        {
            return;
        }
        let pane = &mut self.personal_browser;
        if pane.timeline_working()
            || !pane.meta.timeline_ready()
            || !pane.collections.timeline_ready()
            || pane.selected != from.map(|(_, p)| p.kind)
        {
            return;
        }
        if let Some((state, page)) = from {
            let Some(tab) = pane.tab(page.kind) else {
                return;
            };
            if !Rc::ptr_eq(state, &tab.state) || Page::capture(tab, true, cx).as_ref() != Some(page)
            {
                return;
            }
        }
        if let Some((state, stamp)) = to {
            let Some(tab) = pane.tab(stamp.page.kind) else {
                return;
            };
            if !Rc::ptr_eq(state, &tab.state)
                || !tab.hidden.as_ref().is_some_and(|h| h.at == stamp.at)
                || Page::capture(tab, false, cx).as_ref() != Some(&stamp.page)
            {
                return;
            }
        }
        pane.timeline = None;
        pane.meta.reset();
        pane.collections.hide();
        pane.recovery = None;
        pane.signals.borrow_mut().notice = "";
        pane.selected = to.map(|(_, stamp)| stamp.page.kind);
        pane.message = if to.is_none() {
            "Tab hidden. Resume it here while this session stays open.".into()
        } else {
            String::new()
        };
        pane.place(cx);
        if let Some((state, stamp)) = to {
            if !pane.unknown {
                if let Some(tab) = pane.tabs.iter_mut().find(|tab| Rc::ptr_eq(&tab.state, state)) {
                    tab.resume = Some(stamp.clone());
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::cycle_order;

    #[test]
    fn personal_tab_cycle_wraps_and_skips_unavailable_tabs() {
        assert_eq!(cycle_order(4, 2, false).collect::<Vec<_>>(), vec![3, 0, 1]);
        assert_eq!(cycle_order(4, 1, true).collect::<Vec<_>>(), vec![0, 3, 2]);
        assert_eq!(cycle_order(4, 3, false).find(|&i| i == 2), Some(2));
        assert_eq!(cycle_order(1, 0, true).next(), None);
        assert_eq!(cycle_order(0, 0, false).next(), None);
    }
}
