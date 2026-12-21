//! Fixed-purpose disposable Code conversion/readback fixture. No profile picker,
//! installed profile, credentials, legacy workspace access or cutover operation.
use musebench_platform::storage::{
    local_migration_code::{
        prepare_detached_code, CodeAssetReceipt, CodeMigrationChoice, CodeProjectRootMapping,
    },
    StorageError,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
fn checked(root: &Path, relative: &str) -> Result<PathBuf, StorageError> {
    let path = root.join(relative);
    let mut at = root.to_owned();
    for p in Path::new(relative).components() {
        if !matches!(p, std::path::Component::Normal(_)) {
            return Err(StorageError("PATH_UNSAFE"));
        }
        at.push(p);
        if fs::symlink_metadata(&at)
            .map_err(|_| StorageError("IO"))?
            .file_type()
            .is_symlink()
        {
            return Err(StorageError("PATH_UNSAFE"));
        }
    }
    Ok(path)
}
fn read(file: &Path, max: u64) -> Result<Vec<u8>, StorageError> {
    let mut file = File::open(file).map_err(|_| StorageError("IO"))?;
    if !file.metadata().map_err(|_| StorageError("IO"))?.is_file()
        || file.metadata().map_err(|_| StorageError("IO"))?.len() > max
    {
        return Err(StorageError("UNSUPPORTED"));
    }
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| StorageError("IO"))?;
    if bytes.len() as u64 > max {
        return Err(StorageError("UNSUPPORTED"));
    }
    Ok(bytes)
}
fn create(root: &Path, relative: &str, bytes: &[u8]) -> Result<(), StorageError> {
    let target = root.join(relative);
    let parent = target.parent().ok_or(StorageError("PATH_UNSAFE"))?;
    fs::create_dir_all(parent).map_err(|_| StorageError("IO"))?;
    checked(
        root,
        parent
            .strip_prefix(root)
            .map_err(|_| StorageError("PATH_UNSAFE"))?
            .to_str()
            .ok_or(StorageError("PATH_UNSAFE"))?,
    )?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|_| StorageError("IO"))?;
    std::io::Write::write_all(&mut file, bytes).map_err(|_| StorageError("IO"))?;
    file.sync_all().map_err(|_| StorageError("IO"))
}
fn run() -> Result<(), StorageError> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 1 {
        return Err(StorageError("INVALID"));
    }
    let root = PathBuf::from(&args[0]);
    if !root.is_absolute() {
        return Err(StorageError("PATH_UNSAFE"));
    }
    let marker = read(&checked(&root, "code-migration-fixture.json")?, 1024)?;
    let marker: serde_json::Value =
        serde_json::from_slice(&marker).map_err(|_| StorageError("CORRUPT"))?;
    if marker
        != serde_json::json!({"purpose":"MuseBench disposable detached Code migration fixture","version":1})
    {
        return Err(StorageError("INVALID"));
    }
    let mappings: Vec<CodeProjectRootMapping> =
        serde_json::from_slice(&read(&checked(&root, "mappings.json")?, 65536)?)
            .map_err(|_| StorageError("INVALID"))?;
    let assets: Vec<CodeAssetReceipt> =
        serde_json::from_slice(&read(&checked(&root, "assets.json")?, 4 * 1024 * 1024)?)
            .map_err(|_| StorageError("INVALID"))?;
    let destination = checked(&root, "destination/source-data")?;
    for m in &mappings {
        let expected = root
            .join("destination/projects/musebench-native-workspaces")
            .join(format!(
                "recovered-{:x}",
                Sha256::digest(m.project_id.as_bytes())
            ));
        if Path::new(&m.destination_root) != expected
            || fs::canonicalize(&expected)
                .map_err(|_| StorageError("PATH_UNSAFE"))?
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .replace('\\', "/")
                .to_lowercase()
                != expected.to_string_lossy().replace('\\', "/").to_lowercase()
        {
            return Err(StorageError("PATH_UNSAFE"));
        }
    }
    let source = read(
        &checked(&root, "snapshot/musebench.sqlite")?,
        64 * 1024 * 1024,
    )?;
    let mut held_assets = BTreeMap::new();
    let candidate = prepare_detached_code(
        &source,
        CodeMigrationChoice::DetachedConversationsAndDrafts,
        &mappings,
        &assets,
        |a| {
            let bytes = read(
                &checked(&root, &format!("snapshot/{}", a.path))?,
                96 * 1024 * 1024,
            )?;
            held_assets.insert(a.path.clone(), bytes.clone());
            Ok(bytes)
        },
        Instant::now() + Duration::from_secs(30),
    )?;
    for asset in &candidate.receipt.required_assets {
        create(
            &destination,
            &asset.path,
            held_assets
                .get(&asset.path)
                .ok_or(StorageError("CORRUPT"))?,
        )?;
    }
    for file in &candidate.draft_files {
        let target = mappings
            .iter()
            .find(|m| m.project_id == file.project_id)
            .ok_or(StorageError("CONFLICT"))?;
        create(
            Path::new(&target.destination_root),
            &file.relative_path,
            file.bytes(),
        )?;
    }
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination.join("musebench.sqlite"))
        .map_err(|_| StorageError("IO"))?;
    candidate.write_candidate(&mut out)?;
    create(
        &root,
        "result.json",
        &serde_json::to_vec_pretty(&candidate.receipt).map_err(|_| StorageError("IO"))?,
    )?;
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("{}", error.0);
        std::process::exit(2);
    }
}
