// Read-only source inventory. The public projection intentionally contains no
// launch arguments, addresses, paths, credentials, revisions or reusable grants.
use super::*;

include!("closed_discovery_readiness.rs");
include!("closed_discovery_executable.rs");
include!("closed_discovery_remote.rs");
include!("closed_discovery_sign_in.rs");
mod vault {use super::*;include!("closed_discovery_vault.rs");}
mod login {use super::*;include!("closed_discovery_login.rs");}
pub use login::{DiscoveryLogin,DiscoveryGrant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveryRow {
    pub name: String,
    pub source: String,
    pub kind: String,
    pub status: String,
    pub grant: String,
    pub oauth: String,
    pub on_demand: Option<SourceReadiness>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscoveryCatalog {
    pub rows: Vec<DiscoveryRow>,
    pub limitations: Vec<String>,
}

const NOT_APPLICABLE: &str = "Not applicable";
const NOT_VERIFIED: &str = "Unverified";

fn display_name(name: &str) -> bool {
    name.len() <= 100
        && !name.is_empty()
        && !sensitive(name)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !matches!(name, "." | "..")
}

// The legacy store is owned by Electron safeStorage. Probe the fixed slot
// only for absence. Never read its bytes or attempt native decryption.
fn oauth_store_absent(owner: &SavedCustomize) -> bool {
    matches!(
        open_relative(
            &owner.roots.handles.directories[0].file,
            "discovery-oauth.bin",
            false,
            true
        ),
        Err(ProfileError::MissingEntry)
    )
}

fn chat_bindings(owner: &SavedCustomize, until: Instant) -> Result<Option<BTreeSet<String>>> {
    let Some(g) = &owner.guidance else {
        return Ok(Some(BTreeSet::new()));
    };
    let Some(task) = g.task.as_deref() else {
        return Ok(Some(BTreeSet::new()));
    };
    let root = project_key(g)?;
    let (id, stamp, epoch, refs) = read_closed_db(&owner.roots, until, |db| {
        let text: Option<String> = db.query_row(
            "SELECT json_extract(json,'$.nativeSession') FROM tasks
             WHERE id=?1 AND length(CAST(json AS BLOB))<=?2",
            params![task, MEMBERS_LIMIT],
            |row| row.get(0),
        )?;
        let Some(session) = text else {
            return Ok(Some(BTreeSet::new()));
        };
        let Ok(session) = serde_json::from_str::<Value>(&session) else {
            return Ok(None);
        };
        Ok(SavedExecLinkReview::saved_binding_names(&session, root))
    })?;
    if id != g.file || stamp != g.stamp || epoch != g.epoch {
        return Err(Stale);
    }
    Ok(refs)
}

fn profile_oauth(
    server: &ServerRow,
    references: Option<&BTreeSet<String>>,
    absent: bool,
) -> &'static str {
    if server.transport == "stdio" {
        return NOT_APPLICABLE;
    }
    if references.is_some_and(|names| names.contains(&server.name)) {
        return if absent {
            "Saved chat refers to a binding. No protected store was found."
        } else {
            "Saved chat refers to a binding. Current sign-in unverified."
        };
    }
    if server.transport != "streamable-http" {
        return NOT_VERIFIED;
    }
    if absent {
        "No protected store found"
    } else {
        "Sign-in and binding unverified"
    }
}

#[derive(Default)]
struct PluginSources {
    names: BTreeSet<String>,
    uncertain: bool,
    rows: Vec<DiscoveryRow>,
    omitted: usize,
}

fn append_names(names: &mut BTreeSet<String>, entries: &Value) -> Result<()> {
    let map = entries.as_object().ok_or(Unsupported)?;
    if names.len() + map.len() > MAX_SERVERS {
        return Err(Unsupported);
    }
    for name in map.keys() {
        if !display_name(name) || !names.insert(name.clone()) {
            return Err(Unsupported);
        }
    }
    Ok(())
}

// Manifest paths are keys into files already held by the verified package
// inventory. Neither manifest content nor a plugin-supplied path opens a file.
fn manifest_names(
    inventory: &PluginInventory,
    id: &str,
    until: Instant,
) -> Result<BTreeSet<String>> {
    let (record, _) = inventory.record(id).ok_or(Stale)?;
    let family = match record.get("manifest_family") {
        None | Some(Value::Null) => "muse",
        Some(family) => family.as_str().ok_or(Unsupported)?,
    };
    let mut names = BTreeSet::new();
    let path = match family {
        "muse" | "native" => ".muse-plugin/plugin.json",
        "claude" | "claude-compatible" => ".claude-plugin/plugin.json",
        "codex" | "codex-compatible" => ".codex-plugin/plugin.json",
        _ => return Err(Unsupported),
    };
    let manifest = inventory.source_json(id, path)?;
    if matches!(family, "muse" | "native") {
        if manifest.get("mcpServers").is_some()
            || !manifest["capabilities"].is_null() && !manifest["capabilities"].is_object()
        {
            return Err(Unsupported);
        }
        let declarations = &manifest["capabilities"]["mcp_servers"];
        if !declarations.is_null() {
            let entries = declarations
                .as_array()
                .filter(|v| v.len() <= 100)
                .ok_or(Unsupported)?;
            for entry in entries {
                let name = entry["id"]
                    .as_str()
                    .filter(|s| display_name(s))
                    .ok_or(Unsupported)?;
                if !names.insert(name.to_owned()) {
                    return Err(Unsupported);
                }
            }
        }
        return Ok(names);
    }
    let mut inspected = BTreeSet::new();
    let mut from_file = |names: &mut BTreeSet<String>, relative: &str| -> Result<()> {
        if Instant::now() >= until {
            return Err(Stale);
        }
        let relative = relative.replace('\\', "/");
        let member = relative.strip_prefix("./").unwrap_or(&relative);
        if member.len() > 4096
            || !member
                .split('/')
                .all(ordinary_discovery_packages::safe_part)
        {
            return Err(Unsupported);
        }
        if !inspected.insert(member.to_owned()) {
            return Ok(());
        }
        let document = inventory.source_json(id, member)?;
        append_names(names, &document["mcpServers"])
    };
    match manifest.get("mcpServers") {
        None => {}
        Some(Value::Object(_)) => append_names(&mut names, &manifest["mcpServers"])?,
        Some(Value::String(file)) => from_file(&mut names, file)?,
        Some(Value::Array(files)) if files.len() <= 16 => {
            for file in files {
                from_file(&mut names, file.as_str().ok_or(Unsupported)?)?;
            }
        }
        _ => return Err(Unsupported),
    }
    if inventory.has_source(id, ".mcp.json") {
        from_file(&mut names, ".mcp.json")?;
    }
    Ok(names)
}

fn plugin_grant(row: &PluginCapabilityRow) -> &'static str {
    if row.grant_matches {
        "Grant matches the saved decision and package"
    } else if row.grant_present {
        "Saved grant does not match"
    } else {
        "No saved grant"
    }
}

