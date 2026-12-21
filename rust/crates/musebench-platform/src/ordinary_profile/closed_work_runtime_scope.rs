// Work runs its own original controller beneath work/controller. Its run
// journal, immutable objects, process slot and billing source belong there.
struct WorkControllerScope {
    item: String,
    display: String,
    manifest: [u8; 32],
    updated_manifest: Mutex<Option<(Vec<u8>, [u8; 32])>>,
    directory: DirectoryLease,
    parent: DirectoryLease,
    database: Identity,
    epoch: std::sync::atomic::AtomicU64,
    access: database_access::DatabaseAccess,
    writer: Mutex<OrdinaryWorkWriteLease>,
}
impl WorkControllerScope {
    fn revalidate(&self) -> Result<(), ProfileError> {
        self.parent.revalidate()?;
        self.directory.revalidate()?;
        check_parent(&self.parent.facts, &self.directory.facts)?;
        let file = nt_open_shared(
            Some(&self.directory.file),
            "musebench.sqlite",
            false,
            true,
            Some(3),
        )?;
        check_regular(&file, self.database)
    }
}
impl OrdinarySourceRoots {
    fn controller_directory(&self) -> &File {
        self.work_controller
            .as_ref()
            .map_or(&self.handles.directories[0].file, |s| &s.directory.file)
    }
    fn controller_epoch(&self) -> &std::sync::atomic::AtomicU64 {
        self.work_controller
            .as_ref()
            .map_or(&self.handles.code_write_epoch, |s| &s.epoch)
    }
    fn controller_access(&self) -> &database_access::DatabaseAccess {
        self.work_controller
            .as_ref()
            .map_or(&self.handles.database_access, |s| &s.access)
    }
    fn bind_work_controller(
        &self,
        item: &str,
        display: &str,
        manifest: [u8; 32],
    ) -> Result<Self, ProfileError> {
        if self.work_controller.is_some() {
            return Err(ProfileError::InvalidRequest);
        }
        self.revalidate()?;
        let write = self.acquire_work_destinations(item, false, false)?;
        let parent = DirectoryLease::from_file(
            write.held[0]
                .file
                .try_clone()
                .map_err(|_| ProfileError::IdentityChanged)?,
        )?;
        let directory =
            DirectoryLease::from_file(open_render_directory(&parent.file, "controller", false)?)?;
        check_parent(&parent.facts, &directory.facts)?;
        let file = nt_open_shared(
            Some(&directory.file),
            "musebench.sqlite",
            false,
            true,
            Some(3),
        )?;
        let database = file_identity(&file)?;
        check_regular(&file, database)?;
        let scope = Self {
            profile: self.profile.clone(),
            handles: self.handles.clone(),
            work_controller: Some(Arc::new(WorkControllerScope {
                item: item.to_owned(),
                display: display.to_owned(),
                manifest,
                updated_manifest: Mutex::new(None),
                directory,
                parent,
                database,
                epoch: Default::default(),
                access: Default::default(),
                writer: Mutex::new(write),
            })),
        };
        scope.revalidate()?;
        Ok(scope)
    }
}
