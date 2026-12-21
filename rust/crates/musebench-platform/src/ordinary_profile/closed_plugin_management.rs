// One reviewed package change. Validate and list are read-only. The mutation
// is never retried, including when the CLI exits without a usable receipt.
use super::*;
use crate::ordinary_profile::native::cli_environment::CliEnvironment;
use crate::process::{plugin_list, plugin_manage, PluginOperation, ProcessError};
use crate::windows_services::VerifiedMuseExecutable;
use inventory::PluginFolder;
use std::path::PathBuf;

pub enum PluginChange {
    Install(PathBuf),
    Enable(String),
    Disable(String),
    Remove(String),
}

pub struct PreparedPlugin {
    owner: Arc<()>,
    selection: Selection,
    source: SourceStamp,
    revision: String,
    id: String,
    digest: String,
    descriptions: Vec<String>,
    change: PluginChange,
    folder: Option<PluginFolder>,
    expires: Instant,
}

impl PreparedPlugin {
    pub fn id(&self) -> &str { &self.id }
    pub fn descriptions(&self) -> &[String] { &self.descriptions }
    pub fn revision(&self) -> &str { &self.revision }
    pub fn digest(&self) -> &str { &self.digest }

    fn operation(&self) -> Result<PluginOperation<'_>> {
        Ok(match &self.change {
            PluginChange::Install(_) => PluginOperation::Install(self.folder.as_ref().ok_or(Stale)?.path()),
            PluginChange::Enable(_) => PluginOperation::Enable(&self.id),
            PluginChange::Disable(_) => PluginOperation::Disable(&self.id),
            PluginChange::Remove(_) => PluginOperation::Remove(&self.id),
        })
    }

    fn current(&self, until: Instant) -> Result<()> {
        if Instant::now() >= self.expires.min(until)
            || self.folder.as_ref().is_some_and(|f| !f.current(until))
        { return Err(Stale); }
        Ok(())
    }

    fn verify_result(
        &self, mut before: Packages, after: &PluginInventory, receipt: &Value,
    ) -> Result<()> {
        let mut now = after.packages()?;
        let old = before.remove(&self.id);
        let new = now.remove(&self.id);
        if before != now || self.revision == after.revision() { return Err(Unknown); }
        let changed = match (&self.change, old, new) {
            (PluginChange::Install(_), None, Some((_, tree, _))) =>
                receipt["installed"]["id"].as_str() == Some(self.id()) && tree == self.digest,
            (PluginChange::Remove(_), Some((_, tree, _)), None) => tree == self.digest,
            (PluginChange::Enable(_) | PluginChange::Disable(_),
                Some((_, old, enabled)), Some((_, tree, next))) =>
                old == self.digest && tree == old && enabled != next
                    && next == matches!(self.change, PluginChange::Enable(_)),
            _ => false,
        };
        if !changed { return Err(Unknown); }
        Ok(())
    }
}

type Packages = BTreeMap<String, (String, String, bool)>;

struct Commands<'a> {
    owner: &'a SavedCustomize,
    image: &'a VerifiedMuseExecutable,
    selection: &'a str,
    environment: CliEnvironment,
    until: Instant,
}

