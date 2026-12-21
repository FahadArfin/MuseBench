// Bounded marked-fixture capability: refuse preexisting aliases and pin directory identity.
// A hostile same-user process can still substitute a leaf after native handoff; postchecks
// cannot undo such an outside write. This is not a general production downloader guarantee.
#[cfg(feature = "standalone")]
#[path = "billing_browser.rs"]
pub(crate) mod billing;

use std::os::windows::{
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

pub(crate) struct PreparedStorage {
    pub partition: PathBuf,
    #[allow(
        dead_code,
        reason = "Retained fixture download capability; complete registered download route integration remains unaccepted"
    )]
    pub download: Arc<DownloadTarget>,
    _directories: Vec<File>,
}
pub(crate) struct DownloadTarget {
    #[allow(
        dead_code,
        reason = "Retained pinned fixture download identity; verified by storage tests, full download route remains unaccepted"
    )]
    pub path: PathBuf,
    #[allow(
        dead_code,
        reason = "Retained pinned fixture download identity; verified by storage tests, full download route remains unaccepted"
    )]
    directory: PathBuf,
    #[allow(
        dead_code,
        reason = "Retained pinned fixture download identity; verified by storage tests, full download route remains unaccepted"
    )]
    directory_identity: [u32; 3],
    _directory: File,
    _ancestors: Vec<File>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn open_directory(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(0x02000000 | 0x00200000)
        .share_mode(3)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
        return Err(invalid(
            "browser directory must not be a link/reparse point",
        ));
    }
    Ok(file)
}
fn file_identity(file: &File) -> io::Result<[u32; 3]> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(handle: *mut std::ffi::c_void, information: *mut u32) -> i32;
    }
    let mut info = [0u32; 13];
    // BY_HANDLE_FILE_INFORMATION contains thirteen DWORDs; nNumberOfLinks is index 10.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info[10] != 1 {
        return Err(invalid("browser storage hardlink alias forbidden"));
    }
    Ok([info[7], info[11], info[12]])
}
fn single_link(file: &File) -> io::Result<()> {
    file_identity(file).map(|_| ())
}
fn require_absent_leaf(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(_) => Err(invalid("native download leaf must be absent, never reused")),
    }
}
fn fresh_directory(parent: &Path, name: &str) -> io::Result<(PathBuf, File)> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(invalid("invalid download reservation name"));
    }
    let directory = parent.join(name);
    fs::create_dir(&directory)?; // AlreadyExists is a refusal, including ordinary directories and aliases.
    let guard = open_directory(&directory)?;
    let canonical = fs::canonicalize(&directory)?;
    if canonical.parent() != Some(parent) {
        return Err(invalid("download reservation escaped canonical parent"));
    }
    Ok((canonical, guard))
}
fn child_directory(parent: &Path, name: &str, guards: &mut Vec<File>) -> io::Result<PathBuf> {
    let child = parent.join(name);
    match fs::create_dir(&child) {
        Ok(()) => (),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
        Err(error) => return Err(error),
    }
    let guard = open_directory(&child)?;
    let canonical = fs::canonicalize(&child)?;
    if canonical.parent() != Some(parent) {
        return Err(invalid(
            "browser storage directory escaped canonical parent",
        ));
    }
    guards.push(guard);
    Ok(canonical)
}
fn inspect_tree(
    path: &Path,
    depth: usize,
    remaining: &mut usize,
    guards: &mut Vec<File>,
) -> io::Result<()> {
    if depth > 64 {
        return Err(invalid("browser partition directory depth exceeds bound"));
    }
    for entry in fs::read_dir(path)? {
        if *remaining == 0 {
            return Err(invalid("browser partition entry count exceeds bound"));
        }
        *remaining -= 1;
        let path = entry?.path();
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(invalid(
                "browser partition descendant link/reparse point forbidden",
            ));
        }
        if metadata.is_dir() {
            let guard = open_directory(&path)?;
            guards.push(guard);
            inspect_tree(&path, depth + 1, remaining, guards)?;
        } else if metadata.is_file() {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(0x00200000)
                .share_mode(7)
                .open(&path)?;
            if file.metadata()?.file_attributes() & 0x400 != 0 {
                return Err(invalid("browser partition file reparse point forbidden"));
            }
            single_link(&file)?;
        } else {
            return Err(invalid(
                "browser partition entry must be a regular file/directory",
            ));
        }
    }
    Ok(())
}
pub(crate) struct ProfilePartition {
    pub(crate) path: PathBuf,
    _pins: Vec<File>,
}

#[cfg(feature="standalone")]
pub(crate) type PersonalPartition = ProfilePartition;

