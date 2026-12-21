// Restrict navigation to the dock, its Settings menu item and one named
// settings tab. Never inspect the contents of a connector or pairing panel.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Waiting,
    More(u64),
    Settings(u64, u64),
    Tab(u64, u64),
    Selected(u64, u64),
}

impl Document {
    pub(super) async fn muse_shown(&self, node: u64) -> Result<bool, ()> {
        if !self.visible(node).await { return Ok(false); }
        let report = self.call("CSS.getComputedStyleForNode", json!({"nodeId":node})).await?;
        let entries = report["computedStyle"].as_array().ok_or(())?;
        let get = |name: &str| entries.iter().find(|entry| entry["name"] == name)
            .and_then(|entry| entry["value"].as_str()).ok_or(());
        Ok(get("display")? != "none" && get("visibility")? == "visible"
            && get("pointer-events")? != "none"
            && matches!(get("opacity")?.parse::<f64>(), Ok(value) if (0.1..=1.).contains(&value)))
    }

    async fn muse_overlay(&self, root: u64, selector: &str) -> Result<Option<u64>, ()> {
        let nodes = self.bounded_nodes(root, selector, 9).await?;
        if nodes.len() > 8 { return Err(()); }
        let mut visible = None;
        for node in nodes {
            if self.muse_shown(node).await? && visible.replace(node).is_some() { return Err(()); }
        }
        Ok(visible)
    }

    async fn muse_label(
        &self, root: u64, selector: &str, label: &str, shortcut: bool,
    ) -> Result<Option<u64>, ()> {
        let nodes = self.bounded_nodes(root, selector, 33).await?;
        if nodes.len() > 32 { return Err(()); }
        let matches = |text: &str| {
            text.trim() == label || shortcut && label == "Settings" &&
                matches!(text.replace([' ', '+'], "").as_str(), "SettingsCtrl," | "Settings⌘,")
        };
        let mut result = None;
        for node in nodes {
            if !matches(&self.name(node).await?) || !self.muse_shown(node).await? { continue; }
            if !self.nodes(node, "input,select,textarea,iframe,frame,[contenteditable]").await?.is_empty() {
                return Err(());
            }
            if !matches(&self.scoped_text(node).await?.concat()) || result.replace(node).is_some() {
                return Err(());
            }
        }
        Ok(result)
    }

    async fn muse_settings_step(
        &self, root: u64, dock: u64, destination: Destination, opened_menu: bool,
    ) -> Result<Step, ()> {
        if self.nodes(root, "[data-hatch-dock]").await? != [dock]
            || !self.nodes(root, "iframe,frame,input[type=password i],form[action*=login i],[role=alertdialog]").await?.is_empty()
        {
            return Err(());
        }
        let dialog = self.muse_overlay(root, "[role=dialog]:not([hidden])").await?;
        let menu = self.muse_overlay(root, "[role=menu]:not([hidden])").await?;
        if let Some(dialog) = dialog {
            if menu.is_some() { return Ok(Step::Waiting); }
            if self.muse_label(dialog, "h1,h2,[role=heading]", "Settings", false).await?.is_none() {
                return Ok(Step::Waiting);
            }
            // Only inspect the tab strip. A plain button must be a sibling
            // of the active navigation button, never a control in a card.
            let tabs = concat!(
                "button[role=tab],button[data-active],button[aria-selected],",
                ":is(nav,[role=tablist],*:has(> button:is([data-active=true],",
                "[data-state=active],[aria-selected=true]))) > button"
            );
            let Some(node) = self.muse_label(dialog, tabs, destination.tab(), false).await? else {
                return Ok(Step::Waiting);
            };
            let attrs = self.attributes(node).await?;
            let active = attrs.get("aria-selected").is_some_and(|v| v == "true")
                || attrs.get("data-active").is_some_and(|v| v == "true")
                || attrs.get("data-state").is_some_and(|v| v == "active");
            return Ok(if active { Step::Selected(dialog, node) } else { Step::Tab(dialog, node) });
        }
        let more = self.nodes(dock, "[data-testid='hatch-dock-more']").await?;
        let [trigger] = more.as_slice() else {
            return if more.is_empty() { Ok(Step::Waiting) } else { Err(()) };
        };
        let attrs = self.attributes(*trigger).await?;
        let expanded = attrs.get("aria-expanded").is_some_and(|s| s == "true");
        if let Some(menu) = menu {
            let menu_attrs = self.attributes(menu).await?;
            if let Some(id) = attrs.get("aria-controls") {
                if id.is_empty() || menu_attrs.get("id") != Some(id) { return Err(()); }
            } else if !opened_menu {
                return Err(());
            }
            if !expanded && !opened_menu { return Err(()); }
            let Some(node) = self.muse_label(menu, "[role=menuitem]", "Settings", true).await? else {
                return Ok(Step::Waiting);
            };
            return Ok(Step::Settings(menu, node));
        }
        if expanded || !self.muse_shown(*trigger).await? { return Ok(Step::Waiting); }
        Ok(Step::More(*trigger))
    }

