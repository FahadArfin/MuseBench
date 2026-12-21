use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

#[derive(Debug)]
pub struct ProfileError(pub String);
impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for ProfileError {}

#[derive(Debug)]
pub struct PilotProfile {
    pub data_dir: PathBuf,
    pub fixture_root: PathBuf,
    _lease: File,
    directories: Vec<PinnedDirectory>,
    marker: File,
    owned_root: PathBuf,
    owned_data: PathBuf,
    #[cfg(windows)]
    phase_files: std::sync::Mutex<PhaseFiles>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservationFile {
    PilotSemantics,
    BenchmarkReceipt,
}
fn v3_preparation_control(name: &str) -> bool {
    matches!(name, "continuation-preparation-v3-plan.json" | "continuation-v3-attempt.json"
        | "continuation-v3-work-writer.json" | "continuation-v3-work-observation.json" | "continuation-v3-finance-observation.json")
        || ["writer", "reader", "finance"].iter().any(|phase| ["permit", "entered", "closed", "confirmed"].iter()
            .any(|suffix| name == format!("continuation-v3-{phase}-{suffix}.json")))
}
/// Bounded fixture bytes and their original retained read handle.
#[derive(Debug)]
pub struct PinnedMeasurementInput { pub bytes: Vec<u8>, _file: File, _directories: Vec<PinnedDirectory> }
impl PilotProfile {
    /// Pins fixed admission slots and corpus members under the original fixture root.
    pub fn pin_measurement_fixture_input(&self, relative: &Path, limit: u64) -> Result<PinnedMeasurementInput, ProfileError> {
        if limit == 0 || limit > 64 * 1024 * 1024 || relative.is_absolute() || relative.components().any(|c| !matches!(c, Component::Normal(_))) { return Err(ProfileError("invalid measurement input path or limit".into())); }
        let fixed = ["continuation-measurement-admission-v1.json", "continuation-measurement-candidate.json", "continuation-measurement-native-artifact.json", "continuation-measurement-plan-v3.json"];
        let mut parts = relative.components();
        let first = parts.next().and_then(|c| c.as_os_str().to_str()).ok_or_else(|| ProfileError("invalid measurement input".into()))?;
        if !(fixed.contains(&first) && parts.next().is_none()) && first != "work-golden" { return Err(ProfileError("measurement input outside fixed slots".into())); }
        self.revalidate_owned_paths()?;
        let path = self.fixture_root.join(relative); reject_links(&path)?;
        let canonical = fs::canonicalize(&path).map_err(io_error)?;
        if !canonical.starts_with(&self.fixture_root) || canonical == self.fixture_root { return Err(ProfileError("measurement input escaped fixture".into())); }
        let directories = pin_ancestors(canonical.parent().ok_or_else(|| ProfileError("measurement input parent missing".into()))?)?;
        let mut file = open_marker(&canonical)?; let metadata = file.metadata().map_err(io_error)?;
        if !metadata.is_file() || metadata.len() > limit || file_link_count(&file)? != 1 { return Err(ProfileError("measurement input must be bounded single-link file".into())); }
        let mut bytes = Vec::new(); (&mut file).take(limit + 1).read_to_end(&mut bytes).map_err(io_error)?;
        if bytes.len() as u64 != metadata.len() { return Err(ProfileError("measurement input changed while reading".into())); }
        for directory in &directories { directory.verify()?; } self.revalidate_owned_paths()?;
        Ok(PinnedMeasurementInput { bytes, _file: file, _directories: directories })
    }
    /// Pins this owned profile's fixed preparation receipt through admission and launch.
    pub fn pin_measurement_preparation(&self) -> Result<PinnedMeasurementInput, ProfileError> {
        self.revalidate_owned_paths()?;
        let path = self.data_dir.join("continuation-preparation.json"); reject_links(&path)?;
        let canonical = fs::canonicalize(&path).map_err(io_error)?;
        if canonical != path { return Err(ProfileError("measurement preparation path changed".into())); }
        let directories = pin_ancestors(&self.data_dir)?;
        let mut file = open_marker(&canonical)?; let metadata = file.metadata().map_err(io_error)?;
        if !metadata.is_file() || metadata.len() > 2 * 1024 * 1024 || file_link_count(&file)? != 1 { return Err(ProfileError("invalid preparation receipt".into())); }
        let mut bytes = Vec::new(); (&mut file).take(2 * 1024 * 1024 + 1).read_to_end(&mut bytes).map_err(io_error)?;
        if bytes.len() as u64 != metadata.len() { return Err(ProfileError("preparation receipt changed".into())); }
        for directory in &directories { directory.verify()?; } self.revalidate_owned_paths()?;
        Ok(PinnedMeasurementInput { bytes, _file: file, _directories: directories })
    }
    /// Fixed v3 preparation controls only; retained under the original profile lease.
    pub fn pin_v3_preparation_input(&self, name: &str) -> Result<PinnedMeasurementInput, ProfileError> {
        if !v3_preparation_control(name) { return Err(ProfileError("unknown v3 preparation slot".into())); }
        self.revalidate_owned_paths()?;
        let path = self.data_dir.join(name);
        reject_links(&path)?;
        let directories = pin_ancestors(&self.data_dir)?;
        let mut file = open_marker(&path)?;
        let identity = file_identity(&file)?;
        if identity.1 == 0 { return Err(ProfileError("v3 preparation file identity unavailable".into())); }
        let metadata = file.metadata().map_err(io_error)?;
        let limit = if name.ends_with("-closed.json") || name.ends_with("-observation.json") || name == "continuation-v3-work-writer.json" { 16 * 1024 * 1024 } else { 8192 };
        if !metadata.is_file() || metadata.len() > limit || file_link_count(&file)? != 1 { return Err(ProfileError("invalid v3 preparation input".into())); }
        let mut bytes = Vec::new();
        (&mut file).take(limit + 1).read_to_end(&mut bytes).map_err(io_error)?;
        let named = open_marker(&path)?;
        if bytes.len() as u64 != metadata.len() || file.metadata().map_err(io_error)?.len() != metadata.len()
            || file_identity(&named)? != identity || file_link_count(&named)? != 1 { return Err(ProfileError("v3 preparation input changed".into())); }
        for directory in &directories { directory.verify()?; }
        self.revalidate_owned_paths()?;
        Ok(PinnedMeasurementInput { bytes, _file: file, _directories: directories })
    }
    /// V3 graph verification is deliberately separate from the legacy 4096-file policy.
    pub fn verify_v3_preparation_inventory(&self, expected: &[String]) -> Result<(), ProfileError> {
        for name in [".rust-host-owner.json", ".continuation-v3-finance-owner.json", ".rust-profile-owner.json",
            "continuation-v3-writer-failed.json", "continuation-v3-reader-failed.json", "continuation-v3-finance-failed.json"] {
            match fs::symlink_metadata(self.data_dir.join(name)) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
                _ => return Err(ProfileError("v3 source owner release or phase outcome unknown".into())),
            }
        }
        self.verify_prepared_inventory(expected, true)
    }
    /// Finite headless Code readback: fixed profile file, never a selected path.
    pub fn read_code_readback_request(&self) -> Result<Vec<u8>, ProfileError> {
        self.read_fixture_text(
            &self.data_dir.join("code-readback-request.json"),
            &self.data_dir,
            65536,
        )
    }
    pub fn read_code_readback_admission(&self) -> Result<Option<Vec<u8>>, ProfileError> {
        self.revalidate_owned_paths()?;
        let ready = self.data_dir.join("code-readback-admission.ready");
        match fs::symlink_metadata(&ready) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(io_error(error)),
            Ok(_) => {
                // The parent closes the complete JSON before create-new publishing
                // this fixed empty marker; never parse a partially written grant.
                self.read_fixture_text(&ready, &self.data_dir, 0)?;
                self.read_fixture_text(
                    &self.data_dir.join("code-readback-admission.json"),
                    &self.data_dir,
                    4096,
                )
                .map(Some)
            }
        }
    }
    /// Publish only a new result after normal owned-child cleanup is confirmed.
    pub fn write_code_readback_result(&self, bytes: &[u8]) -> Result<(), ProfileError> {
        if bytes.is_empty() || bytes.len() > 65536 {
            return Err(ProfileError("bounded Code readback result required".into()));
        }
        self.revalidate_owned_paths()?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1);
        }
        let mut output = options
            .open(self.data_dir.join("code-readback-result.json"))
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    readback_publication_error(io_error(error))
                } else {
                    io_error(error)
                }
            })?;
        output.write_all(bytes).map_err(|error| readback_publication_error(io_error(error)))?;
        output.sync_all().map_err(|error| readback_publication_error(io_error(error)))?;
        self.revalidate_owned_paths().map_err(readback_publication_error)
    }
    pub fn read_continuation_media_observation(&self) -> Result<Option<Vec<u8>>, ProfileError> {
        self.revalidate_owned_paths()?;
        let path = self.data_dir.join("continuation-media-source.json");
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(io_error(error)),
            Ok(_) => self
                .read_fixture_text(&path, &self.data_dir, 64 * 1024)
                .map(Some),
        }
    }
    /// Private disposable spool. Windows removes the exact held file at close;
    /// no selected destination or caller pathname participates in its creation.
    pub fn create_work_export_spool(&self) -> Result<File, ProfileError> {
        self.revalidate_owned_paths()?;
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy)
            .map_err(|_| ProfileError("spool entropy unavailable".into()))?;
        let name: String = entropy.iter().map(|b| format!("{b:02x}")).collect();
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x04000000 | 0x00000100).share_mode(0);
        }
        #[cfg(not(windows))]
        return Err(ProfileError("held export spool requires Windows".into()));
        options
            .open(
                self.data_dir
                    .join(format!(".native-work-export-{name}.tmp")),
            )
            .map_err(io_error)
    }
    pub fn read_finance_preparation_plan(&self) -> Result<Vec<u8>, ProfileError> {
        self.read_fixture_text(
            &self.data_dir.join("continuation-prepare-plan.json"),
            &self.data_dir,
            8192,
        )
    }
    /// Fixed V3 preparation inputs; these reads do not confer phase authority.
    pub fn read_v3_preparation_plan(&self) -> Result<Vec<u8>, ProfileError> {
        self.read_fixture_text(&self.data_dir.join("continuation-preparation-v3-plan.json"), &self.data_dir, 8192)
    }
    pub fn read_v3_finance_closed(&self) -> Result<Vec<u8>, ProfileError> {
        self.read_fixture_text(&self.data_dir.join("continuation-v3-finance-closed.json"), &self.data_dir, 16 * 1024 * 1024)
    }
    /// Compare the current name to the retained original lock handle.
    pub fn v3_retained_lock_identity(&self) -> Result<(u64, u64), ProfileError> {
        self.revalidate_owned_paths()?;
        let path = self.data_dir.join(".musebench-pilot-owner.lock");
        reject_links(&path)?;
        let mut options = OpenOptions::new(); options.read(true);
        #[cfg(windows)] { use std::os::windows::fs::OpenOptionsExt; options.share_mode(3); }
        let named = options.open(path).map_err(io_error)?;
        let retained = file_identity(&self._lease)?;
        if file_identity(&named)? != retained { return Err(ProfileError("profile lock identity changed".into())); }
        Ok(retained)
    }
    /// Explicit fixture preparation only; fixed source input, original retained
    /// read-only handle, no caller-supplied pathname or general filesystem grant.
    pub fn open_finance_preparation_csv(&self) -> Result<File, ProfileError> {
        self.revalidate_owned_paths()?;
        let path = self.fixture_root.join("work-golden").join("finance.csv");
        reject_links(&path)?;
        let canonical = fs::canonicalize(&path).map_err(io_error)?;
        if canonical != path {
            return Err(ProfileError(
                "fixed Finance fixture identity changed".into(),
            ));
        }
        let directories = pin_ancestors(
            canonical
                .parent()
                .ok_or_else(|| ProfileError("Finance fixture parent required".into()))?,
        )?;
        let input = open_marker(&canonical)?;
        let metadata = input.metadata().map_err(io_error)?;
        if !metadata.is_file()
            || metadata.len() == 0
            || metadata.len() > 16 * 1024 * 1024
            || file_link_count(&input)? != 1
        {
            return Err(ProfileError(
                "bounded single-link Finance fixture required".into(),
            ));
        }
        for directory in directories {
            directory.verify()?;
        }
        self.revalidate_owned_paths()?;
        Ok(input)
    }
    /// Read an explicitly supplied fixture plan, never an arbitrary application
    /// file. Parsing and raw-byte digest validation belong to the caller.
    pub fn read_benchmark_plan(&self, path: &Path) -> Result<Vec<u8>, ProfileError> {
        if path.file_name().and_then(|name| name.to_str()) != Some("benchmark-plan.json") {
            return Err(ProfileError(
                "fixed benchmark-plan.json filename required".into(),
            ));
        }
        self.read_fixture_text(path, &self.fixture_root, 64 * 1024)
    }
    pub fn read_benchmark_controller(&self) -> Result<Vec<u8>, ProfileError> {
        self.read_fixture_text(
            &self.data_dir.join("benchmark-controller.json"),
            &self.data_dir,
            1024 * 1024,
        )
    }
    pub fn read_continuation_preparation(&self) -> Result<Vec<u8>, ProfileError> {
        self.read_fixture_text(
            &self.data_dir.join("continuation-preparation.json"),
            &self.data_dir,
            2 * 1024 * 1024,
        )
    }
    /// Compare the actual prelaunch source graph with the closed source receipt.
    /// Fixed bootstrap control files are created after source preparation and
    /// are excluded only at the profile root; the Work subtree is never excluded.
    pub fn verify_continuation_inventory(&self, expected: &[String]) -> Result<(), ProfileError> {
        self.verify_prepared_inventory(expected, false)
    }
    fn verify_prepared_inventory(&self, expected: &[String], v3: bool) -> Result<(), ProfileError> {
        use std::collections::BTreeSet;
        let excluded = |path: &Path| {
            if v3 { path.to_str().is_some_and(|name| name == ".musebench-pilot-owner.lock" || v3_preparation_control(name)) }
            else { matches!(path.to_str(), Some("continuation-preparation.json" | ".musebench-pilot-owner.lock" | "benchmark-plan.json" | "continuation-phase-v3")) }
        };
        if expected.is_empty() || expected.len() > if v3 { 100_000 } else { 4096 } { return Err(ProfileError("invalid prepared inventory size".into())); }
        self.revalidate_owned_paths()?;
        let mut wanted = BTreeSet::new();
        for name in expected {
            let path = Path::new(name);
            if path.as_os_str().is_empty() || path.is_absolute() || path.components().any(|part| !matches!(part, Component::Normal(_)))
                || path.components().next().is_some_and(|part| excluded(Path::new(part.as_os_str())))
                || !wanted.insert(path.to_path_buf()) { return Err(ProfileError("invalid or duplicate prepared inventory path".into())); }
        }
        let mut actual = BTreeSet::new();
        let mut stack = vec![(self.data_dir.clone(), 0usize)];
        let mut pinned = Vec::new();
        let mut entries = 0usize;
        while let Some((directory, depth)) = stack.pop() {
            if depth > 64 { return Err(ProfileError("prepared inventory depth exceeded".into())); }
            pinned.push(PinnedDirectory { path: directory.clone(), file: open_directory(&directory)? });
            for entry in fs::read_dir(&directory).map_err(io_error)? {
                entries = entries.checked_add(1).ok_or_else(|| ProfileError("prepared inventory count overflow".into()))?;
                if entries > if v3 { 400_000 } else { 16384 } { return Err(ProfileError("prepared inventory count exceeded".into())); }
                let entry = entry.map_err(io_error)?;
                let path = entry.path();
                let relative = path.strip_prefix(&self.data_dir).map_err(|_| ProfileError("prepared inventory escaped profile".into()))?;
                let metadata = fs::symlink_metadata(&path).map_err(io_error)?;
                #[cfg(windows)]
                let reparse = { use std::os::windows::fs::MetadataExt; metadata.file_attributes() & 0x400 != 0 };
                #[cfg(not(windows))]
                let reparse = metadata.file_type().is_symlink();
                if reparse { return Err(ProfileError("prepared inventory reparse point forbidden".into())); }
                if relative.components().count() == 1 && excluded(relative) {
                    if relative == Path::new("continuation-phase-v3") && !metadata.is_dir() { return Err(ProfileError("invalid owned phase directory".into())); }
                    if relative != Path::new("continuation-phase-v3") && !metadata.is_file() { return Err(ProfileError("invalid bootstrap control file".into())); }
                    continue;
                }
                if metadata.is_dir() { stack.push((path, depth + 1)); }
                else if metadata.is_file() { actual.insert(relative.to_path_buf()); }
                else { return Err(ProfileError("prepared inventory entry is not a regular file".into())); }
            }
        }
        if actual != wanted { return Err(ProfileError("prepared source inventory graph changed".into())); }
        for directory in pinned { directory.verify()?; }
        self.revalidate_owned_paths()?;
        Ok(())
    }
    pub fn hash_continuation_file(&self, relative: &str) -> Result<String, ProfileError> {
        self.hash_prepared_file(relative, 256 * 1024 * 1024, None)
    }
    /// Check a closed preparation before launching its original consumers.
    /// Windows keeps the profile ancestors and marker leased for the whole
    /// batch. Each member still pins and verifies its own path while hashing.
    pub fn verify_continuation_files(&self, files: &[(&str, &str)]) -> Result<(), ProfileError> {
        self.verify_prepared_batch(files, 4096, &|&(relative, hash)| {
            self.check_batch_member(relative, hash, 256 * 1024 * 1024, None)
        })
    }
    pub fn verify_v3_preparation_files(&self, files: &[(String, String, u64)]) -> Result<(), ProfileError> {
        self.verify_prepared_batch(files, 100_000, &|(relative, hash, bytes)| {
            self.check_batch_member(relative, hash, 64 * 1024 * 1024, Some(*bytes))
        })
    }
    fn check_batch_member(&self, relative: &str, expected: &str, limit: u64, bytes: Option<u64>) -> Result<(), ProfileError> {
        if bytes.is_some_and(|size| size > limit) {
            return Err(ProfileError("prepared source exceeds byte bound".into()));
        }
        #[cfg(windows)]
        let actual = self.hash_prepared_member(relative, limit, bytes)?;
        #[cfg(not(windows))]
        let actual = self.hash_prepared_file(relative, limit, bytes)?;
        if actual != expected {
            return Err(ProfileError(format!("prepared source changed: {relative}")));
        }
        Ok(())
    }
    fn verify_prepared_batch<T: Sync>(
        &self, files: &[T], max_count: usize,
        check: &(impl Fn(&T) -> Result<(), ProfileError> + Sync),
    ) -> Result<(), ProfileError> {
        if files.is_empty() || files.len() > max_count {
            return Err(ProfileError("invalid prepared source inventory size".into()));
        }
        self.revalidate_owned_paths()?;
        let workers = std::thread::available_parallelism().map_or(1, |count| count.get()).min(4);
        std::thread::scope(|scope| {
            let mut tasks = Vec::new();
            for chunk in files.chunks(files.len().div_ceil(workers)) {
                tasks.push(scope.spawn(move || chunk.iter().try_for_each(check)));
            }
            for task in tasks {
                task.join().map_err(|_| ProfileError("prepared source worker stopped".into()))??;
            }
            Ok::<_, ProfileError>(())
        })?;
        self.revalidate_owned_paths()
    }
    pub fn hash_v3_preparation_file(&self, relative: &str, expected_bytes: u64) -> Result<String, ProfileError> {
        if expected_bytes > 64 * 1024 * 1024 { return Err(ProfileError("v3 preparation file exceeds bound".into())); }
        self.hash_prepared_file(relative, 64 * 1024 * 1024, Some(expected_bytes))
    }
    fn hash_prepared_file(&self, relative: &str, limit: u64, expected_bytes: Option<u64>) -> Result<String, ProfileError> {
        self.revalidate_owned_paths()?;
        let hash = self.hash_prepared_member(relative, limit, expected_bytes)?;
        self.revalidate_owned_paths()?;
        Ok(hash)
    }
    fn hash_prepared_member(&self, relative: &str, limit: u64, expected_bytes: Option<u64>) -> Result<String, ProfileError> {
        use sha2::{Digest, Sha256};
        let relative = Path::new(relative);
        if relative.is_absolute()
            || relative
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(ProfileError("invalid prepared source relative path".into()));
        }
        let path = self.data_dir.join(relative);
        reject_links(&path)?;
        let canonical = fs::canonicalize(&path).map_err(io_error)?;
        if !canonical.starts_with(&self.data_dir) || canonical == self.data_dir {
            return Err(ProfileError("prepared source escaped profile".into()));
        }
        let directories = pin_ancestors(
            canonical
                .parent()
                .ok_or_else(|| ProfileError("prepared source parent missing".into()))?,
        )?;
        let mut input = open_marker(&canonical)?;
        let metadata = input.metadata().map_err(io_error)?;
        if !metadata.is_file()
            || metadata.len() > limit
            || expected_bytes.is_some_and(|n| n != metadata.len())
            || file_link_count(&input)? != 1
        {
            return Err(ProfileError(
                "prepared source must be bounded single-link file".into(),
            ));
        }
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 65536];
        let mut total = 0u64;
        loop {
            let n = input.read(&mut buffer).map_err(io_error)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > limit {
                return Err(ProfileError("prepared source exceeds bound".into()));
            }
            hash.update(&buffer[..n]);
        }
        if total != metadata.len() {
            return Err(ProfileError("prepared source size changed".into()));
        }
        for directory in directories {
            directory.verify()?;
        }
        Ok(format!("{:x}", hash.finalize()))
    }
    fn read_fixture_text(
        &self,
        path: &Path,
        base: &Path,
        limit: u64,
    ) -> Result<Vec<u8>, ProfileError> {
        self.revalidate_owned_paths()?;
        reject_links(path)?;
        let canonical = fs::canonicalize(path).map_err(io_error)?;
        if canonical == base || !canonical.starts_with(base) {
            return Err(ProfileError(
                "benchmark input escaped its owned fixture directory".into(),
            ));
        }
        let directories = pin_ancestors(
            canonical
                .parent()
                .ok_or_else(|| ProfileError("benchmark input parent required".into()))?,
        )?;
        let input = open_marker(&canonical)?;
        let metadata = input.metadata().map_err(io_error)?;
        if !metadata.is_file() || metadata.len() > limit || file_link_count(&input)? != 1 {
            return Err(ProfileError(
                "benchmark input must be a bounded single-link regular file".into(),
            ));
        }
        reject_links(&canonical)?;
        let mut bytes = Vec::new();
        input
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        if bytes.len() as u64 > limit || std::str::from_utf8(&bytes).is_err() {
            return Err(ProfileError(
                "benchmark input exceeds bound or is not UTF-8".into(),
            ));
        }
        for directory in directories {
            directory.verify()?;
        }
        self.revalidate_owned_paths()?;
        Ok(bytes)
    }
    /// Recheck the original leased store, not only public path spellings. On
    /// Windows the retained ancestor handles also deny rename/replacement across
    /// this check and the following file open or process launch.
    pub fn revalidate_owned_paths(&self) -> Result<(), ProfileError> {
        if self.fixture_root != self.owned_root || self.data_dir != self.owned_data {
            return Err(ProfileError("leased fixture path identity changed".into()));
        }
        reject_links(&self.fixture_root)?;
        reject_links(&self.data_dir)?;
        if fs::canonicalize(&self.fixture_root).map_err(io_error)? != self.owned_root
            || fs::canonicalize(&self.data_dir).map_err(io_error)? != self.owned_data
            || self.data_dir.parent() != Some(self.fixture_root.join("profiles").as_path())
        {
            return Err(ProfileError("leased fixture containment changed".into()));
        }
        for directory in &self.directories {
            directory.verify()?;
        }
        let marker_path = self.fixture_root.join(".musebench-rust-pilot-fixture.json");
        reject_links(&marker_path)?;
        let marker = open_marker(&marker_path)?;
        if file_identity(&marker)? != file_identity(&self.marker)? {
            return Err(ProfileError("fixture marker identity changed".into()));
        }
        validate_marker(marker)
    }
    pub fn write_semantic_snapshot(&self, bytes: &[u8]) -> Result<(), ProfileError> {
        self.write_observation(ObservationFile::PilotSemantics, bytes)
    }
    pub fn write_observation(
        &self,
        destination: ObservationFile,
        bytes: &[u8],
    ) -> Result<(), ProfileError> {
        self.write_observation_with_cleanup(destination, bytes, delete_owned_observation)
    }

    fn write_observation_with_cleanup(
        &self,
        destination: ObservationFile,
        bytes: &[u8],
        cleanup: impl FnOnce(&File) -> std::io::Result<()>,
    ) -> Result<(), ProfileError> {
        if bytes.len() > 1024 * 1024 {
            return Err(ProfileError("observation exceeds 1 MiB bound".into()));
        }
        // Revalidate at the write boundary, not only when the profile was opened.
        self.revalidate_owned_paths()?;
        if fs::canonicalize(&self.data_dir).map_err(io_error)? != self.data_dir {
            return Err(ProfileError(
                "profile directory changed before observation write".into(),
            ));
        }
        let filename = match destination {
            ObservationFile::PilotSemantics => "pilot-semantics.json",
            ObservationFile::BenchmarkReceipt => "benchmark-receipt.json",
        };
        let path = self.data_dir.join(filename);
        match fs::symlink_metadata(&path) {
            Ok(_) => reject_links(&path)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(error)),
        }
        static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| ProfileError(error.to_string()))?
            .as_nanos();
        let sequence = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temporary = self.data_dir.join(format!(
            ".pilot-observation-{}-{nonce}-{sequence}.tmp",
            std::process::id()
        ));
        // create_new is an atomic refusal of *any* existing entry, including
        // hardlinks and dangling symlinks. No existing file is opened/truncated.
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // DELETE permits disposition by the held handle if publication fails.
            options.access_mode(0x4000_0000 | 0x0001_0000);
        }
        let mut owned = options.open(&temporary).map_err(io_error)?;
        let result = (|| {
            owned.write_all(bytes).map_err(io_error)?;
            owned.sync_all().map_err(io_error)?;
            self.revalidate_owned_paths()?;
            let benchmark = matches!(destination, ObservationFile::BenchmarkReceipt);
            for attempt in 0..40 {
                match fs::rename(&temporary, &path) {
                    Ok(()) => return Ok(()),
                    Err(error)
                        if benchmark
                            && cfg!(windows)
                            && matches!(error.raw_os_error(), Some(5 | 32 | 33))
                            && attempt < 39 =>
                    {
                        // A concurrent receipt reader may deny replacement briefly.
                        // Keep the old complete file; only this create_new-owned
                        // temporary file is retried, under the retained owner guards.
                        std::thread::sleep(std::time::Duration::from_millis(25));
                        self.revalidate_owned_paths()?;
                        if path.exists() {
                            reject_links(&path)?;
                        }
                    }
                    Err(error) => return Err(io_error(error)),
                }
            }
            unreachable!()
        })();
        // Cleanup acts on the retained handle, never an entry substituted by name.
        finish_observation_write(result, &temporary, || cleanup(&owned))
    }

    pub fn open(fixture_root: &Path, data_dir: &Path) -> Result<Self, ProfileError> {
        // Perform the lexical check before inspecting any fixture entry. Check
        // resolved identities again below before opening a marker or lease.
        let protected = protected_profile_roots()?;
        reject_installed_location(fixture_root, &protected)?;
        reject_installed_location(data_dir, &protected)?;
        reject_links(fixture_root)?;
        reject_links(data_dir)?;
        let root = fs::canonicalize(fixture_root).map_err(io_error)?;
        let data = fs::canonicalize(data_dir).map_err(io_error)?;
        let profiles = root.join("profiles");
        if data.parent() != Some(profiles.as_path()) || !data.is_dir() {
            return Err(ProfileError("data directory must be an existing direct profiles/<run> child of the marked fixture root".into()));
        }
        reject_installed_location(&root, &protected)?;
        reject_installed_location(&data, &protected)?;
        let directories = pin_ancestors(&data)?;
        reject_links(&root)?;
        reject_links(&data)?;
        let marker_path = root.join(".musebench-rust-pilot-fixture.json");
        reject_links(&marker_path)?;
        let marker = open_marker(&marker_path)?;
        validate_marker(open_marker(&marker_path)?)?;
        let lock_path = data.join(".musebench-pilot-owner.lock");
        match fs::symlink_metadata(&lock_path) {
            Ok(_) => reject_links(&lock_path)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(error)),
        }
        let mut lease_options = OpenOptions::new();
        lease_options
            .read(true)
            .write(true)
            .create(true)
            .truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            lease_options.share_mode(3);
        }
        let lease = lease_options.open(lock_path).map_err(io_error)?;
        lease.try_lock().map_err(|e| {
            ProfileError(format!("profile already owned or lease unavailable: {e}"))
        })?;
        // Do not unlink the lease on drop: another waiter could still hold the old inode.
        let profile = Self {
            owned_root: root.clone(),
            owned_data: data.clone(),
            directories,
            marker,
            data_dir: data,
            fixture_root: root,
            _lease: lease,
            #[cfg(windows)]
            phase_files: std::sync::Mutex::new(PhaseFiles {
                directory: None,
                attempted: [false; 6],
            }),
        };
        profile.revalidate_owned_paths()?;
        Ok(profile)
    }
}

