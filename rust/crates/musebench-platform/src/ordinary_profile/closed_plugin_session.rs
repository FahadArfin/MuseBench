// A saved decision is only a request to include a capability in this
// connection. Check the live CLI report after confirmation, before launch.
use super::*;
use super::super::super::plugin_inspect;
use crate::ordinary_profile::native::ordinary_exec_config::McpImage;
use crate::windows_services::VerifiedMuseExecutable;

const MAX_ENABLED: usize = 8;

// Retain the exact read-only sources. Only the short-lived inspection
// needs their contents. Never store settings or command text in a summary.
struct Pinned {
    file: File,
    stamp: FileStamp,
}

impl Pinned {
    fn hold(parent: &File, name: &str, expected: &[u8]) -> Result<Self> {
        let source = Source::read(parent, name)?.ok_or(Stale)?;
        if source.bytes.as_slice() != expected { return Err(Stale); }
        Ok(Self { file: source._held, stamp: source.stamp })
    }

    fn bytes(&self) -> Result<Zeroizing<Vec<u8>>> {
        check_regular(&self.file, self.stamp.0)?;
        let bytes = Zeroizing::new(bounded_bytes(&self.file, LIMIT)?);
        if <[u8; 32]>::from(Sha256::digest(bytes.as_slice())) != self.stamp.1 {
            return Err(Stale);
        }
        Ok(bytes)
    }
}

struct Sources {
    settings: Pinned,
    ledger: Pinned,
    config: DirectoryLease,
    muse: DirectoryLease,
}

impl Sources {
    fn hold(roots: &OrdinarySourceRoots, settings: &[u8], ledger: &[u8]) -> Result<Self> {
        let child = |parent: &DirectoryLease, name: &str| -> Result<DirectoryLease> {
            let dir = DirectoryLease::from_file(open_relative(&parent.file, name, false, false)?)?;
            check_parent(&parent.facts, &dir.facts)?;
            Ok(dir)
        };
        let config = child(&roots.handles.directories[3], ".config")?;
        let muse = child(&config, "muse")?;
        let settings = Pinned::hold(&muse.file, SETTINGS, settings)?;
        let ledger = Pinned::hold(&roots.handles.directories[0].file, REVIEW, ledger)?;
        Ok(Self { settings, ledger, config, muse })
    }

    fn current(&self) -> bool {
        self.config.revalidate().is_ok() && self.muse.revalidate().is_ok()
            && check_regular(&self.settings.file, self.settings.stamp.0).is_ok()
            && check_regular(&self.ledger.file, self.ledger.stamp.0).is_ok()
    }
}

fn checked_decisions(
    inventory: &PluginInventory, path: &str, settings_bytes: &[u8], ledger: &[u8],
) -> Result<Vec<PluginCapabilityRow>> {
    if !inventory_reviewed(ledger, inventory.revision())? { return Err(Stale); }
    settings(settings_bytes)?;
    let config = map(checked(settings_bytes)?)?;
    let reviews = map(checked(ledger)?)?;
    if config.keys().any(|field| !matches!(field.as_str(),
        "schema_version" | "mcp_servers" | "mcpServers" | "runtime_capabilities"))
        || reviews.keys().any(|field| !matches!(field.as_str(),
            "version" | "plugins" | "pluginMcp" | "pluginHooks" | "mcp" |
            "hooks" | "projects" | "projectMcp"))
    {
        return Err(Unsupported);
    }
    for field in [config.get("runtime_capabilities"), reviews.get("pluginMcp"),
        reviews.get("pluginHooks")].into_iter().flatten()
    {
        map(field.get())?;
    }
    let (rows, withheld) = inventory.rows(settings_bytes, Some(ledger), path)?;
    if withheld != 0 || rows.iter().filter(|row| row.enabled).count() > MAX_ENABLED {
        return Err(Unsupported);
    }
    let mut names = BTreeSet::new();
    for row in &rows {
        if !names.insert(row.stable_id.to_ascii_lowercase())
            || row.definition_hash.is_none() || row.record_hash.is_none()
        {
            return Err(Unsupported);
        }
        // A well-formed rejection without a grant is inert, including after
        // uninstall. A leftover app grant must be revoked before proceeding.
        if !row.enabled {
            if row.grant_present { return Err(Stale); }
            continue;
        }
        if !row.installed || !row.plugin_enabled || !row.grant_present || !row.grant_matches
            || !row.grant_path_matches || row.entry_hash.is_none()
            || row.entry_hash != row.grant_entry_hash || row.record_hash != row.grant_record_hash
        {
            return Err(Stale);
        }
    }
    Ok(rows)
}

pub(in crate::ordinary_profile::native) struct SessionDecisions {
    owner: Arc<SourceRootHandles>,
    revision: String,
    path: String,
    rows: Vec<PluginCapabilityRow>,
    plugins: BTreeSet<String>,
    descriptions: Vec<String>,
    sources: Option<Sources>,
    images: Option<Vec<McpImage>>,
}

