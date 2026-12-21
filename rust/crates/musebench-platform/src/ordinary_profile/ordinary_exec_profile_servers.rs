// The CLI loads its own user settings. Keep the original file and every
// approved local executable held throughout the connection. No caller can
// inject environment values, substitute a program or opt into workspace trust.
use super::*;

const SETTINGS: &str = "settings.json";
struct Pinned {
    file: File,
    identity: Identity,
    digest: [u8; 32],
}

pub(super) struct ProfileServers {
    settings: Option<Pinned>,
    pub(super) lines: Vec<String>,
    images: Vec<mcp_image::McpImage>,
}

fn directory(roots: &OrdinarySourceRoots) -> Result<Option<File>, ProfileError> {
    let mut dir = roots.handles.directories[3].file.try_clone()
        .map_err(|_| ProfileError::IdentityChanged)?;
    for name in [".config", "muse"] {
        match open_render_directory(&dir, name, false) {
            Ok(child) => {
                check_parent(&observe_root(&dir)?, &observe_root(&child)?)?;
                dir = child;
            }
            Err(ProfileError::MissingEntry) => return Ok(None),
            Err(e) => return Err(e),
        }
    }
    Ok(Some(dir))
}

fn read(dir: Option<&File>) -> Result<Option<(File, Zeroizing<Vec<u8>>)>, ProfileError> {
    let Some(parent) = dir else { return Ok(None) };
    match kind(parent, SETTINGS)? {
        None => Ok(None),
        Some(true) => Err(ProfileError::InvalidRequest),
        Some(false) => {
            let (file, bytes) = ordinary_discovery_packages::regular(parent, SETTINGS, LIMIT)?;
            Ok(Some((file, Zeroizing::new(bytes))))
        }
    }
}

pub(super) fn allowed_settings(value: &Value) -> bool {
    let Some(map) = value.as_object() else { return false };
    !map.contains_key("mcpServers") || !map.contains_key("mcp_servers")
}

fn checked_settings(bytes: &[u8], verified_decisions: bool) -> Result<(), ProfileError> {
    let settings: Value = serde_json::from_slice(bytes).map_err(|_| ProfileError::InvalidRequest)?;
    if !allowed_settings(&settings) || !settings.as_object().is_some_and(|fields|
        fields.iter().all(|(k,v)| match k.as_str() {
            "schema_version" => v.as_u64() == Some(1),
            "mcp_servers" | "mcpServers" => v.is_object(),
            "runtime_capabilities" => if verified_decisions { v.is_object() } else { PluginInventory::rejections_only(v) },
            _ => false,
        })
    ) { return Err(ProfileError::InvalidRequest); }
    Ok(())
}

fn project_review_error(error: crate::ordinary_profile::ColdComposerError) -> ProfileError {
    use crate::ordinary_profile::ColdComposerError;
    match error {
        ColdComposerError::Stale => ProfileError::IdentityChanged,
        ColdComposerError::Unsupported => ProfileError::InvalidRequest,
        ColdComposerError::Unknown => ProfileError::CreationFailed,
    }
}

impl ProfileServers {
    // With project trust enabled the CLI applies the overlays. Bind the
    // profile file to that single combined revision. Never start an untrusted
    // workspace with the resulting profile-only subset.
    pub(super) fn for_project(
        roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace, expected: &str,
        plugins: Option<&mut installed::Installed>, ledger: &[u8],
    ) -> Result<(Self, ProjectMcp), ProfileError> {
        let dir = directory(roots)?;
        let layer = read(dir.as_ref())?;
        let bytes = layer.as_ref().map(|(_, content)| content.as_slice());
        if let Some(settings) = bytes { checked_settings(settings, plugins.is_some())?; }
        if let Some(plugins) = plugins { plugins.bind(roots, bytes, ledger)?; }
        let project = ProjectMcp::for_session(roots, workspace, bytes, expected,
            std::time::Instant::now() + std::time::Duration::from_secs(5))
            .map_err(project_review_error)?;
        let settings = match layer {
            Some((file, content)) => Some(Pinned {
                identity: file_identity(&file)?, digest: Sha256::digest(content.as_slice()).into(), file,
            }),
            None => None,
        };
        Ok((Self { settings, lines: Vec::new(), images: Vec::new() }, project))
    }

