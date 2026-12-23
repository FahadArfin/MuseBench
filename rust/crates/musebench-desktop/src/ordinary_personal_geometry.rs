use super::*;
use session::geometry::{Target, PLACEMENT_BUDGET};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{IsChild, IsWindow, IsWindowVisible},
};

#[link(name = "user32")]
unsafe extern "system" { fn GetFocus() -> isize; }

fn child_window(native: &gpui_webview::WebView) -> Option<HWND> {
    let mut child = HWND::default();
    unsafe { native.raw().controller().ParentWindow(&mut child) }.ok()?;
    (!child.is_invalid() && unsafe { IsWindow(Some(child)) }.as_bool()).then_some(child)
}

fn owns_focus(child: HWND) -> bool {
    let focus = HWND(unsafe { GetFocus() } as *mut std::ffi::c_void);
    !focus.is_invalid() && (focus == child || unsafe { IsChild(child, focus) }.as_bool())
}

pub(super) fn verified_hidden(native: &gpui_webview::WebView) -> bool {
    let Some(child) = child_window(native) else { return false };
    let mut visible = windows::core::BOOL::default();
    !native.visible()
        && unsafe { native.raw().controller().IsVisible(&mut visible) }.is_ok()
        && !visible.as_bool()
        && !unsafe { IsWindowVisible(child) }.as_bool()
        && !owns_focus(child)
}

