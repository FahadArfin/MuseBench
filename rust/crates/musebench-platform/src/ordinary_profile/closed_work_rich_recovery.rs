//! One replaceable protected draft per profile. No per-revision orphan files.
use super::*;
use crate::protection::{ProtectedBytes, ProtectionError, SecretProtector, SecretPurpose};
use base64::{Engine, engine::general_purpose::STANDARD};
use musebench_core::work::creative_edit::controls::document::fields::{Fields, rich::Draft};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, &'static str>;
const DOMAIN: &[u8] = b"MuseBench/WorkRich/v1\0";
const DOMAIN_V2: &[u8] = b"MuseBench/WorkRich/v2\0";
const OWNER_LIMIT: usize = 16 * 1024;
const BUSY: &str = "Local recovery is unavailable. Close other recovery sessions and try again.";
const PROTECTION_UNAVAILABLE: &str = "Windows protection is unavailable. The recovery copy remains untouched; save your draft and try again later.";
const STALE: &str = "The saved document or recovery copy changed. Reopen the original block.";
const INVALID: &str = "The local recovery copy could not be verified. It has been left untouched.";
const FULL: &str = "Recovery could not be confirmed. Save your draft before closing.";
type Digest32 = [u8; 32];

pub struct WorkRichRecovery {
    profile: [u8; 16],
    item: String,
    revision: u64,
    block: String,
    source: Digest32,
    snapshot: String,
    expected: Option<Digest32>,
    other: bool,
}

/// An inert, copy-only result from the exact historical document snapshot.
/// Equality includes the reviewed recovery envelope and historical pointer,
/// allowing a caller to re-read and compare immediately before copying.
#[derive(Clone, PartialEq, Eq)]
pub struct WorkHistoricalRecovery {
    pub revision: u64,
    pub block: String,
    pub text: String,
    pub label: String,
    pub url: String,
    identity: Digest32,
}
impl WorkHistoricalRecovery {
    pub(super) fn retained_plain(revision: u64, text: String, identity: Digest32) -> Self {
        Self { revision, block: String::new(), text, label: String::new(), url: String::new(), identity }
    }
}
fn digest(text: &str) -> Digest32 { Sha256::digest(text.as_bytes()).into() }

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerV2 {
    item: String,
    revision: u64,
    block: String,
    snapshot: String,
}

fn source_tag(item: &str, revision: u64, snapshot: &str, block: &str) -> Result<Digest32> {
    let binding = serde_json::to_vec(&(item, revision, snapshot, block)).map_err(|_| INVALID)?;
    Ok(Sha256::digest(binding).into())
}
impl OwnerV2 {
    fn tag(&self) -> Result<Digest32> {
        if self.item.is_empty() || self.item.len() > 4096 || self.item.contains('\0')
            || self.block.is_empty() || self.block.len() > 4096 || self.block.contains('\0')
            || self.revision > 9_007_199_254_740_991
            || self.snapshot.len() != 64 || !self.snapshot.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        { return Err(INVALID); }
        source_tag(&self.item, self.revision, &self.snapshot, &self.block)
    }
}

fn protect(profile: &[u8; 16], source: &Digest32, domain: &[u8], bytes: &[u8]) -> Result<String> {
    let mut plain = Zeroizing::new(Vec::with_capacity(domain.len() + 48 + bytes.len()));
    plain.extend_from_slice(domain);
    plain.extend_from_slice(profile);
    plain.extend_from_slice(source);
    plain.extend_from_slice(bytes);
    let envelope = SecretProtector::windows().protect(SecretPurpose::LocalProfile, &plain)
        .map_err(recovery_seal_error)?;
    let value = STANDARD.encode(envelope.envelope());
    if value.len() > 262_144 { return Err(FULL); }
    Ok(value)
}

#[cfg(test)]
fn seal(profile: &[u8; 16], source: &Digest32, bytes: &[u8]) -> Result<String> {
    protect(profile, source, DOMAIN, bytes)
}