impl PluginSources {
    fn add(&mut self, row: DiscoveryRow) {
        if self.rows.len() < MAX_SERVERS {
            self.rows.push(row);
        } else {
            self.omitted += 1;
        }
    }

    fn read(view: &PluginCapabilityReview, until: Instant) -> Result<Self> {
        let mut out = Self {
            omitted: view.withheld,
            uncertain: view.withheld > 0,
            ..Self::default()
        };
        let mut decisions: BTreeMap<_, _> = view
            .rows
            .iter()
            .filter(|r| r.kind == "mcp_server")
            .map(|r| ((r.plugin_id.clone(), r.capability_id.clone()), r))
            .collect();
        for (id, (_, _, enabled)) in view.inventory.packages()? {
            if Instant::now() >= until {
                return Err(Stale);
            }
            if !PluginInventory::display_part(&id) {
                out.uncertain |= enabled;
                out.omitted += 1;
                continue;
            }
            let declarations = if enabled {
                match manifest_names(&view.inventory, &id, until) {
                    Ok(names) => Some(names),
                    Err(Unsupported) => None,
                    Err(err) => return Err(err),
                }
            } else {
                None
            };
            let status = match (&declarations, enabled) {
                (None, false) => "Disabled in inventory",
                (None, true) => {
                    out.uncertain = true;
                    "Enabled in inventory. MCP declarations could not be verified."
                }
                (Some(_), _) => "Enabled in inventory",
            };
            out.add(DiscoveryRow {
                on_demand: None,
                name: id.clone(),
                source: "Plugin".into(),
                kind: "Installed plugin".into(),
                status: status.into(),
                grant: if view.inventory_approved() {
                    "Inventory approval matches"
                } else {
                    "Inventory unapproved"
                }
                .into(),
                oauth: NOT_APPLICABLE.into(),
            });
            for name in declarations.into_iter().flatten() {
                out.names.insert(name.to_ascii_lowercase());
                let decision = decisions.remove(&(id.clone(), name.clone()));
                out.add(DiscoveryRow {
                    on_demand: None,
                    name: format!("{id} / {name}"),
                    source: "Plugin".into(),
                    kind: "MCP".into(),
                    status: match decision {
                        Some(row) if row.enabled => "Declared. Saved decision enabled.",
                        Some(row) if row.definition_hash.is_some() => {
                            "Declared. Saved decision disabled."
                        }
                        _ => "Declared. No verified execution decision.",
                    }
                    .into(),
                    grant: decision
                        .map(plugin_grant)
                        .unwrap_or("No verified grant")
                        .into(),
                    oauth: NOT_APPLICABLE.into(),
                });
            }
        }
        // Keep orphaned and disabled decisions visible, without treating them as
        // declarations from the current package.
        for row in decisions.into_values() {
            out.add(DiscoveryRow {
                on_demand: None,
                name: format!("{} / {}", row.plugin_id, row.capability_id),
                source: "Plugin".into(),
                kind: "MCP".into(),
                status: if !row.installed {
                    "Saved decision. Plugin missing."
                } else if !row.plugin_enabled {
                    "Saved decision. Plugin disabled."
                } else {
                    "Saved decision. Declaration unverified."
                }
                .into(),
                grant: plugin_grant(row).into(),
                oauth: NOT_APPLICABLE.into(),
            });
        }
        Ok(out)
    }
}

