// Capability settings are separate from installed plugin state and app
// grants. A matching decision is not proof of the active CLI definition.
// Direct settings edits can only reduce access. Positive grants require a
// separate verified CLI decision and readback for one reviewed definition.
use super::*;

mod inventory { include!("closed_plugin_inventory.rs"); }
mod discovery { include!("closed_discovery_catalog.rs"); }
pub use discovery::{DiscoveryCatalog, DiscoveryRow, DiscoverySignIn, DiscoveryLogin, DiscoveryGrant};
pub(in crate::ordinary_profile::native) use inventory::{PluginInventory, configuration_digest};
pub use inventory::Row as PluginCapabilityRow;
include!("closed_plugin_list.rs");
mod decisions { include!("closed_plugin_decisions.rs"); }
mod manage { include!("closed_plugin_management.rs"); }
pub use manage::{PluginChange, PreparedPlugin};
mod session { include!("closed_plugin_session.rs"); }
pub(in crate::ordinary_profile::native) use session::SessionDecisions;

#[derive(Clone, PartialEq, Eq)]
pub enum PluginCapabilityAction {
    /// Turn off an existing decision and retire its app grant, if present.
    Disable { stable_id: String },
    /// Retire only the app grant, including an orphaned or mismatched one.
    Revoke { stable_id: String },
}

#[derive(Clone)]
pub struct PluginCapabilityReview {
    pub rows: Vec<PluginCapabilityRow>,
    pub withheld: usize,
    pub revision: String,
    // Retain inventory and package leases, never raw settings or grant files.
    owner: Arc<()>,
    inventory: Arc<PluginInventory>,
    selection: Selection,
    source: SourceStamp,
    path: String,
    reviewed_inventory: bool,
    listing: Option<InventoryReceipt>,
}

fn settings_path(owner: &SavedCustomize) -> Result<String> {
    settings_path_roots(&owner.roots)
}

fn settings_path_roots(roots: &OrdinarySourceRoots) -> Result<String> {
    let named = normalized_path(&roots.handles.directories[3].file, 0)?;
    let home = named.strip_prefix(r"\\?\").ok_or(Unsupported)?;
    if !home.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        || home.as_bytes().get(1..3) != Some(b":\\")
    {
        return Err(Unsupported);
    }
    Ok(format!(r"{}\.config\muse\settings.json", home.trim_end_matches('\\')))
}

impl Snapshot {
    fn review_input(&self) -> Option<&[u8]> {
        self.reviews.as_ref().map(|file| file.bytes.as_slice())
    }
}

impl PluginInventory {
    pub(in crate::ordinary_profile::native) fn inspection_rows(
        &self, owner: &SavedCustomize, settings: &[u8], approvals: Option<&[u8]>,
    ) -> Result<Vec<PluginCapabilityRow>> {
        let (rows, _) = self.rows(settings, approvals, &settings_path(owner)?)?;
        Ok(rows)
    }
}

fn grant_group(row: &PluginCapabilityRow) -> Result<&'static str> {
    match row.kind {
        "hook" => Ok("pluginHooks"),
        "mcp_server" => Ok("pluginMcp"),
        _ => Err(Unsupported),
    }
}

// Only a member of the indicated group can change. Check all sibling
// records as raw slices, so equal values cannot hide reserialization.
fn siblings_unchanged(
    before: &Members<'_>,
    after: &Members<'_>,
    selected: &str,
) -> Result<()> {
    if before.iter().any(|(k, v)| {
        k != selected && after.get(k).map(|raw| raw.get()) != Some(v.get())
    }) || after.keys().any(|k| k != selected && !before.contains_key(k)) {
        return Err(Unsupported);
    }
    Ok(())
}