fn seal_v2(profile: &[u8; 16], source: &Digest32, owner: &OwnerV2, bytes: &[u8]) -> Result<String> {
    if &owner.tag()? != source { return Err(INVALID); }
    let header = Zeroizing::new(serde_json::to_vec(owner).map_err(|_| INVALID)?);
    if header.len() > OWNER_LIMIT || bytes.len() > 192 * 1024 { return Err(FULL); }
    let mut plain = Zeroizing::new(Vec::with_capacity(4 + header.len() + bytes.len()));
    plain.extend_from_slice(&(header.len() as u32).to_le_bytes());
    plain.extend_from_slice(&header);
    plain.extend_from_slice(bytes);
    protect(profile, source, DOMAIN_V2, &plain)
}

fn recovery_seal_error(error: ProtectionError) -> &'static str {
    match error {
        ProtectionError::Unavailable => PROTECTION_UNAVAILABLE,
        ProtectionError::Denied => BUSY,
    }
}
fn recovery_open_error(error: ProtectionError) -> &'static str {
    match error {
        ProtectionError::Unavailable => PROTECTION_UNAVAILABLE,
        ProtectionError::Denied => INVALID,
    }
}

fn open<T>(text: &str, profile: &[u8; 16],
    read: impl FnOnce(&[u8], Option<&OwnerV2>, &[u8]) -> Result<T>,
) -> Result<T> {
    if text.len() > 262_144 { return Err(INVALID); }
    let envelope = STANDARD.decode(text).map_err(|_| INVALID)?;
    let secret = SecretProtector::windows()
        .unprotect(SecretPurpose::LocalProfile, &ProtectedBytes::from_envelope(envelope))
        .map_err(recovery_open_error)?;
    let exposed = secret.expose();
    let (plain, v2) = if let Some(plain) = exposed.strip_prefix(DOMAIN_V2) {
        (plain, true)
    } else {
        (exposed.strip_prefix(DOMAIN).ok_or(INVALID)?, false)
    };
    let plain = plain.strip_prefix(profile.as_slice()).filter(|b| b.len() > 32).ok_or(INVALID)?;
    let (tag, payload) = plain.split_at(32);
    if !v2 { return read(tag, None, payload); }
    let header = u32::from_le_bytes(payload.get(..4).ok_or(INVALID)?.try_into().map_err(|_| INVALID)?) as usize;
    if header > OWNER_LIMIT { return Err(INVALID); }
    let owner: OwnerV2 = serde_json::from_slice(payload.get(4..4+header).ok_or(INVALID)?).map_err(|_| INVALID)?;
    let bytes = payload.get(4+header..).filter(|b| !b.is_empty() && b.len() <= 192 * 1024).ok_or(INVALID)?;
    if owner.tag()?.as_slice() != tag { return Err(INVALID); }
    read(tag, Some(&owner), bytes)
}
impl OrdinaryWorkLibrary {
    fn recovery_profile(&self) -> Result<[u8; 16]> {
        self.roots.revalidate().map_err(|_| STALE)?;
        let id = self.roots.handles.directories[0].facts.identity;
        let mut profile = [0u8; 16];
        profile[..8].copy_from_slice(&id.volume.to_le_bytes());
        profile[8..].copy_from_slice(&id.file.to_le_bytes());
        Ok(profile)
    }

