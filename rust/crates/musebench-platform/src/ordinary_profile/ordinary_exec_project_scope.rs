// Source discovery for projectMcpSnapshot. Profile settings and environment
// bindings belong to the calling review. This lease never reads a Git pointer
// or follows it into a different worktree.
use super::*;
use super::instructions::{check_child, content, open_child, route, stamp, timely, InstructionFiles};
use std::time::Instant;
use zeroize::Zeroize;

const SOURCE: &str = ".mcp.json";
const GIT: &str = ".git";
const MAX_FILE: usize = 1024 * 1024;
const MAX_TOTAL: usize = 2 * MAX_FILE;

struct Pin {
    handle: File,
    info: [u32; 13],
    alias: String,
}

fn drive_path(file: &File) -> Result<String, ProfileError> {
    let path = normalized_path(file, 0)?;
    let alias = path.strip_prefix(r"\\?\").ok_or(ProfileError::UnsupportedDriveMapping)?;
    if !alias.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        || alias.as_bytes().get(1..3) != Some(&b":\\"[..])
    {
        return Err(ProfileError::UnsupportedDriveMapping);
    }
    Ok(alias.to_owned())
}

impl Pin {
    fn read(parent: &File, name: &str, directory: bool) -> Result<Self, ProfileError> {
        let (handle, info) = open_child(parent, name, directory, false)?;
        let alias = drive_path(&handle)?;
        let (base, leaf) = alias.rsplit_once('\\').ok_or(ProfileError::IdentityChanged)?;
        if base != drive_path(parent)? || !same_path(leaf, name) {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(Self { handle, info, alias })
    }

    fn current(&self, parent: &File, name: &str, directory: bool) -> Result<(), ProfileError> {
        check_child(parent, name, directory, &self.handle, &self.info)?;
        if drive_path(&self.handle)? != self.alias { return Err(ProfileError::IdentityChanged); }
        Ok(())
    }
}

pub(in crate::ordinary_profile::native) struct ProjectScope {
    owner: Arc<OrdinaryProfile>,
    chain: Vec<DirectoryLease>,
    first: usize,
    root: String,
    boundary: String,
    marker: Option<(bool, Pin)>,
    // One entry per in-scope directory, including missing names. Only real
    // files occupy slots in sources, in boundary-to-selected merge order.
    slots: Vec<Option<Pin>>,
    sources: Vec<(String, Vec<u8>)>,
    instructions: Option<InstructionFiles>,
}

impl Drop for ProjectScope {
    fn drop(&mut self) {
        for (_, bytes) in &mut self.sources { bytes.zeroize(); }
    }
}

fn boundary(
    chain: &[DirectoryLease], owned_start: usize, until: Instant,
) -> Result<(usize, Option<bool>), ProfileError> {
    for (depth, (index, dir)) in chain.iter().enumerate().rev().enumerate() {
        timely(until)?;
        if depth >= 64 { return Err(ProfileError::InvalidRequest); }
        if let Some(directory) = kind(&dir.file, GIT)? {
            // A fixed-name metadata probe outside the project lease cannot
            // authorize opening that marker, its instructions or its config.
            if index < owned_start { return Err(ProfileError::InvalidRequest); }
            return Ok((index, Some(directory)));
        }
    }
    Ok((chain.len().checked_sub(1).ok_or(ProfileError::InvalidRequest)?, None))
}

impl ProjectScope {
    pub(in crate::ordinary_profile::native) fn read(
        roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace, until: Instant,
    ) -> Result<Self, ProfileError> {
        timely(until)?;
        let mut chain = Vec::new();
        for dir in route(roots, workspace)? {
            timely(until)?;
            let file = dir.file.try_clone().map_err(|_| ProfileError::IdentityChanged)?;
            chain.push(DirectoryLease { file, facts: dir.facts.clone() });
        }
        let (first, git) = boundary(&chain, roots.profile.chain.directories.len(), until)?;
        let root = drive_path(&chain.last().ok_or(ProfileError::InvalidRequest)?.file)?;
        let boundary = drive_path(&chain[first].file)?;
        let marker = match git {
            Some(directory) => Some((directory, Pin::read(&chain[first].file, GIT, directory)?)),
            None => None,
        };
        let mut scope = Self {
            owner: roots.profile.clone(), chain, first, root, boundary, marker,
            slots: vec![], sources: vec![], instructions: None,
        };
        scope.check_aliases(roots, workspace, until)?;
        let mut remaining = MAX_TOTAL;
        for dir in &scope.chain[first..] {
            timely(until)?;
            match kind(&dir.file, SOURCE)? {
                None => scope.slots.push(None),
                Some(true) => return Err(ProfileError::InvalidRequest),
                Some(false) => {
                    let pin = Pin::read(&dir.file, SOURCE, false)?;
                    let bytes = content(&pin.handle, remaining.min(MAX_FILE), until)?;
                    remaining -= bytes.len();
                    // The original path.join appends the fixed filename, even
                    // if a case-insensitive lookup resolves another casing.
                    scope.sources.push((format!("{}\\{SOURCE}", drive_path(&dir.file)?), bytes));
                    scope.slots.push(Some(pin));
                }
            }
        }
        // An absent project overlay must not trigger instruction discovery.
        if !scope.sources.is_empty() {
            scope.check_boundary(roots, until)?;
            scope.instructions = Some(InstructionFiles::read_project(
                roots, workspace, first, git.is_some(), until,
            )?);
        }
        scope.current(roots, workspace, until)?;
        Ok(scope)
    }

    fn check_aliases(
        &self, roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace, until: Instant,
    ) -> Result<(), ProfileError> {
        timely(until)?;
        if !Arc::ptr_eq(&self.owner, &roots.profile) { return Err(ProfileError::IdentityChanged); }
        let actual = route(roots, workspace)?;
        // Validate the public drive spelling independently of the retained
        // GUID path. Reopen components only, with OBJ_DONT_REPARSE.
        let public = pin_existing(Path::new(&self.root))?;
        if actual.len() != self.chain.len() || public.directories.len() != self.chain.len()
            || drive_path(&self.chain[self.first].file)? != self.boundary
            || drive_path(&public.last().file)? != self.root
        {
            return Err(ProfileError::IdentityChanged);
        }
        for ((dir, live), alias) in self.chain.iter().zip(actual).zip(&public.directories) {
            timely(until)?;
            dir.revalidate()?;
            if dir.facts.identity != live.facts.identity || dir.facts.identity != alias.facts.identity
                || dir.facts.guid_path != alias.facts.guid_path || dir.facts.nt_path != alias.facts.nt_path
            {
                return Err(ProfileError::IdentityChanged);
            }
        }
        Ok(())
    }

    fn check_boundary(&self, roots: &OrdinarySourceRoots, until: Instant) -> Result<(), ProfileError> {
        // Check all closer marker names too. A newly added .git can narrow
        // the source set even when the old marker has not changed.
        let discovered = boundary(&self.chain, roots.profile.chain.directories.len(), until)?;
        if discovered != (self.first, self.marker.as_ref().map(|(dir, _)| *dir)) {
            return Err(ProfileError::IdentityChanged);
        }
        if let Some((directory, marker)) = &self.marker {
            marker.current(&self.chain[self.first].file, GIT, *directory)?;
        }
        timely(until)
    }

    pub(in crate::ordinary_profile::native) fn current(
        &self, roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace, until: Instant,
    ) -> Result<(), ProfileError> {
        self.check_aliases(roots, workspace, until)?;
        self.check_boundary(roots, until)?;
        if let Some(files) = &self.instructions { files.current(roots, workspace, until)?; }
        let mut sources = self.sources.iter();
        for (dir, slot) in self.chain[self.first..].iter().zip(&self.slots) {
            timely(until)?;
            match (slot, kind(&dir.file, SOURCE)?) {
                (None, None) => (),
                (Some(pin), Some(false)) => {
                    let (path, bytes) = sources.next().ok_or(ProfileError::IdentityChanged)?;
                    pin.current(&dir.file, SOURCE, false)?;
                    let found = Zeroizing::new(content(&pin.handle, bytes.len(), until)?);
                    if found.as_slice() != bytes.as_slice() || stamp(&pin.handle)? != pin.info
                        || *path != format!("{}\\{SOURCE}", drive_path(&dir.file)?)
                    {
                        return Err(ProfileError::IdentityChanged);
                    }
                }
                _ => return Err(ProfileError::IdentityChanged),
            }
        }
        if sources.next().is_some() { return Err(ProfileError::IdentityChanged); }
        self.check_boundary(roots, until)
    }

    pub(in crate::ordinary_profile::native) fn root(&self) -> &str { &self.root }
    pub(in crate::ordinary_profile::native) fn boundary(&self) -> &str { &self.boundary }
    pub(in crate::ordinary_profile::native) fn marker(&self) -> Value {
        match &self.marker {
            None => Value::Null,
            Some((true, _)) => serde_json::json!({"kind":"directory","size":0}),
            Some((false, pin)) => {
                let size = (u64::from(pin.info[8]) << 32) | u64::from(pin.info[9]);
                serde_json::json!({"kind":"file","size":size})
            }
        }
    }
    pub(in crate::ordinary_profile::native) fn sources(&self) -> &[(String, Vec<u8>)] {
        &self.sources
    }
    pub(in crate::ordinary_profile::native) fn instructions(&self) -> &[(String, String)] {
        self.instructions.as_ref().map_or(&[], InstructionFiles::files)
    }
    pub(in crate::ordinary_profile::native) fn covers(&self, parent: &File) -> bool {
        let Ok(facts) = observe_root(parent) else { return false; };
        self.chain[self.first..].iter().any(|dir| {
            dir.facts.identity == facts.identity && dir.facts.guid_path == facts.guid_path
                && dir.facts.nt_path == facts.nt_path
        })
    }
}