fn revoke(bytes: &[u8], row: &PluginCapabilityRow) -> Result<Zeroizing<Vec<u8>>> {
    let group = grant_group(row)?;
    let top = map(checked(bytes)?)?;
    let raw = top.get(group).ok_or(Stale)?.get();
    let before = map(raw)?;
    if !before.contains_key(&row.stable_id) {
        return Err(Stale);
    }
    let output = patch(bytes, raw, &row.stable_id, None)?;
    let changed = map(checked(&output)?)?;
    siblings_unchanged(&top, &changed, group)?;
    let after = map(changed.get(group).ok_or(Unsupported)?.get())?;
    siblings_unchanged(&before, &after, &row.stable_id)?;
    if after.contains_key(&row.stable_id) {
        return Err(Unsupported);
    }
    Ok(output)
}

fn disable(bytes: &[u8], row: &PluginCapabilityRow) -> Result<Zeroizing<Vec<u8>>> {
    const GROUP: &str = "runtime_capabilities";
    let top = map(checked(bytes)?)?;
    if top.get("schema_version").is_some_and(|raw| !version(raw)) {
        return Err(Unsupported);
    }
    let before = map(top.get(GROUP).ok_or(Stale)?.get())?;
    let raw = before.get(&row.stable_id).ok_or(Stale)?.get();
    let fields = map(raw)?;
    if fields.len() != 2 || fields.get("enabled").map(|v| v.get()) != Some("true")
        || !fields.contains_key("trusted_definition_hash")
    {
        return Err(Stale);
    }
    // Retain the exact previously trusted definition. A stale grant must
    // never be transferred to a new or merely installed package definition.
    let output = patch(bytes, raw, "enabled", Some(b"false"))?;
    let changed = map(checked(&output)?)?;
    siblings_unchanged(&top, &changed, GROUP)?;
    let after = map(changed.get(GROUP).ok_or(Unsupported)?.get())?;
    siblings_unchanged(&before, &after, &row.stable_id)?;
    let updated = map(after.get(&row.stable_id).ok_or(Unsupported)?.get())?;
    siblings_unchanged(&fields, &updated, "enabled")?;
    if updated.get("enabled").map(|v| v.get()) != Some("false") {
        return Err(Unsupported);
    }
    if top.contains_key("schema_version") {
        return Ok(output);
    }
    // The official CLI writes schema version 1 for an unversioned profile.
    let versioned = patch(&output, checked(&output)?, "schema_version", Some(b"1"))?;
    let final_top = map(checked(&versioned)?)?;
    siblings_unchanged(&changed, &final_top, "schema_version")?;
    if !final_top.get("schema_version").is_some_and(version) {
        return Err(Unsupported);
    }
    Ok(versioned)
}

impl PluginCapabilityReview {
    fn current(&self, owner: &SavedCustomize, until: Instant) -> Result<()> {
        if !Arc::ptr_eq(&self.owner, &owner.skill_owner)
            || self.revision.as_str() != self.inventory.revision()
            || self.path != settings_path(owner)?
            || !self.inventory.current(until)
            || Instant::now() >= until
        {
            return Err(Stale);
        }
        Ok(())
    }

    fn target(&self, action: &PluginCapabilityAction) -> Result<(&PluginCapabilityRow, bool)> {
        let (id, turn_off) = match action {
            PluginCapabilityAction::Disable { stable_id } => (stable_id, true),
            PluginCapabilityAction::Revoke { stable_id } => (stable_id, false),
        };
        let row = self.rows.iter().find(|row| &row.stable_id == id).ok_or(Stale)?;
        if (turn_off && (!row.enabled || row.definition_hash.is_none()))
            || (!turn_off && !row.grant_present)
        {
            return Err(Stale);
        }
        Ok((row, turn_off))
    }

