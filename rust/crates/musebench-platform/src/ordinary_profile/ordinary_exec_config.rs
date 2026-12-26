// Reduced branch of src/runtime/configuration-review.mjs. A reviewed idle
// MSP launch is the only caller that can admit project hooks or profile servers.
// Every name below is fixed. Checks never follow redirects or read credential contents.
use super::*;
use super::closed_code_composer::ProjectHook;
use serde_json::Value;

mod project_hooks { include!("ordinary_exec_project_hooks.rs"); }
pub(in crate::ordinary_profile::native) mod project_env { include!("ordinary_exec_environment.rs"); }
pub(in crate::ordinary_profile::native) mod instructions { include!("ordinary_exec_instructions.rs"); }
pub use project_hooks::ReviewedSessionExtensions;
pub(in crate::ordinary_profile::native) use project_hooks::mcp_image::McpImage;
pub(in crate::ordinary_profile::native) mod project_scope { include!("ordinary_exec_project_scope.rs"); }
use project_hooks::HookDocument;

#[derive(Clone, Copy)]
enum BillingAccess {
    Required,
    OfflineDiagnostic,
}

pub(crate) struct ExecConfig {
    billing_access: BillingAccess,
    roots: OrdinarySourceRoots,
    environment: cli_environment::CliEnvironment,
    workspace: OrdinaryModelWorkspace,
    directories: Vec<DirectoryLease>,
    documents: Vec<(File, Identity)>,
    names: Vec<(File, &'static str, Option<bool>)>,
    hooks: Option<HookDocument>,
}

// Metadata only. Even a present credential or an out-of-project file is never opened
// for content when its presence alone disqualifies the reduced configuration.
fn kind(parent: &File, name: &str) -> Result<Option<bool>, ProfileError> {
    #[repr(C)]
    #[derive(Default)]
    struct BasicInformation {
        times: [i64; 4],
        attributes: u32,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryAttributesFile(
            object: *const ObjectAttributes,
            info: *mut BasicInformation,
        ) -> i32;
    }
    let mut name: Vec<u16> = name.encode_utf16().collect();
    let bytes = name.len().checked_mul(2).and_then(|n| u16::try_from(n).ok())
        .ok_or(ProfileError::InvalidRequest)?;
    let mut string = UnicodeString {
        length: bytes,
        maximum_length: bytes,
        buffer: name.as_mut_ptr(),
    };
    let attrs = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(),
        name: &mut string,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        security: std::ptr::null_mut(),
        qos: std::ptr::null_mut(),
    };
    let mut info = BasicInformation::default();
    match unsafe { NtQueryAttributesFile(&attrs, &mut info) } as u32 {
        0 if info.attributes & 0x440 == 0 => Ok(Some(info.attributes & 0x10 != 0)),
        0xc0000034 | 0xc000003a => Ok(None),
        _ => Err(ProfileError::IdentityChanged),
    }
}

fn empty_document(doc: &Value) -> bool {
    doc.as_object().is_some_and(|o| o.is_empty())
}
fn default_settings(doc: &Value) -> bool {
    // Only the original default extension surface is eligible. A configured
    // profile needs its own revision and review authorities before launch.
    let Some(fields) = doc.as_object() else {
        return false;
    };
    !(fields.contains_key("mcpServers") && fields.contains_key("mcp_servers"))
        && fields.iter().all(|(k, v)| match k.as_str() {
            "schema_version" => v.as_u64() == Some(1),
            "mcpServers" | "mcp_servers" | "runtime_capabilities" => empty_document(v),
            _ => false,
        })
}
fn empty_reviews(doc: &Value) -> bool {
    doc.get("version").and_then(Value::as_u64) == Some(1)
        && doc.get("mcp").is_some_and(empty_document)
        && doc.as_object().is_some_and(|fields| {
            fields.iter().all(|(key, value)| match key.as_str() {
                "version" | "mcp" => true,
                "plugins" => value.is_null(),
                "hooks" => value.as_object().is_some_and(|hooks| {
                    hooks
                        .values()
                        .all(|rows| rows.as_array().is_some_and(Vec::is_empty))
                }),
                "projects" | "projectMcp" | "pluginMcp" | "pluginHooks" => empty_document(value),
                _ => false,
            })
        })
}

