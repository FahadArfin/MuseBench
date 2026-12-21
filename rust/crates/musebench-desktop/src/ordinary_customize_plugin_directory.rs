// Directory filters affect presentation only. The CLI comparison, permission
// rows and inventory review always retain every package and decision.
impl Controls<'_> {
    fn package_offset(&self, count: usize) -> usize {
        self.pane.inventory_offset.min(count.saturating_sub(1) / PAGE * PAGE)
    }

    fn installed(
        &self, view: &OrdinaryStartupView, owner: &SavedCustomize,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        use gpui_kit::component::Selectable;

        let mut panel = div().flex().flex_col().gap_2().min_w_0();
        let Some(rows) = &owner.plugins else {
            return panel.child("The installed plugin inventory could not be verified.");
        };
        if rows.is_empty() { return panel.child("No installed plugin records."); }
        let review = self.pane.review.as_ref();
        let query = self.pane.search.as_ref().map(|s|
            s.input.read(cx).value().trim().to_lowercase()).unwrap_or_default();
        let mut matched = Vec::new();
        let mut attention = 0;
        let mut enabled = 0;
        let mut incomplete = false;
        let mut access = std::collections::BTreeMap::<&str, (usize, usize)>::new();
        let mut orphans = 0;
        if let Some(state) = review {
            for item in &state.rows {
                let (grants, unresolved) = access.entry(&item.plugin_id).or_default();
                if item.grant_matches { *grants += 1; }
                if item.enabled != item.grant_matches || item.grant_present != item.grant_matches
                    || !item.plugin_enabled && (item.enabled || item.grant_present)
                { *unresolved += 1; }
                if !item.installed && (item.enabled || item.grant_present) { orphans += 1; }
            }
        }
        for (index, row) in rows.iter().enumerate() {
            if row.enabled { enabled += 1; }
            let details = review.and_then(|r| r.package_summary(&row.id, row.enabled));
            if details.as_ref().is_some_and(|d| d.contents.is_none()) { incomplete = true; }
            let active = review.and_then(|r| r.cli_active(&row.id));
            let (grants, unresolved) = access.get(row.id.as_str()).copied().unwrap_or_default();
            let warning = if review.is_none() {
                Some("Saved access decisions could not be checked.")
            } else if details.as_ref().is_none_or(|d| !d.record_matches) {
                Some("Installed records disagree. Close and refresh this inspection.")
            } else if !row.manifest || details.as_ref().is_some_and(|d| !d.manifest_present) {
                Some("Could not locate the expected package manifest.")
            } else if unresolved != 0 {
                Some("Check the saved decisions and grants for this plugin.")
            } else if row.enabled && review.is_some_and(|r| !r.inventory_approved()) {
                Some("The installed inventory needs review.")
            } else if row.enabled && active == Some(false) {
                Some("Enabled in the inventory but inactive at the last Muse CLI comparison.")
            } else { None };
            if warning.is_some() { attention += 1; }
            let include = match self.pane.filter {
                Filter::All => true,
                Filter::Enabled => row.enabled,
                Filter::Disabled => !row.enabled,
                Filter::Attention => warning.is_some(),
            };
            if !include { continue; }
            let contains = |s: &str| s.to_lowercase().contains(&query);
            let cli = review.map(|r| r.cli_contents(&row.id)).unwrap_or_default();
            let local = details.as_ref().and_then(|d| d.contents).unwrap_or_default();
            let matched_contents = !query.is_empty() && cli.iter().chain(local)
                .any(|line| line.contains(" · ") && contains(line));
            if !query.is_empty() && !contains(&row.id)
                && !matched_contents
                && !row.capabilities.iter().any(|(name, _)| contains(name))
                && !details.as_ref().is_some_and(|d|
                    [d.title, d.version, d.description, Some(d.family)].into_iter().flatten().any(contains))
            { continue; }
            matched.push((index, row, details, active, grants, unresolved, warning, cli, matched_contents));
        }
        panel = panel.child(div().id("settings.customize.plugins.setup").role(Role::Heading)
            .text_lg().font_weight(FontWeight::SEMIBOLD).child("Installed plugins"))
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child(format!("{} installed · {enabled} enabled · {} disabled · {attention} need attention",
                    rows.len(), rows.len() - enabled)))
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Settings apply across this profile. The local check does not launch plugins or check live tool availability."));
        if incomplete {
            panel = panel.child("Some packages exceeded the local inspection time limit. Search may miss bundled names.");
        }
        if orphans != 0 {
            panel = panel.child(format!("Saved decisions or grants without a matching installation · {orphans}. Review them below."));
        }
        if review.is_some_and(|r| r.withheld != 0) {
            panel = panel.child("Some permission records could not be checked. See saved decisions below.");
        }
        let mut filters = div().flex().flex_wrap().gap_1();
        for (key, text, filter) in [
            ("all", "All", Filter::All), ("enabled", "Enabled", Filter::Enabled),
            ("disabled", "Disabled", Filter::Disabled), ("attention", "Needs attention", Filter::Attention),
        ] {
            filters = filters.child(self.button(&format!("filter.{key}"), text, self.pane.filter == filter,
                Control::Filter(filter), cx).selected(self.pane.filter == filter));
        }
        if let Some(search) = &self.pane.search {
            panel = panel.child(Input::new(&search.input).aria_label("Search installed plugins")
                .disabled(self.busy));
        } else {
            filters = filters.child(self.button("search", "Search installed plugins", false, Control::Search, cx)
                .icon(Icon::new(IconName::Search)));
        }
        if self.pane.search.is_some() || self.pane.filter != Filter::All {
            filters = filters.child(self.button("reset", "Clear filters", false, Control::Clear, cx));
        }
        panel = panel.child(filters);
        if matched.is_empty() { return panel.child("No installed plugins match these filters."); }
        if matched.len() > PAGE { panel = panel.child(self.pages(true, matched.len(), cx)); }
        // Keep the underlying inventory indexes for review actions while grouping
        // the visible packages by their saved enabled state.
        matched.sort_by_key(|item| !item.1.enabled);
        let start = self.package_offset(matched.len());
        let mut group = None;
        for (index, row, details, active, grants, unresolved, warning, cli, matched_contents)
            in matched.into_iter().skip(start).take(PAGE)
        {
            if group != Some(row.enabled) {
                group = Some(row.enabled);
                let (key, label) = if row.enabled { ("enabled", "Enabled") } else { ("disabled", "Disabled") };
                panel = panel.child(div().id(SharedString::from(format!("settings.customize.plugins.group.{key}")))
                    .role(Role::Heading).pt_2().text_sm().font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground).child(label));
            }
            let title = details.as_ref().and_then(|d| d.title).unwrap_or(&row.id);
            let version = details.as_ref().and_then(|d| d.version)
                .map(|version| format!(" · v{version}")).unwrap_or_default();
            let mut summary = div().flex_1().min_w_0().flex().flex_col().gap_1()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(format!("{}{version} · {}", row.id,
                        if row.enabled { "Enabled in inventory" } else { "Disabled in inventory" })));
            if let Some(text) = details.as_ref().and_then(|d| d.description) {
                summary = summary.child(div().text_sm().text_color(cx.theme().muted_foreground).child(text.to_owned()));
            }
            let mut card = div().flex().flex_col().min_w_0().gap_2().p_3().rounded_lg()
                .border_1().border_color(cx.theme().border)
                .child(div().flex().items_start().gap_3().child(package_icon(cx)).child(summary));
            if let Some(reason) = warning {
                card = card.child(div().text_sm().child(format!("Needs attention · {reason}")));
            }
            if let Some(active) = active {
                card = card.child(if active { "Active at last CLI comparison" } else { "Inactive at last CLI comparison" });
            }
            if !row.capabilities.is_empty() {
                let counts = row.capabilities.iter().map(|(kind, count)| format!("{kind} ({count})"))
                    .collect::<Vec<_>>().join(", ");
                card = card.child(format!("Declared capabilities · {counts}"));
            }
            if let Some(details) = details {
                let open = self.pane.details == Some(index);
                card = card.child(self.button(&format!("package.details.{index}"),
                    if open { "Hide package details" } else if matched_contents { "Show matching package contents" }
                    else { "Show package details" }, false, Control::Package(index), cx));
                if open {
                    card = card.child(format!("{} · {} files · {}", details.family, details.files,
                        if details.manifest_present { "Manifest found" } else { "Manifest unavailable" }))
                        .child(format!("Matching saved grants · {grants} · Decisions to check · {unresolved}"))
                        .child(format!("Package tree SHA-256 · {}", details.tree));
                    let local = details.contents.unwrap_or_default();
                    if !cli.is_empty() || !local.is_empty() {
                        let mut list = div().id(SharedString::from(format!("settings.customize.plugins.contents.{index}")))
                            .role(Role::Group).aria_label("Bundled skills, commands and agents")
                            .flex().flex_col().gap_1().min_w_0().max_h(px(220.)).overflow_y_scroll();
                        for line in cli.iter().chain(local) {
                            list = list.child(div().flex_none().child(line.clone()));
                        }
                        card = card.child("Package contents").child(list);
                    }
                    if details.withheld {
                        card = card.child("Some publisher information was withheld for privacy or compatibility.");
                    }
                }
            } else if row.manifest {
                card = card.child("Local manifest found.");
            }
            if cfg!(feature = "standalone") {
                card = card.child(view.plugin_package_actions(&row.id, row.enabled, self.busy, cx));
            }
            panel = panel.child(card.child(view.live_plugin_controls(&row.id, self.busy, cx)));
        }
        panel
    }
}