impl Tab {
    pub(super) fn hide_verified(&self, cx: &App) -> bool {
        {
            let mut state = self.state.borrow_mut();
            state.visible = false;
            state.download_blocked = false;
            state.permission_blocked = false;
            state.shortcut = None;
        }
        let native = self.view.read(cx);
        if verified_hidden(native) { return true; }
        if child_window(native).is_some_and(owns_focus) {
            let _ = native.raw().focus_parent();
        }
        native.set_visible(false).is_ok() && verified_hidden(native)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome { Shown, Hidden, Retry, Failed }

impl Pane {
    pub(super) fn mark_cleanup_unknown(&mut self) {
        self.unknown = true;
        self.cleanup_retry_until.get_or_insert_with(|| Instant::now() + Duration::from_secs(5));
    }

    // Retained children can outlive the rendered Personal viewport. Check
    // their native visibility and focus even while another section owns input.
    pub(super) fn retained_children_hidden(&self, cx: &App) -> bool {
        self.tabs.iter().all(|tab| {
            let state = tab.state.borrow();
            state.closed
                || (self.visible && self.selected == Some(tab.kind) && state.visible)
                || verified_hidden(tab.view.read(cx))
        })
    }

    fn overlay_hidden(&self, cx: &App) -> bool {
        self.tabs.iter().all(|tab| verified_hidden(tab.view.read(cx)))
            && (!self.unknown || self.creating.is_none())
    }

    pub(in crate::ordinary_startup_view) fn suspend_for_overlay(&mut self, cx: &App) -> bool {
        self.show_section(false, cx);
        if !self.overlay_hidden(cx) && !self.unknown {
            self.fail_visibility(cx);
        }
        self.overlay_hidden(cx)
    }

    pub(super) fn retry_unknown_cleanup(&mut self, cx: &App) -> bool {
        if !self.cleanup_retry_pending() { return false; }
        self.clear_personal_state();
        self.signals.borrow_mut().popup.take();
        if let Some(creating) = &mut self.creating {
            creating.popup.take();
            creating.task.cancel();
            if creating.task.close_state() == CleanupState::Settled {
                self.creating = None;
            }
        }
        for kind in self.tabs.iter().map(|tab| tab.kind).collect::<Vec<_>>() {
            self.close_kind(kind, cx);
        }
        self.message = "Personal browser closure could not be confirmed. Close and reopen the application when possible before using Personal again.".into();
        true
    }

    pub(super) fn cleanup_retry_pending(&self) -> bool {
        cleanup_retry_allowed(
            self.unknown,
            self.cleanup_retry_until,
            Instant::now(),
            !self.tabs.is_empty() || self.creating.is_some(),
        )
    }

    pub(super) fn fail_visibility(&mut self, cx: &App) {
        self.mark_cleanup_unknown();
        self.clear_personal_state();
        self.signals.borrow_mut().popup.take();
        if let Some(creating) = &mut self.creating {
            creating.popup.take();
            creating.task.cancel();
        }
        // Close every admitted controller; keep any unresolved close in the
        // pane so the normal application close boundary can retry it.
        for kind in self.tabs.iter().map(|tab| tab.kind).collect::<Vec<_>>() {
            self.close_kind(kind, cx);
        }
        self.message = "The Personal browser viewport could not be verified. Close and reopen the application when possible before using Personal again.".into();
    }

    fn place_viewport(&mut self, kind: Kind, target: Option<Target>, w: &Window, cx: &App) -> Outcome {
        let Some(index) = self.tabs.iter().position(|tab| tab.kind == kind) else {
            return Outcome::Hidden;
        };
        if self.tabs.iter().enumerate().any(|(i, tab)| i != index
            && !tab.state.borrow().closed && !verified_hidden(tab.view.read(cx))) {
            return Outcome::Failed;
        }
        let tab = &mut self.tabs[index];
        let Some(target) = target else {
            tab.placement = None;
            return if tab.hide_verified(cx) { Outcome::Hidden } else { Outcome::Failed };
        };
        if tab.state.borrow().visible && target.matches(tab.view.read(cx)) && target.shown(tab.view.read(cx)) {
            tab.placement = None;
            return Outcome::Shown;
        }
        if !tab.hide_verified(cx) { return Outcome::Failed; }
        if tab.resume.as_ref().is_some_and(|stamp| !stamp.matches_hidden(tab, cx)) {
            // The resume button was bound to a particular live document.
            // Expired or changed content must be explicitly selected again.
            tab.resume = None;
            tab.hidden = None;
            tab.focus_on_reveal = None;
            tab.placement = None;
            self.selected = None;
            self.message = "This retained tab changed. Choose the service to reopen it.".into();
            return Outcome::Hidden;
        }
        let now = Instant::now();
        let until = tab.placement.map_or(now + PLACEMENT_BUDGET, |(_, until)| until);
        if now >= until { return Outcome::Failed; }
        let native = tab.view.read(cx);
        if target.container(native).is_none() {
            tab.placement = Some((None, until));
            return Outcome::Retry;
        }
        if !target.matches(native) {
            let requested = tab.placement.and_then(|(requested, _)| requested);
            if requested != Some(target) && !target.position(native) { return Outcome::Failed; }
            if !target.matches(native) {
                tab.placement = Some((Some(target), until));
                return Outcome::Retry;
            }
        }
        if !verified_hidden(native) || !native.set_visible(true).is_ok()
            || !target.matches(native) || !target.shown(native) {
            return Outcome::Failed;
        }
        tab.placement = None;
        tab.hidden = None;
        tab.resume = None;
        tab.state.borrow_mut().visible = true;
        if tab.focus_on_reveal.take().is_some_and(|previous| match previous {
            Some(focus) => focus.is_focused(w),
            None => w.focused(cx).is_none(),
        }) && w.is_window_active() && !native_composition() {
            let _ = native.raw().focus();
        }
        Outcome::Shown
    }
}

pub(super) struct Viewport {
    pub(super) owner: WeakEntity<OrdinaryStartupView>,
    pub(super) view: Entity<gpui_webview::WebView>,
    pub(super) state: Rc<RefCell<TabState>>,
    pub(super) kind: Kind,
}

impl Viewport {
    fn current(&self, v: &OrdinaryStartupView) -> bool {
        let pane = &v.personal_browser;
        v.section == Section::Personal && !v.closing && !v.opening
            && v.document_viewer.is_none() && pane.visible && !pane.unknown && !pane.closing
            && pane.owner.as_ref().is_some_and(|owner| Arc::ptr_eq(owner, &v.saved.profile))
            && pane.selected == Some(self.kind)
            && pane.tab(self.kind).is_some_and(|tab| tab.view == self.view
                && Rc::ptr_eq(&self.state, &tab.state) && !tab.state.borrow().closed)
    }
}

impl IntoElement for Viewport {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for Viewport {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let style = Style { size: Size::full(), flex_shrink: 1., ..Default::default() };
        (w.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), w: &mut Window, cx: &mut App) -> Option<Hitbox> {
        let measured = Target::from_viewport(bounds, w);
        let outcome = self.owner.update(cx, |v, cx| {
            if !self.current(v) {
                return Outcome::Hidden;
            }
            let before = self.state.borrow().visible;
            if !before && v.saved.profile.revalidate().is_err() {
                v.personal_browser.retire_personal_session(cx);
                v.personal_browser.message = "The Personal profile changed. Reopen Personal to continue.".into();
                cx.notify();
                return Outcome::Hidden;
            }
            let outcome = v.personal_browser.place_viewport(self.kind, measured.map(|(target, _)| target), w, cx);
            if outcome == Outcome::Failed {
                v.personal_browser.fail_visibility(cx);
                cx.notify();
            } else if before != self.state.borrow().visible || v.personal_browser.selected != Some(self.kind) {
                cx.notify();
            }
            outcome
        }).unwrap_or(Outcome::Hidden);
        if outcome == Outcome::Retry {
            let owner = self.owner.clone();
            let state = self.state.clone();
            let kind = self.kind;
            w.on_next_frame(move |_, cx| {
                let _ = owner.update(cx, |v, cx| {
                    if v.personal_browser.selected == Some(kind)
                        && v.personal_browser.tab(kind).is_some_and(|tab| Rc::ptr_eq(&state, &tab.state)) {
                        cx.notify();
                    }
                });
            });
        }
        if outcome == Outcome::Shown {
            measured.map(|(_, clip)| w.insert_hitbox(clip, HitboxBehavior::BlockMouse))
        } else {
            None
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), hitbox: &mut Option<Hitbox>, w: &mut Window, _: &mut App) {
        let Some(hitbox) = hitbox.as_ref() else { return };
        let bounds = hitbox.bounds;
        let owner = self.owner.clone();
        let view = self.view.clone();
        let state = self.state.clone();
        let kind = self.kind;
        w.with_content_mask(Some(ContentMask { bounds }), |w| {
            w.on_mouse_event(move |event: &MouseDownEvent, _, _, cx| {
                if bounds.contains(&event.position) { return; }
                if owner.upgrade().is_some_and(|owner| {
                    let v = owner.read(cx);
                    let pane = &v.personal_browser;
                    v.section == Section::Personal && pane.visible && !pane.unknown
                        && !pane.closing && pane.selected == Some(kind)
                        && pane.tab(kind).is_some_and(|tab| tab.view == view
                            && Rc::ptr_eq(&state, &tab.state) && tab.state.borrow().visible)
                        && view.read(cx).visible()
                }) {
                    let failed = view.read(cx).raw().focus_parent().is_err();
                    if let Some(owner) = owner.upgrade() {
                        let _ = owner.update(cx, |v, cx| {
                            const NOTICE: &str = "Could not move keyboard focus from the Personal browser. Click outside it again.";
                            if failed {
                                v.personal_browser.message = NOTICE.into();
                                cx.notify();
                            } else if v.personal_browser.message == NOTICE {
                                v.personal_browser.message.clear();
                                cx.notify();
                            }
                        });
                    }
                }
            });
        });
    }
}
