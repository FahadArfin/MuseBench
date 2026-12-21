use super::*;
use std::{collections::{BTreeMap, BTreeSet}, time::Instant};

const FILE_LIMIT: usize = 5 * 1024 * 1024;
const TOTAL_LIMIT: usize = 25 * 1024 * 1024;
const MAX_FILES: usize = 200;
// Each of the 200 permitted files may have up to fifteen parent directories.
const MAX_ENTRIES: usize = MAX_FILES * 16;

fn timely(deadline: Instant) -> Result<(), ProfileError> {
    if Instant::now() >= deadline { Err(ProfileError::IdentityChanged) } else { Ok(()) }
}

fn child_directory(parent: &DirectoryLease, name: &str, create: bool) -> Result<DirectoryLease, ProfileError> {
    let child = DirectoryLease::from_file(open_render_directory(&parent.file, name, create)?)?;
    check_parent(&parent.facts, &child.facts)?;
    Ok(child)
}

fn check_named(parent: &DirectoryLease, name: &str, child: &DirectoryLease) -> Result<(), ProfileError> {
    child.revalidate()?;
    let named = child_directory(parent, name, false)?;
    if named.facts.identity != child.facts.identity { return Err(ProfileError::IdentityChanged); }
    Ok(())
}

fn write_new(parent: &DirectoryLease, name: &str, data: &[u8]) -> Result<(), ProfileError> {
    let mut file = open_relative(&parent.file, name, true, true)?;
    let identity = file_identity(&file)?;
    check_regular(&file, identity)?;
    check_parent(&parent.facts, &observe_root(&file)?)?;
    file.write_all(data).and_then(|_| file.sync_all()).map_err(|_| ProfileError::CreationFailed)?;
    check_regular(&file, identity)
}

fn read_regular(parent: &DirectoryLease, name: &str, limit: usize, deadline: Instant) -> Result<(File, Identity, Vec<u8>), ProfileError> {
    timely(deadline)?;
    let file = nt_open_shared(Some(&parent.file), name, false, true, Some(1))?;
    let identity = file_identity(&file)?;
    check_regular(&file, identity)?;
    check_parent(&parent.facts, &observe_root(&file)?)?;
    let size = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
    if size > limit as u64 { return Err(ProfileError::InvalidRequest); }
    let mut bytes = vec![0; size as usize];
    let mut offset = 0;
    while offset < bytes.len() {
        timely(deadline)?;
        let end = (offset + 65536).min(bytes.len());
        let count = file.seek_read(&mut bytes[offset..end], offset as u64).map_err(|_| ProfileError::IdentityChanged)?;
        if count == 0 { return Err(ProfileError::IdentityChanged); }
        offset += count;
    }
    check_regular(&file, identity)?;
    Ok((file, identity, bytes))
}

fn valid_component(name: &str) -> bool {
    !name.is_empty() && name.encode_utf16().count() <= 255
        && !name.starts_with('.') && !name.ends_with(['.', ' '])
        && !name.chars().any(|ch| ch.is_ascii_control() || "\\/:<>\"|*?#%".contains(ch))
}

fn valid_path(path: &str, directory: bool, admits: &impl Fn(&str,bool)->bool) -> bool {
    path.encode_utf16().count() <= 512 && path.split('/').count() <= 16
        && path.split('/').all(valid_component) && admits(path, directory)
}

fn listing(parent: &DirectoryLease, limit: usize, deadline: Instant) -> Result<BTreeMap<String, bool>, ProfileError> {
    timely(deadline)?;
    parent.revalidate()?;
    let mut names = BTreeMap::new();
    let mut folded = BTreeSet::new();
    for entry in std::fs::read_dir(&parent.facts.guid_path).map_err(|_| ProfileError::IdentityChanged)? {
        timely(deadline)?;
        let entry = entry.map_err(|_| ProfileError::IdentityChanged)?;
        let name = entry.file_name().into_string().map_err(|_| ProfileError::IdentityChanged)?;
        let kind = entry.file_type().map_err(|_| ProfileError::IdentityChanged)?;
        if names.len() >= limit || !valid_component(&name) || !(kind.is_dir() || kind.is_file())
            || !folded.insert(name.to_lowercase()) || names.insert(name, kind.is_dir()).is_some() {
            return Err(ProfileError::InvalidRequest);
        }
    }
    parent.revalidate()?;
    Ok(names)
}

/// One fresh generation session. Neither the profile nor its committed site
/// bundle is mounted or modified here. The runtime must retain this lease for
/// its entire job lifetime, and collect only after authoritative completion.
///
/// In particular this is directory identity ownership, rather than a process
/// sandbox. The restricted tool/runtime owner must enforce the public-only
/// boundary and disallow external commands.
pub struct OrdinarySitesGenerationWorkspace {
    roots: OrdinarySourceRoots,
    claimed: std::sync::atomic::AtomicBool,
    name: String,
    root: DirectoryLease,
    public: DirectoryLease,
    package: File,
    package_identity: Identity,
    package_bytes: Vec<u8>,
    cwd: PathBuf,
}