#[derive(Debug)]
struct PinnedDirectory {
    path: PathBuf,
    file: File,
}
impl PinnedDirectory {
    fn verify(&self) -> Result<(), ProfileError> {
        let current = open_directory(&self.path)?;
        if file_identity(&current)? != file_identity(&self.file)? {
            return Err(ProfileError("leased directory identity changed".into()));
        }
        Ok(())
    }
}
fn pin_ancestors(path: &Path) -> Result<Vec<PinnedDirectory>, ProfileError> {
    let mut current = PathBuf::new();
    let mut directories = Vec::new();
    for part in path.components() {
        current.push(part);
        if matches!(part, Component::Prefix(_)) {
            continue;
        }
        directories.push(PinnedDirectory {
            path: current.clone(),
            file: open_directory(&current)?,
        });
    }
    Ok(directories)
}
fn open_directory(path: &Path) -> Result<File, ProfileError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // BACKUP_SEMANTICS + OPEN_REPARSE_POINT, read/write sharing but no delete.
        options.custom_flags(0x02000000 | 0x00200000).share_mode(3);
    }
    let file = options.open(path).map_err(io_error)?;
    let metadata = file.metadata().map_err(io_error)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(ProfileError("reparse directory forbidden".into()));
        }
    }
    if !metadata.is_dir() {
        return Err(ProfileError("directory identity unavailable".into()));
    }
    Ok(file)
}
fn open_marker(path: &Path) -> Result<File, ProfileError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1).custom_flags(0x00200000);
    }
    options.open(path).map_err(io_error)
}
fn validate_marker(file: File) -> Result<(), ProfileError> {
    let mut content = String::new();
    file.take(4097)
        .read_to_string(&mut content)
        .map_err(io_error)?;
    if content.len() > 4096 {
        return Err(ProfileError("fixture marker exceeds bound".into()));
    }
    let marker: serde_json::Value = serde_json::from_str(&content)
        .map_err(|_| ProfileError("invalid fixture marker".into()))?;
    if marker["schemaVersion"] != 1
        || marker["purpose"] != "MuseBench disposable Rust migration fixture"
        || marker["seed"] != 20261105
    {
        return Err(ProfileError("fixture marker contract mismatch".into()));
    }
    Ok(())
}
#[cfg(windows)]
fn file_identity(file: &File) -> Result<(u64, u64), ProfileError> {
    let info = file_information(file)?;
    Ok((info[7] as u64, ((info[11] as u64) << 32) | info[12] as u64))
}
#[cfg(windows)]
fn file_link_count(file: &File) -> Result<u64, ProfileError> {
    Ok(file_information(file)?[10] as u64)
}
#[cfg(windows)]
fn file_information(file: &File) -> Result<[u32; 13], ProfileError> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(handle: *mut c_void, information: *mut u32) -> i32;
    }
    // BY_HANDLE_FILE_INFORMATION is thirteen DWORDs: volume at7, file index11/12.
    let mut info = [0u32; 13];
    // SAFETY: valid owned file handle, correctly sized/aligned output storage.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    Ok(info)
}
#[cfg(unix)]
fn file_identity(file: &File) -> Result<(u64, u64), ProfileError> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata().map_err(io_error)?;
    Ok((metadata.dev(), metadata.ino()))
}
#[cfg(unix)]
fn file_link_count(file: &File) -> Result<u64, ProfileError> {
    use std::os::unix::fs::MetadataExt;
    Ok(file.metadata().map_err(io_error)?.nlink())
}

