use super::*;
use crate::ordinary_profile::native::closed_code_composer::{PluginInventory, ProjectMcp, SavedCustomize, msp_session::ExtensionOpening};
use sha2::{Digest, Sha256};
use super::instructions::InstructionFiles;
pub(super) mod mcp_image { include!("ordinary_exec_mcp_image.rs"); }
mod servers { include!("ordinary_exec_profile_servers.rs"); }
mod installed { include!("ordinary_exec_inventory.rs"); }

const SLOT: &str = "extension-reviews.json";
// The same document bound used by Customize. The generic ExecConfig path
// retains its original, smaller default-only limit.
const LIMIT: usize = 1024 * 1024;

/// A single-use handoff. The caller can display the commands but cannot
/// replace them, change their destination or construct a grant from JSON.
pub struct ReviewedSessionExtensions {
    opening: ExtensionOpening,
    document: HookDocument,
}

impl ReviewedSessionExtensions {
    pub fn items(&self) -> &[ProjectHook] {
        self.document.items()
    }

    /// Only strictly parsed, individually approved settings are eligible.
    pub fn server_descriptions(&self) -> &[String] {
        if let Some(project) = &self.document.project { return project.descriptions(); }
        &self.document.servers.lines
    }

    pub fn needs_project_trust(&self) -> bool { self.document.project.is_some() }

    pub fn inventory_descriptions(&self) -> &[String] {
        self.document.plugins.as_ref().map_or(&[], |p| p.descriptions.as_slice())
    }
    pub fn permission_descriptions(&self) -> &[String] {
        self.document.plugins.as_ref().map_or(&[], |p| p.permissions())
    }

    pub(crate) fn verify_plugin_programs(
        &mut self, roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace,
        project: &str, task: &str, image: &crate::windows_services::VerifiedMuseExecutable,
        selection: &str, deadline: std::time::Instant,
    ) -> Result<(), ProfileError> {
        self.check_opening(roots, workspace, project, task)?;
        if let Some(installed) = &mut self.document.plugins {
            installed.verify(roots, image, selection, deadline)?;
        }
        Ok(())
    }

    pub fn project_instructions(&self) -> Option<(&str, &str, &[(String, String)])> {
        if let Some(project) = &self.document.project {
            return Some((&self.document.key, project.revision(), project.files()));
        }
        let files = self.document.instructions.as_ref()?;
        Some((&self.document.key, files.fingerprint(), files.files()))
    }

    pub fn uses_project_instructions(&self) -> bool { self.document.trust_workspace() }

    /// A saved project fingerprint alone never opts this connection into trust.
    pub fn use_project_instructions(&mut self, enable: bool) {
        self.document.trust = enable && (self.document.instructions.is_some() || self.document.project.is_some());
    }

    pub(in crate::ordinary_profile::native) fn read(
        roots: &OrdinarySourceRoots,
        workspace: &OrdinaryModelWorkspace,
        opening: ExtensionOpening,
    ) -> Result<Option<Self>, ProfileError> {
        let Some(document) = HookDocument::read(roots, workspace)? else { return Ok(None) };
        if !document.requires_consent() { return Ok(None); }
        Ok(Some(Self { opening, document }))
    }

    pub(super) fn check_opening(
        &self,
        roots: &OrdinarySourceRoots,
        workspace: &OrdinaryModelWorkspace,
        project: &str,
        task: &str,
    ) -> Result<(), ProfileError> {
        if self.needs_project_trust() && !self.uses_project_instructions() {
            return Err(ProfileError::InvalidRequest);
        }
        self.opening.verify(roots, workspace, project, task)
            .map_err(|_| ProfileError::IdentityChanged)
    }

    pub(super) fn into_document(mut self) -> HookDocument {
        if !self.document.trust_workspace() {
            // Leaving workspace trust off must not hold a read lock on the
            // project's instruction files throughout the chat.
            self.document.instructions = None;
        }
        self.document
    }
}

pub(super) struct HookDocument {
    key: String,
    directory: Identity,
    slot: Option<ReviewSlot>,
    items: Vec<ProjectHook>,
    servers: servers::ProfileServers,
    plugins: Option<installed::Installed>,
    instructions: Option<InstructionFiles>,
    project: Option<ProjectMcp>,
    trust: bool,
}

struct ReviewSlot {
    file: File,
    identity: Identity,
    digest: [u8; 32],
}

