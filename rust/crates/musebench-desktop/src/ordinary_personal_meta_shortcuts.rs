// Each shortcut has a dedicated retained document. Never borrow the user's
// search field for the history reader or inspect a draft to decide where to go.
impl MetaTool {
    fn matches_path(self, path: &str) -> bool {
        match self {
            Self::NewChat => path == "/",
            Self::Media => matches!(path, "/create" | "/create/"),
            Self::Artifacts => matches!(path, "/artifacts" | "/artifacts/"),
            Self::Vibes => matches!(path, "/vibes" | "/vibes/"),
            Self::Search | Self::General => false,
        }
    }
}

impl Document {
    async fn meta_shortcut_owner(&self) -> Result<String, ()> {
        // The sidebar can hydrate after NavigationCompleted. Only wait for
        // the account control to appear, never retry a rejected owner check.
        let root = self.root().await?;
        for _ in 0..24 {
            let menus = self.nodes(
                root,
                "nav[data-slot='sidebar'][aria-label='Sidebar'] [data-testid='user-menu-button'][data-slot='dropdown-menu-trigger'] > span:only-of-type",
            ).await?;
            if !menus.is_empty() {
                return self.meta_owner().await;
            }
            self.executor.timer(Duration::from_millis(80)).await;
        }
        Err(())
    }

    async fn meta_search_visible(&self, root: u64) -> Result<bool, ()> {
        let fields = self.nodes(
            root,
            "[role='dialog'] input[placeholder='Search chats']:not(:disabled):not([aria-disabled=true])",
        ).await?;
        match fields.as_slice() {
            [] => Ok(false),
            [field] => Ok(self.visible(*field).await),
            _ => Err(()),
        }
    }

    pub(super) async fn meta_navigation_control(&self, tool: MetaTool) -> Result<u64, ()> {
        let root = self.root().await?;
        let navs = self.nodes(
            root,
            "nav[data-slot='sidebar'][aria-label='Sidebar']:has([data-testid='new-chat-button'])",
        ).await?;
        let [nav] = navs.as_slice() else { return Err(()) };
        let (origin, _) = meta_location(&self.routes, &self.url).ok_or(())?;
        let mut found = None;
        let controls = match tool {
            MetaTool::NewChat => "a[data-testid='new-chat-button'],[data-testid='new-chat-button'] a[href],a[href]:has([data-testid='new-chat-button'])",
            MetaTool::Search => "button,a:not([href]),a[href=''],a[href='#']",
            MetaTool::Media => "a[href$='/create'],a[href$='/create/']",
            MetaTool::Artifacts => "a[href$='/artifacts'],a[href$='/artifacts/']",
            MetaTool::Vibes => "a[href$='/vibes'],a[href$='/vibes/']",
            MetaTool::General => return Err(()),
        };
        let selector = format!(":is({controls}):not(:disabled):not([aria-disabled=true]):not([hidden]):not(form *)");
        let nodes = self.bounded_nodes(*nav, &selector, 65).await?;
        if nodes.len() > 64 {
            return Err(());
        }
        for node in nodes {
            let attrs = self.attributes(node).await?;
            if attrs.contains_key("download")
                || attrs.contains_key("disabled")
                || attrs.contains_key("formaction")
                || attrs.get("target").is_some_and(|target| target != "_self")
            {
                continue;
            }
            let href = attrs.get("href").map(String::as_str);
            let matches = if tool == MetaTool::Search {
                // A search command is a local dialog trigger. Do not dispatch
                // a navigation based on a matching accessible name alone.
                if href.is_some_and(|href| !matches!(href, "" | "#")) {
                    continue;
                }
                let name = self.name(node).await?.replace([' ', '+'], "").to_ascii_lowercase();
                matches!(name.as_str(), "search" | "searchctrlk" | "search⌘k"
                    | "searchchats" | "searchchatsctrlk" | "searchchats⌘k")
            } else {
                href.is_some_and(|link| tool.matches_path(link.strip_prefix(origin).unwrap_or(link)))
            };
            if matches && self.visible(node).await {
                if found.is_some() {
                    return Err(());
                }
                found = Some(node);
            }
        }
        found.ok_or(())
    }

    async fn confirm_meta_shortcut(&self, tool: MetaTool) -> Result<bool, ()> {
        let (_, path) = meta_location(&self.routes, &self.url).ok_or(())?;
        let root = self.root().await?;
        if tool == MetaTool::Search {
            return self.meta_search_visible(root).await;
        }
        if !tool.matches_path(path) {
            return Ok(false);
        }
        for overlay in self.nodes(root, "[role='dialog'],[role='menu']").await? {
            if self.visible(overlay).await {
                return Ok(false);
            }
        }
        if tool == MetaTool::NewChat {
            for _ in 0..20 {
                let fields = self.nodes(root, "[data-testid='composer-input']").await?;
                if let [composer] = fields.as_slice() {
                    return Ok(self.visible(*composer).await);
                }
                if !fields.is_empty() {
                    return Err(());
                }
                self.executor.timer(Duration::from_millis(75)).await;
            }
            return Ok(false);
        }
        self.current()?;
        Ok(true)
    }

    async fn open_meta_shortcut(&self, tool: MetaTool, owner: String) -> Result<Output, ()> {
        if tool == MetaTool::General {
            self.open_settings_section(&owner, super::apps_document::SettingsSection::General).await?;
            return Ok(Output::ShortcutOpened);
        }
        if self.confirm_meta_shortcut(tool).await? {
            if self.meta_owner().await? != owner {
                return Err(());
            }
            return Ok(Output::ShortcutOpened);
        }
        let root = self.root().await?;
        for overlay in self.nodes(root, "[role='dialog'],[role='menu']").await? {
            if self.visible(overlay).await {
                return Err(());
            }
        }
        // A chat with an unrecognized composer may already hold a draft.
        // Never click the new-chat control on top of it.
        let (_, path) = meta_location(&self.routes, &self.url).ok_or(())?;
        if tool == MetaTool::NewChat && !conversation(path) {
            return Err(());
        }
        let node = self.meta_navigation_control(tool).await?;
        if self.meta_navigation_control(tool).await? != node || self.meta_owner().await? != owner {
            return Err(());
        }
        if tool == MetaTool::Search {
            self.activate_title(node).await?;
            for _ in 0..24 {
                if self.meta_search_visible(root).await? {
                    if self.meta_owner().await? != owner {
                        return Err(());
                    }
                    return Ok(Output::ShortcutOpened);
                }
                self.executor.timer(Duration::from_millis(80)).await;
            }
            return Err(());
        }

        // Mouse release may retire this document. The caller must re-observe
        // the same tab, exact origin, route and account before confirming.
        let _ = self.activate_title(node).await;
        Ok(Output::Route(tool, owner))
    }
}
