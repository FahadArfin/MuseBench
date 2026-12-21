//! Bounded, independently protected plain and layout Work draft records. Each is independent of
//! the rich-document record and has no authority to save a document revision.
use super::*;
use crate::protection::{ProtectedBytes, SecretProtector, SecretPurpose};
use base64::{Engine, engine::general_purpose::STANDARD};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, &'static str>;
type Digest32 = [u8; 32];

const DOMAIN: &[u8] = b"MuseBench/WorkPlain/v1\0";
const LAYOUT_DOMAIN: &[u8] = b"MuseBench/WorkLayout/v1\0";
const MAX_TEXT: usize = 128 * 1024;
const MAX_ORIGINAL: usize = 1024 * 1024;
const MAX_OWNER: usize = 16 * 1024;
const MAX_SEALED: usize = 262_144;
const BUSY: &str = "Local recovery is unavailable. Close other recovery sessions and try again.";
const STALE: &str = "The saved Work field or recovery copy changed. Reopen the original field.";
const INVALID: &str = "The local recovery copy could not be verified. It has been left untouched.";
const FULL: &str = "Recovery could not be confirmed. Save or copy your draft before closing.";

fn recovery_commit_error(error: super::super::dictation_recovery_store::RecoveryError) -> &'static str {
    use super::super::dictation_recovery_store::RecoveryError;
    match error {
        RecoveryError::Unavailable => BUSY,
        RecoveryError::Invalid => INVALID,
        RecoveryError::Conflict => STALE,
        RecoveryError::Unknown => FULL,
    }
}

