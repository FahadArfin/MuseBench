// One definition, one user decision, one CLI write. Never infer success
// from the process exit status or a settings file appearing on disk.
use super::*;
use super::super::super::plugin_inspect::{self, CliPluginInspection};
use crate::windows_services::VerifiedMuseExecutable;
use crate::ordinary_profile::native::cli_environment::CliEnvironment;
use crate::process::ProcessError;

fn defaulted(bytes: &[u8]) -> Result<Value> {
    let mut doc: Value = serde_json::from_str(checked(bytes)?).map_err(|_| Unsupported)?;
    let (key, _) = settings(bytes)?;
    let top = doc.as_object_mut().ok_or(Unsupported)?;
    let servers = top.remove(key).unwrap_or_else(|| json!({}));
    top.insert("mcpServers".to_owned(), servers);
    Ok(doc)
}

fn expected_settings(before: &[u8], stable: &str, record: &Value) -> Result<String> {
    let mut config = defaulted(before)?;
    if config.get("schema_version").is_none() { config["schema_version"] = json!(1); }
    if config["runtime_capabilities"].is_null() { config["runtime_capabilities"] = json!({}); }
    let records = config["runtime_capabilities"].as_object_mut().ok_or(Unsupported)?;
    records.insert(stable.to_owned(), record.clone());
    if records.len() > 500 { return Err(Unsupported); }
    configuration_digest(&config)
}

fn receipt(bytes: &[u8], stable: &str, approve: bool, definition: &str) -> Result<()> {
    let response: Value = serde_json::from_str(checked(bytes)?).map_err(|_| Unknown)?;
    let action = if approve { "approve" } else { "reject" };
    if response["decision"] != action || response["runtime_capabilities"] != json!([{
        "stable_id":stable, "enabled":approve, "trusted_definition_hash":definition,
    }]) { return Err(Unknown); }
    Ok(())
}

fn add_grant(source: &[u8], row: &PluginCapabilityRow, path: &str) -> Result<Zeroizing<Vec<u8>>> {
    if !row.enabled || !row.installed || !row.plugin_enabled || row.grant_present {
        return Err(Stale);
    }
    let group = grant_group(row)?;
    let input = map(checked(source)?)?;
    let grant = json!({
        "entry":row.entry_hash.as_deref().ok_or(Stale)?,
        "record":row.record_hash.as_deref().ok_or(Stale)?,
        "settingsPath":path,
    });
    let before = input.get(group).map(|v| map(v.get())).transpose()?.unwrap_or_default();
    if before.contains_key(&row.stable_id) { return Err(Stale); }
    let after = if let Some(object) = input.get(group) {
        let value = serde_json::to_vec(&grant).map_err(|_| Unsupported)?;
        patch(source, object.get(), &row.stable_id, Some(&value))?
    } else {
        let value = serde_json::to_vec(&BTreeMap::from([(&row.stable_id, &grant)])).map_err(|_| Unsupported)?;
        patch(source, checked(source)?, group, Some(&value))?
    };
    let top = map(checked(&after)?)?;
    siblings_unchanged(&input, &top, group)?;
    let saved = map(top.get(group).ok_or(Unknown)?.get())?;
    siblings_unchanged(&before, &saved, &row.stable_id)?;
    if serde_json::from_str::<Value>(saved.get(&row.stable_id).ok_or(Unknown)?.get())
        .map_err(|_| Unknown)? != grant { return Err(Unknown); }
    Ok(after)
}

struct Decision<'a> {
    image: &'a VerifiedMuseExecutable,
    selection: &'a str,
    env: CliEnvironment,
    reviewed: CliPluginInspection,
    inventory: PluginInventory,
    path: String,
    until: Instant,
}