impl Commands<'_> {
    fn active(&self) -> bool {
        Instant::now() < self.until && self.image.is_current_for(self.selection)
            && self.owner.roots.revalidate().is_ok()
    }

    fn listing(&self, inventory: &PluginInventory) -> Result<Vec<String>> {
        let bytes = Zeroizing::new(plugin_list(
            self.image, self.selection, &self.environment, self.until, || self.active(),
        ).map_err(|_| if self.active() && inventory.current(self.until) { Unsupported } else { Stale })?);
        let lines = inventory_lines(&bytes, inventory)?.lines;
        if !self.active() || !inventory.current(self.until) { return Err(Stale); }
        Ok(lines)
    }

    fn validate(&self, folder: &PluginFolder) -> Result<(String, Vec<String>)> {
        let bytes = Zeroizing::new(plugin_manage(
            self.image, self.selection, &self.environment, PluginOperation::Validate(folder.path()),
            self.until, || self.active(),
        ).map_err(|_| if self.active() && folder.current(self.until) { Unsupported } else { Stale })?);
        if !self.active() || !folder.current(self.until) { return Err(Stale); }
        let value = reply(&bytes)?;
        let plugin = &value["plugin"];
        let id = plugin["id"].as_str().filter(|s| PluginInventory::display_part(s)).ok_or(Unsupported)?;
        let mut lines = vec![format!("Local package · {id}"), format!("{} files", folder.files().len())];
        lines.extend(inventory::metadata_lines(plugin));
        let groups = plugin.get("capabilities").or_else(|| value.get("capabilities"));
        if let Some(groups) = groups.filter(|v| !v.is_null()) {
            for (name, items) in groups.as_object().filter(|m| m.len() <= 32).ok_or(Unsupported)? {
                if name.len() > 48 || !PluginInventory::display_part(name) { return Err(Unsupported); }
                let count = items.as_array().ok_or(Unsupported)?.len();
                if count != 0 { lines.push(format!("{name} · {count}")); }
            }
            lines.extend(inventory::declared_contents(groups, "CLI"));
        }
        lines.extend(inventory::packaged_contents(folder.files().iter().map(String::as_str)));
        lines.push("Installing may enable this package. Executable permissions require separate review.".into());
        if folder.files().is_empty() { return Err(Unsupported); }
        for path in folder.files() {
            if path.len() > 1024 || path.chars().any(|c| c.is_control()
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}'))
            { return Err(Unsupported); }
            lines.push(format!("File · {path}"));
        }
        Ok((id.to_owned(), lines))
    }
}

fn reply(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > 4 * LIMIT { return Err(Unsupported); }
    let raw = std::str::from_utf8(bytes).map_err(|_| Unsupported)?;
    unique(raw, 0)?;
    let value: Value = serde_json::from_str(raw).map_err(|_| Unsupported)?;
    if !value.is_object() || !value["error"].is_null()
        || ["valid", "ok", "success"].iter().any(|k| value.get(*k).is_some_and(|v| v != true))
    { return Err(Unsupported); }
    Ok(value)
}

// No inventory transition can restore a stale executable grant. A grant on
// the affected package has to be retired explicitly before any change.
fn permissions(
    owner: &SavedCustomize, inventory: &PluginInventory, settings: &[u8], ledger: &[u8], id: &str,
) -> Result<()> {
    if inventory.revision() != "absent" && !inventory_reviewed(ledger, inventory.revision())? {
        return Err(Stale);
    }
    let (rows, withheld) = inventory.rows(settings, Some(ledger), &settings_path(owner)?)?;
    if withheld != 0 || rows.iter().any(|r| r.enabled != r.grant_matches || r.grant_present != r.grant_matches
        || (r.plugin_id.eq_ignore_ascii_case(id) && (r.enabled || r.grant_present)))
    { return Err(Unsupported); }
    Ok(())
}

impl SavedCustomize {
    pub fn prepare_plugin(
        &self, image: &VerifiedMuseExecutable, selection: &str, change: PluginChange, until: Instant,
    ) -> Result<PreparedPlugin> {
        if !cfg!(feature = "standalone-image") || self.uncertain || self.roots.work_controller.is_some()
            || !image.is_current_for(selection) || Instant::now() >= until
        { return Err(Stale); }
        let until = until.min(Instant::now() + Duration::from_secs(35));
        let _exclusive = exec_turn::offline_slot(&self.roots)?;
        let cli = Commands { owner: self, image, selection, until, environment: self.roots.unbilled_cli_environment()? };
        self.server_scope(until, |selected| {
            let source = Snapshot::read_for(self, until, Scope::PluginDecisions)?;
            if self.guidance.is_some() && (source.reviews.as_ref().map(|s| s.stamp.0) != self.slot_identity
                || source.reviews.as_ref().map(|s| s.stamp.1) != self.slot)
            { return Err(Stale); }
            let inventory = PluginInventory::read(&self.roots, until)?;
            let packages = inventory.packages()?;
            let listing = cli.listing(&inventory)?;
            let (id, digest, descriptions, folder) = match &change {
                PluginChange::Install(path) => {
                    if packages.len() >= 250 { return Err(Unsupported); }
                    let folder = PluginFolder::read(&self.roots, path, until)?;
                    let (id, lines) = cli.validate(&folder)?;
                    if packages.keys().any(|p| p.eq_ignore_ascii_case(&id)) { return Err(Stale); }
                    (id, folder.digest().to_owned(), lines, Some(folder))
                }
                PluginChange::Enable(id) | PluginChange::Disable(id) | PluginChange::Remove(id) => {
                    let (entry, tree, enabled) = packages.get(id).ok_or(Stale)?;
                    if !PluginInventory::display_part(id) || matches!((&change, *enabled),
                        (PluginChange::Enable(_), true) | (PluginChange::Disable(_), false))
                    { return Err(Stale); }
                    let index = packages.keys().position(|p| p == id).ok_or(Stale)?;
                    let lines = vec![listing.get(index).ok_or(Stale)?.clone(), format!("Entry SHA-256 · {entry}")];
                    (id.clone(), tree.clone(), lines, None)
                }
            };
            permissions(self, &inventory, source.settings(), source.reviews(), &id)?;
            source.unchanged(self, selected, until)?;
            if !inventory.current(until) || !cli.active() { return Err(Stale); }
            Ok(PreparedPlugin {
                owner: self.skill_owner.clone(), selection: selected.clone(), source: source.stamp(),
                revision: inventory.revision().to_owned(), id, digest, descriptions, folder, change,
                expires: Instant::now() + Duration::from_secs(600),
            })
        })
    }