fn valid_target(target: &str) -> bool {
    !target.is_empty() && target.len() <= 4096 && !target.chars().any(char::is_control)
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Owner {
    item: String,
    revision: u64,
    snapshot: String,
    target: String,
    original: Digest32,
}

impl Owner {
    fn tag(&self) -> Result<Digest32> {
        if self.item.is_empty() || self.item.len() > 4096 || self.item.contains('\0')
            || self.revision > 9_007_199_254_740_991
            || self.snapshot.len() != 64
            || !self.snapshot.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !valid_target(&self.target)
        {
            return Err(INVALID);
        }
        let encoded = Zeroizing::new(serde_json::to_vec(self).map_err(|_| INVALID)?);
        if encoded.len() > MAX_OWNER { return Err(INVALID); }
        Ok(Sha256::digest(&*encoded).into())
    }
}

fn digest(text: &str) -> Digest32 { Sha256::digest(text.as_bytes()).into() }

// An absent original number is allowed for text-only rescue after pruning.
// A retained number with a different hash is conflicting history, not pruning.
fn compatible_history(source: &Owner, pointer: &[u8]) -> Result<()> {
    let pointer: serde_json::Value = serde_json::from_slice(pointer).map_err(|_| STALE)?;
    if pointer["history"].as_array().ok_or(STALE)?.iter().any(|entry|
        entry["revision"].as_u64() == Some(source.revision)
            && entry["hash"].as_str() != Some(source.snapshot.as_str()))
    {
        return Err(STALE);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum RecoveryKind { Plain, Layout, ImagePrompt }

impl RecoveryKind {
    fn domain(self) -> &'static [u8] {
        match self { Self::Plain => DOMAIN, Self::Layout => LAYOUT_DOMAIN, Self::ImagePrompt => b"MuseBench/WorkImagePrompt/v1\0" }
    }
    fn read(self, store: &DictationRecoveryStore) -> Result<super::super::dictation_recovery_store::RecoveryRead> {
        match self {
            Self::Plain => store.read_work_plain(),
            Self::Layout => store.read_work_layout(),
            Self::ImagePrompt => store.read_work_image_prompt(),
        }.map_err(|_| BUSY)
    }
    fn validate(self, target: &str, text: &str) -> Result<()> {
        if matches!(self, Self::Plain) { return Ok(()); }
        if matches!(self, Self::ImagePrompt) {
            if target != "image-prompt" { return Err(INVALID); }
            return WorkImagePromptDraft::decode(text).map(|_| ());
        }
        validate_layout(target,text)
    }
}

#[derive(PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutPayload {
    inputs: Vec<String>,
    #[serde(rename="lockedAspect")]
    locked_aspect: serde_json::Value,
    #[serde(default)]
    image: Option<LayoutImage>,
}

#[derive(PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all="camelCase")]
struct LayoutImage {
    flip_x: bool,
    flip_y: bool,
    cover: bool,
    mask: u8,
}

// Retain raw input strings, including incomplete numeric entries. Restoring
// a checkpoint does not apply geometry or bypass the editor's save review.
fn validate_layout(target: &str, text: &str) -> Result<()> {
    if !valid_target(target) { return Err(INVALID); }
    if text.len() > MAX_TEXT { return Err(FULL); }
    let key: [String;3] = serde_json::from_str(target).map_err(|_| INVALID)?;
    if key.iter().any(|part| part.is_empty() || part.chars().any(char::is_control)) {
        return Err(INVALID);
    }
    let payload: LayoutPayload = serde_json::from_str(text).map_err(|_| INVALID)?;
    let count = match (key[0].as_str(), key[2].as_str()) {
        ("layer", _) if payload.image.is_none() && payload.locked_aspect.is_null() => 6,
        ("board", "dimensions") if payload.image.is_none() && payload.locked_aspect.is_boolean() => 2,
        ("board", "name" | "background" | "safeArea")
            if payload.image.is_none() && payload.locked_aspect.is_null() => 1,
        ("image", _) if payload.locked_aspect.is_null()
            && payload.image.as_ref().is_some_and(|flags|flags.mask<=2) => 7,
        _ => return Err(INVALID),
    };
    if payload.inputs.len() != count || payload.inputs.iter().any(|input| input.contains('\0')) {
        return Err(INVALID);
    }
    Ok(())
}

fn seal(kind: RecoveryKind, profile: &[u8; 16], owner: &Owner, text: &str) -> Result<String> {
    if text.len() > MAX_TEXT || digest(text) == owner.original { return Err(FULL); }
    kind.validate(&owner.target,text)?;
    let tag = owner.tag()?;
    let header = Zeroizing::new(serde_json::to_vec(owner).map_err(|_| INVALID)?);
    let mut plain = Zeroizing::new(Vec::with_capacity(kind.domain().len() + 52 + header.len() + text.len()));
    plain.extend_from_slice(kind.domain());
    plain.extend_from_slice(profile);
    plain.extend_from_slice(&tag);
    plain.extend_from_slice(&(header.len() as u32).to_le_bytes());
    plain.extend_from_slice(&header);
    plain.extend_from_slice(text.as_bytes());
    let envelope = SecretProtector::windows().protect(SecretPurpose::LocalProfile, &plain)
        .map_err(|_| BUSY)?;
    let encoded = STANDARD.encode(envelope.envelope());
    if encoded.len() > MAX_SEALED { return Err(FULL); }
    Ok(encoded)
}

/// All source metadata is authenticated inside the same encrypted envelope.
/// The empty edited text is valid when the original field was nonempty.
fn open<T>(kind: RecoveryKind, sealed: &str, profile: &[u8; 16],
    read: impl FnOnce(&Owner, &str) -> Result<T>,
) -> Result<T> {
    if sealed.is_empty() || sealed.len() > MAX_SEALED { return Err(INVALID); }
    let envelope = STANDARD.decode(sealed).map_err(|_| INVALID)?;
    let secret = SecretProtector::windows()
        .unprotect(SecretPurpose::LocalProfile, &ProtectedBytes::from_envelope(envelope))
        .map_err(|_| INVALID)?;
    let plain = secret.expose().strip_prefix(kind.domain()).ok_or(INVALID)?;
    let plain = plain.strip_prefix(profile.as_slice()).filter(|p| p.len() >= 36).ok_or(INVALID)?;
    let (tag, payload) = plain.split_at(32);
    let header_len = u32::from_le_bytes(payload.get(..4).ok_or(INVALID)?
        .try_into().map_err(|_| INVALID)?) as usize;
    if header_len > MAX_OWNER { return Err(INVALID); }
    let owner: Owner = serde_json::from_slice(payload.get(4..4 + header_len).ok_or(INVALID)?)
        .map_err(|_| INVALID)?;
    if owner.tag()?.as_slice() != tag { return Err(INVALID); }
    let bytes = payload.get(4 + header_len..).filter(|p| p.len() <= MAX_TEXT).ok_or(INVALID)?;
    let text = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
    if digest(text) == owner.original { return Err(INVALID); }
    kind.validate(&owner.target,text)?;
    read(&owner, text)
}

/// This reviewed owner cannot itself edit, select, or apply a Work revision.
/// The desktop issues the target key from its exact editor target identity and
/// keeps the original text/field metadata as part of its explicit review.
pub struct WorkPlainRecovery {
    kind: RecoveryKind,
    profile: [u8; 16],
    owner: Owner,
    expected: Option<Digest32>,
    other: bool,
}

impl OrdinaryWorkLibrary {
    fn plain_recovery_profile(&self) -> Result<[u8; 16]> {
        self.roots.revalidate().map_err(|_| STALE)?;
        let identity = self.roots.handles.directories[0].facts.identity;
        let mut profile = [0u8; 16];
        profile[..8].copy_from_slice(&identity.volume.to_le_bytes());
        profile[8..].copy_from_slice(&identity.file.to_le_bytes());
        Ok(profile)
    }

    fn plain_recovery_snapshot(&self, item: &str, revision: u64) -> Result<String> {
        let view = self.viewed.as_ref().filter(|view| !self.write_unknown
            && view.id == item && view.revision == revision).ok_or(STALE)?;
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
        Ok(view.hash.clone())
    }

    // Tie the layout field to the platform's currently admitted controls, not
    // just the editor-supplied key. The initial values mirror the native form.
    fn layout_initial(&self, item: &str, revision: u64, target: &str) -> Result<LayoutPayload> {
        if !valid_target(target) { return Err(INVALID); }
        let view = self.viewed.as_ref().filter(|view| !self.write_unknown
            && view.id == item && view.revision == revision).ok_or(STALE)?;
        let [kind,surface,field]: [String;3] = serde_json::from_str(target).map_err(|_| INVALID)?;
        let (inputs, locked_aspect, image) = match kind.as_str() {
            "layer" => {
                let geometry = view.controls.layers.iter().find(|layer|
                    layer.surface == surface && layer.id == field && !layer.locked)
                    .and_then(|layer| layer.geometry.as_ref()).ok_or(STALE)?;
                (geometry.0.iter().map(|value|value.to_string()).collect(),serde_json::Value::Null,None)
            }
            "image" => {
                let settings = view.controls.layers.iter().find(|layer|
                    layer.surface == surface && layer.id == field && layer.artboard
                    && !layer.locked && !layer.hidden)
                    .and_then(|layer|layer.image.as_ref()).filter(|settings|settings.valid()).ok_or(STALE)?;
                let flags = LayoutImage {
                    flip_x: settings.flip_x, flip_y: settings.flip_y,
                    cover: settings.cover, mask: settings.mask,
                };
                (settings.numbers.iter().map(|number|number.to_string()).collect(),
                    serde_json::Value::Null,Some(flags))
            }
            "board" => {
                let board = view.controls.boards.as_ref().filter(|board|board.active==surface)
                    .ok_or(STALE)?;
                match field.as_str() {
                    "dimensions" => (vec![board.width.to_string(),board.height.to_string()],
                        serde_json::Value::Bool(false),None),
                    "name" => (vec![board.choices.iter().find(|(id,_)|id==&surface)
                        .map(|(_,name)|name.clone()).unwrap_or_else(||"Artboard".into())],
                        serde_json::Value::Null,None),
                    "background" => (vec![board.background.clone()],serde_json::Value::Null,None),
                    "safeArea" => (vec![board.safe_area.filter(|value|*value>0.)
                        .unwrap_or(24.).to_string()],serde_json::Value::Null,None),
                    _ => return Err(INVALID),
                }
            }
            _ => return Err(INVALID),
        };
        Ok(LayoutPayload { inputs, locked_aspect, image })
    }
    /// Copy-only review of an earlier plain field without opening a field
    /// editor. A removed history entry does not erase the protected draft.
    pub fn retained_plain_recovery_text(&self, item: &str, head: u64)
        -> Result<Option<WorkHistoricalRecovery>> {
        if self.write_unknown { return Err(STALE); }
        let profile = self.plain_recovery_profile()?;
        let scope = self.current_revision(item,head).map_err(|_| STALE)?;
        let store = DictationRecoveryStore::open(self.roots.profile.clone()).map_err(|_| BUSY)?;
        let observed = RecoveryKind::Plain.read(&store)?;
        let Some(sealed) = observed.text() else { return Ok(None); };
        let expected = digest(sealed);
        let candidate = open(RecoveryKind::Plain,sealed,&profile,|source,text| {
            if source.item != item || source.revision >= head || text.is_empty() { return Ok(None); }
            compatible_history(source,&scope.pointer.bytes)?;
            let mut identity = Sha256::new();
            identity.update(DOMAIN);
            identity.update(expected);
            identity.update(scope.sha);
            identity.update(source.tag()?);
            Ok(Some(WorkHistoricalRecovery::retained_plain(
                source.revision,text.to_owned(),identity.finalize().into())))
        })?;
        if !store.matches_read(&observed).map_err(|_| BUSY)?
            || self.plain_recovery_profile()? != profile
        {
            return Err(STALE);
        }
        Ok(candidate)
    }

    /// Issue a review of the one plain-text checkpoint for the exact currently
    /// viewed saved item and revision. The target key must distinguish every
    /// editor field (including stable ids/offsets) within that saved snapshot.
    /// A different source is reported without exposing that source's content.
    pub fn review_plain_recovery(&self, item: &str, revision: u64, target_key: &str,
        original: &str,
    ) -> Result<WorkPlainRecovery> {
        self.review_field_recovery(RecoveryKind::Plain,item,revision,target_key,original)
    }

    pub fn review_layout_recovery(
        &self, item: &str, revision: u64, target_key: &str, original: &str,
    ) -> Result<WorkLayoutRecovery> {
        self.review_field_recovery(RecoveryKind::Layout,item,revision,target_key,original)
            .map(WorkLayoutRecovery)
    }

    fn review_field_recovery(
        &self, kind: RecoveryKind, item: &str, revision: u64, target_key: &str, original: &str,
    ) -> Result<WorkPlainRecovery> {
        if !valid_target(target_key) { return Err(INVALID); }
        if original.len() > MAX_ORIGINAL { return Err(FULL); }
        kind.validate(target_key,original)?;
        let profile = self.plain_recovery_profile()?;
        let snapshot = self.plain_recovery_snapshot(item, revision)?;
        if matches!(kind, RecoveryKind::Layout) {
            let submitted: LayoutPayload = serde_json::from_str(original).map_err(|_| INVALID)?;
            if self.layout_initial(item,revision,target_key)? != submitted {
                return Err(STALE);
            }
        }
        let owner = Owner { item: item.into(), revision, snapshot, target: target_key.into(),
            original: digest(original) };
        owner.tag()?;
        let store = DictationRecoveryStore::open(self.roots.profile.clone()).map_err(|_| BUSY)?;
        let observed = kind.read(&store)?;
        let other = match observed.text() {
            Some(text) => open(kind,text, &profile, |actual, _| Ok(actual != &owner))?,
            None => false,
        };
        if self.plain_recovery_profile()? != profile
            || self.plain_recovery_snapshot(item, revision)? != owner.snapshot
            || !store.matches_read(&observed).map_err(|_| BUSY)? {
            return Err(STALE);
        }
        Ok(WorkPlainRecovery { kind, profile, owner, expected: observed.text().map(digest), other })
    }
}

impl WorkPlainRecovery {
    pub fn occupied(&self) -> bool { self.expected.is_some() }
    pub fn other_source(&self) -> bool { self.other }

    fn check(&self, library: &OrdinaryWorkLibrary) -> Result<()> {
        if library.plain_recovery_profile()? != self.profile
            || library.plain_recovery_snapshot(&self.owner.item, self.owner.revision)? != self.owner.snapshot
        {
            return Err(STALE);
        }
        if matches!(self.kind, RecoveryKind::Layout) {
            library.layout_initial(&self.owner.item,self.owner.revision,&self.owner.target)?;
        }
        Ok(())
    }

    /// Return an inert string to the matching editor after the user reviews
    /// the recovery choice. Never exposes another field's encrypted text.
    pub fn restore(&self, library: &OrdinaryWorkLibrary) -> Result<String> {
        if self.other { return Err(STALE); }
        self.check(library)?;
        let store = DictationRecoveryStore::open(library.roots.profile.clone()).map_err(|_| BUSY)?;
        let observed = self.kind.read(&store)?;
        let sealed = observed.text().filter(|t| Some(digest(t)) == self.expected).ok_or(STALE)?;
        let text = open(self.kind,sealed, &self.profile, |actual, text| {
            if actual != &self.owner { return Err(STALE); }
            Ok(text.to_owned())
        })?;
        if !store.matches_read(&observed).map_err(|_| BUSY)? { return Err(STALE); }
        self.check(library)?;
        Ok(text)
    }

    /// Explicit text-only rescue after an unrelated save advanced this item.
    /// A historical copy never authorizes restore, checkpoint or revision writes.
    pub fn earlier_text_for_copy(&self, library: &OrdinaryWorkLibrary) -> Result<String> {
        if !self.other { return Err(STALE); }
        self.check(library)?;
        let scope = library.current_revision(&self.owner.item,self.owner.revision).map_err(|_| STALE)?;
        let store = DictationRecoveryStore::open(library.roots.profile.clone()).map_err(|_| BUSY)?;
        let observed = self.kind.read(&store)?;
        let sealed = observed.text().filter(|t| Some(digest(t)) == self.expected).ok_or(STALE)?;
        let copy = open(self.kind,sealed, &self.profile, |source, text| {
            if source.item != self.owner.item || source.revision >= self.owner.revision {
                return Err("No earlier draft belongs to this item. Open the original field to review it.");
            }
            compatible_history(source,&scope.pointer.bytes)?;
            if text.is_empty() { return Err("The earlier draft intentionally cleared the field. There is no text to copy."); }
            Ok(text.to_owned())
        })?;
        if !store.matches_read(&observed).map_err(|_| BUSY)? { return Err(STALE); }
        self.check(library)?;
        Ok(copy)
    }

    /// Replace only the reviewed matching slot. Oversize, uncertain and stale
    /// writes leave the caller's editor draft intact and never apply a revision.
    /// An unchanged text value clears this owner's checkpoint.
    pub fn checkpoint(&mut self, library: &OrdinaryWorkLibrary, text: &str) -> Result<bool> {
        if self.other { return Err(STALE); }
        self.check(library)?;
        if text.len() > MAX_TEXT { return Err(FULL); }
        let next = if digest(text) == self.owner.original { None }
            else { Some(seal(self.kind,&self.profile, &self.owner, text)?) };
        self.replace(library, next.as_deref())?;
        Ok(self.occupied())
    }

    /// Explicit discard or definite save only. The saved revision may have
    /// advanced, but the reviewed slot identity and profile must still match.
    pub fn clear(&mut self, library: &OrdinaryWorkLibrary) -> Result<()> {
        if self.other { return Err(STALE); }
        self.replace(library, None)
    }

    /// A different field's reviewed copy is never cleared by ordinary save
    /// or dismissal. Only an explicit user decision may discard that copy.
    pub fn discard_other(&mut self, library: &OrdinaryWorkLibrary) -> Result<()> {
        if !self.other { return Err(STALE); }
        self.check(library)?;
        self.replace(library, None)?;
        self.other = false;
        Ok(())
    }

    fn replace(&mut self, library: &OrdinaryWorkLibrary, next: Option<&str>) -> Result<()> {
        if library.plain_recovery_profile()? != self.profile { return Err(STALE); }
        let mut store = DictationRecoveryStore::open(library.roots.profile.clone()).map_err(|_| BUSY)?;
        let observed = self.kind.read(&store)?;
        if observed.text().map(digest) != self.expected { return Err(STALE); }
        if next.is_some() { self.check(library)?; }
        // Even a no-op must prove the reviewed absence is still current.
        // Otherwise an older empty ticket could report a newer draft cleared.
        if self.expected.is_none() && next.is_none() {
            if !store.matches_read(&observed).map_err(|_| BUSY)? { return Err(STALE); }
            return Ok(());
        }
        store.commit_target(&observed, next).map_err(recovery_commit_error)?;
        self.expected = next.map(digest);
        Ok(())
    }
}

/// One separately protected layout draft. This ticket cannot alter a saved
/// Work revision and never exposes another target's layout.
pub struct WorkLayoutRecovery(WorkPlainRecovery);

impl WorkLayoutRecovery {
    pub fn occupied(&self) -> bool { self.0.occupied() }
    pub fn other_source(&self) -> bool { self.0.other_source() }
    pub fn restore(&self, library: &OrdinaryWorkLibrary) -> Result<String> {
        self.0.restore(library)
    }
    pub fn checkpoint(&mut self, library: &OrdinaryWorkLibrary, text: &str) -> Result<bool> {
        self.0.checkpoint(library,text)
    }
    pub fn clear(&mut self, library: &OrdinaryWorkLibrary) -> Result<()> {
        self.0.clear(library)
    }
    pub fn discard_other(&mut self, library: &OrdinaryWorkLibrary) -> Result<()> {
        self.0.discard_other(library)
    }
}

/// An inert, locally recovered form. It carries neither request authorization
/// nor a provider connection. The PNG reference is only a managed ID and hash.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkImagePromptDraft {
    pub prompt: String,
    pub size: String,
    pub reference: Option<(String, String)>,
}