impl Decision<'_> {
    fn current(&self, owner: &SavedCustomize) -> Result<()> {
        if Instant::now() >= self.until || !self.image.is_current_for(self.selection)
            || !self.reviewed.images_current() || !self.inventory.current(self.until)
            || owner.uncertain || self.path != settings_path(owner)?
        { return Err(Stale); }
        Ok(())
    }

    fn permissions(&self, data: &Snapshot) -> Result<Vec<PluginCapabilityRow>> {
        let (rows, withheld) = self.inventory.rows(data.settings(), data.review_input(), &self.path)?;
        if withheld != 0 { return Err(Unsupported); }
        Ok(rows)
    }

    fn project(&self, data: &Snapshot, native: &Value) -> Result<CliPluginInspection> {
        let review = inventory_reviewed(data.reviews(), self.inventory.revision())?;
        plugin_inspect::inspect(&self.reviewed.id, native,
            data.settings.as_ref().map(|s| s.bytes.as_slice()), &self.inventory, &self.permissions(data)?, review)
    }

    fn inspect(&self, owner: &SavedCustomize, data: &Snapshot, selected: &Selection)
        -> Result<(Value, CliPluginInspection)>
    {
        self.current(owner)?;
        data.unchanged(owner, selected, self.until)?;
        let response = Zeroizing::new(crate::process::plugin_inventory(
            self.image, self.selection, &self.env, &self.reviewed.id, self.until,
            || Instant::now() < self.until && owner.roots.revalidate().is_ok()
                && self.reviewed.images_current(),
        ).map_err(|_| Unsupported)?);
        let native = serde_json::from_str(checked(&response)?).map_err(|_| Unsupported)?;
        let inspected = self.project(data, &native)?;
        self.current(owner)?;
        data.unchanged(owner, selected, self.until)?;
        Ok((native, inspected))
    }

    fn compare(&self, current: &CliPluginInspection, stable: &str, approve: bool, after: bool) -> Result<String> {
        let seen = self.reviewed.rows.iter().find(|r| r.stable == stable).ok_or(Stale)?;
        let now = current.rows.iter().find(|r| r.stable == stable).ok_or(Stale)?;
        if self.reviewed.id != current.id || self.reviewed.inventory != current.inventory
            || self.reviewed.package != current.package || self.reviewed.enabled != current.enabled
            || self.reviewed.identity != current.identity || !current.images_current()
            || self.reviewed.inventory_reviewed != current.inventory_reviewed
            || (!after && self.reviewed.trusted_snapshot != current.trusted_snapshot)
            || (approve && (!current.enabled || !current.inventory_reviewed))
            || seen.command_preview.is_none() || seen.command_preview != now.command_preview
            || seen.definition != now.definition || seen.source != now.source
            || (after && now.decision != Some(approve))
        { return Err(Stale); }
        Ok(now.definition.clone())
    }

    fn run(
        &self, owner: &SavedCustomize, selected: &Selection, stable: &str, approve: bool, published: &mut bool,
    ) -> Result<(Option<FileStamp>, CliPluginInspection)> {
        let mut data = Snapshot::read_for(owner, self.until, Scope::PluginDecisions)?;
        if owner.guidance.is_some() && (data.reviews.as_ref().map(|s| s.stamp.0) != owner.slot_identity
            || data.reviews.as_ref().map(|s| s.stamp.1) != owner.slot) { return Err(Stale); }
        let (_, before) = self.inspect(owner, &data, selected)?;
        let definition = self.compare(&before, stable, approve, false)?;
        let record = json!({"enabled":approve, "trusted_definition_hash":definition});
        let expected = expected_settings(data.settings(), stable, &record)?;
        let previous = self.permissions(&data)?;
        // Retire an old app grant before opening the only writable window.
        // Even if the CLI dies after writing, no old permission can apply.
        if let Some(old) = previous.iter().find(|row| row.stable_id == stable && row.grant_present) {
            let output = revoke(data.reviews(), old)?;
            data.apply(owner, selected, Update { settings: None, reviews: Some(output) },
                self.until, published, || self.current(owner))?;
        }
        if self.permissions(&data)?.iter().any(|r| r.stable_id == stable && r.grant_present) {
            return Err(Stale);
        }
        self.current(owner)?;
        data.unchanged(owner, selected, self.until)?;
        let pinned = data.stamp();
        // Only settings.json may be replaced by the official CLI. All directory,
        // inventory, package and review leases remain held through readback.
        drop(data.settings.take());
        let out = crate::process::plugin_decide(
            self.image, self.selection, &self.env, stable, approve, self.until,
            || Instant::now() < self.until && owner.roots.revalidate().is_ok()
                && self.reviewed.images_current() && before.images_current(),
        );
        if matches!(&out, Err(ProcessError::Rejected)) { return Err(Stale); }
        *published = true;
        let bytes = Zeroizing::new(out.map_err(|_| Unknown)?);
        receipt(&bytes, stable, approve, &definition)?;
        let mut saved = Snapshot::read_for(owner, self.until, Scope::PluginDecisions)?;
        let after_stamp = saved.stamp();
        if !after_stamp.dirs.starts_with(&pinned.dirs) || after_stamp.reviews != pinned.reviews
            || after_stamp.settings.is_none() || configuration_digest(&defaulted(saved.settings())?)? != expected
        { return Err(Unknown); }
        let (native, after) = self.inspect(owner, &saved, selected)?;
        self.compare(&after, stable, approve, true)?;
        let rows = self.permissions(&saved)?;
        let row = rows.iter().find(|r| r.stable_id == stable).ok_or(Unknown)?;
        if row.enabled != approve || row.grant_present || row.definition_hash.as_deref() != Some(definition.as_str())
            || row.record_hash.as_deref() != Some(configuration_digest(&record)?.as_str()) {
            return Err(Unknown);
        }
        if approve {
            // Drop the old ledger lease only when replacing it with this exact grant.
            drop(data);
            let reviews = add_grant(saved.reviews(), row, &self.path)?;
            saved.apply(owner, selected, Update {settings:None, reviews:Some(reviews)}, self.until,
                published, || self.current(owner))?;
        }
        let verified = self.permissions(&saved)?;
        let row = verified.iter().find(|r| r.stable_id == stable).ok_or(Unknown)?;
        if row.enabled != approve || row.grant_present != approve || row.grant_matches != approve {
            return Err(Unknown);
        }
        let result = self.project(&saved, &native)?;
        self.compare(&result, stable, approve, true)?;
        self.current(owner)?;
        saved.unchanged(owner, selected, self.until)?;
        Ok((saved.reviews.as_ref().map(|s| s.stamp), result))
    }
}

