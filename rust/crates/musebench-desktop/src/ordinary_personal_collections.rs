use super::*;
use collection_document::{
    source_path, source_url, CollectionItem, Document, GroupKind, Read, Selection, Target,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use std::{cell::Cell, collections::VecDeque, sync::mpsc};
#[cfg(test)]
include!("ordinary_personal_collection_test.rs");

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Status {
    #[default]
    Idle,
    Reading,
    Ready,
    Unavailable,
    SignedOut,
}
#[derive(Clone)]
struct Row {
    item: CollectionItem,
    epoch: u64,
    document: u64,
    url: String,
}
#[derive(Default)]
struct Group {
    status: Status,
    rows: Vec<Row>,
    expanded: bool,
    limit: usize,
    selected: Option<CollectionItem>,
    agent: Option<String>,
}
impl Group {
    fn matching(&self, query: &str) -> Vec<&Row> {
        let normalized = query.trim().to_lowercase();
        self.rows
            .iter()
            .filter(|row| row.item.title.to_lowercase().contains(&normalized))
            .collect()
    }
}
#[derive(Clone)]
enum Request {
    Read(GroupKind),
    Pick(GroupKind, Row),
    OpenDraft,
}
impl Request {
    fn group(&self) -> GroupKind {
        match self {
            Self::Read(g) | Self::Pick(g, _) => *g,
            Self::OpenDraft => GroupKind::Chats,
        }
    }
}
enum Answer {
    Read(Read),
    Thread(String),
    SignedOutDraft,
    Navigate(CollectionItem, String),
    Preview(CollectionItem),
    UnconfirmedPreview,
    Stale,
}
struct Pending {
    active: Rc<Cell<bool>>,
    result: mpsc::Receiver<Answer>,
    group: GroupKind,
    epoch: u64,
    document: u64,
    url: String,
    state: Rc<RefCell<TabState>>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.active.set(false);
    }
}
#[derive(Default)]
pub(super) struct Collections {
    open: bool,
    filter: Option<Entity<InputState>>,
    _subscription: Option<Subscription>,
    groups: [Group; 3],
    queue: VecDeque<Request>,
    pending: Option<Pending>,
    epoch: u64,
    next_tab: u64,
    opening: Option<(Kind, String)>,
    established: bool,
    confirming: Option<(GroupKind, Option<CollectionItem>, String, Instant)>,
    next_refresh: Option<Instant>,
}
impl Collections {
    pub(super) fn panel_open(&self) -> bool {
        self.open
    }
    pub(super) fn timeline_ready(&self) -> bool {
        self.pending.is_none() && self.confirming.is_none() && self.queue.is_empty()
    }
    pub(super) fn reset(&mut self) {
        self.hide();
        self.epoch = self.epoch.wrapping_add(1);
        self.groups = Default::default();
        self.established = false;
        self.opening = None;
        self.open = false;
        self.filter = None;
        self._subscription = None;
    }
    pub(super) fn hide(&mut self) {
        self.pending.take();
        self.queue.clear();
        self.confirming = None;
        self.next_refresh = None;
        for group in &mut self.groups {
            if group.status == Status::Reading {
                group.status = if group.rows.is_empty() { Status::Idle } else { Status::Ready };
            }
        }
    }
    pub(super) fn select_destination(&mut self, kind: Kind) {
        self.hide();
        if !Self::is_collection(kind) {
            self.open = false;
            self.filter = None;
            self._subscription = None;
        } else if self.open {
            self.queue.extend(GroupKind::ALL.map(Request::Read));
        }
    }
    fn is_collection(kind: Kind) -> bool {
        matches!(kind, Kind::Destination(PersonalDestination::Bot | PersonalDestination::Ideas
            | PersonalDestination::Goals) | Kind::Thread(_))
    }
    pub(super) fn opening_thread(&self, kind: Kind) -> Option<&str> {
        self.opening
            .as_ref()
            .filter(|(k, _)| *k == kind)
            .map(|(_, path)| path.as_str())
    }
    fn refresh(&mut self) {
        self.hide();
        self.queue.extend(GroupKind::ALL.map(Request::Read));
    }
}
impl Pane {
    // If the user entered /thread/... through Muse's own controls, that
    // WebView now owns the side-chat draft. Preserve it under a thread slot
    // before creating another main conversation. Never copy page contents.
    pub(super) fn retain_muse_thread(&mut self, cx: &App) -> bool {
        let bot = Kind::Destination(PersonalDestination::Bot);
        if !self.visible || self.closing || self.unknown
            || self.creating.is_some() || self.tab(Kind::Account).is_some()
            || self.signals.borrow().popup.is_some() || self.signals.borrow().invalidate.is_some()
        {
            return false;
        }
        let routes = self.collection_routes();
        let Some(tab) = self.tabs.iter_mut().find(|t| t.kind == bot) else { return false };
        let mut state = tab.state.borrow_mut();
        if !state.inspect_thread || state.loading || state.closed || !state.committed_site
            || state.auth || state.expired || state.failed
        {
            return false;
        }
        state.inspect_thread = false;
        let Ok(url) = source_url(&tab.view.read(cx).raw().webview()) else { return false };
        let Some(path) = source_path(&routes, &url) else { return false };
        if !recovery::thread_route(path) {
            return false;
        }
        let Some(id) = self.collections.next_tab.checked_add(1) else { return false };
        self.collections.next_tab = id;
        state.retained_thread = Some(id);
        tab.kind = Kind::Thread(id);
        if self.selected == Some(bot) {
            self.selected = Some(tab.kind);
        }
        drop(state);
        if self.collections.open {
            self.collections.refresh();
        }
        true
    }
    fn collection_signed_out(&mut self, cx: &App) {
        let established = self.collections.established;
        self.collections.reset();
        for group in &mut self.collections.groups {
            group.status = Status::SignedOut;
        }
        let old = self
            .tabs
            .iter()
            .filter(|t| {
                matches!(t.kind, Kind::Thread(_))
                    || matches!(
                        t.kind,
                        Kind::Destination(PersonalDestination::Ideas | PersonalDestination::Goals)
                    )
            })
            .map(|t| t.kind)
            .collect::<Vec<_>>();
        let bot = Kind::Destination(PersonalDestination::Bot);
        for k in old {
            if established || matches!(k, Kind::Thread(_)) {
                self.close_kind(k, cx);
            }
        }
        if self.selected.is_some_and(|k| self.tab(k).is_none()) && self.tab(bot).is_some() {
            self.selected = Some(bot);
            self.place(cx);
        }
        self.message = "Sign in on the Muse page to see your collections.".into();
    }
    pub(super) fn collection_routes(&self) -> Routes {
        #[cfg(test)]
        if let Some(routes) = &self.fixture_routes {
            return routes.clone();
        }
        Routes::Official
    }
    fn retained_location(&self, kind: Kind, cx: &App) -> Option<(u64, String)> {
        if !matches!(kind, Kind::Thread(_)) || self.unknown || self.closing
            || self.tab(Kind::Account).is_some() || self.signals.borrow().popup.is_some()
            || self.signals.borrow().invalidate.is_some()
        {
            return None;
        }
        let tab = self.tab(kind)?;
        let s = tab.state.borrow();
        if s.closed || s.auth || s.expired || s.loading || s.failed || !s.committed_site {
            return None;
        }
        let url = source_url(&tab.view.read(cx).raw().webview()).ok()?;
        let path = source_path(&self.collection_routes(), &url)?;
        recovery::thread_route(path)
            .then(|| (s.navigation, path.to_string()))
    }
    fn collection_detail(&self, group: GroupKind, cx: &App) -> Option<(u64, String)> {
        let kind = Kind::Destination(group.destination());
        if group == GroupKind::Chats || self.selected != Some(kind)
            || !self.visible || !self.collections.open || self.closing || self.unknown
            || self.tab(Kind::Account).is_some() || self.signals.borrow().popup.is_some()
            || self.signals.borrow().invalidate.is_some()
        {
            return None;
        }
        let tab = self.tab(kind)?;
        let s = tab.state.borrow();
        if !s.visible || s.loading || s.failed || s.auth || s.expired || s.closed || !s.committed_site {
            return None;
        }
        let url = source_url(&tab.view.read(cx).raw().webview()).ok()?;
        group.item_path(source_path(&self.collection_routes(), &url)?)?;
        Some((s.navigation, url))
    }
    fn show_collection_thread(
        &mut self,
        path: String,
        profile: Arc<OrdinaryProfile>,
        w: &Window,
        cx: &App,
    ) -> bool {
        if path != "/thread/new" && GroupKind::Chats.item_path(&path).is_none() {
            return false;
        }
        for tab in self
            .tabs
            .iter()
            .filter(|tab| matches!(tab.kind, Kind::Thread(_)))
        {
            if self.retained_location(tab.kind, cx).is_some_and(|(_, p)| p == path) {
                let kind = tab.kind;
                self.selected = Some(kind);
                self.place(cx);
                return true;
            }
        }
        let Some(id) = self.collections.next_tab.checked_add(1) else {
            return false;
        };
        let kind = Kind::Thread(id);
        self.collections.next_tab = id;
        self.collections.opening = Some((kind, path));
        if self.begin(kind, None, profile, w, cx).is_err() {
            self.collections.opening = None;
            return false;
        }
        self.selected = Some(kind);
        self.place(cx);
        true
    }
    pub(super) fn poll_collection(
        &mut self,
        profile: Arc<OrdinaryProfile>,
        w: &Window,
        cx: &App,
    ) -> bool {
        if self.retain_muse_thread(cx) {
            return true;
        }
        if !self.collections.open
            || !self.visible
            || self.closing
            || self.unknown
            || self.tab(Kind::Account).is_some()
            || self.signals.borrow().popup.is_some()
            || self.signals.borrow().invalidate.is_some()
        {
            self.collections.hide();
            return false;
        }
        if let Some((g, item, path, until)) = self.collections.confirming.take() {
            let kind = Kind::Destination(g.destination());
            let routes = self.collection_routes();
            let confirmed = self.selected == Some(kind)
                && self.tab(kind).is_some_and(|t| {
                    let s = t.state.borrow();
                    !s.loading
                        && !s.closed
                        && !s.auth
                        && !s.expired
                        && !s.failed
                        && s.committed_site
                        && source_url(&t.view.read(cx).raw().webview())
                            .ok()
                            .as_ref()
                            .and_then(|u| source_path(&routes, u))
                            .is_some_and(|current| current == path)
                });
            if confirmed {
                let root = item.is_none();
                self.collections.groups[g.index()].selected = item;
                if root {
                    self.collections.queue.push_front(Request::Read(g));
                }
                return true;
            }
            if Instant::now() < until {
                self.collections.confirming = Some((g, item, path, until));
                return false;
            }
            self.message =
                "Muse could not confirm the selected page. Check the open collection.".into();
            return true;
        }
        if let Some(p) = self.collections.pending.take() {
            let received = p.result.try_recv();
            if matches!(received, Err(mpsc::TryRecvError::Empty)) {
                self.collections.pending = Some(p);
                return false;
            }
            let valid = p.epoch == self.collections.epoch
                && self
                    .tab(Kind::Destination(p.group.destination()))
                    .is_some_and(|tab| {
                        let s = tab.state.borrow();
                        Rc::ptr_eq(&p.state, &tab.state)
                            && !s.closed
                            && !s.auth
                            && !s.expired
                            && !s.failed
                            && !s.loading
                            && s.committed_site
                            && s.navigation == p.document
                            && source_url(&tab.view.read(cx).raw().webview()).ok().as_ref()
                                == Some(&p.url)
                    });
            let result = if valid {
                received.unwrap_or(Answer::Stale)
            } else {
                Answer::Stale
            };
            let group = &mut self.collections.groups[p.group.index()];
            match result {
                Answer::Read(Read::Ready(items, selection, agent)) => {
                    group.agent = agent;
                    group.selected = match selection {
                        Selection::Known(selected) => selected,
                        Selection::Unreported => None,
                    };
                    group.rows = items
                        .into_iter()
                        .map(|(item, _)| Row {
                            item,
                            epoch: p.epoch,
                            document: p.document,
                            url: p.url.clone(),
                        })
                        .collect();
                    group.status = Status::Ready;
                    if p.group == GroupKind::Chats {
                        self.collections.established = true;
                    }
                }
                Answer::Read(Read::SignedOut) => {
                    self.collection_signed_out(cx);
                }
                Answer::Read(Read::Unavailable) => {
                    group.status = Status::Unavailable;
                }
                Answer::Read(Read::Loading) => {
                    group.status = Status::Reading;
                }
                Answer::Thread(path) => {
                    if !self.show_collection_thread(path, profile, w, cx) {
                        self.message = "The side chat could not open.".into();
                    }
                }
                Answer::SignedOutDraft => {
                    self.collection_signed_out(cx);
                    if !self.show_collection_thread("/thread/new".into(), profile, w, cx) {
                        self.message = "The side chat could not open.".into();
                    }
                }
                Answer::Navigate(item, path) => {
                    let destination = Kind::Destination(p.group.destination());
                    let target = format!(
                        "{}{}",
                        collection_document::route_origin(&self.collection_routes()),
                        path
                    );
                    if self.selected == Some(destination)
                        && self.tab(destination).is_some_and(|t| unsafe {
                            t.view
                                .read(cx)
                                .raw()
                                .webview()
                                .Navigate(&HSTRING::from(&target))
                                .is_ok()
                        })
                    {
                        self.collections.confirming =
                            Some((p.group, Some(item), path, Instant::now() + Duration::from_secs(6)));
                    } else {
                        self.message = "The selected page could not open.".into();
                    }
                }
                Answer::Preview(item) => {
                    group.selected = Some(item);
                }
                Answer::UnconfirmedPreview => {
                    group.selected = None;
                    self.message = "Muse couldn’t confirm this preview. Check the open collection.".into();
                }
                Answer::Stale => {
                    group.status = Status::Unavailable;
                    self.message =
                        "This Muse item changed. Refresh the sidebar to select it again.".into();
                }
            }
            self.collections.next_refresh = Some(Instant::now() + Duration::from_millis(1800));
            return true;
        }
        if self.collections.queue.is_empty()
            && self
                .collections
                .next_refresh
                .is_some_and(|next| Instant::now() >= next)
            && matches!(
                self.selected,
                Some(
                    Kind::Destination(
                        PersonalDestination::Bot
                            | PersonalDestination::Ideas
                            | PersonalDestination::Goals
                    ) | Kind::Thread(_)
                )
            )
        {
            self.collections.refresh();
        }
        let Some(request) = self.collections.queue.front().cloned() else {
            return false;
        };
        if self.creating.is_some() || self.preparing || self.storage.is_none() {
            return false;
        }
        let group = request.group();
        let kind = Kind::Destination(group.destination());
        if !self.collections.established && group != GroupKind::Chats && self.selected != Some(kind)
        {
            self.collections.queue.pop_front();
            return true;
        }
        if self.tab(kind).is_none() {
            if self.begin(kind, None, profile, w, cx).is_err() {
                self.collections.queue.pop_front();
                self.collections.groups[group.index()].status = Status::Unavailable;
            }
            return true;
        }
        let tab = self.tab(kind).unwrap();
        let s = tab.state.borrow();
        if s.loading || !s.committed_site && !s.failed {
            return false;
        }
        let routes = self.collection_routes();
        let web = tab.view.read(cx).raw().webview();
        let url = source_url(&web).unwrap_or_default();
        let state = tab.state.clone();
        let document = s.navigation;
        let signed_out = s.auth || s.expired;
        let invalid = s.closed || s.failed || signed_out;
        drop(s);
        self.collections.queue.pop_front();
        let epoch = self.collections.epoch;
        let active = Rc::new(Cell::new(true));
        let (tx, result) = mpsc::sync_channel(1);
        if signed_out {
            self.collection_signed_out(cx);
            if matches!(request, Request::OpenDraft) {
                self.show_collection_thread("/thread/new".into(), profile, w, cx);
            }
            return true;
        }
        if invalid {
            self.collections.groups[group.index()].status = Status::Unavailable;
            return true;
        }
        let doc = Document {
            web,
            state: state.clone(),
            signals: self.signals.clone(),
            routes,
            active: active.clone(),
            deadline: Instant::now() + Duration::from_secs(6),
            executor: cx.background_executor().clone(),
            navigation: document,
            url: url.clone(),
            scope: collection_document::Scope::Muse(group),
            root_node:Cell::new(None),
        };
        if matches!(request, Request::Read(_)) {
            self.collections.groups[group.index()].status = Status::Reading;
        }
        self.collections.pending = Some(Pending {
            group,
            epoch,
            document,
            url,
            state,
            active,
            result,
        });
        cx.foreground_executor()
            .spawn(async move {
                let answer = match (request, doc.read().await) {
                    (Request::Read(_), Ok(data)) => Answer::Read(data),
                    (Request::OpenDraft, Ok(Read::SignedOut)) => Answer::SignedOutDraft,
                    (Request::OpenDraft, Ok(_)) => Answer::Thread("/thread/new".into()),
                    (Request::Pick(_, row), Ok(Read::Ready(items, _, _)))
                        if row.epoch == epoch && row.document == document && row.url == doc.url =>
                    {
                        match items.into_iter().find(|(item, _)| *item == row.item) {
                            Some((item, node)) => match (&item.target, group) {
                                (Target::Link(path), GroupKind::Chats) => {
                                    Answer::Thread(path.clone())
                                }
                                (Target::Link(path), _) => {
                                    Answer::Navigate(item.clone(), path.clone())
                                }
                                _ => match doc.activate_preview(node, &item).await {
                                    Ok(true) => Answer::Preview(item),
                                    Ok(false) => Answer::UnconfirmedPreview,
                                    Err(()) => Answer::Stale,
                                },
                            },
                            None => Answer::Stale,
                        }
                    }
                    (_, Ok(Read::SignedOut)) => Answer::Read(Read::SignedOut),
                    _ => Answer::Stale,
                };
                let _ = tx.send(answer);
            })
            .detach();
        true
    }
}