    fn expected_after(
        &self,
        row: &PluginCapabilityRow,
        turn_off: bool,
        settings: &[u8],
        reviews: Option<&[u8]>,
    ) -> Result<()> {
        let (actual, withheld) = self.inventory.rows(settings, reviews, &self.path)?;
        let mut expected = self.rows.clone();
        if row.definition_hash.is_none() {
            // An orphan has no native decision and disappears after revocation.
            expected.retain(|entry| entry.stable_id != row.stable_id);
        } else {
            let entry = expected.iter_mut().find(|e| e.stable_id == row.stable_id).ok_or(Stale)?;
            entry.grant_present = false;
            entry.grant_matches = false;
            entry.grant_path_matches = false;
            entry.grant_entry_hash = None;
            entry.grant_record_hash = None;
            if turn_off {
                entry.enabled = false;
                entry.record_hash = Some(configuration_digest(&json!({
                    "enabled": false,
                    "trusted_definition_hash": row.definition_hash.as_deref().ok_or(Stale)?,
                }))?);
            }
        }
        if withheld != self.withheld || actual != expected {
            return Err(Unsupported);
        }
        Ok(())
    }

    fn edit(
        &self,
        source: &Snapshot,
        row: &PluginCapabilityRow,
        turn_off: bool,
    ) -> Result<Update> {
        let reviews = if row.grant_present {
            Some(revoke(source.review_input().ok_or(Stale)?, row)?)
        } else {
            None
        };
        let settings = if turn_off {
            Some(disable(source.settings(), row)?)
        } else {
            None
        };
        self.expected_after(
            row,
            turn_off,
            settings.as_ref().map_or(source.settings(), |v| v.as_slice()),
            reviews.as_ref().map(|v| v.as_slice()).or_else(|| source.review_input()),
        )?;
        Ok(Update { settings, reviews })
    }
}

impl SavedCustomize {
    pub fn review_plugin_capabilities(&self, until: Instant) -> Result<PluginCapabilityReview> {
        self.server_scope(until, |selection| {
            let sources = Snapshot::read_for(self, until, Scope::PluginDecisions)?;
            if self.guidance.is_some()
                && (sources.reviews.as_ref().map(|s| s.stamp.0) != self.slot_identity
                    || sources.reviews.as_ref().map(|s| s.stamp.1) != self.slot)
            {
                return Err(Stale);
            }
            let path = settings_path(self)?;
            let inventory = Arc::new(PluginInventory::read(&self.roots, until)?);
            let (rows, withheld) = inventory.rows(sources.settings(), sources.review_input(), &path)?;
            let reviewed_inventory = inventory_reviewed(sources.reviews(), inventory.revision())?;
            let view = PluginCapabilityReview {
                rows,
                withheld,
                revision: inventory.revision().to_owned(),
                owner: self.skill_owner.clone(),
                inventory,
                selection: selection.clone(),
                source: sources.stamp(),
                path,
                reviewed_inventory,
                listing: None,
            };
            view.current(self, until)?;
            sources.unchanged(self, selection, until)?;
            Ok(view)
        })
    }

    pub fn change_plugin_capability(
        &mut self,
        view: PluginCapabilityReview,
        action: PluginCapabilityAction,
        until: Instant,
    ) -> Result<()> {
        if self.uncertain {
            return Err(Unknown);
        }
        if !Arc::ptr_eq(&view.owner, &self.skill_owner) || Instant::now() >= until {
            return Err(Stale);
        }
        let _exclusive = exec_turn::offline_slot(&self.roots)?;
        let mut publishing = false;
        let result = self.server_scope(until, |selection| {
            if *selection != view.selection {
                return Err(Stale);
            }
            let mut source = Snapshot::read_for(self, until, Scope::PluginDecisions)?;
            if source.stamp() != view.source {
                return Err(Stale);
            }
            view.current(self, until)?;
            // The desktop may own and clone a view, but no caller-supplied
            // fields are authoritative. Recreate the complete projection.
            let (rows, withheld) =
                view.inventory.rows(source.settings(), source.review_input(), &view.path)?;
            if rows != view.rows || withheld != view.withheld {
                return Err(Stale);
            }
            let (row, turn_off) = view.target(&action)?;
            let update = view.edit(&source, row, turn_off)?;
            source.apply(self, selection, update, until, &mut publishing, || {
                view.current(self, until)
            })?;
            view.expected_after(row, turn_off, source.settings(), source.review_input())?;
            Ok(source.reviews.as_ref().map(|file| file.stamp))
        });
        self.finish_profile_change(result, publishing)
    }
}
