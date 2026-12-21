use super::*;
use crate::process::WorkRehomeRuntime;
#[cfg(not(feature = "standalone-image"))]
use crate::process::WorkRehomeBatch;

enum SelectedOutputs {
    Finance(local_migration_finance::Output),
    Files(
        Vec<MigrationOutputFile>,
        Vec<MigrationOutputDirectory>,
        Option<Value>,
    ),
    #[cfg(not(feature = "standalone-image"))]
    Work(WorkRehomeBatch),
    NativeWork(local_migration_work_native::NativeWorkOutputs, Vec<MigrationOutputDirectory>),
}

fn directory_plan(
    files: &[MigrationOutputFile],
    directories: &[MigrationOutputDirectory],
) -> Result<Vec<MigrationOutputDirectory>> {
    let mut all = BTreeSet::new();
    let mut total = 0usize;
    for dir in directories {
        if !relative(&dir.destination) {
            return Err(StorageError("PATH_UNSAFE"));
        }
        all.insert((dir.root, dir.destination.clone()));
    }
    for file in files {
        if !relative(&file.destination) || file.bytes.len() > migration_file_limit(file.root, &file.destination) {
            return Err(StorageError("UNSUPPORTED"));
        }
        total = total
            .checked_add(file.bytes.len())
            .filter(|n| *n <= 64 * 1024 * 1024)
            .ok_or(StorageError("UNSUPPORTED"))?;
        let mut current = file.destination.as_str();
        while let Some((parent, _)) = current.rsplit_once('/') {
            all.insert((file.root, parent.to_owned()));
            current = parent;
        }
    }
    let mut result: Vec<_> = all
        .into_iter()
        .map(|(root, destination)| MigrationOutputDirectory { root, destination })
        .collect();
    result.sort_by_key(|dir| dir.destination.matches('/').count());
    Ok(result)
}

fn selected_asset_budget(sizes: impl IntoIterator<Item = u64>) -> Result<()> {
    sizes.into_iter().try_fold(0u64, |total, bytes| {
        total.checked_add(bytes).filter(|n| *n <= 64 * 1024 * 1024)
            .ok_or(StorageError("UNSUPPORTED"))
    })?;
    Ok(())
}

fn select(
    prep: &mut LocalMigrationPreparation,
    ids: &[String],
    _runtime: Option<&WorkRehomeRuntime>,
) -> Result<SelectedOutputs> {
    let mut distinct = BTreeSet::new();
    if ids.is_empty()
        || ids
            .iter()
            .any(|id| !distinct.insert(id) || !prep.choices.iter().any(|choice| &choice.id == id))
    {
        return Err(StorageError("INVALID"));
    }
    if prep.choices.iter().any(|choice| ids.contains(&choice.id)
        && choice.required_ids().iter().any(|id| !ids.contains(id)))
    {
        return Err(StorageError("UNSUPPORTED"));
    }
    match prep.review.manifest.scope.as_str() {
        local_migration_pins::SCOPE => Ok(SelectedOutputs::Files(vec![local_migration_pins::output(&mut prep.review)?], Vec::new(), None)),
        local_migration_preferences::SCOPE | local_migration_preferences::LEGACY_SCOPE | local_migration_preferences::REASONING_SCOPE => Ok(SelectedOutputs::Files(vec![local_migration_preferences::output(&mut prep.review)?], Vec::new(), None)),
        local_migration_finance::SCOPE => Ok(SelectedOutputs::Finance(local_migration_finance::prepare(&mut prep.review)?)),
        "portable-work-fixture-v1" | "portable-work-library-v1" | "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4" => {
            // A review may reuse the same input set across item previews.
            // Read and verify every asset against the original receipt again
            // before preparing any selected outputs for publication.
            prep.review.validated_work_inputs = None;
            let batch = local_migration_work::build_work_rehome_batch(&mut prep.review, ids)?;
            #[cfg(not(feature = "standalone-image"))]
            if let Some(runtime) = _runtime.filter(|_| !matches!(prep.review.manifest.scope.as_str(), "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") && batch.items.iter().all(|row| row.mode == "legacy")) {
                return if runtime.available() {
                    Ok(SelectedOutputs::Work(batch))
                } else { Err(StorageError("UNSUPPORTED")) };
            }
            let histories = local_migration_work::history::load(&mut prep.review,&batch)?;
            let plan = local_migration_work_native::prepare(&prep.destination, &batch,&histories,prep.review.manifest.work_package.as_ref())?;
            let directories = directory_plan(&plan.files, &[])?;
            Ok(SelectedOutputs::NativeWork(plan, directories))
        }
        "portable-code-fixture-v1" => {
            let code = local_migration_code_store::build(
                &mut prep.review,
                &prep.destination,
                ids,
            )?;
            let directories = directory_plan(&code.files, &code.directories)?;
            Ok(SelectedOutputs::Files(
                code.files,
                directories,
                Some(code.receipt),
            ))
        }
        _ => {
            let sources: Vec<_> = selected_assets(&prep.review, ids, &prep.choices)?
                .into_iter()
                .map(|a| (a.path.clone(), a.sha256.clone(), a.bytes))
                .collect();
            // Enforce the same aggregate limit as directory_plan before reading
            // and retaining the selected asset buffers.
            selected_asset_budget(sources.iter().map(|(_, _, bytes)| *bytes))?;
            let mut files = Vec::with_capacity(sources.len());
            for (destination, sha256, _) in sources {
                let bytes =
                    migration_asset_bytes(&mut prep.review, &destination, migration_file_limit("data", &destination) as u64)?;
                files.push(MigrationOutputFile {
                    root: "data",
                    destination,
                    bytes,
                    sha256,
                });
            }
            let mut requested = Vec::new();
            if ids == ["sites-local"] {
                local_migration_sites_controller::rebase(
                    &mut prep.review, &prep.destination, &mut files, &mut requested,
                )?;
            }
            let directories = directory_plan(&files, &requested)?;
            Ok(SelectedOutputs::Files(files, directories, None))
        }
    }
}