fn overlay_kind(entry: &Value) -> &'static str {
    let transport = entry.get("type").or_else(|| entry.get("transport"));
    if entry.get("type").is_some() && entry.get("transport").is_some() {
        return "unknown";
    }
    match (entry.get("command"), entry.get("url")) {
        (Some(Value::String(command)), None)
            if !command.is_empty() && transport.is_none_or(|v| v == "stdio") =>
        {
            "stdio"
        }
        (None, Some(Value::String(url)))
            if !url.is_empty()
                && transport.is_none_or(|v| v == "streamable-http" || v == "streamable_http") =>
        {
            "streamable-http"
        }
        _ => "unknown",
    }
}

impl DiscoveryCatalog {
    fn overlays(&mut self, layers: &Layers, project: Option<&ProjectMcpReview>) -> Result<()> {
        let mut files = layers._files.iter();
        let mut shown = 0;
        let mut omitted = 0;
        for (index, (_, overlay, config)) in layers.stamps.iter().enumerate() {
            let depth = layers.stamps.len() - index - 1;
            for (stamp, canonical) in [(overlay, true), (config, false)] {
                let Some(stamp) = stamp else { continue };
                let file = files
                    .next()
                    .filter(|file| file.stamp == *stamp)
                    .ok_or(Stale)?;
                let bytes = file
                    .bytes
                    .strip_prefix(&[239, 187, 191])
                    .unwrap_or(&file.bytes);
                let (_, entries) = settings(bytes)?;
                let grant = match project {
                    Some(review) if canonical && review.includes_overlay(&file._held)? => {
                        if review.reviewed() {
                            "Combined project approval matches"
                        } else {
                            "No matching combined project approval"
                        }
                    }
                    _ if canonical => "Combined approval unverified",
                    _ => "Outside combined project approval",
                };
                let location = if canonical {
                    ".mcp.json"
                } else {
                    ".muse/settings.json"
                };
                for (name, raw) in entries {
                    if shown == MAX_SERVERS || !display_name(&name) {
                        omitted += 1;
                        continue;
                    }
                    let entry: Value = serde_json::from_str(raw.get()).map_err(|_| Unsupported)?;
                    let state = match entry.get("enabled") {
                        Some(Value::Bool(true)) => "declared enabled",
                        Some(Value::Bool(false)) => "declared disabled",
                        _ => "declaration only",
                    };
                    let status = match depth {
                        0 => format!("{location} · {state}"),
                        1 => format!("{location} · parent folder · {state}"),
                        _ => format!("{location} · {depth} levels above project · {state}"),
                    };
                    self.rows.push(DiscoveryRow {
                        on_demand: None,
                        name,
                        source: if depth == 0 { "Project" } else { "Ancestor" }.into(),
                        kind: overlay_kind(&entry).into(),
                        status,
                        grant: grant.into(),
                        oauth: NOT_APPLICABLE.into(),
                    });
                    shown += 1;
                }
            }
        }
        if files.next().is_some() {
            return Err(Stale);
        }
        if omitted > 0 {
            self.limitations.push(format!(
                "{omitted} project declarations were withheld or exceeded the display limit."
            ));
        }
        Ok(())
    }
}