impl ProfilePartition {
    #[cfg(feature="standalone")]
    pub(crate) fn for_chat(profile:&musebench_platform::ordinary_profile::OrdinaryProfile, project:&str, task:&str) -> io::Result<Self> {
        use sha2::{Digest,Sha256};
        let mut digest=Sha256::new();
        for value in [project, task] {
            if value.is_empty() || value.len()>800 || value.contains('\0') {return Err(invalid("invalid chat selection"));}
            digest.update((value.len() as u64).to_le_bytes());
            digest.update(value.as_bytes());
        }
        let key=format!("{:x}",digest.finalize());
        Self::for_profile(profile,&format!("chat-v1-{}",&key[..32]))
    }

    #[cfg(feature="standalone")]
    pub(crate) fn for_billing(profile:&musebench_platform::ordinary_profile::OrdinaryProfile) -> io::Result<Self> {
        Self::for_profile(profile, "billing-meta-v1")
    }

    #[cfg(feature="standalone")]
    pub(crate) fn prepare(profile:&musebench_platform::ordinary_profile::OrdinaryProfile) -> io::Result<Self> {
        Self::for_profile(profile, "personal-official-v1")
    }

    pub(crate) fn for_avif(profile:&musebench_platform::ordinary_profile::OrdinaryProfile) -> io::Result<Self> {
        Self::for_profile(profile, "ordinary-avif-pixels")
    }

    fn for_profile(profile:&musebench_platform::ordinary_profile::OrdinaryProfile, name:&str) -> io::Result<Self> {
        profile.revalidate().map_err(io::Error::other)?;
        let root=fs::canonicalize(profile.data_dir())?;
        let mut pins=vec![open_directory(&root)?];
        let parent=child_directory(&root,"webview-partitions",&mut pins)?;
        let path=child_directory(&parent,name,&mut pins)?;
        // Validate persisted descendants before Chromium starts. Chromium must be
        // able to rotate its own cache directories while the root stays pinned.
        inspect_tree(&path,0,&mut 50000,&mut Vec::new())?;
        profile.revalidate().map_err(io::Error::other)?;
        Ok(Self{path,_pins:pins})
    }
}
// Read-only previews never reserve a fixture download destination. Their
// capability consists solely of validated browser directories.
pub(crate) struct PreviewStorage {
    pub partition: PathBuf,
    _directories: Vec<File>,
}

impl PreviewStorage {
    /// Application-owned filesystem work is called only by the bounded IO worker.
    pub fn prepare(data: &Path, id: &str) -> io::Result<Self> {
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return Err(invalid("invalid browser partition identity"));
        }
        let mut guards = vec![open_directory(data)?];
        if fs::canonicalize(data)? != data {
            return Err(invalid(
                "browser profile path is not the pinned canonical identity",
            ));
        }
        let parent = child_directory(data, "webview-partitions", &mut guards)?;
        let partition = child_directory(&parent, id, &mut guards)?;
        inspect_tree(&partition, 0, &mut 50000, &mut guards)?;
        if partition != data.join("webview-partitions").join(id) {
            return Err(invalid("unexpected browser partition alias"));
        }
        Ok(Self { partition, _directories: guards })
    }

    /// The previous WebView2 process can be closing while the user reloads.
    /// Rotate a small pool within the exclusively leased profile. All slots
    /// require a private controller and a fresh random document origin.
    pub(crate) fn for_project(data: &Path, deadline: std::time::Instant) -> io::Result<Self> {
        const SLOTS: u64 = 4;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let start = NEXT.fetch_add(1, Ordering::Relaxed) % SLOTS;
        for offset in 0..SLOTS {
            if std::time::Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let name = format!("project-preview-v1-{}", (start + offset) % SLOTS);
            match Self::prepare(data, &name) {
                // Switch only on a busy file or a disappearing cache entry.
                // An alias, invalid tree or other ownership failure is final.
                Err(e) if matches!(e.raw_os_error(), Some(2 | 3 | 32 | 33)) => continue,
                other => return other,
            }
        }
        Err(io::ErrorKind::WouldBlock.into())
    }
}