pub fn required_data_dir(args: &[String]) -> Result<PathBuf, ProfileError> {
    required_profile_path(args, "--data-dir")
}

pub fn required_fixture_root(args: &[String]) -> Result<PathBuf, ProfileError> {
    required_profile_path(args, "--fixture-root")
}

fn required_profile_path(args: &[String], flag: &str) -> Result<PathBuf, ProfileError> {
    let positions: Vec<_> = args
        .iter()
        .enumerate()
        .filter(|(_, value)| value.as_str() == flag)
        .map(|(i, _)| i)
        .collect();
    if positions.len() != 1 {
        return Err(ProfileError(format!(
            "exactly one explicit {flag} is required"
        )));
    }
    let value = args
        .get(positions[0] + 1)
        .filter(|value| !value.is_empty() && !value.starts_with("--"))
        .ok_or_else(|| ProfileError(format!("{flag} requires a path")))?;
    Ok(PathBuf::from(value))
}

fn io_error(error: std::io::Error) -> ProfileError {
    ProfileError(error.to_string())
}

fn readback_publication_error(error: ProfileError) -> ProfileError {
    ProfileError(format!("{error}; code-readback-result.json may be incomplete or unconfirmed; inspect the disposable fixture before retrying"))
}

#[cfg(test)]
mod readback_publication_tests {
    use super::*;