    async fn muse_settings_point(&self, root: u64, node: u64) -> Result<(i32, i32), ()> {
        let exclude = concat!(
            "form,form *,a[href],a[href] *,[form],[formaction],[download],[target],",
            "input,textarea,select,[contenteditable],[contenteditable] *,[type=submit i],[type=reset i],",
            "[disabled],:disabled,[aria-disabled=true i],[hidden],[inert],[inert] *,",
            "[aria-hidden=true i],[aria-hidden=true i] *"
        );
        let eligible = format!(":is([data-testid='hatch-dock-more'],[role=menuitem],button):not({exclude})");
        if !self.bounded_nodes(root, &eligible, 4096).await?.contains(&node)
            || !self.nodes(node, "a[href],button,input,textarea,select,[contenteditable],[role=button],[role=switch]").await?.is_empty()
        {
            return Err(());
        }
        let attrs = self.attributes(node).await?;
        if ["disabled", "href", "form", "formaction", "target", "download", "hidden", "inert"]
            .iter().any(|key| attrs.contains_key(*key))
            || attrs.get("aria-disabled").is_some_and(|s| s.eq_ignore_ascii_case("true"))
            || !self.muse_shown(node).await?
        {
            return Err(());
        }
        let model = self.call("DOM.getBoxModel", json!({"nodeId":node})).await?;
        let border = model["model"]["border"].as_array().filter(|q| q.len() == 8).ok_or(())?;
        let mut points = [0.; 8];
        for (p, n) in points.iter_mut().zip(border) {
            *p = n.as_f64().filter(|v| v.is_finite() && v.abs() < 1_000_000.).ok_or(())?;
        }
        let x = ((points[0] + points[4]) / 2.).round() as i32;
        let y = ((points[1] + points[5]) / 2.).round() as i32;
        if x < 0 || y < 0 { return Err(()); }
        let hit = self.call("DOM.getNodeForLocation", json!({
            "x":x,"y":y,"includeUserAgentShadowDOM":false
        })).await?;
        let actual = if let Some(id) = hit["nodeId"].as_u64().filter(|id| *id > 0) {
            id
        } else {
            let backend = hit["backendNodeId"].as_u64().filter(|id| *id > 0).ok_or(())?;
            self.call("DOM.pushNodesByBackendIdsToFrontend", json!({"backendNodeIds":[backend]}))
                .await?["nodeIds"][0].as_u64().filter(|id| *id > 0).ok_or(())?
        };
        if actual != node && !self.nodes(node, "*").await?.contains(&actual) { return Err(()); }
        Ok((x, y))
    }

    async fn muse_settings_control(
        &self, root: u64, dock: u64, destination: Destination, expected: Step, node: u64,
    ) -> Result<(), ()> {
        let before = self.attributes(node).await?;
        let check_label = !matches!(expected, Step::More(_));
        let text = if check_label { self.scoped_text(node).await? } else { Vec::new() };
        if self.muse_settings_step(root, dock, destination, true).await? != expected {
            return Err(());
        }
        let (x, y) = self.muse_settings_point(root, node).await?;
        if self.attributes(node).await? != before || check_label && self.scoped_text(node).await? != text {
            return Err(());
        }
        let pressed = self.call("Input.dispatchMouseEvent", json!({
            "type":"mousePressed","x":x,"y":y,"button":"left","buttons":1,"clickCount":1
        })).await;
        // The official menu can open on pointer-down, before release. If
        // hydration moved or replaced it, release away from all controls.
        let same = pressed.is_ok()
            && self.attributes(node).await.is_ok_and(|attrs| attrs == before)
            && (!check_label || self.scoped_text(node).await.is_ok_and(|now| now == text))
            && self.muse_settings_point(root, node).await == Ok((x, y));
        let (x, y, clicks) = if same { (x, y, 1) } else { (-1, -1, 0) };
        self.call("Input.dispatchMouseEvent", json!({
            "type":"mouseReleased","x":x,"y":y,"button":"left","buttons":0,"clickCount":clicks
        })).await?;
        pressed.map(|_| ())
    }

    async fn muse_settings(&self, destination: Destination) -> Result<(), ()> {
        if !matches!(&self.scope, Scope::MuseSettings(_)) { return Err(()); }
        let root = self.root().await?;
        self.call("CSS.enable", json!({})).await?;
        let dock = loop {
            let docks = self.nodes(root, "[data-hatch-dock]").await?;
            match docks.as_slice() {
                [dock] => break *dock,
                [] => self.executor.timer(Duration::from_millis(80)).await,
                _ => return Err(()),
            }
        };
        let mut previous = Step::Waiting;
        let mut attempted = [false; 3];
        loop {
            self.current()?;
            let step = self.muse_settings_step(root, dock, destination, attempted[0]).await?;
            // Hydration may replace the menu. Require stable identity, never
            // replay an ambiguous gesture or treat a click as confirmation.
            if step == previous {
                let next = match step {
                    Step::Selected(..) => return self.current(),
                    Step::More(node) if !attempted.iter().any(|sent| *sent) => Some((0, node)),
                    Step::Settings(_, node) if !attempted[1] && !attempted[2] => Some((1, node)),
                    Step::Tab(_, node) if !attempted[2] => Some((2, node)),
                    _ => None,
                };
                if let Some((phase, node)) = next {
                    attempted[phase] = true;
                    self.muse_settings_control(root, dock, destination, step, node).await?;
                }
            }
            previous = step;
            self.executor.timer(Duration::from_millis(80)).await;
        }
    }
}
