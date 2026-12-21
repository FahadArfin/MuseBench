//! Scoped detached Code store admission and an inert transaction output plan.
//! Source workspace names are compared as metadata; they are never opened.
//! Only the parent retained-root transaction may publish this plan.
use super::*;
use crate::storage::local_migration_code::{
    detached_code_projects, prepare_detached_code, CodeAssetReceipt, CodeMigrationChoice,
    CodeProjectRootMapping, CodeSourceProject,
};

const SCOPE: &str = "portable-code-fixture-v1";
const CHOICE: &str = "code-detached";
const TEMPLATES: &str = "code-schedule-templates";
const MANAGED: &str = "musebench-native-workspaces";
const MAX_CONTROLLER: u64 = 32 * 1024 * 1024;
const MAX_CODE_ASSETS: u64 = 96 * 1024 * 1024;

pub(super) struct CodeMigrationOutputs {
    eligible_schedule_templates: usize,
    pub(super) files: Vec<MigrationOutputFile>,
    pub(super) directories: Vec<MigrationOutputDirectory>,
    pub(super) receipt: Value,
}

fn dos_root(value: &str) -> bool {
    let value = value.replace('\\', "/");
    let bytes = value.as_bytes();
    bytes.len() > 3
        && bytes.len() <= 32760
        && bytes[0].is_ascii_alphabetic()
        && bytes[1..3] == *b":/"
        && !value.chars().any(char::is_control)
        && value[3..].split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with(['.', ' '])
                && !part.contains(':')
        })
}

fn image_asset(asset: &Asset) -> bool {
    let parts: Vec<_> = asset.path.split('/').collect();
    if parts.len() != 3 || parts[0] != "code-images" || !hash(parts[1]) {
        return false;
    }
    let Some((name, extension)) = parts[2].rsplit_once('.') else {
        return false;
    };
    hash(name) && matches!(extension, "png" | "jpg" | "webp")
}

/// This is an additional scoped gate, not a replacement for registry, sealed
/// membership, SQLite schema, manifest hash or retained source-owner admission.
pub(super) fn scope_supported(manifest: &Manifest) -> bool {
    if manifest.scope != SCOPE
        || !manifest.issues.is_empty()
        || manifest.assets.is_empty()
        || manifest.assets.len() > 10000
        || manifest.dbs.len() != 1
        || manifest.dbs[0].store_id != musebench_core::storage::StoreId::Controller
    {
        return false;
    }
    let Some(references) = manifest.references.as_object() else {
        return false;
    };
    if references.len() != 6
        || ![
            "externalRoots",
            "sourceObjects",
            "codeImages",
            "workRevisions",
            "workAssets",
            "siteBundles",
        ]
        .iter()
        .all(|key| references.contains_key(*key))
        || ["workRevisions", "workAssets", "siteBundles"]
            .iter()
            .any(|key| references[*key].as_u64() != Some(0))
    {
        return false;
    }
    let Some(roots) = references["externalRoots"].as_array() else {
        return false;
    };
    let mut root_names = BTreeSet::new();
    if roots.is_empty()
        || roots.len() > 256
        || roots.iter().any(|root| {
            root.as_str()
                .is_none_or(|root| !dos_root(root) || !root_names.insert(spelling(Path::new(root))))
        })
    {
        return false;
    }
    let mut total = 0u64;
    let mut names = BTreeSet::new();
    let mut main = 0;
    let mut objects = 0u64;
    let mut images = 0u64;
    for asset in &manifest.assets {
        if !relative(&asset.path)
            || asset.destination != format!("data/{}", asset.path)
            || !names.insert(asset.path.to_ascii_lowercase())
            || !hash(&asset.sha256)
            || asset.disposition != "snapshot"
        {
            return false;
        }
        match asset.store_id.as_str() {
            "controller"
                if asset.path == "musebench.sqlite"
                    && asset.kind == "sqlite"
                    && asset.bytes >= 100
                    && asset.bytes <= MAX_CONTROLLER =>
            {
                main += 1;
                let db = &manifest.dbs[0];
                if db.sha256 != asset.sha256
                    || db.bytes != asset.bytes
                    || !hash(&db.ddl_fingerprint)
                {
                    return false;
                }
            }
            "source-objects"
                if asset.kind == "files"
                    && asset.path.strip_prefix("source-objects/")
                        == Some(asset.sha256.as_str()) =>
            {
                objects += 1;
                total = match total.checked_add(asset.bytes) {
                    Some(n) => n,
                    None => return false,
                };
            }
            "code-images" if asset.kind == "files" && image_asset(asset) => {
                images += 1;
                total = match total.checked_add(asset.bytes) {
                    Some(n) => n,
                    None => return false,
                };
            }
            _ => return false,
        }
    }
    main == 1
        && total <= MAX_CODE_ASSETS
        && references["sourceObjects"].as_u64() == Some(objects)
        && references["codeImages"].as_u64() == Some(images)
}