    pub fn apply_plugin(
        &mut self, image: &VerifiedMuseExecutable, selection: &str, prepared: PreparedPlugin, until: Instant,
    ) -> Result<()> {
        if !cfg!(feature = "standalone-image") || self.uncertain || self.roots.work_controller.is_some()
            || !Arc::ptr_eq(&prepared.owner, &self.skill_owner) || !image.is_current_for(selection)
        { return Err(Stale); }
        let until = until.min(Instant::now() + Duration::from_secs(75)).min(prepared.expires);
        let _exclusive = exec_turn::offline_slot(&self.roots)?;
        let mut publishing = false;
        let mut refreshed = None;
        let result = self.server_scope(until, |selected| {
            if *selected != prepared.selection { return Err(Stale); }
            let cli = Commands { owner: self, image, selection, until, environment: self.roots.unbilled_cli_environment()? };
            let mut source = Snapshot::read_for(self, until, Scope::PluginDecisions)?;
            if source.stamp() != prepared.source { return Err(Stale); }
            let inventory = PluginInventory::read(&self.roots, until)?;
            if inventory.revision() != prepared.revision { return Err(Stale); }
            permissions(self, &inventory, source.settings(), source.reviews(), prepared.id())?;
            let before = inventory.packages()?;
            cli.listing(&inventory)?;
            if let Some(folder) = &prepared.folder {
                let (id, lines) = cli.validate(folder)?;
                if id != prepared.id || lines != prepared.descriptions { return Err(Stale); }
            }
            prepared.current(until)?;
            source.unchanged(self, selected, until)?;
            if !inventory.current(until) { return Err(Stale); }
            // Release no-write leases on installed.json and the installed cache
            // only for the single dispatch. The selected source stays pinned.
            drop(inventory);
            let output = plugin_manage(image, selection, &cli.environment,
                prepared.operation()?, until, || cli.active());
            if matches!(&output, Err(ProcessError::Rejected)) { return Err(Stale); }
            publishing = true;
            let receipt = reply(&Zeroizing::new(output.map_err(|_| Unknown)?))?;
            let after = PluginInventory::read(&self.roots, until)?;
            prepared.verify_result(before, &after, &receipt)?;
            cli.listing(&after)?;
            prepared.current(until)?;
            source.unchanged(self, selected, until)?;
            let ledger = source.reviews();
            let revision = if after.revision() == "absent" { b"null".to_vec() }
                else { serde_json::to_vec(after.revision()).map_err(|_| Unknown)? };
            let amended = patch(ledger, checked(ledger)?, "plugins", Some(&revision))?;
            siblings_unchanged(&map(checked(ledger)?)?, &map(checked(&amended)?)?, "plugins")?;
            permissions(self, &after, source.settings(), &amended, prepared.id())?;
            refreshed = Some(installed(&self.roots, until)?);
            source.apply(self, selected, Update { settings: None, reviews: Some(amended) },
                until, &mut publishing, || {
                    if !after.current(until) || !cli.active() { return Err(Unknown); }
                    prepared.current(until)
                })?;
            permissions(self, &after, source.settings(), source.reviews(), prepared.id())?;
            Ok(source.reviews.as_ref().map(|f| f.stamp))
        });
        self.finish_profile_change(result, publishing)?;
        self.plugins = refreshed;
        Ok(())
    }
}