impl WorkImagePromptDraft {
    fn decode(text: &str) -> Result<Self> {
        if text.len() > 64 * 1024 { return Err(FULL); }
        let draft: Self = serde_json::from_str(text).map_err(|_| INVALID)?;
        if draft.prompt.encode_utf16().count() > 4000 || draft.prompt.contains('\0')
            || !matches!(draft.size.as_str(), "1024x1024" | "1536x1024" | "1024x1536"
                | "1792x1024" | "1024x1792")
            || draft.reference.as_ref().is_some_and(|(id, hash)| {
                !(1..=128).contains(&id.len())
                    || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'))
                    || hash.len()!=64
                    || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        {
            return Err(INVALID);
        }
        Ok(draft)
    }

    fn check_reference(&self, library: &OrdinaryWorkLibrary, item: &str) -> Result<Option<(HeldBytes,HeldBytes)>> {
        if let Some((id, hash)) = &self.reference {
            return library.verify_image_prompt_reference(item,id,hash).map(Some).map_err(|_| STALE);
        }
        Ok(None)
    }
}

pub struct WorkImagePromptRecovery(WorkPlainRecovery);

impl OrdinaryWorkLibrary {
    pub fn review_image_prompt_recovery(
        &self, item: &str, revision: u64,
    ) -> Result<WorkImagePromptRecovery> {
        self.review_field_recovery(RecoveryKind::ImagePrompt,item,revision,"image-prompt",
            r#"{"prompt":"","size":"1024x1024","reference":null}"#)
            .map(WorkImagePromptRecovery)
    }
}

impl WorkImagePromptRecovery {
    pub fn occupied(&self) -> bool { self.0.occupied() }
    pub fn other_source(&self) -> bool { self.0.other_source() }

    pub fn restore(&self, library: &OrdinaryWorkLibrary) -> Result<WorkImagePromptDraft> {
        let text = Zeroizing::new(self.0.restore(library)?);
        let draft = WorkImagePromptDraft::decode(&text)?;
        let _reference = draft.check_reference(library,&self.0.owner.item)?;
        self.0.check(library)?;
        Ok(draft)
    }

    /// Read sealed fields solely for a prompt-only review. The reference is
    /// unverified and may only be used to detect a change since review.
    pub fn restore_without_reference_check(&self, library: &OrdinaryWorkLibrary) -> Result<WorkImagePromptDraft> {
        let text = Zeroizing::new(self.0.restore(library)?);
        let draft = WorkImagePromptDraft::decode(&text)?;
        self.0.check(library)?;
        Ok(draft)
    }

    /// Explicitly copy only the prompt from a matching sealed form even if
    /// the managed reference was removed or its bytes no longer match.
    pub fn prompt_for_copy(&self, library: &OrdinaryWorkLibrary) -> Result<String> {
        let text = Zeroizing::new(self.0.restore(library)?);
        let draft = WorkImagePromptDraft::decode(&text)?;
        if draft.prompt.is_empty() { return Err("There is no prompt text to copy."); }
        Ok(draft.prompt)
    }

    pub fn earlier_text_for_copy(&self, library: &OrdinaryWorkLibrary) -> Result<String> {
        let text = Zeroizing::new(self.0.earlier_text_for_copy(library)?);
        let draft = WorkImagePromptDraft::decode(&text)?;
        if draft.prompt.is_empty() { return Err("There is no earlier prompt text to copy."); }
        Ok(draft.prompt)
    }

    /// Check the same source and history constraints as copy, without retaining
    /// the prompt. The actual copy must still revalidate the reviewed record.
    pub fn earlier_copy_available(&self, library: &OrdinaryWorkLibrary) -> bool {
        self.earlier_text_for_copy(library).map(Zeroizing::new).is_ok()
    }

    pub fn checkpoint(&mut self, library: &OrdinaryWorkLibrary, prompt: &str, size: &str,
        reference: Option<(&str,&str)>,
    ) -> Result<bool> {
        if prompt.len() > 16_000 || size.len() > 16
            || reference.is_some_and(|(id,hash)| id.len() > 128 || hash.len() != 64)
        {
            return Err(FULL);
        }
        let draft = WorkImagePromptDraft {
            prompt: prompt.into(), size: size.into(),
            reference: reference.map(|(id,hash)| (id.into(),hash.into())),
        };
        let text = Zeroizing::new(serde_json::to_string(&draft).map_err(|_| INVALID)?);
        WorkImagePromptDraft::decode(&text)?;
        self.0.check(library)?;
        let _reference = draft.check_reference(library,&self.0.owner.item)?;
        self.0.checkpoint(library,&text)
    }

    pub fn clear(&mut self, library: &OrdinaryWorkLibrary) -> Result<()> {
        self.0.check(library)?;
        self.0.clear(library)
    }

    pub fn discard_other(&mut self, library: &OrdinaryWorkLibrary) -> Result<()> {
        self.0.discard_other(library)
    }
}
#[cfg(test)]
mod retained_history_tests {
    use super::*;

    #[test]
    fn recovery_commit_errors_preserve_actionable_guidance() {
        use super::super::super::dictation_recovery_store::RecoveryError;
        assert_eq!(recovery_commit_error(RecoveryError::Unavailable), BUSY);
        assert_eq!(recovery_commit_error(RecoveryError::Invalid), INVALID);
        assert_eq!(recovery_commit_error(RecoveryError::Conflict), STALE);
        assert_eq!(recovery_commit_error(RecoveryError::Unknown), FULL);
    }

    #[test]
    fn layout_target_is_bounded_before_parsing() {
        assert!(valid_target(&"x".repeat(4096)));
        assert!(!valid_target(&"x".repeat(4097)));
        assert_eq!(validate_layout(&"x".repeat(4097), "{}"), Err(INVALID));
        assert!(!valid_target("bad\nkey"));
        assert!(!valid_target(""));
    }

    #[test]
    fn plain_recovery_retained_history_accepts_pruning_and_rejects_conflict() {
        let source = Owner {
            item: "example".into(), revision: 3, snapshot: "a".repeat(64),
            target: "title".into(), original: digest("original"),
        };
        let pointer = |history: serde_json::Value| serde_json::to_vec(
            &serde_json::json!({"history": history})
        ).unwrap();
        assert!(compatible_history(&source,&pointer(serde_json::json!([
            {"revision":4,"hash":"b".repeat(64)}
        ]))).is_ok());
        assert!(compatible_history(&source,&pointer(serde_json::json!([
            {"revision":3,"hash":"a".repeat(64)}
        ]))).is_ok());
        assert!(compatible_history(&source,&pointer(serde_json::json!([
            {"revision":3,"hash":"b".repeat(64)}
        ]))).is_err());
    }
}
