use super::*;
use musebench_core::storage::StoreId;
use rusqlite::{Connection, params};

#[path = "local_migration_sites_graph.rs"]
mod graph;

const DB_PATH: &str = "sites/generation/controller/musebench.sqlite";
const MANIFEST_PATH: &str = "sites/generation/manifest.json";
const OBJECTS: &str = "sites/generation/controller/source-objects/";
const INVALID: StorageError = StorageError("CORRUPT");
const LIMIT: usize = 16 * 1024 * 1024;

fn sql<T>(result: rusqlite::Result<T>) -> Result<T> {
    result.map_err(|_| INVALID)
}
fn require(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(INVALID) }
}
fn parse(bytes: &[u8]) -> Result<Value> {
    require(bytes.len() <= LIMIT)?;
    graph::unique_keys(bytes)?;
    serde_json::from_slice(bytes).map_err(|_| INVALID)
}
fn text(value: &Value) -> Result<&str> {
    value.as_str().ok_or(INVALID)
}
fn array(value: &Value) -> Result<&Vec<Value>> {
    value.as_array().ok_or(INVALID)
}
fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}
fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn same_root(a: &str, b: &str) -> bool {
    a.replace('/', "\\")
        .eq_ignore_ascii_case(&b.replace('/', "\\"))
}
fn rows(db: &Connection, table: &str) -> Result<BTreeMap<String, Value>> {
    let query = match table {
        "projects" => "SELECT id,json FROM projects LIMIT 201",
        "tasks" => "SELECT id,json FROM tasks LIMIT 201",
        _ => return Err(INVALID),
    };
    let mut stmt = sql(db.prepare(query))?;
    let result = sql(stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))))?;
    let mut values = BTreeMap::new();
    for row in result {
        let (id, json) = sql(row)?;
        let value = parse(json.as_bytes())?;
        require(
            uuid(&id)
                && value["id"] == id
                && values.insert(id, value).is_none()
                && values.len() <= 200,
        )?;
    }
    Ok(values)
}
fn read_manifest(files: &[MigrationOutputFile]) -> Result<Option<Value>> {
    let mut entries = files
        .iter()
        .filter(|f| f.root == "data" && f.destination == MANIFEST_PATH);
    let result = entries.next().map(|f| parse(&f.bytes)).transpose()?;
    require(entries.next().is_none())?;
    Ok(result)
}
fn map_records(manifest: &Value) -> Result<BTreeMap<String, (String, String)>> {
    require(manifest["version"] == 1)?;
    let records = array(&manifest["records"])?;
    require(records.len() <= 200)?;
    let mut mapping = BTreeMap::new();
    let mut tasks = BTreeSet::new();
    let mut sites = BTreeSet::new();
    for record in records {
        let site = text(&record["siteId"])?;
        let project = text(&record["projectId"])?;
        let task = text(&record["taskId"])?;
        let title = text(&record["title"])?;
        require(
            uuid(site)
                && uuid(project)
                && uuid(task)
                && sites.insert(site)
                && tasks.insert(task)
                && !title.trim().is_empty()
                && title.encode_utf16().count() <= 160
                && !title.contains('\0'),
        )?;
        let prompts = record["prompts"].as_object().ok_or(INVALID)?;
        require(
            prompts.len() <= 150
                && prompts.iter().all(|(id, val)| {
                    uuid(id)
                        && val
                            .as_str()
                            .is_some_and(|s| s.encode_utf16().count() <= 12000 && !s.contains('\0'))
                }),
        )?;
        require(
            mapping
                .insert(project.to_owned(), (site.to_owned(), task.to_owned()))
                .is_none(),
        )?;
    }
    require(
        manifest["activeId"].is_null()
            || manifest["activeId"]
                .as_str()
                .is_some_and(|id| sites.contains(id)),
    )?;
    Ok(mapping)
}
fn validate_old_root(root: &str, parent: &str, site: &str) -> Result<()> {
    require(
        !root.contains('\0')
            && !root.split(['\\', '/']).any(|s| s == ".." || s == ".")
            && Path::new(root).is_absolute(),
    )?;
    let expected = format!("{}\\site-{site}", parent.trim_end_matches(['\\', '/']));
    require(same_root(root, &expected))
}
// Historical text baseline objects must be the exact content addressed by
// the baseline, not merely a row whose advertised digest matches it.
fn baseline_object(files: &[MigrationOutputFile], key: &str, size: u64) -> bool {
    let path = format!("{OBJECTS}{key}");
    let mut matches = files.iter().filter(|file| file.root == "data" && file.destination == path);
    let Some(file) = matches.next() else { return false; };
    matches.next().is_none() && file.sha256 == key && file.bytes.len() as u64 == size
        && digest(&file.bytes) == key
}
fn baseline_package(
    db: &Connection,
    task: &str,
    files: &[MigrationOutputFile],
) -> Result<(String, Vec<u8>)> {
    let value = sql(
        db.query_row("SELECT json FROM baselines WHERE task_id=?1", [task], |r| {
            r.get::<_, String>(0)
        }),
    )?;
    let baseline = parse(value.as_bytes())?;
    // Electron snapshots the original public/ files beside the package.
    // Preserve them as historical records only, never as write destinations.
    let entries = baseline.as_object().ok_or(INVALID)?;
    require(entries.len() <= 201)?;
    for (path, entry) in entries {
        if path == "package.json" {
            continue;
        }
        require(path.starts_with("public/") && relative(path))?;
        let key = text(&entry["hash"])?;
        let size = entry["size"].as_u64().ok_or(INVALID)?;
        require(hash(key) && size <= 5 * 1024 * 1024)?;
        if entry["binary"].as_bool().ok_or(INVALID)? {
            require(entry.get("object").is_none())?;
        } else {
            require(entry["object"] == key)?;
            require(baseline_object(files, key, size))?;
        }
    }
    let item = &baseline["package.json"];
    let package_hash = text(&item["hash"])?;
    require(hash(package_hash) && item["object"] == package_hash && item["binary"] == false)?;
    let path = format!("{OBJECTS}{package_hash}");
    let mut matches = files
        .iter()
        .filter(|f| f.root == "data" && f.destination == path);
    let bytes = if let Some(file) = matches.next() {
        file.bytes.clone()
    } else {
        text(&item["text"])?.as_bytes().to_vec()
    };
    require(
        item.get("text")
            .is_none_or(|s| s.as_str().is_some_and(|v| v.as_bytes() == bytes)),
    )?;
    require(
        matches.next().is_none()
            && item["size"].as_u64() == Some(bytes.len() as u64)
            && digest(&bytes) == package_hash,
    )?;
    Ok((package_hash.to_owned(), bytes))
}
fn detach_task(task: &mut Value) -> Result<BTreeSet<String>> {
    require(task["mode"] == "muse")?;
    let runs = task["runs"].as_array_mut().ok_or(INVALID)?;
    let mut interrupted = BTreeSet::new();
    for run in runs {
        if matches!(
            run["status"].as_str(),
            Some("queued" | "working" | "waiting")
        ) {
            let id = text(&run["promptId"])?.to_owned();
            interrupted.insert(id);
            run["status"] = "interrupted".into();
        }
    }
    for message in task["messages"].as_array_mut().ok_or(INVALID)? {
        let id = message["id"].as_str();
        if id.is_some_and(|id| interrupted.contains(id)) {
            message["outcome"] = "interrupted".into();
        }
    }
    require(
        task["promptQueue"].is_null() || task["promptQueue"].as_array().is_some_and(Vec::is_empty),
    )?;
    task["nativeSession"] = Value::Null;
    task["runtimeComplete"] = false.into();
    task["queuePaused"] = true.into();
    task["queueHold"] = true.into();
    task["acceptedRevision"] = Value::Null;
    Ok(interrupted)
}
fn output_entry(files: &mut Vec<MigrationOutputFile>, new: MigrationOutputFile) -> Result<()> {
    if let Some(old) = files
        .iter()
        .find(|f| f.root == new.root && f.destination.eq_ignore_ascii_case(&new.destination))
    {
        return require(
            old.destination == new.destination
                && old.bytes == new.bytes
                && old.sha256 == new.sha256,
        );
    }
    files.push(new);
    Ok(())
}