    #[test]
    fn failed_readback_publication_reports_possible_partial_file() {
        let error = readback_publication_error(ProfileError("write failed".into()));
        assert!(error.0.contains("write failed"));
        assert!(error.0.contains("code-readback-result.json"));
        assert!(error.0.contains("incomplete or unconfirmed"));
    }
}

fn finish_observation_write(
    result: Result<(), ProfileError>,
    temporary: &Path,
    remove: impl FnOnce() -> std::io::Result<()>,
) -> Result<(), ProfileError> {
    match result {
        Ok(()) => Ok(()),
        Err(original) => match remove() {
            Ok(()) => Err(original),
            Err(cleanup) => Err(ProfileError(format!(
                "{original}; cleanup of temporary file {} failed: {cleanup}; file may remain",
                temporary.display()
            ))),
        },
    }
}

#[cfg(windows)]
fn delete_owned_observation(file: &File) -> std::io::Result<()> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetFileInformationByHandle(handle: *mut c_void, class: i32, info: *const c_void, size: u32) -> i32;
    }
    // FILE_DISPOSITION_INFO contains a single Windows BOOL. The handle and
    // the stack-backed input remain live for this synchronous call.
    let delete: i32 = 1;
    let ok = unsafe { SetFileInformationByHandle(file.as_raw_handle(), 4, (&delete as *const i32).cast(), 4) };
    if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(not(windows))]
