use super::*;
use super::portable_sites_export::{write_new, write_path};
use crate::storage::{FixtureCapability, LeaseMode, ProfileLease, ProfileSnapshotHost};
use crate::windows_services::CodeExportFolder;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Instant;

mod database { include!("portable_code_export_db.rs"); }
mod managed { include!("portable_code_export_assets.rs"); }

const CONTROLLER_LIMIT: usize = 32 * 1024 * 1024;
const ASSET_LIMIT: usize = 96 * 1024 * 1024;
const TOTAL_LIMIT: u64 = (CONTROLLER_LIMIT + ASSET_LIMIT) as u64;

fn asset_store(path: &str) -> Result<&'static str, ProfileError> {
    if let Some(id) = path.strip_prefix("source-objects/") {
        if id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Ok("source-objects");
        }
    } else if let Some(path) = path.strip_prefix("code-images/") {
        if let Some((scope, name)) = path.split_once('/') {
            let hash = |id: &str| id.len() == 64 &&
                id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
            if let Some((id, ext)) = name.rsplit_once('.') {
                if hash(scope) && hash(id) && matches!(ext, "png" | "jpg" | "webp") {
                    return Ok("code-images");
                }
            }
        }
    }
    Err(ProfileError::InvalidRequest)
}

/// Capture the application-owned Code library in the same detached format
/// that the native migration chooser reviews. External roots are metadata only.
/// No database from the running profile or unmanaged workspace is copied.
pub fn export_portable_code(
    profile: Arc<OrdinaryProfile>,
    folder: &CodeExportFolder,
    current: impl Fn() -> bool,
    deadline: Instant,
) -> Result<String, ProfileError> {
    let check = || {
        if !current() || Instant::now() >= deadline {
            Err(ProfileError::InvalidRequest)
        } else {
            Ok(())
        }
    };
    check()?;
    let roots = OrdinarySourceRoots::prepare(profile)?;
    let db = database::capture(&roots, deadline)?;
    if db.bytes.len() < 100 || db.bytes.len() > CONTROLLER_LIMIT
        || !matches!(&db.bytes[18..20], [1, 1] | [2, 2])
        || db.references.len() >= 10_000 || db.external_roots.is_empty()
    {
        return Err(ProfileError::InvalidRequest);
    }
    check()?;
    let managed = managed::capture(&roots, &db, deadline)?;
    if managed.files.len() != db.references.len()
        || managed.files.keys().ne(db.references.keys())
        || managed.files.values().map(Vec::len).sum::<usize>() > ASSET_LIMIT
    {
        return Err(ProfileError::InvalidRequest);
    }
    for (path, bytes) in &managed.files {
        let store = asset_store(path)?;
        let digest = format!("{:x}", Sha256::digest(bytes));
        if store == "source-objects" && path.strip_prefix("source-objects/") != Some(digest.as_str())
        {
            return Err(ProfileError::InvalidRequest);
        }
        if db.references.get(path).and_then(|size| *size)
            .is_some_and(|size| size != bytes.len() as u64)
        {
            return Err(ProfileError::InvalidRequest);
        }
    }
    let (parent, path) = folder.checked_parent().map_err(|_| ProfileError::InvalidRequest)?;
    let pinned = pin_existing(path)?;
    if pinned.directories.iter().any(|p|
        p.facts.identity == roots.profile.chain.last().facts.identity)
    {
        return Err(ProfileError::InvalidRequest);
    }
    check()?;
    db.revalidate()?;
    managed.revalidate()?;
    roots.revalidate()?;

    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|_| ProfileError::EntropyUnavailable)?;
    let name = format!("MuseBench-Code-{:032x}", u128::from_be_bytes(random));
    let output = open_render_directory(parent, &name, true)?;
    // The private sanitized image is written in rollback journal mode.
    // The profile's source DB has its own retained read lease.
    let mut image = db.bytes.clone();
    image[18..20].copy_from_slice(&[1, 1]);
    write_path(&output, "musebench.sqlite", &image)?;
    for (relative, bytes) in &managed.files {
        check()?;
        write_path(&output, relative, bytes)?;
    }
    let root_path = path.join(&name);
    write_new(&output, "migration-fixture.json",
        br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#)?;
    let owner = Arc::new(ProfileLease::acquire(
        FixtureCapability::open(&root_path).map_err(|_| ProfileError::CreationFailed)?,
        LeaseMode::Snapshot,
    ).map_err(|_| ProfileError::CreationFailed)?);
    let mut host = ProfileSnapshotHost::new(owner).map_err(|_| ProfileError::CreationFailed)?;
    host.create_stage(TOTAL_LIMIT).map_err(|_| ProfileError::CreationFailed)?;
    let capture = host.capture().map_err(|_| ProfileError::CreationFailed)?;
    if !capture.issues.is_empty() || capture.dbs.len() != 1
        || capture.files.len() != managed.files.len() + 1
    {
        return Err(ProfileError::CreationFailed);
    }
    let mut assets = Vec::with_capacity(capture.files.len());
    let mut objects = 0;
    let mut images = 0;
    for file in &capture.files {
        let (store, kind) = if file.path == "musebench.sqlite" {
            ("controller", "sqlite")
        } else {
            let store = asset_store(&file.path)?;
            let expected = managed.files.get(&file.path).ok_or(ProfileError::CreationFailed)?;
            if file.bytes != expected.len() as u64
                || file.sha256 != format!("{:x}", Sha256::digest(expected))
            {
                return Err(ProfileError::IdentityChanged);
            }
            if store == "source-objects" { objects += 1; } else { images += 1; }
            (store, "files")
        };
        let mut asset = serde_json::to_value(file).map_err(|_| ProfileError::CreationFailed)?;
        asset["storeId"] = store.into();
        asset["kind"] = kind.into();
        asset["disposition"] = "snapshot".into();
        assets.push(asset);
    }
    let stage_id = Path::new(&capture.stage_directory)
        .file_name().and_then(|s| s.to_str()).ok_or(ProfileError::CreationFailed)?.to_owned();
    let snapshot = json!({
        "schemaVersion": 1, "transactionId": stage_id,
        "scope": "portable-code-fixture-v1",
        "registryFingerprint": crate::storage::sites_launch_settings::registry_fingerprint(false),
        "sourceGeneration": capture.source_generation, "stageDirectory": capture.stage_directory,
        "dbs": capture.dbs, "assets": assets, "issues": [],
        "references": {
            "workRevisions": 0, "workAssets": 0, "siteBundles": 0,
            "sourceObjects": objects, "codeImages": images, "externalRoots": db.external_roots,
        },
    });
    check()?;
    db.revalidate()?;
    managed.revalidate()?;
    roots.revalidate()?;
    folder.checked_parent().map_err(|_| ProfileError::IdentityChanged)?;
    host.complete(&snapshot.to_string()).map_err(|_| ProfileError::CreationFailed)?;
    drop(host);
    let review = crate::storage::review_local_migration_source(&root_path.join("stages").join(&stage_id))
        .map_err(|_| ProfileError::IdentityChanged)?;
    if !review.choices().iter().any(|choice| choice.id == "code-detached") {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(format!("{name}\\stages\\{stage_id}"))
}
