use super::*;
use crate::storage::{FixtureCapability, LeaseMode, ProfileLease, ProfileSnapshotHost};
use crate::windows_services::SitesExportFolder;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    time::Instant,
};

const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_TOTAL: u64 = 64 * 1024 * 1024;
struct ExportFile {
    source: File,
    bytes: Vec<u8>,
    id: Identity,
}
fn read_source(file: File, max: u64, allow_empty: bool) -> Result<ExportFile, ProfileError> {
    let id = file_identity(&file)?;
    check_regular(&file, id)?;
    let size = file
        .metadata()
        .map_err(|_| ProfileError::IdentityChanged)?
        .len();
    if (size == 0 && !allow_empty) || size > max {
        return Err(ProfileError::InvalidRequest);
    }
    let mut bytes = Vec::with_capacity(size as usize);
    (&file)
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ProfileError::IdentityChanged)?;
    if bytes.len() as u64 != size {
        return Err(ProfileError::IdentityChanged);
    }
    check_regular(&file, id)?;
    Ok(ExportFile {
        source: file,
        bytes,
        id,
    })
}
fn child(parent: &DirectoryLease, name: &str) -> Result<DirectoryLease, ProfileError> {
    parent.revalidate()?;
    let dir = DirectoryLease::from_file(open_render_directory(&parent.file, name, false)?)?;
    check_parent(&parent.facts, &dir.facts)?;
    Ok(dir)
}
fn source_file(parent: &DirectoryLease, name: &str) -> Result<ExportFile, ProfileError> {
    parent.revalidate()?;
    read_source(
        nt_open_shared(Some(&parent.file), name, false, true, Some(1))?,
        if name.len() == 106 && name.ends_with(".json") && name.as_bytes()[36] == b'-' {
            38 * 1024 * 1024
        } else {
            MAX_FILE
        },
        name == "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    )
}
fn hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn text(v: &Value) -> Result<&str, ProfileError> {
    v.as_str().ok_or(ProfileError::InvalidRequest)
}
fn value(content: &[u8]) -> Result<Value, ProfileError> {
    serde_json::from_slice(content).map_err(|_| ProfileError::InvalidRequest)
}
fn check_budget(files: &BTreeMap<String, ExportFile>) -> Result<(), ProfileError> {
    if files.values().map(|f| f.bytes.len() as u64).sum::<u64>() > MAX_TOTAL {
        return Err(ProfileError::InvalidRequest);
    }
    Ok(())
}
// The original pager owns only ephemeral comparison spools at this path. Its
// durable review tokens and captured descriptors are stored in run_changes and
// the referenced source-object collection, independently of these directories.
fn comparison_cache_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("comparison-") else {
        return false;
    };
    let Some((pid, id)) = rest.split_once('-') else {
        return false;
    };
    !pid.is_empty()
        && pid.len() <= 10
        && !pid.starts_with('0')
        && pid.bytes().all(|byte| byte.is_ascii_digit())
        && work_item_uuid(id)
}
fn qualify_comparison_cache(
    reviews: &DirectoryLease,
    held: &mut Vec<DirectoryLease>,
    deadline: Instant,
) -> Result<(), ProfileError> {
    reviews.revalidate()?;
    for (count, entry) in std::fs::read_dir(&reviews.facts.guid_path)
        .map_err(|_| ProfileError::IdentityChanged)?
        .enumerate()
    {
        if count >= 10_000 || Instant::now() >= deadline {
            return Err(ProfileError::InvalidRequest);
        }
        let entry = entry.map_err(|_| ProfileError::IdentityChanged)?;
        let leaf = entry.file_name().into_string().map_err(|_| ProfileError::InvalidRequest)?;
        if !comparison_cache_name(&leaf) {
            return Err(ProfileError::InvalidRequest);
        }
        // Relative no-reparse opens reject directory-shaped links and files.
        // Keep the original directory pinned without copying any cache bytes.
        let comparison = child(reviews, &leaf)?;
        let mut names = BTreeSet::new();
        for entry in std::fs::read_dir(&comparison.facts.guid_path)
            .map_err(|_| ProfileError::IdentityChanged)?
        {
            if Instant::now() >= deadline || names.len() >= 4 {
                return Err(ProfileError::InvalidRequest);
            }
            let entry = entry.map_err(|_| ProfileError::IdentityChanged)?;
            let name = entry.file_name().into_string().map_err(|_| ProfileError::InvalidRequest)?;
            if !matches!(name.as_str(), "before" | "after" | "rows" | "empty-config")
                || !names.insert(name.clone())
            {
                return Err(ProfileError::InvalidRequest);
            }
            // Known spools can be incomplete following a terminated worker. Only
            // their regular-file identity is relevant; no contents are opened
            // into the export, and stale process IDs are never re-established.
            let file = nt_open_shared(Some(&comparison.file), &name, false, true, Some(1))?;
            check_regular(&file, file_identity(&file)?)?;
        }
        comparison.revalidate()?;
        held.push(comparison);
    }
    reviews.revalidate()
}
fn copy_directory_files(
    parent: &DirectoryLease,
    prefix: &str,
    files: &mut BTreeMap<String, ExportFile>,
    held: &mut Vec<DirectoryLease>,
    expected: &BTreeMap<String, Option<u64>>,
    deadline: Instant,
) -> Result<(), ProfileError> {
    // Each key is an exact source-object name or a project-owned screenshot
    // path. Opening only referenced names avoids adopting unrelated files.
    let mut directories = BTreeMap::<String, DirectoryLease>::new();
    for (relative, size) in expected {
        if Instant::now() >= deadline || files.len() >= 10000 {
            return Err(ProfileError::InvalidRequest);
        }
        let (directory, name) = if let Some((project, name)) = relative.split_once('/') {
            if !hash(project)
                || !name
                    .rsplit_once('.')
                    .is_some_and(|(id, ext)| hash(id) && matches!(ext, "png" | "jpg" | "webp"))
                || size.is_none()
            {
                return Err(ProfileError::InvalidRequest);
            }
            if !directories.contains_key(project) {
                directories.insert(project.to_owned(), child(parent, project)?);
            }
            (
                directories
                    .get(project)
                    .ok_or(ProfileError::IdentityChanged)?,
                name,
            )
        } else {
            if !hash(relative) || size.is_some() {
                return Err(ProfileError::InvalidRequest);
            }
            (parent, relative.as_str())
        };
        let file = source_file(directory, name)?;
        let expected_hash = name.split('.').next().ok_or(ProfileError::InvalidRequest)?;
        if format!("{:x}", Sha256::digest(&file.bytes)) != expected_hash
            || size.is_some_and(|bytes| file.bytes.len() as u64 != bytes)
        {
            return Err(ProfileError::IdentityChanged);
        }
        if files.insert(format!("{prefix}/{relative}"), file).is_some() {
            return Err(ProfileError::IdentityChanged);
        }
        check_budget(files)?;
    }
    held.extend(directories.into_values());
    parent.revalidate()
}
pub(super) fn write_new(parent: &File, name: &str, bytes: &[u8]) -> Result<(), ProfileError> {
    write_new_with(parent, name, bytes, |file, bytes| file.write_all(bytes).and_then(|_| file.sync_all()))
}
fn write_new_with(parent: &File, name: &str, bytes: &[u8],
    write: impl FnOnce(&mut File, &[u8]) -> std::io::Result<()>) -> Result<(), ProfileError> {
    if name.is_empty() || name.encode_utf16().count() > 255
        || name.contains(['\\','/',':','\0']) || matches!(name, "." | "..") {
        return Err(ProfileError::InvalidRequest);
    }
    // Retain delete access on the exclusive new-file handle, so a failed
    // write can only retire the exact entry created by this export.
    let mut file = nt_open_shared_inner(Some(parent), name, true, true, Some(1), true)?;
    if write(&mut file, bytes).is_err() {
        return Err(if mark_delete_on_close(&file).is_ok() {
            ProfileError::CreationFailed
        } else {
            ProfileError::CleanupUnknownAfterCreationFailed
        });
    }
    Ok(())
}

