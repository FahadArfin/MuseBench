use super::*;

pub(super) const SCOPE: &str = "portable-local-finance-v1";
pub(super) const SELECT: &str = "finance-local";
const ASSET: &str = "finance-local.mbfe";
const LEDGER: &str = "finance/finance.bin";
const STATEMENTS: &str = "finance/disconnected-statements.mbfe";
const MARKER: &str = ".ordinary-finance-owner.json";

pub(super) fn source_path(selected: &Path) -> PathBuf {
    match selected
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("MuseBench-Finance-"))
        .filter(|stage| id(stage))
    {
        Some(stage) => selected.join("stages").join(stage),
        None => selected.to_owned(),
    }
}
pub(super) fn scope_supported(manifest: &Manifest) -> bool {
    let [asset] = manifest.assets.as_slice() else {
        return false;
    };
    manifest.dbs.is_empty()
        && manifest.issues.is_empty()
        && manifest.references == json!({"externalRoots":[]})
        && id(&manifest.transaction_id)
        && manifest.transaction_id == manifest.source_generation
        && asset.path == ASSET
        && asset.destination == format!("data/{ASSET}")
        && asset.store_id == "finance-local-export"
        && asset.kind == "encrypted"
        && asset.disposition == "explicit-export"
        && (43..=16 * 1024 * 1024).contains(&asset.bytes)
}

#[cfg(windows)]
use crate::ordinary_profile::OrdinaryFinanceOwner;
#[cfg(windows)]
use crate::protection::{SecretPurpose, open_ordinary_record, seal_ordinary_record};
#[cfg(windows)]
use zeroize::Zeroizing;

#[cfg(windows)]
pub(crate) fn portable_finance_manifest(id:&str,stage:&Path,cipher:&[u8])->Result<Vec<u8>>{
    if id.len()!=32 || !id.bytes().all(|v|v.is_ascii_hexdigit()&&!v.is_ascii_uppercase()) || !(43..=16*1024*1024).contains(&cipher.len()){return Err(StorageError("INVALID"));}
    let asset=json!({"path":ASSET,"destination":format!("data/{ASSET}"),"bytes":cipher.len(),"sha256":digest(cipher),"storeId":"finance-local-export","kind":"encrypted","disposition":"explicit-export"});
    serde_json::to_vec(&json!({"schemaVersion":1,"transactionId":id,"scope":SCOPE,"registryFingerprint":digest(REGISTRY.as_bytes()),"sourceGeneration":id,
        "stageDirectory":stage.to_str().ok_or(StorageError("PATH_UNSAFE"))?,"dbs":[],"issues":[],"references":{"externalRoots":[]},"assets":[asset]})).map_err(|_|StorageError("INVALID"))
}

// The inventory accepts integer-valued floating-point JSON spellings, but
// native Finance reads require an actual unsigned JSON integer revision. Do
// not publish a transfer that the destination cannot reopen reliably.
fn compatible_ledger_revision(ledger: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Revision { revision: u64 }
    serde_json::from_slice::<Revision>(ledger).is_ok_and(|v| v.revision <= 9_007_199_254_740_991)
}