impl OrdinaryStartupView {
    fn show_collection_list(
        &mut self,
        group: GroupKind,
        epoch: u64,
        reviewed: &(u64, String),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section != Section::Personal || self.busy() {
            return;
        }
        let pane = &mut self.personal_browser;
        if pane.collections.epoch != epoch || pane.preparing || pane.creating.is_some()
            || pane.collection_detail(group, cx).as_ref() != Some(reviewed)
        {
            return;
        }
        let path = match group {
            GroupKind::Ideas => "/ideas",
            GroupKind::Goals => "/goals",
            GroupKind::Chats => return,
        };
        let target = format!("{}{path}", collection_document::route_origin(&pane.collection_routes()));
        let Some(tab) = pane.tab(Kind::Destination(group.destination())) else { return };
        let web = tab.view.read(cx).raw().webview();
        pane.collections.hide();
        if unsafe { web.Navigate(&HSTRING::from(target)) }.is_err() {
            pane.message = "The collection could not open.".into();
        } else {
            pane.message.clear();
            pane.collections.groups[group.index()].expanded = true;
            pane.collections.confirming = Some((
                group, None, path.to_owned(), Instant::now() + Duration::from_secs(6),
            ));
            self.watch_personal(w, cx);
        }
        cx.notify();
    }
    fn ensure_muse_filter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.personal_browser.collections.filter.is_none() {
            let input = cx.new(|cx| InputState::new(w, cx).placeholder("Search your Muse"));
            let subscription = cx.subscribe_in(&input, w, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    for group in &mut this.personal_browser.collections.groups {
                        group.limit = 6;
                    }
                    cx.notify();
                }
            });
            self.personal_browser.collections.filter = Some(input);
            self.personal_browser.collections._subscription = Some(subscription);
        }
    }
    pub(super) fn muse_chat_shortcut(&mut self, new_chat: bool, w: &mut Window, cx: &mut Context<Self>) {
        if new_chat {
            // Keep the same signed-in checks and retained /thread/new view as
            // the sidebar button. Only prepare the controls here, so the one
            // navigation request can also initialize a missing Muse root.
            self.ensure_muse_filter(w, cx);
            self.personal_browser.collections.open = true;
            self.personal_browser.collections.groups[0].expanded = true;
            self.request_collection(Request::OpenDraft, w, cx);
            return;
        }
        if !self.personal_browser.collections.open {
            self.toggle_muse_collections(w, cx);
        }
        if let Some(input) = &self.personal_browser.collections.filter {
            input.update(cx, |field, cx| field.focus(w, cx));
            cx.notify();
        }
    }
    fn toggle_muse_collections(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Personal || self.personal_browser.unknown {
            return;
        }
        let open = !self.personal_browser.collections.open;
        if open { self.ensure_muse_filter(w, cx); }
        let collections = &mut self.personal_browser.collections;
        collections.open = open;
        if open {
            collections.groups[0].expanded = true;
            if self.personal_browser.selected.is_none_or(|k| !Collections::is_collection(k)) {
                self.select_personal(PersonalDestination::Bot, w, cx);
            }
            self.personal_browser.collections.refresh();
        } else {
            collections.hide();
            if let Some(input) = &collections.filter {
                input.update(cx, |input, cx| input.set_value("", w, cx));
            }
        }
        cx.notify();
    }
    fn request_collection(&mut self, request: Request, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.section != Section::Personal
            || !self.personal_browser.collections.open
            || self.personal_browser.closing
            || self.personal_browser.preparing
            || self.personal_browser.creating.is_some()
            || !self.personal_browser.visible
            || self.personal_browser.unknown
            || self.personal_browser.tab(Kind::Account).is_some()
            || self.personal_browser.signals.borrow().popup.is_some()
            || self.personal_browser.signals.borrow().invalidate.is_some()
        {
            return;
        }
        let destination = request.group().destination();
        self.select_personal(destination, w, cx);
        let pane = &mut self.personal_browser;
        if pane.selected != Some(Kind::Destination(destination)) {
            return;
        }
        pane.collections.hide();
        pane.message.clear();
        pane.collections.queue.push_back(request);
        self.watch_personal(w, cx);
        cx.notify();
    }
    pub(super) fn collection_panel(&self, busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let pane = &self.personal_browser;
        let mut panel = div()
            .id("ordinary.personal.collections")
            .role(Role::Group)
            .aria_label("Muse collections")
            .flex()
            .flex_col()
            .gap_1();
        let state = &pane.collections;
        let account = pane.tab(Kind::Account).is_some()
            || pane.signals.borrow().popup.is_some()
            || pane.signals.borrow().invalidate.is_some();
        let available = !busy && !account && pane.visible && !pane.closing;
        let toggle = Button::new("ordinary.personal.collections.toggle")
            .label(if state.open {
                "Hide Muse collections"
            } else {
                "Muse collections"
            })
            .on_activate(
                !available,
                cx.listener(|v, _, w, cx| v.toggle_muse_collections(w, cx)),
            );
        if !state.open || account || pane.selected.is_some_and(|k| !Collections::is_collection(k)) {
            return panel.child(toggle);
        }
        let Some(field) = state.filter.as_ref() else { return panel.child(toggle) };
        let query = field.read(cx).value().trim().to_lowercase();
        let locked = !available || state.pending.is_some() || state.confirming.is_some();
        let current_chat = pane.selected.and_then(|k| pane.retained_location(k, cx)).map(|(_, p)| p);
        let mut bar = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(toggle)
            .child(
                div()
                    .id("ordinary.personal.collections.filter")
                    .w(px(220.))
                    .capture_key_down(cx.listener(|view, event: &KeyDownEvent, w, cx| {
                        let m = &event.keystroke.modifiers;
                        if event.keystroke.key == "escape" && !m.control && !m.alt && !m.shift && !m.platform {
                            if let Some(input) = &view.personal_browser.collections.filter {
                                if !input.read(cx).value().is_empty() {
                                    input.update(cx, |field, cx| field.set_value("", w, cx));
                                    w.prevent_default();
                                    cx.stop_propagation();
                                }
                            }
                        }
                    }))
                    .child(Input::new(field).aria_label("Filter Muse sidebar")),
            )
            .child(
                Button::new("ordinary.personal.collections.refresh")
                    .label("Refresh Muse sidebar")
                    .on_activate(
                        locked,
                        cx.listener(|v, _, w, cx| {
                            v.personal_browser.message.clear();
                            v.personal_browser.collections.refresh();
                            v.watch_personal(w, cx);
                            cx.notify();
                        }),
                    ),
            );
        if !query.is_empty() {
            bar = bar.child(
                Button::new("ordinary.personal.collections.clear")
                    .label("Clear Muse filter")
                    .on_activate(
                        false,
                        cx.listener(|v, _, w, cx| {
                            if let Some(input) = &v.personal_browser.collections.filter {
                                input.update(cx, |input, cx| input.set_value("", w, cx));
                            }
                        }),
                    ),
            );
        }
        panel = panel.child(bar);
        let mut lists = div()
            .id("ordinary.personal.collections.rows")
            .max_h(px(208.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        for group in GroupKind::ALL {
            let index = group.index();
            let cached = &state.groups[index];
            let expanded = cached.expanded || !query.is_empty();
            let matches = cached.matching(&query);
            let mut heading = div().flex().flex_wrap().gap_2().child(
                Button::new(("personal.collection.group", index))
                    .label(group.title())
                    .on_activate(
                        !available || !query.is_empty(),
                        cx.listener(move |v, _, w, cx| {
                            let g = &mut v.personal_browser.collections.groups[index];
                            g.expanded = !g.expanded;
                            if g.expanded && matches!(g.status, Status::Idle | Status::Unavailable)
                            {
                                v.request_collection(Request::Read(group), w, cx);
                            }
                            cx.notify();
                        }),
                    ),
            );
            if cached.status == Status::Ready || !cached.rows.is_empty() {
                heading = heading.child(if query.is_empty() {
                    cached.rows.len().to_string()
                } else {
                    format!("{} of {}", matches.len(), cached.rows.len())
                });
            }
            if let Some(reviewed) = pane.collection_detail(group, cx) {
                let epoch = state.epoch;
                heading = heading.child(
                    Button::new(("personal.collection.all", index))
                        .label(format!("All {}", group.title().to_lowercase()))
                        .on_activate(locked, cx.listener(move |v, _, w, cx| {
                            v.show_collection_list(group, epoch, &reviewed, w, cx);
                        })),
                );
            }
            if group == GroupKind::Chats {
                if cached.status == Status::Ready {
                    if let Some(name) = &cached.agent {
                        heading = heading.child(format!("{name} · Personal assistant"));
                    }
                }
                heading = heading
                    .child(
                        Button::new("ordinary.personal.collections.main")
                            .label("Main conversation")
                            .on_activate(
                                !available,
                                cx.listener(|v, _, w, cx| {
                                    v.select_personal(PersonalDestination::Bot, w, cx);
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.personal.collections.new")
                            .label("Create a side chat")
                            .on_activate(
                                locked,
                                cx.listener(|v, _, w, cx| {
                                    v.request_collection(Request::OpenDraft, w, cx)
                                }),
                            ),
                    );
            }
            lists = lists.child(heading);
            if !expanded {
                continue;
            }
            if group == GroupKind::Chats && query.is_empty() {
                // Page navigation can open a draft before the provider adds a
                // title to its collection. Its existing view remains reachable.
                for (i, tab) in pane.tabs.iter().enumerate() {
                    let kind = tab.kind;
                    let Some(location) = pane.retained_location(kind, cx) else { continue };
                    if cached.status == Status::Ready && cached.rows.iter().any(|row| {
                        matches!(&row.item.target, Target::Link(path) if path == &location.1)
                    }) {
                        continue;
                    }
                    let epoch = state.epoch;
                    let label = if location.1 == "/thread/new" {
                        "Side chat draft".to_string()
                    } else {
                        format!("Open side chat {}", i + 1)
                    };
                    let selected = pane.selected == Some(kind);
                    lists = lists.child(Button::new(("personal.collection.open-thread", i))
                        .label(if selected { format!("{label} · Selected") } else { label })
                        .on_activate(!available || selected, cx.listener(move |v, _, w, cx| {
                            let pane = &v.personal_browser;
                            if pane.visible && pane.collections.open && pane.collections.epoch == epoch
                                && pane.retained_location(kind, cx).as_ref() == Some(&location)
                            {
                                v.select_personal_kind(kind, w, cx);
                            }
                        })));
                }
            }
            let limit = cached.limit.max(6);
            let empty = match cached.status {
                Status::Reading => Some("Loading titles…"),
                Status::SignedOut => Some("Sign in to Muse to see these titles."),
                Status::Unavailable if !cached.rows.is_empty() => Some("Couldn’t refresh. Showing previously loaded titles."),
                Status::Unavailable => Some("Couldn’t refresh this collection."),
                Status::Idle => Some("Open the collection to load its titles."),
                Status::Ready if matches.is_empty() => Some(if query.is_empty() {
                    "No titles to show yet."
                } else {
                    "No matching titles."
                }),
                _ => None,
            };
            if let Some(status) = empty {
                lists = lists.child(div().child(status));
            }
            if matches!(cached.status, Status::Unavailable | Status::Idle | Status::SignedOut) {
                lists = lists.child(
                    Button::new(("personal.collection.retry", index))
                        .label(format!("Open {}", group.title()))
                        .on_activate(locked, cx.listener(move |v, _, w, cx| {
                            v.request_collection(Request::Read(group), w, cx);
                        })),
                );
            }
            for (pos, row) in matches.iter().take(limit).enumerate() {
                let row = (*row).clone();
                let selected = if group == GroupKind::Chats {
                    matches!(&row.item.target,Target::Link(path) if current_chat.as_ref()==Some(path))
                } else {
                    pane.selected == Some(Kind::Destination(group.destination()))
                        && cached.selected.as_ref() == Some(&row.item)
                };
                let label = if selected {
                    format!("{} · Selected", row.item.title)
                } else {
                    row.item.title.clone()
                };
                lists = lists.child(
                    Button::new(("personal.collection.item", index * 100 + pos))
                        .label(label)
                        .on_activate(
                            locked || (selected && matches!(row.item.target, Target::Link(_)))
                                || cached.status != Status::Ready,
                            cx.listener(move |v, _, w, cx| {
                                v.request_collection(Request::Pick(group, row.clone()), w, cx);
                            }),
                        ),
                );
            }
            if matches.len() > limit {
                lists = lists.child(
                    Button::new(("personal.collection.more", index))
                        .label(format!("Show more {}", group.title()))
                        .on_activate(
                            false,
                            cx.listener(move |v, _, _, cx| {
                                v.personal_browser.collections.groups[index].limit = limit + 6;
                                cx.notify();
                            }),
                        ),
                );
            }
            if limit > 6 {
                lists = lists.child(
                    Button::new(("personal.collection.fewer", index))
                        .label(format!("Show fewer {}", group.title()))
                        .on_activate(
                            false,
                            cx.listener(move |v, _, _, cx| {
                                v.personal_browser.collections.groups[index].limit = 6;
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        panel.child(lists)
    }
}
