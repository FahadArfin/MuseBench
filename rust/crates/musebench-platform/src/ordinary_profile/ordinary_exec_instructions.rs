// The standalone grant and project MCP snapshot use the same instruction
// traversal. Only the latter may bind a chain of owned Git directories.
use super::*;
use sha2::{Digest, Sha256};
use std::time::Instant;

const INSTRUCTION_ROOTS: [&str; 8] = [
    ".agents", ".muse", ".codex", ".claude",
    "AGENTS.md", "CLAUDE.md", "MUSE.md", "CODEX.md",
];
const MAX_ENTRIES: usize = 500;
const MAX_FILES: usize = 200;
const MAX_FILE: usize = 100_000;
const MAX_TOTAL: usize = 500_000;

type Listing = Vec<(String, bool)>;
type RootNames = Vec<(usize, String, bool)>;

#[derive(Clone, Copy)]
enum Scope {
    Standalone,
    ProjectMcp { first: usize, git: bool },
}

#[derive(Clone, Copy)]
enum Parent {
    Project(usize),
    Folder(usize),
}

struct PinnedInstruction {
    parent: Parent,
    name: String,
    file: File,
    stamp: [u32; 13],
    digest: [u8; 32],
}

struct Folder {
    parent: Parent,
    name: String,
    directory: DirectoryLease,
    stamp: [u32; 13],
    listing: Listing,
}

pub(in crate::ordinary_profile::native) struct InstructionFiles {
    owner: Arc<OrdinaryProfile>,
    // Ancestors outside the declared scope receive fixed-name probes only.
    chain: Vec<(File, Identity)>,
    scope: Scope,
    names: RootNames,
    folders: Vec<Folder>,
    held: Vec<PinnedInstruction>,
    files: Vec<(String, String)>,
    fingerprint: String,
}

pub(super) fn timely(until: Instant) -> Result<(), ProfileError> {
    if Instant::now() >= until { Err(ProfileError::IdentityChanged) } else { Ok(()) }
}

pub(super) fn route<'a>(
    roots: &'a OrdinarySourceRoots,
    workspace: &'a OrdinaryModelWorkspace,
) -> Result<Vec<&'a DirectoryLease>, ProfileError> {
    if roots.work_controller.is_some() { return Err(ProfileError::InvalidRequest); }
    roots.check_project_workspace(workspace)?;
    let projects = roots.handles.directories[1..=2].iter().find(|parent| {
        if let Some(first) = workspace.held.first() {
            check_parent(&parent.facts, &first.facts).is_ok()
        } else {
            normalized_path(&parent.file, 0).ok().as_deref() == workspace.cwd.to_str()
        }
    }).ok_or(ProfileError::IdentityChanged)?;
    let selected = workspace.held.last().unwrap_or(projects);
    if workspace.cwd.to_str() != Some(normalized_path(&selected.file, 0)?.as_str()) {
        return Err(ProfileError::IdentityChanged);
    }
    let mut route: Vec<_> = roots.profile.chain.directories.iter().collect();
    route.push(projects);
    route.extend(&workspace.held);
    for pair in route.windows(2) {
        check_parent(&pair[0].facts, &pair[1].facts)?;
    }
    Ok(route)
}

fn selected_names(
    chain: &[(File, Identity)], scope: Scope, until: Instant,
) -> Result<RootNames, ProfileError> {
    let last = chain.len().checked_sub(1).ok_or(ProfileError::InvalidRequest)?;
    let first = match scope {
        Scope::Standalone => last,
        Scope::ProjectMcp { first, .. } => first,
    };
    // No Git exception for plain instruction grants. A non-Git MCP review
    // also rejects ancestor instructions, but its own .mcp.json is expected.
    if !matches!(scope, Scope::ProjectMcp { git: true, .. }) {
        for (dir, _) in chain[..last].iter().rev() {
            timely(until)?;
            for name in INSTRUCTION_ROOTS {
                if kind(dir, name)?.is_some() { return Err(ProfileError::InvalidRequest); }
            }
            if matches!(scope, Scope::Standalone) && kind(dir, ".mcp.json")?.is_some() {
                return Err(ProfileError::InvalidRequest);
            }
        }
    }
    if matches!(scope, Scope::Standalone) && kind(&chain[last].0, ".mcp.json")?.is_some() {
        return Err(ProfileError::InvalidRequest);
    }
    let mut names = Vec::new();
    for (index, (dir, _)) in chain.iter().enumerate().skip(first) {
        timely(until)?;
        for name in INSTRUCTION_ROOTS {
            if let Some(directory) = kind(dir, name)? {
                if names.len() >= MAX_ENTRIES { return Err(ProfileError::InvalidRequest); }
                names.push((index, name.to_owned(), directory));
            }
        }
    }
    Ok(names)
}