#[cfg(test)]
#[test]
fn finance_transfer_rejects_revisions_native_reader_cannot_reopen() {
    for revision in ["0", "1", "9007199254740991"] {
        let ledger = format!(r#"{{"revision":{revision}}}"#);
        assert!(compatible_ledger_revision(ledger.as_bytes()), "{revision}");
    }
    for revision in ["-1", "1.0", "1e0", "1.0000000000000001", "9007199254740992", "null"] {
        let ledger = format!(r#"{{"revision":{revision}}}"#);
        assert!(!compatible_ledger_revision(ledger.as_bytes()), "{revision}");
    }
    assert!(!compatible_ledger_revision(br#"{"revision":1,"revision":2}"#));
}

#[cfg(windows)]
struct Reviewed {
    ledger: Zeroizing<Vec<u8>>,
    counts: Value,
    statements: Option<(Zeroizing<Vec<u8>>, Value)>,
}
#[cfg(windows)]
fn review_ledger(review: &mut MigrationReview) -> Result<Reviewed> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Transfer<'a> {
        format: &'a str,
        stage_id: &'a str,
        #[serde(borrow)]
        ledger: &'a serde_json::value::RawValue,
        #[serde(default, borrow)]
        statements: Option<&'a serde_json::value::RawValue>,
    }
    if review.manifest.scope != SCOPE || !scope_supported(&review.manifest) {
        return Err(StorageError("UNSUPPORTED"));
    }
    let asset = &review.manifest.assets[0];
    review._reader.owner.verify()?;
    review._source.verify(&review._reader.owner)?;
    let mut cipher = Zeroizing::new(review._reader.bytes(
        &review._source.directory().join(&asset.destination),
        16 * 1024 * 1024,
    )?);
    if cipher.len() as u64 != asset.bytes || digest(&cipher) != asset.sha256 {
        return Err(StorageError("CORRUPT"));
    }
    let plain = open_ordinary_record(&mut cipher, SecretPurpose::Finance)
        .map_err(|_| StorageError("CORRUPT"))?;
    let record: Transfer<'_> =
        serde_json::from_slice(plain).map_err(|_| StorageError("CORRUPT"))?;
    if !matches!(
        (record.format, record.statements.is_some()),
        ("musebench-local-finance-transfer-v1", false)
            | ("musebench-local-finance-transfer-v2", true)
    ) || record.stage_id != review.manifest.transaction_id
        || review
            ._source
            .directory()
            .file_name()
            .and_then(|name| name.to_str())
            != Some(record.stage_id)
    {
        return Err(StorageError("CORRUPT"));
    }
    let ledger = record.ledger.get().as_bytes();
    if !compatible_ledger_revision(ledger) { return Err(StorageError("UNSUPPORTED")); }
    let counts =
        OrdinaryFinanceOwner::migration_counts(ledger).ok_or(StorageError("UNSUPPORTED"))?;
    let statements = record
        .statements
        .map(|value| {
            let bytes = value.get().as_bytes();
            let counts = OrdinaryFinanceOwner::migration_statement_counts(bytes)
                .ok_or(StorageError("UNSUPPORTED"))?;
            Ok::<_, StorageError>((Zeroizing::new(bytes.to_vec()), counts))
        })
        .transpose()?;
    if statements.is_none() && counts["sourceCount"] == 0 && counts["budgetCount"] == 0 {
        return Err(StorageError("UNSUPPORTED"));
    }
    Ok(Reviewed {
        ledger: Zeroizing::new(ledger.to_vec()),
        counts,
        statements,
    })
}
#[cfg(windows)]
pub(super) fn choice(review: &mut MigrationReview) -> Result<LocalMigrationChoice> {
    let reviewed = review_ledger(review)?;
    let counts = reviewed.counts;
    let archive=reviewed.statements.as_ref().map(|(_,counts)|format!(" Includes disconnected statements from {} saved institutions with {} accounts and {} transactions. Balance dates and pending status are retained as recorded.",counts["sourceCount"],counts["accountCount"],counts["transactionCount"])).unwrap_or_default();
    Ok(LocalMigrationChoice {
        id: SELECT.into(),
        required_ids: Vec::new(),
        label: if reviewed.statements.is_some() {
            "Finance data and disconnected statements"
        } else {
            "Local Finance imports and budgets"
        }
        .into(),
        detail: format!(
            "{} CSV sources, {} accounts, {} transactions and {} budgets. Imported account balances stay unknown. Connected accounts require a new sign-in.{archive}",
            counts["sourceCount"],
            counts["accountCount"],
            counts["transactionCount"],
            counts["budgetCount"]
        ),
    })
}

#[cfg(windows)]
pub(super) struct Output {
    pub(super) files: Vec<MigrationOutputFile>,
    local_hash: [u8; 32],
    statement_hash: Option<[u8; 32]>,
}
#[cfg(windows)]
fn reencrypt(mut plain: Zeroizing<Vec<u8>>, path: &str) -> Result<(MigrationOutputFile, [u8; 32])> {
    let hash = Sha256::digest(&plain).into();
    let bytes =
        seal_ordinary_record(&mut plain, SecretPurpose::Finance).map_err(|_| StorageError("IO"))?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err(StorageError("UNSUPPORTED"));
    }
    Ok((
        MigrationOutputFile {
            root: "data",
            destination: path.into(),
            sha256: digest(&bytes),
            bytes,
        },
        hash,
    ))
}
#[cfg(windows)]
pub(super) fn prepare(review: &mut MigrationReview) -> Result<Output> {
    let value = review_ledger(review)?;
    let (ledger, local_hash) = reencrypt(value.ledger, LEDGER)?;
    let mut files = vec![ledger];
    let mut statement_hash = None;
    if let Some((archive, _)) = value.statements {
        let (file, hash) = reencrypt(archive, STATEMENTS)?;
        files.push(file);
        statement_hash = Some(hash);
    }
    Ok(Output {
        files,
        local_hash,
        statement_hash,
    })
}
pub(super) fn verify_plan(plan: &LocalMigrationReceipt) -> Result<()> {
    if plan.selected_ids.iter().any(|id| id == SELECT)
        && (plan.selected_ids.as_slice() != [SELECT]
            || !(1..=2).contains(&plan.files.len())
            || plan.files[0].root != "data"
            || plan.files[0].destination != LEDGER
            || plan
                .files
                .get(1)
                .is_some_and(|f| f.root != "data" || f.destination != STATEMENTS)
            || plan
                .files
                .iter()
                .any(|f| !(43..=16 * 1024 * 1024).contains(&f.bytes))
            || plan.planned_directories != [("data".into(), "finance".into())]
            || plan.work_receipt.is_some()
            || plan.code_receipt.is_some())
    {
        return Err(StorageError("CORRUPT"));
    }
    Ok(())
}
pub(super) fn verify_commit(
    plan: &LocalMigrationReceipt,
    committed: &LocalMigrationReceipt,
) -> Result<()> {
    verify_plan(plan)?;
    let (marker, files) = committed
        .files
        .split_last()
        .ok_or(StorageError("CORRUPT"))?;
    let [directory] = committed.directories.as_slice() else {
        return Err(StorageError("CORRUPT"));
    };
    if files.len() != plan.files.len()
        || files.iter().zip(&plan.files).any(|(c, p)| {
            c.root != p.root
                || c.destination != p.destination
                || c.sha256 != p.sha256
                || c.bytes != p.bytes
        })
        || marker.root != "data"
        || marker.destination != MARKER
        || !(1..=1024).contains(&marker.bytes)
        || directory.root != "data"
        || directory.destination != "finance"
        || committed.work_receipt.is_some()
    {
        return Err(StorageError("CORRUPT"));
    }
    Ok(())
}

#[cfg(windows)]
fn owner_marker(destination: &MigrationDestination, identity: &str) -> Result<MigrationOutputFile> {
    let dir_intent = migration_directory_intent(destination, "data", "finance")?
        .ok_or(StorageError("CONFLICT"))?;
    if dir_intent.identity != identity {
        return Err(StorageError("CONFLICT"));
    }
    let bytes = OrdinaryFinanceOwner::migration_marker(destination, identity)
        .map_err(|_| StorageError("CONFLICT"))?;
    Ok(MigrationOutputFile {
        root: "data",
        destination: MARKER.into(),
        sha256: digest(&bytes),
        bytes,
    })
}

#[cfg(windows)]
pub(super) fn publish(
    destination: &MigrationDestination,
    output: Output,
) -> Result<MigrationPublishedOutputs> {
    let directory = MigrationOutputDirectory {
        root: "data",
        destination: "finance".into(),
    };
    let mut inventory = publish_migration_outputs(destination, &[], &[directory])?;
    let [dir] = inventory.directories.as_slice() else {
        return Err(StorageError("CONFLICT"));
    };
    let marker = owner_marker(destination, &dir.identity)?;
    let mut all = output.files;
    all.push(marker);
    let files = publish_migration_outputs(destination, &all, &[])?;
    if let Some(hash) = output.statement_hash {
        OrdinaryFinanceOwner::verify_migration_statements(destination, &hash)
            .map_err(|_| StorageError("CORRUPT"))?;
    }
    OrdinaryFinanceOwner::verify_migration_ledger(destination, &output.local_hash)
        .map_err(|_| StorageError("CORRUPT"))?;
    inventory.files = files.files;
    Ok(inventory)
}

// The owner marker is derived from the physical identity of the freshly
// journaled directory, so its digest is first knowable after that directory
// exists. Recover only this fixed file and only from its durable output intent.
#[cfg(windows)]
pub(super) fn recover_marker(
    plan: &mut LocalMigrationReceipt,
    destination: &MigrationDestination,
) -> Result<()> {
    if plan.selected_ids.as_slice() != [SELECT] {
        return Ok(());
    }
    if destination
        .migration_file_identity_at(MigrationRoot::Data, MARKER)
        .map_err(|_| StorageError("PATH_UNSAFE"))?
        .is_none()
    {
        return Ok(());
    }
    let dir = destination
        .migration_directory_identity_at(MigrationRoot::Data, "finance")
        .map_err(|_| StorageError("PATH_UNSAFE"))?
        .ok_or(StorageError("CONFLICT"))?;
    let marker = owner_marker(destination, &dir)?;
    let intent =
        migration_output_intent(destination, "data", MARKER)?.ok_or(StorageError("CONFLICT"))?;
    if intent.sha256 != marker.sha256 || intent.bytes != marker.bytes.len() as u64 {
        return Err(StorageError("CONFLICT"));
    }
    if plan.status == "prepared" {
        plan.files.push(LocalMigrationFileReceipt {
            root: "data".into(),
            destination: MARKER.into(),
            sha256: marker.sha256,
            bytes: intent.bytes,
            identity: None,
        });
    } else if !plan.files.iter().any(|f| {
        f.destination == MARKER
            && f.sha256 == marker.sha256
            && f.bytes == intent.bytes
            && f.identity.as_ref() == Some(&intent.identity)
    }) {
        return Err(StorageError("CONFLICT"));
    }
    Ok(())
}
