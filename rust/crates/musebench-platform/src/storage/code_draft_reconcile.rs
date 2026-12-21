//! Detached partial draft selection; never a profile, pointer, or merge authority.
use super::*;
use serde_json::json;
#[path = "code_draft_resolve.rs"]
mod explicit;
pub use explicit::{prepare_draft_conflicts, DraftConflictReview, DraftConflict, DraftResolution};
#[derive(Default)]
pub(super) struct Inputs {
    pub collect: bool,
    pub matching_pointers: usize,
    pub blocked: bool,
    pub candidates: Vec<Branches>,
}
pub(super) struct Branches {
    pub original: code_draft_review::Rows,
    pub candidate: code_draft_review::Rows,
    pub original_hash: String,
    pub candidate_hash: String,
    pub sealed_hash: String,
}
struct Selection {
    selected: code_draft_review::Rows,
    decisions: Vec<Value>,
    deleted: usize,
    divergent: usize,
    edit_delete: usize,
    attachments: usize,
    withheld_display: usize,
}
fn select(
    base: &code_draft_review::Rows,
    left: &code_draft_review::Rows,
    right: &code_draft_review::Rows,
) -> Result<Selection> {
    let keys: BTreeSet<_> = base.keys().chain(left.keys()).chain(right.keys()).collect();
    if keys.len() > 10000 {
        return Err(StorageError("UNSUPPORTED"));
    }
    let mut result = Selection {
        selected: BTreeMap::new(),
        decisions: Vec::new(),
        deleted: 0,
        divergent: 0,
        edit_delete: 0,
        attachments: 0,
        withheld_display: 0,
    };
    for key in keys {
        let (b, l, r) = (base.get(key), left.get(key), right.get(key));
        let outcome = if [b, l, r].into_iter().flatten().any(|v| !v.text_only()) {
            result.attachments += 1;
            "withheld-attachments"
        } else {
            let choice = if l == r {
                Some(l)
            } else if l == b {
                Some(r)
            } else if r == b {
                Some(l)
            } else {
                None
            };
            match choice {
                Some(Some(draft)) => {
                    result.selected.insert(key.clone(), draft.clone());
                    "selected-text"
                }
                Some(None) => {
                    result.deleted += 1;
                    "unambiguous-deletion"
                }
                None if l.is_none() || r.is_none() => {
                    result.edit_delete += 1;
                    "withheld-edit-delete"
                }
                None => {
                    result.divergent += 1;
                    "withheld-divergent"
                }
            }
        };
        result
            .decisions
            .push(json!({"keySha256":digest(key.as_bytes()),"outcome":outcome}));
    }
    Ok(result)
}
fn database(rows: &code_draft_review::Rows, deadline: Instant) -> Result<Vec<u8>> {
    let mut db = rusqlite::Connection::open_in_memory().map_err(|_| StorageError("IO"))?;
    db.execute_batch(code_draft_review::DDL)
        .map_err(|_| StorageError("IO"))?;
    let mut bytes = 0usize;
    for (key, draft) in rows {
        if Instant::now() >= deadline {
            return Err(StorageError("UNSUPPORTED"));
        }
        let value = serde_json::to_string(&draft.stored()).map_err(|_| StorageError("INVALID"))?;
        bytes = bytes
            .checked_add(key.len() + value.len())
            .filter(|n| *n <= 8 * 1024 * 1024)
            .ok_or(StorageError("UNSUPPORTED"))?;
        db.execute(
            "INSERT INTO code_drafts(draft_key,json) VALUES(?,?)",
            [key.as_str(), value.as_str()],
        )
        .map_err(|_| StorageError("IO"))?;
    }
    if code_draft_review::read(&db, deadline).as_ref() != Some(rows) {
        return Err(StorageError("CORRUPT"));
    }
    let image = db
        .serialize("main")
        .map_err(|_| StorageError("IO"))?
        .to_vec();
    if image.len() > 16 * 1024 * 1024 {
        return Err(StorageError("UNSUPPORTED"));
    }
    Ok(image)
}
// All names are fixed literals inside this module; creation never replaces.
fn output(
    review: &mut MigrationReview,
    destination: &OwnedStagePath,
    name: &str,
    bytes: &[u8],
) -> Result<File> {
    review._reader.bound()?;
    destination.verify(&review._reader.owner)?;
    review._reader.pin(destination.directory())?;
    let path = destination.directory().join(name);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1).custom_flags(0x00200000);
    }
    // These checks bound admission to each operation. Filesystem calls
    // themselves remain synchronous and may outlast the deadline.
    review._reader.bound()?;
    let mut file = io(options.open(&path))?;
    review._reader.bound()?;
    io(file.write_all(bytes))?;
    review._reader.bound()?;
    io(file.sync_all())?;
    review._reader.bound()?;
    io(file.seek(SeekFrom::Start(0)))?;
    review._reader.bound()?;
    let mut readback = vec![0; bytes.len()];
    io(file.read_exact(&mut readback))?;
    review._reader.bound()?;
    if readback != bytes || io(file.metadata())?.len() != bytes.len() as u64 {
        return Err(StorageError("CORRUPT"));
    }
    review._reader.bound()?;
    review._source.verify(&review._reader.owner)?;
    destination.verify(&review._reader.owner)?;
    Ok(file)
}
/// Partial, offline result. The retained fixture/source/output ownership lasts
/// through the status dialog. Omitted rows are never a deletion instruction.
pub struct DraftReconciliation {
    text: String,
    _review: MigrationReview,
    _destination: OwnedStagePath,
    _outputs: Vec<File>,
}
impl DraftReconciliation {
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn directory(&self) -> &Path {
        self._destination.directory()
    }
}
pub fn reconcile_migration_drafts(selected: &Path) -> Result<DraftReconciliation> {
    let mut review = review_selected(selected, true, true)?;
    if !supported_rehearsal(&review.manifest)
        || review._reader.draft_reconciliation.blocked
        || review._reader.draft_reconciliation.matching_pointers != 1
        || review._reader.draft_reconciliation.candidates.len() != 1
    {
        return Err(StorageError("UNSUPPORTED"));
    }
    let base = review
        ._reader
        .sealed_code_drafts
        .as_ref()
        .ok_or(StorageError("UNSUPPORTED"))?;
    let branches = review
        ._reader
        .draft_reconciliation
        .candidates
        .pop()
        .ok_or(StorageError("UNSUPPORTED"))?;
    let selection = select(base, &branches.original, &branches.candidate)?;
    publish_selection(review, branches, selection, None)
}
fn publish_selection(mut review: MigrationReview, branches: Branches, selection: Selection, manual: Option<Value>) -> Result<DraftReconciliation> {
    let image = database(&selection.selected, review._reader.deadline)?;
    let withheld = selection.divergent + selection.edit_delete + selection.attachments + selection.withheld_display;
    let mut record_value=json!({
  "schemaVersion":1,"purpose":"MuseBench disposable draft reconciliation rehearsal",
  "status":if withheld==0 {"complete-text-selection"} else {"partial-withheld"},
  "profileUsable":false,"activationAllowed":false,"omissionsAreDeletionInstructions":false,
  "sourceManifestSha256":review.source_hash,
  "inputs":{"sealedSha256":branches.sealed_hash,"originalSha256":branches.original_hash,"candidateSha256":branches.candidate_hash},
  "output":{"file":"drafts.sqlite","sha256":digest(&image),"bytes":image.len(),"schema":"authoritative-code_drafts-table-only"},
  "counts":{"keys":selection.decisions.len(),"selected":selection.selected.len(),"unambiguousDeletions":selection.deleted,"withheldDivergent":selection.divergent,"withheldEditDelete":selection.edit_delete,"withheldAttachments":selection.attachments},
  "decisions":selection.decisions,
  "readback":"exact-bytes-and-authoritative-schema-row-parser","originalJsConsumerReadback":"not-run",
  "limitations":"Partial standalone table, not a profile. Owner references and cross-store compatibility unverified. Missing rows require manifest review; never sync this partial table into a live store."
 });
    if let Some(ref decisions) = manual {record_value["explicitReview"] = decisions.clone();}
    let record=serde_json::to_vec(&record_value).map_err(|_|StorageError("INVALID"))?;
    if record.len() > 2 * 1024 * 1024 {
        return Err(StorageError("UNSUPPORTED"));
    }
    review._reader.bound()?;
    review._reader.owner.verify()?;
    review._source.verify(&review._reader.owner)?;
    let destination = review._reader.owner.new_stage()?;
    let db_file = output(&mut review, &destination, "drafts.sqlite", &image)?;
    let partial = output(
        &mut review,
        &destination,
        ".draft-reconciliation.partial",
        &record,
    )?;
    drop(partial);
    publish_no_replace(
        &destination
            .directory()
            .join(".draft-reconciliation.partial"),
        &destination.directory().join("draft-reconciliation.json"),
    )?;
    if review._reader.bytes(
        &destination.directory().join("draft-reconciliation.json"),
        2 * 1024 * 1024,
    )? != record
    {
        return Err(StorageError("CORRUPT"));
    }
    review._reader.membership(
        destination.directory(),
        &BTreeSet::from(["drafts.sqlite".into(), "draft-reconciliation.json".into()]),
    )?;
    review._reader.owner.verify()?;
    review._source.verify(&review._reader.owner)?;
    destination.verify(&review._reader.owner)?;
    review._reader.bound()?;
    let guidance = if withheld == 0 {
        "Every input key has a decision in the manifest."
    } else {
        "This result is partial. Review the withheld rows in the decision manifest before reconciling either profile."
    };
    let mut text = format!(
        "Created a detached draft rehearsal.\n\nSelected text-only drafts — {}\nUnambiguous deletions — {}\n\nHeld for review\nDifferent edits — {}\nEdit versus deletion — {}\nAttachments — {}\n\n{}\n\nThe staging folder contains a standalone SQLite draft table and its decision manifest. Use it for offline inspection only. Both profiles and the active profile selection retain their previous contents.\n\n{}",
        selection.selected.len(), selection.deleted, selection.divergent,
        selection.edit_delete, selection.attachments, guidance, destination.directory().display(),
    );
    if let Some(ref decisions) = manual {
        text.push_str(&format!("\n\nExplicit local review — {} rows. Original choices — {}; candidate choices — {}; combined drafts — {}; explicit source-selected deletions — {}; left unresolved — {}; withheld by display limits — {}.\nUnresolved and unsupported rows are omitted, not deleted. No live merge was applied.",
            decisions["reviewed"],decisions["original"],decisions["candidate"],decisions["combined"],decisions["explicitDeletions"],decisions["unresolved"],decisions["withheldDisplay"]));
    }
    Ok(DraftReconciliation {
        text,
        _review: review,
        _destination: destination,
        _outputs: vec![db_file],
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn rows(items: &[(&str, &str)]) -> code_draft_review::Rows {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(code_draft_review::DDL).unwrap();
        for (key, text) in items {
            db.execute("INSERT INTO code_drafts VALUES(?,?)", [*key, *text])
                .unwrap();
        }
        code_draft_review::read(&db, Instant::now() + Duration::from_secs(2)).unwrap()
    }
    #[test]
    fn reconciliation_keeps_conflicts_distinct_from_deletions() {
        let base = rows(&[
            ("unchanged", r#"{"text":"base"}"#),
            ("left", r#"{"text":"base"}"#),
            ("right", r#"{"text":"base"}"#),
            ("same", r#"{"text":"base"}"#),
            ("conflict", r#"{"text":"base"}"#),
            ("edit-delete", r#"{"text":"base"}"#),
            ("delete", r#"{"text":"base"}"#),
            ("attachment", r#"{"text":"base","images":[{}]}"#),
        ]);
        let left = rows(&[
            ("unchanged", r#"{"text":"base"}"#),
            ("left", r#"{"text":"left"}"#),
            ("right", r#"{"text":"base"}"#),
            ("same", r#"{"text":"same"}"#),
            ("conflict", r#"{"text":"left"}"#),
            ("edit-delete", r#"{"text":"edit"}"#),
            ("attachment", r#"{"text":"base","images":[{}]}"#),
        ]);
        let right = rows(&[
            ("unchanged", r#"{"text":"base"}"#),
            ("left", r#"{"text":"base"}"#),
            ("right", r#"{"text":"right"}"#),
            ("same", r#"{"text":"same"}"#),
            ("conflict", r#"{"text":"right"}"#),
            ("delete", r#"{"text":"base"}"#),
            ("attachment", r#"{"text":"base","images":[{}]}"#),
            ("added", r#"{"text":"new","mode":"plan"}"#),
        ]);
        let result = select(&base, &left, &right).unwrap();
        assert_eq!(result.selected.len(), 5);
        assert_eq!(result.deleted, 1);
        assert_eq!(result.divergent, 1);
        assert_eq!(result.edit_delete, 1);
        assert_eq!(result.attachments, 1);
        assert_eq!(result.decisions.len(), 9);
        let image = database(&result.selected, Instant::now() + Duration::from_secs(2)).unwrap();
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        db.deserialize_read_exact("main", image.as_slice(), image.len(), true)
            .unwrap();
        assert!(
            code_draft_review::read(&db, Instant::now() + Duration::from_secs(2)).unwrap()
                == result.selected
        );
        assert!(!result.selected.contains_key("conflict"));
        assert!(!result.selected.contains_key("edit-delete"));
        assert!(!result.selected.contains_key("delete"));
        assert!(result
            .decisions
            .iter()
            .any(|v| v["outcome"] == "withheld-edit-delete"));
        assert!(result
            .decisions
            .iter()
            .any(|v| v["outcome"] == "unambiguous-deletion"));
    }
    struct Fixture {
        root: PathBuf, sealed_path: PathBuf, candidate_path: PathBuf, pointer_path: PathBuf,
        base: Vec<u8>, left: Vec<u8>, right: Vec<u8>, pointer_bytes: Vec<u8>,
    }
    fn with_fixture(check: impl FnOnce(Fixture)) {
        fixture_scope(|fixture| {
            check(fixture);
            false
        });
    }

    // The ignored chooser generator alone can retain a successfully prepared
    // fixture. Any panic, including a receipt collision, still runs cleanup.
    fn fixture_scope(check: impl FnOnce(Fixture) -> bool) {
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).unwrap();
        let root = std::env::temp_dir().join(format!(
            "mb-draft-reconcile-{}",
            random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(Option<PathBuf>);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                if let Some(root) = &self.0 { let _ = fs::remove_dir_all(root); }
            }
        }
        let mut cleanup = Cleanup(Some(root.clone()));
        fs::write(
            root.join("migration-fixture.json"),
            br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
        )
        .unwrap();
        let owner = Arc::new(
            ProfileLease::acquire(
                FixtureCapability::open(&root).unwrap(),
                super::super::super::LeaseMode::Snapshot,
            )
            .unwrap(),
        );
        let sealed = owner.new_stage().unwrap();
        let sealed_path = sealed.directory().to_path_buf();
        fs::create_dir(sealed_path.join("data")).unwrap();
        let mut candidate = JournalStage::new(owner.clone()).unwrap();
        candidate.directory("data").unwrap();
        candidate.directory("journal").unwrap();
        let candidate_path = candidate.path().to_path_buf();
        let mut pointer = JournalStage::new(owner.clone()).unwrap();
        pointer.directory("pointer-history").unwrap();
        let pointer_path = pointer.path().to_path_buf();
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL);CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL);CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL);CREATE TABLE baselines(task_id TEXT PRIMARY KEY,revision TEXT NOT NULL,json TEXT NOT NULL);CREATE TABLE checkpoints(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL);").unwrap();
        db.execute_batch(code_draft_review::DDL).unwrap();
        db.execute_batch(r#"INSERT INTO code_drafts VALUES('k','{"text":"base"}');INSERT INTO code_drafts VALUES('conflict','{"text":"base"}');"#).unwrap();
        let (ddl, counts) = schema(&db).unwrap();
        let base = db.serialize("main").unwrap().to_vec();
        fs::write(sealed_path.join("data/musebench.sqlite"), &base).unwrap();
        db.execute_batch(r#"UPDATE code_drafts SET json='{"text":"left"}';"#)
            .unwrap();
        let left = db.serialize("main").unwrap().to_vec();
        fs::write(root.join("musebench.sqlite"), &left).unwrap();
        db.execute_batch(r#"UPDATE code_drafts SET json='{"text":"base"}' WHERE draft_key='k';UPDATE code_drafts SET json='{"text":"right"}' WHERE draft_key='conflict';"#).unwrap();
        let right = db.serialize("main").unwrap().to_vec();
        fs::write(candidate_path.join("data/musebench.sqlite"), &right).unwrap();
        drop(db);
        let generation = owner.receipt().generation;
        let mut manifest = json!({"schemaVersion":1,"transactionId":"draft-reconcile-test","scope":"whole-profile-fixture","registryFingerprint":digest(REGISTRY.as_bytes()),"sourceGeneration":generation,"stageDirectory":sealed_path,"dbs":[{"storeId":"controller","ddlFingerprint":ddl,"sha256":digest(&base),"bytes":base.len(),"tableCounts":counts.iter().map(|(name,count)|json!({"name":name,"rowCount":count.to_string()})).collect::<Vec<_>>()}],"assets":[{"path":"musebench.sqlite","destination":"data/musebench.sqlite","sha256":digest(&base),"bytes":base.len(),"storeId":"controller","kind":"sqlite","disposition":"snapshot"}],"issues":[],"references":{}});
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        let source_hash = digest(&manifest_bytes);
        fs::write(sealed_path.join("snapshot-manifest.json"), &manifest_bytes).unwrap();
        manifest["stageDirectory"] = json!(candidate_path);
        fs::write(
            candidate_path.join("snapshot-manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let source_id = sealed_path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        let mut previous = None;
        for (sequence, state) in [
            "inventoried",
            "leased",
            "quiesced",
            "snapshotted",
            "validated",
            "migrated",
            "ready",
        ]
        .iter()
        .enumerate()
        {
            let journal = Journal {
                schema_version: 1,
                transaction_id: "draft-test".into(),
                source_generation: generation.clone(),
                source_manifest_sha256: source_hash.clone(),
                source_stage_id: source_id.clone(),
                predecessor_hash: previous,
                sequence,
                state: (*state).into(),
            };
            let bytes = serde_json::to_vec(&journal).unwrap();
            previous = Some(digest(&bytes));
            fs::write(
                candidate_path
                    .join("journal")
                    .join(format!("{sequence:04}-{state}.json")),
                bytes,
            )
            .unwrap();
        }
        let first = Pointer {
            schema_version: 1,
            generation: generation.clone(),
            profile_directory: root.to_str().unwrap().into(),
            previous_hash: None,
            transaction_id: None,
            source_generation: generation.clone(),
            source_manifest_sha256: source_hash.clone(),
        };
        let first_bytes = serde_json::to_vec(&first).unwrap();
        fs::write(
            pointer_path
                .join("pointer-history")
                .join(format!("{generation}.json")),
            &first_bytes,
        )
        .unwrap();
        let current = Pointer {
            schema_version: 1,
            generation: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
            profile_directory: candidate_path.join("data").to_str().unwrap().into(),
            previous_hash: Some(digest(&first_bytes)),
            transaction_id: Some("draft-test".into()),
            source_generation: generation,
            source_manifest_sha256: source_hash,
        };
        let pointer_bytes = serde_json::to_vec(&current).unwrap();
        fs::write(
            pointer_path.join("pointer-history/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.json"),
            &pointer_bytes,
        )
        .unwrap();
        fs::write(pointer_path.join("profile-pointer.json"), &pointer_bytes).unwrap();
        drop(pointer);
        drop(candidate);
        drop(sealed);
        drop(owner);
        if check(Fixture{root,sealed_path,candidate_path,pointer_path,base,left,right,pointer_bytes}) {
            cleanup.0 = None;
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Creates a disposable chooser fixture only with an explicit, new receipt path"]
    fn prepare_detached_draft_chooser_fixture() {
        use std::io::Write;
        use std::os::windows::fs::MetadataExt;
        use std::path::{Component, Path};
        let receipt = PathBuf::from(std::env::var_os("MUSE_DRAFT_FIXTURE_RECEIPT")
            .expect("Set MUSE_DRAFT_FIXTURE_RECEIPT to a new JSON file under E:/CodexBuilds"));
        let parent = Path::new("E:/CodexBuilds");
        assert!(receipt.is_absolute());
        let relative = receipt.strip_prefix(parent).expect("Receipt outside the fixture area");
        assert_eq!(relative.extension().and_then(|x| x.to_str()), Some("json"));
        for part in relative.components() {
            let Component::Normal(name) = part else { panic!("Invalid receipt component") };
            let name = name.to_str().unwrap();
            assert!(!name.contains(':') && !name.ends_with(['.', ' ']));
        }
        for dir in receipt.parent().unwrap().ancestors().take_while(|dir| dir.starts_with(parent)) {
            let metadata = fs::symlink_metadata(dir).unwrap();
            assert!(metadata.is_dir() && metadata.file_attributes() & 0x400 == 0);
        }
        assert!(!receipt.try_exists().unwrap());
        fixture_scope(|Fixture {root, sealed_path, candidate_path, pointer_path, ..}| {
            let original = root.join("musebench.sqlite");
            let candidate = candidate_path.join("data/musebench.sqlite");
            for (path, text) in [(&original, "first \u{1f600}\r\nbase"), (&candidate, "base\nlast \u{754c}\n")] {
                let db = rusqlite::Connection::open(path).unwrap();
                assert_eq!(db.execute("UPDATE code_drafts SET json=? WHERE draft_key='conflict'",
                    [json!({"text":text,"updatedAt":"before"}).to_string()]).unwrap(), 1);
                if path == &candidate {
                    assert_eq!(db.execute("DELETE FROM code_drafts WHERE draft_key='k'", []).unwrap(), 1);
                }
                db.close().unwrap();
            }
            let review = prepare_draft_conflicts(&sealed_path).unwrap();
            assert_eq!(review.conflicts().len(), 2);
            assert!(review.conflicts()[0].combined.is_some());
            assert!(review.conflicts()[1].candidate_deleted);
            drop(review);
            let source_hash = digest(&fs::read(sealed_path.join("snapshot-manifest.json")).unwrap());
            let bytes = serde_json::to_vec_pretty(&json!({
                "root":root, "sealedPath":sealed_path, "candidatePath":candidate_path,
                "pointerPath":pointer_path, "sourceHash":source_hash
            })).unwrap();
            let mut file = fs::OpenOptions::new().create_new(true).write(true).open(&receipt).unwrap();
            file.write_all(&bytes).unwrap();
            file.sync_all().unwrap();
            true
        });
    }
    #[test]
    fn detached_rehearsal_authenticates_three_images_and_preserves_pointer() {
        with_fixture(|Fixture{root,sealed_path,candidate_path,pointer_path,base,left,right,pointer_bytes}|{
        let result = reconcile_migration_drafts(&sealed_path).unwrap();
        let target = result.directory().to_path_buf();
        assert!(result.text().contains("Selected text-only drafts — 1"));
        assert!(result.text().contains("Different edits — 1"));
        let record: Value =
            serde_json::from_slice(&fs::read(target.join("draft-reconciliation.json")).unwrap())
                .unwrap();
        assert_eq!(record["status"], "partial-withheld");
        assert_eq!(record["omissionsAreDeletionInstructions"], false);
        let bytes = fs::read(target.join("drafts.sqlite")).unwrap();
        assert_eq!(record["output"]["sha256"], digest(&bytes));
        let mut read = rusqlite::Connection::open_in_memory().unwrap();
        read.deserialize_read_exact("main", bytes.as_slice(), bytes.len(), true)
            .unwrap();
        let rows = code_draft_review::read(&read, Instant::now() + Duration::from_secs(2)).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows["k"].stored()["text"], "left");
        assert_eq!(fs::read(root.join("musebench.sqlite")).unwrap(), left);
        assert_eq!(
            fs::read(candidate_path.join("data/musebench.sqlite")).unwrap(),
            right
        );
        assert_eq!(
            fs::read(sealed_path.join("data/musebench.sqlite")).unwrap(),
            base
        );
        assert_eq!(
            fs::read(pointer_path.join("profile-pointer.json")).unwrap(),
            pointer_bytes
        );
        assert!(reconcile_migration_drafts(&sealed_path).is_err());
        drop(result);
        let next = reconcile_migration_drafts(&sealed_path).unwrap();
        assert_ne!(target, next.directory());
        drop(next);
        let owner = Arc::new(
            ProfileLease::acquire(
                FixtureCapability::open(&root).unwrap(),
                super::super::super::LeaseMode::Snapshot,
            )
            .unwrap(),
        );
        let mut duplicate = JournalStage::new(owner.clone()).unwrap();
        duplicate.directory("pointer-history").unwrap();
        fs::write(
            duplicate.path().join("profile-pointer.json"),
            &pointer_bytes,
        )
        .unwrap();
        for entry in fs::read_dir(pointer_path.join("pointer-history")).unwrap() {
            let entry = entry.unwrap();
            fs::write(
                duplicate
                    .path()
                    .join("pointer-history")
                    .join(entry.file_name()),
                fs::read(entry.path()).unwrap(),
            )
            .unwrap();
        }
        drop(duplicate);
        drop(owner);
        let count = fs::read_dir(root.join("stages")).unwrap().count();
        assert!(
            reconcile_migration_drafts(&sealed_path).is_err(),
            "two pointer observations cannot select an authority"
        );
        assert_eq!(fs::read_dir(root.join("stages")).unwrap().count(), count);
        });
    }
    #[test]
    fn combine_reviewed_lines_from_two_detached_images() {
        with_fixture(|Fixture {root, sealed_path, candidate_path, ..}| {
            let original = root.join("musebench.sqlite");
            let candidate = candidate_path.join("data/musebench.sqlite");
            for (path,text) in [(&original, "first 😀\r\nbase"), (&candidate, "base\nlast 界\n")] {
                let db = rusqlite::Connection::open(path).unwrap();
                assert_eq!(db.execute("UPDATE code_drafts SET json=? WHERE draft_key='conflict'",
                    [json!({"text":text,"updatedAt":"before"}).to_string()]).unwrap(),1);
            }
            let input = [fs::read(&original).unwrap(), fs::read(&candidate).unwrap()];
            let review = prepare_draft_conflicts(&sealed_path).unwrap();
            let mut choices = vec![DraftResolution::Unresolved; review.conflicts().len()];
            let i = review.conflicts().iter().position(|d| d.combined.is_some()).unwrap();
            let preview = review.conflicts()[i].combined.as_deref().unwrap();
            assert!(preview.contains("first") && preview.contains("last") && preview.contains("not stored"));
            choices[i] = DraftResolution::Combined;
            let result = review.resolve(&choices).unwrap();
            let manifest: Value = serde_json::from_slice(&fs::read(result.directory().join("draft-reconciliation.json")).unwrap()).unwrap();
            assert_eq!(manifest["explicitReview"]["combined"],1);
            assert_eq!(manifest["activationAllowed"],false);
            let bytes = fs::read(result.directory().join("drafts.sqlite")).unwrap();
            let mut db = rusqlite::Connection::open_in_memory().unwrap();
            db.deserialize_read_exact("main",bytes.as_slice(),bytes.len(),true).unwrap();
            let output = code_draft_review::read(&db, Instant::now()+Duration::from_secs(2)).unwrap();
            let draft = output["conflict"].stored();
            assert_eq!(draft["text"], "first 😀\r\nbase\nlast 界\n");
            assert!(draft.get("updatedAt").is_none());
            assert_eq!(input, [fs::read(original).unwrap(), fs::read(candidate).unwrap()]);
        });
    }

    #[test]
    fn explicit_choices_use_actual_images_preserve_timestamps_and_reject_stale_membership() {
        with_fixture(|Fixture{root,sealed_path,candidate_path,pointer_path,base,pointer_bytes,..}|{
            // Only this new disposable fixture is edited, before its review lease opens.
            let original_path=root.join("musebench.sqlite");
            let candidate_file=candidate_path.join("data/musebench.sqlite");
            let original_text="original draft\n\u{202e}hidden";
            let long_original="原é😀\n".repeat(1000);
            let long_candidate="ع界🚀\t".repeat(1024);
            for (path,text,long,stamp) in [
                (&original_path,original_text,&long_original,"2026-11-01T01:00:00Z"),
                (&candidate_file,"candidate draft",&long_candidate,"2026-11-02T01:00:00Z"),
            ] {
                let db=rusqlite::Connection::open(path).unwrap();
                db.execute("UPDATE code_drafts SET json=? WHERE draft_key='conflict'",[json!({"text":text,"updatedAt":stamp}).to_string()]).unwrap();
                db.execute("INSERT INTO code_drafts VALUES('long',?)",[json!({"text":long,"mode":"plan","updatedAt":stamp}).to_string()]).unwrap();
                db.execute("INSERT INTO code_drafts VALUES('overlong',?)",[json!({"text":format!("{}x", "界".repeat(4096)), "updatedAt":stamp}).to_string()]).unwrap();
                db.execute("INSERT INTO code_drafts VALUES('attachment',?)",[json!({"text":text,"files":[{"name":"unopened"}]}).to_string()]).unwrap();
                if path==&candidate_file {db.execute("DELETE FROM code_drafts WHERE draft_key='k'",[]).unwrap();}
                db.close().unwrap();
            }
            let original=fs::read(&original_path).unwrap();let candidate=fs::read(&candidate_file).unwrap();
            let review=prepare_draft_conflicts(&sealed_path).unwrap();
            assert_eq!(review.conflicts().len(),3);
            assert_eq!(review.withheld_conflicts(), (2, 0));
            assert!((1..=900).contains(&review.remaining_seconds()));
            assert!(review.conflicts()[0].original.contains("original draft"));
            assert!(review.conflicts()[0].original.contains("2026-11-01"));
            assert!(review.conflicts()[0].original.contains("\\u{202e}"));
            assert!(!review.conflicts()[0].original.contains('\u{202e}'));
            assert!(review.conflicts()[1].candidate_deleted);
            let long=&review.conflicts()[2];
            assert!(long.base.starts_with("ABSENT"));
            assert!(long.original.contains("4000 Unicode code points"));
            assert!(long.candidate.contains("4096 Unicode code points"));
            assert!(long.candidate.contains("5120 UTF-16 code units"));
            let escaped_candidate: String = long_candidate.chars().flat_map(char::escape_default).collect();
            assert!(long.candidate.contains(escaped_candidate.as_str()));
            assert!(long.candidate.contains("Mode: \"plan\""));
            let resolved=review.resolve(&[DraftResolution::Original,DraftResolution::DeleteCandidate,DraftResolution::Candidate]).unwrap();
            let record:Value=serde_json::from_slice(&fs::read(resolved.directory().join("draft-reconciliation.json")).unwrap()).unwrap();
            assert_eq!(record["explicitReview"]["explicitDeletions"],1);
            assert_eq!(record["explicitReview"]["withheldDisplay"],1);
            assert_eq!(record["counts"]["withheldAttachments"],1);
            assert!(record["decisions"].as_array().unwrap().iter().any(|d|d["outcome"]=="explicit-source-deletion"&&d["chosenSide"]=="candidate"));
            let bytes=fs::read(resolved.directory().join("drafts.sqlite")).unwrap();
            let mut db=rusqlite::Connection::open_in_memory().unwrap();db.deserialize_read_exact("main",bytes.as_slice(),bytes.len(),true).unwrap();
            let rows=code_draft_review::read(&db,Instant::now()+Duration::from_secs(2)).unwrap();
            assert_eq!(rows.len(),2);assert_eq!(rows["conflict"].stored()["text"],original_text);
            assert_eq!(rows["conflict"].stored()["updatedAt"],"2026-11-01T01:00:00Z");
            assert_eq!(rows["long"].stored()["text"],long_candidate);
            assert_eq!(rows["long"].stored()["mode"],"plan");
            assert_eq!(rows["long"].stored()["updatedAt"],"2026-11-02T01:00:00Z");
            let first_directory=resolved.directory().to_path_buf();drop(resolved);
            let review=prepare_draft_conflicts(&sealed_path).unwrap();
            let second=review.resolve(&[DraftResolution::Candidate,DraftResolution::Unresolved,DraftResolution::Original]).unwrap();
            let bytes=fs::read(second.directory().join("drafts.sqlite")).unwrap();
            let mut db=rusqlite::Connection::open_in_memory().unwrap();db.deserialize_read_exact("main",bytes.as_slice(),bytes.len(),true).unwrap();
            let rows=code_draft_review::read(&db,Instant::now()+Duration::from_secs(2)).unwrap();
            assert_eq!(rows.len(),2);assert_eq!(rows["conflict"].stored()["text"],"candidate draft");
            assert_eq!(rows["conflict"].stored()["updatedAt"],"2026-11-02T01:00:00Z");
            assert_eq!(rows["long"].stored()["text"],long_original);
            let second_record:Value=serde_json::from_slice(&fs::read(second.directory().join("draft-reconciliation.json")).unwrap()).unwrap();
            assert_eq!(second_record["explicitReview"]["unresolved"],1);
            assert!(second_record["decisions"].as_array().unwrap().iter().any(|d|d["outcome"]=="withheld-user-unresolved"));
            assert_eq!(fs::read(first_directory.join("draft-reconciliation.json")).unwrap(),serde_json::to_vec(&record).unwrap());
            drop(second);
            let review=prepare_draft_conflicts(&sealed_path).unwrap();
            let count=fs::read_dir(root.join("stages")).unwrap().count();
            assert!(review.resolve(&[DraftResolution::Original,DraftResolution::Candidate,DraftResolution::Unresolved]).is_err(),"absent source requires explicit deletion choice");
            assert_eq!(fs::read_dir(root.join("stages")).unwrap().count(),count);
            let review=prepare_draft_conflicts(&sealed_path).unwrap();
            // A new unowned stage is a real fixture namespace change during review.
            fs::create_dir(root.join("stages/eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee")).unwrap();
            let count=fs::read_dir(root.join("stages")).unwrap().count();
            assert!(review.resolve(&[DraftResolution::Original,DraftResolution::DeleteCandidate,DraftResolution::Candidate]).is_err());
            assert_eq!(fs::read_dir(root.join("stages")).unwrap().count(),count);
            assert_eq!(fs::read(original_path).unwrap(),original);assert_eq!(fs::read(candidate_file).unwrap(),candidate);
            assert_eq!(fs::read(sealed_path.join("data/musebench.sqlite")).unwrap(),base);
            assert_eq!(fs::read(pointer_path.join("profile-pointer.json")).unwrap(),pointer_bytes);
        });
    }
    #[test]
    fn reconciliation_timestamp_divergence_is_not_silently_chosen() {
        let base = rows(&[("k", r#"{"text":"base"}"#)]);
        let left = rows(&[("k", r#"{"text":"same","updatedAt":"left"}"#)]);
        let right = rows(&[("k", r#"{"text":"same","updatedAt":"right"}"#)]);
        let result = select(&base, &left, &right).unwrap();
        assert!(result.selected.is_empty());
        assert_eq!(result.divergent, 1);
    }
}
