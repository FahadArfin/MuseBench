#[derive(Default)]
pub(super) struct FixtureJourney {
    stage: u8,
    thread: Option<Kind>,
    install: Option<mpsc::Receiver<bool>>,
}
impl FixtureJourney {
    fn fixture_effect(
        &mut self,
        pane: &Pane,
        cx: &App,
        kind: Kind,
        script: &'static str,
    ) -> Result<(), String> {
        let tab = pane.tab(kind).ok_or("Missing test-owned fixture tab")?;
        let url =
            source_url(&tab.view.read(cx).raw().webview()).map_err(|_| "Missing local URL")?;
        let Routes::Fixture { origin } = pane.collection_routes() else {
            return Err("Disposable routes required".into());
        };
        if !security::fixture_url(&origin, &url) {
            return Err("Expected bound loopback collection".into());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        tab.view
            .read(cx)
            .raw()
            .evaluate_script_with_callback(script, move |value| {
                let _ = tx.send(value == "true");
            })
            .map_err(|_| "Fixture effect unavailable")?;
        self.install = Some(rx);
        Ok(())
    }
    pub(super) fn advance(
        &mut self,
        v: &mut OrdinaryStartupView,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<bool, String> {
        let bot = Kind::Destination(PersonalDestination::Bot);
        if let Some(install) = &self.install {
            match install.try_recv() {
                Ok(true) => self.install = None,
                Err(mpsc::TryRecvError::Empty) => return Ok(false),
                _ => return Err("Fixture effect failed".into()),
            }
        }
        if v.section != Section::Personal {
            v.navigate_local_section(Section::Personal, w, cx);
            return Ok(false);
        }
        let pane = &mut v.personal_browser;
        if pane.preparing
            || pane.creating.is_some()
            || pane.collections.pending.is_some()
            || !pane.collections.queue.is_empty()
        {
            return Ok(false);
        }
        let rows = |v: &Collections, g: GroupKind| {
            v.groups[g.index()]
                .rows
                .iter()
                .map(|r| r.item.title.clone())
                .collect::<Vec<_>>()
        };
        match self.stage {
            0 => {
                v.toggle_muse_collections(w, cx);
            }
            1 => {
                for (g, want) in [
                    (GroupKind::Chats, vec!["Résumé Ω", "Disappearing"]),
                    (GroupKind::Ideas, vec!["Ideas fixture"]),
                    (GroupKind::Goals, vec!["Goals fixture"]),
                ] {
                    let actual = rows(&pane.collections, g);
                    if actual != want {
                        return Err(format!(
                            "{} collection did not match original: {actual:?}",
                            g.title()
                        ));
                    }
                }
                let field = pane.collections.filter.as_ref().unwrap();
                field.update(cx, |f, cx| f.set_value("résumé", w, cx));
                let filter = field.read(cx).value();
                if pane.collections.groups[0].matching(&filter).len() != 1
                    || !pane.collections.groups[1].matching(&filter).is_empty()
                {
                    return Err("Case-insensitive sidebar filter differs".into());
                }
                let row = pane.collections.groups[0].rows[0].clone();
                v.request_collection(Request::Pick(GroupKind::Chats, row), w, cx);
            }
            2 | 3 => {
                let kind = pane.selected.ok_or("No selected chat")?;
                let Some(tab) = pane.tab(kind) else {
                    return Ok(false);
                };
                if !matches!(kind, Kind::Thread(_))
                    || tab.state.borrow().loading
                    || !tab.state.borrow().committed_site
                {
                    return Ok(false);
                }
                let url = source_url(&tab.view.read(cx).raw().webview())
                    .map_err(|_| "Failed to observe side chat")?;
                let expected = if self.stage == 2 {
                    "/thread/first"
                } else {
                    "/thread/new"
                };
                if source_path(&pane.collection_routes(), &url) != Some(expected) {
                    return Err("Wrong selected side chat".into());
                }
                if self.stage == 2 {
                    self.thread = Some(kind);
                    v.request_collection(Request::OpenDraft, w, cx);
                } else {
                    if self.thread == Some(kind) {
                        return Err("New side chat replaced the first tab".into());
                    }
                    let row = pane.collections.groups[0].rows[0].clone();
                    v.request_collection(Request::Pick(GroupKind::Chats, row), w, cx);
                }
            }
            4 => {
                if pane.selected != self.thread {
                    return Err("Saved side chat was recreated".into());
                }
                self.fixture_effect(
                    pane,
                    cx,
                    bot,
                    "(()=>{document.getElementById('stale').remove();return true})()",
                )?;
            }
            5 => {
                let row = pane.collections.groups[0].rows[1].clone();
                v.request_collection(Request::Pick(GroupKind::Chats, row), w, cx);
            }
            6 => {
                if pane.collections.groups[0].status != Status::Unavailable {
                    return Err("A stale selection was accepted".into());
                }
                pane.collections.refresh();
            }
            7 => {
                if rows(&pane.collections, GroupKind::Chats) != ["Résumé Ω"] {
                    return Err("Refresh failed to remove stale title".into());
                }
                let row = pane.collections.groups[1].rows[0].clone();
                v.request_collection(Request::Pick(GroupKind::Ideas, row), w, cx);
            }
            8 => {
                if pane.collections.groups[GroupKind::Ideas.index()]
                    .selected
                    .as_ref()
                    .map(|i| i.title.as_str())
                    != Some("Ideas fixture")
                {
                    return Err("Idea preview was not selected".into());
                }
                self.fixture_effect(
                    pane,
                    cx,
                    Kind::Destination(PersonalDestination::Ideas),
                    "(()=>{document.getElementById('dialog').hidden=true;return true})()",
                )?;
            }
            9 => {
                v.request_collection(Request::Read(GroupKind::Ideas), w, cx);
            }
            10 => {
                if pane.collections.groups[GroupKind::Ideas.index()]
                    .selected
                    .is_some()
                {
                    return Err("Closed idea preview kept a selected title".into());
                }
                self.fixture_effect(pane,cx,bot,"(()=>{document.body.replaceChildren(Object.assign(document.createElement('button'),{textContent:'Sign in'}));return true})()")?;
            }
            11 => {
                v.request_collection(Request::Read(GroupKind::Chats), w, cx);
            }
            _ => {
                if !pane
                    .collections
                    .groups
                    .iter()
                    .all(|g| g.rows.is_empty() && g.status == Status::SignedOut)
                {
                    return Err("Sign out kept a prior title".into());
                }
                return Ok(v.allow_native_close(w, cx));
            }
        }
        self.stage += 1;
        Ok(false)
    }
}