impl PreparedStorage {
    pub fn prepare(data: &Path, id: &str) -> io::Result<Self> {
        let PreviewStorage { partition, _directories: mut guards } =
            PreviewStorage::prepare(data, id)?;
        let downloads = child_directory(data, "browser-downloads", &mut guards)?;
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| invalid("clock unavailable"))?
            .as_nanos();
        let name = format!(
            "download-{}-{nonce}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        );
        let (directory, directory_guard) = fresh_directory(&downloads, &name)?;
        let directory_identity = file_identity(&directory_guard)?;
        let path = directory.join("pilot-fixture.txt");
        require_absent_leaf(&path)?;
        // Queue-owned capability pins the complete path even if the tab closes before verification.
        let ancestors = guards
            .iter()
            .map(File::try_clone)
            .collect::<io::Result<Vec<_>>>()?;
        Ok(Self {
            partition,
            download: Arc::new(DownloadTarget {
                path,
                directory,
                directory_identity,
                _directory: directory_guard,
                _ancestors: ancestors,
            }),
            _directories: guards,
        })
    }
}
impl DownloadTarget {
    /// Completion verification runs on the IO worker, with a strict byte bound.
    #[allow(
        dead_code,
        reason = "Retained bounded fixture download postcheck; storage tests do not prove registered download route acceptance"
    )]
    pub fn verify(&self, reported: Option<&Path>, native_success: bool) -> io::Result<[u32; 3]> {
        if !native_success {
            return Err(invalid("native download completion reported failure"));
        }
        let parent = open_directory(&self.directory)?;
        if fs::canonicalize(&self.directory)? != self.directory
            || file_identity(&parent)? != self.directory_identity
        {
            return Err(invalid("download reservation directory identity changed"));
        }
        if reported.map(fs::canonicalize).transpose()?.as_ref() != Some(&self.path) {
            return Err(invalid("download canonical target mismatch"));
        }
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(0x00200000)
            .share_mode(3)
            .open(&self.path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 || metadata.len() != 37 {
            return Err(invalid(
                "download is not the bounded owned regular fixture file",
            ));
        }
        let identity = file_identity(&file)?;
        file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::with_capacity(38);
        file.take(38).read_to_end(&mut bytes)?;
        if bytes != b"MuseBench disposable browser fixture\n" {
            return Err(invalid("downloaded fixture bytes mismatch"));
        }
        let after = OpenOptions::new()
            .read(true)
            .custom_flags(0x00200000)
            .share_mode(3)
            .open(&self.path)?;
        if file_identity(&after)? != identity {
            return Err(invalid(
                "download leaf file identity changed during verification",
            ));
        }
        Ok(identity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static FIXTURE_ID: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "musebench-browser-storage-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                FIXTURE_ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(path.join("profile/webview-partitions/cookie-A")).unwrap();
            fs::create_dir(path.join("outside")).unwrap();
            Self(path)
        }
        fn data(&self) -> PathBuf {
            fs::canonicalize(self.0.join("profile")).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reused_partition_rejects_nested_junction_before_native_storage_use() {
        let f = Fixture::new();
        let link = f.data().join("webview-partitions/cookie-A/EBWebView");
        let outside = f.0.join("outside");
        use std::os::windows::process::CommandExt;
        assert!(Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .status()
            .unwrap()
            .success());
        let result = PreparedStorage::prepare(&f.data(), "cookie-A");
        fs::remove_dir(&link).unwrap();
        assert!(
            result.is_err(),
            "nested EBWebView junction must be rejected before WebView2 receives its path"
        );
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    }

    #[test]
    fn reused_partition_rejects_nested_hardlink_and_preserves_outside_sentinel() {
        let f = Fixture::new();
        let outside = f.0.join("outside/sentinel");
        fs::write(&outside, b"untouched").unwrap();
        let nested = f
            .data()
            .join("webview-partitions/cookie-A/EBWebView/Default/Network");
        fs::create_dir_all(&nested).unwrap();
        fs::hard_link(&outside, nested.join("Cookies")).unwrap();
        assert!(PreparedStorage::prepare(&f.data(), "cookie-A").is_err());
        assert_eq!(fs::read(outside).unwrap(), b"untouched");
    }

    #[test]
    fn safe_existing_partition_preserves_data_on_reopen() {
        let f = Fixture::new();
        let file = f.data().join("webview-partitions/cookie-A/retained");
        fs::write(&file, b"persisted").unwrap();
        let storage = PreparedStorage::prepare(&f.data(), "cookie-A").unwrap();
        assert_eq!(
            storage.partition,
            fs::canonicalize(file.parent().unwrap()).unwrap()
        );
        assert_eq!(fs::read(file).unwrap(), b"persisted");
    }

    #[test]
    fn download_reservation_is_unique_bounded_and_checks_canonical_receipt_bytes() {
        let f = Fixture::new();
        let first = PreparedStorage::prepare(&f.data(), "cookie-A").unwrap();
        let second = PreparedStorage::prepare(&f.data(), "cookie-A").unwrap();
        assert_ne!(first.download.path, second.download.path);
        assert!(first
            .download
            .verify(Some(&first.download.path), true)
            .is_err());
        fs::write(
            &first.download.path,
            b"MuseBench disposable browser fixture\n",
        )
        .unwrap();
        assert!(first
            .download
            .verify(Some(&first.download.path), true)
            .is_ok());
        assert!(first
            .download
            .verify(Some(&second.download.path), true)
            .is_err());
        assert!(first
            .download
            .verify(Some(&first.download.path), false)
            .is_err());
        fs::write(&first.download.path, vec![0u8; 1024 * 1024]).unwrap();
        assert!(first
            .download
            .verify(Some(&first.download.path), true)
            .is_err());
    }

    #[test]
    fn retained_directory_handles_refuse_nested_replacement_during_native_session() {
        let f = Fixture::new();
        let nested = f.data().join("webview-partitions/cookie-A/EBWebView");
        fs::create_dir(&nested).unwrap();
        let prepared = PreparedStorage::prepare(&f.data(), "cookie-A").unwrap();
        assert!(fs::rename(&nested, nested.with_extension("moved")).is_err());
        drop(prepared);
        assert!(fs::rename(&nested, nested.with_extension("moved")).is_ok());
    }

    #[test]
    fn pinned_target_directory_allows_native_writer_and_blocks_directory_replacement() {
        let f = Fixture::new();
        let storage = PreparedStorage::prepare(&f.data(), "cookie-A").unwrap();
        let mut writer = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(1)
            .open(&storage.download.path)
            .expect("native writer creates the absent result leaf inside its directory capability");
        use std::io::Write;
        writer
            .write_all(b"MuseBench disposable browser fixture\n")
            .unwrap();
        drop(writer);
        assert!(fs::rename(
            &storage.download.directory,
            storage.download.directory.with_extension("moved")
        )
        .is_err());
        assert!(storage
            .download
            .verify(Some(&storage.download.path), true)
            .is_ok());
    }

    #[test]
    fn native_download_leaf_is_absent_in_a_uniquely_pinned_directory() {
        let f = Fixture::new();
        let first = PreparedStorage::prepare(&f.data(), "cookie-A").unwrap();
        let second = PreparedStorage::prepare(&f.data(), "cookie-A").unwrap();
        assert!(
            !first.download.path.exists(),
            "native result leaf must not be precreated"
        );
        assert_ne!(first.download.path.parent(), second.download.path.parent());
        assert!(fs::rename(
            first.download.path.parent().unwrap(),
            first
                .download
                .path
                .parent()
                .unwrap()
                .with_extension("moved")
        )
        .is_err());
    }

    #[test]
    fn native_download_can_finalize_a_temporary_file_inside_its_pinned_directory() {
        let f = Fixture::new();
        let storage = PreparedStorage::prepare(&f.data(), "cookie-A").unwrap();
        let temporary = storage.download.path.with_extension("partial");
        fs::write(&temporary, b"MuseBench disposable browser fixture\n").unwrap();
        fs::rename(temporary, &storage.download.path).expect(
            "native finalization must be permitted within the pinned reservation directory",
        );
        assert!(storage
            .download
            .verify(Some(&storage.download.path), true)
            .is_ok());
    }

    #[test]
    fn fresh_download_reservation_refuses_existing_directory_and_junction_sentinel() {
        let f = Fixture::new();
        let parent = f.data();
        fs::create_dir(parent.join("already-exists")).unwrap();
        assert!(fresh_directory(&parent, "already-exists").is_err());
        let outside = f.0.join("outside");
        fs::write(outside.join("sentinel"), b"untouched").unwrap();
        let link = parent.join("reserved-link");
        use std::os::windows::process::CommandExt;
        assert!(Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .status()
            .unwrap()
            .success());
        let refused = fresh_directory(&parent, "reserved-link").is_err();
        fs::remove_dir(link).unwrap();
        assert!(refused);
        assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"untouched");
    }

    #[test]
    fn aliased_download_leaf_is_refused_before_handoff_and_after_completion() {
        let f = Fixture::new();
        let storage = PreparedStorage::prepare(&f.data(), "cookie-A").unwrap();
        let outside = f.0.join("outside/sentinel");
        let bytes = b"MuseBench disposable browser fixture\n";
        fs::write(&outside, bytes).unwrap();
        fs::hard_link(&outside, &storage.download.path).unwrap();
        assert!(require_absent_leaf(&storage.download.path).is_err());
        assert!(storage
            .download
            .verify(Some(&storage.download.path), true)
            .is_err());
        assert_eq!(fs::read(outside).unwrap(), bytes);
    }

    #[test]
    fn queued_download_capability_pins_ancestors_after_surface_storage_drops() {
        let f = Fixture::new();
        let data = f.data();
        let storage = PreparedStorage::prepare(&data, "cookie-A").unwrap();
        let queued = storage.download.clone();
        drop(storage);
        assert!(fs::rename(&queued.directory, queued.directory.with_extension("moved")).is_err());
        assert!(fs::rename(&data, data.with_extension("moved")).is_err());
        fs::write(&queued.path, b"MuseBench disposable browser fixture\n").unwrap();
        assert!(queued.verify(Some(&queued.path), true).is_ok());
        drop(queued);
        assert!(fs::rename(&data, data.with_extension("moved")).is_ok());
    }
}