fn prepare_outputs(
    prep: &mut LocalMigrationPreparation,
    ids: &[String],
    runtime: Option<&WorkRehomeRuntime>,
) -> Result<(LocalMigrationReceipt, SelectedOutputs)> {
    // Human review can outlast the disk-read deadline. All original owner and
    // file handles are still held. Give this newly confirmed I/O phase its own bound.
    prep.review._reader.deadline = Instant::now() + Duration::from_secs(30);
    prep.review._reader.owner.verify()?;
    prep.review._source.verify(&prep.review._reader.owner)?;
    prep.destination
        .require_empty_for_migration()
        .map_err(|_| StorageError("CONFLICT"))?;
    let outputs = select(prep, ids, runtime)?;
    let destination = &prep.destination;
    let mut receipt = LocalMigrationReceipt {
        schema_version: 1,
        parts: Vec::new(),
        status: "prepared".into(),
        source_snapshot: prep.review._source.directory().to_path_buf(),
        source_generation: prep.review.manifest.source_generation.clone(),
        source_manifest_sha256: prep.review.source_hash.clone(),
        destination_identity: destination.migration_root_identity(),
        selected_ids: ids.to_vec(),
        files: vec![],
        directories: vec![],
        planned_directories: vec![],
        work_receipt: None,
        code_receipt: None,
    };
    match &outputs {
        SelectedOutputs::Finance(output) => {
            receipt.files=output.files.iter().map(|file|LocalMigrationFileReceipt{root:file.root.into(),destination:file.destination.clone(),sha256:file.sha256.clone(),bytes:file.bytes.len() as u64,identity:None}).collect();
            receipt.planned_directories.push(("data".into(),"finance".into()));
        }
        SelectedOutputs::Files(files, directories, code) => {
            receipt.files = files
                .iter()
                .map(|file| LocalMigrationFileReceipt {
                    root: file.root.into(),
                    destination: file.destination.clone(),
                    sha256: file.sha256.clone(),
                    bytes: file.bytes.len() as u64,
                    identity: None,
                })
                .collect();
            receipt.planned_directories = directories
                .iter()
                .map(|dir| (dir.root.to_owned(), dir.destination.clone()))
                .collect();
            receipt.code_receipt = code.clone();
        }
        SelectedOutputs::NativeWork(plan, directories) => {
            receipt.files = plan.files.iter().map(|f| LocalMigrationFileReceipt {
                root: f.root.into(), destination: f.destination.clone(), sha256: f.sha256.clone(),
                bytes: f.bytes.len() as u64, identity: None,
            }).collect();
            receipt.planned_directories = directories.iter().map(|d| (d.root.into(),d.destination.clone())).collect();
            receipt.work_receipt = Some(json!({"status":"native-intent","sourceManifestSha256":receipt.source_manifest_sha256,
                "sourceItemIds":plan.items.iter().map(|v|&v["source"]["itemId"]).collect::<Vec<_>>(),"items":plan.items}));
        }
        #[cfg(not(feature = "standalone-image"))]
        SelectedOutputs::Work(batch) => {
            receipt.planned_directories = vec![
                ("data".into(), "work".into()),
                ("new-projects".into(), "musebench-native-workspaces".into()),
            ];
            receipt.work_receipt = Some(
                json!({"status":"intent","sourceManifestSha256":batch.source_manifest_sha256,
                "sourceItemIds":batch.items.iter().map(|row|&row.source_item_id).collect::<Vec<_>>() }),
            );
        }
    }
    verify_migration_plan(&receipt, &destination.migration_root_identity())?;
    Ok((receipt, outputs))
}

