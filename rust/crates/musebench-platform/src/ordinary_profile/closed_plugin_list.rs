// Bind the official CLI's public inventory to the package leases held by the
// selected profile. Only the inventory fingerprint can be changed here.
#[derive(Clone)]
struct InventoryReceipt {
    lines: Vec<String>,
    active: BTreeMap<String, bool>,
    contents: BTreeMap<String, Vec<String>>,
    valid_until: Instant,
}

fn inventory_reviewed(bytes: &[u8], revision: &str) -> Result<bool> {
    let value: Value = serde_json::from_str(checked(bytes)?).map_err(|_| Unsupported)?;
    match &value["plugins"] {
        Value::Null => Ok(false),
        Value::String(saved) if saved == "absent" || (saved.len() == 64
            && saved.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) =>
            Ok(revision != "absent" && saved == revision),
        _ => Err(Unsupported),
    }
}

fn inventory_lines(bytes: &[u8], held: &PluginInventory) -> Result<InventoryReceipt> {
    // List output is larger than a single settings file. The same duplicate
    // member check applies before trusting any regular JSON value.
    if bytes.len() > 4 * LIMIT { return Err(Unsupported); }
    let raw = std::str::from_utf8(bytes).map_err(|_| Unsupported)?;
    unique(raw, 0)?;
    let native: Value = serde_json::from_str(raw).map_err(|_| Unsupported)?;
    let rows = native["plugins"].as_array().filter(|a| a.len() == held.len() && a.len() <= 250)
        .ok_or(Stale)?;
    let mut lines = BTreeMap::new();
    let mut activity = BTreeMap::new();
    let mut contents = BTreeMap::new();
    for row in rows {
        let id = row["record"]["id"].as_str().filter(|s| PluginInventory::display_part(s))
            .ok_or(Unsupported)?;
        let (record, root) = held.record(id).ok_or(Stale)?;
        if row["valid"] != true || row["plugin"]["id"] != id || !record["enabled"].is_boolean()
            || !row["active"].is_boolean() || (row["active"] == true && record["enabled"] != true)
        { return Err(Unsupported); }
        super::super::plugin_inspect::check_record(record, row, root)?;
        let hash = record["package_sha256"].as_str()
            .filter(|s| s.strip_prefix("sha256:").is_some_and(|d| d.len() == 64 &&
                d.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))))
            .ok_or(Unsupported)?;
        let mut counts = Vec::new();
        if !row["plugin"]["capabilities"].is_null() {
            let families = row["plugin"]["capabilities"].as_object().filter(|m| m.len() <= 32)
                .ok_or(Unsupported)?;
            for (family, values) in families {
                if family.len() > 48 || !PluginInventory::display_part(family) { return Err(Unsupported); }
                let count = values.as_array().ok_or(Unsupported)?.len();
                if count != 0 { counts.push(format!("{count} {family}")); }
            }
        }
        let enabled = if record["enabled"] == true { "enabled" } else { "disabled" };
        let active = if row["active"] == true { "active in CLI" } else { "inactive in CLI" };
        let declarations = if counts.is_empty() { "No capabilities listed".to_string() } else { counts.join(", ") };
        let mut line = format!("{id} · {enabled} · {active}\n{declarations}\n{hash}");
        let names = inventory::declared_contents(&row["plugin"]["capabilities"], "CLI");
        for text in inventory::metadata_lines(record).iter().chain(&names) {
            line.push('\n');
            line.push_str(text);
        }
        contents.insert(id.to_owned(), names);
        activity.insert(id.to_owned(), row["active"] == true);
        if lines.insert(id.to_owned(), line).is_some() { return Err(Unsupported); }
    }
    Ok(InventoryReceipt {
        lines: lines.into_values().collect(), active: activity, contents,
        valid_until: Instant::now() + Duration::from_secs(600),
    })
}

