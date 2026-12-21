use super::*;
use crate::protection::{ProtectedBytes, SecretProtector, SecretPurpose};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Read};

const SLOT: &str = "native-personal-profiles.bin";
const LIMIT: usize = 1024 * 1024 + 65_536;
type Basis = Option<(Identity, [u8; 32])>;
static SERIAL: Mutex<()> = Mutex::new(());

// Do not queue behind a worker that may be stalled in filesystem or DPAPI
// calls. Those synchronous OS calls themselves have no cancellation bound.
fn acquire_serial(serial: &Mutex<()>) -> Result<std::sync::MutexGuard<'_, ()>, ProfileError> {
    serial.try_lock().map_err(|_| ProfileError::IdentityChanged)
}

#[derive(Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fields {
    name: String,
    handle: String,
    bio: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mascot: Option<u8>,
    // Only normalized RGBA pixels enter the record. No source file, path or metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    photo: Option<String>,
}

#[derive(Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    accounts: BTreeMap<String, Fields>,
}

fn valid_owner(owner: &str) -> bool {
    owner.strip_prefix("meta:").is_some_and(|hash| {
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

impl Fields {
    fn valid(&self) -> bool {
        let permitted = |s: &str, limit| {
            s.trim() == s && s.encode_utf16().count() <= limit
                && !s.chars().any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        };
        permitted(&self.name, 60) && permitted(&self.bio, 160)
            && self.mascot.is_none_or(|index| index < 12 && self.photo.is_none())
            && self.photo.as_ref().is_none_or(|s| {
                let n = SavedLocalProfile::PHOTO_SIDE.pow(2) as usize * 4;
                s.len() == n.div_ceil(3) * 4 && STANDARD.decode(s).is_ok_and(|pixels| pixels.len() == n)
            })
            && self.handle.len() <= 30
            && self.handle.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    }
}

fn load(roots: &OrdinarySourceRoots) -> Result<(Record, Basis), ProfileError> {
    roots.revalidate()?;
    let file = match ordinary_appearance_store::open_fixed(&roots.handles.directories[0].file, SLOT, false) {
        Ok(file) => file,
        Err(ProfileError::MissingEntry) => {
            roots.revalidate()?;
            return Ok((Record { version: 1, accounts: BTreeMap::new() }, None));
        }
        Err(e) => return Err(e),
    };
    let identity = file_identity(&file)?;
    check_regular(&file, identity)?;
    let mut bytes = Vec::new();
    std::io::Read::take(&file, LIMIT as u64 + 1)
        .read_to_end(&mut bytes).map_err(|_| ProfileError::IdentityChanged)?;
    if bytes.len() > LIMIT {
        return Err(ProfileError::InvalidRequest);
    }
    let digest = Sha256::digest(&bytes).into();
    let secret = SecretProtector::windows()
        .unprotect(SecretPurpose::LocalProfile, &ProtectedBytes::from_envelope(bytes))
        .map_err(|_| ProfileError::IdentityChanged)?;
    let record: Record = serde_json::from_slice(secret.expose()).map_err(|_| ProfileError::IdentityChanged)?;
    if record.version != 1 || record.accounts.len() > 100
        || !record.accounts.iter().all(|(key, fields)| valid_owner(key) && fields.valid())
    {
        return Err(ProfileError::IdentityChanged);
    }
    roots.revalidate()?;
    Ok((record, Some((identity, digest))))
}

/// The UI receives only the verified account's fields and a revision for conditional writes.
pub struct SavedLocalProfile {
    roots: OrdinarySourceRoots,
    owner: String,
    basis: Basis,
    fields: Fields,
}

impl SavedLocalProfile {
    pub const PHOTO_SIDE: u32 = 128;
    pub fn name(&self) -> &str { &self.fields.name }
    pub fn handle(&self) -> &str { &self.fields.handle }
    pub fn bio(&self) -> &str { &self.fields.bio }
    pub fn mascot(&self) -> Option<u8> { self.fields.mascot }
    pub fn photo(&self) -> Option<Vec<u8>> { STANDARD.decode(self.fields.photo.as_ref()?).ok() }

    pub fn read(profile: Arc<OrdinaryProfile>, owner: &str) -> Result<Self, ProfileError> {
        if !valid_owner(owner) {
            return Err(ProfileError::InvalidRequest);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let _guard = acquire_serial(&SERIAL)?;
        let (mut record, basis) = load(&roots)?;
        let fields = record.accounts.remove(owner).unwrap_or_default();
        Ok(Self { roots, owner: owner.into(), basis, fields })
    }

    pub fn save(
        mut self, owner: &str, name: String, handle: String, bio: String,
        avatar: (Option<u8>, Option<Vec<u8>>), active: impl Fn() -> bool,
    ) -> Result<Self, ProfileError> {
        let (mascot, photo) = avatar;
        if photo.as_ref().is_some_and(|p| p.len() != Self::PHOTO_SIDE.pow(2) as usize * 4) {
            return Err(ProfileError::InvalidRequest);
        }
        let fields = Fields { name, handle, bio, mascot, photo: photo.map(|pixels| STANDARD.encode(pixels)) };
        if owner != self.owner || !fields.valid() || !active() {
            return Err(ProfileError::InvalidRequest);
        }
        let _guard = acquire_serial(&SERIAL)?;
        let (mut record, basis) = load(&self.roots)?;
        if basis != self.basis || !active() {
            return Err(ProfileError::IdentityChanged);
        }
        if fields == Fields::default() {
            record.accounts.remove(owner);
        } else {
            record.accounts.insert(owner.into(), fields.clone());
        }
        if record.accounts.len() > 100 {
            return Err(ProfileError::InvalidRequest);
        }
        let plain = Zeroizing::new(serde_json::to_vec(&record).map_err(|_| ProfileError::InvalidRequest)?);
        let sealed = SecretProtector::windows().protect(SecretPurpose::LocalProfile, &plain)
            .map_err(|_| ProfileError::CreationFailed)?;
        let bytes = sealed.envelope();
        if bytes.len() > LIMIT || !active() {
            return Err(ProfileError::InvalidRequest);
        }
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| ProfileError::CreationFailed)?;
        let mut stage = ordinary_appearance_store::open_fixed(
            &self.roots.handles.directories[0].file,
            &format!(".personal-profile-{}.tmp", hex(&nonce)), true,
        )?;
        let mut publication_attempted = false;
        let write = (|| {
            let identity = file_identity(&stage)?;
            check_regular(&stage, identity)?;
            stage.write_all(bytes).and_then(|_| stage.sync_all()).map_err(|_| ProfileError::CreationFailed)?;
            if load(&self.roots)?.1 != basis || !active() {
                return Err(ProfileError::IdentityChanged);
            }
            publication_attempted = true;
            ordinary_appearance_store::publish_local_profiles(&stage, basis.is_some())
                .map_err(|_| ProfileError::CreationFailed)?;
            Ok(identity)
        })();
        let identity = match write {
            Ok(id) => id,
            Err(error) => {
                // A failed rename can leave publication uncertain. Never mark
                // the handle for deletion after publication was attempted: it
                // may already name the live profile. Keep any staged evidence.
                if !publication_attempted {
                    mark_delete_on_close(&stage)?;
                    return Err(error);
                }
                // Publication may have happened. Force the caller to re-read.
                return Err(ProfileError::IdentityChanged);
            }
        };
        drop(stage);
        let (after, revision) = load(&self.roots)?;
        if after != record || revision != Some((identity, Sha256::digest(bytes).into())) {
            return Err(ProfileError::IdentityChanged);
        }
        self.basis = revision;
        self.fields = fields;
        Ok(self)
    }
}

#[cfg(test)]
mod serial_tests {
    use super::acquire_serial;
    use std::sync::Mutex;

    #[test]
    fn concurrent_profile_operation_fails_without_waiting() {
        let serial = Mutex::new(());
        let guard = acquire_serial(&serial).unwrap();
        assert!(acquire_serial(&serial).is_err());
        drop(guard);
        assert!(acquire_serial(&serial).is_ok());
    }
}