fn location(
    roots: &OrdinarySourceRoots,
    workspace: &OrdinaryModelWorkspace,
) -> Result<(String, Identity), ProfileError> {
    roots.check_project_workspace(workspace)?;
    let directory = workspace.held.last().ok_or(ProfileError::IdentityChanged)?;
    let actual = normalized_path(&directory.file, 0)?;
    if workspace.cwd.to_str() != Some(actual.as_str()) {
        return Err(ProfileError::IdentityChanged);
    }
    let key = actual.strip_prefix(r"\\?\").ok_or(ProfileError::InvalidRequest)?;
    Ok((key.to_owned(), directory.facts.identity))
}

fn active_hooks(bytes: &[u8], key: &str) -> Result<(Vec<ProjectHook>, Value, Option<String>, Option<String>, bool), ProfileError> {
    // The Customize parser rejects duplicate JSON members and validates even
    // disabled commands. Only its normalized, ordered, enabled rows can run.
    let hooks = SavedCustomize::parse_project_hooks(bytes, key)
        .map_err(|_| ProfileError::InvalidRequest)?;
    let mut document: Value = serde_json::from_slice(bytes).map_err(|_| ProfileError::InvalidRequest)?;
    let fields = document.as_object_mut().ok_or(ProfileError::InvalidRequest)?;
    if let Some(projects) = fields.remove("hooks") {
        let projects = projects.as_object().ok_or(ProfileError::InvalidRequest)?;
        for (other, rows) in projects {
            let rows = rows.as_array().ok_or(ProfileError::InvalidRequest)?;
            if other == key { continue; }
            // Never fold an alternative drive spelling into an approval.
            // Reject ambiguous aliases without opening another project's files.
            if other.encode_utf16().count() > MAX_PATH_UNITS || same_path(other, key) || rows.len() > 6 {
                return Err(ProfileError::InvalidRequest);
            }
            if !rows.is_empty() {
                let (_, parts) = validated_parts(Path::new(other))?;
                if parts.iter().any(|part| part.as_bytes().windows(2)
                    .any(|w| w[0] == b'~' && w[1].is_ascii_digit()))
                {
                    return Err(ProfileError::InvalidRequest);
                }
            }
        }
    }
    // The separately pinned settings reader verifies each MCP decision
    // against the original JSON. Keep every other restriction in force.
    if !fields.get("mcp").is_some_and(Value::is_object) { return Err(ProfileError::InvalidRequest); }
    fields.insert("mcp".into(), serde_json::json!({}));
    let inventory = fields.remove("plugins").unwrap_or(Value::Null);
    // These groups are checked in full against the original bytes by
    // SessionDecisions. Never accept them on an inventory-free path.
    let mut has_decisions = false;
    for group in ["pluginHooks", "pluginMcp"] {
        if let Some(value) = fields.remove(group) {
            has_decisions |= !value.as_object().ok_or(ProfileError::InvalidRequest)?.is_empty();
        }
    }
    let mut fingerprint = None;
    let mut mcp_revision = None;
    for (group, selected) in [("projects", &mut fingerprint), ("projectMcp", &mut mcp_revision)] {
        let Some(projects) = fields.remove(group) else { continue; };
        for (project, digest) in projects.as_object().ok_or(ProfileError::InvalidRequest)? {
            let hash = digest.as_str().filter(|s| s.len() == 64 &&
                s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
                .ok_or(ProfileError::InvalidRequest)?;
            if project == key { *selected = Some(hash.to_owned()); }
            else if project.encode_utf16().count() > MAX_PATH_UNITS || same_path(project, key) {
                return Err(ProfileError::InvalidRequest);
            }
        }
    }
    if !empty_reviews(&document) { return Err(ProfileError::InvalidRequest); }
    Ok((hooks.into_iter().filter(|item| item.enabled).collect(), inventory, fingerprint, mcp_revision, has_decisions))
}

impl HookDocument {
    pub(super) fn read(
        roots: &OrdinarySourceRoots,
        workspace: &OrdinaryModelWorkspace,
    ) -> Result<Option<Self>, ProfileError> {
        if roots.work_controller.is_some() { return Err(ProfileError::InvalidRequest); }
        let data = &roots.handles.directories[0].file;
        match kind(data, SLOT)? {
            None => {
                // A profile can contain disabled servers before the first review.
                // A missing ledger provides no grants, even for an enabled
                // definition that happens to match another profile.
                let servers = servers::ProfileServers::review(roots, workspace, None, None)?;
                if !servers.settings_held() { return Ok(None); }
                let (key, directory) = location(roots, workspace)?;
                return Ok(Some(Self {
                    key, directory, slot: None, items: Vec::new(), servers, plugins: None,
                    instructions: None, project: None, trust: false,
                }));
            }
            Some(true) => return Err(ProfileError::InvalidRequest),
            Some(false) => (),
        }
        let (key, directory) = location(roots, workspace)?;
        // Keep a read-only, share-read-only handle across the user review and
        // process lifetime. A writer or reparse point cannot become the source.
        let (file, bytes) = ordinary_discovery_packages::regular(data, SLOT, LIMIT)?;
        let bytes = Zeroizing::new(bytes);
        let identity = file_identity(&file)?;
        let (items, expected, fingerprint, mcp_revision, has_decisions) = active_hooks(&bytes, &key)?;
        let instructions = if let Some(hash) = fingerprint.filter(|_| mcp_revision.is_none()) {
            let files = InstructionFiles::read(roots, workspace,
                std::time::Instant::now() + std::time::Duration::from_secs(4))?;
            if files.files().is_empty() || files.fingerprint() != hash {
                return Err(ProfileError::IdentityChanged);
            }
            Some(files)
        } else { None };
        let mut plugins = installed::Installed::read(roots, &expected)?;
        if has_decisions && plugins.is_none() { return Err(ProfileError::InvalidRequest); }
        let (servers, project) = if let Some(expected) = mcp_revision {
            let (servers, project) = servers::ProfileServers::for_project(roots, workspace, &expected, plugins.as_mut(), &bytes)?;
            (servers, Some(project))
        } else {
            (servers::ProfileServers::review(roots, workspace, Some(bytes.as_slice()), plugins.as_mut())?, None)
        };
        let digest = Sha256::digest(bytes.as_slice()).into();
        check_regular(&file, identity)?;
        let slot = Some(ReviewSlot { file, identity, digest });
        Ok(Some(Self { key, directory, slot, items, servers, plugins, instructions, project, trust: false }))
    }

    pub(super) fn items(&self) -> &[ProjectHook] { &self.items }

    pub(super) fn requires_consent(&self) -> bool {
        !self.items.is_empty() || !self.servers.lines.is_empty() || self.plugins.is_some()
            || self.instructions.is_some() || self.project.is_some()
    }
    pub(super) fn trust_workspace(&self) -> bool {
        cfg!(feature = "standalone-image") && self.trust && (self.instructions.is_some() || self.project.is_some())
    }
    pub(super) fn project_environment_stamp(&self) -> Option<[u8;32]> {
        self.project.as_ref().map(ProjectMcp::environment)
    }
    pub(super) fn covers(&self, parent: &File) -> bool {
        self.trust_workspace() && self.project.as_ref().is_some_and(|project| project.covers(parent))
    }
    pub(super) fn local_programs(&self) -> bool {
        !self.items.is_empty() || self.servers.local() || self.project.as_ref().is_some_and(ProjectMcp::local)
            || self.plugins.as_ref().is_some_and(|p| !p.permissions().is_empty())
    }
    pub(super) fn confirm_inventory(&self, directory: Option<&File>) -> Result<bool, ProfileError> {
        let Some(plugins) = &self.plugins else { return Ok(false) };
        plugins.confirm(directory.ok_or(ProfileError::IdentityChanged)?)?;
        Ok(true)
    }
    pub(super) fn confirm_servers(&self, dir: Option<&File>) -> Result<bool, ProfileError> {
        self.servers.confirm(dir)?;
        Ok(self.servers.settings_held())
    }

    pub(super) fn revalidate(
        &self,
        roots: &OrdinarySourceRoots,
        workspace: &OrdinaryModelWorkspace,
    ) -> Result<(), ProfileError> {
        let (key, directory) = location(roots, workspace)?;
        if directory != self.directory || key != self.key {
            return Err(ProfileError::IdentityChanged);
        }
        if let Some(plugins) = &self.plugins { plugins.current()?; }
        if let Some(project) = &self.project {
            if !self.trust_workspace() { return Err(ProfileError::InvalidRequest); }
            project.current(roots, workspace, std::time::Instant::now() + std::time::Duration::from_secs(2))?;
        } else if self.trust_workspace() {
            self.instructions.as_ref().ok_or(ProfileError::InvalidRequest)?.current(
                roots, workspace, std::time::Instant::now() + std::time::Duration::from_secs(2),
            )?;
        }
        let data = &roots.handles.directories[0].file;
        let Some(slot) = &self.slot else {
            return match kind(data, SLOT)? {
                None => Ok(()),
                Some(_) => Err(ProfileError::IdentityChanged),
            };
        };
        check_regular(&slot.file, slot.identity)?;
        let (current, bytes) = ordinary_discovery_packages::regular(data, SLOT, LIMIT)?;
        let bytes = Zeroizing::new(bytes);
        check_regular(&current, slot.identity)?;
        let digest: [u8; 32] = Sha256::digest(bytes.as_slice()).into();
        if digest != slot.digest { return Err(ProfileError::IdentityChanged); }
        Ok(())
    }
}
