use super::collection_document::{meta_location, source_url, Document, Scope};
use super::meta_document::{conversation, Chat, Reminder};
use super::*;
use gpui_kit::component::button::ButtonVariants as _;
use musebench_platform::ordinary_profile::SavedMetaChatPins;

use std::{cell::Cell, sync::mpsc};

include!("ordinary_connection_directory.rs");
include!("ordinary_personal_meta_shortcuts.rs");
include!("ordinary_personal_meta_retention.rs");
include!("ordinary_personal_meta_history.rs");

#[derive(Clone)]
pub(super) enum Action {
    CheckOwner,
    Shortcut(MetaTool),
    ConfirmShortcut(MetaTool, String),
    Apps,
    ReviewApp(usize, Option<(u64, String, String)>),
    ConnectApp(usize, Option<(u64, String, String)>),
    History,
    LocalPins,
    Schedules,
    Open(Chat),
    Resume(Chat, RetainedChat, Rc<Document>),
    Pin(Chat, bool),
    New,
    Edit(Reminder),
    Options(Reminder),
    ConfirmOpen(String, Chat),
}
impl Action {
    fn kind(&self) -> Kind {
        match self {
            Self::CheckOwner
            | Self::History
            | Self::LocalPins
            | Self::Open(_)
            | Self::Resume(..)
            | Self::Pin(..)
            | Self::ConfirmOpen(..) => Kind::MetaHistory,
            Self::Apps | Self::ReviewApp(..) | Self::ConnectApp(..) => Kind::MetaApps,
            Self::Shortcut(tool) | Self::ConfirmShortcut(tool, _) => Kind::MetaTool(*tool),
            _ => Kind::MetaSchedules,
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum HistorySource {
    #[default]
    Recents,
    LocalPins,
    RecentsUnavailable,
}
enum Output {
    OwnerVerified,
    PinUnconfirmed,
    Route(MetaTool, String),
    ShortcutOpened,
    ConnectionGesture(bool),
    Apps(String,Vec<super::apps_document::Status>,Option<usize>),
    History(String, String, Vec<Chat>, HistorySource),
    Schedules(String, Vec<Reminder>),
    Open(String, Chat),
    Resume(RetainedChat),
    Opened(String, Chat),
    Activated,
}
struct Pending {
    enabled: Rc<Cell<bool>>,
    receiver: mpsc::Receiver<Result<Output, ()>>,
    kind: Kind,
    tab: Rc<RefCell<TabState>>,
    document: u64,
    history: u64,
    url: String,
    deadline: Instant,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.enabled.set(false)
    }
}
#[derive(Default)]
pub(super) struct Meta {
    queued: Option<Action>,
    waiting_until: Option<Instant>,
    pending: Option<Pending>,
    owner: Option<String>,
    basis: Option<String>,
    history_source: HistorySource,
    // Do not present cached titles in another reader, even if its first
    // navigation has the same ID and URL as the one just parked.
    history_document: Option<(Rc<RefCell<TabState>>, u64, u64)>,
    chats: Vec<Chat>,
    schedules: Vec<Reminder>,
    apps: Option<(u64,String,Vec<super::apps_document::Status>)>,
    apps_document: Option<(Rc<RefCell<TabState>>, u64, u64)>,
    // Preserve the reviewed document across enqueue, which withdraws the
    // displayed app rows before the asynchronous provider gesture.
    queued_apps_document: Option<(Rc<RefCell<TabState>>, u64, u64)>,
    selected: Option<String>,
    selected_location: Option<(u64, String)>,
    message: String,
    limit: usize,
    groups: HistoryGroups,
    next: Option<Instant>,
    opened: Option<(String, Chat, String, Instant)>,
    routing: Option<(MetaTool, String, String, Instant)>,
}
impl Meta {
    pub(super) fn profile_owner(&self, tab: &Tab) -> Option<&str> {
        self.verified_history(tab).then_some(self.owner.as_deref()).flatten()
    }
    fn verified_history(&self, tab: &Tab) -> bool {
        let s = tab.state.borrow();
        self.history_document.as_ref().is_some_and(|(state, navigation, history)| {
            Rc::ptr_eq(state, &tab.state) && s.navigation == *navigation && s.history_epoch == *history
        })
    }

    pub(super) fn timeline_ready(&self) -> bool {
        self.pending.is_none() && self.queued.is_none() && self.opened.is_none() && self.routing.is_none()
    }
    pub(super) fn reset(&mut self) {
        *self = Self::default()
    }
    fn enqueue(&mut self, action: Action) {
        self.pending.take();
        self.queued_apps_document = None;
        if matches!(action, Action::Apps | Action::ReviewApp(..) | Action::ConnectApp(..)) {
            self.apps = None;
            self.apps_document = None;
        }
        self.queued = Some(action);
        self.waiting_until = Some(Instant::now() + Duration::from_secs(15));
        self.opened = None;
        self.routing = None;
        self.next = None
    }
    fn failure(&mut self) {
        self.reset();
        self.message="Refresh the list from the signed-in Meta page. Its contents or account may have changed.".into();
    }
    fn unavailable(&mut self, kind: Kind) {
        if matches!(kind, Kind::MetaTool(_)) {
            self.reset();
            self.message = "Couldn’t confirm this shortcut. Use the controls on the Meta AI page.".into();
        } else {
            self.failure();
        }
    }
}
impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn open_settings_connections(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_apps_action(Action::Apps, w, cx);
    }
    fn settings_apps_ready(&self) -> bool {
        let pane = &self.personal_browser;
        self.selected_settings_category() == Some("connections")
            && !self.busy() && !self.opening && !self.closing
            && !pane.unknown && !pane.closing && !pane.preparing && pane.creating.is_none()
            && pane.tab(Kind::Account).is_none() && pane.account_opener.is_none()
            && !pane.profile_private() && pane.service.is_none() && pane.settings_request.is_none()
            && pane.signals.borrow().popup.is_none() && pane.signals.borrow().invalidate.is_none()
            && pane.same_personal_profile(&self.saved.profile)
            && pane.meta.timeline_ready() && pane.collections.timeline_ready() && !pane.timeline_working()
    }

    fn open_settings_apps_action(&mut self, action:Action, w:&mut Window,cx:&mut Context<Self>) {
        if !self.settings_apps_ready() || !w.is_visible() || !w.is_window_active()
            || native_composition() || self.saved.profile.revalidate().is_err()
        {
            self.status = "Finish the current Personal account or browser operation, then review Connections again.".into();
            cx.notify();
            return;
        }
        if self.navigate_local_section(Section::Personal, w, cx) {
            self.personal_browser.show_section(true, cx);
            self.request_meta(action, w, cx);
        }
    }

    fn current_meta_apps(&self, cx: &App) -> bool {
        let pane = &self.personal_browser;
        if self.section != Section::Personal || !pane.visible || pane.selected != Some(Kind::MetaApps)
            || pane.unknown || pane.closing || pane.tab(Kind::Account).is_some()
            || pane.account_opener.is_some() || pane.signals.borrow().popup.is_some()
            || pane.signals.borrow().invalidate.is_some()
            || !pane.owner.as_ref().is_some_and(|owner| Arc::ptr_eq(owner, &self.saved.profile))
            || pane.meta.owner.is_none()
        {
            return false;
        }
        let Some(tab) = pane.tab(Kind::MetaApps) else { return false };
        let Some((document, navigation, history)) = &pane.meta.apps_document else { return false };
        let Some((epoch, url, _)) = &pane.meta.apps else { return false };
        let state = tab.state.borrow();
        // The foreground App owns the tab entity and its native controller.
        // These synchronous COM queries borrow it only for this call; the
        // navigation/history checks bind the result to the current document.
        // The foreground App owns the tab entity and its native controller.
        // These synchronous COM queries borrow it only for this call. The
        // navigation/history checks bind the result to the current document.
        let native = tab.view.read(cx);
        let mut visible = windows::core::BOOL::default();
        Rc::ptr_eq(document, &tab.state) && state.navigation == *navigation && *epoch == *navigation
            && state.history_epoch == *history && state.visible && state.committed_site
            && !state.loading && !state.closed && !state.failed && !state.expired
            && !state.auth && !state.account_boundary && !state.process_failed
            && native.visible()
            && unsafe { native.raw().controller().IsVisible(&mut visible) }.is_ok() && visible.as_bool()
            && source_url(&native.raw().webview()).ok().as_ref() == Some(url)
    }
    pub(super) fn request_meta(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Personal
            || self.busy()
            || !self.personal_browser.visible
            || self.personal_browser.preparing
            || self.personal_browser.creating.is_some()
            || self.personal_browser.closing
            || self.personal_browser.unknown
            || self.personal_browser.tab(Kind::Account).is_some()
            || self.personal_browser.signals.borrow().popup.is_some()
            || self.personal_browser.signals.borrow().invalidate.is_some()
        {
            return;
        }
        let kind = action.kind();
        if kind == Kind::MetaApps && self.personal_browser.account_opener.is_some() {
            self.personal_browser.meta.failure();
            cx.notify();
            return;
        }
        let reviewed_apps_document = if let Action::ConnectApp(index, expected) | Action::ReviewApp(index, expected @ Some(_)) = &action {
            let approved = self.current_meta_apps(cx)
                && self.personal_browser.meta.apps.as_ref().is_some_and(|(epoch, url, rows)| {
                    let Some((want_epoch, want_url, owner)) = expected else { return false };
                    let status = rows.get(*index);
                    epoch == want_epoch && url == want_url && self.personal_browser.meta.owner.as_ref() == Some(owner)
                        && if matches!(action, Action::ConnectApp(..)) {
                            status == Some(&super::apps_document::Status::Unconnected)
                        } else {
                            status == Some(&super::apps_document::Status::Connected)
                        }
                });
            if !approved || !w.is_visible() || !w.is_window_active() || native_composition()
                || self.saved.profile.revalidate().is_err() {
                self.personal_browser.meta.failure();
                cx.notify();
                return;
            }
            self.personal_browser.meta.apps_document.clone()
        } else {
            None
        };
        if matches!(&action, Action::Open(_) | Action::History | Action::LocalPins | Action::Pin(..))
            && !self.personal_browser.park_meta_chat(&action, cx)
        {
            cx.notify();
            return;
        }
        self.select_personal_kind(kind, w, cx);
        if self.personal_browser.selected != Some(kind) {
            return;
        }
        let meta = &mut self.personal_browser.meta;
        if matches!(action, Action::Shortcut(_)) {
            meta.message = "Opening the Meta AI shortcut…".into();
        }
        meta.enqueue(action);
        meta.queued_apps_document = reviewed_apps_document;
        self.watch_personal(w, cx);
        cx.notify();
    }
    fn meta_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        action: Action,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id).label(label).on_activate(
            disabled,
            cx.listener(move |v, _, w, cx| v.request_meta(action.clone(), w, cx)),
        )
    }
    fn verified_app_button(&self, id: impl Into<ElementId>, label: impl Into<SharedString>,
        action: Action, disabled: bool, cx: &mut Context<Self>) -> Button {
        let expected = self.personal_browser.meta.apps_document.clone();
        Button::new(id).label(label).on_activate(disabled || expected.is_none(), cx.listener(move |v, _, w, cx| {
            let same = expected.as_ref().zip(v.personal_browser.meta.apps_document.as_ref())
                .is_some_and(|((old, n, h), (current, nav, history))|
                    Rc::ptr_eq(old, current) && n == nav && h == history);
            if same && v.current_meta_apps(cx) {
                v.request_meta(action.clone(), w, cx);
            }
        }))
    }

    pub(super) fn meta_apps_panel(&self, busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let pane = &self.personal_browser;
        let state = &pane.meta;
        let locked = busy || pane.unknown || pane.closing || pane.preparing || pane.creating.is_some()
            || pane.tab(Kind::Account).is_some() || pane.signals.borrow().popup.is_some()
            || pane.signals.borrow().invalidate.is_some() || !state.timeline_ready();
        let mut panel = div().id("personal.meta.apps.panel").role(Role::Group)
            .aria_label("Meta AI connected apps").flex().flex_col().gap_1()
            .child(div().flex().flex_wrap().gap_1()
                .child(self.meta_button("personal.meta.apps.refresh", "Refresh connected apps", Action::Apps, locked, cx))
                .child(Button::new("personal.meta.apps.settings").label("Back to Connections")
                    .on_activate(busy, cx.listener(|v, _, w, cx| { v.select_settings_category("connections", w, cx); }))));
        let mut rows = div().flex().flex_col().gap_1();
        if self.current_meta_apps(cx) {
            if let Some((epoch, url, statuses)) = &state.apps {
                use super::apps_document::Status;
                rows = rows.child("Last checked on this Meta AI page.");
                for (heading, wanted) in [
                    ("Connected apps", Status::Connected),
                    ("Unconnected apps", Status::Unconnected),
                    ("Status unavailable", Status::Unknown),
                ] {
                    let entries: Vec<_> = super::apps_document::APPS.iter().zip(statuses).enumerate()
                        .filter(|(_, (_, status))| **status == wanted).collect();
                    if entries.is_empty() && wanted == Status::Unknown { continue; }
                    rows = rows.child(div().id(match wanted {
                        Status::Connected => "personal.meta.connected",
                        Status::Unconnected => "personal.meta.unconnected",
                        Status::Unknown => "personal.meta.unknown",
                    }).role(Role::Heading).child(heading));
                    if entries.is_empty() {
                        rows = rows.child("No apps verified in this group.");
                        continue;
                    }
                    for (index, (name, status)) in entries {
                        let text = format!("{name} · {}", status.caption());
                        let mut row = div().flex().gap_2()
                            .child(div().id(("personal.meta.app.status",index)).role(Role::Label).aria_value(text.clone()).child(text));
                        if let Some(owner) = state.owner.as_ref() {
                            let expected = Some((*epoch, url.clone(), owner.clone()));
                            match status {
                                Status::Unconnected => row = row.child(self.verified_app_button(("personal.meta.app.connect",index), format!("Connect {name}"),
                                    Action::ConnectApp(index,expected), locked,cx)),
                                Status::Connected => row = row.child(self.verified_app_button(("personal.meta.app.manage",index), format!("Manage {name}"),
                                    Action::ReviewApp(index,expected), locked,cx)),
                                Status::Unknown => {}
                            }
                        }
                        rows = rows.child(row);
                    }
                }
            }
        } else if state.queued.is_some() || state.pending.is_some() {
            rows = rows.child("Checking connection status on Meta AI…");
        } else {
            rows = rows.child("Connection status is unavailable. Refresh or use the official Meta AI page below.");
        }
        if !state.message.is_empty() {
            panel = panel.child(div().id("personal.meta.apps.notice").role(Role::Status).child(state.message.clone()));
        }
        panel.child(div().id("personal.meta.rows").max_h(px(160.)).overflow_y_scroll().child(rows))
    }

    pub(super) fn meta_panel(&self, busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let pane = &self.personal_browser;
        let state = &pane.meta;
        let disabled = busy
            || pane.unknown
            || pane.closing
            || pane.preparing
            || pane.creating.is_some()
            || pane.tab(Kind::Account).is_some()
            || pane.signals.borrow().popup.is_some()
            || pane.signals.borrow().invalidate.is_some();
        let locked = disabled
            || state.pending.is_some()
            || state.queued.is_some()
            || state.opened.is_some()
            || state.routing.is_some();
        let mut panel = div()
            .id("personal.meta.panel")
            .role(Role::Group)
            .aria_label("Meta AI chats, scheduled tasks and connected apps")
            .flex()
            .flex_col()
            .gap_2();
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(div().px_2().text_xs().font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground).child("Meta AI"))
            .child(self.history_toggle(HistoryGroup::Pins, disabled, locked, cx).ghost())
            .child(self.history_toggle(HistoryGroup::Recents, disabled, locked, cx).ghost())
            .child(self.meta_button(
                "personal.meta.local-pins",
                "Local Meta pins",
                Action::LocalPins,
                locked,
                cx,
            ).ghost())
            .child(self.meta_button(
                "personal.meta.scheduled",
                "Scheduled tasks",
                Action::Schedules,
                disabled,
                cx,
            ).ghost());
        for (id, label, tool) in [
            ("personal.meta.new-chat", "New Meta chat", MetaTool::NewChat),
            ("personal.meta.search", "Search Meta chats", MetaTool::Search),
            ("personal.meta.media", "Media", MetaTool::Media),
            ("personal.meta.artifacts", "Artifacts", MetaTool::Artifacts),
            ("personal.meta.vibes", "Vibes", MetaTool::Vibes),
            ("personal.meta.general", "Meta AI settings", MetaTool::General),
        ] {
            bar = bar.child(self.meta_button(
                id, label, Action::Shortcut(tool),
                disabled || (locked && pane.selected == Some(Kind::MetaTool(tool))), cx,
            ).ghost());
        }
        let step = 5;
        let limit = state.limit.max(step);
        let (rows, count) = match pane.selected {
            Some(Kind::MetaTool(_)) => {
                if !state.message.is_empty() {
                    bar = bar.child(div().id("personal.meta.shortcut.status")
                        .role(Role::Status).child(state.message.clone()));
                }
                return panel.child(bar);
            }
            Some(Kind::MetaHistory) => {
                return self.meta_history_panel(panel, bar, disabled, locked, cx);
            }
            Some(Kind::MetaApps) => {
                return panel.child(bar).child(self.meta_apps_panel(busy, cx));
            }
            Some(Kind::MetaSchedules) => {
                bar = bar.child(self.meta_button(
                    "personal.meta.reread.scheduled",
                    "Refresh scheduled tasks",
                    Action::Schedules,
                    locked,
                    cx,
                ));
                let mut list = div().flex().flex_col().gap_1().child(self.meta_button(
                    "personal.meta.new",
                    "New task",
                    Action::New,
                    locked || state.owner.is_none(),
                    cx,
                ));
                if state.owner.is_some() && state.schedules.is_empty() {
                    list = list.child("No upcoming tasks.")
                }
                for (index, row) in state.schedules.iter().take(limit).enumerate() {
                    list = list.child(
                        div()
                            .flex()
                            .gap_2()
                            .child(self.meta_button(
                                ("personal.meta.edit", index),
                                format!("Edit scheduled task · {}", row.title),
                                Action::Edit(row.clone()),
                                locked || row.ambiguous,
                                cx,
                            ))
                            .child(row.timing.clone())
                            .child(self.meta_button(
                                ("personal.meta.options", index),
                                format!("Options for {}", row.title),
                                Action::Options(row.clone()),
                                locked || row.ambiguous,
                                cx,
                            )),
                    );
                }
                (list, state.schedules.len())
            }
            _ => return panel.child(bar),
        };
        if !state.message.is_empty() {
            bar = bar.child(state.message.clone())
        }
        panel = panel.child(bar).child(
            div()
                .id("personal.meta.rows")
                .max_h(px(160.))
                .overflow_y_scroll()
                .child(rows),
        );
        if count > limit {
            panel = panel.child(
                Button::new("personal.meta.more")
                    .label("Show more")
                    .on_activate(
                        locked,
                        cx.listener(move |v, _, _, cx| {
                            v.personal_browser.meta.limit = limit + step;
                            cx.notify()
                        }),
                    ),
            )
        }
        if limit > step {
            panel = panel.child(
                Button::new("personal.meta.fewer").label("Show fewer")
                    .on_activate(locked, cx.listener(move |v, _, _, cx| {
                        v.personal_browser.meta.limit = step;
                        cx.notify();
                    })),
            );
        }
        panel
    }
}
impl Document {
    async fn reviewed_meta_action(
        &self,
        profile: Arc<OrdinaryProfile>,
        action: Action,
        expected: Option<String>,
        basis: Option<String>,
        source: HistorySource,
    ) -> Result<Output, ()> {
        let initial_history = self.state.borrow().history_epoch;
        let owner = if matches!(action, Action::Shortcut(_) | Action::ConfirmShortcut(..)
            | Action::History | Action::LocalPins | Action::Open(_) | Action::Resume(..)
            | Action::Pin(..) | Action::ConfirmOpen(..))
        {
            self.meta_shortcut_owner().await?
        } else {
            self.meta_owner().await?
        };
        match &action {
            Action::Shortcut(tool) => return self.open_meta_shortcut(*tool, owner).await,
            Action::ConfirmShortcut(tool, expected) => {
                if &owner != expected || !self.confirm_meta_shortcut(*tool).await?
                    || self.meta_owner().await? != owner {
                    return Err(());
                }
                return Ok(Output::ShortcutOpened);
            }
            _ => {}
        }
        let current = || self.current();
        let verified = |previous: Option<&str>| {
            if previous == Some(&owner) {
                Ok(())
            } else {
                Err(())
            }
        };
        if let Action::ConnectApp(index, expected) = action {
            if expected.as_ref().is_none_or(|(epoch,url,who)| *epoch != self.navigation || url != &self.url || who != &owner) {
                return Err(());
            }
            return Ok(Output::ConnectionGesture(self.start_app_connection(&owner,index).await?));
        }
        if let Action::ReviewApp(index, expected) = action {
            if expected.as_ref().is_some_and(|(epoch,url,who)| *epoch != self.navigation || url != &self.url || who != &owner) {
                return Err(());
            }
            return Ok(Output::Apps(owner.clone(),self.read_apps(&owner,Some(index)).await?,Some(index)));
        }
        if matches!(action,Action::Apps){return Ok(Output::Apps(owner.clone(),self.read_apps(&owner,None).await?,None));}
        if matches!(action, Action::CheckOwner) {
            verified(expected.as_deref())?;
            return Ok(Output::OwnerVerified);
        }
        if let Action::ConfirmOpen(want, item) = action {
            verified(Some(&want))?;
            let (_, path) = meta_location(&self.routes, &self.url).ok_or(())?;
            if !conversation(path) || item.path.as_deref().is_some_and(|p| p != path)
                || self.meta_search_visible(self.root().await?).await?
            {
                return Err(());
            }
            return Ok(Output::Opened(owner, item));
        }
        if matches!(
            action,
            Action::Schedules | Action::New | Action::Edit(_) | Action::Options(_)
        ) {
            let result = self.reminders().await?;
            if self.meta_owner().await? != owner {
                return Err(());
            }
            let node = match action {
                Action::Schedules => {
                    return Ok(Output::Schedules(
                        owner,
                        result.cards.into_iter().map(|(r, _, _)| r).collect(),
                    ))
                }
                Action::New => {
                    verified(expected.as_deref())?;
                    result.composer
                }
                Action::Edit(ref want) | Action::Options(ref want) => {
                    verified(expected.as_deref())?;
                    let root = self.root().await?;
                    if !self
                        .nodes(root, "[role='dialog'],[role='menu']")
                        .await?
                        .is_empty()
                    {
                        return Err(());
                    }
                    let (_, edit, options) = result
                        .cards
                        .into_iter()
                        .find(|(r, _, _)| r == want && !r.ambiguous)
                        .ok_or(())?;
                    if matches!(action, Action::Edit(_)) {
                        edit
                    } else {
                        options
                    }
                }
                _ => return Err(()),
            };
            if self.meta_owner().await? != owner {
                return Err(());
            }
            self.call(
                "DOM.scrollIntoViewIfNeeded",
                serde_json::json!({"nodeId":node}),
            )
            .await?;
            self.activate_title(node).await?;
            return Ok(Output::Activated);
        }
        if !matches!(action, Action::History | Action::LocalPins) {
            verified(expected.as_deref())?;
        }
        // An explicit pin lookup needs the signed-in account but must not
        // manipulate the provider's search dialog. Only a list refresh can
        // fall back after a failed read. Never replay a failed gesture.
        let (source, observed) = match &action {
            Action::LocalPins => (HistorySource::LocalPins, Vec::new()),
            Action::History => match self.history(&owner, true).await {
                Ok(rows) => (HistorySource::Recents, rows),
                Err(_) => (HistorySource::RecentsUnavailable, Vec::new()),
            },
            _ if source != HistorySource::Recents => (source, Vec::new()),
            _ => (HistorySource::Recents, self.history(&owner, true).await?),
        };
        current()?;
        if self.meta_owner().await? != owner {
            return Err(());
        }
        let pins = SavedMetaChatPins::open(profile).map_err(|_| ())?;
        let stored = pins.read(&owner).map_err(|_| ())?;
        let stored_basis = stored["basis"].as_str().ok_or(())?;
        if source != HistorySource::Recents && !matches!(action, Action::History | Action::LocalPins) {
            if basis.as_deref() != Some(stored_basis) { return Err(()); }
            match &action {
                Action::Open(row) | Action::Resume(row, ..)
                    if row.local_pin && !row.recent && row.path.is_some() => {}
                Action::Pin(row, false) if row.local_pin && !row.recent => {}
                _ => return Err(()),
            }
        }
        let rows = Chat::merge_local(
            &owner,
            observed.iter().map(|(r, _)| r.clone()).collect(),
            &stored,
        )?;
        let action = match action {
            Action::Resume(want, chat, hidden) => {
                if chat.owner != owner || chat.id != want.id || !rows.contains(&want)
                    || want.path.as_ref().is_some_and(|path| {
                        !meta_location(&hidden.routes, &chat.url).is_some_and(|(_, p)| p == path)
                    })
                {
                    return Err(());
                }
                // Prove the hidden account as well as the active reader's.
                // A matching path alone must never reveal a retained draft.
                let confirmed = hidden.meta_owner().await.is_ok_and(|who| who == owner)
                    && !hidden.meta_search_visible(hidden.root().await?).await?
                    && hidden.current().is_ok();
                if self.meta_owner().await? != owner { return Err(()); }
                if confirmed && hidden.current().is_ok() { return Ok(Output::Resume(chat)); }
                Action::Open(want)
            }
            other => other,
        };
        match action {
            Action::History | Action::LocalPins => {
                if self.meta_owner().await? != owner { return Err(()); }
                Ok(Output::History(owner, stored_basis.into(), rows, source))
            }
            Action::Pin(want, pinned) => {
                let row = rows.iter().find(|r| **r == want).ok_or(())?;
                if basis.as_deref() != Some(stored_basis)
                    || row.local_pin == pinned
                    || pinned && !row.recent
                {
                    return Err(());
                }
                if self.meta_owner().await? != owner {
                    return Err(());
                }
                current()?;
                if self.state.borrow().history_epoch != initial_history { return Err(()); }
                match pins.set_reviewed_checked(&owner, stored_basis, &row.pin_value(), &row.id, pinned) {
                    Ok(()) | Err(true) => {},
                    Err(false) => return Err(()),
                };
                let saved = match pins.read(&owner) {
                    Ok(saved) => saved,
                    Err(_) => return Ok(Output::PinUnconfirmed),
                };
                if self.meta_owner().await.ok().as_deref() != Some(owner.as_str()) {
                    return Ok(Output::PinUnconfirmed);
                }
                let rows = match Chat::merge_local(
                    &owner,
                    observed.into_iter().map(|(r, _)| r).collect(),
                    &saved,
                ) {
                    Ok(rows) => rows,
                    Err(_) => return Ok(Output::PinUnconfirmed),
                };
                if rows.iter().any(|item| item.id == row.id && item.local_pin) != pinned {
                    return Ok(Output::PinUnconfirmed);
                }
                Ok(Output::History(
                    owner,
                    saved["basis"].as_str().ok_or(())?.into(),
                    rows,
                    source,
                ))
            }
            Action::Open(want) => {
                let row = rows.into_iter().find(|r| *r == want).ok_or(())?;
                if self.meta_owner().await? != owner {
                    return Err(());
                }
                if row.path.is_none() {
                    let (_, node) = observed
                        .into_iter()
                        .find(|(r, _)| r.id == row.id && r.label == row.label)
                        .ok_or(())?;
                    self.call(
                        "DOM.scrollIntoViewIfNeeded",
                        serde_json::json!({"nodeId":node}),
                    )
                    .await?;
                    // Navigation can retire this document during mouse release. Confirmation reads the actual resulting Meta document.
                    let _ = self.activate_title(node).await;
                }
                Ok(Output::Open(owner, row))
            }
            _ => Err(()),
        }
    }
}
impl Pane {
    pub(super) fn poll_meta(&mut self, profile: Arc<OrdinaryProfile>, cx: &App) -> bool {
        let Some(kind @ (Kind::MetaHistory | Kind::MetaSchedules | Kind::MetaApps | Kind::MetaTool(_))) = self.selected else {
            return false;
        };
        if !self.visible
            || self.closing
            || self.unknown
            || self.tab(Kind::Account).is_some()
            || self.signals.borrow().popup.is_some()
            || self.signals.borrow().invalidate.is_some()
        {
            self.meta.reset();
            return false;
        }
        if self.meta.queued.is_some()
            && self.meta.waiting_until.is_some_and(|end| Instant::now() >= end)
        {
            self.meta.unavailable(kind);
            return true;
        }
        let Some(tab) = self.tab(kind) else {
            return false;
        };
        let state = tab.state.clone();
        let web = tab.view.read(cx).raw().webview();
        let s = state.borrow();
        if s.auth || s.expired || s.closed || s.failed
            || (kind == Kind::MetaApps && (s.account_boundary || s.process_failed || self.account_opener.is_some()))
        {
            drop(s);
            if self.meta.owner.is_some() || self.meta.queued.is_some()
                || self.meta.pending.is_some() || self.meta.routing.is_some()
            {
                self.meta.unavailable(kind);
                return true;
            }
            return false;
        }
        if self.meta.pending.as_ref().is_some_and(|p| Instant::now() >= p.deadline)
            || self.meta.routing.as_ref().is_some_and(|(_, _, _, end)| Instant::now() >= *end)
            || self.meta.opened.as_ref().is_some_and(|(_, _, _, end)| Instant::now() >= *end)
        {
            self.meta.unavailable(kind);
            return true;
        }
        if !s.visible || s.loading || !s.committed_site {
            if kind == Kind::MetaApps && self.meta.apps.take().is_some() {
                self.meta.apps_document = None;
                return true;
            }
            return false;
        }
        let epoch = s.navigation;
        let history = s.history_epoch;
        drop(s);
        let url = source_url(&web).unwrap_or_default();
        if kind == Kind::MetaApps && self.meta.apps.is_some()
            && (!self.meta.apps_document.as_ref().is_some_and(|(document, n, h)|
                Rc::ptr_eq(document, &state) && *n == epoch && *h == history)
                || self.meta.apps.as_ref().is_some_and(|(n, u, _)| *n != epoch || *u != url))
        {
            self.meta.apps = None;
            self.meta.apps_document = None;
            return true;
        }
        let routes = self.collection_routes();
        let Some((origin, path)) = meta_location(&routes, &url) else {
            if self.meta.owner.is_some() || self.meta.queued.is_some()
                || self.meta.pending.is_some() || self.meta.routing.is_some()
            {
                self.meta.unavailable(kind);
                return true;
            }
            return false;
        };
        if self.meta.selected_location.as_ref().is_some_and(|(n, u)| *n != epoch || u != &url) {
            self.meta.selected = None;
            self.meta.selected_location = None;
            return true;
        }
        if let Some(p) = self.meta.pending.take() {
            if p.kind == Kind::MetaApps && (p.kind != kind || !Rc::ptr_eq(&p.tab, &state)
                || p.document != epoch || p.history != history || p.url != url)
            {
                drop(p); // revokes the active document guard before another DOM step
                self.meta.failure();
                return true;
            }
            match p.receiver.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    self.meta.pending = Some(p);
                    return false;
                }
                Ok(Ok(out))
                    if p.kind == kind
                        && Rc::ptr_eq(&p.tab, &state)
                        && (!matches!(&out, Output::Resume(_) | Output::OwnerVerified | Output::PinUnconfirmed | Output::Opened(..) | Output::Apps(..) | Output::ConnectionGesture(_))
                            || p.history == history)
                        && ((p.document == epoch && p.url == url)
                            || matches!(&out,Output::Open(_,r) if r.path.is_none() && conversation(path)
                                && meta_location(&routes, &p.url).is_some_and(|(site, _)| site == origin))
                            || matches!(&out,Output::Route(tool, _) if kind == Kind::MetaTool(*tool)
                                && tool.matches_path(path)
                                && meta_location(&routes, &p.url).is_some_and(|(site, _)| site == origin))) =>
                {
                    match out {
                        Output::OwnerVerified => {}
                        Output::PinUnconfirmed => {
                            self.meta.reset();
                            self.meta.message = "The pin change could not be confirmed. Refresh the signed-in list before trying again.".into();
                            return true;
                        }
                        Output::Route(tool, owner) => {
                            self.meta.routing = Some((
                                tool, owner, origin.to_owned(), Instant::now() + Duration::from_secs(4),
                            ));
                            return true;
                        }
                        Output::ShortcutOpened => {
                            self.meta.message.clear();
                            return true;
                        }
                        Output::ConnectionGesture(started) => {
                            self.meta.reset();
                            self.meta.message=if started {"Continue with the provider’s sign-in and permissions on the open page."}
                                else {"This app’s Connect control is unavailable. Check the open app settings."}.into();
                            return true;
                        }
                        Output::Apps(owner,rows,review)=>{
                            use super::apps_document::{APPS,Status};
                            self.meta.message=match review.and_then(|i|APPS.get(i).zip(rows.get(i))) {
                                Some((name,Status::Connected))=>format!("{name} is connected. Manage it on the Meta AI page below."),
                                Some((name,Status::Unconnected))=>format!("{name} is available. Choose Connect to review the provider’s permissions."),
                                Some((name,Status::Unknown))=>format!("Could not verify {name}. Check the open Meta AI settings."),
                                None=>String::new(),
                            };
                            self.meta.owner=Some(owner);
                            self.meta.apps=Some((epoch,url.clone(),rows));
                            self.meta.apps_document=Some((state.clone(),epoch,history));
                        }
                        Output::History(owner, basis, chats, source) => {
                            self.retire_other_meta_chats(&owner, cx);
                            let changed = self.meta.owner.as_deref() != Some(&owner);
                            self.meta.groups.loaded(changed, self.meta.history_source, source);
                            if changed {
                                self.meta.limit = 0;
                                self.meta.selected = None;
                                self.meta.selected_location = None;
                            } else if self.meta.selected.as_ref().is_some_and(|id| !chats.iter().any(|r| &r.id == id)) {
                                self.meta.selected = None;
                                self.meta.selected_location = None;
                            }
                            self.meta.owner = Some(owner);
                            self.meta.basis = Some(basis);
                            self.meta.chats = chats;
                            self.meta.history_source = source;
                            self.meta.message.clear();
                        }
                        Output::Schedules(owner, rows) => {
                            self.meta.owner = Some(owner);
                            self.meta.schedules = rows;
                            self.meta.message.clear();
                        }
                        Output::Activated => {
                            self.meta.message = "Continue in the open Meta page.".into()
                        }
                        Output::Open(owner, row) => {
                            if let Some(path) = &row.path {
                                // poll_meta runs on the foreground App. The
                                // borrowed WebView and path remain owned by
                                // this tab and row through Navigate; completion
                                // is confirmed separately by the location fence.
                                if unsafe {
                                    web.Navigate(&HSTRING::from(format!("{origin}{path}")))
                                }
                                .is_err()
                                {
                                    self.meta.failure();
                                    return true;
                                }
                            }
                            self.meta.opened = Some((
                                owner, row, p.url.clone(), Instant::now() + Duration::from_secs(6),
                            ));
                        }
                        Output::Opened(owner, row) => {
                            self.remember_meta_chat(&owner, &row, &url);
                            self.meta.owner = Some(owner);
                            self.meta.selected = Some(row.id);
                            self.meta.selected_location = Some((epoch, url.clone()));
                            self.meta.message.clear();
                        }
                        Output::Resume(chat) => {
                            if !self.resume_meta_chat(chat, cx) {
                                self.meta.failure();
                                return true;
                            }
                        }
                    }
                    if kind == Kind::MetaHistory && self.meta.owner.is_some()
                        && self.meta.opened.is_none() && self.meta.basis.is_some()
                    {
                        // A successful resume swaps out the transient reader.
                        // Capture the confirmed visible document after the swap.
                        self.meta.history_document = self.tab(kind).map(|tab| {
                            let s = tab.state.borrow();
                            (tab.state.clone(), s.navigation, s.history_epoch)
                        });
                    }
                    self.meta.next = Some(Instant::now() + Duration::from_secs(4));
                }
                _ => self.meta.unavailable(kind),
            }
            return true;
        }
        if let Some((tool, owner, site, end)) = self.meta.routing.take() {
            if kind != Kind::MetaTool(tool) || site != origin {
                self.meta.unavailable(kind);
                return true;
            }
            if !tool.matches_path(path) {
                self.meta.routing = Some((tool, owner, site, end));
                return false;
            }
            self.meta.queued = Some(Action::ConfirmShortcut(tool, owner));
        }
        if let Some((owner, row, previous, end)) = self.meta.opened.take() {
            if !meta_location(&routes, &previous).is_some_and(|(site, _)| site == origin) {
                self.meta.failure();
                return true;
            }
            if conversation(path) && row.path.as_deref().map_or(url != previous, |p| p == path) {
                self.meta.queued = Some(Action::ConfirmOpen(owner, row));
            } else if Instant::now() < end {
                self.meta.opened = Some((owner, row, previous, end));
                return false;
            } else {
                self.meta.failure();
                return true;
            }
        }
        if self.meta.queued.is_none()
            && self.meta.next.is_some_and(|d| Instant::now() >= d)
            && self.meta.owner.is_some()
        {
            self.meta.next = None;
            self.meta.queued = Some(match kind {
                Kind::MetaHistory | Kind::MetaApps => Action::CheckOwner,
                _ => Action::Schedules,
            });
        }
        let Some(action) = self.meta.queued.take() else {
            return false;
        };
        if matches!(&action, Action::ConnectApp(..) | Action::ReviewApp(_, Some(_))) {
            // Same-document Back/Forward may preserve navigation ID and URL.
            // The exact reviewed history epoch and tab must survive enqueue.
            let current = self.meta.queued_apps_document.take().is_some_and(|(document, n, h)|
                Rc::ptr_eq(&document, &state) && n == epoch && h == history);
            if kind != Kind::MetaApps || !current {
                self.meta.failure();
                return true;
            }
        } else {
            self.meta.queued_apps_document = None;
        }
        self.meta.waiting_until = None;
        let enabled = Rc::new(Cell::new(true));
        let (tx, receiver) = mpsc::sync_channel(1);
        let document = Document {
            web,
            state: state.clone(),
            signals: self.signals.clone(),
            routes,
            active: enabled.clone(),
            deadline: Instant::now() + Duration::from_secs(8),
            executor: cx.background_executor().clone(),
            navigation: epoch,
            url: url.clone(),
            scope: if kind == Kind::MetaApps { Scope::MetaApps { history } } else { Scope::Meta },
            root_node: Cell::new(None),
        };
        let expected = self.meta.owner.clone();
        let basis = self.meta.basis.clone();
        let source = self.meta.history_source;
        let action = self.retained_meta_request(action, &document, cx);
        self.meta.pending = Some(Pending {
            enabled,
            receiver,
            kind,
            tab: state,
            document: epoch,
            history,
            url,
            deadline: document.deadline,
        });
        cx.foreground_executor()
            .spawn(async move {
                let result = document
                    .reviewed_meta_action(profile, action, expected, basis, source)
                    .await;
                let _ = tx.send(result);
            })
            .detach();
        true
    }
}

#[cfg(test)]
include!("ordinary_personal_meta_test.rs");