impl ExecConfig {
    pub(crate) fn acquire(
        roots: &OrdinarySourceRoots,
        workspace: OrdinaryModelWorkspace,
    ) -> Result<Self, ProfileError> {
        Self::acquire_inner(roots, workspace, None, BillingAccess::Required, false)
    }

    pub(crate) fn acquire_saved_chat(
        roots: &OrdinarySourceRoots,
        workspace: OrdinaryModelWorkspace,
    ) -> Result<Self, ProfileError> {
        Self::acquire_inner(roots, workspace, None, BillingAccess::Required, true)
    }

    /// Diagnostic-only config with the same restricted extension and workspace
    /// checks. Holds no billing lease and never opens the protected payer.
    pub(crate) fn acquire_local_diagnostic(
        roots: &OrdinarySourceRoots,
        requested: &str,
    ) -> Result<Self, ProfileError> {
        let workspace = roots.hold_project_workspace(requested)?;
        Self::acquire_inner(roots, workspace, None, BillingAccess::OfflineDiagnostic, false)
    }

    pub(crate) fn acquire_reviewed(
        roots: &OrdinarySourceRoots,
        workspace: OrdinaryModelWorkspace,
        project: &str,
        task: &str,
        hooks: Option<ReviewedSessionExtensions>,
    ) -> Result<Self, ProfileError> {
        if roots.work_controller.is_some() || project.is_empty() || task.is_empty() {
            return Err(ProfileError::InvalidRequest);
        }
        Self::acquire_inner(roots, workspace, Some((project, task, hooks)), BillingAccess::Required, false)
    }

    pub(crate) fn reviewed_hooks(&self) -> &[ProjectHook] {
        self.hooks.as_ref().map(HookDocument::items).unwrap_or_default()
    }

    pub(crate) fn trust_workspace(&self) -> bool {
        self.hooks.as_ref().is_some_and(HookDocument::trust_workspace)
    }

