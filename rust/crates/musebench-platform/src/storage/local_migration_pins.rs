//! Explicit portable Personal pin export; no provider session or credentials.
use super::*;

pub(super) const SCOPE: &str = "portable-personal-pins-v1";
pub(super) const SELECT: &str = "personal-pins";
const SLOT: &str = "meta-chat-pins.json";
const STORE: &str = "personal-pins-export";
const LIMIT: u64 = 2_000_000;

#[cfg(windows)]
fn validate_pins(bytes: &[u8]) -> Option<(usize, usize)> {
    crate::ordinary_profile::validate_portable_pins(bytes)
}
#[cfg(not(windows))]
fn validate_pins(_: &[u8]) -> Option<(usize, usize)> { None }

#[cfg(windows)]
pub(crate) fn portable_pins_payload(bytes: &[u8], id: &str, stage: &Path) -> Result<(Vec<u8>, Vec<u8>)> {
    if !stage_id(id) || bytes.is_empty() || bytes.len() as u64 > LIMIT
        || validate_pins(bytes).is_none() {
        return Err(StorageError("INVALID"));
    }
    let asset = json!({"path":SLOT,"destination":format!("data/{SLOT}"),"bytes":bytes.len(),
        "sha256":digest(bytes),"storeId":STORE,"kind":"files","disposition":"explicit-export"});
    let manifest = json!({"schemaVersion":1,"transactionId":id,"scope":SCOPE,
        "registryFingerprint":digest(REGISTRY.as_bytes()),"sourceGeneration":id,
        "stageDirectory":stage.to_str().ok_or(StorageError("PATH_UNSAFE"))?,
        "dbs":[],"issues":[],"references":{"externalRoots":[]},"assets":[asset]});
    Ok((bytes.to_vec(), serde_json::to_vec(&manifest).map_err(|_| StorageError("INVALID"))?))
}

