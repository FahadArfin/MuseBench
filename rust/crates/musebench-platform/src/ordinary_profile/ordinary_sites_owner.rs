// Publishes local Sites bundles and their library index through native directory handles. The ordinary
// profile lock coordinates MuseBench owners; it is not a filesystem fence
// against unrelated processes running as the same Windows user. Like the
// original Sites store, compare-before-rename is not an atomic CAS.
use super::*;
use sha2::{Digest, Sha256};
mod generation_workspace { include!("ordinary_sites_generation_workspace.rs"); }
pub use generation_workspace::OrdinarySitesGenerationWorkspace;
const DIR: &str = "sites";
const MARKER: &str = ".ordinary-sites-owner.json";
const LIMIT: u64 = 38 * 1024 * 1024;
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Marker {
    version: u32,
    purpose: String,
    source: StoredIdentity,
    sites: StoredIdentity,
    bundles: StoredIdentity,
}
#[derive(Debug)]
pub enum SitesPublicationError {
    Rejected,
    Unknown,
}
#[repr(C)]
struct Rename {
    replace: u8,
    root: *mut c_void,
    name_bytes: u32,
    name: [u16; 128],
}
fn file_open(parent: &File, name: &str, rename: bool) -> Result<File, SitesPublicationError> {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    let len = u16::try_from(wide.len() * 2).map_err(|_| SitesPublicationError::Rejected)?;
    let mut u = UnicodeString {
        length: len,
        maximum_length: len,
        buffer: wide.as_mut_ptr(),
    };
    let a = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(),
        name: &mut u,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        security: std::ptr::null_mut(),
        qos: std::ptr::null_mut(),
    };
    let mut h = std::ptr::null_mut();
    let mut io = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    let status = unsafe {
        NtCreateFile(
            &mut h,
            1 | READ_ATTRIBUTES | SYNCHRONIZE | if rename { 0x10000 } else { 0 },
            &a,
            &mut io,
            std::ptr::null(),
            0x80,
            1,
            FILE_OPEN,
            SYNCHRONOUS_NONALERT | FILE_NON_DIRECTORY,
            std::ptr::null(),
            0,
        )
    };
    let f = if !h.is_null() && h as isize != -1 {
        Some(unsafe { File::from_raw_handle(h) })
    } else {
        None
    };
    if status != 0 || io.status_or_pointer as i32 != 0 || io.information != 1 {
        return Err(SitesPublicationError::Rejected);
    }
    f.ok_or(SitesPublicationError::Rejected)
}
fn digest(file: &File, size: Option<u64>) -> Result<[u8; 32], SitesPublicationError> {
    let identity = file_identity(file).map_err(|_| SitesPublicationError::Rejected)?;
    check_regular(file, identity).map_err(|_| SitesPublicationError::Rejected)?;
    let len = file
        .metadata()
        .map_err(|_| SitesPublicationError::Rejected)?
        .len();
    if len == 0 || len > LIMIT || size.is_some_and(|v| v != len) {
        return Err(SitesPublicationError::Rejected);
    }
    let mut hasher = Sha256::new();
    let mut offset = 0;
    let mut buffer = vec![0; 65536];
    while offset < len {
        let amount = usize::try_from((len - offset).min(buffer.len() as u64))
            .map_err(|_| SitesPublicationError::Rejected)?;
        let n = file
            .seek_read(&mut buffer[..amount], offset)
            .map_err(|_| SitesPublicationError::Rejected)?;
        if n == 0 {
            return Err(SitesPublicationError::Rejected);
        }
        hasher.update(&buffer[..n]);
        offset += n as u64;
    }
    if file
        .metadata()
        .map_err(|_| SitesPublicationError::Rejected)?
        .len()
        != len
    {
        return Err(SitesPublicationError::Rejected);
    }
    Ok(hasher.finalize().into())
}
struct SitesDirectories {
    roots: OrdinarySourceRoots,
    directory: DirectoryLease,
    bundles: DirectoryLease,
    marker: File,
    marker_identity: Identity,
    marker_bytes: Vec<u8>,
}
pub struct OrdinarySitesOwner {
    held: Arc<SitesDirectories>,
    preview_generation: Arc<()>,
    unknown: bool,
}
pub(crate) struct OrdinarySitesPreviewLease {
    held: Arc<SitesDirectories>,
    generation: std::sync::Weak<()>,
    _selected: Option<[File; 2]>,
}
impl OrdinarySitesPreviewLease {
    pub(crate) fn is_live(&self) -> bool { self.generation.strong_count() != 0 }
    pub(crate) fn revocation_token(&self) -> std::sync::Weak<()> { self.generation.clone() }
    pub(crate) fn revalidate(&self) -> Result<(), ProfileError> {
        let _generation = self.generation.upgrade().ok_or(ProfileError::IdentityChanged)?;
        self.held.revalidate()
    }