#[cfg(test)]
mod export_write_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn failed_export_write_retires_only_the_new_partial_file() {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).unwrap();
        let path = std::env::temp_dir().join(format!("muse-sites-export-{:032x}", u128::from_be_bytes(nonce)));
        std::fs::create_dir(&path).unwrap();
        let held = pin_existing(&path).unwrap();
        let parent = &held.last().file;
        write_new(parent, "kept", b"original").unwrap();
        let failed = write_new_with(parent, "partial", b"replacement", |file, bytes| {
            file.write_all(&bytes[..3])?;
            Err(std::io::Error::new(std::io::ErrorKind::Other, "injected write failure"))
        });
        assert!(matches!(failed, Err(ProfileError::CreationFailed)));
        assert!(!path.join("partial").exists());
        assert_eq!(std::fs::read(path.join("kept")).unwrap(), b"original");
        assert!(write_new(parent, "kept", b"overwrite").is_err());
        drop(held);
        std::fs::remove_file(path.join("kept")).unwrap();
        std::fs::remove_dir(path).unwrap();
    }
}
pub(super) fn write_path(parent: &File, path: &str, bytes: &[u8]) -> Result<(), ProfileError> {
    let mut dir = parent
        .try_clone()
        .map_err(|_| ProfileError::CreationFailed)?;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return write_new(&dir, part, bytes);
        }
        dir = match open_render_directory(&dir, part, false) {
            Ok(dir) => dir,
            Err(ProfileError::MissingEntry) => open_render_directory(&dir, part, true)?,
            Err(err) => return Err(err),
        };
    }
    Err(ProfileError::InvalidRequest)
}
fn check_no_sidecars(parent: &DirectoryLease) -> Result<(), ProfileError> {
    for name in [
        "musebench.sqlite-wal",
        "musebench.sqlite-shm",
        "musebench.sqlite-journal",
    ] {
        match open_relative(&parent.file, name, false, true) {
            Err(ProfileError::MissingEntry) => (),
            _ => return Err(ProfileError::IdentityChanged),
        }
    }
    Ok(())
}
fn collect_refs(
    value: &Value,
    project: Option<&str>,
    objects: &mut BTreeSet<String>,
    images: &mut BTreeMap<String, u64>,
    depth: usize,
) -> Result<(), ProfileError> {
    if depth > 64 || objects.len() + images.len() > 10000 {
        return Err(ProfileError::InvalidRequest);
    }
    if let Some(map) = value.as_object() {
        if let Some(object) = map.get("object") {
            let object = text(object)?;
            if !hash(object) || value["hash"] != object || value["binary"] != false {
                return Err(ProfileError::InvalidRequest);
            }
            objects.insert(object.to_owned());
        }
        if let Some(refs) = map.get("images").and_then(Value::as_array) {
            if refs.len() > 4 {
                return Err(ProfileError::InvalidRequest);
            }
            let mut seen = BTreeSet::new();
            for image in refs {
                let project = project.ok_or(ProfileError::InvalidRequest)?;
                if !seen.insert(text(&image["id"])?) {
                    return Err(ProfileError::InvalidRequest);
                }
                collect_image_ref(image, project, images)?;
                if let Some(annotation) = image.get("annotation") {
                    let source = &annotation["source"];
                    if source.get("annotation").is_some() {
                        return Err(ProfileError::InvalidRequest);
                    }
                    collect_image_ref(source, project, images)?;
                }
            }
        }
        for child in map.values() {
            collect_refs(child, project, objects, images, depth + 1)?;
        }
    } else if let Some(rows) = value.as_array() {
        for child in rows {
            collect_refs(child, project, objects, images, depth + 1)?;
        }
    }
    Ok(())
}
fn collect_image_ref(
    value: &Value,
    project: &str,
    images: &mut BTreeMap<String, u64>,
) -> Result<(), ProfileError> {
    let id = text(&value["id"])?;
    let name = text(&value["name"])?;
    let extension = match value["mime"].as_str() {
        Some("image/png") => "png",
        Some("image/jpeg") => "jpg",
        Some("image/webp") => "webp",
        _ => return Err(ProfileError::InvalidRequest),
    };
    let size = value["bytes"]
        .as_u64()
        .filter(|size| (1..=8 * 1024 * 1024).contains(size))
        .ok_or(ProfileError::InvalidRequest)?;
    if !hash(id) || name.is_empty() || name.encode_utf16().count() > 160 {
        return Err(ProfileError::InvalidRequest);
    }
    let path = format!("{:x}/{id}.{extension}", Sha256::digest(project));
    if images
        .insert(path, size)
        .is_some_and(|previous| previous != size)
    {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(())
}
fn closed_image(
    file: &ExportFile,
    manifest: &generation_history::SitesGenerationManifest,
    deadline: Instant,
) -> Result<
    (
        Vec<String>,
        BTreeMap<String, Option<u64>>,
        BTreeMap<String, Option<u64>>,
    ),
    ProfileError,
> {
    let dos = normalized_path(&file.source, 0)?;
    let mut uri = url::Url::from_file_path(dos.strip_prefix(r"\\?\").unwrap_or(&dos))
        .map_err(|_| ProfileError::IdentityChanged)?;
    uri.set_query(Some("mode=ro&immutable=1"));
    let mut db = rusqlite::Connection::open_with_flags(
        uri.as_str(),
        rusqlite::OpenFlags::SQLITE_OPEN_URI
            | rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| ProfileError::IdentityChanged)?;
    db.progress_handler(1000, Some(move || Instant::now() >= deadline))
        .map_err(|_| ProfileError::InvalidRequest)?;
    db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;BEGIN")
        .map_err(|_| ProfileError::InvalidRequest)?;
    let (projects, tasks): (i64, i64) = db
        .query_row(
            "SELECT (SELECT count(*) FROM projects),(SELECT count(*) FROM tasks)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| ProfileError::InvalidRequest)?;
    if projects != manifest.records.len() as i64 || tasks != projects {
        return Err(ProfileError::IdentityChanged);
    }
    let active:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM execution_receipts WHERE json_extract(json,'$.phase') IS NOT 'settled') OR EXISTS(SELECT 1 FROM tasks,json_each(tasks.json,'$.runs') r WHERE json_extract(r.value,'$.status') IN ('queued','working','waiting'))",[],|r|r.get(0)).map_err(|_|ProfileError::InvalidRequest)?;
    if active {
        return Err(ProfileError::InvalidRequest);
    }
    let mut roots = Vec::new();
    for record in &manifest.records {
        let project_path:String=db.query_row("SELECT json_extract(p.json,'$.root') FROM projects p JOIN tasks t ON json_extract(t.json,'$.projectId')=p.id WHERE p.id=?1 AND t.id=?2",rusqlite::params![record.project_id,record.task_id],|r|r.get(0)).map_err(|_|ProfileError::IdentityChanged)?;
        roots.push(project_path);
    }
    let mut objects = BTreeSet::new();
    let mut images = BTreeMap::new();
    let task_projects = manifest
        .records
        .iter()
        .map(|record| (record.task_id.as_str(), record.project_id.as_str()))
        .collect::<BTreeMap<_, _>>();
    let projects = manifest
        .records
        .iter()
        .map(|record| record.project_id.as_str())
        .collect::<BTreeSet<_>>();
    let task_owner = |id: &str| {
        task_projects
            .get(id)
            .copied()
            .ok_or(ProfileError::InvalidRequest)
    };
    let key_owner = |key: &str| {
        let (project, task) = key.split_once(':').ok_or(ProfileError::InvalidRequest)?;
        if !projects.contains(project) || (task != "new" && task_owner(task)? != project) {
            return Err(ProfileError::InvalidRequest);
        }
        Ok(projects
            .get(project)
            .copied()
            .ok_or(ProfileError::InvalidRequest)?)
    };
    for (table, column, owner_column) in [
        ("app", "json", "NULL"),
        ("projects", "json", "id"),
        ("tasks", "json", "id"),
        ("baselines", "json", "task_id"),
        ("checkpoints", "json", "task_id"),
        ("restore_operations", "json", "task_id"),
        ("run_changes", "json", "task_id"),
        ("code_drafts", "json", "draft_key"),
        ("saved_prompts", "json", "owner_key"),
        ("chat_history", "metadata", "task_id"),
    ] {
        let exists: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?)",
                [table],
                |r| r.get(0),
            )
            .map_err(|_| ProfileError::InvalidRequest)?;
        if !exists {
            continue;
        }
        let mut stmt = db
            .prepare(&format!(
                "SELECT {column},{owner_column} FROM {table} LIMIT 100001"
            ))
            .map_err(|_| ProfileError::InvalidRequest)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(|_| ProfileError::InvalidRequest)?;
        for (count, row) in rows.enumerate() {
            if count >= 100000 || Instant::now() >= deadline {
                return Err(ProfileError::InvalidRequest);
            }
            let (raw, owner) = row.map_err(|_| ProfileError::InvalidRequest)?;
            if raw.len() as u64 > MAX_FILE {
                return Err(ProfileError::InvalidRequest);
            }
            let mut document = value(raw.as_bytes())?;
            if table == "app" {
                // The app mirrors the selected task and drafts. Its other
                // fields have no implicit project owner.
                let app = document
                    .as_object_mut()
                    .ok_or(ProfileError::InvalidRequest)?;
                if let Some(drafts) = app.remove("drafts") {
                    for (key, draft) in drafts.as_object().ok_or(ProfileError::InvalidRequest)? {
                        collect_refs(draft, Some(key_owner(key)?), &mut objects, &mut images, 0)?;
                    }
                }
                if let Some(tasks) = app.remove("tasks") {
                    for task in tasks.as_array().ok_or(ProfileError::InvalidRequest)? {
                        collect_refs(
                            task,
                            Some(task_owner(text(&task["id"])?)?),
                            &mut objects,
                            &mut images,
                            0,
                        )?;
                    }
                }
                if let Some(task) = app.remove("task").filter(|task| !task.is_null()) {
                    collect_refs(
                        &task,
                        Some(task_owner(text(&task["id"])?)?),
                        &mut objects,
                        &mut images,
                        0,
                    )?;
                }
                collect_refs(&document, None, &mut objects, &mut images, 0)?;
            } else {
                let owner = owner.as_deref().ok_or(ProfileError::InvalidRequest)?;
                let project = match table {
                    "projects" => projects
                        .get(owner)
                        .copied()
                        .ok_or(ProfileError::InvalidRequest)?,
                    "code_drafts" | "saved_prompts" => key_owner(owner)?,
                    _ => task_owner(owner)?,
                };
                if document["projectId"]
                    .as_str()
                    .is_some_and(|id| id != project)
                {
                    return Err(ProfileError::IdentityChanged);
                }
                collect_refs(&document, Some(project), &mut objects, &mut images, 0)?;
            }
        }
    }
    db.close().map_err(|_| ProfileError::IdentityChanged)?;
    Ok((
        roots,
        objects.into_iter().map(|id| (id, None)).collect(),
        images
            .into_iter()
            .map(|(path, size)| (path, Some(size)))
            .collect(),
    ))
}
// The export directory has already been created. A later error can leave
// complete or partial working copies there. Never recursively delete by path.
fn export_after_creation_error(error: ProfileError) -> ProfileError {
    match error {
        ProfileError::CleanupUnknownAfterInvalidRequest | ProfileError::CleanupUnknownAfterCreationFailed => error,
        ProfileError::InvalidRequest => ProfileError::CleanupUnknownAfterInvalidRequest,
        _ => ProfileError::CleanupUnknownAfterCreationFailed,
    }
}

#[cfg(test)]
#[test]
fn interrupted_sites_export_reports_unconfirmed_output_cleanup() {
    assert_eq!(export_after_creation_error(ProfileError::IdentityChanged),
        ProfileError::CleanupUnknownAfterCreationFailed);
    assert_eq!(export_after_creation_error(ProfileError::InvalidRequest),
        ProfileError::CleanupUnknownAfterInvalidRequest);
    assert_eq!(export_after_creation_error(ProfileError::CleanupUnknownAfterInvalidRequest),
        ProfileError::CleanupUnknownAfterInvalidRequest);
}

/// Creates a sealed local Sites migration export beneath a separately granted
/// destination. Keeps source file identities pinned through publication; never
/// opens hosting credentials or unrelated controller/profile data.
pub fn export_portable_sites(
    profile: Arc<OrdinaryProfile>,
    folder: &SitesExportFolder,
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
    let roots = OrdinarySourceRoots::prepare(profile.clone())?;
    let history = generation_history::SitesGenerationOwner::open(profile.clone())?;
    let (_, manifest) = history.read_manifest()?;
    let source_parent = &roots.handles.directories[0];
    let sites = child(source_parent, "sites")?;
    let bundles = child(&sites, "bundles")?;
    let library = source_file(&sites, "library.json")?;
    let index = value(&library.bytes)?;
    let rows = index["sites"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 50)
        .ok_or(ProfileError::InvalidRequest)?;
    if index["version"] != 1 {
        return Err(ProfileError::InvalidRequest);
    }
    let mut selected = BTreeSet::new();
    let mut site_ids = BTreeSet::new();
    for row in rows {
        let item = &row["item"];
        let site = text(&item["id"])?;
        if !work_item_uuid(site) || !site_ids.insert(site.to_owned()) || !row["pending"].is_null() {
            return Err(ProfileError::InvalidRequest);
        }
        let versions = row["versions"]
            .as_array()
            .filter(|v| v.len() <= 30)
            .ok_or(ProfileError::InvalidRequest)?;
        for id in std::iter::once(&item["draftHash"]).chain(versions.iter().map(|v| &v["hash"])) {
            let id = text(id)?;
            if !hash(id) {
                return Err(ProfileError::InvalidRequest);
            }
            selected.insert(format!("{site}-{id}.json"));
        }
    }
    let bundle_count = selected.len();
    let mut files = BTreeMap::new();
    files.insert("sites/library.json".into(), library);
    for name in selected {
        check()?;
        files.insert(
            format!("sites/bundles/{name}"),
            source_file(&bundles, &name)?,
        );
        check_budget(&files)?;
    }
    let mut held = vec![sites, bundles];
    let mut synthetic = BTreeMap::<String, Vec<u8>>::new();
    let launch_settings = ordinary_appearance_store::portable_site_launch_settings(profile.clone(), &index)
        .map_err(|_| ProfileError::InvalidRequest)?;
    if let Some(bytes) = &launch_settings {
        synthetic.insert(crate::storage::sites_launch_settings::PATH.into(), bytes.clone());
    }
    let mut external = Vec::new();
    match child(&held[0], "generation") {
        Ok(generation) => {
            let controller = child(&generation, "controller")?;
            check_no_sidecars(&controller)?;
            let database = source_file(&controller, "musebench.sqlite")?;
            let (source_roots, objects, images) = closed_image(&database, &manifest, deadline)?;
            external = source_roots;
            for record in &manifest.records {
                check()?;
                if !site_ids.contains(&record.site_id)
                    || history
                        .read_transcript(&manifest, &record.site_id, deadline)?
                        .is_none()
                {
                    return Err(ProfileError::IdentityChanged);
                }
            }
            let mapping = source_file(&generation, "manifest.json")?;
            if generation_history::SitesGenerationManifest::decode(&mapping.bytes)?.encode()?
                != manifest.encode()?
            {
                return Err(ProfileError::IdentityChanged);
            }
            files.insert("sites/generation/manifest.json".into(), mapping);
            files.insert(
                "sites/generation/controller/musebench.sqlite".into(),
                database,
            );
            // Comparison spools are regenerated from the durable DB and its
            // content-addressed objects. Recognize their format before omitting
            // them; unfamiliar files and linked paths still fail closed.
            match child(&controller, "file-reviews") {
                Ok(reviews) => {
                    qualify_comparison_cache(&reviews, &mut held, deadline)?;
                    held.push(reviews);
                }
                Err(ProfileError::MissingEntry) => (),
                Err(error) => return Err(error),
            }
            for (dir, expected) in [("source-objects", &objects), ("code-images", &images)] {
                if expected.is_empty() {
                    continue;
                }
                match child(&controller, dir) {
                    Ok(directory) => {
                        copy_directory_files(
                            &directory,
                            &format!("sites/generation/controller/{dir}"),
                            &mut files,
                            &mut held,
                            expected,
                            deadline,
                        )?;
                        held.push(directory);
                    }
                    Err(ProfileError::MissingEntry) => return Err(ProfileError::IdentityChanged),
                    Err(error) => return Err(error),
                }
            }
            held.push(generation);
            held.push(controller);
        }
        Err(ProfileError::MissingEntry) if manifest.records.is_empty() => {
            // A library without generation history still uses the same detached
            // controller format in the export. The original profile stays untouched.
            let mut db =
                rusqlite::Connection::open_in_memory().map_err(|_| ProfileError::CreationFailed)?;
            let tx = db.transaction().map_err(|_| ProfileError::CreationFailed)?;
            ordinary_sites_generation_db::initialize(&tx, "")
                .map_err(|_| ProfileError::CreationFailed)?;
            tx.commit().map_err(|_| ProfileError::CreationFailed)?;
            let image = db
                .serialize("main")
                .map_err(|_| ProfileError::CreationFailed)?
                .to_vec();
            synthetic.insert("sites/generation/controller/musebench.sqlite".into(), image);
            synthetic.insert("sites/generation/manifest.json".into(), manifest.encode()?);
        }
        Err(error) => return Err(error),
    }
    let size = files
        .values()
        .map(|f| f.bytes.len() as u64)
        .chain(synthetic.values().map(|f| f.len() as u64))
        .sum::<u64>();
    if size > MAX_TOTAL || files.len() > 10000 {
        return Err(ProfileError::InvalidRequest);
    }
    let (parent, path) = folder
        .checked_parent()
        .map_err(|_| ProfileError::InvalidRequest)?;
    let pinned = pin_existing(path)?;
    if pinned
        .directories
        .iter()
        .any(|p| roots.profile.chain.last().facts.identity == p.facts.identity)
    {
        return Err(ProfileError::InvalidRequest);
    }
    check()?;
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|_| ProfileError::EntropyUnavailable)?;
    let name = format!("MuseBench-Sites-{:032x}", u128::from_be_bytes(random));
    let output = open_render_directory(parent, &name, true)?;
    let publish = || -> Result<String, ProfileError> {
    for (relative, file) in &files {
        check()?;
        if relative == "sites/generation/controller/musebench.sqlite" {
            // The source has no outstanding WAL. Put only the private copy in
            // rollback mode before snapshotting so SQLite cannot introduce
            // new sidecars into the host's pinned input set.
            let mut image = file.bytes.clone();
            if image.len() < 100 || !matches!(&image[18..20], [1, 1] | [2, 2]) {
                return Err(ProfileError::InvalidRequest);
            }
            image[18..20].copy_from_slice(&[1, 1]);
            write_path(&output, relative, &image)?;
        } else {
            write_path(&output, relative, &file.bytes)?;
        }
    }
    for (relative, bytes) in &synthetic {
        check()?;
        write_path(&output, relative, bytes)?;
    }
    let root_path = path.join(&name);
    write_new(
        &output,
        "migration-fixture.json",
        br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
    )?;
    let owner = Arc::new(
        ProfileLease::acquire(
            FixtureCapability::open(&root_path).map_err(|_| ProfileError::CreationFailed)?,
            LeaseMode::Snapshot,
        )
        .map_err(|_| ProfileError::CreationFailed)?,
    );
    let mut host = ProfileSnapshotHost::new(owner).map_err(|_| ProfileError::CreationFailed)?;
    host.create_stage(MAX_TOTAL)
        .map_err(|_| ProfileError::CreationFailed)?;
    let capture = host.capture().map_err(|_| ProfileError::CreationFailed)?;
    if !capture.issues.is_empty() || capture.files.len() != files.len() + synthetic.len() {
        return Err(ProfileError::CreationFailed);
    }
    let mut assets = Vec::new();
    let mut objects = 0;
    let mut images = 0;
    for file in &capture.files {
        let (store, kind) = match file.path.as_str() {
            "sites/library.json" | "sites/generation/manifest.json" | "sites/launch-settings.json" => ("sites-library", "files"),
            "sites/generation/controller/musebench.sqlite" => ("sites-controller", "sqlite"),
            path if path.starts_with("sites/bundles/") => ("sites-bundles", "files"),
            path if path.starts_with("sites/generation/controller/source-objects/") => {
                objects += 1;
                ("source-objects", "files")
            }
            path if path.starts_with("sites/generation/controller/code-images/") => {
                images += 1;
                ("code-images", "files")
            }
            _ => return Err(ProfileError::CreationFailed),
        };
        let mut asset = serde_json::to_value(file).map_err(|_| ProfileError::CreationFailed)?;
        asset["storeId"] = store.into();
        asset["kind"] = kind.into();
        asset["disposition"] = "snapshot".into();
        assets.push(asset);
    }
    let stage_id = Path::new(&capture.stage_directory)
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(ProfileError::CreationFailed)?
        .to_owned();
    let snapshot = json!({"schemaVersion":1,"transactionId":stage_id,"scope":"portable-stores-fixture-v1","registryFingerprint":crate::storage::sites_launch_settings::registry_fingerprint(launch_settings.is_some()),"sourceGeneration":capture.source_generation,"stageDirectory":capture.stage_directory,"dbs":capture.dbs,"assets":assets,"issues":[],"references":{"workRevisions":0,"workAssets":0,"sourceObjects":objects,"codeImages":images,"siteBundles":bundle_count,"externalRoots":external}});
    check()?;
    for d in &held {
        d.revalidate()?;
    }
    for f in files.values() {
        check_regular(&f.source, f.id)?;
    }
    folder
        .checked_parent()
        .map_err(|_| ProfileError::IdentityChanged)?;
    roots.revalidate()?;
    if ordinary_appearance_store::portable_site_launch_settings(profile, &index)
        .map_err(|_| ProfileError::IdentityChanged)? != launch_settings {
        return Err(ProfileError::IdentityChanged);
    }
    host.complete(&snapshot.to_string())
        .map_err(|_| ProfileError::CreationFailed)?;
    drop(host);
    let review =
        crate::storage::review_local_migration_source(&root_path.join("stages").join(&stage_id))
            .map_err(|_| ProfileError::IdentityChanged)?;
    if !review
        .choices()
        .iter()
        .any(|choice| choice.id == "sites-local")
    {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(format!("{name}\\stages\\{stage_id}"))
    };
    publish().map_err(export_after_creation_error)
}