    fn acquire_inner(
        roots: &OrdinarySourceRoots,
        workspace: OrdinaryModelWorkspace,
        reviewed: Option<(&str, &str, Option<ReviewedSessionExtensions>)>,
        billing_access: BillingAccess,
        prepare_saved_chat: bool,
    ) -> Result<Self, ProfileError> {
        match billing_access {
            BillingAccess::Required => roots.check_model_workspace(&workspace)?,
            BillingAccess::OfflineDiagnostic => roots.check_project_workspace(&workspace)?,
        }
        let projects = &roots.handles.directories[1..=2];
        let root = projects
            .iter()
            .find(|parent| {
                if let Some(first) = workspace.held.first() {
                    check_parent(&parent.facts, &first.facts).is_ok()
                } else {
                    normalized_path(&parent.file, 0).ok().as_deref() == workspace.cwd.to_str()
                }
            })
            .ok_or(ProfileError::IdentityChanged)?;
        let ancestor = |file: &File| file.try_clone().map_err(|_| ProfileError::IdentityChanged);
        let mut parents = Vec::new();
        for dir in &roots.profile.chain.directories {
            parents.push((ancestor(&dir.file)?, false));
        }
        parents.push((ancestor(&root.file)?, true));
        for dir in &workspace.held {
            parents.push((ancestor(&dir.file)?, true));
        }
        let environment = match billing_access {
            BillingAccess::Required => roots.cli_environment()?,
            BillingAccess::OfflineDiagnostic => roots.unbilled_cli_environment()?,
        };
        let config_root = ancestor(environment.config_root())?;
        let data_root = ancestor(environment.data_root())?;
        let mut guard = Self {
            billing_access,
            roots: roots.clone(),
            environment,
            workspace,
            directories: Vec::new(),
            documents: Vec::new(),
            names: Vec::new(),
            hooks: None,
        };
        for (depth, (parent, _)) in parents.iter().rev().enumerate() {
            if depth >= 64 {
                return Err(ProfileError::InvalidRequest);
            }
            let marker = kind(parent, ".git")?;
            guard.remember_name(parent, ".git", marker)?;
            if marker.is_some() {
                break;
            }
        }
        let data = &roots.handles.directories[0].file;
        match &reviewed {
            None => guard.file(data, "extension-reviews.json", Some(empty_reviews))?,
            Some((project, task, Some(grant))) => {
                grant.check_opening(roots, &guard.workspace, project, task)?;
            }
            Some((_, _, None)) => {
                // No approval is never a request to auto-enable a saved hook.
                guard.hooks = HookDocument::read(roots, &guard.workspace)?;
                if guard.hooks.as_ref().is_some_and(HookDocument::requires_consent) {
                    return Err(ProfileError::InvalidRequest);
                }
                if guard.hooks.is_none() {
                    guard.remember_name(data, "extension-reviews.json", None)?;
                }
            }
        }
        // The retained billing lease authenticates this protected record and fences changes.
        if matches!(billing_access, BillingAccess::Required) {
            roots.check_cli_billing()?;
        }
        let user_dir = guard.directory(&config_root, &["muse"])?;
        if let Some(config) = &user_dir { guard.file(config, "trust.json", None)?; }
        if let Some((project, task, Some(grant))) = reviewed {
            grant.check_opening(roots, &guard.workspace, project, task)?;
            guard.hooks = Some(grant.into_document());
        }
        if let Some(document) = &guard.hooks {
            // A user-configured subprocess must never inherit the isolated
            // provider credential from a billed CLI environment.
            if document.local_programs() && guard.environment.provider_api_key().is_some() {
                return Err(ProfileError::InvalidRequest);
            }
            if !document.confirm_servers(user_dir.as_ref())? {
                if let Some(config) = &user_dir { guard.remember_name(config, "settings.json", None)?; }
            }
        } else if let Some(config) = &user_dir {
            guard.file(config, "settings.json", Some(default_settings))?;
        }
        // Hold the state root before recording absent plugin paths. Otherwise a
        // first CLI launch would itself invalidate the configuration snapshot.
        if prepare_saved_chat {
            guard.directories.push(guard.environment.saved_chat_state_directory()?);
        }
        let plugins = guard.directory(&data_root, &["muse", "plugins"])?;
        let pinned = match &guard.hooks {
            Some(review) => review.confirm_inventory(plugins.as_ref())?,
            None => false,
        };
        if let Some(plugins) = plugins {
            if !pinned { guard.file(&plugins, "installed.json", None)?; }
            for name in ["marketplaces.json", "default-installs.json"] {
                guard.file(&plugins, name, None)?;
            }
        }
        for (parent, owned) in parents {
            if !owned || !guard.hooks.as_ref().is_some_and(|document| document.covers(&parent)) {
                guard.file(&parent, ".mcp.json", None)?;
            }
            if let Some(muse) = guard.directory(&parent, &[".muse"])? {
                guard.file(&muse, "hooks.json", None)?;
                // An ancestor outside the ordinary project grants no file-content access.
                guard.file(&muse, "settings.json", owned.then_some(default_settings))?;
            }
        }
        guard.revalidate()?;
        Ok(guard)
    }
    fn remember_name(
        &mut self,
        parent: &File,
        name: &'static str,
        expected: Option<bool>,
    ) -> Result<(), ProfileError> {
        self.names.push((
            parent
                .try_clone()
                .map_err(|_| ProfileError::IdentityChanged)?,
            name,
            expected,
        ));
        Ok(())
    }
    fn directory(
        &mut self,
        parent: &File,
        parts: &[&'static str],
    ) -> Result<Option<File>, ProfileError> {
        let mut at = parent
            .try_clone()
            .map_err(|_| ProfileError::IdentityChanged)?;
        for &name in parts {
            let file = match open_render_directory(&at, name, false) {
                Ok(file) => file,
                Err(ProfileError::MissingEntry) => {
                    self.remember_name(&at, name, None)?;
                    return Ok(None);
                }
                Err(error) => return Err(error),
            };
            let directory = DirectoryLease::from_file(file)?;
            check_parent(&observe_root(&at)?, &directory.facts)?;
            at = directory
                .file
                .try_clone()
                .map_err(|_| ProfileError::IdentityChanged)?;
            self.directories.push(directory);
        }
        Ok(Some(at))
    }
    fn file(
        &mut self,
        parent: &File,
        name: &'static str,
        accept: Option<fn(&Value) -> bool>,
    ) -> Result<(), ProfileError> {
        match kind(parent, name)? {
            None => return self.remember_name(parent, name, None),
            Some(true) => return Err(ProfileError::InvalidRequest),
            Some(false) => (),
        }
        let accept = accept.ok_or(ProfileError::InvalidRequest)?;
        let handle = nt_open_shared(Some(parent), name, false, true, Some(1))?;
        let id = file_identity(&handle)?;
        check_regular(&handle, id)?;
        let bytes = Zeroizing::new(bounded_bytes(&handle)?);
        if name == "extension-reviews.json" {
            // Value alone collapses repeated object keys. A duplicate hooks
            // member must never hide a nonempty configuration on this path.
            super::closed_code_composer::SavedCustomize::parse_project_hooks(&bytes, "<none>")
                .map_err(|_| ProfileError::InvalidRequest)?;
        } else if name == "settings.json" {
            // Check duplicate members before the empty/default-only filter below.
            super::closed_code_composer::SavedCustomize::approved_servers(Some(bytes.as_slice()), None)
                .map_err(|_| ProfileError::InvalidRequest)?;
        }
        let doc: Value =
            serde_json::from_slice(&bytes).map_err(|_| ProfileError::InvalidRequest)?;
        if !accept(&doc) {
            return Err(ProfileError::InvalidRequest);
        }
        self.documents.push((handle, id));
        Ok(())
    }
    pub(crate) fn revalidate(&self) -> Result<(), ProfileError> {
        match self.billing_access {
            BillingAccess::Required => self.roots.check_model_workspace(&self.workspace)?,
            BillingAccess::OfflineDiagnostic => self.roots.check_project_workspace(&self.workspace)?,
        }
        if let Some(document) = &self.hooks {
            document.revalidate(&self.roots, &self.workspace)?;
            let settings_dir = match open_render_directory(self.environment.config_root(), "muse", false) {
                Ok(dir) => Some(dir),
                Err(ProfileError::MissingEntry) => None,
                Err(error) => return Err(error),
            };
            document.confirm_servers(settings_dir.as_ref())?;
        }
        self.environment.revalidate()?;
        for directory in &self.directories {
            directory.revalidate()?;
        }
        for (file, id) in &self.documents {
            check_regular(file, *id)?;
        }
        for (parent, name, expected) in &self.names {
            if kind(parent, name)? != *expected {
                return Err(ProfileError::IdentityChanged);
            }
        }
        Ok(())
    }
    pub(crate) fn cwd(&self) -> &Path {
        &self.workspace.cwd
    }
    pub(crate) fn cli(&self) -> &cli_environment::CliEnvironment {
        &self.environment
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn default_exec_configuration_accepts_only_empty_execution_sources() {
        assert!(default_settings(
            &json!({"mcp_servers":{},"runtime_capabilities":{}})
        ));
        assert!(!default_settings(
            &json!({"mcp_servers":{},"mcpServers":{}})
        ));
        assert!(!default_settings(&json!({"mcp_servers":{"external":{}}})));
        assert!(empty_reviews(
            &json!({"version":1,"mcp":{},"plugins":null,"hooks":{}})
        ));
        assert!(!empty_reviews(
            &json!({"version":1,"mcp":{},"hooks":{"workspace":[{}]}})
        ));
    }
    #[test]
    fn directory_relative_presence_checks_observe_new_entries_without_reading_them() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir =
            std::env::temp_dir().join(format!("musebench-exec-source-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let handle = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(0x02000000)
            .open(&dir)
            .unwrap();
        assert_eq!(kind(&handle, "settings.json"), Ok(None));
        let path = dir.join("settings.json");
        std::fs::write(&path, b"{}").unwrap();
        assert_eq!(kind(&handle, "settings.json"), Ok(Some(false)));
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert_eq!(kind(&handle, "settings.json"), Ok(Some(true)));
        std::fs::remove_dir(path).unwrap();
        drop(handle);
        std::fs::remove_dir(dir).unwrap();
    }
}