fn read_asset(review: &mut MigrationReview, asset: &Asset) -> Result<Vec<u8>> {
    review._reader.owner.verify()?;
    review._source.verify(&review._reader.owner)?;
    let bytes = review._reader.bytes(
        &review._source.directory().join(&asset.destination),
        asset.bytes,
    )?;
    if bytes.len() as u64 != asset.bytes || digest(&bytes) != asset.sha256 {
        return Err(StorageError("CORRUPT"));
    }
    Ok(bytes)
}

fn source_projects(review: &mut MigrationReview) -> Result<(Vec<u8>, Vec<CodeSourceProject>)> {
    if !scope_supported(&review.manifest) {
        return Err(StorageError("UNSUPPORTED"));
    }
    let main = review
        .manifest
        .assets
        .iter()
        .find(|asset| asset.path == "musebench.sqlite")
        .ok_or(StorageError("CORRUPT"))?
        .clone();
    let source = read_asset(review, &main)?;
    let projects = detached_code_projects(&source, review._reader.deadline)?;
    if projects.is_empty() {
        return Err(StorageError("UNSUPPORTED"));
    }
    let expected: BTreeSet<_> = projects
        .iter()
        .map(|project| spelling(Path::new(&project.source_root)))
        .collect();
    let observed: BTreeSet<_> = review.manifest.references["externalRoots"]
        .as_array()
        .ok_or(StorageError("CORRUPT"))?
        .iter()
        .map(|root| {
            root.as_str()
                .map(|root| spelling(Path::new(root)))
                .ok_or(StorageError("CORRUPT"))
        })
        .collect::<Result<_>>()?;
    if expected != observed
        || projects
            .iter()
            .any(|project| !dos_root(&project.source_root))
    {
        return Err(StorageError("UNSUPPORTED"));
    }
    Ok((source, projects))
}

fn recovered_relative(project_id: &str) -> String {
    format!("{MANAGED}/recovered-{}", digest(project_id.as_bytes()))
}

