use super::*;

/// All private environment locations come from the same ordinary CLI root.
/// Retain each ancestor and directory until its supervised child is reaped.
pub(crate) struct CliEnvironment {
    home: PathBuf,
    billing: Option<native_billing::BillingLease>,
    root: DirectoryLease,
    roaming: DirectoryLease,
    local: DirectoryLease,
    config: DirectoryLease,
    dot_local: DirectoryLease,
    data: DirectoryLease,
    cache: DirectoryLease,
    temp: DirectoryLease,
}

fn child(parent: &DirectoryLease, name: &str) -> Result<DirectoryLease, ProfileError> {
    let file = match open_render_directory(&parent.file, name, false) {
        Ok(file) => file,
        Err(ProfileError::MissingEntry) => match open_render_directory(&parent.file, name, true) {
            Err(ProfileError::Collision) => open_render_directory(&parent.file, name, false)?,
            result => result?,
        },
        Err(e) => return Err(e),
    };
    let lease = DirectoryLease::from_file(file)?;
    check_parent(&parent.facts, &lease.facts)?;
    Ok(lease)
}

impl OrdinarySourceRoots {
    /// Default CLI payer is selected by the original controller only on ENOENT.
    /// A saved or unreadable protected selection belongs to its credential owner.
    pub(crate) fn check_default_cli_billing(&self) -> Result<(), ProfileError> {
        self.revalidate()?;
        match open_relative(self.controller_directory(), "code-billing.bin", false, true) {
            Err(ProfileError::MissingEntry) => Ok(()),
            _ => Err(ProfileError::InvalidRequest),
        }
    }

    /// Finance predictions never inherit another project's workspace.
    pub(crate) fn finance_question_workspace(&self) -> Result<OrdinaryModelWorkspace, ProfileError> {
        self.revalidate()?;
        let directory = child(&self.handles.directories[1], "finance-questions")?;
        let cwd = PathBuf::from(normalized_path(&directory.file, 0)?);
        let workspace = OrdinaryModelWorkspace { cwd, held: vec![directory] };
        self.check_model_workspace(&workspace)?;
        Ok(workspace)
    }

    pub(crate) fn cli_environment(&self) -> Result<CliEnvironment, ProfileError> {
        let billing=self.billing_lease()?;
        let mut environment=self.unbilled_cli_environment()?;
        environment.billing=Some(billing);
        environment.revalidate()?;
        Ok(environment)
    }
    // A preview must not populate the CLI's own .local tree after the
    // source review observed it absent. Keep its private environment apart
    // from the Muse home and from other executable / definition pairs.
    pub(crate) fn discovery_environment(&self, image:&str, revision:&str)->Result<CliEnvironment,ProfileError>{
        use sha2::{Digest,Sha256};
        self.revalidate()?;
        let key=Sha256::digest(format!("catalog-v1/{image}/{revision}"));
        let home=child(&self.handles.directories[3], &format!("catalog-{key:x}"))?;
        let env=CliEnvironment::open(home.file.try_clone().map_err(|_|ProfileError::IdentityChanged)?)?;
        self.revalidate()?;
        Ok(env)
    }

