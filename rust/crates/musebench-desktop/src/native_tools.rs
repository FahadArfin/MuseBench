//! Disposable-fixture Tools stores. Windows exclusive handles give isolated CAS
//! for the owner lifetime. A durable journal preserves the old bytes on uncertain
//! writes; this is NOT crash-atomic replacement and never replays a journal.
use base64::{engine::general_purpose::STANDARD, Engine};
use musebench_platform::profile::PilotProfile;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

pub const STORE_BYTES: usize = 64 * 1024;
const PACKAGE_BYTES: usize = 256 * 1024;
const PACKAGE_FILES: usize = 256;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolsError {
    Denied,
    Unavailable,
    Conflict,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Store {
    Settings,
    SettingsBackup,
    Reviews,
    Inventory,
    Skills,
    Imports,
}
impl Store {
    pub const ALL: [Self; 6] = [
        Self::Settings,
        Self::SettingsBackup,
        Self::Reviews,
        Self::Inventory,
        Self::Skills,
        Self::Imports,
    ];
    pub fn parse(value: &str) -> Result<Self, ToolsError> {
        Self::ALL
            .into_iter()
            .find(|store| store.name() == value)
            .ok_or(ToolsError::Denied)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::SettingsBackup => "settingsBackup",
            Self::Reviews => "reviews",
            Self::Inventory => "inventory",
            Self::Skills => "skills",
            Self::Imports => "imports",
        }
    }
    fn path(self, root: &Path, data: &Path) -> PathBuf {
        match self {
            Self::Settings => root.join(".config/muse/settings.json"),
            Self::SettingsBackup => root.join(".config/muse/settings.json.musebench-backup"),
            Self::Reviews => data.join("extension-reviews.json"),
            Self::Inventory => root.join(".local/share/muse/plugins/installed.json"),
            Self::Skills => data.join("native-tools-skills.json"),
            Self::Imports => data.join("skill-imports.json"),
        }
    }
}
struct PinnedDirectory {
    path: PathBuf,
    file: File,
}
struct PackageFile {
    name: String,
    file: File,
}
struct Authority {
    profile: Arc<PilotProfile>,
    directories: Vec<PinnedDirectory>,
    stores: BTreeMap<Store, File>,
    package: Vec<PackageFile>,
    journal: Option<File>,
}
pub struct NativeToolsStores {
    authority: Option<Authority>,
    unknown: bool,
    #[cfg(test)]
    fail_after_write: bool,
}
#[derive(Debug)]
pub struct PackageRecord {
    pub name: String,
    pub data: String,
}
impl NativeToolsStores {
    /// Explicit marked disposable fixture only. Missing fixed synthetic entries
    /// are seeded while every ancestor is pinned against rename/reparse. Existing
    /// bytes, including corrupt or journaled bytes, are never repaired/replaced.
    pub fn seed_fixture(profile: &PilotProfile) -> Result<(), ToolsError> {
        profile
            .revalidate_owned_paths()
            .map_err(|_| ToolsError::Unavailable)?;
        for store in Store::ALL {
            if fs::symlink_metadata(
                profile
                    .data_dir
                    .join(format!(".native-tools-{}.journal", store.name())),
            )
            .is_ok()
            {
                return Err(ToolsError::Unknown);
            }
        }
        let mut pinned = vec![
            open_directory(&profile.fixture_root)?,
            open_directory(&profile.data_dir)?,
        ];
        let entries = [
            (
                profile.fixture_root.join(".config/muse/settings.json"),
                r#"{"schema_version":7,"mcp_servers":{"fixture":{"transport":"stdio","command":"closed-fixture.exe","enabled":false}}}"#,
            ),
            (
                profile
                    .fixture_root
                    .join(".config/muse/settings.json.musebench-backup"),
                "",
            ),
            (
                profile.data_dir.join("extension-reviews.json"),
                r#"{"version":1,"mcp":{},"plugins":null}"#,
            ),
            (
                profile
                    .fixture_root
                    .join(".local/share/muse/plugins/installed.json"),
                r#"{"version":1,"plugins":{"fixture-tools":{"id":"fixture-tools","display_name":"Fixture tools","enabled":false,"cache_path":"plugins/cache/native-tools-fixture"}}}"#,
            ),
            (
                profile.data_dir.join("native-tools-skills.json"),
                r#"{"schemaVersion":1,"skills":[{"id":"user:fixture","display_name":"Fixture skill","scope":"user","activation":"off"}]}"#,
            ),
            (profile.data_dir.join("skill-imports.json"), "[]"),
            (
                profile
                    .fixture_root
                    .join(".local/share/muse/plugins/cache/native-tools-fixture/plugin.json"),
                r#"{"id":"fixture-tools","display_name":"Fixture tools","capabilities":{}}"#,
            ),
        ];
        for (path, contents) in entries {
            let parent = path.parent().ok_or(ToolsError::Denied)?;
            let mut current = profile.fixture_root.clone();
            for component in parent
                .strip_prefix(&profile.fixture_root)
                .map_err(|_| ToolsError::Denied)?
                .components()
            {
                if !matches!(component, std::path::Component::Normal(_)) {
                    return Err(ToolsError::Denied);
                }
                current.push(component);
                match fs::create_dir(&current) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(_) => return Err(ToolsError::Unavailable),
                }
                pinned.push(open_directory(&current)?);
            }
            // create_new never follows/replaces an existing final component.
            if fs::symlink_metadata(&path).is_ok() {
                continue;
            }
            let mut file = open_exclusive(&path, true)?;
            if file
                .write_all(contents.as_bytes())
                .and_then(|_| file.sync_all())
                .is_err()
            {
                return Err(ToolsError::Unknown);
            }
        }
        profile
            .revalidate_owned_paths()
            .map_err(|_| ToolsError::Unavailable)?;
        drop(pinned);
        Ok(())
    }
    pub fn acquire(profile: Arc<PilotProfile>) -> Result<Self, ToolsError> {
        #[cfg(not(windows))]
        {
            let _ = profile;
            Err(ToolsError::Unavailable)
        }
        #[cfg(windows)]
        {
            profile
                .revalidate_owned_paths()
                .map_err(|_| ToolsError::Unavailable)?;
            let mut authority = Authority {
                profile,
                directories: Vec::new(),
                stores: BTreeMap::new(),
                package: Vec::new(),
                journal: None,
            };
            for store in Store::ALL {
                let path = store.path(&authority.profile.fixture_root, &authority.profile.data_dir);
                pin_ancestors(&mut authority, path.parent().ok_or(ToolsError::Denied)?)?;
                let journal = journal_path(&authority, store);
                match fs::symlink_metadata(journal) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    _ => return Err(ToolsError::Unavailable),
                }
                let file = open_exclusive(&path, false)?;
                validate_file(&file, STORE_BYTES)?;
                authority.stores.insert(store, file);
            }
            let package = authority
                .profile
                .fixture_root
                .join(".local/share/muse/plugins/cache/native-tools-fixture");
            pin_ancestors(&mut authority, &package)?;
            // The closed fixture package is deliberately flat and bounded; no caller
            // name, inventory path, renderer path, symlink, directory, or executable runs.
            let mut entries = fs::read_dir(&package)
                .map_err(|_| ToolsError::Unavailable)?
                .take(PACKAGE_FILES + 1)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| ToolsError::Unavailable)?;
            entries.sort_by_key(|entry| entry.file_name());
            if entries.len() > PACKAGE_FILES {
                return Err(ToolsError::Denied);
            }
            let mut total = 0;
            for entry in entries {
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| ToolsError::Denied)?;
                if name.is_empty()
                    || name.len() > 240
                    || name.chars().any(|c| c.is_control() || "/\\:".contains(c))
                {
                    return Err(ToolsError::Denied);
                }
                let file = open_exclusive(&entry.path(), false)?;
                let size = validate_file(&file, PACKAGE_BYTES)?;
                total += size;
                if total > PACKAGE_BYTES {
                    return Err(ToolsError::Denied);
                }
                authority.package.push(PackageFile { name, file });
            }
            if !authority
                .package
                .iter()
                .any(|entry| entry.name == "plugin.json")
            {
                return Err(ToolsError::Unavailable);
            }
            verify(&authority)?;
            Ok(Self {
                authority: Some(authority),
                unknown: false,
                #[cfg(test)]
                fail_after_write: false,
            })
        }
    }
    #[cfg(test)]
    pub fn unknown(&self) -> bool {
        self.unknown
    }
    pub fn read(&mut self, store: Store) -> Result<String, ToolsError> {
        if self.unknown {
            return Err(ToolsError::Unknown);
        }
        let authority = self.authority.as_mut().ok_or(ToolsError::Unavailable)?;
        verify(authority)?;
        let file = authority.stores.get_mut(&store).ok_or(ToolsError::Denied)?;
        read(file, STORE_BYTES)
    }
    pub fn package(&mut self) -> Result<Vec<PackageRecord>, ToolsError> {
        if self.unknown {
            return Err(ToolsError::Unknown);
        }
        let authority = self.authority.as_mut().ok_or(ToolsError::Unavailable)?;
        verify(authority)?;
        let mut records = Vec::new();
        let mut total = 0;
        for entry in &mut authority.package {
            let bytes = read_bytes(&mut entry.file, PACKAGE_BYTES)?;
            total += bytes.len();
            if total > PACKAGE_BYTES {
                return Err(ToolsError::Denied);
            }
            records.push(PackageRecord {
                name: entry.name.clone(),
                data: STANDARD.encode(bytes),
            });
        }
        verify(authority)?;
        Ok(records)
    }
    pub fn compare_and_swap(
        &mut self,
        store: Store,
        expected: &str,
        next: &str,
    ) -> Result<(), ToolsError> {
        if self.unknown {
            return Err(ToolsError::Unknown);
        }
        if store == Store::Imports || expected.len() > STORE_BYTES || next.len() > STORE_BYTES {
            return Err(ToolsError::Denied);
        }
        let authority = self.authority.as_mut().ok_or(ToolsError::Unavailable)?;
        verify(authority)?;
        if read(
            authority.stores.get_mut(&store).ok_or(ToolsError::Denied)?,
            STORE_BYTES,
        )? != expected
        {
            return Err(ToolsError::Conflict);
        }
        // At most one journal exists while healthy. Its maximum is 2*64KiB plus
        // JSON escaping (under 800KiB); six fixed stores total at most 384KiB.
        let body=serde_json::to_vec(&json!({"version":1,"store":store.name(),"original":expected,"next":next,"originalSha256":format!("{:x}",Sha256::digest(expected.as_bytes())),"nextSha256":format!("{:x}",Sha256::digest(next.as_bytes()))})).map_err(|_|ToolsError::Denied)?;
        if body.len() > 800 * 1024 {
            return Err(ToolsError::Denied);
        }
        let mut journal = open_exclusive(&journal_path(authority, store), true)?;
        if journal
            .write_all(&body)
            .and_then(|_| journal.sync_all())
            .is_err()
        {
            authority.journal = Some(journal);
            self.unknown = true;
            return Err(ToolsError::Unknown);
        }
        authority.journal = Some(journal);
        // The original target remains exclusively open throughout compare and write;
        // there is no close/reopen/rename interval where a new path can be substituted.
        let result = (|| {
            verify(authority)?;
            let target = authority
                .stores
                .get_mut(&store)
                .ok_or(ToolsError::Unknown)?;
            target.rewind().map_err(|_| ToolsError::Unknown)?;
            target
                .write_all(next.as_bytes())
                .map_err(|_| ToolsError::Unknown)?;
            #[cfg(test)]
            if self.fail_after_write {
                return Err(ToolsError::Unknown);
            }
            target
                .set_len(next.len() as u64)
                .map_err(|_| ToolsError::Unknown)?;
            target.sync_all().map_err(|_| ToolsError::Unknown)?;
            if read(target, STORE_BYTES)? != next {
                return Err(ToolsError::Unknown);
            }
            // Delete the exact create_new-owned journal by handle, never by a path after
            // releasing it. Failure retains the journal and all stores until shutdown.
            delete_owned_journal(authority.journal.as_ref().ok_or(ToolsError::Unknown)?)?;
            authority.journal.take();
            Ok(())
        })();
        if result.is_err() {
            self.unknown = true;
            Err(ToolsError::Unknown)
        } else {
            Ok(())
        }
    }
    pub fn execute(&mut self, method: &str, params: &Value) -> Result<Value, ToolsError> {
        let fields = params.as_object().ok_or(ToolsError::Denied)?;
        match method {
            "read" if fields.len() == 1 => Ok(
                json!({"text":self.read(Store::parse(params["store"].as_str().ok_or(ToolsError::Denied)?)?)?}),
            ),
            "cas" if fields.len() == 3 => {
                let store = Store::parse(params["store"].as_str().ok_or(ToolsError::Denied)?)?;
                let expected = params["expected"].as_str().ok_or(ToolsError::Denied)?;
                let next = params["next"].as_str().ok_or(ToolsError::Denied)?;
                self.compare_and_swap(store, expected, next)?;
                Ok(json!({"written":true}))
            }
            "package" if fields.is_empty() => Ok(
                json!({"records":self.package()?.into_iter().map(|row|json!({"name":row.name,"kind":"file","data":row.data})).collect::<Vec<_>>()}),
            ),
            _ => Err(ToolsError::Denied),
        }
    }
    #[cfg(test)]
    fn release_for_test(&mut self) {
        self.unknown = false;
    }
}
impl Drop for NativeToolsStores {
    fn drop(&mut self) {
        if self.unknown {
            if let Some(authority) = self.authority.take() {
                std::mem::forget(authority);
            }
        }
    }
}
fn journal_path(authority: &Authority, store: Store) -> PathBuf {
    authority
        .profile
        .data_dir
        .join(format!(".native-tools-{}.journal", store.name()))
}
fn verify(authority: &Authority) -> Result<(), ToolsError> {
    authority
        .profile
        .revalidate_owned_paths()
        .map_err(|_| ToolsError::Unavailable)?;
    for directory in &authority.directories {
        let reopened = open_directory(&directory.path)?;
        if identity(&reopened)? != identity(&directory.file)? {
            return Err(ToolsError::Unavailable);
        }
    }
    let folder = authority
        .profile
        .fixture_root
        .join(".local/share/muse/plugins/cache/native-tools-fixture");
    let mut current = fs::read_dir(folder)
        .map_err(|_| ToolsError::Unavailable)?
        .take(PACKAGE_FILES + 1)
        .map(|entry| {
            entry
                .map_err(|_| ToolsError::Unavailable)
                .and_then(|entry| {
                    entry
                        .file_name()
                        .into_string()
                        .map_err(|_| ToolsError::Denied)
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    current.sort();
    let mut retained = authority
        .package
        .iter()
        .map(|entry| entry.name.clone())
        .collect::<Vec<_>>();
    retained.sort();
    if current != retained {
        return Err(ToolsError::Conflict);
    }
    Ok(())
}
// Kept separate from File opens: directory handles deny deletion while allowing
// readers/writers of unrelated directory entries owned by other source services.
fn pin_ancestors(authority: &mut Authority, path: &Path) -> Result<(), ToolsError> {
    let root = &authority.profile.fixture_root;
    if !path.starts_with(root) {
        return Err(ToolsError::Denied);
    }
    let mut paths = Vec::new();
    let mut current = Some(path);
    while let Some(next) = current {
        if !next.starts_with(root) {
            break;
        }
        paths.push(next.to_path_buf());
        current = next.parent();
    }
    for path in paths.into_iter().rev() {
        pin_directory(authority, &path)?;
    }
    Ok(())
}
fn pin_directory(authority: &mut Authority, path: &Path) -> Result<(), ToolsError> {
    if path.as_os_str().is_empty() {
        return Ok(());
    }
    if !authority.directories.iter().any(|row| row.path == path) {
        authority.directories.push(PinnedDirectory {
            path: path.to_path_buf(),
            file: open_directory(path)?,
        });
    }
    Ok(())
}
fn open_directory(path: &Path) -> Result<File, ToolsError> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        let file = OpenOptions::new()
            .read(true)
            .share_mode(3)
            .custom_flags(0x02000000 | 0x00200000)
            .open(path)
            .map_err(|_| ToolsError::Unavailable)?;
        let meta = file.metadata().map_err(|_| ToolsError::Unavailable)?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return Err(ToolsError::Denied);
        }
        Ok(file)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(ToolsError::Unavailable)
    }
}
fn open_exclusive(path: &Path, create: bool) -> Result<File, ToolsError> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(0x00200000);
        if create {
            options
                .create_new(true)
                .access_mode(0x80000000 | 0x40000000 | 0x00010000);
        }
        options.open(path).map_err(|_| ToolsError::Unavailable)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, create);
        Err(ToolsError::Unavailable)
    }
}
fn validate_file(file: &File, max: usize) -> Result<usize, ToolsError> {
    let meta = file.metadata().map_err(|_| ToolsError::Unavailable)?;
    if !meta.is_file() || meta.len() > max as u64 {
        return Err(ToolsError::Denied);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 || information(file)?[10] != 1 {
            return Err(ToolsError::Denied);
        }
    }
    Ok(meta.len() as usize)
}
fn read_bytes(file: &mut File, max: usize) -> Result<Vec<u8>, ToolsError> {
    validate_file(file, max)?;
    file.rewind().map_err(|_| ToolsError::Unavailable)?;
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ToolsError::Unavailable)?;
    if bytes.len() > max {
        return Err(ToolsError::Denied);
    }
    Ok(bytes)
}
fn read(file: &mut File, max: usize) -> Result<String, ToolsError> {
    String::from_utf8(read_bytes(file, max)?).map_err(|_| ToolsError::Denied)
}
#[cfg(windows)]
fn information(file: &File) -> Result<[u32; 13], ToolsError> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(handle: *mut c_void, information: *mut u32) -> i32;
    }
    let mut info = [0; 13];
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(ToolsError::Unavailable);
    }
    Ok(info)
}
fn identity(file: &File) -> Result<(u64, u64), ToolsError> {
    #[cfg(windows)]
    {
        let info = information(file)?;
        Ok((
            u64::from(info[7]),
            (u64::from(info[11]) << 32) | u64::from(info[12]),
        ))
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        Err(ToolsError::Unavailable)
    }
}
fn delete_owned_journal(file: &File) -> Result<(), ToolsError> {
    #[cfg(windows)]
    {
        use std::{ffi::c_void, os::windows::io::AsRawHandle};
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetFileInformationByHandle(
                handle: *mut c_void,
                class: i32,
                information: *const c_void,
                size: u32,
            ) -> i32;
        }
        let delete = 1i32;
        if unsafe {
            SetFileInformationByHandle(file.as_raw_handle(), 4, (&delete as *const i32).cast(), 4)
        } == 0
        {
            return Err(ToolsError::Unknown);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        Err(ToolsError::Unavailable)
    }
}
#[cfg(all(test, windows))]
#[path = "native_tools_tests.rs"]
mod tests;