fn publish_outputs(
    prep: &mut LocalMigrationPreparation,
    mut receipt: LocalMigrationReceipt,
    outputs: SelectedOutputs,
    _runtime: Option<&WorkRehomeRuntime>,
) -> Result<LocalMigrationReceipt> {
    let destination = &prep.destination;
    match outputs {
        SelectedOutputs::Finance(output) => {
            let published=local_migration_finance::publish(destination,output)?;
            receipt.files=published.files;receipt.directories=published.directories;
        }
        SelectedOutputs::Files(files, directories, _) => {
            let published = publish_migration_outputs(destination, &files, &directories)?;
            receipt.files = published.files;
            receipt.directories = published.directories;
        }
        SelectedOutputs::NativeWork(plan, directories) => {
            let published = publish_migration_outputs(destination, &plan.files, &directories)?;
            receipt.files = published.files;
            receipt.directories = published.directories;
            local_migration_work_native::reopen(destination, &plan.items)?;
            let proof = receipt.work_receipt.as_mut().ok_or(StorageError("CORRUPT"))?;
            proof["status"] = json!("native-complete");
            proof["ordinaryReopenConfirmed"] = json!(true);
        }
        #[cfg(not(feature = "standalone-image"))]
        SelectedOutputs::Work(batch) => {
            let source_ids: Vec<_> = batch.items.iter().map(|item| item.source_item_id.clone()).collect();
            let work = _runtime
                .ok_or(StorageError("UNSUPPORTED"))?
                .execute(destination, batch)
                .map_err(|_| StorageError("CONFLICT"))?;
            for file in work.outputs {
                let root = migration_root(&file.root)?;
                if destination
                    .migration_file_matches_at(root, &file.relative, &file.sha256, file.bytes)
                    .map_err(|_| StorageError("PATH_UNSAFE"))?
                    != Some(true)
                {
                    return Err(StorageError("CONFLICT"));
                }
                let identity = destination
                    .migration_file_identity_at(root, &file.relative)
                    .map_err(|_| StorageError("PATH_UNSAFE"))?
                    .ok_or(StorageError("CONFLICT"))?;
                receipt.files.push(LocalMigrationFileReceipt {
                    root: file.root,
                    destination: file.relative,
                    sha256: file.sha256,
                    bytes: file.bytes,
                    identity: Some(identity),
                });
            }
            for dir in work.directories {
                let identity = destination
                    .migration_directory_identity_at(migration_root(&dir.root)?, &dir.relative)
                    .map_err(|_| StorageError("PATH_UNSAFE"))?
                    .ok_or(StorageError("CONFLICT"))?;
                receipt.directories.push(LocalMigrationDirectoryReceipt {
                    root: dir.root,
                    destination: dir.relative,
                    identity,
                });
            }
            receipt.work_receipt = Some(
                json!({"status":"complete","sourceManifestSha256":work.source_manifest_sha256,"sourceItemIds":source_ids,"items":work.items,
                "ordinaryReopenConfirmed":work.ordinary_reopen_confirmed,
                "cleanup":{"rootExit":work.cleanup.root_exit,"helperExit":work.cleanup.helper_exit,"activeProcesses":work.cleanup.active_processes,"reason":work.cleanup.reason}}),
            );
        }
    }
    prep.review._reader.owner.verify()?;
    prep.review._source.verify(&prep.review._reader.owner)?;
    receipt.status = "committed".into();
    verify_migration_destination_receipt(&receipt, &destination.migration_root_identity())?;
    Ok(receipt)
}