impl SavedCustomize {
    pub fn decide_plugin(
        &mut self, image: &VerifiedMuseExecutable, selection: &str, reviewed: CliPluginInspection,
        stable_id: &str, approve: bool, until: Instant,
    ) -> Result<CliPluginInspection> {
        if !cfg!(feature = "standalone-image") || self.uncertain || self.roots.work_controller.is_some()
            || Instant::now() >= until || until.saturating_duration_since(Instant::now()) > Duration::from_secs(75)
            || !image.is_current_for(selection) || !reviewed.images_current()
            || !self.plugins.as_ref().is_some_and(|p| p.iter().any(|r| r.id == reviewed.id))
        { return Err(Unsupported); }
        let _exclusive = exec_turn::offline_slot(&self.roots)?;
        let decision = Decision {
            image, selection, reviewed, until, path: settings_path(self)?,
            inventory: PluginInventory::read(&self.roots, until)?,
            env: self.roots.unbilled_cli_environment()?,
        };
        let mut published = false;
        let result = self.server_scope(until, |selected| {
            decision.run(self, selected, stable_id, approve, &mut published)
        });
        match result {
            Ok((stamp, inspection)) => {
                self.finish_profile_change(Ok(stamp), published)?;
                Ok(inspection)
            }
            Err(error) => {
                self.finish_profile_change(Err(error), published)?;
                Err(Unknown)
            }
        }
    }
}
