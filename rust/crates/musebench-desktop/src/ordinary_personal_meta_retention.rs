// Retention is per live WebView. No drafts, credentials, titles or page
// contents are copied out of it, and no tab metadata is persisted.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct RetainedChat {
    slot: u64,
    owner: String,
    id: String,
    navigation: u64,
    history: u64,
    url: String,
}

impl RetainedChat {
    fn matches(&self, tab: &Tab, archived: bool, cx: &App) -> bool {
        let s = tab.state.borrow();
        let kind = if archived { Kind::MetaRetained(self.slot) } else { Kind::MetaHistory };
        tab.kind == kind && tab.meta_chat.as_ref() == Some(self)
            && s.retained_meta == archived.then_some(self.slot) && !(archived && s.visible)
            && !s.closed && !s.loading && !s.auth && !s.expired && !s.failed && s.committed_site
            && s.navigation == self.navigation && s.history_epoch == self.history
            && source_url(&tab.view.read(cx).raw().webview()).as_ref() == Ok(&self.url)
    }
}

impl Pane {
    fn remember_meta_chat(&mut self, owner: &str, row: &Chat, url: &str) {
        let Some(slot) = self.next_meta_chat.checked_add(1) else { return };
        let Some(tab) = self.tabs.iter_mut().find(|t| t.kind == Kind::MetaHistory) else { return };
        let s = tab.state.borrow();
        if s.closed || !s.visible || s.auth || s.failed || s.expired || s.loading { return; }
        self.next_meta_chat = slot;
        tab.meta_chat = Some(RetainedChat {
            slot, owner: owner.into(), id: row.id.clone(),
            navigation: s.navigation, history: s.history_epoch, url: url.into(),
        });
    }

    fn park_meta_chat(&mut self, request: &Action, cx: &App) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.kind == Kind::MetaHistory) else { return true };
        let Some(chat) = &tab.meta_chat else { return true };
        if !chat.matches(tab, false, cx) {
            // A provider-side navigation has already replaced this document.
            // Do not present it later as the originally reviewed chat.
            tab.meta_chat = None;
            return true;
        }
        if self.selected == Some(Kind::MetaHistory)
            && self.meta.owner.as_ref() == Some(&chat.owner)
            && matches!(request, Action::Open(row) if row.id == chat.id)
        {
            return false;
        }
        tab.kind = Kind::MetaRetained(chat.slot);
        tab.state.borrow_mut().retained_meta = Some(chat.slot);
        self.meta.selected = None;
        self.meta.selected_location = None;
        self.timeline = None;
        // select_personal_kind will create a separate Recents document.
        self.place(cx);
        !self.unknown
    }

    fn retained_meta_request(&self, request: Action, active: &Document, cx: &App) -> Action {
        let Action::Open(row) = &request else { return request };
        let Some(owner) = &self.meta.owner else { return request };
        let candidate = self.tabs.iter().rev().find_map(|tab| {
            let chat = tab.meta_chat.as_ref()?;
            (&chat.owner == owner && row.id == chat.id && chat.matches(tab, true, cx))
                .then_some((tab, chat))
        });
        let Some((tab, chat)) = candidate else { return request };
        let hidden = Document {
            web: tab.view.read(cx).raw().webview(), state: tab.state.clone(),
            signals: active.signals.clone(), routes: active.routes.clone(),
            active: active.active.clone(), deadline: active.deadline,
            executor: active.executor.clone(), navigation: chat.navigation, url: chat.url.clone(),
            scope: Scope::RetainedMeta { slot: chat.slot, history: chat.history },
            root_node: Cell::new(None),
        };
        Action::Resume(row.clone(), chat.clone(), Rc::new(hidden))
    }

    fn resume_meta_chat(&mut self, chat: RetainedChat, cx: &App) -> bool {
        let archived = Kind::MetaRetained(chat.slot);
        if self.selected != Some(Kind::MetaHistory) || self.meta.owner.as_ref() != Some(&chat.owner)
            || !self.tab(archived).is_some_and(|t| chat.matches(t, true, cx))
            || self.tab(Kind::Account).is_some() || self.signals.borrow().invalidate.is_some()
            || self.signals.borrow().popup.is_some()
        {
            return false;
        }
        // This is the temporary history reader. The main Meta chat,
        // separate search shortcut and every other retained chat stay live.
        if !self.close_kind(Kind::MetaHistory, cx) { return false; }
        let Some(tab) = self.tabs.iter_mut().find(|t| t.kind == archived) else { return false };
        if !chat.matches(tab, true, cx) { return false; }
        tab.kind = Kind::MetaHistory;
        tab.state.borrow_mut().retained_meta = None;
        self.timeline = None;
        self.meta.selected = Some(chat.id);
        self.meta.selected_location = Some((chat.navigation, chat.url));
        self.meta.message.clear();
        self.place(cx);
        !self.unknown
    }

    fn retire_other_meta_chats(&mut self, owner: &str, cx: &App) {
        let old: Vec<_> = self.tabs.iter()
            .filter(|t| matches!(t.kind, Kind::MetaRetained(_))
                && t.meta_chat.as_ref().is_some_and(|r| r.owner != owner || !r.matches(t, true, cx)))
            .map(|t| t.kind).collect();
        for kind in old { self.close_kind(kind, cx); }
    }
}