fn plan(
    review: &mut MigrationReview,
    destination_path: &Path,
    choice: CodeMigrationChoice,
) -> Result<CodeMigrationOutputs> {
    let destination = destination_path
        .to_str()
        .filter(|root| dos_root(root))
        .ok_or(StorageError("PATH_UNSAFE"))?;
    let (source, projects) = source_projects(review)?;
    let mappings: Vec<_> = projects
        .iter()
        .map(|project| CodeProjectRootMapping {
            project_id: project.project_id.clone(),
            source_root: project.source_root.clone(),
            // Cold navigation and scheduling bind the exact held Windows path.
            destination_root: format!(
                r"{}\{}", destination.replace('/', "\\"),
                recovered_relative(&project.project_id).replace('/', "\\")
            ),
        })
        .collect();
    let assets: BTreeMap<_, _> = review
        .manifest
        .assets
        .iter()
        .filter(|asset| asset.store_id != "controller")
        .map(|asset| (asset.path.clone(), asset.clone()))
        .collect();
    let inventory: Vec<_> = assets
        .values()
        .map(|asset| CodeAssetReceipt {
            path: asset.path.clone(),
            sha256: asset.sha256.clone(),
            bytes: asset.bytes,
        })
        .collect();
    let mut verified = BTreeMap::new();
    let deadline = review._reader.deadline;
    let candidate = prepare_detached_code(
        &source,
        choice,
        &mappings,
        &inventory,
        |receipt| {
            let asset = assets
                .get(&receipt.path)
                .filter(|asset| asset.sha256 == receipt.sha256 && asset.bytes == receipt.bytes)
                .ok_or(StorageError("CORRUPT"))?;
            let bytes = read_asset(review, asset)?;
            verified.insert(receipt.path.clone(), bytes.clone());
            Ok(bytes)
        },
        deadline,
    )?;
    let mut files = vec![MigrationOutputFile {
        root: "data",
        destination: "musebench.sqlite".into(),
        bytes: candidate.image().to_vec(),
        sha256: candidate.receipt.candidate_sha256.clone(),
    }];
    for receipt in &candidate.receipt.required_assets {
        files.push(MigrationOutputFile {
            root: "data",
            destination: receipt.path.clone(),
            sha256: receipt.sha256.clone(),
            bytes: verified
                .remove(&receipt.path)
                .ok_or(StorageError("CORRUPT"))?,
        });
    }
    for file in &candidate.draft_files {
        if !projects
            .iter()
            .any(|project| project.project_id == file.project_id)
        {
            return Err(StorageError("CORRUPT"));
        }
        files.push(MigrationOutputFile {
            root: "projects",
            destination: format!(
                "{}/{}",
                recovered_relative(&file.project_id),
                file.relative_path
            ),
            bytes: file.bytes().to_vec(),
            sha256: file.sha256.clone(),
        });
    }
    let mut directories = BTreeSet::new();
    // Explicit roots are required even when the project has no draft files.
    for project in &projects {
        directories.insert(("projects", MANAGED.to_owned()));
        directories.insert(("projects", recovered_relative(&project.project_id)));
    }
    let mut unique_files = BTreeMap::new();
    let mut output_bytes = 0u64;
    for file in files {
        if !relative(&file.destination) || digest(&file.bytes) != file.sha256 {
            return Err(StorageError("CORRUPT"));
        }
        // Same limits as the native parent's fixed output publisher. Refuse
        // before a journal or destination entry can be created.
        if file.bytes.len() > 16 * 1024 * 1024 {
            return Err(StorageError("UNSUPPORTED"));
        }
        output_bytes = output_bytes
            .checked_add(file.bytes.len() as u64)
            .filter(|n| *n <= 64 * 1024 * 1024)
            .ok_or(StorageError("UNSUPPORTED"))?;
        let key = (file.root, file.destination.to_ascii_lowercase());
        if let Some(previous) = unique_files.get(&key) {
            let previous: &MigrationOutputFile = previous;
            if previous.destination != file.destination
                || previous.sha256 != file.sha256
                || previous.bytes != file.bytes
            {
                return Err(StorageError("CONFLICT"));
            }
            continue;
        }
        let mut parent = Path::new(&file.destination).parent();
        while let Some(path) = parent.filter(|path| !path.as_os_str().is_empty()) {
            directories.insert((
                file.root,
                path.to_str()
                    .ok_or(StorageError("PATH_UNSAFE"))?
                    .replace('\\', "/"),
            ));
            parent = path.parent();
        }
        unique_files.insert(key, file);
    }
    if unique_files.len() > 10000 || directories.len() > 12000 {
        return Err(StorageError("UNSUPPORTED"));
    }
    // The publisher uses Windows filesystem semantics. Refuse ambiguous case
    // spellings and file/ancestor-directory collisions in the inert plan.
    let mut directory_names = BTreeMap::new();
    for (root, path) in &directories {
        let key = (*root, path.to_ascii_lowercase());
        if unique_files.contains_key(&key)
            || directory_names
                .insert(key, path)
                .is_some_and(|old| old != path)
        {
            return Err(StorageError("CONFLICT"));
        }
    }
    let mut receipt =
        serde_json::to_value(&candidate.receipt).map_err(|_| StorageError("INVALID"))?;
    receipt["sourceManifestSha256"] = Value::String(review.source_hash.clone());
    receipt["sourceGeneration"] = Value::String(review.manifest.source_generation.clone());
    receipt["sourceScope"] = Value::String(SCOPE.into());
    receipt["choiceId"] = Value::String(CHOICE.into());
    receipt["sourceProjectsDescriptive"] =
        serde_json::to_value(&projects).map_err(|_| StorageError("INVALID"))?;
    review._reader.bound()?;
    review._reader.owner.verify()?;
    review._source.verify(&review._reader.owner)?;
    Ok(CodeMigrationOutputs {
        eligible_schedule_templates: candidate.eligible_schedule_templates,
        files: unique_files.into_values().collect(),
        directories: directories
            .into_iter()
            .map(|(root, destination)| MigrationOutputDirectory { root, destination })
            .collect(),
        receipt,
    })
}