    fn rich_source(&self, item: &str, revision: u64, block: &str) -> Result<(Digest32, &Fields)> {
        let view = self.viewed.as_ref().filter(|v| !self.write_unknown && v.id == item
            && v.revision == revision).ok_or(STALE)?;
        let fields = &view.controls.document.as_ref().ok_or(STALE)?.blocks.iter()
            .find(|b| b.id == block && matches!(b.kind.as_str(), "paragraph" | "heading" | "list"))
            .ok_or(STALE)?.fields;
        let manifest = self.manifest_file().map_err(|_| STALE)?.ok_or(STALE)?;
        if self.catalog.as_ref().ok_or(STALE)?.hash != <Digest32>::from(Sha256::digest(&manifest.bytes)) {
            return Err(STALE);
        }
        let key = format!("{:x}", Sha256::digest(item));
        let pointer = self.file(&format!("work/documents/{key}/revisions.json"), 2 * 1024 * 1024)
            .map_err(|_| STALE)?;
        let head = saved_library::head(&pointer.bytes, item)
            .filter(|head| head.revision == revision && head.sha256 == view.hash).ok_or(STALE)?;
        self.roots.with_saved_document_snapshot(item, revision, &view.hash, head.bytes, |_| Some(()))
            .map_err(|_| STALE)?.ok_or(STALE)?;
        let binding = serde_json::to_vec(&(item, revision, &view.hash, block)).map_err(|_| STALE)?;
        Ok((Sha256::digest(binding).into(), fields))
    }

