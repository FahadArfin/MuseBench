use super::*;

pub(super) const LEGACY_SCOPE: &str = "portable-local-preferences-v1";
pub(super) const SCOPE: &str = "portable-local-preferences-v2";
pub(super) const REASONING_SCOPE: &str = "portable-local-preferences-v3";

pub(super) fn recognized(scope: &str) -> bool { matches!(scope, LEGACY_SCOPE | SCOPE | REASONING_SCOPE) }
pub(super) const SELECT: &str = "appearance-and-typing";
const SLOT: &str = "settings-local-storage.json";
const STORE: &str = "local-preferences-export";
const LIMIT: u64 = 2048;
const REASONING_VALUES: [&str; 8] = ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    #[serde(rename = "musebench.preferences.v1")]
    inner: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Preferences {
    theme: String,
    text_size: String,
    font: String,
    transcript_width: String,
    reduced_motion: bool,
    sidebar_collapsed: bool,
    enter_to_send: bool,
    show_predictions: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    auto_preview_files: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notify_completion: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notify_attention: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notification_sound: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_reasoning: Option<String>,
    enter_to_send_version: u8,
}

#[cfg(windows)]
pub(crate) fn portable_preferences_payload(source: &crate::ordinary_profile::OrdinaryAppearance, id: &str, stage: &Path, include_reasoning: bool) -> Result<(Vec<u8>, Vec<u8>)> {
    if !stage_id(id) || include_reasoning && !REASONING_VALUES.contains(&source.chat_defaults.reasoning.as_str()) { return Err(StorageError("INVALID")); }
    let preferences = Preferences {
        theme: source.theme.clone(), text_size: source.text_size.clone(), font: source.font.clone(),
        transcript_width: if source.wide_transcript {"wide"} else {"narrow"}.into(),
        reduced_motion: source.reduced_motion, sidebar_collapsed: source.sidebar_collapsed,
        enter_to_send: source.enter_to_send, show_predictions: source.show_predictions,
        auto_preview_files: Some(source.auto_preview_files), notify_completion: Some(source.notify_completion),
        notify_attention: Some(source.notify_attention), notification_sound: Some(source.notification_sound), default_reasoning: include_reasoning.then(|| source.chat_defaults.reasoning.clone()), enter_to_send_version: 1,
    };
    let inner = serde_json::to_string(&preferences).map_err(|_|StorageError("INVALID"))?;
    let data = serde_json::to_vec(&Envelope {inner}).map_err(|_|StorageError("INVALID"))?;
    let asset = json!({"path":SLOT, "destination":format!("data/{SLOT}"), "bytes":data.len(), "sha256":digest(&data),
        "storeId":STORE, "kind":"files", "disposition":"explicit-export"});
    let manifest = json!({"schemaVersion":1,"transactionId":id,"scope":if include_reasoning {REASONING_SCOPE} else {SCOPE},"registryFingerprint":digest(REGISTRY.as_bytes()),
        "sourceGeneration":id,"stageDirectory":stage.to_str().ok_or(StorageError("PATH_UNSAFE"))?,
        "dbs":[],"issues":[],"references":{"externalRoots":[]},"assets":[asset]});
    Ok((data,serde_json::to_vec(&manifest).map_err(|_|StorageError("INVALID"))?))
}