    /// A historical publication is independently admitted against the same
    /// retained profile, named library, exact version row and decoded bundle.
    pub(crate) fn verify_hosting_version(&self,profile:&OrdinaryProfile,item:&str,revision:&str,
        version:&str,hash:&str,files:&std::collections::BTreeMap<String,Vec<u8>>)->Result<(),ProfileError> {
        use base64::{Engine,engine::general_purpose::STANDARD};
        if !std::ptr::eq(profile,self.held.roots.profile.as_ref()) {return Err(ProfileError::IdentityChanged);}
        self.revalidate()?;
        let selected=self._selected.as_ref().ok_or(ProfileError::IdentityChanged)?;
        let read=|held:&File,parent:&File,name:&str,limit:u64|->Result<Vec<u8>,ProfileError>{
            let named=nt_open_shared(Some(parent),name,false,true,Some(1))?;
            let identity=file_identity(held)?;
            check_regular(held,identity)?;
            check_regular(&named,identity)?;
            let size=held.metadata().map_err(|_|ProfileError::IdentityChanged)?.len();
            if size==0 || size>limit{return Err(ProfileError::IdentityChanged);}
            let mut bytes=vec![0;size as usize];
            let mut offset=0;
            while offset<bytes.len(){
                let count=held.seek_read(&mut bytes[offset..],offset as u64).map_err(|_|ProfileError::IdentityChanged)?;
                if count==0{return Err(ProfileError::IdentityChanged);}
                offset+=count;
            }
            check_regular(held,identity)?;
            Ok(bytes)
        };
        let library=read(&selected[0],&self.held.directory.file,"library.json",4*1024*1024)?;
        if format!("{:x}",Sha256::digest(&library))!=revision{return Err(ProfileError::IdentityChanged);}
        let library:serde_json::Value=serde_json::from_slice(&library).map_err(|_|ProfileError::IdentityChanged)?;
        if library["version"].as_f64()!=Some(1.){return Err(ProfileError::IdentityChanged);}
        let rows=library["sites"].as_array().filter(|rows|rows.len()<=50).ok_or(ProfileError::IdentityChanged)?;
        let mut matching=rows.iter().filter(|row|row["item"]["id"]==item);
        let site=matching.next().ok_or(ProfileError::IdentityChanged)?;
        if matching.next().is_some(){return Err(ProfileError::IdentityChanged);}
        let versions=site["versions"].as_array().filter(|rows|rows.len()<=30).ok_or(ProfileError::IdentityChanged)?;
        let mut matching=versions.iter().filter(|row|row["id"]==version);
        let row=matching.next().ok_or(ProfileError::IdentityChanged)?;
        if matching.next().is_some() || row["hash"]!=hash{return Err(ProfileError::IdentityChanged);}
        let bundle=read(&selected[1],&self.held.bundles.file,&OrdinarySitesOwner::bundle_name(item,hash)?,LIMIT)?;
        let bundle:serde_json::Value=serde_json::from_slice(&bundle).map_err(|_|ProfileError::IdentityChanged)?;
        let stored=bundle["files"].as_array().filter(|rows|rows.len()==files.len() && rows.len()<=200).ok_or(ProfileError::IdentityChanged)?;
        let mut seen=std::collections::BTreeSet::new();
        for entry in stored {
            let path=entry["path"].as_str().ok_or(ProfileError::IdentityChanged)?;
            let expected=files.get(path).ok_or(ProfileError::IdentityChanged)?;
            let data=entry["data"].as_str().filter(|data|data.len()<=expected.len().div_ceil(3)*4).ok_or(ProfileError::IdentityChanged)?;
            if !seen.insert(path) || STANDARD.decode(data).map_err(|_|ProfileError::IdentityChanged)?.as_slice()!=expected.as_slice() {
                return Err(ProfileError::IdentityChanged);
            }
        }
        self.revalidate()
    }
}
// Only a genuinely missing hosting marker admits the cold selection.
fn hosting_file_available(entry: Result<File, ProfileError>) -> Result<bool, ProfileError> {
    match entry {
        Err(ProfileError::MissingEntry) => Ok(true),
        Ok(file) => {
            check_regular(&file, file_identity(&file)?)?;
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod hosting_availability_tests {
    use super::*;

    #[test]
    fn hosting_lookup_failure_is_not_an_existing_hosting_connection() {
        assert_eq!(hosting_file_available(Err(ProfileError::MissingEntry)).unwrap(), true);
        assert!(matches!(hosting_file_available(Err(ProfileError::IdentityChanged)), Err(ProfileError::IdentityChanged)));
    }
}

impl OrdinarySitesOwner {
    pub(crate) fn open(roots: OrdinarySourceRoots) -> Result<Self, ProfileError> {
        Self::open_scoped(roots, true)
    }
    fn open_scoped(roots: OrdinarySourceRoots, create: bool) -> Result<Self, ProfileError> {
        roots.revalidate()?;
        let source = &roots.handles.directories[0];
        let marker = open_relative(&source.file, MARKER, false, true);
        let (directory, bundles, marker, marker_identity, marker_bytes) = match marker {
            Ok(marker) => {
                let marker_identity = file_identity(&marker)?;
                check_regular(&marker, marker_identity)?;
                let marker_bytes = bounded_bytes(&marker)?;
                let record: Marker = serde_json::from_slice(&marker_bytes)
                    .map_err(|_| ProfileError::IdentityChanged)?;
                let directory =
                    DirectoryLease::from_file(open_relative(&source.file, DIR, false, false)?)?;
                check_parent(&source.facts, &directory.facts)?;
                let bundles = DirectoryLease::from_file(open_relative(
                    &directory.file,
                    "bundles",
                    false,
                    false,
                )?)?;
                check_parent(&directory.facts, &bundles.facts)?;
                if !record.bundles.matches(bundles.facts.identity)
                    || record.version != 1
                    || record.purpose != "MuseBench ordinary Sites owner"
                    || !record.source.matches(source.facts.identity)
                    || !record.sites.matches(directory.facts.identity)
                {
                    return Err(ProfileError::IdentityChanged);
                }
                (directory, bundles, marker, marker_identity, marker_bytes)
            }
            Err(ProfileError::MissingEntry) if create => {
                let directory =
                    DirectoryLease::from_file(open_relative(&source.file, DIR, true, false)?)?;
                check_parent(&source.facts, &directory.facts)?;
                let bundles = DirectoryLease::from_file(open_relative(
                    &directory.file,
                    "bundles",
                    true,
                    false,
                )?)?;
                check_parent(&directory.facts, &bundles.facts)?;
                let record = Marker {
                    version: 1,
                    purpose: "MuseBench ordinary Sites owner".into(),
                    source: StoredIdentity::from_identity(source.facts.identity),
                    sites: StoredIdentity::from_identity(directory.facts.identity),
                    bundles: StoredIdentity::from_identity(bundles.facts.identity),
                };
                let marker_bytes =
                    serde_json::to_vec(&record).map_err(|_| ProfileError::CreationFailed)?;
                let mut marker = open_relative(&source.file, MARKER, true, true)?;
                let marker_identity = file_identity(&marker)?;
                check_regular(&marker, marker_identity)?;
                marker
                    .write_all(&marker_bytes)
                    .map_err(|_| ProfileError::CreationFailed)?;
                marker
                    .sync_all()
                    .map_err(|_| ProfileError::CreationFailed)?;
                (directory, bundles, marker, marker_identity, marker_bytes)
            }
            Err(e) => return Err(e),
        };
        let held = Arc::new(SitesDirectories {
            roots,
            directory,
            bundles,
            marker,
            marker_identity,
            marker_bytes,
        });
        let owner = Self {
            held,
            preview_generation: Arc::new(()),
            unknown: false,
        };
        owner.revalidate()?;
        Ok(owner)
    }
    pub fn revalidate(&self) -> Result<(), ProfileError> {
        self.held.revalidate()
    }
    pub(crate) fn library_bytes(&self) -> Result<Option<Vec<u8>>, ProfileError> {
        self.read_file(&self.held.directory.file, "library.json", 4 * 1024 * 1024)
    }
    pub(crate) fn cold_selection_available(&self) -> Result<bool, ProfileError> {
        if self.unknown { return Err(ProfileError::IdentityChanged); }
        self.revalidate()?;
        // The source reports a hosting connection error when this file exists
        // in its ordinary offline owner. Preserve that behavior without reading it.
        let available = hosting_file_available(open_relative(&self.held.directory.file, "hosting.bin", false, true))?;
        self.revalidate()?;
        Ok(available)
    }
    fn bundle_name(item: &str, hash: &str) -> Result<String, ProfileError> {
        if !work_item_uuid(item) || hash.len() != 64 || !hash.bytes().all(|ch| ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch)) {
            return Err(ProfileError::InvalidRequest);
        }
        Ok(format!("{item}-{hash}.json"))
    }
    pub(crate) fn bundle_bytes(&self, item: &str, hash: &str) -> Result<Option<Vec<u8>>, ProfileError> {
        self.read_file(&self.held.bundles.file, &Self::bundle_name(item,hash)?, LIMIT)
    }
    pub(crate) fn selected_preview_lease(&self, item: &str, hash: &str) -> Result<OrdinarySitesPreviewLease, ProfileError> {
        let mut lease = self.preview_lease()?;
        let lock = |parent: &File, name: &str| {
            let file = nt_open_shared(Some(parent), name, false, true, Some(1))?;
            check_regular(&file, file_identity(&file)?)?;
            Ok::<_,ProfileError>(file)
        };
        // Keep the library and exact immutable source read-only until the last
        // browser resource drops. The ordinary selection is checked while held.
        lease._selected = Some([
            lock(&self.held.directory.file, "library.json")?,
            lock(&self.held.bundles.file, &Self::bundle_name(item,hash)?)?,
        ]);
        lease.revalidate()?;
        Ok(lease)
    }
    fn read_file(&self, parent: &File, name: &str, limit: u64) -> Result<Option<Vec<u8>>, ProfileError> {
        if self.unknown {
            return Err(ProfileError::IdentityChanged);
        }
        self.revalidate()?;
        // Deny writes and replacement for the lifetime of this read handle.
        let file = match nt_open_shared(Some(parent), name, false, true, Some(1)) {
            Ok(file) => file,
            Err(ProfileError::MissingEntry) => {
                self.revalidate()?;
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        let size = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
        if size > limit {
            return Err(ProfileError::IdentityChanged);
        }
        let mut bytes = vec![0; size as usize];
        let mut offset = 0;
        while offset < bytes.len() {
            let count = file.seek_read(&mut bytes[offset..], offset as u64)
                .map_err(|_| ProfileError::IdentityChanged)?;
            if count == 0 {
                return Err(ProfileError::IdentityChanged);
            }
            offset += count;
        }
        check_regular(&file, identity)?;
        self.revalidate()?;
        Ok(Some(bytes))
    }
    pub(crate) fn preview_lease(&self) -> Result<OrdinarySitesPreviewLease, ProfileError> {
        if self.unknown { return Err(ProfileError::IdentityChanged); }
        self.revalidate()?;
        Ok(OrdinarySitesPreviewLease {
            held: self.held.clone(),
            generation: Arc::downgrade(&self.preview_generation),
            _selected: None,
        })
    }
}
impl SitesDirectories {
    fn revalidate(&self) -> Result<(), ProfileError> {
        self.roots.revalidate()?;
        let source = &self.roots.handles.directories[0];
        self.directory.revalidate()?;
        check_parent(&source.facts, &self.directory.facts)?;
        let current = DirectoryLease::from_file(open_relative(&source.file, DIR, false, false)?)?;
        check_parent(&source.facts, &current.facts)?;
        if current.facts.identity != self.directory.facts.identity
            || !same_path(&current.facts.guid_path, &self.directory.facts.guid_path)
            || !same_path(&current.facts.nt_path, &self.directory.facts.nt_path)
        {
            return Err(ProfileError::IdentityChanged);
        }
        self.bundles.revalidate()?;
        let bundle_named = DirectoryLease::from_file(open_relative(
            &self.directory.file,
            "bundles",
            false,
            false,
        )?)?;
        check_parent(&self.directory.facts, &bundle_named.facts)?;
        if bundle_named.facts.identity != self.bundles.facts.identity {
            return Err(ProfileError::IdentityChanged);
        }
        let named = open_relative(&source.file, MARKER, false, true)?;
        check_regular(&named, self.marker_identity)?;
        check_regular(&self.marker, self.marker_identity)?;
        if bounded_bytes(&named)? != self.marker_bytes
            || bounded_bytes(&self.marker)? != self.marker_bytes
        {
            return Err(ProfileError::IdentityChanged);
        }
        self.roots.revalidate()
    }
}
impl OrdinarySitesOwner {

    fn stage_edit_file(
        &mut self,
        phase: &str,
        destination: &str,
        expected: Option<[u8; 32]>,
        data: &[u8],
    ) -> Result<(), SitesPublicationError> {
        use SitesPublicationError::Rejected;
        let parent = if phase == "bundle" {
            &self.held.bundles.file
        } else {
            &self.held.directory.file
        };
        let stage_parent = parent.try_clone().map_err(|_| Rejected)?;
        let mut random = [0; 16];
        getrandom::fill(&mut random).map_err(|_| Rejected)?;
        random[6] = (random[6] & 0x0f) | 0x40;
        random[8] = (random[8] & 0x3f) | 0x80;
        let hex = format!("{:032x}", u128::from_be_bytes(random));
        let temp = format!(
            ".sites-{}-{}-{}-{}-{}.tmp",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        );
        let staged_id = write_private_stage(&stage_parent, &temp, data, || true)
            .map_err(|error| match error {
                ProfileError::CleanupUnknownAfterCreationFailed | ProfileError::CleanupUnknownAfterInvalidRequest => {
                    self.unknown = true;
                    SitesPublicationError::Unknown
                }
                _ => Rejected,
            })?;
        let result = self.publish(
            phase,
            &temp,
            destination,
            data.len() as u64,
            expected,
            Sha256::digest(data).into(),
        );
        if result.is_err() {
            if let Ok(file) = file_open(&stage_parent, &temp, true) {
                if check_regular(&file, staged_id).is_ok() {
                    let _ = mark_delete_on_close(&file);
                }
            }
        }
        result
    }

    /// Keep the selected immutable bundle pinned through the index replacement.
    /// A failure before the index switch preserves the prior visible draft.
    pub(crate) fn save_edit(
        &mut self,
        item: &str,
        old: &str,
        old_bundle: [u8; 32],
        revision: [u8; 32],
        new: &str,
        bundle: &[u8],
        library: &[u8],
    ) -> Result<[u8; 32], SitesPublicationError> {
        use SitesPublicationError::{Rejected, Unknown};
        let hex = |v: &str| {
            v.len() == 64
                && v.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        if self.unknown {
            return Err(Unknown);
        }
        if !work_item_uuid(item)
            || !hex(old)
            || !hex(new)
            || library.len() > 4 * 1024 * 1024
            || bundle.len() as u64 > LIMIT
            || !self.cold_selection_available().map_err(|_| Rejected)?
        {
            return Err(Rejected);
        }
        let old_name = format!("{item}-{old}.json");
        let selected = file_open(&self.held.bundles.file, &old_name, false)?;
        if digest(&selected, None)? != old_bundle {
            return Err(Rejected);
        }
        let expected_library = file_open(&self.held.directory.file, "library.json", false)?;
        if digest(&expected_library, None)? != revision {
            return Err(Rejected);
        }
        let name = format!("{item}-{new}.json");
        let target_hash = if new == old {
            old_bundle
        } else {
            let hash: [u8; 32] = Sha256::digest(bundle).into();
            match self.bundle_bytes(item, new).map_err(|_| Rejected)? {
                Some(existing) if existing.as_slice() == bundle => (),
                Some(_) => return Err(Rejected),
                None => self.stage_edit_file("bundle", &name, None, bundle)?,
            }
            hash
        };
        // A pre-existing bundle with the same canonical hash may use a different
        // serialization. Handoff must retain the hash of the actual file.
        let target = file_open(&self.held.bundles.file, &name, false)?;
        if digest(&target, None)? != target_hash {
            return Err(Rejected);
        }
        drop(expected_library);
        self.stage_edit_file("library", "library.json", Some(revision), library)?;
        Ok(target_hash)
    }

    pub(crate) fn create_site(&mut self,item:&str,hash:&str,revision:Option<[u8;32]>,bundle:&[u8],library:&[u8])->Result<(),SitesPublicationError>{
        use SitesPublicationError::{Rejected,Unknown};
        if self.unknown{return Err(Unknown);}
        if !work_item_uuid(item) || hash.len()!=64 || !hash.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)) || bundle.is_empty() || bundle.len() as u64>LIMIT || library.is_empty() || library.len()>4*1024*1024 || !self.cold_selection_available().map_err(|_|Rejected)? {return Err(Rejected);}
        let current=self.library_bytes().map_err(|_|Rejected)?;
        if current.as_deref().map(|b|<[u8;32]>::from(Sha256::digest(b)))!=revision || self.bundle_bytes(item,hash).map_err(|_|Rejected)?.is_some(){return Err(Rejected);}
        let leaf=format!("{item}-{hash}.json");
        self.stage_edit_file("bundle",&leaf,None,bundle)?;
        let pinned=file_open(&self.held.bundles.file,&leaf,false)?;
        if digest(&pinned,None)?!=<[u8;32]>::from(Sha256::digest(bundle)){return Err(Rejected);}
        self.stage_edit_file("library","library.json",revision,library)
    }

    pub fn fence_unknown(&mut self) {
        self.preview_generation = Arc::new(());
        self.unknown = true;
    }
    pub fn publish(
        &mut self,
        phase: &str,
        temp: &str,
        destination: &str,
        bytes: u64,
        expected: Option<[u8; 32]>,
        sha256: [u8; 32],
    ) -> Result<(), SitesPublicationError> {
        if self.unknown {
            return Err(SitesPublicationError::Unknown);
        }
        let id = temp
            .strip_prefix(".sites-")
            .and_then(|v| v.strip_suffix(".tmp"))
            .ok_or(SitesPublicationError::Rejected)?;
        if !work_item_uuid(id) || bytes == 0 || bytes > LIMIT {
            return Err(SitesPublicationError::Rejected);
        }
        let parent = match phase {
            "library" if destination == "library.json" => &self.held.directory.file,
            "bundle"
                if destination.is_ascii()
                    && destination.len() == 106
                    && destination.as_bytes().get(36) == Some(&b'-')
                    && destination.ends_with(".json")
                    && work_item_uuid(&destination[..36])
                    && destination[37..101]
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) =>
            {
                &self.held.bundles.file
            }
            _ => return Err(SitesPublicationError::Rejected),
        };
        self.revalidate()
            .map_err(|_| SitesPublicationError::Rejected)?;
        let staged = file_open(parent, temp, true)?;
        let identity = file_identity(&staged).map_err(|_| SitesPublicationError::Rejected)?;
        if digest(&staged, Some(bytes))? != sha256 {
            return Err(SitesPublicationError::Rejected);
        }
        match (expected, open_relative(parent, destination, false, true)) {
            (None, Err(ProfileError::MissingEntry)) => (),
            (Some(expected), Ok(file)) if digest(&file, None)? == expected => (),
            _ => return Err(SitesPublicationError::Rejected),
        }
        self.revalidate()
            .map_err(|_| SitesPublicationError::Rejected)?;
        let name: Vec<u16> = destination.encode_utf16().collect();
        let mut info = Rename {
            replace: expected.is_some() as u8,
            root: std::ptr::null_mut(),
            name_bytes: (name.len() * 2) as u32,
            name: [0; 128],
        };
        info.name[..name.len()].copy_from_slice(&name);
        // Once the OS rename is dispatched, failed confirmation remains unknown.
        self.preview_generation = Arc::new(());
        self.unknown = true;
        let mut io = IoStatusBlock {
            status_or_pointer: 0,
            information: 0,
        };
        let status = unsafe {
            NtSetInformationFile(
                staged.as_raw_handle(),
                &mut io,
                &info as *const _ as *const c_void,
                std::mem::size_of::<Rename>() as u32,
                10,
            )
        };
        if status != 0 || io.status_or_pointer as i32 != 0 {
            return Err(SitesPublicationError::Unknown);
        }
        drop(staged);
        let after =
            file_open(parent, destination, false).map_err(|_| SitesPublicationError::Unknown)?;
        if file_identity(&after).ok() != Some(identity)
            || digest(&after, Some(bytes)).ok() != Some(sha256)
            || self.revalidate().is_err()
        {
            return Err(SitesPublicationError::Unknown);
        }
        self.unknown = false;
        Ok(())
    }
}

mod direct { include!("ordinary_sites_direct.rs"); }
pub use direct::{OrdinaryLocalSites, OrdinarySitesStorage};
