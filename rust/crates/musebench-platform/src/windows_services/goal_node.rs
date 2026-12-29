//! Explicitly selected Node image, pinned to the original controller's build.
use super::*;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};
const NODE_SHA256: &str = "33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b";
const MAX_BYTES: u64 = 128 * 1024 * 1024;

pub struct VerifiedGoalNode {
    file: File,
    path: PathBuf,
    parents: Vec<(PathBuf, File)>,
    identity: (u32, u64),
    selection: String,
    expires: Instant,
    epoch_current: Box<dyn Fn() -> bool + Send + Sync>,
}
impl VerifiedGoalNode {
    pub fn is_current_for(&self, selection: &str) -> bool {
        self.expires > Instant::now() && self.owns_selection(selection)
    }
    pub(crate) fn owns_selection(&self, selection: &str) -> bool {
        self.selection == selection && (self.epoch_current)()
    }
    pub(crate) fn held_image(&self) -> &File {
        &self.file
    }
    pub(crate) fn committed_application_path(&self) -> Result<&Path, PlatformError> {
        for (path, file) in &self.parents {
            check_parent(path, file)?;
        }
        if !self.owns_selection(&self.selection)
            || validate_file(&self.file, FilePurpose::GoalValidationNode)? != self.identity
            || validate_file(
                &open_attributes(&self.path)?,
                FilePurpose::GoalValidationNode,
            )? != self.identity
        {
            return Err(PlatformError::Denied);
        }
        Ok(&self.path)
    }
    pub fn display_name(&self) -> &str {
        "node.exe · pinned original Node"
    }
    pub fn display_path(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }
    #[cfg(test)]
    pub(crate) fn pinned_fixture(selection: &str) -> Result<Self, PlatformError> {
        // The regression runner stages the pinned runtime outside Program Files.
        // Both paths must pass the same identity and digest checks below.
        let image = std::env::var_os("MUSEBENCH_LG_NODE")
            .unwrap_or_else(|| "C:/Program Files/nodejs/node.exe".into());
        let path = Path::new(&image);
        muse_executable::check_picker_path(path)?;
        if !path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("node.exe"))
        {
            return Err(PlatformError::Denied);
        }
        let parents = pin_parents(path)?;
        let mut file = open_file(path, false, false)?;
        let identity = validate_file(&file, FilePurpose::GoalValidationNode)?;
        let size = file.metadata().map_err(|_| PlatformError::Denied)?.len();
        if size == 0 || size > MAX_BYTES {
            return Err(PlatformError::Denied);
        }
        let mut hash = Sha256::new();
        let mut buf = [0u8; 65536];
        let mut total = 0u64;
        loop {
            let n = file.read(&mut buf).map_err(|_| PlatformError::Denied)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            hash.update(&buf[..n]);
        }
        if total != size || format!("{:x}", hash.finalize()) != NODE_SHA256 {
            return Err(PlatformError::Denied);
        }
        let node = Self {
            file,
            path: path.to_owned(),
            parents,
            identity,
            selection: selection.into(),
            expires: Instant::now() + Duration::from_secs(600),
            epoch_current: Box::new(|| true),
        };
        node.committed_application_path()?;
        Ok(node)
    }
}
impl RetainedFiles {
    pub fn consume_goal_node(
        &self,
        grants: &mut FileGrantStore,
        owner: &str,
        grant: &str,
        selection: String,
        epoch_current: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<VerifiedGoalNode, PlatformError> {
        if selection.is_empty() || selection.len() > 4096 || !epoch_current() {
            return Err(PlatformError::Denied);
        }
        let purpose = FilePurpose::GoalValidationNode;
        let owned = grants.consume(owner, grant, purpose)?;
        let mut retained = self
            .0
            .borrow_mut()
            .remove(owned.path())
            .ok_or(PlatformError::Denied)?;
        if retained.owner != owner || retained.purpose != purpose {
            return Err(PlatformError::Denied);
        }
        let mut node = VerifiedGoalNode {
            file: retained.file.take().ok_or(PlatformError::Denied)?,
            path: owned.path().to_owned(),
            parents: retained.parents,
            identity: retained.identity.ok_or(PlatformError::Denied)?,
            selection,
            expires: retained.expires,
            epoch_current: Box::new(epoch_current),
        };
        if !node.is_current_for(&node.selection) {
            return Err(PlatformError::Denied);
        }
        node.committed_application_path()?;
        let mut digest = Sha256::new();
        let mut length = 0u64;
        let mut buf = vec![0u8; 256 * 1024];
        while node.is_current_for(&node.selection) {
            let n = node
                .file
                .read(&mut buf)
                .map_err(|_| PlatformError::Denied)?;
            if n == 0 {
                break;
            }
            length = length.checked_add(n as u64).ok_or(PlatformError::Denied)?;
            if length > MAX_BYTES {
                return Err(PlatformError::Denied);
            }
            digest.update(&buf[..n]);
        }
        if length == 0
            || format!("{:x}", digest.finalize()) != NODE_SHA256
            || !node.is_current_for(&node.selection)
        {
            return Err(PlatformError::Denied);
        }
        node.committed_application_path()?;
        Ok(node)
    }
}

/// A regular, non-linked input and its pinned parent chain. Read and hash the
/// selected bytes from this handle; it denies concurrent writes and renames.
pub(crate) struct HeldGoalInput {
    path: PathBuf,
    file: File,
    parents: Vec<(PathBuf, File)>,
    identity: (u32, u64),
    pub(crate) size: u64,
    pub(crate) digest: [u8; 32],
}
impl HeldGoalInput {
    pub(crate) fn open(path: &Path, max: u64, deadline: Instant) -> Result<Self, PlatformError> {
        validate_path(path)?;
        let parents = pin_parents(path)?;
        let mut file = open_file(path, false, false)?;
        let identity = validate_file(&file, FilePurpose::WorkImport)?;
        let size = file.metadata().map_err(|_| PlatformError::Denied)?.len();
        if size > max {
            return Err(PlatformError::Denied);
        }
        let mut digest = Sha256::new();
        let mut bytes = 0u64;
        let mut buf = [0u8; 65536];
        loop {
            if Instant::now() >= deadline {
                return Err(PlatformError::Denied);
            }
            let n = file.read(&mut buf).map_err(|_| PlatformError::Denied)?;
            if n == 0 {
                break;
            }
            bytes = bytes.checked_add(n as u64).ok_or(PlatformError::Denied)?;
            if bytes > max {
                return Err(PlatformError::Denied);
            }
            digest.update(&buf[..n]);
        }
        if bytes != size {
            return Err(PlatformError::Denied);
        }
        file.seek(SeekFrom::Start(0))
            .map_err(|_| PlatformError::Denied)?;
        let value = Self {
            path: path.to_owned(),
            file,
            parents,
            identity,
            size,
            digest: digest.finalize().into(),
        };
        value.revalidate()?;
        Ok(value)
    }
    pub(crate) fn revalidate(&self) -> Result<(), PlatformError> {
        for (path, file) in &self.parents {
            check_parent(path, file)?;
        }
        if validate_file(&self.file, FilePurpose::WorkImport)? != self.identity
            || validate_file(&open_attributes(&self.path)?, FilePurpose::WorkImport)?
                != self.identity
            || self
                .file
                .metadata()
                .map_err(|_| PlatformError::Denied)?
                .len()
                != self.size
        {
            return Err(PlatformError::Denied);
        }
        Ok(())
    }
    pub(crate) fn read_all(&mut self) -> Result<Vec<u8>, PlatformError> {
        self.revalidate()?;
        self.file
            .seek(SeekFrom::Start(0))
            .map_err(|_| PlatformError::Denied)?;
        let bytes = read_snapshot_bytes(&mut self.file, self.size)?;
        if bytes.len() as u64 != self.size
            || <[u8; 32]>::from(Sha256::digest(&bytes)) != self.digest
        {
            return Err(PlatformError::Denied);
        }
        self.revalidate()?;
        Ok(bytes)
    }
}

// Read at most one byte past the witnessed size so an unexpected change cannot
// turn a stale snapshot into an unbounded allocation.
fn read_snapshot_bytes(input: &mut impl Read, size: u64) -> Result<Vec<u8>, PlatformError> {
    if size > MAX_BYTES { return Err(PlatformError::Denied); }
    let capacity = usize::try_from(size).map_err(|_| PlatformError::Denied)?;
    let limit = size.checked_add(1).ok_or(PlatformError::Denied)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(capacity).map_err(|_| PlatformError::Denied)?;
    input.take(limit).read_to_end(&mut bytes).map_err(|_| PlatformError::Denied)?;
    Ok(bytes)
}

#[cfg(test)]
mod bounded_snapshot_tests {
    use super::*;

    #[test]
    fn snapshot_read_stops_one_byte_past_expected_size() {
        let mut input = std::io::Cursor::new(vec![1u8; 100]);
        assert_eq!(read_snapshot_bytes(&mut input, 4).unwrap().len(), 5);
        assert_eq!(input.position(), 5);
        let mut empty = std::io::Cursor::new(vec![1u8; 2]);
        assert_eq!(read_snapshot_bytes(&mut empty, 0).unwrap().len(), 1);
    }
}
