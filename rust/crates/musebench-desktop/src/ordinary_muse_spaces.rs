const MUSE_SPACES: Kind = Kind::Tool(tool_navigation::Tool::Spaces);

fn space_ready(state: &TabState) -> bool {
    state.visible
        && state.committed_site
        && !state.closed
        && !state.failed
        && !state.loading
        && !state.auth
        && !state.expired
        && state.origin == "https://muse.ai"
}

// An invite may grant access. Never echo, log or save it in the native workspace.
fn space_link(input: &str) -> Option<&str> {
    let link = input.trim();
    if link.len() > 2048 {
        return None;
    }
    let path = link.strip_prefix("https://muse.ai/")?;
    let valid = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    };
    let parts: Vec<_> = path.strip_suffix('/').unwrap_or(path).split('/').collect();
    match parts.as_slice() {
        ["s", slug] | ["library", "artifacts", slug] if valid(slug) => Some(link),
        ["s", slug, token] if valid(slug) && valid(token) => Some(link),
        _ => None,
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn muse_spaces_active(&self) -> bool {
        self.section == Section::Personal && self.personal_browser.selected == Some(MUSE_SPACES)
    }

    pub(in crate::ordinary_startup_view) fn open_muse_spaces(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.personal_switch_blocked() || !self.navigate_local_section(Section::Personal, w, cx)
        {
            return;
        }
        self.account_open = false;
        self.open_personal_tool(
            "spaces",
            Rc::new(std::cell::Cell::new(true)),
            Instant::now() + Duration::from_secs(12),
            w,
            cx,
        );
    }

    fn paste_space_link(
        &mut self,
        document: &Rc<RefCell<TabState>>,
        epoch: u64,
        history: u64,
        cx: &mut Context<Self>,
    ) {
        if !self.muse_spaces_active() || self.busy() || self.personal_switch_blocked() {
            return;
        }
        let pane = &mut self.personal_browser;
        if !pane.visible
            || pane.unknown
            || pane.closing
            || pane.tab(Kind::Account).is_some()
            || pane.signals.borrow().invalidate.is_some()
            || pane.signals.borrow().popup.is_some()
            || !pane.same_personal_profile(&self.saved.profile)
        {
            return;
        }
        let Some(tab) = pane.tab(MUSE_SPACES) else {
            return;
        };
        if !personal_document_current(document, &tab.state, epoch, history)
            || !space_ready(&tab.state.borrow())
        {
            return;
        }
        let web = tab.view.read(cx).raw().webview();
        let Ok(url) = collection_document::source_url(&web) else {
            return;
        };
        if musebench_core::personal_browser::display_origin(&url).as_deref()
            != Some("https://muse.ai")
        {
            return;
        }
        let clipboard = cx.read_from_clipboard().and_then(|c| c.text());
        let Some(link) = clipboard.as_deref().and_then(space_link) else {
            pane.message = "Copy a Muse space link first.".into();
            cx.notify();
            return;
        };
        if let Some(service) = pane.service.take() {
            service.cancel();
        }
        pane.cancel_muse_settings();
        pane.timeline = None;
        pane.meta.reset();
        pane.collections.select_destination(MUSE_SPACES);
        pane.message = if unsafe { web.Navigate(&HSTRING::from(link)) }.is_err() {
            "Couldn’t open this space.".into()
        } else {
            String::new()
        };
        cx.notify();
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn muse_spaces_links_stay_in_muse() {
    for path in [
        "s/my-board",
        "s/my-board/Token_123/",
        "library/artifacts/project",
    ] {
        let url = format!("https://muse.ai/{path}");
        assert_eq!(space_link(&url), Some(url.as_str()));
        assert!(musebench_core::personal_browser::allowed_navigation(
            &url, false
        ));
    }
    for url in [
        "https://muse.ai.evil/s/foo",
        "https://muse.ai@evil/s/foo",
        "https://muse.ai/s/../x",
        "https://muse.ai/s/x?a=1",
        "https://muse.ai/s/a%2Fb",
        "https://muse.ai/s/",
        "https://muse.ai/login",
        "http://muse.ai/s/a",
        "https://muse.ai/s/a/b/c",
    ] {
        assert!(space_link(url).is_none());
    }
}