impl SavedCustomize {
    pub fn review_discovery(&self, until: Instant) -> Result<DiscoveryCatalog> {
        if self.uncertain || Instant::now() >= until {
            return Err(Stale);
        }
        // Hold all present settings and overlays while reading the separately
        // reviewed inputs. Recheck absence, identities and selection at publication.
        let sources = Snapshot::read(self, until)?;
        let stamp = sources.stamp();
        if self.guidance.is_some()
            && (stamp.reviews.map(|v| v.0) != self.slot_identity
                || stamp.reviews.map(|v| v.1) != self.slot)
        {
            return Err(Stale);
        }
        let mut catalog = DiscoveryCatalog::default();
        let project = if stamp
            .overlays
            .iter()
            .any(|(_, overlay, _)| overlay.is_some())
        {
            match self.review_project_mcp(until) {
                Ok(review) => Some(review),
                Err(Unsupported) => {
                    catalog.limitations.push(
                        "Combined project approval could not be checked for these overlays.".into(),
                    );
                    None
                }
                Err(err) => return Err(err),
            }
        } else {
            None
        };
        let permissions = match self.review_plugin_capabilities(until) {
            Ok(view) => Some(view),
            Err(Unsupported) => {
                catalog
                    .limitations
                    .push("Installed plugins and their grants could not be verified.".into());
                None
            }
            Err(err) => return Err(err),
        };
        let plugins = match &permissions {
            Some(view) => PluginSources::read(view, until)?,
            None => PluginSources {
                uncertain: true,
                ..PluginSources::default()
            },
        };
        let refs = chat_bindings(self, until)?;
        self.server_scope(until, |selection| {
            if let Some(view) = &permissions {
                if view.selection != *selection || view.source.dirs != stamp.dirs
                    || view.source.settings != stamp.settings || view.source.reviews != stamp.reviews
                { return Err(Stale); }
            }
            let profile = sources.catalog(self, selection)?;
            let remote = profile.rows.iter().any(|r| r.transport != "stdio");
            let absent = remote && oauth_store_absent(self);
            let names = SourceNames::inspect(&sources, &plugins)?;
            if profile.withheld > 0 {
                catalog.limitations.push(format!("{} profile entries could not be displayed safely.", profile.withheld));
            }
            if plugins.omitted > 0 {
                catalog.limitations.push(format!("{} plugin entries were withheld or exceeded the display limit.", plugins.omitted));
            }
            if plugins.uncertain {
                catalog.limitations.push("Some plugin source names are unknown. Conflicts may be missing.".into());
            }
            if !names.gateway_conflicts.is_empty() {
                catalog.limitations.push("An existing source uses the reserved on-demand gateway name.".into());
            }
            if remote && refs.is_none() {
                catalog.limitations.push("Saved sign-in references could not be verified for this chat.".into());
            }
            let executable_scope = permissions.as_ref()
                .map(|view| ExecutableScope::capture(self, &profile, view))
                .transpose()?.flatten().map(Arc::new);
            for (index, row) in profile.rows.iter().enumerate() {
                let on_demand = if row.enabled { None } else {
                    let mut review = names.readiness(row, &profile, self.guidance.is_some())?;
                    review.bind_executable(executable_scope.as_ref(), index, row);
                    review.bind_remote(executable_scope.as_ref(),index,row,absent,refs.as_ref());
                    Some(review)
                };
                let grant = if !row.supported { "Definition unverified" }
                    else if row.approved { "Exact definition approved" }
                    else { "No matching approval" };
                let mut status = if !row.supported && !row.enabled { "Direct server disabled · unsupported definition".to_owned() }
                    else if !row.supported { "Unsupported definition".to_owned() }
                    else if row.enabled { "Direct server enabled".to_owned() }
                    else { "Direct server disabled".to_owned() };
                let key = row.name.to_ascii_lowercase();
                if sources.layers.names.contains(&key) { status.push_str(" · project name conflict"); }
                else if row.conflicted { status.push_str(" · reserved or duplicate name"); }
                if plugins.names.contains(&key) { status.push_str(" · plugin name conflict"); }
                let oauth = profile_oauth(row, refs.as_ref(), absent);
                catalog.rows.push(DiscoveryRow {
                    name: row.name.clone(), source: "Profile".into(), kind: row.transport.into(),
                    status, grant: grant.into(), oauth: oauth.into(), on_demand,
                });
            }
            catalog.overlays(&sources.layers, project.as_ref())?;
            if self.guidance.is_some() {
                catalog.limitations.push("Only project and ancestor files inside the approved workspace roots are included. Individual declarations may be overridden.".into());
            } else {
                catalog.limitations.push("No project selected. Project and ancestor declarations were skipped.".into());
            }
            catalog.rows.extend(plugins.rows);
            if let Some(view) = &permissions { view.current(self, until)?; }
            if let Some(review) = &project { review.current(self, until)?; }
            if remote && absent != oauth_store_absent(self) { return Err(Stale); }
            sources.unchanged(self, selection, until)?;
            Ok(catalog)
        })
    }
}