    /// Recover text only from a historical revision issued by the current
    /// version review. Do not change the document, encrypted copy, selection,
    /// or revision pointer. Never search any other item or profile.
    pub fn historical_recovery_text(
        &self, id: &str, head: u64, revision: u64,
    ) -> Result<Option<WorkHistoricalRecovery>> {
        if self.write_unknown || revision >= head { return Err(STALE); }
        let profile = self.recovery_profile()?;
        let scope = self.current_revision(id, head).map_err(|_| STALE)?;
        if scope.kind != "document" { return Err(STALE); }
        let snapshot = self.historical_file(id, &scope, revision).map_err(|_| STALE)?;
        let hash = format!("{:x}", Sha256::digest(&snapshot.bytes));

        let store = DictationRecoveryStore::open(self.roots.profile.clone()).map_err(|_| BUSY)?;
        let observed = store.read_work_rich().map_err(|_| BUSY)?;
        let Some(text) = observed.text() else { return Ok(None); };
        let expected = digest(text);
        let candidate = open(text, &profile, |tag, owner, bytes| {
            // Reproduce the normalized fields used by the original editor.
            // Only this held historical snapshot participates in matching.
            let raw: serde_json::Value = serde_json::from_slice(&snapshot.bytes).map_err(|_| INVALID)?;
            let document = musebench_core::work::validate_work_document(&raw).map_err(|_| INVALID)?;
            let blocks = document["data"]["blocks"].as_array().ok_or(INVALID)?;
            let mut matched = None;
            for (index, block) in blocks.iter().enumerate() {
                if !matches!(block["type"].as_str(), Some("paragraph" | "heading" | "list")) { continue; }
                let block_id = block["id"].as_str().ok_or(INVALID)?;
                let binding = serde_json::to_vec(&(id, revision, &hash, block_id)).map_err(|_| INVALID)?;
                let source: Digest32 = Sha256::digest(binding).into();
                if source.as_slice() == tag {
                    if matched.replace((index, block_id)).is_some() { return Err(INVALID); }
                }
            }
            let Some((index, block_id)) = matched else { return Ok(None); };
            let page = musebench_core::work::creative_edit::controls::document::Document::read(
                &document["data"], index / 10,
            ).ok_or(INVALID)?;
            let fields = &page.blocks.iter().find(|block| block.id == block_id)
                .ok_or(INVALID)?.fields;
            let (draft, label, url) = if let Some(owner) = owner {
                if owner.item != id || owner.revision != revision || owner.snapshot != hash || owner.block != block_id {
                    return Err(INVALID);
                }
                Draft::recover_v2(block_id, Some(fields), bytes)?
            } else { Draft::recover(fields, bytes)? };
            let text = draft.plain_text(&draft.text());
            let mut identity = Sha256::new();
            identity.update(expected);
            identity.update(scope.sha);
            identity.update(tag);
            Ok(Some(WorkHistoricalRecovery {
                revision, block: block_id.into(), text, label, url, identity: identity.finalize().into(),
            }))
        })?;
        if store.read_work_rich().map_err(|_| BUSY)?.text().map(digest) != Some(expected)
            || self.recovery_profile()? != profile {
            return Err(STALE);
        }
        Ok(candidate)
    }
    /// Read an authenticated v2 draft for this document even when its original
    /// source revision has been pruned. The current document remains held
    /// and unchanged; the retained block is never installed as a new head.
    pub fn retained_recovery_text(&self, id: &str, head: u64) -> Result<Option<WorkHistoricalRecovery>> {
        if self.write_unknown { return Err(STALE); }
        let profile = self.recovery_profile()?;
        let scope = self.current_revision(id, head).map_err(|_| STALE)?;
        if scope.kind != "document" { return Err(STALE); }
        let store = DictationRecoveryStore::open(self.roots.profile.clone()).map_err(|_| BUSY)?;
        let observed = store.read_work_rich().map_err(|_| BUSY)?;
        let Some(text) = observed.text() else { return Ok(None); };
        let expected = digest(text);
        let (candidate, legacy) = open(text, &profile, |tag, owner, bytes| {
            // V1 authenticates an opaque source digest, but contains no
            // recoverable item or block identity. Never disclose its text
            // against an unrelated or unverified source.
            let Some(owner) = owner else { return Ok((None, true)); };
            if owner.item != id || owner.revision >= head { return Ok((None, false)); }
            let pointer: serde_json::Value = serde_json::from_slice(&scope.pointer.bytes).map_err(|_| STALE)?;
            // If the original number still exists, do not treat a conflicting
            // hash as pruning. Only the authenticated original can qualify.
            if pointer["history"].as_array().ok_or(STALE)?.iter().any(|entry|
                entry["revision"].as_u64() == Some(owner.revision)
                && entry["hash"].as_str() != Some(owner.snapshot.as_str()))
            { return Err(STALE); }
            let (draft, label, url) = Draft::recover_v2(&owner.block, None, bytes)?;
            let mut identity = Sha256::new();
            identity.update(expected);
            identity.update(scope.sha);
            identity.update(tag);
            Ok((Some(WorkHistoricalRecovery {
                revision: owner.revision, block: owner.block.clone(),
                text: draft.plain_text(&draft.text()), label, url, identity: identity.finalize().into(),
            }), false))
        })?;
        if store.read_work_rich().map_err(|_| BUSY)?.text().map(digest) != Some(expected)
            || self.recovery_profile()? != profile
        { return Err(STALE); }
        if legacy {
            return Err("An older-format protected draft exists. Open its original project and use Review unsaved text from revision if that revision is listed, or reopen its original block if it is current. If the original revision was pruned, the copy cannot be verified for recovery. The protected copy has been preserved.");
        }
        Ok(candidate)
    }
    pub fn review_rich_recovery(&self, item: &str, revision: u64, block: &str) -> Result<WorkRichRecovery> {
        let profile = self.recovery_profile()?;
        let (source, _) = self.rich_source(item, revision, block)?;
        let store = DictationRecoveryStore::open(self.roots.profile.clone()).map_err(|_| BUSY)?;
        let observed = store.read_work_rich().map_err(|_| BUSY)?;
        let other = match observed.text() {
            Some(text) => open(text, &profile, |tag, _, _| Ok(tag != source.as_slice()))?,
            None => false,
        };
        Ok(WorkRichRecovery {
            profile, item: item.into(), revision, block: block.into(), source, other,
            snapshot: self.viewed.as_ref().ok_or(STALE)?.hash.clone(),
            expected: observed.text().map(digest),
        })
    }
}

impl WorkRichRecovery {
    pub fn occupied(&self) -> bool { self.expected.is_some() }
    pub fn other_source(&self) -> bool { self.other }