fn stage_id(s: &str) -> bool { s.len() == 32 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) }
pub(super) fn source_path(selected: &Path) -> PathBuf {
    if let Some(id) = selected.file_name().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix("MuseBench-Preferences-")).filter(|s| stage_id(s)) {
        selected.join("stages").join(id)
    } else { selected.to_owned() }
}
pub(super) fn registry() -> RegistryRow {
    RegistryRow { store_id:STORE.into(), kind:"files".into(), relative_paths:vec![SLOT.into()], disposition:"explicit-export".into() }
}
pub(super) fn supported(m: &Manifest) -> bool {
    let [a] = m.assets.as_slice() else { return false };
    recognized(&m.scope) && stage_id(&m.transaction_id) && m.source_generation == m.transaction_id
        && m.issues.is_empty() && m.dbs.is_empty() && m.references == json!({"externalRoots":[]})
        && a.store_id == STORE && a.path == SLOT && a.destination == format!("data/{SLOT}")
        && a.kind == "files" && a.disposition == "explicit-export" && (1..=LIMIT).contains(&a.bytes)
}
fn read(review: &mut MigrationReview) -> Result<(Preferences, Vec<u8>)> {
    if !supported(&review.manifest) { return Err(StorageError("UNSUPPORTED")); }
    review._reader.owner.verify()?;
    review._source.verify(&review._reader.owner)?;
    let asset = &review.manifest.assets[0];
    let bytes = review._reader.bytes(&review._source.directory().join(&asset.destination),LIMIT)?;
    if bytes.len() as u64 != asset.bytes || digest(&bytes) != asset.sha256 { return Err(StorageError("CORRUPT")); }
    decode_preferences(&bytes, &review.manifest.scope)
}
fn decode_preferences(bytes: &[u8], scope: &str) -> Result<(Preferences, Vec<u8>)> {
    if bytes.is_empty() || bytes.len() as u64 > LIMIT { return Err(StorageError("UNSUPPORTED")); }
    let wrapper: Envelope = serde_json::from_slice(bytes).map_err(|_| StorageError("UNSUPPORTED"))?;
    let p: Preferences = serde_json::from_str(&wrapper.inner).map_err(|_| StorageError("UNSUPPORTED"))?;
    if !matches!(p.theme.as_str(),"dark"|"light"|"system") || !matches!(p.text_size.as_str(),"small"|"medium"|"large")
        || !matches!(p.font.as_str(),"system"|"mono") || !matches!(p.transcript_width.as_str(),"narrow"|"wide")
        || ![p.auto_preview_files,p.notify_completion,p.notify_attention,p.notification_sound]
            .iter().all(|v|v.is_some() == matches!(scope, SCOPE | REASONING_SCOPE))
        || !recognized(scope) || p.default_reasoning.is_some() != (scope == REASONING_SCOPE)
        || p.default_reasoning.as_deref().is_some_and(|value| !REASONING_VALUES.contains(&value))
        || p.enter_to_send_version != 1 { return Err(StorageError("UNSUPPORTED")); }
    // Preserve valid original bytes. Formatting, object key order and JSON
    // escaping do not change the validated settings; the reviewed asset hash
    // binds these exact bytes through planning and publication.
    Ok((p, bytes.to_vec()))
}
pub(super) fn choice(review: &mut MigrationReview) -> Result<LocalMigrationChoice> {
    let (p,_) = read(review)?;
    let on = |yes| if yes { "on" } else { "off" };
    let mut detail = format!("Theme {}, text size {}, font {}, transcript width {}, reduced motion {}, collapsed sidebar {}, Enter to send {}, typing predictions {}.",
        p.theme,p.text_size,p.font,p.transcript_width,on(p.reduced_motion),on(p.sidebar_collapsed),on(p.enter_to_send),on(p.show_predictions));
    if let Some(reasoning) = &p.default_reasoning { detail.push_str(&format!(" Default new-chat reasoning {}.", reasoning)); }
    let label = match (p.auto_preview_files,p.notify_completion,p.notify_attention,p.notification_sound) {
        (Some(preview),Some(completion),Some(attention),Some(sound)) => {
            detail.push_str(&format!(" Automatic file previews {}, completion notifications {}, attention notifications {}, notification sound {}.",
                on(preview),on(completion),on(attention),on(sound)));
            "Local desktop preferences"
        }
        _ => "Appearance and typing preferences",
    };
    Ok(LocalMigrationChoice { id: SELECT.into(), label: label.into(), detail, required_ids: Vec::new() })
}
pub(super) fn output(review: &mut MigrationReview) -> Result<MigrationOutputFile> {
    let (_, bytes) = read(review)?;
    Ok(MigrationOutputFile {root:"data", destination:SLOT.into(), sha256:digest(&bytes), bytes})
}
pub(super) fn verify_plan(plan: &LocalMigrationReceipt) -> Result<()> {
    let selected=plan.selected_ids.iter().any(|id| id==SELECT);
    let slot=plan.files.iter().any(|row|row.root=="data" && row.destination==SLOT);
    if !selected && !slot { return Ok(()); }
    if !selected || plan.selected_ids.as_slice()!=[SELECT] || plan.files.len()!=1 || !slot
        || !(1..=LIMIT).contains(&plan.files[0].bytes) || !plan.planned_directories.is_empty()
        || plan.work_receipt.is_some() || plan.code_receipt.is_some() { return Err(StorageError("CORRUPT")); }
    Ok(())
}
pub(super) fn verify_source(review: &MigrationReview, receipt: &LocalMigrationReceipt) -> Result<()> {
    if !recognized(&review.manifest.scope) && !receipt.selected_ids.iter().any(|id| id==SELECT) { return Ok(()); }
    verify_plan(receipt)?;
    if !supported(&review.manifest) || receipt.selected_ids.as_slice()!=[SELECT] || receipt.files[0].bytes != review.manifest.assets[0].bytes
        || receipt.files[0].sha256 != review.manifest.assets[0].sha256 { return Err(StorageError("CORRUPT")); }
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
fn reasoning_transfer_is_explicit_strict_and_preserves_legacy() {
    assert_eq!(REASONING_VALUES, crate::ordinary_profile::NewChatDefaults::REASONING);
    let mut source = crate::ordinary_profile::OrdinaryAppearance::default();
    source.chat_defaults.reasoning = "low".into();
    source.chat_defaults.approval = "never".into();
    source.muse_predictions = true;
    let id = "0123456789abcdef0123456789abcdef";
    let stage = Path::new("C:/synthetic/stages/0123456789abcdef0123456789abcdef");
    let (v2, manifest2) = portable_preferences_payload(&source, id, stage, false).unwrap();
    let (v3, manifest3) = portable_preferences_payload(&source, id, stage, true).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&manifest2).unwrap()["scope"], SCOPE);
    assert_eq!(serde_json::from_slice::<Value>(&manifest3).unwrap()["scope"], REASONING_SCOPE);
    assert!(decode_preferences(&v2, SCOPE).unwrap().0.default_reasoning.is_none());
    assert_eq!(decode_preferences(&v3, REASONING_SCOPE).unwrap().0.default_reasoning.as_deref(), Some("low"));
    assert!(decode_preferences(&v3, SCOPE).is_err());
    assert!(decode_preferences(&v2, REASONING_SCOPE).is_err());
    let outer: Envelope = serde_json::from_slice(&v3).unwrap();
    let mut inner: Value = serde_json::from_str(&outer.inner).unwrap();
    assert!(inner.get("defaultApproval").is_none() && inner.get("musePredictions").is_none());
    inner["defaultReasoning"] = json!("invalid");
    let malformed = serde_json::to_vec(&Envelope { inner: inner.to_string() }).unwrap();
    assert!(decode_preferences(&malformed, REASONING_SCOPE).is_err());
    let legacy = br#"{"musebench.preferences.v1":"{\"theme\":\"dark\",\"textSize\":\"medium\",\"font\":\"system\",\"transcriptWidth\":\"narrow\",\"reducedMotion\":false,\"sidebarCollapsed\":false,\"enterToSend\":true,\"showPredictions\":true,\"enterToSendVersion\":1}"}"#;
    assert!(decode_preferences(legacy, LEGACY_SCOPE).is_ok());
}