/// Whole-cohort choice: a controller can contain shared/imported conversations.
/// No per-project selection is offered without a separately proved extraction.
pub(super) fn choices(review: &mut MigrationReview) -> Result<Vec<LocalMigrationChoice>> {
    let preview = plan(
        review,
        Path::new("C:/MuseBench-detached-preview/projects"),
        CodeMigrationChoice::DetachedConversationsAndDrafts,
    )?;
    let mut descriptions = String::new();
    for project in preview.receipt["sourceProjectsDescriptive"]
        .as_array()
        .ok_or(StorageError("CORRUPT"))?
    {
        let name = project["name"].as_str().ok_or(StorageError("CORRUPT"))?;
        let id = project["projectId"]
            .as_str()
            .ok_or(StorageError("CORRUPT"))?;
        let root = project["sourceRoot"]
            .as_str()
            .ok_or(StorageError("CORRUPT"))?;
        descriptions.push_str(&format!(
            "\nProject: {name} ({id})\nPrevious root (descriptive only; absent): {root}"
        ));
        if descriptions.len() > 32768 {
            return Err(StorageError("UNSUPPORTED"));
        }
    }
    let imports = preview.receipt["importedConversations"].as_u64().ok_or(StorageError("CORRUPT"))?;
    let attachments = preview.receipt["importedAttachmentCount"].as_u64().unwrap_or(0);
    let bytes = preview.receipt["importedAttachmentBytes"].as_u64().unwrap_or(0);
    let import_detail = if imports == 0 { String::new() } else {
        format!(" Includes {imports} imported chats with {attachments} verified archived attachments ({bytes} bytes). These files stay inside the imported chats. Original export archives and files omitted during import stay behind.")
    };
    let recovered = preview.receipt["recoveredJournalFiles"].as_u64().unwrap_or(0);
    let journal_detail = match recovered {
        0 => String::new(),
        1 => " One journal attachment includes verified text from its saved project snapshot.".into(),
        n => format!(" {n} journal attachments include verified text from their saved project snapshots."),
    };
    let omissions = &preview.receipt["journalOmissions"];
    let omission_detail = if omissions.is_null() {
        String::new()
    } else {
        let count = |key: &str| omissions[key].as_u64().unwrap_or(0);
        format!(" Journal attachments kept as labels only: {} invalid references, {} missing snapshots, {} mismatched snapshots, {} unsafe content, {} over limits. Each count includes all attachments in a message when any one fails verification.",
            count("invalidReference"), count("missingSnapshot"), count("snapshotMismatch"),
            count("unsafeContent"), count("limit"))
    };
    let mut offered = vec![LocalMigrationChoice { id: CHOICE.into(), label: "Code conversations and drafts (detached)".into(),
        required_ids: Vec::new(),
        detail: format!("{} projects, {} chats, {} history messages and {} saved drafts. Preserves IDs and verified referenced attachments.{import_detail}{journal_detail}{omission_detail} Creates fresh managed project roots. Previous workspace files and Git state are absent. Only captured current and parked draft files are restored to project folders. Some historical file labels may not include recovered content; inspect attachments before relying on them. Prior checks are stale. Sessions, schedules and approvals cannot resume.{}",
            preview.receipt["projects"], preview.receipt["tasks"], preview.receipt["historyRows"], preview.receipt["drafts"], descriptions) }];
    let eligible = preview.eligible_schedule_templates;
    let count = preview.receipt["omittedSchedules"].as_u64().ok_or(StorageError("CORRUPT"))?;
    if eligible > 0 {
        offered.push(LocalMigrationChoice {
            id: TEMPLATES.into(),
            required_ids: vec![CHOICE.to_owned()],
            label: format!("Paused Code schedule templates ({eligible})"),
            detail: format!("{eligible} of {count} schedules can be copied to their recovered projects. Active jobs and unmatched schedules are omitted.\n\nTemplates keep the prompt, title, proposed time, recurrence, attempt limit, reasoning and budget. They start with no next run or folder authorization. The model resets to default, approval to Ask and full access to off. Run history and prior permissions stay behind.\n\nOpen Scheduled chats in the recovered project, review the folder, then save a future time. Enabling requires a separate review."),
        });
    }
    Ok(offered)
}

impl LocalMigrationSourceReview {
    /// Existing callers that select every historical store never implicitly
    /// add this option. The native chooser offers it as a separate decision.
    pub fn offer_schedule_templates(&mut self) {
        if let Some(choice) = self.template_offer.take() {
            self.choices.push(choice);
        }
    }
}

pub(super) fn selects_templates(ids: &[String]) -> bool {
    matches!(ids, [one, two] if (one == CHOICE && two == TEMPLATES) || (one == TEMPLATES && two == CHOICE))
}