    fn check<'a>(&self, library: &'a OrdinaryWorkLibrary) -> Result<&'a Fields> {
        let (tag, fields) = library.rich_source(&self.item, self.revision, &self.block)?;
        if tag != self.source || library.recovery_profile()? != self.profile { return Err(STALE); }
        Ok(fields)
    }

    pub fn restore(&self, library: &OrdinaryWorkLibrary) -> Result<(Draft, String, String)> {
        let fields = self.check(library)?;
        let store = DictationRecoveryStore::open(library.roots.profile.clone()).map_err(|_| BUSY)?;
        let observed = store.read_work_rich().map_err(|_| BUSY)?;
        let text = observed.text().filter(|t| Some(digest(t)) == self.expected).ok_or(STALE)?;
        open(text, &self.profile, |tag, owner, bytes| {
            if self.other || tag != self.source.as_slice() { return Err(STALE); }
            if let Some(owner) = owner {
                if owner.item != self.item || owner.revision != self.revision || owner.snapshot != self.snapshot
                    || owner.block != self.block { return Err(INVALID); }
                Draft::recover_v2(&self.block, Some(fields), bytes)
            } else { Draft::recover(fields, bytes) }
        })
    }

    pub fn checkpoint(&mut self, library: &OrdinaryWorkLibrary, draft: &Draft,
        label: &str, url: &str) -> Result<bool>
    {
        if self.other || self.block != draft.id() { return Err(STALE); }
        let fields = self.check(library)?;
        let bytes = draft.recovery_bytes_v2(fields, label, url)?.map(Zeroizing::new);
        let owner = OwnerV2 { item:self.item.clone(), revision:self.revision, block:self.block.clone(), snapshot:self.snapshot.clone() };
        let next = bytes.as_ref().map(|b| seal_v2(&self.profile, &self.source, &owner, b)).transpose()?;
        self.replace(library, next.as_deref())?;
        Ok(self.occupied())
    }

    // Called on explicit dismissal or definite save success, including when
    // the saved head has already advanced. Only the reviewed bytes can go.
    pub fn clear(&mut self, library: &OrdinaryWorkLibrary) -> Result<()> {
        self.replace(library, None)?;
        self.other = false;
        Ok(())
    }

    fn replace(&mut self, library: &OrdinaryWorkLibrary, next: Option<&str>) -> Result<()> {
        if self.expected.is_none() && next.is_none() { return Ok(()); }
        if library.recovery_profile()? != self.profile { return Err(STALE); }
        let mut store = DictationRecoveryStore::open(library.roots.profile.clone()).map_err(|_| BUSY)?;
        let read = store.read_work_rich().map_err(|_| BUSY)?;
        if read.text().map(digest) != self.expected { return Err(STALE); }
        store.commit_target(&read, next).map_err(|_| FULL)?;
        self.expected = next.map(digest);
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn work_rich_recovery_sealed_profile_and_source_binding() {
    let sealed = seal(&[1; 16], &[2; 32], b"private block").unwrap();
    assert!(!sealed.contains("private block"));
    open(&sealed, &[1; 16], |tag, owner, bytes| {
        assert!(owner.is_none());
        assert_eq!(tag, &[2; 32]);
        assert_eq!(bytes, b"private block");
        Ok(())
    }).unwrap();
    assert!(open(&sealed, &[3; 16], |_, _, _| Ok(())).is_err());
    let mut corrupt = STANDARD.decode(&sealed).unwrap();
    *corrupt.last_mut().unwrap() ^= 1;
    assert!(open(&STANDARD.encode(corrupt), &[1; 16], |_, _, _| Ok(())).is_err());
}

#[cfg(test)]
#[test]
fn recovery_open_reports_provider_unavailability_separately() {
    assert_eq!(recovery_open_error(ProtectionError::Unavailable), PROTECTION_UNAVAILABLE);
    assert_eq!(recovery_open_error(ProtectionError::Denied), INVALID);
    assert_eq!(recovery_seal_error(ProtectionError::Unavailable), PROTECTION_UNAVAILABLE);
    assert_eq!(recovery_seal_error(ProtectionError::Denied), BUSY);
}