pub(super) fn commit(
    prep: LocalMigrationPreparation,
    ids: &[String],
    runtime: Option<&WorkRehomeRuntime>,
) -> Result<LocalMigrationCommit> {
    commit_many(vec![prep], ids, runtime, |_,_|true)
}

pub(super) fn commit_many(
    parts: Vec<LocalMigrationPreparation>,
    ids: &[String],
    runtime: Option<&WorkRehomeRuntime>,
    mut progress:impl FnMut(usize,usize)->bool,
) -> Result<LocalMigrationCommit> {
    let first = parts.first().ok_or(StorageError("INVALID"))?;
    let destination = first.destination.clone();
    let profile_path = first.destination_path.clone();
    let mut remaining: BTreeSet<_> = ids.iter().cloned().collect();
    if remaining.is_empty() || remaining.len() != ids.len() { return Err(StorageError("INVALID")); }
    let mut prepared = Vec::new();
    for mut part in parts {
        let selected: Vec<_> = ids.iter().filter(|id|part.choices.iter().any(|c|&c.id==*id) && remaining.remove(*id)).cloned().collect();
        if selected.is_empty() { continue; }
        let (receipt, output) = prepare_outputs(&mut part, &selected, runtime)?;
        prepared.push((part, receipt, output));
    }
    if !remaining.is_empty() { return Err(StorageError("INVALID")); }
    let plans = prepared.iter().map(|(_,p,_)| p.clone()).collect();
    let plan = local_migration_batch::combine(plans)?;
    verify_migration_plan(&plan, &destination.migration_root_identity())?;
    let bytes = serde_json::to_vec(&plan).map_err(|_| StorageError("INVALID"))?;
    if bytes.len() > 1024*1024 { return Err(StorageError("UNSUPPORTED")); }
    destination.require_empty_for_migration().map_err(|_| StorageError("CONFLICT"))?;
    // All original leases and destination handles remain live through final publication.
    drop(destination.publish_migration_receipt(&bytes).map_err(|_| StorageError("CONFLICT"))?);
    let mut completed = Vec::new();
    let mut retained = Vec::new();
    let total=prepared.len();
    for (mut part, receipt, outputs) in prepared {
        completed.push(publish_outputs(&mut part, receipt, outputs, runtime)?);
        retained.push(part);
        if !progress(completed.len(),total) {return Err(StorageError("INTERRUPTED"));}
    }
    for part in &retained {
        part.review._reader.owner.verify()?;
        part.review._source.verify(&part.review._reader.owner)?;
    }
    let receipt = local_migration_batch::combine(completed)?;
    verify_migration_plan_commit(&plan, &receipt, &destination.migration_root_identity())?;
    let bytes = serde_json::to_vec(&receipt).map_err(|_| StorageError("INVALID"))?;
    if bytes.len() > 1024*1024 { return Err(StorageError("UNSUPPORTED")); }
    destination.create_migration_commit(&bytes).map_err(super::migration_publication_error)?;
    verify_migration_profile_ready(&destination)?;
    Ok(LocalMigrationCommit { profile_path, receipt_path: destination.migration_commit_path() })
}

#[cfg(test)]
mod selected_budget_tests {
    use super::selected_asset_budget;

    #[test]
    fn selected_asset_budget_checks_sum_and_overflow() {
        assert!(selected_asset_budget([32 * 1024 * 1024, 32 * 1024 * 1024]).is_ok());
        assert!(selected_asset_budget([64 * 1024 * 1024, 1]).is_err());
        assert!(selected_asset_budget([u64::MAX, 1]).is_err());
    }
}