impl OrdinarySitesGenerationWorkspace {
    /// Input must already have passed the desktop canonical bundle validator.
    /// The same public-entry predicate must be supplied for both operations.
    pub fn stage(
        profile: Arc<OrdinaryProfile>,
        item: &str,
        files: &[(String, Vec<u8>)],
        deadline: Instant,
        admits: impl Fn(&str,bool)->bool,
    ) -> Result<Self, ProfileError> {
        timely(deadline)?;
        if !work_item_uuid(item) || files.is_empty() || files.len() > MAX_FILES {
            return Err(ProfileError::InvalidRequest);
        }
        let mut paths = BTreeSet::new();
        let mut total = 0;
        for (path, data) in files {
            timely(deadline)?;
            if !valid_path(path, false, &admits) || data.len() > FILE_LIMIT
                || !paths.insert(path.to_lowercase()) { return Err(ProfileError::InvalidRequest); }
            total += data.len();
            if total > TOTAL_LIMIT { return Err(ProfileError::InvalidRequest); }
        }
        if !files.iter().any(|(path, _)| path == "index.html")
            || paths.iter().any(|path| path.match_indices('/').any(|(index, _)| paths.contains(&path[..index]))) {
            return Err(ProfileError::InvalidRequest);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        roots.revalidate()?;
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy).map_err(|_| ProfileError::EntropyUnavailable)?;
        let name = format!("musebench-site-generation-{}", hex(&entropy));
        timely(deadline)?;
        let root = child_directory(&roots.handles.directories[2], &name, true)?;
        let public = child_directory(&root, "public", true)?;
        let package_bytes = serde_json::to_vec(&serde_json::json!({
            "name": format!("musebench-site-{item}"), "private": true, "scripts": {}
        })).map_err(|_| ProfileError::CreationFailed)?;
        write_new(&root, "package.json", &package_bytes)?;
        let (package, package_identity, actual) = read_regular(&root, "package.json", package_bytes.len(), deadline)?;
        if actual != package_bytes { return Err(ProfileError::IdentityChanged); }

        for (path, data) in files {
            timely(deadline)?;
            let mut parts = path.rsplitn(2, '/');
            let leaf = parts.next().ok_or(ProfileError::InvalidRequest)?;
            let mut held = Vec::new();
            if let Some(prefix) = parts.next() {
                let mut relative = String::new();
                for name in prefix.split('/') {
                    timely(deadline)?;
                    if !relative.is_empty() { relative.push('/'); }
                    relative.push_str(name);
                    if !valid_path(&relative, true, &admits) { return Err(ProfileError::InvalidRequest); }
                    let parent = held.last().unwrap_or(&public);
                    let child = match child_directory(parent, name, true) {
                        Ok(child) => child,
                        Err(ProfileError::Collision) => child_directory(parent, name, false)?,
                        Err(error) => return Err(error),
                    };
                    held.push(child);
                }
            }
            write_new(held.last().unwrap_or(&public), leaf, data)?;
        }
        let cwd = PathBuf::from(normalized_path(&root.file, 0)?);
        let owner = Self { roots, claimed: std::sync::atomic::AtomicBool::new(false), name, root, public, package, package_identity, package_bytes, cwd };
        // Re-read through the retained handles before exposing the new workspace.
        // This also catches filesystem aliases and unexpected concurrent entries.
        let staged = owner.collect(deadline, &admits)?;
        let expected: BTreeMap<_,_> = files.iter().map(|(path,bytes)| (path.as_str(),bytes.as_slice())).collect();
        let actual: BTreeMap<_,_> = staged.iter().map(|(path,bytes)| (path.as_str(),bytes.as_slice())).collect();
        if actual != expected { return Err(ProfileError::IdentityChanged); }
        timely(deadline)?;
        Ok(owner)
    }

    pub fn revalidate(&self) -> Result<(), ProfileError> {
        self.roots.revalidate()?;
        check_named(&self.roots.handles.directories[2], &self.name, &self.root)?;
        check_named(&self.root, "public", &self.public)?;
        check_regular(&self.package, self.package_identity)?;
        let named = nt_open_shared(Some(&self.root.file), "package.json", false, true, Some(1))?;
        check_regular(&named, self.package_identity)?;
        let dos = normalized_path(&self.root.file, 0)?;
        if self.cwd != PathBuf::from(dos) { return Err(ProfileError::IdentityChanged); }
        Ok(())
    }

    pub fn profile(&self) -> &Arc<OrdinaryProfile> { &self.roots.profile }

    pub(crate) fn claim(&self) -> bool {
        !self.claimed.swap(true, std::sync::atomic::Ordering::AcqRel)
    }

    pub fn directory(&self) -> Result<PathBuf, ProfileError> {
        self.revalidate()?;
        Ok(self.cwd.clone())
    }