/// Rebase only the detached Sites controller image, preserving source records
/// and IDs. Physical workspaces are receipt-owned project-root outputs.
pub(super) fn rebase(
    review: &mut MigrationReview,
    destination: &MigrationDestination,
    files: &mut Vec<MigrationOutputFile>,
    _directories: &mut Vec<MigrationOutputDirectory>,
) -> Result<()> {
    let sites = graph::verify(files, review._reader.deadline)?;
    if let Some(settings) = files.iter().find(|f| f.root == "data" && f.destination == super::super::sites_launch_settings::PATH) {
        let library = files.iter().find(|f| f.root == "data" && f.destination == "sites/library.json").ok_or(INVALID)?;
        super::super::sites_launch_settings::verify(&settings.bytes, &parse(&library.bytes)?)?;
    }
    let manifest = read_manifest(files)?;
    let mapping = manifest.as_ref().map(map_records).transpose()?.unwrap_or_default();
    require(mapping.values().all(|(site, _)| sites.contains(site)))?;
    let external = array(&review.manifest.references["externalRoots"])?;
    require(external.len() <= 200)?;
    let db_index = files
        .iter()
        .position(|f| f.root == "data" && f.destination == DB_PATH);
    let Some(db_index) = db_index else {
        return require(
            external.is_empty()
                && manifest
                    .as_ref()
                    .is_none_or(|m| map_records(m).is_ok_and(|records| records.is_empty())),
        );
    };
    let projects = super::held_projects_path(destination)?;
    let dest_path = projects.as_path();
    let mut image = files[db_index].bytes.clone();
    require((100..=LIMIT).contains(&image.len()) && &image[..16] == b"SQLite format 3\0")?;
    if image[18..20] == [2, 2] {
        image[18..20].copy_from_slice(&[1, 1]);
    }
    require(image[18..20] == [1, 1])?;
    let mut db = sql(Connection::open_in_memory())?;
    sql(db.deserialize_read_exact("main", image.as_slice(), image.len(), false))?;
    sql(db.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; PRAGMA secure_delete=ON",
    ))?;
    require(super::super::inventory::qualify_snapshot(
        &db,
        StoreId::SitesController,
    )?)?;
    require(
        sql(db.query_row("PRAGMA integrity_check(1)", [], |r| r.get::<_, String>(0)))? == "ok",
    )?;
    let mut projects = rows(&db, "projects")?;
    let mut tasks = rows(&db, "tasks")?;
    let mut app = parse(
        sql(db.query_row("SELECT json FROM app WHERE id=1", [], |r| {
            r.get::<_, String>(0)
        }))?
        .as_bytes(),
    )?;
    require(projects.len() == mapping.len() && tasks.len() == mapping.len())?;
    require(external.len() == mapping.len())?;
    let old_parent = if mapping.is_empty() {
        String::new()
    } else {
        let old_parent = text(&app["projectCreationRoot"])?.to_owned();
        require(
            Path::new(&old_parent).is_absolute()
                && old_parent
                    .trim_end_matches(['\\', '/'])
                    .rsplit(['\\', '/'])
                    .next()
                    .is_some_and(|v| v.eq_ignore_ascii_case("sites")),
        )?;
        old_parent
    };
    require(
        array(&app["projects"])?.len() == projects.len()
            && array(&app["tasks"])?.len() == tasks.len(),
    )?;
    let mut roots = BTreeMap::new();
    let mut interrupted = Vec::new();
    let mut new_outputs = Vec::new();
    for (project_id, (site_id, task_id)) in &mapping {
        let project = projects.get_mut(project_id).ok_or(INVALID)?;
        let task = tasks.get_mut(task_id).ok_or(INVALID)?;
        require(
            task["projectId"] == *project_id
                && array(&app["projects"])?
                    .iter()
                    .filter(|p| p["id"] == *project_id)
                    .eq([&*project])
                && array(&app["tasks"])?
                    .iter()
                    .filter(|t| t["id"] == *task_id && t["projectId"] == *project_id)
                    .count()
                    == 1,
        )?;
        let old_root = text(&project["root"])?.to_owned();
        validate_old_root(&old_root, &old_parent, site_id)?;
        let new_root = super::local_migration_sites_workspaces::workspace_root(dest_path, site_id)?;
        let (package_hash, package_bytes) = baseline_package(&db, task_id, files)?;
        new_outputs.extend(super::local_migration_sites_workspaces::workspace_files(
            site_id,
            &package_hash,
            &package_bytes,
        )?);
        if app["activeProject"]["id"] == *project_id {
            require(app["activeProject"] == *project)?;
            app["activeProject"]["root"] = new_root.clone().into();
        }
        if app["task"]["id"] == *task_id {
            require(app["task"] == *task)?;
        }
        project["root"] = new_root.clone().into();
        for prompt in detach_task(task)? {
            interrupted.push((task_id.clone(), prompt));
        }
        if app["task"]["id"] == *task_id {
            app["task"] = task.clone();
        }
        roots.insert(task_id.clone(), (old_root, new_root));
    }
    require(roots.values().all(|(old, _)| {
        external
            .iter()
            .filter(|entry| entry.as_str().is_some_and(|root| same_root(root, old)))
            .count()
            == 1
    }))?;
    require(
        app["activeProject"].is_null()
            || app["activeProject"]["id"]
                .as_str()
                .is_some_and(|id| projects.contains_key(id)),
    )?;
    require(
        app["task"].is_null()
            || app["task"]["id"]
                .as_str()
                .is_some_and(|id| tasks.contains_key(id)),
    )?;
    for project in app["projects"].as_array_mut().ok_or(INVALID)? {
        *project = projects.get(text(&project["id"])?).ok_or(INVALID)?.clone();
    }
    for summary in app["tasks"].as_array_mut().ok_or(INVALID)? {
        summary["runtimeBusy"] = false.into();
        summary["runtimeComplete"] = false.into();
        summary["runtimeStatus"] = "unavailable".into();
        summary["acceptedRevision"] = Value::Null;
    }
    app["projectCreationRoot"] =
        super::local_migration_sites_workspaces::workspace_parent(dest_path)?.into();
    app["runtime"] = json!({"status":"unavailable","permissionVerified":false,"cleanup":"confirmed","messages":[]});
    app["preview"] = json!({"status":"stopped","url":null,"log":"","script":null});
    app["busy"] = false.into();
    let tx = sql(db.transaction())?;
    for (task, prompt) in interrupted {
        require(sql(tx.execute(
            "UPDATE chat_history SET metadata=json_set(metadata,'$.outcome','interrupted') WHERE task_id=?1 AND message_id=?2 AND role='user'",
            params![task, prompt],
        ))? == 1)?;
    }
    for (id, value) in projects {
        require(
            sql(tx.execute(
                "UPDATE projects SET json=? WHERE id=?",
                params![value.to_string(), id],
            ))? == 1,
        )?;
    }
    for (id, value) in tasks {
        require(
            sql(tx.execute(
                "UPDATE tasks SET json=? WHERE id=?",
                params![value.to_string(), id],
            ))? == 1,
        )?;
    }
    require(sql(tx.execute("UPDATE app SET json=? WHERE id=1", [app.to_string()]))? == 1)?;
    // Settle persisted admissions without dispatching or claiming a completed run.
    let existing = |name: &str| {
        sql(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=? AND type='table')",
            [name],
            |r| r.get::<_, bool>(0),
        ))
    };
    if existing("execution_receipts")? {
        sql(tx.execute("UPDATE execution_receipts SET json=json_set(json,'$.phase','settled','$.result','unknown','$.acceptance','unknown','$.cleanup','unknown','$.reason','Detached Sites migration') WHERE json_extract(json,'$.phase') IS NOT 'settled'",[]))?;
        sql(tx.execute("UPDATE execution_receipts SET json=json_set(json,'$.delivery','unknown') WHERE json_extract(json,'$.delivery')='submitted'",[]))?;
    }
    if existing("run_changes")? {
        for (task, (old, new)) in &roots {
            sql(tx.execute("UPDATE run_changes SET json=json_set(json,'$.root',?1) WHERE task_id=?2 AND json_extract(json,'$.root')=?3",params![new,task,old]))?;
        }
        sql(tx.execute("UPDATE run_changes SET json=json_set(json,'$.status','unavailable','$.reason','Detached Sites migration') WHERE json_extract(json,'$.status')='pending'",[]))?;
    }
    sql(tx.commit())?;
    let mut output = sql(db.serialize("main"))?.to_vec();
    require((100..=LIMIT).contains(&output.len()) && output[18..20] == [1, 1])?;
    output[18..20].copy_from_slice(&[2, 2]);
    files[db_index].sha256 = digest(&output);
    files[db_index].bytes = output;
    for entry in new_outputs {
        output_entry(files, entry)?;
    }
    Ok(())
}
