use serde::Serialize;
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Component, Path, PathBuf},
};

#[derive(Debug)]
pub struct StorageError(pub &'static str);
impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for StorageError {}
pub(super) type Result<T> = std::result::Result<T, StorageError>;
pub(super) fn io<T>(r: std::io::Result<T>) -> Result<T> {
    r.map_err(|_| StorageError("IO"))
}
pub(super) fn nonce() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS entropy required");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LeaseMode {
    Read,
    Write,
    Snapshot,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerReceipt {
    pub schema_version: u8,
    pub fixture_id: String,
    pub store_id: &'static str,
    pub session_id: String,
    pub generation: String,
    pub pid: u32,
    pub process_start_identity: String,
    pub root_identity: String,
    pub mode: LeaseMode,
    pub outcome: &'static str,
}
// Compare canonical paths as Windows spellings, including extended and UNC
// prefixes. Reject unrepresentable paths instead of comparing lossy names.
fn identity_spelling(path: &Path) -> Result<String> {
    let value = path.to_str().ok_or(StorageError("PATH_UNSAFE"))?.replace('/', "\\");
    let value = if let Some(tail) = value.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{tail}")
    } else {
        value.strip_prefix(r"\\?\").unwrap_or(&value).to_owned()
    };
    Ok(value.trim_end_matches('\\').to_lowercase())
}

fn within_identity(root: &str, base: &str) -> bool {
    root == base || root.strip_prefix(base).is_some_and(|tail| tail.starts_with('\\'))
}

fn reject_installed_identity(root: &Path) -> Result<()> {
    let root = identity_spelling(root)?;
    for key in ["APPDATA", "LOCALAPPDATA"] {
        let Some(base) = std::env::var_os(key) else { continue };
        let base = io(fs::canonicalize(PathBuf::from(base)))?;
        for name in ["MuseBench", "musebench-desktop", "local.musebench"] {
            let candidate = base.join(name);
            let canonical = match fs::canonicalize(&candidate) {
                Ok(path) => path,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => candidate,
                Err(_) => return Err(StorageError("PATH_UNSAFE")),
            };
            if within_identity(&root, &identity_spelling(&canonical)?) {
                return Err(StorageError("PATH_UNSAFE"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod identity_spelling_tests {
    use super::*;

    #[test]
    fn installed_identity_comparison_respects_prefixes_and_component_boundaries() {
        let base = identity_spelling(Path::new(r"C:\Users\A\AppData\MuseBench")).unwrap();
        let child = identity_spelling(Path::new(r"\\?\C:\Users\A\AppData\MuseBench\profile")).unwrap();
        let sibling = identity_spelling(Path::new(r"C:\Users\A\AppData\MuseBenchFixture")).unwrap();
        assert!(within_identity(&child, &base));
        assert!(within_identity(&base, &base));
        assert!(!within_identity(&sibling, &base));
        assert_eq!(
            identity_spelling(Path::new(r"\\?\UNC\server\share\folder")).unwrap(),
            identity_spelling(Path::new(r"\\server\share\folder")).unwrap()
        );
    }
}

#[derive(Debug)]
pub struct FixtureCapability {
    pub(super) root: PathBuf,
    directories: Vec<(PathBuf, File)>,
    marker: File,
    id: String,
}
impl FixtureCapability {
    pub fn open(root: &Path) -> Result<Self> {
        // Deny installed identities before reading any marker/content.
        let spelling = root
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('/', "\\")
            .to_lowercase();
        for key in ["APPDATA", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(key) {
                for name in ["MuseBench", "musebench-desktop", "local.musebench"] {
                    let forbidden = PathBuf::from(&base)
                        .join(name)
                        .to_string_lossy()
                        .replace('/', "\\")
                        .to_lowercase();
                    if spelling == forbidden || spelling.starts_with(&(forbidden + "\\")) {
                        return Err(StorageError("PATH_UNSAFE"));
                    }
                }
            }
        }
        reject_links(root)?;
        let root = io(fs::canonicalize(root))?;
        reject_installed_identity(&root)?;
        let mut directories = Vec::new();
        let mut p = PathBuf::new();
        for part in root.components() {
            p.push(part);
            if matches!(part, Component::Prefix(_)) {
                continue;
            }
            directories.push((p.clone(), open(&p, true, false)?));
        }
        let marker_path = root.join("migration-fixture.json");
        reject_links(&marker_path)?;
        let marker = open(&marker_path, false, false)?;
        validate_marker(&marker)?;
        let fixture = Self {
            root,
            directories,
            marker,
            id: nonce(),
        };
        fixture.verify()?;
        Ok(fixture)
    }
    pub(super) fn verify(&self) -> Result<()> {
        reject_links(&self.root)?;
        for (p, f) in &self.directories {
            if identity(&open(p, true, false)?)? != identity(f)? {
                return Err(StorageError("STALE_OWNER"));
            }
        }
        let current = open(&self.root.join("migration-fixture.json"), false, false)?;
        if identity(&current)? != identity(&self.marker)? {
            return Err(StorageError("STALE_OWNER"));
        }
        validate_marker(&current)
    }
}
#[derive(Debug)]
pub struct ProfileLease {
    pub(super) fixture: FixtureCapability,
    lock: File,
    receipt: OwnerReceipt,
}
impl ProfileLease {
    pub fn acquire(fixture: FixtureCapability, mode: LeaseMode) -> Result<Self> {
        Self::acquire_lock(fixture, mode, true)
    }
    /// Mutating a selected disposable fixture requires its existing original lock.
    pub fn acquire_existing_write(fixture: FixtureCapability) -> Result<Self> {
        Self::acquire_lock(fixture, LeaseMode::Write, false)
    }
    /// Review an already captured fixture without creating a lock or any data.
    pub fn acquire_existing_read(fixture: FixtureCapability) -> Result<Self> {
        Self::acquire_lock(fixture, LeaseMode::Read, false)
    }
    fn acquire_lock(fixture: FixtureCapability, mode: LeaseMode, create: bool) -> Result<Self> {
        fixture.verify()?;
        let path = fixture.root.join(".storage-owner.lock");
        if path.exists() {
            reject_links(&path)?
        }
        let lock = open(&path, false, create)?;
        lock.try_lock().map_err(|_| StorageError("BUSY"))?;
        let generation = nonce();
        let receipt = OwnerReceipt {
            schema_version: 1,
            fixture_id: fixture.id.clone(),
            store_id: "controller",
            session_id: nonce(),
            generation,
            pid: std::process::id(),
            process_start_identity: process_identity(),
            root_identity: format!(
                "{:?}",
                identity(
                    &fixture
                        .directories
                        .last()
                        .ok_or(StorageError("PATH_UNSAFE"))?
                        .1
                )?
            ),
            mode,
            outcome: "held",
        };
        let result = Self {
            fixture,
            lock,
            receipt,
        };
        result.verify()?;
        Ok(result)
    }
    pub fn receipt(&self) -> OwnerReceipt {
        self.receipt.clone()
    }
    pub fn verify(&self) -> Result<()> {
        self.fixture.verify()?;
        let path = self.fixture.root.join(".storage-owner.lock");
        reject_links(&path)?;
        let file = open(&path, false, false)?;
        if identity(&file)? != identity(&self.lock)? || links(&self.lock)? != 1 {
            return Err(StorageError("STALE_OWNER"));
        }
        Ok(())
    }
    pub fn verify_receipt(&self, receipt: &OwnerReceipt) -> Result<()> {
        self.verify()?;
        if &self.receipt != receipt {
            return Err(StorageError("STALE_OWNER"));
        }
        Ok(())
    }
}
fn process_identity() -> String {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(nonce).clone()
}
fn validate_marker(file: &File) -> Result<()> {
    if links(file)? != 1 || io(file.metadata())?.len() > 1024 {
        return Err(StorageError("PATH_UNSAFE"));
    }
    let mut bytes = Vec::new();
    io(io(file.try_clone())?.take(1025).read_to_end(&mut bytes))?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| StorageError("INVALID"))?;
    if value.as_object().map(|o| o.len()) != Some(2)
        || value["schemaVersion"] != 1
        || value["purpose"] != "MuseBench disposable storage migration fixture"
    {
        return Err(StorageError("INVALID"));
    }
    Ok(())
}
pub(super) fn open(path: &Path, directory: bool, create: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(create)
        .create(create)
        .truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options
            .share_mode(3)
            .custom_flags(0x00200000 | if directory { 0x02000000 } else { 0 });
    }
    let f = io(options.open(path))?;
    let m = io(f.metadata())?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(StorageError("PATH_UNSAFE"));
        }
    }
    if m.is_dir() != directory || (!directory && (!m.is_file() || links(&f)? != 1)) {
        return Err(StorageError("PATH_UNSAFE"));
    }
    Ok(f)
}
pub(super) fn reject_links(path: &Path) -> Result<()> {
    if !path.is_absolute() {
        return Err(StorageError("PATH_UNSAFE"));
    }
    let mut p = PathBuf::new();
    for c in path.components() {
        if matches!(c, Component::ParentDir | Component::CurDir) {
            return Err(StorageError("PATH_UNSAFE"));
        }
        p.push(c);
        if matches!(c, Component::Prefix(_)) {
            continue;
        }
        let m = io(fs::symlink_metadata(&p))?;
        #[cfg(windows)]
        let link = {
            use std::os::windows::fs::MetadataExt;
            m.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let link = m.file_type().is_symlink();
        if link {
            return Err(StorageError("PATH_UNSAFE"));
        }
    }
    Ok(())
}
#[cfg(windows)]
fn information(f: &File) -> Result<[u32; 13]> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(h: *mut c_void, p: *mut u32) -> i32;
    }
    let mut out = [0; 13];
    // SAFETY: the owned File supplies a live handle; BY_HANDLE_FILE_INFORMATION
    // consists of thirteen DWORDs, matching this aligned output buffer.
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), out.as_mut_ptr()) } == 0 {
        return Err(StorageError("IO"));
    }
    Ok(out)
}
#[cfg(windows)]
pub(super) fn identity(f: &File) -> Result<(u64, u64)> {
    let i = information(f)?;
    Ok((i[7] as u64, ((i[11] as u64) << 32) | i[12] as u64))
}
#[cfg(windows)]
fn links(f: &File) -> Result<u64> {
    Ok(information(f)?[10] as u64)
}
#[cfg(unix)]
pub(super) fn identity(f: &File) -> Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = io(f.metadata())?;
    Ok((m.dev(), m.ino()))
}
#[cfg(unix)]
fn links(f: &File) -> Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(io(f.metadata())?.nlink())
}