// Ignore only last-access time. Keep attributes, creation/write times,
// volume, byte count, link count and both halves of the file index.
pub(super) fn stamp(file: &File) -> Result<[u32; 13], ProfileError> {
    let mut info = file_information(file)?;
    info[3] = 0;
    info[4] = 0;
    Ok(info)
}

// The same relative name must still designate the held object. A second
// lookup catches alternate short names, link additions and parent changes.
pub(super) fn open_child(
    parent: &File, name: &str, is_dir: bool, exact: bool,
) -> Result<(File, [u32; 13]), ProfileError> {
    let file = nt_open_shared(Some(parent), name, false, !is_dir, Some(1))?;
    let before = stamp(&file)?;
    if before[0] & 0x0044_1440 != 0 { // device, redirect, offline or recall
        return Err(ProfileError::InvalidRequest);
    }
    let observed = observe_root(&file)?;
    check_parent(&observe_root(parent)?, &observed)?;
    let leaf = observed.guid_path.rsplit('\\').next().ok_or(ProfileError::IdentityChanged)?;
    if !same_path(leaf, name) || exact && leaf != name {
        return Err(ProfileError::IdentityChanged);
    }
    if is_dir { check_directory(&file)?; } else { check_regular(&file, observed.identity)?; }
    Ok((file, before))
}

