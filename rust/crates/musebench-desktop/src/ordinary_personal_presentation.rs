//! Switch MuseBench's surrounding navigation without modifying the provider
//! document. Its own controls must remain visible for native hit testing.
use super::collection_document::{meta_location, source_path, source_url, GroupKind};
use super::*;
use gpui_kit::component::Selectable;
use sha2::{Digest, Sha256};

#[derive(Clone)]
struct Page {
    kind: Kind,
    state: Rc<RefCell<TabState>>,
    navigation: u64,
    history: u64,
    route: [u8; 32],
}

impl Page {
    fn same(&self, other: &Self) -> bool {
        self.kind == other.kind
            && Rc::ptr_eq(&self.state, &other.state)
            && self.navigation == other.navigation
            && self.history == other.history
            && self.route == other.route
    }
}

// Only known, canonical top-level pages. Authentication callbacks, fragments,
// query strings and unfamiliar routes all keep the standard browser controls.
pub(super) fn supported(kind: Kind, url: &str) -> bool {
    if url.contains(['?', '#']) || !musebench_core::personal_browser::allowed_navigation(url, false)
    {
        return false;
    }
    match kind {
        Kind::Destination(PersonalDestination::Chat)
        | Kind::MetaHistory
        | Kind::MetaRetained(_)
        | Kind::MetaTool(MetaTool::NewChat) => meta_location(&Routes::Official, url)
            .is_some_and(|(_, path)| path == "/" || meta_document::conversation(path)),
        Kind::Destination(
            PersonalDestination::Bot | PersonalDestination::Ideas | PersonalDestination::Goals,
        )
        | Kind::Thread(_)
        | Kind::Tool(_) => source_path(&Routes::Official, url).is_some_and(|path| {
            matches!(path, "/" | "/ideas" | "/goals" | "/feed" | "/library")
                || recovery::thread_route(path)
                || GroupKind::Ideas.item_path(path).is_some()
                || GroupKind::Goals.item_path(path).is_some()
        }),
        // Keep account, apps, settings and task-specific controls in place.
        _ => false,
    }
}

impl OrdinaryStartupView {
    fn personal_layout_page(&self, cx: &App) -> Option<Page> {
        let pane = &self.personal_browser;
        if self.section != Section::Personal
            || self.opening
            || self.closing
            || self.document_viewer.is_some()
            || !pane.visible
            || pane.closing
            || pane.unknown
            || pane.preparing
            || pane.creating.is_some()
            || pane.account_opener.is_some()
            || pane.tab(Kind::Account).is_some()
            || pane.settings_request.is_some()
            || pane.service.is_some()
            || pane.signals.borrow().popup.is_some()
            || pane.signals.borrow().invalidate.is_some()
            || !Arc::ptr_eq(pane.owner.as_ref()?, &self.saved.profile)
        {
            return None;
        }
        let tab = pane.tab(pane.selected?)?;
        let raw = tab.view.read(cx).raw();
        let mut visible = windows::core::BOOL::default();
        unsafe { raw.controller().IsVisible(&mut visible) }.ok()?;
        if !visible.as_bool() {
            return None;
        }
        let url = source_url(&raw.webview()).ok()?;
        let s = tab.state.try_borrow().ok()?;
        if !s.visible
            || s.loading
            || s.closed
            || s.failed
            || s.auth
            || s.expired
            || s.account_boundary
            || s.process_failed
            || !s.committed_site
            || s.navigation == 0
            || !supported(tab.kind, &url)
            || musebench_core::personal_browser::display_origin(&url).as_ref() != Some(&s.origin)
        {
            return None;
        }
        Some(Page {
            kind: tab.kind,
            state: tab.state.clone(),
            navigation: s.navigation,
            history: s.history_epoch,
            route: Sha256::digest(url.as_bytes()).into(),
        })
    }

    pub(super) fn personal_layout_controls(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> (bool, Option<Stateful<Div>>) {
        let Some(page) = self.personal_layout_page(cx) else {
            return (false, None);
        };
        let pane = &self.personal_browser;
        let original = pane.original_layout;
        let locked = busy
            || pane.timeline_working()
            || !pane.meta.timeline_ready()
            || !pane.collections.timeline_ready();
        let mut controls = div()
            .id("ordinary.personal.layout")
            .role(Role::Group)
            .aria_label("Personal layout")
            .flex()
            .flex_wrap()
            .gap_1();
        for (id, label, target) in [
            (
                "ordinary.personal.layout.integrated",
                "Integrated · Show MuseBench shortcuts",
                false,
            ),
            (
                "ordinary.personal.layout.original",
                "Original site · Hide shortcuts",
                true,
            ),
        ] {
            let expected = page.clone();
            let selected = original == target;
            controls = controls.child(
                Button::new(id)
                    .label(label)
                    .selected(selected)
                    .toggled(selected)
                    .on_activate(
                        locked,
                        cx.listener(move |view, _, w, cx| {
                            if selected
                                || view.busy()
                                || !w.is_visible()
                                || !w.is_window_active()
                                || native_composition()
                                || view.personal_browser.original_layout != original
                                || view.personal_browser.timeline_working()
                                || !view.personal_browser.meta.timeline_ready()
                                || !view.personal_browser.collections.timeline_ready()
                                || !view
                                    .personal_layout_page(cx)
                                    .is_some_and(|p| expected.same(&p))
                                || view.saved.profile.revalidate().is_err()
                            {
                                return;
                            }
                            // Release any preview and its refresh ticket when hiding the
                            // timeline. Keep the live browser, drafts and filter untouched.
                            if target {
                                view.personal_browser.timeline = None;
                            }
                            view.personal_browser.original_layout = target;
                            cx.notify();
                        }),
                    ),
            );
        }
        (original, Some(controls))
    }
}