    /// The package must still be the stub and only public output may be
    /// returned. Keep all files pinned and recheck each directory listing so
    /// concurrent replacement or mutation fails before handing back bytes.
    pub fn collect(
        &self,
        deadline: Instant,
        admits: impl Fn(&str,bool)->bool,
    ) -> Result<Vec<(String,Vec<u8>)>, ProfileError> {
        timely(deadline)?;
        self.revalidate()?;
        let expected = BTreeMap::from([("package.json".into(), false), ("public".into(), true)]);
        if listing(&self.root, 2, deadline)? != expected { return Err(ProfileError::InvalidRequest); }
        let (_, identity, bytes) = read_regular(&self.root, "package.json", self.package_bytes.len(), deadline)?;
        if identity != self.package_identity || bytes != self.package_bytes { return Err(ProfileError::IdentityChanged); }
        let root = DirectoryLease::from_file(self.public.file.try_clone().map_err(|_| ProfileError::IdentityChanged)?)?;
        let mut collected = Collection::default();
        collected.walk(root, "", deadline, &admits)?;
        for (file, identity) in &collected.regulars {
            timely(deadline)?;
            check_regular(file, *identity)?;
        }
        for (parent, names) in &collected.listings {
            if listing(parent, names.len(), deadline)? != *names { return Err(ProfileError::IdentityChanged); }
        }
        if !collected.files.iter().any(|(path, _)| path == "index.html")
            || listing(&self.root, 2, deadline)? != expected { return Err(ProfileError::InvalidRequest); }
        self.revalidate()?;
        timely(deadline)?;
        Ok(collected.files)
    }

    /// Called only after the runtime has authoritatively exited and released
    /// its lease. An unexpected entry or identity change preserves the
    /// remaining disposable workspace for inspection.
    pub fn cleanup(self, deadline: Instant, admits: impl Fn(&str,bool)->bool) -> Result<(), ProfileError> {
        self.collect(deadline, &admits)?;
        let Self { roots, name, root, public, package, package_identity, .. } = self;
        remove_public(&public, "", deadline, &admits)?;
        let public_identity = public.facts.identity;
        drop(public);
        remove_named(&root, "public", false, public_identity)?;
        drop(package);
        remove_named(&root, "package.json", true, package_identity)?;
        let root_identity = root.facts.identity;
        drop(root);
        roots.revalidate()?;
        timely(deadline)?;
        remove_named(&roots.handles.directories[2], &name, false, root_identity)?;
        roots.revalidate()
    }
}

fn remove_named(parent: &DirectoryLease, name: &str, regular: bool, identity: Identity) -> Result<(), ProfileError> {
    parent.revalidate()?;
    let file = open_relative_for_delete(&parent.file, name, regular)?;
    if regular { check_regular(&file, identity)?; } else { check_directory(&file)?; }
    let facts = observe_root(&file)?;
    check_parent(&parent.facts, &facts)?;
    if facts.identity != identity { return Err(ProfileError::IdentityChanged); }
    mark_delete_on_close(&file)
}

fn remove_public(parent: &DirectoryLease, prefix: &str, deadline: Instant, admits: &impl Fn(&str,bool)->bool) -> Result<(), ProfileError> {
    let names = listing(parent, MAX_ENTRIES, deadline)?;
    for (name, is_dir) in names {
        timely(deadline)?;
        let relative = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        if !valid_path(&relative, is_dir, admits) { return Err(ProfileError::InvalidRequest); }
        if is_dir {
            let child = child_directory(parent, &name, false)?;
            remove_public(&child, &relative, deadline, admits)?;
            let identity = child.facts.identity;
            drop(child);
            remove_named(parent, &name, false, identity)?;
        } else {
            let (file, identity, _) = read_regular(parent, &name, FILE_LIMIT, deadline)?;
            drop(file);
            remove_named(parent, &name, true, identity)?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct Collection {
    entries: usize,
    total: usize,
    files: Vec<(String,Vec<u8>)>,
    regulars: Vec<(File, Identity)>,
    listings: Vec<(DirectoryLease, BTreeMap<String,bool>)>,
}

impl Collection {
    fn walk(&mut self, parent: DirectoryLease, prefix: &str, deadline: Instant, admits: &impl Fn(&str,bool)->bool) -> Result<(), ProfileError> {
        let names = listing(&parent, MAX_ENTRIES - self.entries, deadline)?;
        self.entries += names.len();
        for (name, directory) in &names {
            timely(deadline)?;
            let relative = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            if !valid_path(&relative, *directory, admits) { return Err(ProfileError::InvalidRequest); }
            if *directory {
                self.walk(child_directory(&parent, name, false)?, &relative, deadline, admits)?;
            } else {
                if self.files.len() == MAX_FILES { return Err(ProfileError::InvalidRequest); }
                let (file, identity, bytes) = read_regular(&parent, name, FILE_LIMIT.min(TOTAL_LIMIT - self.total), deadline)?;
                self.total += bytes.len();
                self.regulars.push((file, identity));
                self.files.push((relative, bytes));
            }
        }
        self.listings.push((parent, names));
        Ok(())
    }
}