pub(super) fn check_child(
    parent: &File, name: &str, is_dir: bool, held: &File, before: &[u32; 13],
) -> Result<(), ProfileError> {
    let (fresh, info) = open_child(parent, name, is_dir, false)?;
    if info != *before || stamp(held)? != *before
        || normalized_path(&fresh, 1)? != normalized_path(held, 1)?
        || normalized_path(&fresh, 2)? != normalized_path(held, 2)?
    {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(())
}

fn children(
    directory: &DirectoryLease, remaining: usize, until: Instant,
) -> Result<Listing, ProfileError> {
    let mut names = Vec::new();
    // This GUID path belongs to the pinned, non-reparse directory. All
    // content opens below use its handle, never the strings returned here.
    for entry in std::fs::read_dir(&directory.facts.guid_path)
        .map_err(|_| ProfileError::IdentityChanged)?
    {
        timely(until)?;
        if names.len() >= remaining { return Err(ProfileError::InvalidRequest); }
        let entry = entry.map_err(|_| ProfileError::IdentityChanged)?;
        let name = entry.file_name().into_string().map_err(|_| ProfileError::InvalidRequest)?;
        let ty = entry.file_type().map_err(|_| ProfileError::IdentityChanged)?;
        if !(ty.is_dir() || ty.is_file()) || name.is_empty() || matches!(name.as_str(), "." | "..")
            || name.contains(['\\', '/', ':', '\0']) || name.ends_with([' ', '.'])
            || name.chars().any(|c| c.is_control() || r#"<>"|?*"#.contains(c))
            || name.encode_utf16().count() > 255
        {
            return Err(ProfileError::InvalidRequest);
        }
        names.push((name, ty.is_dir()));
    }
    // Array.sort() without a comparator uses UTF-16 code units, including
    // surrogate pairs. The configured root array itself is never sorted.
    names.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
    Ok(names)
}

pub(super) fn content(file: &File, limit: usize, until: Instant) -> Result<Vec<u8>, ProfileError> {
    let len = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
    if len > limit as u64 { return Err(ProfileError::InvalidRequest); }
    let mut bytes = Zeroizing::new(vec![0; len as usize + 1]);
    let mut offset = 0;
    while offset < bytes.len() {
        timely(until)?;
        let n = file.seek_read(&mut bytes[offset..], offset as u64)
            .map_err(|_| ProfileError::IdentityChanged)?;
        if n == 0 { break; }
        offset += n;
    }
    if offset != len as usize { return Err(ProfileError::IdentityChanged); }
    bytes.truncate(offset);
    if bytes.contains(&0) { return Err(ProfileError::InvalidRequest); }
    Ok(std::mem::take(&mut *bytes))
}

fn fingerprint(files: &[(String, String)]) -> Result<String, ProfileError> {
    // Serialize a struct to guarantee the original path-then-text key order.
    #[derive(serde::Serialize)]
    struct Entry<'a> { path: &'a str, text: &'a str }
    let entries: Vec<_> = files.iter().map(|(path, text)| Entry { path, text }).collect();
    let bytes = serde_json::to_vec(&entries).map_err(|_| ProfileError::InvalidRequest)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

impl InstructionFiles {
    pub(in crate::ordinary_profile::native) fn read(
        roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace, until: Instant,
    ) -> Result<Self, ProfileError> {
        Self::read_scope(roots, workspace, Scope::Standalone, until)
    }

    pub(super) fn read_project(
        roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace,
        first: usize, git: bool, until: Instant,
    ) -> Result<Self, ProfileError> {
        Self::read_scope(roots, workspace, Scope::ProjectMcp { first, git }, until)
    }

    fn read_scope(
        roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace,
        scope: Scope, until: Instant,
    ) -> Result<Self, ProfileError> {
        timely(until)?;
        let mut chain = Vec::new();
        for dir in route(roots, workspace)? {
            let file = dir.file.try_clone().map_err(|_| ProfileError::IdentityChanged)?;
            chain.push((file, dir.facts.identity));
        }
        if let Scope::ProjectMcp { first, git } = scope {
            if first < roots.profile.chain.directories.len() || first >= chain.len()
                || chain.len() - first > 64 || !git && first != chain.len() - 1
            {
                return Err(ProfileError::InvalidRequest);
            }
        }
        let names = selected_names(&chain, scope, until)?;
        let mut this = Self {
            owner: roots.profile.clone(), chain, scope, names, folders: vec![],
            held: vec![], files: vec![], fingerprint: String::new(),
        };
        this.collect(until)?;
        this.fingerprint = fingerprint(&this.files)?;
        // ProjectScope rechecks the instructions and the source set together.
        if matches!(scope, Scope::Standalone) { this.current(roots, workspace, until)?; }
        Ok(this)
    }

    fn parent(&self, parent: Parent) -> &File {
        match parent {
            Parent::Project(i) => &self.chain[i].0,
            Parent::Folder(i) => &self.folders[i].directory.file,
        }
    }

    fn collect(&mut self, until: Instant) -> Result<(), ProfileError> {
        let mut remaining = MAX_TOTAL;
        let mut budget = MAX_ENTRIES - self.names.len();
        // Iterative depth-first traversal keeps the full 500-entry contract
        // without recursion on workspace-controlled directory depth.
        let mut pending: Vec<_> = self.names.iter().rev()
            .map(|(i, name, dir)| (*i, Parent::Project(*i), name.clone(), *dir, name.clone())).collect();
        while let Some((root, parent, name, is_dir, path)) = pending.pop() {
            timely(until)?;
            // Check reserved names relative to each declared directory,
            // before adding ../ for the public instruction path.
            let settings_file = same_path(&path, ".muse/settings.json");
            if (settings_file && is_dir) || [
                ".muse/hooks.json", ".muse/settings.local.json", ".muse/.mcp.json",
                ".claude/hooks.json", ".claude/settings.json", ".claude/settings.local.json",
                ".codex/config.toml", ".codex/hooks.json", ".codex/settings.json",
                ".agents/hooks.json", ".agents/settings.json",
            ].iter().any(|p| same_path(&path, p))
            {
                return Err(ProfileError::InvalidRequest);
            }
            let (handle, before) = open_child(
                self.parent(parent), &name, is_dir, matches!(parent, Parent::Folder(_)),
            )?;
            if is_dir {
                let directory = DirectoryLease::from_file(handle)?;
                // A workspace selected inside an ancestor's instruction
                // tree would also expose the project overlay as raw text.
                // Never walk another declared root as an instruction child.
                if matches!(parent, Parent::Project(_))
                    && self.chain[root + 1..].iter().any(|(_, id)| *id == directory.facts.identity)
                {
                    return Err(ProfileError::InvalidRequest);
                }
                let listing = children(&directory, budget, until)?;
                budget -= listing.len();
                let index = self.folders.len();
                for (child, nested) in listing.iter().rev() {
                    pending.push((root, Parent::Folder(index), child.clone(), *nested, format!("{path}/{child}")));
                }
                self.folders.push(Folder { parent, name, directory, stamp: before, listing });
            } else {
                if self.files.len() >= MAX_FILES { return Err(ProfileError::InvalidRequest); }
                let bytes = content(&handle, remaining.min(MAX_FILE), until)?;
                remaining -= bytes.len();
                if settings_file {
                    // Match the ordinary launcher's empty/default only filter
                    // and reject duplicate members before accepting an object.
                    let settings: Value = serde_json::from_slice(&bytes)
                        .map_err(|_| ProfileError::InvalidRequest)?;
                    if !default_settings(&settings)
                        || super::super::closed_code_composer::SavedCustomize::approved_servers(
                            Some(&bytes), None,
                        ).is_err()
                    {
                        return Err(ProfileError::InvalidRequest);
                    }
                }
                // Buffer.toString('utf8') keeps a BOM and replaces malformed
                // sequences. Keep all line endings and trailing whitespace.
                let relative = "../".repeat(self.chain.len() - 1 - root) + &path;
                self.files.push((relative, String::from_utf8_lossy(&bytes).into_owned()));
                self.held.push(PinnedInstruction {
                    parent, name, file: handle, stamp: before, digest: Sha256::digest(&bytes).into(),
                });
            }
        }
        Ok(())
    }

    pub(in crate::ordinary_profile::native) fn files(&self) -> &[(String, String)] {
        &self.files
    }

    pub(in crate::ordinary_profile::native) fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub(in crate::ordinary_profile::native) fn current(
        &self, roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace, until: Instant,
    ) -> Result<(), ProfileError> {
        timely(until)?;
        if !Arc::ptr_eq(&self.owner, &roots.profile) { return Err(ProfileError::IdentityChanged); }
        let actual = route(roots, workspace)?;
        if actual.len() != self.chain.len()
            || actual.iter().zip(&self.chain).any(|(dir, (_, id))| dir.facts.identity != *id)
            || selected_names(&self.chain, self.scope, until)? != self.names
        {
            return Err(ProfileError::IdentityChanged);
        }
        // Check the raw digest too. Two different byte strings can have
        // identical replacement characters after Buffer's UTF-8 decoding.
        for item in &self.held {
            timely(until)?;
            check_child(self.parent(item.parent), &item.name, false, &item.file, &item.stamp)?;
            let digest: [u8; 32] = Sha256::digest(content(&item.file, MAX_FILE, until)?).into();
            if digest != item.digest || stamp(&item.file)? != item.stamp {
                return Err(ProfileError::IdentityChanged);
            }
        }
        for folder in &self.folders {
            timely(until)?;
            folder.directory.revalidate()?;
            check_child(self.parent(folder.parent), &folder.name, true, &folder.directory.file, &folder.stamp)?;
            if stamp(&folder.directory.file)? != folder.stamp
                || children(&folder.directory, folder.listing.len(), until)? != folder.listing
            {
                return Err(ProfileError::IdentityChanged);
            }
        }
        timely(until)
    }
}