fn delete_owned_observation(_file: &File) -> std::io::Result<()> {
    // No portable handle-relative unlink exists; report the retained entry.
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "safe handle-based cleanup unavailable"))
}

#[cfg(test)]
mod observation_cleanup_tests {
    use super::*;

    #[test]
    fn failed_cleanup_reports_original_and_possible_leftover() {
        let temporary = Path::new("owned-observation.tmp");
        let error = finish_observation_write(
            Err(ProfileError("write failed".into())),
            temporary,
            || {
                Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "removal denied"))
            },
        ).unwrap_err();
        assert!(error.0.contains("write failed"));
        assert!(error.0.contains("owned-observation.tmp"));
        assert!(error.0.contains("removal denied"));
        assert!(error.0.contains("may remain"));
    }

    #[test]
    fn successful_publication_never_requests_cleanup() {
        assert!(finish_observation_write(Ok(()), Path::new("owned.tmp"), || {
            panic!("published observation must not be deleted")
        }).is_ok());
    }

    #[test]
    fn successful_cleanup_preserves_original_error() {
        let error = finish_observation_write(
            Err(ProfileError("write failed".into())), Path::new("owned.tmp"), || Ok(()),
        ).unwrap_err();
        assert_eq!(error.0, "write failed");
    }

    #[test]
    fn failed_publication_and_cleanup_report_owned_temporary_file() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("muse-observation-fault-{}-{nonce}", std::process::id()));
        let data = root.join("profiles/run");
        fs::create_dir_all(&data).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"),
            r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        // A directory at the fixed destination makes the real rename fail.
        fs::create_dir(data.join("pilot-semantics.json")).unwrap();
        let profile = PilotProfile::open(&root, &data).unwrap();
        let error = profile.write_observation_with_cleanup(
            ObservationFile::PilotSemantics, b"complete bytes", |_| {
                Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "injected cleanup denial"))
            },
        ).unwrap_err();
        let leftovers: Vec<_> = fs::read_dir(&data).unwrap().map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "tmp")).collect();
        assert_eq!(leftovers.len(), 1);
        assert_eq!(fs::read(&leftovers[0]).unwrap(), b"complete bytes");
        // The writer uses the canonical leased data path, which on Windows
        // can have a verbatim prefix absent from the temporary root spelling.
        let owned_path = profile.data_dir.join(leftovers[0].file_name().unwrap());
        assert_eq!(fs::canonicalize(&leftovers[0]).unwrap(), fs::canonicalize(&owned_path).unwrap());
        assert!(error.0.contains(&owned_path.display().to_string()));
        assert!(error.0.contains("injected cleanup denial"));
        assert!(error.0.contains("may remain"));
        assert!(error.0.contains("cleanup of temporary file"));
        drop(profile);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn cleanup_deletes_held_file_not_substituted_path() {
        use std::os::windows::fs::OpenOptionsExt;
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("muse-observation-test-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let original = dir.join("original.tmp");
        let moved = dir.join("moved.tmp");
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).access_mode(0x4000_0000 | 0x0001_0000);
        let held = options.open(&original).unwrap();
        fs::rename(&original, &moved).unwrap();
        fs::write(&original, b"replacement").unwrap();
        delete_owned_observation(&held).unwrap();
        drop(held);
        assert!(!moved.exists());
        assert_eq!(fs::read(&original).unwrap(), b"replacement");
        fs::remove_file(original).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}