pub(super) fn recognized(scope: &str) -> bool { scope == SCOPE }
fn stage_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
pub(super) fn source_path(selected: &Path) -> PathBuf {
    if let Some(id) = selected.file_name().and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("MuseBench-Personal-Pins-"))
        .filter(|s| stage_id(s)) {
        selected.join("stages").join(id)
    } else { selected.to_owned() }
}
pub(super) fn registry() -> RegistryRow {
    RegistryRow { store_id: STORE.into(), kind: "files".into(),
        relative_paths: vec![SLOT.into()], disposition: "explicit-export".into() }
}
pub(super) fn supported(m: &Manifest) -> bool {
    let [a] = m.assets.as_slice() else { return false };
    recognized(&m.scope) && stage_id(&m.transaction_id) && m.source_generation == m.transaction_id
        && m.issues.is_empty() && m.dbs.is_empty() && m.references == json!({"externalRoots":[]})
        && a.store_id == STORE && a.path == SLOT && a.destination == format!("data/{SLOT}")
        && a.kind == "files" && a.disposition == "explicit-export" && (1..=LIMIT).contains(&a.bytes)
}
fn read(review: &mut MigrationReview) -> Result<(Vec<u8>, usize, usize)> {
    if !supported(&review.manifest) { return Err(StorageError("UNSUPPORTED")); }
    review._reader.owner.verify()?;
    review._source.verify(&review._reader.owner)?;
    let asset = &review.manifest.assets[0];
    let bytes = review._reader.bytes(&review._source.directory().join(&asset.destination), LIMIT)?;
    if bytes.len() as u64 != asset.bytes || digest(&bytes) != asset.sha256 {
        return Err(StorageError("CORRUPT"));
    }
    let (accounts, rows) = validate_pins(&bytes)
        .ok_or(StorageError("UNSUPPORTED"))?;
    if accounts > 100 || rows > 10_000 { return Err(StorageError("UNSUPPORTED")); }
    Ok((bytes, accounts, rows))
}
pub(super) fn choice(review: &mut MigrationReview) -> Result<LocalMigrationChoice> {
    let (_, accounts, rows) = read(review)?;
    Ok(LocalMigrationChoice { id: SELECT.into(), label: "Personal chat pins".into(),
        detail: format!("{rows} saved pins across {accounts} accounts. Pins identify provider items; chat history, sign-ins and credentials are not included. Provider items may be unavailable until you sign in."),
        required_ids: Vec::new() })
}
pub(super) fn output(review: &mut MigrationReview) -> Result<MigrationOutputFile> {
    let (bytes, _, _) = read(review)?;
    Ok(MigrationOutputFile { root: "data", destination: SLOT.into(), sha256: digest(&bytes), bytes })
}
pub(super) fn verify_plan(plan: &LocalMigrationReceipt) -> Result<()> {
    let selected = plan.selected_ids.iter().any(|id| id == SELECT);
    let slot = plan.files.iter().any(|row| row.root == "data" && row.destination == SLOT);
    if !selected && !slot { return Ok(()); }
    if !selected || plan.selected_ids.as_slice() != [SELECT] || plan.files.len() != 1 || !slot
        || !(1..=LIMIT).contains(&plan.files[0].bytes) || !plan.planned_directories.is_empty()
        || plan.work_receipt.is_some() || plan.code_receipt.is_some() {
        return Err(StorageError("CORRUPT"));
    }
    Ok(())
}
pub(super) fn verify_source(review: &MigrationReview, receipt: &LocalMigrationReceipt) -> Result<()> {
    if !recognized(&review.manifest.scope) && !receipt.selected_ids.iter().any(|id| id == SELECT) { return Ok(()); }
    verify_plan(receipt)?;
    if !supported(&review.manifest) || receipt.selected_ids.as_slice() != [SELECT]
        || receipt.files[0].bytes != review.manifest.assets[0].bytes
        || receipt.files[0].sha256 != review.manifest.assets[0].sha256 {
        return Err(StorageError("CORRUPT"));
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn payload_preserves_bytes_and_binds_manifest() {
        let bytes = b"{ \"version\": 1, \"accounts\": {} }";
        let id = "0123456789abcdef0123456789abcdef";
        let (payload, raw) = portable_pins_payload(bytes, id, Path::new("C:/stage")).unwrap();
        assert_eq!(payload, bytes);
        let value: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(value["schemaVersion"], 1);
        assert_eq!(value["scope"], SCOPE);
        assert_eq!(value["transactionId"], id);
        assert_eq!(value["sourceGeneration"], id);
        assert_eq!(value["assets"][0]["sha256"], digest(bytes));
        assert_eq!(value["assets"][0]["bytes"], bytes.len());
        let manifest: Manifest = serde_json::from_slice(&raw).unwrap();
        assert!(supported(&manifest));
        let mut invalid = manifest.clone();
        invalid.assets[0].destination = "data/other.json".into();
        assert!(!supported(&invalid));
        invalid = manifest.clone();
        invalid.source_generation = "other".into();
        assert!(!supported(&invalid));
        assert!(portable_pins_payload(bytes, "bad-id", Path::new("C:/stage")).is_err());
        assert!(portable_pins_payload(br#"{"version":2,"accounts":{}}"#, id, Path::new("C:/stage")).is_err());
    }

    #[test]
    fn plan_requires_exclusive_owned_slot() {
        let mut plan = LocalMigrationReceipt {
            schema_version: 1, parts: vec![], status: "prepared".into(),
            source_snapshot: PathBuf::from("C:/snapshot"), source_generation: "g".into(),
            source_manifest_sha256: "a".repeat(64), destination_identity: "1:2".into(),
            selected_ids: vec![SELECT.into()], files: vec![LocalMigrationFileReceipt {
                root: "data".into(), destination: SLOT.into(), sha256: "b".repeat(64), bytes: 27, identity: None,
            }], directories: vec![], planned_directories: vec![], code_receipt: None, work_receipt: None,
        };
        assert!(verify_plan(&plan).is_ok());
        plan.files[0].destination = "other".into();
        assert!(verify_plan(&plan).is_err());
        plan.files[0].destination = SLOT.into();
        plan.selected_ids.push("other".into());
        assert!(verify_plan(&plan).is_err());
    }
}