impl SessionDecisions {
    pub(in crate::ordinary_profile::native) fn read(
        roots: &OrdinarySourceRoots, inventory: &PluginInventory, settings: Option<&[u8]>,
        ledger: &[u8],
    ) -> Result<Self> {
        if roots.work_controller.is_some() { return Err(Unsupported); }
        roots.revalidate()?;
        let path = settings_path_roots(roots)?;
        let rows = checked_decisions(inventory, &path, settings.unwrap_or(EMPTY_SETTINGS), ledger)?;
        let mut plugins = BTreeSet::new();
        let mut descriptions = Vec::new();
        for row in rows.iter().filter(|r| r.enabled) {
            let (role, risk) = match row.kind {
                "hook" => ("Automatic hook", "Runs under your account. Depending on its event it can see prompts, change tool inputs or approve requests."),
                "mcp_server" => ("Local MCP server", "Runs under your account. It can receive tool inputs and access your files."),
                _ => return Err(Unsupported),
            };
            plugins.insert(row.plugin_id.clone());
            descriptions.push(format!(
                "{role} · {} / {}\n{risk}\n{}\nApproved definition {}",
                row.plugin_id, row.capability_id, row.stable_id,
                row.definition_hash.as_deref().ok_or(Stale)?,
            ));
        }
        let sources = if plugins.is_empty() {
            None
        } else {
            if !cfg!(feature = "standalone-image") { return Err(Unsupported); }
            Some(Sources::hold(roots, settings.ok_or(Stale)?, ledger)?)
        };
        Ok(Self {
            owner: roots.handles.clone(), revision: inventory.revision().to_owned(), path,
            rows, plugins, descriptions, sources, images: None,
        })
    }

    pub(in crate::ordinary_profile::native) fn descriptions(&self) -> &[String] {
        &self.descriptions
    }

    pub(in crate::ordinary_profile::native) fn verify(
        &mut self, roots: &OrdinarySourceRoots, inventory: &PluginInventory,
        image: &VerifiedMuseExecutable, selection: &str, until: Instant,
    ) -> Result<()> {
        // Any interrupted attempt invalidates prior executable evidence.
        self.images = None;
        let until = until.min(Instant::now() + Duration::from_secs(30));
        if Instant::now() >= until || !Arc::ptr_eq(&self.owner, &roots.handles)
            || roots.work_controller.is_some() || self.revision != inventory.revision()
            || self.path != settings_path_roots(roots)?
        {
            return Err(Stale);
        }
        if self.plugins.is_empty() { return Ok(()); }
        let sources = self.sources.as_ref().ok_or(Stale)?;
        let current = || Instant::now() < until && sources.current()
            && roots.revalidate().is_ok() && Instant::now() < until;
        if !current() || !inventory.current(until) { return Err(Stale); }
        let settings = sources.settings.bytes()?;
        let ledger = sources.ledger.bytes()?;
        if checked_decisions(inventory, &self.path, &settings, &ledger)? != self.rows {
            return Err(Stale);
        }
        drop(ledger);
        let env = roots.unbilled_cli_environment()?;
        let mut images = Vec::new();
        for plugin in &self.plugins {
            let output = crate::process::plugin_inventory(
                image, selection, &env, plugin, until, current,
            ).map(Zeroizing::new);
            // A cancelled or changed source invalidates the session even when
            // the child reports failure at the same time.
            if !current() { return Err(Stale); }
            let stdout = output.map_err(|_| Unsupported)?;
            if !current() { return Err(Stale); }
            let native: Value = serde_json::from_str(checked(&stdout)?).map_err(|_| Unsupported)?;
            drop(stdout);
            let result = plugin_inspect::inspect_for_session(
                plugin, &native, &settings, inventory, &self.rows,
            )?;
            if !result.enabled || result.id != *plugin || result.inventory != self.revision {
                return Err(Stale);
            }
            // The parser already rejects extra native approvals. Now require
            // every requested definition and its complete direct command.
            for row in self.rows.iter().filter(|r| r.enabled && r.plugin_id == *plugin) {
                let live = result.rows.iter().find(|r| r.stable == row.stable_id).ok_or(Stale)?;
                if live.decision != Some(true) || live.warning.is_some()
                    || live.command_preview.is_none() || live.source != result.package
                    || row.definition_hash.as_ref() != Some(&live.definition)
                {
                    return Err(Stale);
                }
            }
            let pinned = result.into_images();
            if pinned.is_empty() { return Err(Stale); }
            images.extend(pinned);
        }
        drop(settings);
        if !inventory.current(until) || !image.is_current_for(selection)
            || !images.iter().all(McpImage::current) || !current()
        {
            return Err(Stale);
        }
        self.images = Some(images);
        Ok(())
    }

    pub(in crate::ordinary_profile::native) fn current(&self) -> bool {
        self.plugins.is_empty() || (self.sources.as_ref().is_some_and(Sources::current)
            && self.images.as_ref().is_some_and(|images| {
                !images.is_empty() && images.iter().all(McpImage::current)
            }))
    }
}