impl PluginCapabilityReview {
    pub fn inventory_approved(&self) -> bool { self.reviewed_inventory }
    pub fn cli_listing(&self) -> Option<&[String]> {
        self.listing.as_ref().filter(|v| Instant::now() < v.valid_until).map(|v| v.lines.as_slice())
    }
    pub fn cli_active(&self, id: &str) -> Option<bool> {
        self.listing.as_ref().filter(|v| Instant::now() < v.valid_until)?.active.get(id).copied()
    }
    pub fn cli_contents(&self, id: &str) -> &[String] {
        self.listing.as_ref().filter(|v| Instant::now() < v.valid_until)
            .and_then(|v| v.contents.get(id)).map(Vec::as_slice).unwrap_or_default()
    }
    pub fn package_summary(&self, id: &str, enabled: bool) -> Option<inventory::PackageSummary<'_>> {
        self.inventory.summary(id, enabled)
    }
    pub fn discard_cli_listing(&mut self) { self.listing = None; }
    pub fn inventory_eligible(&self) -> bool {
        self.revision != "absent" && self.withheld == 0
            && self.rows.iter().all(|row| !row.enabled && !row.grant_present)
    }
}

impl SavedCustomize {
    pub fn review_plugin_directory(&self, until: Instant) -> Result<PluginCapabilityReview> {
        let view = self.review_plugin_capabilities(until)?;
        view.inventory.index_contents(until.min(Instant::now() + Duration::from_millis(250)));
        Ok(view)
    }

    pub fn inspect_installed_plugins(
        &self, image: &crate::windows_services::VerifiedMuseExecutable,
        selection: &str, until: Instant,
    ) -> Result<PluginCapabilityReview> {
        if !cfg!(feature = "standalone-image") || self.uncertain || self.roots.work_controller.is_some()
            || until.saturating_duration_since(Instant::now()) > Duration::from_secs(30)
        { return Err(Unsupported); }
        let mut view = self.review_plugin_directory(until)?;
        if view.revision == "absent" { return Err(Stale); }
        let files = Snapshot::read_for(self, until, Scope::PluginDecisions)?;
        if files.stamp() != view.source { return Err(Stale); }
        let env = self.roots.unbilled_cli_environment()?;
        let active = || Instant::now() < until && self.roots.revalidate().is_ok();
        let stdout = Zeroizing::new(crate::process::plugin_list(image, selection, &env, until, active)
            .map_err(|_| Unsupported)?);
        let listing = inventory_lines(&stdout, &view.inventory)?;
        view.current(self, until)?;
        files.unchanged(self, &view.selection, until)?;
        view.listing = Some(listing);
        Ok(view)
    }

    pub fn change_inventory_review(
        &mut self, view: PluginCapabilityReview, allow: bool, until: Instant,
    ) -> Result<()> {
        if !cfg!(feature = "standalone-image") || self.uncertain || self.roots.work_controller.is_some()
            || !Arc::ptr_eq(&view.owner, &self.skill_owner) || view.reviewed_inventory == allow
            || (allow && (!view.inventory_eligible() || view.listing.as_ref()
                .is_none_or(|listing| Instant::now() >= listing.valid_until)))
        { return Err(Stale); }
        let _exclusive = exec_turn::offline_slot(&self.roots)?;
        let mut publishing = false;
        let result = self.server_scope(until, |selection| {
            if *selection != view.selection { return Err(Stale); }
            view.current(self, until)?;
            let mut source = Snapshot::read_for(self, until, Scope::PluginDecisions)?;
            if source.stamp() != view.source
                || inventory_reviewed(source.reviews(), &view.revision)? != view.reviewed_inventory
            { return Err(Stale); }
            let (rows, withheld) = view.inventory.rows(source.settings(), source.review_input(), &view.path)?;
            if rows != view.rows || withheld != view.withheld { return Err(Stale); }
            // Never revive an old grant by restoring an inventory revision.
            if allow && (withheld != 0 || rows.iter().any(|r| r.grant_present || r.enabled)) {
                return Err(Unsupported);
            }
            let before = source.reviews();
            let value = if allow { serde_json::to_vec(&view.revision).map_err(|_| Unsupported)? }
                else { b"null".to_vec() };
            let after = patch(before, checked(before)?, "plugins", Some(&value))?;
            siblings_unchanged(&map(checked(before)?)?, &map(checked(&after)?)?, "plugins")?;
            if inventory_reviewed(&after, &view.revision)? != allow { return Err(Unsupported); }
            source.apply(self, selection, Update {settings: None, reviews: Some(after)}, until, &mut publishing, || {
                if allow && view.listing.as_ref().is_none_or(|listing| Instant::now() >= listing.valid_until) {
                    return Err(Stale);
                }
                view.current(self, until)
            })?;
            if inventory_reviewed(source.reviews(), &view.revision)? != allow { return Err(Unknown); }
            Ok(source.reviews.as_ref().map(|file| file.stamp))
        });
        self.finish_profile_change(result, publishing)
    }
}