fn profile_identity(path: &Path) -> Result<PathBuf, ProfileError> {
    let text = path.to_str().ok_or_else(|| ProfileError("profile path is not Unicode".into()))?;
    #[cfg(windows)]
    {
        let normalized = text.replace('/', "\\").to_lowercase();
        if let Some(unc) = normalized.strip_prefix(r"\\?\unc\") {
            return Ok(PathBuf::from(format!(r"\\{unc}")));
        }
        Ok(PathBuf::from(normalized.strip_prefix(r"\\?\").unwrap_or(&normalized)))
    }
    #[cfg(not(windows))]
    { Ok(PathBuf::from(text.to_lowercase())) }
}

fn protect_appdata(base: &Path, roots: &mut Vec<PathBuf>) -> Result<(), ProfileError> {
    // Resolve the parent only. The installed app directories need not exist,
    // and their contents and metadata are not needed for this comparison.
    let literal = profile_identity(base)?;
    let resolved = match fs::canonicalize(base) {
        Ok(path) => Some(profile_identity(&path)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(io_error(error)),
    };
    for parent in std::iter::once(literal).chain(resolved) {
        for name in ["musebench", "musebench-desktop", "local.musebench"] {
            roots.push(parent.join(name));
        }
    }
    Ok(())
}

fn protected_profile_roots() -> Result<Vec<PathBuf>, ProfileError> {
    let mut roots = Vec::new();
    for env in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(env).filter(|base| !base.is_empty()) {
            protect_appdata(Path::new(&base), &mut roots)?;
        }
    }
    Ok(roots)
}

fn reject_installed_location(path: &Path, protected: &[PathBuf]) -> Result<(), ProfileError> {
    let location = profile_identity(path)?;
    if protected.iter().any(|root| location.starts_with(root)) {
        return Err(ProfileError("installed application profiles are forbidden".into()));
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod profile_identity_tests {
    use super::*;

    #[test]
    fn fixture_identity_rejects_installed_descendants_and_preserves_siblings() {
        let roots = [PathBuf::from(r"c:\synthetic\musebench"), PathBuf::from(r"\\host\share\musebench")];
        for path in [r"C:\Synthetic\MuseBench", r"\\?\C:\synthetic\MUSEBENCH\profiles\one",
                     r"C:/synthetic/musebench/child", r"\\?\UNC\HOST\share\MuseBench\child"] {
            assert!(reject_installed_location(Path::new(path), &roots).is_err(), "{path}");
        }
        assert!(reject_installed_location(Path::new(r"C:\synthetic\MuseBenchOther"), &roots).is_ok());
    }

    #[test]
    fn fixture_identity_rejects_lossy_unicode() {
        use std::os::windows::ffi::OsStringExt;
        let path = std::ffi::OsString::from_wide(&[0xd800]);
        assert!(profile_identity(Path::new(&path)).is_err());
    }

    #[test]
    fn fixture_identity_checks_disposable_parent_without_installed_children() {
        let base = std::env::temp_dir();
        let mut roots = Vec::new();
        protect_appdata(&base, &mut roots).unwrap();
        let canonical = fs::canonicalize(&base).unwrap();
        for name in ["MuseBench", "musebench", "musebench-desktop", "local.musebench"] {
            for dir in [&base, &canonical] {
                assert!(reject_installed_location(&dir.join(name).join("profiles"), &roots).is_err());
            }
        }
    }
}

fn reject_links(path: &Path) -> Result<(), ProfileError> {
    if !path.is_absolute() {
        return Err(ProfileError("absolute fixture paths required".into()));
    }
    let mut current = PathBuf::new();
    for part in path.components() {
        if matches!(part, Component::ParentDir | Component::CurDir) {
            return Err(ProfileError("relative traversal forbidden".into()));
        }
        current.push(part);
        if matches!(part, Component::Prefix(_)) {
            continue;
        }
        let metadata = fs::symlink_metadata(&current).map_err(io_error)?;
        #[cfg(windows)]
        let link = {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let link = metadata.file_type().is_symlink();
        if link {
            return Err(ProfileError(
                "symlink or reparse-point ancestor forbidden".into(),
            ));
        }
    }
    Ok(())
}

// Closed fixed slots. The original profile remains the authority for all I/O.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaseReceiptSlot {
    Armed,
    Active,
    Checkpoint(u8),
    Guard,
    Terminal,
    Failure,
    SourceClosed,
    LateCloseObservation,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiRequestSlot {
    Ready,
    Started,
    Ended,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspacePhaseSlot {
    Started,
    LastAction,
    Ended,
}
#[derive(Debug, PartialEq, Eq)]
pub enum PhaseRead {
    Pending,
    Present(Vec<u8>),
}

impl PhaseReceiptSlot {
    fn name(self) -> Result<String, ProfileError> {
        let name = match self {
            Self::Armed => "armed",
            Self::Active => "active",
            Self::Guard => "guard",
            Self::Terminal => "terminal",
            Self::Failure => "failure",
            Self::SourceClosed => "source-closed",
            Self::LateCloseObservation => "late-close-observation",
            Self::Checkpoint(i) if i <= 11 => return Ok(format!("checkpoint-{i:02}.json")),
            Self::Checkpoint(_) => return Err(ProfileError("invalid checkpoint".into())),
        };
        Ok(format!("{name}.json"))
    }
}
impl UiRequestSlot {
    fn name(self) -> &'static str {
        match self {
            Self::Ready => "ui-ready.json",
            Self::Started => "ui-started.json",
            Self::Ended => "ui-ended.json",
        }
    }
}

#[cfg(windows)]
#[derive(Debug)]
struct PhaseFiles {
    directory: Option<File>,
    attempted: [bool; 6],
}

#[cfg(windows)]
mod phase_native {
    use crate::nt_file::{UnicodeString, ObjectAttributes, IoStatusBlock as IoStatus, NtCreateFile};
    use super::*;
    use std::{
        ffi::c_void,
        os::windows::{
            fs::MetadataExt,
            io::{AsRawHandle, FromRawHandle, IntoRawHandle},
        },
    };
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    pub(super) fn close_checked(file: File) -> Result<(), ProfileError> {
        let handle = file.into_raw_handle();
        // SAFETY: ownership was transferred once from File; no further access follows.
        if unsafe { CloseHandle(handle) } == 0 {
            return Err(io_error(std::io::Error::last_os_error()));
        }
        Ok(())
    }
    // All callers pass a closed enum-derived single component, or the one fixed directory name.
    pub(super) fn open(
        parent: &File,
        name: &str,
        create: bool,
        directory: bool,
    ) -> Result<Option<File>, ProfileError> {
        if name.is_empty()
            || name.len() > 255
            || name.contains(['\\', '/', ':', '\0'])
            || matches!(name, "." | "..")
        {
            return Err(ProfileError("invalid fixed phase component".into()));
        }
        let mut units: Vec<u16> = name.encode_utf16().collect();
        let len = u16::try_from(units.len() * 2)
            .map_err(|_| ProfileError("phase component too long".into()))?;
        let mut unicode = UnicodeString {
            length: len,
            maximum_length: len,
            buffer: units.as_mut_ptr(),
        };
        let attrs = ObjectAttributes {
            length: std::mem::size_of::<ObjectAttributes>() as u32,
            root: parent.as_raw_handle(),
            name: &mut unicode,
            attributes: 0x40 | 0x1000,
            security: std::ptr::null_mut(),
            qos: std::ptr::null_mut(),
        };
        let mut handle = std::ptr::null_mut();
        let mut io = IoStatus {
            status_or_pointer: 0,
            information: 0,
        };
        let access = if directory {
            0x20 | 0x80 | 0x100000
        } else {
            1 | 0x80 | 0x100000 | if create { 2 } else { 0 }
        };
        // SAFETY: retained parent, validated single component and ABI copied from the independently tested ordinary-profile primitive.
        let status = unsafe {
            NtCreateFile(
                &mut handle,
                access,
                &attrs,
                &mut io,
                std::ptr::null(),
                if directory { 0x10 } else { 0x80 },
                if directory || !create { 3 } else { 1 },
                if create { 2 } else { 1 },
                0x20 | if directory { 1 } else { 0x40 },
                std::ptr::null(),
                0,
            )
        };
        let owned = if !handle.is_null() && handle as isize != -1 {
            Some(unsafe { File::from_raw_handle(handle) })
        } else {
            None
        };
        if !create && status as u32 == 0xc0000034 && owned.is_none() {
            return Ok(None);
        }
        if status != 0
            || io.status_or_pointer as i32 != 0
            || io.information != if create { 2 } else { 1 }
        {
            return Err(ProfileError(format!(
                "phase open failed ({:08x})",
                status as u32
            )));
        }
        let file = owned.ok_or_else(|| ProfileError("phase handle missing".into()))?;
        let md = file.metadata().map_err(io_error)?;
        if md.file_attributes() & 0x400 != 0
            || (directory && !md.is_dir())
            || (!directory && !md.is_file())
        {
            return Err(ProfileError("phase reparse or wrong type".into()));
        }
        let identity = file_identity(&file)?;
        if identity.0 == 0 || identity.1 == 0 || (!directory && file_link_count(&file)? != 1) {
            return Err(ProfileError("phase identity or links invalid".into()));
        }
        Ok(Some(file))
    }
}

#[cfg(windows)]
impl PilotProfile {
    fn phase_dir<'a>(&self, held: &'a mut Option<File>) -> Result<Option<&'a File>, ProfileError> {
        self.revalidate_owned_paths()?;
        let parent = &self
            .directories
            .last()
            .ok_or_else(|| ProfileError("data handle missing".into()))?
            .file;
        let named = phase_native::open(parent, "continuation-phase-v3", false, true)?;
        match (held.as_ref(), named) {
            (None, None) => return Ok(None),
            (Some(_), None) => return Err(ProfileError("retained phase directory missing".into())),
            (Some(old), Some(current)) => {
                if file_identity(old)? != file_identity(&current)? {
                    return Err(ProfileError("phase directory changed".into()));
                }
            }
            (None, Some(current)) => *held = Some(current),
        }
        Ok(held.as_ref())
    }
    fn phase_verify(&self, dir: &File) -> Result<(), ProfileError> {
        self.revalidate_owned_paths()?;
        let parent = &self
            .directories
            .last()
            .ok_or_else(|| ProfileError("data handle missing".into()))?
            .file;
        let named = phase_native::open(parent, "continuation-phase-v3", false, true)?
            .ok_or_else(|| ProfileError("phase directory missing".into()))?;
        if file_identity(dir)? != file_identity(&named)? {
            return Err(ProfileError("phase directory changed".into()));
        }
        Ok(())
    }
    fn phase_verify_file(
        dir: &File,
        name: &str,
        held: &File,
        size: u64,
    ) -> Result<(), ProfileError> {
        let before = held.metadata().map_err(io_error)?;
        let named = phase_native::open(dir, name, false, false)?
            .ok_or_else(|| ProfileError("phase entry missing".into()))?;
        if before.len() != size
            || file_link_count(held)? != 1
            || file_identity(held)? != file_identity(&named)?
            || named.metadata().map_err(io_error)?.len() != size
        {
            return Err(ProfileError("phase entry changed".into()));
        }
        Ok(())
    }
    pub fn read_measurement_phase(
        &self,
        slot: PhaseReceiptSlot,
    ) -> Result<PhaseRead, ProfileError> {
        let name = slot.name()?;
        let marker_name = format!("{name}.ready");
        let mut guard = self
            .phase_files
            .lock()
            .map_err(|_| ProfileError("phase owner poisoned".into()))?;
        let Some(dir) = self.phase_dir(&mut guard.directory)? else {
            return Ok(PhaseRead::Pending);
        };
        #[cfg(test)]
        phase_test::hit(phase_test::Point::AfterParentCheck)?;
        let Some(marker) = phase_native::open(dir, &marker_name, false, false)? else {
            self.phase_verify(dir)?;
            return Ok(PhaseRead::Pending);
        };
        Self::phase_verify_file(dir, &marker_name, &marker, 0)?;
        let mut data = phase_native::open(dir, &name, false, false)?
            .ok_or_else(|| ProfileError("marked phase data missing".into()))?;
        let before = data.metadata().map_err(io_error)?;
        if before.len() > 16384 {
            return Err(ProfileError("phase data exceeds bound".into()));
        }
        let mut bytes = Vec::new();
        (&mut data)
            .take(16385)
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        if bytes.len() as u64 != before.len() || std::str::from_utf8(&bytes).is_err() {
            return Err(ProfileError("phase bytes invalid".into()));
        }
        let after = data.metadata().map_err(io_error)?;
        if before.len() != after.len()
            || before.modified().map_err(io_error)? != after.modified().map_err(io_error)?
        {
            return Err(ProfileError("phase data changed".into()));
        }
        Self::phase_verify_file(dir, &name, &data, before.len())?;
        let mut reread = phase_native::open(dir, &name, false, false)?
            .ok_or_else(|| ProfileError("phase data disappeared".into()))?;
        if file_identity(&reread)? != file_identity(&data)? {
            return Err(ProfileError("phase data identity changed".into()));
        }
        let mut again = Vec::new();
        (&mut reread)
            .take(16385)
            .read_to_end(&mut again)
            .map_err(io_error)?;
        if again != bytes {
            return Err(ProfileError("phase data changed during read".into()));
        }
        Self::phase_verify_file(dir, &name, &data, before.len())?;
        Self::phase_verify_file(dir, &marker_name, &marker, 0)?;
        self.phase_verify(dir)?;
        Ok(PhaseRead::Present(bytes))
    }
    pub fn workspace_phase_directory_present(&self) -> Result<bool, ProfileError> {
        let mut guard = self.phase_files.lock()
            .map_err(|_| ProfileError("phase owner poisoned".into()))?;
        Ok(self.phase_dir(&mut guard.directory)?.is_some())
    }

    pub fn publish_workspace_phase(
        &self,
        slot: WorkspacePhaseSlot,
        bytes: &[u8],
    ) -> Result<(), ProfileError> {
        let (name, index) = match slot {
            WorkspacePhaseSlot::Started => ("workspace-started.json", 3),
            WorkspacePhaseSlot::LastAction => ("workspace-last-action.json", 4),
            WorkspacePhaseSlot::Ended => ("workspace-ended.json", 5),
        };
        self.publish_held_phase(name, index, bytes)
    }

    pub fn publish_measurement_phase(
        &self,
        slot: UiRequestSlot,
        bytes: &[u8],
    ) -> Result<(), ProfileError> {
        let index = match slot {
            UiRequestSlot::Ready => 0,
            UiRequestSlot::Started => 1,
            UiRequestSlot::Ended => 2,
        };
        self.publish_held_phase(slot.name(), index, bytes)
    }

    fn publish_held_phase(&self, name: &str, index: usize, bytes: &[u8]) -> Result<(), ProfileError> {
        if bytes.is_empty() || bytes.len() > 16384 || std::str::from_utf8(bytes).is_err() {
            return Err(ProfileError("invalid phase publication bytes".into()));
        }
        let marker_name = format!("{name}.ready");
        let mut guard = self
            .phase_files
            .lock()
            .map_err(|_| ProfileError("phase owner poisoned".into()))?;
        if self.phase_dir(&mut guard.directory)?.is_none() {
            return Err(ProfileError("phase directory missing".into()));
        }
        if guard.attempted[index] {
            return Err(ProfileError("phase publication already attempted".into()));
        }
        // Reservation is sticky even if the filesystem entry later disappears.
        guard.attempted[index] = true;
        let dir = guard
            .directory
            .as_ref()
            .ok_or_else(|| ProfileError("phase directory missing".into()))?;
        #[cfg(test)]
        phase_test::hit(phase_test::Point::AfterParentCheck)?;
        #[cfg(test)]
        phase_test::hit(phase_test::Point::BeforeDataCreate)?;
        let mut data = phase_native::open(dir, name, true, false)?
            .ok_or_else(|| ProfileError("phase create failed".into()))?;
        #[cfg(test)]
        phase_test::hit(phase_test::Point::AfterDataCreate)?;
        data.write_all(bytes).map_err(io_error)?;
        #[cfg(test)]
        phase_test::hit(phase_test::Point::AfterDataWrite)?;
        #[cfg(test)]
        phase_test::hit(phase_test::Point::BeforeDataSync)?;
        data.sync_all().map_err(io_error)?;
        #[cfg(test)]
        phase_test::hit(phase_test::Point::AfterDataSync)?;
        Self::phase_verify_file(dir, name, &data, bytes.len() as u64)?;
        let created_identity = file_identity(&data)?;
        #[cfg(test)]
        phase_test::hit(phase_test::Point::BeforeDataClose)?;
        phase_native::close_checked(data)?;
        let mut check = phase_native::open(dir, name, false, false)?
            .ok_or_else(|| ProfileError("created data missing".into()))?;
        if file_identity(&check)? != created_identity {
            return Err(ProfileError("created data identity changed".into()));
        }
        let mut actual = Vec::new();
        (&mut check)
            .take(16385)
            .read_to_end(&mut actual)
            .map_err(io_error)?;
        if actual != bytes {
            return Err(ProfileError("created data changed".into()));
        }
        Self::phase_verify_file(dir, name, &check, bytes.len() as u64)?;
        drop(check);
        self.phase_verify(dir)?;
        #[cfg(test)]
        phase_test::hit(phase_test::Point::BeforeMarkerCreate)?;
        let marker = phase_native::open(dir, &marker_name, true, false)?
            .ok_or_else(|| ProfileError("phase marker create failed".into()))?;
        #[cfg(test)]
        phase_test::hit(phase_test::Point::BeforeMarkerSync)?;
        marker.sync_all().map_err(io_error)?;
        Self::phase_verify_file(dir, &marker_name, &marker, 0)?;
        let marker_identity = file_identity(&marker)?;
        #[cfg(test)]
        phase_test::hit(phase_test::Point::BeforeMarkerClose)?;
        phase_native::close_checked(marker)?;
        let marker_check = phase_native::open(dir, &marker_name, false, false)?
            .ok_or_else(|| ProfileError("phase marker disappeared".into()))?;
        if file_identity(&marker_check)? != marker_identity {
            return Err(ProfileError("phase marker identity changed".into()));
        }
        Self::phase_verify_file(dir, &marker_name, &marker_check, 0)?;
        self.phase_verify(dir)
    }
}
#[cfg(not(windows))]
impl PilotProfile {
    pub fn publish_workspace_phase(
        &self,
        _slot: WorkspacePhaseSlot,
        _bytes: &[u8],
    ) -> Result<(), ProfileError> {
        Err(ProfileError("held-relative phase files unavailable".into()))
    }
    pub fn read_measurement_phase(
        &self,
        _slot: PhaseReceiptSlot,
    ) -> Result<PhaseRead, ProfileError> {
        Err(ProfileError("held-relative phase files unavailable".into()))
    }
    pub fn publish_measurement_phase(
        &self,
        _slot: UiRequestSlot,
        _bytes: &[u8],
    ) -> Result<(), ProfileError> {
        Err(ProfileError("held-relative phase files unavailable".into()))
    }
}

#[cfg(test)]
#[path = "../tests/continuation_phase_files/cases.rs"]
mod continuation_phase_files;

// Finite test-owned fault configuration. Implementation invokes these boundaries
// only under cfg(test); no production request can select paths or callbacks.
#[cfg(test)]
mod phase_test {
    use std::cell::RefCell;
    use std::path::PathBuf;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Point {
        AfterParentCheck,
        BeforeDataCreate,
        AfterDataCreate,
        AfterDataWrite,
        BeforeDataSync,
        AfterDataSync,
        BeforeDataClose,
        BeforeMarkerCreate,
        BeforeMarkerSync,
        BeforeMarkerClose,
    }
    #[derive(Debug)]
    pub(super) enum Action {
        Fail,
        Substitute { phase: PathBuf, held: PathBuf },
    }
    thread_local! { static NEXT: RefCell<Option<(Point, Action)>> = const { RefCell::new(None) }; }
    pub(super) fn set(point: Point, action: Action) {
        NEXT.with(|next| *next.borrow_mut() = Some((point, action)));
    }
    pub(super) fn was_fired() -> bool {
        NEXT.with(|next| next.borrow().is_none())
    }
    pub(super) fn hit(point: Point) -> Result<(), super::ProfileError> {
        let action = NEXT.with(|next| {
            let mut next = next.borrow_mut();
            if next
                .as_ref()
                .is_some_and(|(expected, _)| *expected == point)
            {
                next.take().map(|(_, action)| action)
            } else {
                None
            }
        });
        match action {
            None => Ok(()),
            Some(Action::Fail) => Err(super::ProfileError("injected phase failure".into())),
            Some(Action::Substitute { phase, held }) => {
                // A retained no-delete-sharing parent should deny this on Windows.
                // If the OS allows it, the replacement is an adversarial sentinel.
                if std::fs::rename(&phase, &held).is_ok() {
                    std::fs::create_dir(&phase).map_err(super::io_error)?;
                    std::fs::write(phase.join("armed.json"), b"alternate")
                        .map_err(super::io_error)?;
                    std::fs::write(phase.join("armed.json.ready"), []).map_err(super::io_error)?;
                }
                Ok(())
            }
        }
    }
}
