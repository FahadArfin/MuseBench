use crate::windows_services::PreferencesExportFolder;

impl SavedAppearance {
    /// Export the original display, typing, file preview and notification fields into a new owned migration stage.
    pub fn export_portable(
        &self,
        folder: &PreferencesExportFolder,
        current: impl Fn() -> bool,
    ) -> Result<String, AppearanceError> {
        self.export_portable_selected(folder, false, current)
    }

    pub fn export_portable_with_reasoning(
        &self, folder: &PreferencesExportFolder, current: impl Fn() -> bool,
    ) -> Result<String, AppearanceError> {
        self.export_portable_selected(folder, true, current)
    }

    fn export_portable_selected(
        &self, folder: &PreferencesExportFolder, include_reasoning: bool, current: impl Fn() -> bool,
    ) -> Result<String, AppearanceError> {
        let store = OrdinaryAppearanceStore::open(self.profile.clone())?;
        let check = || {
            if !current() {
                return Err(AppearanceError::Conflict);
            }
            folder
                .checked_parent()
                .map_err(|_| AppearanceError::Unavailable)?;
            let read = store.read()?;
            if self.hash != read.hash || self.value != read.appearance {
                return Err(AppearanceError::Conflict);
            }
            Ok(())
        };
        check()?;
        let (parent, path) = folder
            .checked_parent()
            .map_err(|_| AppearanceError::Unavailable)?;
        let mut random = [0; 16];
        getrandom::fill(&mut random).map_err(|_| AppearanceError::Unavailable)?;
        let id = hex(&random);
        let name = format!("MuseBench-Preferences-{id}");
        let stage_path = path.join(&name).join("stages").join(&id);
        let (data_bytes, manifest) =
            crate::storage::portable_preferences_payload(&self.value, &id, &stage_path, include_reasoning)
                .map_err(|_| AppearanceError::Invalid)?;
        let create = |at: &File, child: &str| {
            open_relative(at, child, true, false).map_err(|_| AppearanceError::Unavailable)
        };
        let write = |at: &File, child: &str, bytes: &[u8]| {
            let mut file =
                open_relative(at, child, true, true).map_err(|_| AppearanceError::Unavailable)?;
            file.write_all(bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| AppearanceError::Unavailable)?;
            if read_file(&file)? != bytes {
                return Err(AppearanceError::Unknown);
            }
            Ok(file)
        };
        // All descendants are CREATE_NEW relative to held handles. Publish the source marker last:
        // an interrupted or revoked export has no marker and the migration chooser will reject it.
        let root = create(parent, &name)?;
        let stages = create(&root, "stages")?;
        let stage = create(&stages, &id)?;
        let data = create(&stage, "data")?;
        let _slot = write(&data, SLOT, &data_bytes)?;
        let _lock = write(&root, ".storage-owner.lock", &[])?;
        let _manifest = write(&stage, "snapshot-manifest.json", &manifest)?;
        check()?;
        let _marker = write(
            &root,
            "migration-fixture.json",
            br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
        ).map_err(|_| AppearanceError::Unknown)?;
        Ok(name)
    }
}
