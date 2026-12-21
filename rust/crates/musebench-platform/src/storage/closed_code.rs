//! Clone only the managed bytes of a closed, marked disposable Windows Code fixture.
use super::lease::{
    identity, io, open, reject_links, FixtureCapability, LeaseMode, ProfileLease, Result,
    StorageError,
};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};

fn hash_name(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn allowed(relative: &Path, directory: bool) -> bool {
    let names: Vec<_> = relative.iter().filter_map(|n| n.to_str()).collect();
    if names.len() != relative.components().count() {
        return false;
    }
    match names.as_slice() {
        ["source-objects" | "file-reviews" | "code-images"] => directory,
        ["code-images", project] => directory && hash_name(project),
        ["code-images", project, file] => {
            !directory
                && hash_name(project)
                && file.rsplit_once('.').is_some_and(|(stem, ext)| {
                    hash_name(stem) && matches!(ext, "png" | "jpg" | "webp")
                })
        }
        ["source-objects", object] => !directory && hash_name(object),
        ["musebench.sqlite"
        | "musebench.sqlite-wal"
        | "musebench.sqlite-shm"
        | "musebench.sqlite-journal"] => !directory,
        _ => false,
    }
}

fn walk(root: &Path, relative: &Path, entries: &mut BTreeMap<PathBuf, bool>) -> Result<()> {
    for entry in io(fs::read_dir(root.join(relative)))? {
        let entry = io(entry)?;
        let name = entry.file_name();
        if relative.as_os_str().is_empty()
            && matches!(
                name.to_str(),
                Some("migration-fixture.json" | ".storage-owner.lock" | "stages")
            )
        {
            continue;
        }
        let rel = relative.join(&name);
        reject_links(&entry.path())?;
        let dir = io(entry.file_type())?.is_dir();
        if !allowed(&rel, dir) {
            return Err(StorageError("UNSUPPORTED"));
        }
        if entries.len() >= 10000 {
            return Err(StorageError("INVALID"));
        }
        entries.insert(rel.clone(), dir);
        if dir {
            walk(root, &rel, entries)?;
        }
    }
    Ok(())
}

#[cfg(windows)]
pub fn clone_closed_code(source: &Path, destination: &Path) -> Result<serde_json::Value> {
    use std::os::windows::fs::OpenOptionsExt;
    let owner = ProfileLease::acquire_existing_read(FixtureCapability::open(source)?)?;
    let target = FixtureCapability::open(destination)?;
    let root = &owner.fixture.root;
    if target.root.starts_with(root)
        || root.starts_with(&target.root)
        || io(fs::read_dir(&target.root))?.count() != 1
    {
        return Err(StorageError("INVALID"));
    }
    let target = ProfileLease::acquire(target, LeaseMode::Snapshot)?;
    let mut entries = BTreeMap::new();
    walk(root, Path::new(""), &mut entries)?;
    if entries.get(Path::new("musebench.sqlite")) != Some(&false) {
        return Err(StorageError("INVALID"));
    }
    let mut held = Vec::new();
    let mut bytes = 0u64;
    // Retain all file and directory identities together before copying the first byte.
    for (name, dir) in &entries {
        let path = root.join(name);
        let checked = open(&path, *dir, false)?;
        let handle = if *dir {
            checked
        } else {
            let frozen = OpenOptions::new()
                .read(true)
                .share_mode(1)
                .custom_flags(0x00200000)
                .open(&path)
                .map_err(|_| StorageError("BUSY"))?;
            if identity(&frozen)? != identity(&checked)? {
                return Err(StorageError("CONFLICT"));
            }
            bytes = bytes
                .checked_add(io(frozen.metadata())?.len())
                .ok_or(StorageError("INVALID"))?;
            if bytes > 16 * 1024 * 1024 * 1024 {
                return Err(StorageError("INVALID"));
            }
            frozen
        };
        held.push((name, *dir, handle));
    }
    let mut directories = Vec::<File>::new();
    let mut copied = 0u64;
    for (name, dir, handle) in &mut held {
        let path = target.fixture.root.join(name);
        if *dir {
            io(fs::create_dir(&path))?;
            directories.push(open(&path, true, false)?);
        } else {
            let mut out = io(OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(1)
                .open(&path))?;
            copied += io(std::io::copy(handle, &mut out))?;
            io(out.sync_all())?;
        }
    }
    let mut after = BTreeMap::new();
    walk(root, Path::new(""), &mut after)?;
    if copied != bytes || after != entries {
        return Err(StorageError("CONFLICT"));
    }
    for (name, dir, handle) in &held {
        if identity(handle)? != identity(&open(&root.join(name), *dir, false)?)? {
            return Err(StorageError("CONFLICT"));
        }
    }
    owner.verify()?;
    target.verify()?;
    Ok(
        serde_json::json!({"scope":"closed-disposable-code-v1","files":held.iter().filter(|(_,dir,_)| !dir).count(),"bytes":bytes}),
    )
}

#[cfg(not(windows))]
pub fn clone_closed_code(_: &Path, _: &Path) -> Result<serde_json::Value> {
    Err(StorageError("UNSUPPORTED"))
}
