// Capture only assets named by the sanitized, reviewed Code controller.
// Names are content-addressed and every open is relative to the retained
// profile data directory. External project roots are never traversed.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File, os::windows::fs::FileExt, time::Instant};

const ASSET_BYTES: u64 = 96 * 1024 * 1024;
// The portable store also contains the one controller database.
const ASSET_COUNT: usize = 9_999;
const IMAGE_BYTES: u64 = 8 * 1024 * 1024;

struct AssetPath<'a> {
    directory: String,
    leaf: &'a str,
    digest: &'a str,
    mime: Option<&'static str>,
}

fn hash_name(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn asset_path(relative: &str) -> std::result::Result<AssetPath<'_>, ProfileError> {
    if relative.len() > 160 { return Err(ProfileError::InvalidRequest); }
    let parts: Vec<_> = relative.split('/').collect();
    match parts.as_slice() {
        ["source-objects", digest] if hash_name(digest) =>
            Ok(AssetPath {directory:"source-objects".into(), leaf:digest, digest, mime:None}),
        ["code-images", bucket, leaf] if hash_name(bucket) => {
            let (digest, extension) = leaf.rsplit_once('.').ok_or(ProfileError::InvalidRequest)?;
            if !hash_name(digest) { return Err(ProfileError::InvalidRequest); }
            let mime = match extension {
                "png" => "image/png", "jpg" => "image/jpeg", "webp" => "image/webp",
                _ => return Err(ProfileError::InvalidRequest),
            };
            Ok(AssetPath { directory:format!("code-images/{bucket}"), leaf, digest, mime:Some(mime) })
        }
        _ => Err(ProfileError::InvalidRequest),
    }
}

struct AssetPin {
    file: File,
    identity: Identity,
    bytes: u64,
}

pub(super) struct CodeAssets {
    pub(super) files: BTreeMap<String, Vec<u8>>,
    roots: OrdinarySourceRoots,
    directories: BTreeMap<String, DirectoryLease>,
    pins: BTreeMap<String, AssetPin>,
}

fn parent<'a>(
    roots: &'a OrdinarySourceRoots, directories: &'a BTreeMap<String, DirectoryLease>, path: &str,
) -> std::result::Result<&'a DirectoryLease, ProfileError> {
    match path.rsplit_once('/') {
        Some((base, _)) => directories.get(base).ok_or(ProfileError::IdentityChanged),
        None => Ok(&roots.handles.directories[0]),
    }
}

fn hold_directory(
    roots: &OrdinarySourceRoots, directories: &mut BTreeMap<String, DirectoryLease>, path: &str,
) -> std::result::Result<(), ProfileError> {
    if directories.contains_key(path) { return Ok(()); }
    let holder = parent(roots, directories, path)?;
    let leaf = path.rsplit('/').next().ok_or(ProfileError::InvalidRequest)?;
    let dir = DirectoryLease::from_file(open_relative(&holder.file, leaf, false, false)?)?;
    check_parent(&holder.facts, &dir.facts)?;
    directories.insert(path.into(), dir);
    Ok(())
}

fn read_asset(
    file: &File, size: u64, expected: &str, deadline: Instant,
) -> std::result::Result<Vec<u8>, ProfileError> {
    let size = usize::try_from(size).map_err(|_| ProfileError::InvalidRequest)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| ProfileError::InvalidRequest)?;
    bytes.resize(size, 0);
    let mut digest = Sha256::new();
    let mut offset = 0;
    while offset < size {
        if Instant::now() >= deadline { return Err(ProfileError::InvalidRequest); }
        let limit = size.min(offset + 64 * 1024);
        let n = file.seek_read(&mut bytes[offset..limit], offset as u64)
            .map_err(|_| ProfileError::IdentityChanged)?;
        if n == 0 { return Err(ProfileError::IdentityChanged); }
        digest.update(&bytes[offset..offset+n]);
        offset += n;
    }
    if format!("{:x}", digest.finalize()) != expected
        || file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != size as u64
    {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(bytes)
}

pub(super) fn capture(
    roots: &OrdinarySourceRoots, db: &super::database::CodeDatabase, deadline: Instant,
) -> std::result::Result<CodeAssets, ProfileError> {
    if roots.work_controller.is_some() || db.references.len() > ASSET_COUNT {
        return Err(ProfileError::InvalidRequest);
    }
    roots.revalidate()?;
    let mut result = CodeAssets {
        roots: roots.clone(), files:BTreeMap::new(), directories:BTreeMap::new(),
        pins:BTreeMap::new(),
    };
    let mut total = 0u64;
    for (relative, expected_size) in &db.references {
        if Instant::now() >= deadline { return Err(ProfileError::InvalidRequest); }
        let spec = asset_path(relative)?;
        let top = if spec.mime.is_some() { "code-images" } else { "source-objects" };
        hold_directory(roots, &mut result.directories, top)?;
        hold_directory(roots, &mut result.directories, &spec.directory)?;
        let directory = result.directories.get(&spec.directory).ok_or(ProfileError::IdentityChanged)?;
        // Read sharing only denies a live writer and replacement while the
        // reviewed capture is held. check_regular also rejects hard links.
        let file = nt_open_shared(Some(&directory.file), spec.leaf, false, true, Some(1))?;
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        let size = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
        if expected_size.is_some_and(|expected| expected != size)
            || spec.mime.is_some() && !(1..=IMAGE_BYTES).contains(&size)
        { return Err(ProfileError::IdentityChanged); }
        total = total.checked_add(size).ok_or(ProfileError::InvalidRequest)?;
        if total > ASSET_BYTES { return Err(ProfileError::InvalidRequest); }
        let bytes = read_asset(&file, size, spec.digest, deadline)?;
        if let Some(mime) = spec.mime {
            // Reject malformed or oversized raster content without changing
            // the exact encoded bytes placed in the portable archive.
            crate::image_media::decode_raster(&bytes, mime).ok_or(ProfileError::InvalidRequest)?;
        } else {
            std::str::from_utf8(&bytes).map_err(|_| ProfileError::InvalidRequest)?;
        }
        if Instant::now() >= deadline { return Err(ProfileError::InvalidRequest); }
        result.files.insert(relative.clone(), bytes);
        result.pins.insert(relative.clone(), AssetPin {file, identity, bytes:size});
    }
    result.revalidate()?;
    if Instant::now() >= deadline { return Err(ProfileError::InvalidRequest); }
    Ok(result)
}

impl CodeAssets {
    pub(super) fn revalidate(&self) -> std::result::Result<(), ProfileError> {
        self.roots.revalidate()?;
        for (path, directory) in &self.directories {
            directory.revalidate()?;
            let holder = parent(&self.roots, &self.directories, path)?;
            check_parent(&holder.facts, &directory.facts)?;
            let leaf = path.rsplit('/').next().ok_or(ProfileError::InvalidRequest)?;
            let named = DirectoryLease::from_file(open_relative(&holder.file, leaf, false, false)?)?;
            if named.facts.identity != directory.facts.identity {
                return Err(ProfileError::IdentityChanged);
            }
        }
        for (path, pin) in &self.pins {
            let spec = asset_path(path)?;
            let directory = self.directories.get(&spec.directory).ok_or(ProfileError::IdentityChanged)?;
            check_regular(&pin.file, pin.identity)?;
            let named = nt_open_shared(Some(&directory.file), spec.leaf, false, true, Some(1))?;
            check_regular(&named, pin.identity)?;
            if pin.file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != pin.bytes
                || named.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != pin.bytes
            {
                return Err(ProfileError::IdentityChanged);
            }
        }
        self.roots.revalidate()
    }
}