    pub(crate) fn unbilled_cli_environment(&self) -> Result<CliEnvironment, ProfileError> {
        self.revalidate()?;
        let env = CliEnvironment::open(
            self.handles.directories[3]
                .file
                .try_clone()
                .map_err(|_| ProfileError::IdentityChanged)?,
        )?;
        self.revalidate()?;
        Ok(env)
    }
}
impl CliEnvironment {
    fn open(file: File) -> Result<Self, ProfileError> {
        let root = DirectoryLease::from_file(file)?;
        let path = normalized_path(&root.file, 0)?;
        let home = path
            .strip_prefix(r"\\?\")
            .ok_or(ProfileError::InvalidRequest)?;
        if home.as_bytes().get(1..3) != Some(b":\\") || !home.as_bytes()[0].is_ascii_alphabetic() {
            return Err(ProfileError::InvalidRequest);
        }
        let roaming = child(&root, "Roaming")?;
        let local = child(&root, "Local")?;
        let config = child(&root, ".config")?;
        let dot_local = child(&root, ".local")?;
        let data = child(&dot_local, "share")?;
        let cache = child(&root, ".cache")?;
        let temp = child(&root, "temp")?;
        let result = Self {
            home: home.into(),
            billing:None,
            root,
            roaming,
            local,
            config,
            dot_local,
            data,
            cache,
            temp,
        };
        result.revalidate()?;
        Ok(result)
    }
    pub(crate) fn revalidate(&self) -> Result<(), ProfileError> {
        if let Some(billing)=&self.billing {billing.revalidate()?;}
        self.root.revalidate()?;
        let path = normalized_path(&self.root.file, 0)?;
        if path.strip_prefix(r"\\?\") != self.home.to_str() {
            return Err(ProfileError::IdentityChanged);
        }
        for (parent, child) in [
            (&self.root, &self.roaming),
            (&self.root, &self.local),
            (&self.root, &self.config),
            (&self.root, &self.dot_local),
            (&self.dot_local, &self.data),
            (&self.root, &self.cache),
            (&self.root, &self.temp),
        ] {
            child.revalidate()?;
            check_parent(&parent.facts, &child.facts)?;
        }
        Ok(())
    }
    pub(crate) fn billing_mode(&self)->native_billing::NativeBillingMode {self.billing.as_ref().map_or(native_billing::NativeBillingMode::Cli,|b|b.mode())}
    pub(crate) fn provider_api_key(&self)->Option<&str>{self.billing.as_ref().and_then(|b|b.api_key())}
    pub(crate) fn home(&self) -> &Path {
        &self.home
    }
    pub(super) fn config_root(&self) -> &File {
        &self.config.file
    }
    pub(super) fn data_root(&self) -> &File {
        &self.data.file
    }
    /// The pinned 1.5.5 sandbox check requires an existing XDG_DATA_HOME/muse.
    /// Create only this empty directory under the held, isolated CLI home.
    pub(super) fn saved_chat_state_directory(&self) -> Result<DirectoryLease, ProfileError> {
        self.revalidate()?;
        child(&self.data, "muse")
    }
    pub(crate) fn store_prompt(&self, text: &str) -> Result<StoredPrompt, PromptStoreError> {
        self.revalidate()?;
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| ProfileError::EntropyUnavailable)?;
        let name = format!("musebench-prompt-{}", hex(&nonce));
        let directory =
            nt_open_shared_inner(Some(&self.temp.file), &name, true, false, Some(1), true)?;
        let mut prompt = StoredPrompt {
            path: self.home.join("temp").join(name).join("request.txt"),
            directory: Some(directory),
            file: None,
        };
        let write = (|| -> Result<(), ProfileError> {
            let dir = prompt
                .directory
                .as_ref()
                .ok_or(ProfileError::CreationFailed)?;
            let facts = observe_root(dir)?;
            check_directory(dir)?;
            check_parent(&self.temp.facts, &facts)?;
            prompt.file = Some(nt_open_shared_inner(
                Some(dir),
                "request.txt",
                true,
                true,
                Some(1),
                true,
            )?);
            let file = prompt.file.as_mut().ok_or(ProfileError::CreationFailed)?;
            check_regular(file, file_identity(file)?)?;
            file.write_all(text.as_bytes())
                .and_then(|_| file.sync_data())
                .map_err(|_| ProfileError::CreationFailed)
        })();
        if write.is_err() {
            return Err(PromptStoreError {
                cleanup_unknown: prompt.clear().is_err(),
            });
        }
        Ok(prompt)
    }

    #[cfg(any(test,all(debug_assertions,feature="private-window-tests")))]
    pub(crate) fn for_fixture(path: &Path) -> Self {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .custom_flags(0x02000000 | 0x00200000)
            .open(path)
            .unwrap();
        Self::open(root).unwrap()
    }
    #[cfg(test)]
    pub(crate) fn release_fixture(self) {
        let home = self.home.clone();
        drop(self);
        for name in [
            "temp",
            ".cache",
            r".local\share",
            ".local",
            ".config",
            "Local",
            "Roaming",
        ] {
            std::fs::remove_dir(home.join(name)).unwrap();
        }
    }
}

pub(crate) struct StoredPrompt {
    pub(crate) path: PathBuf,
    directory: Option<File>,
    file: Option<File>,
}
#[derive(Debug)]
pub(crate) struct PromptStoreError {
    pub(crate) cleanup_unknown: bool,
}
impl From<ProfileError> for PromptStoreError {
    fn from(_: ProfileError) -> Self {
        Self {
            cleanup_unknown: false,
        }
    }
}
impl StoredPrompt {
    pub(crate) fn clear(&mut self) -> Result<(), ProfileError> {
        if let Some(file) = self.file.as_ref() {
            mark_delete_on_close(file)?;
            self.file.take();
        }
        if let Some(dir) = self.directory.as_ref() {
            mark_delete_on_close(dir)?;
            self.directory.take();
        }
        Ok(())
    }
}
impl Drop for StoredPrompt {
    fn drop(&mut self) {
        let _ = self.clear();
    }
}