#[cfg(test)]
#[test]
fn compatible_preferences_preserve_json_format_and_reject_ambiguous_fields() {
    let inner = r#"{ "showPredictions": true, "enterToSend": false, "sidebarCollapsed": false, "reducedMotion": false, "transcriptWidth": "wide", "font": "system", "textSize": "medium", "theme": "dark", "enterToSendVersion": 1 }"#;
    let bytes = format!("  {{ \"musebench.preferences.v1\": {} }}\n", serde_json::to_string(inner).unwrap());
    let (decoded, output) = decode_preferences(bytes.as_bytes(), LEGACY_SCOPE).unwrap();
    assert_eq!(decoded.transcript_width, "wide");
    assert_eq!(output, bytes.as_bytes());
    let duplicate = inner.replacen("\"theme\": \"dark\"", "\"theme\": \"dark\", \"theme\": \"light\"", 1);
    let duplicate = serde_json::to_vec(&Envelope { inner: duplicate }).unwrap();
    assert!(decode_preferences(&duplicate, LEGACY_SCOPE).is_err());
    let unknown = inner.replacen("\"theme\": \"dark\"", "\"theme\": \"dark\", \"unknown\": true", 1);
    let unknown = serde_json::to_vec(&Envelope { inner: unknown }).unwrap();
    assert!(decode_preferences(&unknown, LEGACY_SCOPE).is_err());
}