pub(super) fn verify_template_plan(plan: &LocalMigrationReceipt) -> Result<()> {
    let count = plan.code_receipt.as_ref().and_then(|r| r.get("pausedScheduleTemplates"));
    if count.is_none() && !plan.selected_ids.iter().any(|id| id == TEMPLATES) {
        return Ok(());
    }
    let code = plan.code_receipt.as_ref().ok_or(StorageError("CORRUPT"))?;
    let templates = count.and_then(Value::as_u64).ok_or(StorageError("CORRUPT"))?;
    let omitted = code["omittedSchedules"].as_u64().ok_or(StorageError("CORRUPT"))?;
    if !selects_templates(&plan.selected_ids)
        || !(1..=50).contains(&templates) || omitted > 50 - templates
        || code["choiceId"] != CHOICE || code["sourceScope"] != SCOPE
        || code["sourceManifestSha256"] != plan.source_manifest_sha256
        || code["sourceGeneration"] != plan.source_generation
        || !plan.files.iter().any(|file| file.root == "data" && file.destination == "musebench.sqlite"
            && code["candidateSha256"] == file.sha256)
    {
        return Err(StorageError("CORRUPT"));
    }
    Ok(())
}

/// Derive the exact DOS spelling from the leased projects root before publication.
#[cfg(windows)]
pub(super) fn build(
    review: &mut MigrationReview,
    destination: &MigrationDestination,
    selected_ids: &[String],
) -> Result<CodeMigrationOutputs> {
    let choice = if selects_templates(selected_ids) {
        CodeMigrationChoice::DetachedConversationsDraftsAndPausedTemplates
    } else if selected_ids.len() == 1 && selected_ids[0] == CHOICE {
        CodeMigrationChoice::DetachedConversationsAndDrafts
    } else {
        return Err(StorageError("INVALID"));
    };
    destination
        .revalidate()
        .map_err(|_| StorageError("STALE_OWNER"))?;
    destination
        .require_empty_for_migration()
        .map_err(|_| StorageError("CONFLICT"))?;
    let outputs = plan(review, &super::held_projects_path(destination)?, choice)?;
    if selects_templates(selected_ids) && outputs.receipt["pausedScheduleTemplates"] == 0 {
        return Err(StorageError("UNSUPPORTED"));
    }
    for directory in &outputs.directories {
        if destination
            .migration_directory_identity_at(
                migration_root(directory.root)?,
                &directory.destination,
            )
            .map_err(|_| StorageError("PATH_UNSAFE"))?
            .is_some()
        {
            return Err(StorageError("CONFLICT"));
        }
    }
    destination
        .revalidate()
        .map_err(|_| StorageError("STALE_OWNER"))?;
    Ok(outputs)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_scope_is_closed_and_external_names_are_descriptive() {
        let db_hash = "a".repeat(64);
        let mut manifest: Manifest = serde_json::from_value(serde_json::json!({
            "schemaVersion":1,"transactionId":"fixture","scope":SCOPE,"registryFingerprint":"b".repeat(64),
            "sourceGeneration":"abc","stageDirectory":"C:/fixture/stage",
            "dbs":[{"storeId":"controller","ddlFingerprint":"c".repeat(64),"sha256":db_hash,"bytes":4096,"tableCounts":[]}],
            "assets":[{"path":"musebench.sqlite","destination":"data/musebench.sqlite","sha256":db_hash,
                "bytes":4096,"storeId":"controller","kind":"sqlite","disposition":"snapshot"}],"issues":[],
            "references":{"sourceObjects":0,"codeImages":0,"workRevisions":0,"workAssets":0,"siteBundles":0,
                "externalRoots":["C:/missing-original-project"]}
        })).unwrap();
        assert!(scope_supported(&manifest));
        manifest.references["externalRoots"] = serde_json::json!(["C:/missing/../foreign"]);
        assert!(!scope_supported(&manifest));
        manifest.references["externalRoots"] = serde_json::json!(["C:/missing-original-project"]);
        manifest.references["ambient"] = Value::Bool(true);
        assert!(!scope_supported(&manifest));
        manifest
            .references
            .as_object_mut()
            .unwrap()
            .remove("ambient");
        manifest.assets[0].destination = "data/foreign.sqlite".into();
        assert!(!scope_supported(&manifest));
    }
    #[test]
    fn roots_and_recovered_names_are_fixed() {
        assert!(dos_root("C:/profile/projects"));
        for value in [
            "C:relative",
            "//server/share",
            "\\\\?\\C:\\profile",
            "C:/profile/",
            "C:/profile/../other",
            "C:/profile ",
            "C:/a:stream",
        ] {
            assert!(!dos_root(value), "{value}");
        }
        assert_eq!(recovered_relative("same-id"), recovered_relative("same-id"));
        assert_ne!(
            recovered_relative("same-id"),
            recovered_relative("other-id")
        );
        assert!(relative(&recovered_relative("../../untrusted-id")));
    }
}