    pub(super) fn local(&self) -> bool { !self.images.is_empty() }

    pub(super) fn review(roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace, approvals: Option<&[u8]>,
        plugins: Option<&mut installed::Installed>,
    ) -> Result<Self, ProfileError> {
        let dir = directory(roots)?;
        let layer = read(dir.as_ref())?;
        let bytes = layer.as_ref().map(|(_, content)| content.as_slice());
        if let Some(settings) = bytes { checked_settings(settings, plugins.is_some())?; }
        if let Some(plugins) = plugins {
            plugins.bind(roots, bytes, approvals.ok_or(ProfileError::InvalidRequest)?)?;
        }
        let enabled = SavedCustomize::approved_servers(bytes, approvals)
            .map_err(|_| ProfileError::InvalidRequest)?;
        if enabled.len() > 32 { return Err(ProfileError::InvalidRequest); }
        let mut lines = Vec::new();
        let mut images = Vec::new();
        let mut remaining = 96usize * 1024;
        for server in enabled {
            if server.name.to_ascii_lowercase().starts_with("musebench_") {
                return Err(ProfileError::InvalidRequest);
            }
            let address = if let Some(program) = server.entry["command"].as_str() {
                if images.len() >= 8 { return Err(ProfileError::InvalidRequest); }
                let image = mcp_image::McpImage::for_server(program, server.entry["cwd"].as_str(), workspace)?;
                let note = format!("Executable SHA-256 {}", image.sha256());
                images.push(image);
                note
            } else {
                let raw = server.entry["url"].as_str().ok_or(ProfileError::InvalidRequest)?;
                let endpoint = url::Url::parse(raw).map_err(|_| ProfileError::InvalidRequest)?;
                if endpoint.scheme() != "https" || endpoint.host_str().is_none()
                    || !endpoint.username().is_empty() || endpoint.password().is_some()
                    || endpoint.query().is_some() || endpoint.fragment().is_some()
                { return Err(ProfileError::InvalidRequest); }
                format!("Remote tools at {}", endpoint.origin().ascii_serialization())
            };
            let definition = serde_json::to_string(&server.entry).map_err(|_| ProfileError::InvalidRequest)?;
            let line = format!("{} · {address}\n{definition}\nConfiguration SHA-256 {}", server.name, server.revision);
            remaining = remaining.checked_sub(line.len()).ok_or(ProfileError::InvalidRequest)?;
            lines.push(line);
        }
        let settings = match layer {
            Some((file, bytes)) => Some(Pinned {
                identity: file_identity(&file)?, digest: Sha256::digest(bytes.as_slice()).into(), file,
            }),
            None => None,
        };
        Ok(Self { settings, lines, images })
    }

    pub(super) fn confirm(&self, dir: Option<&File>) -> Result<(), ProfileError> {
        match (&self.settings, read(dir)?) {
            (None, None) => {}
            (Some(held), Some((now, bytes))) => {
                check_regular(&held.file, held.identity)?;
                check_regular(&now, held.identity)?;
                if <[u8;32]>::from(Sha256::digest(bytes.as_slice())) != held.digest {
                    return Err(ProfileError::IdentityChanged);
                }
            }
            _ => return Err(ProfileError::IdentityChanged),
        }
        if self.images.iter().any(|image| !image.current()) {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(())
    }

    pub(super) fn settings_held(&self) -> bool { self.settings.is_some() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_review_distinguishes_stale_sources_from_unsupported_configuration() {
        use crate::ordinary_profile::ColdComposerError;
        assert_eq!(project_review_error(ColdComposerError::Stale), ProfileError::IdentityChanged);
        assert_eq!(project_review_error(ColdComposerError::Unsupported), ProfileError::InvalidRequest);
        assert_eq!(project_review_error(ColdComposerError::Unknown), ProfileError::CreationFailed);
    }
}
